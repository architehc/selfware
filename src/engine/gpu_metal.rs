//! Pure-Rust Apple Silicon Metal GPU compute backend (`Metal.framework` +
//! `libobjc` runtime FFI, zero external crates, zero Xcode build dependency).
//!
//! Designed for unified-memory Apple Silicon hosts (e.g. M1/M2/M3/M4 Max/Ultra
//! with up to 400–800 GB/s shared memory bandwidth) and inspired by
//! `niko1221/strata` (`hy4.metal`) and `ggml-metal`:
//! - **Zero build-time toolchain**: embeds Metal Shading Language (MSL) compute
//!   kernels as a pure-Rust string compiled once via
//!   `[MTLDevice newLibraryWithSource:options:error:]`.
//! - **Zero-copy UMA weight mapping**: wraps a page-aligned `mmap`'d GGUF base
//!   address once via `newBufferWithBytesNoCopy:length:options:deallocator:`
//!   (`MTLResourceStorageModeShared`) so multi-gigabyte models (e.g. 5.58 GiB
//!   `Ternary-Bonsai-2.5-27B-PTQ1_0` or 9.12 GiB `Inkling-2-Mini`) are accessed
//!   directly by all GPU cores with **zero bytes copied**, passing 64-bit byte
//!   offsets to every kernel. Unaligned or tiny heap buffers cleanly fall back
//!   to a shared-mode copy and report `is_zero_copy() == false` honestly.
//! - **Full 4-tier GGML quantization coverage** (22 formats, bit-exact against
//!   `k_quants` / `iq_lowbit` / `quant_kernels`):
//!   - Dense: `F32`, `F16`, `BF16`
//!   - Legacy / ternary / binary: `Q8_0`, `Q4_0`, `Q2_0`, `PTQ1_0` (PrismML
//!     28B/128 staged ternary), `Q1_0` (18B/128 1-bit binary)
//!   - K-quants: `Q2_K`, `Q3_K`, `Q4_K`, `Q5_K`, `Q6_K`
//!   - IQ-quants: `IQ4_NL`, `IQ4_XS`, `IQ3_S`, `IQ2_XXS`, `IQ2_XS`, `IQ2_S`,
//!     `IQ3_XXS`, `IQ1_S`, `IQ1_M`
//! - **Fused auxiliary ops, full single-command-buffer decode, & multi-token prefill**:
//!   `rmsnorm` (buffer or zero-copy `MetalWeightRegion`), `vec_add`, `vec_copy`,
//!   `silu_mul`, `geglu_mul`, `prism_hadamard_inplace` (dynamic threadgroup
//!   Sylvester FWHT), Bonsai-27B Gated DeltaNet (`gdn_conv1d_silu` +
//!   `gdn_recurrent_step`), Bonsai-27B Full Attention with F16 GPU KV cache
//!   (`bonsai_qkv_prep_and_kv_write` + FlashDecoding `bonsai_full_attn_decode`),
//!   Inkling-2-Mini fused MoE (`situ_glu_batch` + `moe_weighted_sum`),
//!   multi-token batched quantized prefill GEMM (`matvec_quant_multi_token` /
//!   `encode_matvec_multi_token`), `matvec_quant_batch`, and [`MetalBatchEncoder`]
//!   for zero-copy multi-op chaining in a single `MTLCommandBuffer`.
//! - **Honest non-Apple portability**: on Linux/Android/Windows
//!   (`#[cfg(not(any(target_os = "macos", target_os = "ios")))]`), compiles
//!   cleanly with zero platform link errors and reports
//!   [`MetalComputeBackend::is_available`] as `false`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
#[cfg(any(target_os = "macos", target_os = "ios", test))]
use anyhow::{bail, ensure};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::gguf_preflight::GgmlType;
#[cfg(any(target_os = "macos", target_os = "ios", test))]
use super::k_quants::row_byte_size;

/// Maximum bounded spin/sleep drain duration waited by
/// [`MetalLifecycleGuard::pause_gpu_for_background`] for in-flight Metal
/// command buffers to complete before returning control to iOS background
/// lifecycle callbacks.
const MAX_BACKGROUND_DRAIN_WAIT: Duration = Duration::from_millis(500);

/// Typed error returned when Metal GPU command submission is blocked by the
/// application lifecycle guard (for example, while an iOS app is transitioning
/// to or running in the background where Metal submission aborts the process
/// with `kIOGPUCommandBufferCallbackErrorBackgroundExecutionNotPermitted`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MetalLifecycleError {
    #[error("Metal GPU submission paused while application is backgrounded")]
    BackgroundExecutionPaused,
}

struct MetalLifecycleState {
    backgrounded: AtomicBool,
    in_flight: AtomicUsize,
}

impl MetalLifecycleState {
    const fn new() -> Self {
        Self {
            backgrounded: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
        }
    }
}

static GLOBAL_METAL_LIFECYCLE: MetalLifecycleState = MetalLifecycleState::new();

#[derive(Clone)]
enum GuardStateRef {
    Global,
    Isolated(Arc<MetalLifecycleState>),
}

impl GuardStateRef {
    #[inline]
    fn state(&self) -> &MetalLifecycleState {
        match self {
            Self::Global => &GLOBAL_METAL_LIFECYCLE,
            Self::Isolated(arc) => arc,
        }
    }
}

/// Process-safe Metal GPU execution lifecycle guard protecting iOS/macOS apps
/// against background GPU submission crashes
/// (`kIOGPUCommandBufferCallbackErrorBackgroundExecutionNotPermitted`).
///
/// Use [`MetalLifecycleGuard::global`] (or the module-level helper functions
/// [`pause_gpu_for_background`], [`resume_gpu_from_background`],
/// [`is_gpu_backgrounded`], [`in_flight_command_buffers`], and
/// [`enter_command_buffer_scope`]) for process-wide coordination, or
/// [`MetalLifecycleGuard::new`] for isolated instances in tests.
#[derive(Clone)]
pub struct MetalLifecycleGuard {
    state: GuardStateRef,
}

impl std::fmt::Debug for MetalLifecycleGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.state.state();
        f.debug_struct("MetalLifecycleGuard")
            .field("backgrounded", &s.backgrounded.load(Ordering::Acquire))
            .field("in_flight", &s.in_flight.load(Ordering::Acquire))
            .finish()
    }
}

impl Default for MetalLifecycleGuard {
    fn default() -> Self {
        Self::new()
    }
}

/// RAII scope guard tracking a single in-flight Metal command buffer.
///
/// Obtained via [`MetalLifecycleGuard::enter_command_buffer_scope`] or
/// [`enter_command_buffer_scope`]. Automatically decrements the active
/// in-flight command buffer count on `Drop`.
pub struct CommandBufferGuard {
    state: GuardStateRef,
}

impl std::fmt::Debug for CommandBufferGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandBufferGuard")
            .field(
                "in_flight",
                &self.state.state().in_flight.load(Ordering::Acquire),
            )
            .finish()
    }
}

impl Drop for CommandBufferGuard {
    #[inline]
    fn drop(&mut self) {
        self.state.state().in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

impl MetalLifecycleGuard {
    /// Create an isolated lifecycle guard (useful for unit tests and scoped
    /// executors that must not interfere with the process-global guard).
    pub fn new() -> Self {
        Self {
            state: GuardStateRef::Isolated(Arc::new(MetalLifecycleState::new())),
        }
    }

    /// Return a handle to the process-wide Metal lifecycle guard checked by
    /// every [`MetalComputeBackend`] and [`MetalBatchEncoder`] submission.
    #[inline]
    pub fn global() -> Self {
        Self {
            state: GuardStateRef::Global,
        }
    }

    /// Atomically mark the GPU as backgrounded so new command buffer
    /// submissions fail cleanly, then spin/wait (bounded to `<= 150 ms`) for
    /// any currently in-flight command buffers to complete.
    pub fn pause_gpu_for_background(&self) {
        let _ = self.pause_gpu_for_background_with_timeout(MAX_BACKGROUND_DRAIN_WAIT);
    }

    /// Variant of [`Self::pause_gpu_for_background`] returning `true` if all
    /// in-flight command buffers drained to zero within `max_wait` (capped at
    /// `150 ms`).
    pub fn pause_gpu_for_background_with_timeout(&self, max_wait: Duration) -> bool {
        let s = self.state.state();
        s.backgrounded.store(true, Ordering::SeqCst);

        let budget = max_wait.min(MAX_BACKGROUND_DRAIN_WAIT);
        let start = Instant::now();
        let mut spins = 0u32;
        loop {
            if s.in_flight.load(Ordering::SeqCst) == 0 {
                return true;
            }
            if start.elapsed() >= budget {
                return s.in_flight.load(Ordering::SeqCst) == 0;
            }
            if spins < 32 {
                spins += 1;
                std::hint::spin_loop();
            } else {
                let remaining = budget.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    return s.in_flight.load(Ordering::SeqCst) == 0;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(1)));
            }
        }
    }

    /// Mark the application as foregrounded again so Metal GPU submissions
    /// may resume cleanly.
    #[inline]
    pub fn resume_gpu_from_background(&self) {
        self.state
            .state()
            .backgrounded
            .store(false, Ordering::SeqCst);
    }

    /// Returns `true` when Metal GPU submissions are currently paused because
    /// the application is backgrounded.
    #[inline]
    pub fn is_gpu_backgrounded(&self) -> bool {
        self.state.state().backgrounded.load(Ordering::Acquire)
    }

    /// Number of Metal command buffers currently executing in flight.
    #[inline]
    pub fn in_flight_command_buffers(&self) -> usize {
        self.state.state().in_flight.load(Ordering::Acquire)
    }

    /// Enter an RAII-tracked command buffer submission scope.
    ///
    /// Uses a `SeqCst` increment-then-verify handshake so a concurrent
    /// [`Self::pause_gpu_for_background`] call is guaranteed either to observe
    /// this command buffer as in-flight and wait for it to finish, or to cause
    /// this call to roll back and return
    /// [`MetalLifecycleError::BackgroundExecutionPaused`].
    pub fn enter_command_buffer_scope(&self) -> Result<CommandBufferGuard> {
        let s = self.state.state();
        if s.backgrounded.load(Ordering::Acquire) {
            return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
        }
        s.in_flight.fetch_add(1, Ordering::SeqCst);
        if s.backgrounded.load(Ordering::SeqCst) {
            s.in_flight.fetch_sub(1, Ordering::SeqCst);
            return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
        }
        Ok(CommandBufferGuard {
            state: self.state.clone(),
        })
    }
}

/// Process-global helper: mark Metal GPU submissions paused for iOS/macOS
/// background transition and drain in-flight command buffers (bounded `<= 150 ms`).
pub fn pause_gpu_for_background() {
    MetalLifecycleGuard::global().pause_gpu_for_background();
}

/// Process-global helper: allow Metal GPU submissions after returning to foreground.
#[inline]
pub fn resume_gpu_from_background() {
    MetalLifecycleGuard::global().resume_gpu_from_background();
}

/// Process-global helper: returns `true` while Metal GPU submissions are paused.
#[inline]
pub fn is_gpu_backgrounded() -> bool {
    MetalLifecycleGuard::global().is_gpu_backgrounded()
}

/// Process-global helper: count of currently in-flight Metal command buffers.
#[inline]
pub fn in_flight_command_buffers() -> usize {
    MetalLifecycleGuard::global().in_flight_command_buffers()
}

/// Process-global helper: enter an RAII-tracked command buffer submission scope.
pub fn enter_command_buffer_scope() -> Result<CommandBufferGuard> {
    MetalLifecycleGuard::global().enter_command_buffer_scope()
}

mod sealed {
    pub trait Sealed {}
}

/// Sealed marker trait for plain-old-data primitive numeric types that may be
/// safely viewed in-place inside a shared [`MetalBuffer`] via
/// [`MetalBuffer::as_slice`] or [`MetalBuffer::as_mut_slice`].
///
/// Every implementing type has all bit patterns valid and no uninitialized
/// padding bytes, preventing safe callers from constructing types with niche
/// or validity invariants (such as `bool` or `NonZeroU32`) from arbitrary GPU
/// memory.
pub trait MetalPod: sealed::Sealed + Copy + 'static {}

macro_rules! impl_metal_pod {
    ($($t:ty),+ $(,)?) => {
        $(
            impl sealed::Sealed for $t {}
            impl MetalPod for $t {}
        )+
    };
}

impl_metal_pod!(u8, i8, u16, i16, u32, i32, u64, i64, f32, f64);

/// Hardware capabilities reported by the active Apple Metal GPU device.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetalDeviceInfo {
    /// Human-readable GPU model name from `[MTLDevice name]` (e.g. `"Apple M2 Max"`).
    pub name: String,
    /// True when the GPU shares unified physical memory with the CPU
    /// (`[MTLDevice hasUnifiedMemory]`).
    pub has_unified_memory: bool,
    /// Recommended working set ceiling in bytes
    /// (`[MTLDevice recommendedMaxWorkingSetSize]`).
    pub recommended_max_working_set_bytes: u64,
    /// Maximum single `MTLBuffer` allocation length in bytes
    /// (`[MTLDevice maxBufferLength]`).
    pub max_buffer_length: u64,
    /// Maximum threads per threadgroup along the X dimension
    /// (`[MTLDevice maxThreadsPerThreadgroup].width`).
    pub max_threads_per_threadgroup: usize,
    /// True if `[MTLDevice supportsFamily:MTLGPUFamilyApple7]` (M1 / A14+).
    pub supports_apple7: bool,
    /// True if `[MTLDevice supportsFamily:MTLGPUFamilyApple8]` (M2 / A15+).
    pub supports_apple8: bool,
    /// True if `[MTLDevice supportsFamily:MTLGPUFamilyApple9]` (M3 / M4 / A17+).
    pub supports_apple9: bool,
    /// True if `[MTLDevice supportsFamily:MTLGPUFamilyMetal3]`.
    pub supports_metal3: bool,
    /// True if `[MTLDevice supportsFamily:MTLGPUFamilyMetal4]`.
    pub supports_metal4: bool,
    /// Measured `[MTLComputePipelineState threadExecutionWidth]` (`32` once
    /// pipelines are compiled; `0` before pipeline compilation).
    #[serde(default)]
    pub measured_simd_width: u32,
}

impl MetalDeviceInfo {
    /// Hardware simdgroup execution width: returns the measured
    /// `[MTLComputePipelineState threadExecutionWidth]` ONLY (`0` before a
    /// compiled Metal compute pipeline is probed — never inferred from GPU
    /// family metadata).
    #[inline]
    pub fn simd_width(&self) -> u32 {
        self.measured_simd_width
    }

    /// Concise highest Apple/Metal GPU family label supported by this device.
    pub fn family_label(&self) -> &'static str {
        if self.supports_metal4 {
            "Metal4"
        } else if self.supports_apple9 {
            "Apple9"
        } else if self.supports_apple8 {
            "Apple8"
        } else if self.supports_apple7 {
            "Apple7"
        } else if self.supports_metal3 {
            "Metal3"
        } else {
            "Metal2"
        }
    }
}

/// Descriptor for a single quantized matrix-vector job executed inside
/// [`MetalComputeBackend::matvec_quant_batch`].
pub struct MetalMatvecJob<'a> {
    /// GGML weight quantization format.
    pub qtype: GgmlType,
    /// Mapped weight region containing the tensor payload.
    pub region: &'a MetalWeightRegion,
    /// Byte offset of row 0 of this weight matrix within `region`.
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

/// Returns `true` if `gpu_metal` has a compiled MSL compute kernel for `qtype`.
#[inline]
pub fn supports_qtype(qtype: GgmlType) -> bool {
    matches!(
        qtype,
        GgmlType::F32
            | GgmlType::F16
            | GgmlType::Bf16
            | GgmlType::Q8_0
            | GgmlType::Q4_0
            | GgmlType::Q2_0
            | GgmlType::Q1_0
            | GgmlType::Ptq1_0
            | GgmlType::Q2K
            | GgmlType::Q3K
            | GgmlType::Q4K
            | GgmlType::Q5K
            | GgmlType::Q6K
            | GgmlType::Iq4Nl
            | GgmlType::Iq4Xs
            | GgmlType::Iq3S
            | GgmlType::Iq2Xxs
            | GgmlType::Iq2Xs
            | GgmlType::Iq2S
            | GgmlType::Iq3Xxs
            | GgmlType::Iq1S
            | GgmlType::Iq1M
            | GgmlType::Mxfp4
            | GgmlType::Nvfp4
    )
}

/// Returns `true` if `gpu_metal` has a fused weight-reusing multi-token prefill
/// GEMM MSL kernel for `qtype` (all other [`supports_qtype`] formats still work
/// via batched single-token dispatch inside the same command buffer).
#[inline]
pub fn supports_fused_multi_token(qtype: GgmlType) -> bool {
    matches!(
        qtype,
        GgmlType::F32
            | GgmlType::F16
            | GgmlType::Bf16
            | GgmlType::Q8_0
            | GgmlType::Q4_0
            | GgmlType::Q4K
            | GgmlType::Q5K
            | GgmlType::Q6K
            | GgmlType::Iq4Nl
            | GgmlType::Iq4Xs
            | GgmlType::Iq3S
            | GgmlType::Ptq1_0
            | GgmlType::Mxfp4
    )
}

/// Exact packed byte stride per Key or Value head vector for 4-bit
/// `RotatedQ4_0` GPU KV cache storage (`head_dim.div_ceil(32) * 18` bytes,
/// matching `KvPrecision::RotatedQ4_0.bytes_per_head_vec(head_dim)`).
#[inline]
pub fn kv_q4_rot_head_bytes(head_dim: usize) -> usize {
    if head_dim == 0 {
        return 0;
    }
    head_dim.div_ceil(32).saturating_mul(18)
}

/// Exact packed byte stride per Key head vector for 3.5-bit TurboQuant+QJL
/// (`KvPrecision::TurboQuantK3V2` Key: `head_dim.div_ceil(64) * 28` bytes).
#[inline]
pub fn kv_turboquant_k3_head_bytes(head_dim: usize) -> usize {
    if head_dim == 0 {
        return 0;
    }
    head_dim.div_ceil(64).saturating_mul(28)
}

/// Exact packed byte stride per Value head vector for 2.25-bit rotated
/// Lloyd-Max (`KvPrecision::TurboQuantK3V2` Value / `RotatedQ2_0`:
/// `head_dim.div_ceil(64) * 18` bytes).
#[inline]
pub fn kv_q2_rot_head_bytes(head_dim: usize) -> usize {
    if head_dim == 0 {
        return 0;
    }
    head_dim.div_ceil(64).saturating_mul(18)
}

/// Map a sub-byte compressed [`crate::engine::kv_cache::KvPrecision`] to its
/// Metal MSL `kv_mode` discriminant (`0 = RotatedQ4_0`, `1 = RotatedQ4K2V`,
/// `2 = RotatedQ2_0`, `3 = GsqQ4_0`), or `None` for non-compressed / dedicated-kernel formats.
#[inline]
pub fn metal_compressed_kv_mode(precision: crate::engine::kv_cache::KvPrecision) -> Option<u32> {
    use crate::engine::kv_cache::KvPrecision;
    match precision {
        KvPrecision::RotatedQ4_0 => Some(0),
        KvPrecision::RotatedQ4K2V => Some(1),
        KvPrecision::RotatedQ2_0 => Some(2),
        KvPrecision::GsqQ4_0 => Some(3),
        KvPrecision::F32 | KvPrecision::F16 | KvPrecision::Q8_0 | KvPrecision::TurboQuantK3V2 => {
            None
        }
    }
}

/// Compute exact row byte length for any quantization type supported by Metal.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
pub(crate) fn metal_row_byte_size(qtype: GgmlType, in_cols: usize) -> Result<usize> {
    if qtype == GgmlType::Q1_0 {
        ensure!(
            in_cols.is_multiple_of(128),
            "Q1_0 row width {in_cols} is not a multiple of block width 128"
        );
        return (in_cols / 128)
            .checked_mul(18)
            .ok_or_else(|| anyhow::anyhow!("Q1_0 row byte size overflow for cols={in_cols}"));
    }
    row_byte_size(qtype, in_cols)
}

/// Validate matrix-vector dimensions and return `(row_bytes, total_weight_bytes, n_blocks)`.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_matvec_geometry(
    qtype: GgmlType,
    region_len: usize,
    byte_offset: usize,
    out_rows: usize,
    in_cols: usize,
    x_len: usize,
    out_len: usize,
) -> Result<(usize, usize, u32)> {
    ensure!(
        supports_qtype(qtype),
        "unsupported GGML quantization type {} (id {}) for Metal backend",
        qtype.name(),
        qtype.id()
    );
    ensure!(
        out_rows > 0 && in_cols > 0,
        "Metal matvec requires non-zero dimensions (got {out_rows}x{in_cols})"
    );
    ensure!(
        x_len == in_cols,
        "Metal matvec activation length {x_len} != in_cols {in_cols}"
    );
    ensure!(
        out_len == out_rows,
        "Metal matvec output length {out_len} != out_rows {out_rows}"
    );
    let row_bytes = metal_row_byte_size(qtype, in_cols)?;
    let total_bytes = out_rows
        .checked_mul(row_bytes)
        .ok_or_else(|| anyhow::anyhow!("Metal matvec tensor byte size overflow"))?;
    let end = byte_offset
        .checked_add(total_bytes)
        .ok_or_else(|| anyhow::anyhow!("Metal matvec weight offset overflow"))?;
    ensure!(
        end <= region_len,
        "Metal matvec weight slice [{byte_offset}..{end}] exceeds region length {region_len}"
    );
    let (block_elems, _) = qtype
        .block_geometry()
        .ok_or_else(|| anyhow::anyhow!("missing block geometry for {}", qtype.name()))?;
    let n_blocks = u32::try_from(in_cols / (block_elems as usize))
        .map_err(|_| anyhow::anyhow!("Metal matvec block count exceeds u32::MAX"))?;
    Ok((row_bytes, total_bytes, n_blocks))
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_rmsnorm(x_len: usize, w_len: usize, out_len: usize, eps: f32) -> Result<()> {
    ensure!(x_len > 0, "Metal rmsnorm requires non-empty input");
    ensure!(
        w_len == x_len,
        "Metal rmsnorm weight length {w_len} != input length {x_len}"
    );
    ensure!(
        out_len == x_len,
        "Metal rmsnorm output length {out_len} != input length {x_len}"
    );
    ensure!(
        eps.is_finite() && eps > 0.0,
        "Metal rmsnorm requires finite eps > 0 (got {eps})"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_gate_mul(gate_len: usize, up_len: usize, out_len: usize, op_name: &str) -> Result<()> {
    ensure!(gate_len > 0, "Metal {op_name} requires non-empty input");
    ensure!(
        up_len == gate_len,
        "Metal {op_name} up length {up_len} != gate length {gate_len}"
    );
    ensure!(
        out_len == gate_len,
        "Metal {op_name} output length {out_len} != gate length {gate_len}"
    );
    Ok(())
}

/// Round a dynamic threadgroup memory byte request up to a 16-byte multiple
/// (required by Metal's `setThreadgroupMemoryLength:atIndex:` contract) and
/// verify it fits within the queried device `max_tg_mem_bytes` limit.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn align_threadgroup_mem_16(bytes: usize, max_tg_mem_bytes: usize, label: &str) -> Result<usize> {
    ensure!(
        max_tg_mem_bytes > 0,
        "Metal {label} threadgroup memory limit is unmeasured (0 B)"
    );
    let rounded = bytes
        .max(16)
        .checked_add(15)
        .map(|v| v & !15)
        .ok_or_else(|| anyhow::anyhow!("Metal {label} threadgroup memory overflow"))?;
    ensure!(
        rounded <= max_tg_mem_bytes,
        "Metal {label} threadgroup memory {rounded} B exceeds device limit {max_tg_mem_bytes} B"
    );
    Ok(rounded)
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn align_tg_mem_bytes(bytes: usize, max_tg_mem_bytes: usize) -> Result<usize> {
    align_threadgroup_mem_16(bytes, max_tg_mem_bytes, "threadgroup")
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_device_max_tg_mem_bytes(raw_max_tg_mem: usize, device_name: &str) -> Result<usize> {
    if raw_max_tg_mem == 0 || raw_max_tg_mem < 16_384 {
        bail!(
            "Metal device `{device_name}` maxThreadgroupMemoryLength ({raw_max_tg_mem}) is unmeasured or below required 16 KiB"
        );
    }
    Ok(raw_max_tg_mem)
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_hadamard(
    dim: usize,
    block_size: usize,
    signs_len: Option<usize>,
    max_tg_mem_bytes: usize,
) -> Result<()> {
    // Metal's setThreadgroupMemoryLength:atIndex: requires a 16-byte multiple;
    // block_size == 2 would allocate 8 bytes, so minimum legal power-of-two block_size is 4.
    if block_size < 4 || !block_size.is_power_of_two() {
        bail!("Metal prism_hadamard block_size must be a power of two >= 4, got {block_size}");
    }
    ensure!(
        max_tg_mem_bytes > 0,
        "Metal prism_hadamard threadgroup memory limit is unmeasured (0 B)"
    );
    let tg_bytes = block_size
        .checked_mul(std::mem::size_of::<f32>())
        .ok_or_else(|| anyhow::anyhow!("Metal prism_hadamard threadgroup memory overflow"))?;
    ensure!(
        tg_bytes <= max_tg_mem_bytes,
        "Metal prism_hadamard block_size {block_size} ({tg_bytes} B) exceeds probed threadgroup memory limit ({max_tg_mem_bytes} B)"
    );
    ensure!(
        dim > 0 && dim.is_multiple_of(block_size),
        "Metal prism_hadamard dim {dim} must be a positive multiple of block_size {block_size}"
    );
    if let Some(slen) = signs_len {
        ensure!(
            slen == dim,
            "Metal prism_hadamard sign vector length {slen} != dim {dim}"
        );
    }
    Ok(())
}

/// Validate a dense scalar tensor format (`F32`, `F16`, or `BF16`) read directly
/// from a zero-copy `MetalWeightRegion` and return `(msl_type_code, elem_bytes)`.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_dense_scalar_qtype(qtype: GgmlType, label: &str) -> Result<(u32, usize)> {
    match qtype {
        GgmlType::F32 => Ok((0, 4)),
        GgmlType::F16 => Ok((1, 2)),
        GgmlType::Bf16 => Ok((2, 2)),
        other => bail!(
            "Metal {label} requires F32, F16, or BF16 weights, got {}",
            other.name()
        ),
    }
}

/// Validate bounds and alignment for an `f32` slice at `byte_offset` inside a
/// `MetalBuffer` of total length `buf_bytes`.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn validate_f32_buf_slice(
    buf_bytes: usize,
    byte_offset: usize,
    elem_count: usize,
    label: &str,
) -> Result<()> {
    ensure!(
        byte_offset.is_multiple_of(4),
        "Metal {label} byte offset {byte_offset} must be 4-byte aligned"
    );
    let need = elem_count
        .checked_mul(4)
        .and_then(|n| byte_offset.checked_add(n))
        .ok_or_else(|| anyhow::anyhow!("Metal {label} buffer offset overflow"))?;
    ensure!(
        need <= buf_bytes,
        "Metal {label} slice [{byte_offset}..{need}] exceeds buffer length {buf_bytes}"
    );
    Ok(())
}

/// Validate bounds and alignment for an `f16` (`u16`) slice at `byte_offset`
/// inside a `MetalBuffer` of total length `buf_bytes`.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn validate_f16_buf_slice(
    buf_bytes: usize,
    byte_offset: usize,
    elem_count: usize,
    label: &str,
) -> Result<()> {
    ensure!(
        byte_offset.is_multiple_of(2),
        "Metal {label} byte offset {byte_offset} must be 2-byte aligned"
    );
    let need = elem_count
        .checked_mul(2)
        .and_then(|n| byte_offset.checked_add(n))
        .ok_or_else(|| anyhow::anyhow!("Metal {label} buffer offset overflow"))?;
    ensure!(
        need <= buf_bytes,
        "Metal {label} slice [{byte_offset}..{need}] exceeds buffer length {buf_bytes}"
    );
    Ok(())
}

/// Validate byte bounds for a packed byte (`u8`) slice (e.g. `RotatedQ4_0`
/// 18-byte KV blocks) at `byte_offset` inside a `MetalBuffer` of length
/// `buf_bytes`.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn validate_u8_buf_slice(
    buf_bytes: usize,
    byte_offset: usize,
    byte_count: usize,
    label: &str,
) -> Result<()> {
    let need = byte_offset
        .checked_add(byte_count)
        .ok_or_else(|| anyhow::anyhow!("Metal {label} buffer offset overflow"))?;
    ensure!(
        need <= buf_bytes,
        "Metal {label} slice [{byte_offset}..{need}] exceeds buffer length {buf_bytes}"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_gdn_conv1d(conv_channels: usize, kernel_len: usize, conv_cursor: u32) -> Result<()> {
    ensure!(
        conv_channels > 0,
        "Metal gdn_conv1d_silu requires conv_channels > 0"
    );
    ensure!(
        kernel_len > 0,
        "Metal gdn_conv1d_silu requires kernel_len > 0"
    );
    let history_len = kernel_len - 1;
    if history_len > 0 {
        ensure!(
            (conv_cursor as usize) < history_len,
            "Metal gdn_conv1d_silu conv_cursor {conv_cursor} >= history_len {history_len}"
        );
    } else {
        ensure!(
            conv_cursor == 0,
            "Metal gdn_conv1d_silu conv_cursor must be 0 when kernel_len == 1"
        );
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_gdn_recurrent(
    num_k_heads: usize,
    num_v_heads: usize,
    key_dim: usize,
    val_dim: usize,
    rms_eps: f32,
    max_tg_mem_bytes: usize,
) -> Result<usize> {
    ensure!(
        num_k_heads > 0 && num_v_heads > 0 && num_v_heads.is_multiple_of(num_k_heads),
        "Metal gdn_recurrent_step requires num_v_heads ({num_v_heads}) to be a positive multiple of num_k_heads ({num_k_heads})"
    );
    ensure!(
        key_dim > 0 && val_dim > 0,
        "Metal gdn_recurrent_step requires non-zero key_dim ({key_dim}) and val_dim ({val_dim})"
    );
    ensure!(
        rms_eps.is_finite() && rms_eps > 0.0,
        "Metal gdn_recurrent_step requires finite rms_eps > 0 (got {rms_eps})"
    );
    let tg_floats = key_dim
        .checked_mul(2)
        .and_then(|n| n.checked_add(val_dim))
        .and_then(|n| n.checked_add(16))
        .ok_or_else(|| anyhow::anyhow!("Metal gdn_recurrent_step threadgroup memory overflow"))?;
    let tg_bytes = tg_floats
        .checked_mul(4)
        .ok_or_else(|| anyhow::anyhow!("Metal gdn_recurrent_step threadgroup memory overflow"))?;
    align_tg_mem_bytes(tg_bytes, max_tg_mem_bytes)
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_bonsai_full_attn(
    n_head: usize,
    n_kv_heads: usize,
    head_dim: usize,
    rope_dim: usize,
    rope_freq_base: f32,
    rms_eps: f32,
) -> Result<()> {
    ensure!(
        n_head > 0 && n_kv_heads > 0 && n_head.is_multiple_of(n_kv_heads),
        "Metal bonsai_full_attn requires n_head ({n_head}) to be a positive multiple of n_kv_heads ({n_kv_heads})"
    );
    ensure!(
        head_dim > 0 && head_dim <= 512 && head_dim.is_multiple_of(2),
        "Metal bonsai_full_attn requires even head_dim in 2..=512 (got {head_dim})"
    );
    ensure!(
        rope_dim <= head_dim && rope_dim.is_multiple_of(2),
        "Metal bonsai_full_attn requires even rope_dim <= head_dim ({rope_dim} vs {head_dim})"
    );
    ensure!(
        rope_freq_base.is_finite() && rope_freq_base > 0.0,
        "Metal bonsai_full_attn requires finite rope_freq_base > 0 (got {rope_freq_base})"
    );
    ensure!(
        rms_eps.is_finite() && rms_eps > 0.0,
        "Metal bonsai_full_attn requires finite rms_eps > 0 (got {rms_eps})"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_situ_glu_batch(
    k_used: usize,
    inter_dim: usize,
    situ_beta: f32,
    situ_linear_beta: f32,
) -> Result<()> {
    ensure!(
        k_used > 0 && inter_dim > 0,
        "Metal situ_glu_batch requires non-zero k_used ({k_used}) and inter_dim ({inter_dim})"
    );
    ensure!(
        situ_beta.is_finite() && situ_beta > 0.0,
        "Metal situ_glu_batch requires finite situ_beta > 0 (got {situ_beta})"
    );
    ensure!(
        situ_linear_beta.is_finite() && situ_linear_beta >= 0.0,
        "Metal situ_glu_batch requires finite situ_linear_beta >= 0 (got {situ_linear_beta})"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_moe_weighted_sum(dim: usize, k_used: usize) -> Result<()> {
    ensure!(dim > 0, "Metal moe_weighted_sum requires dim > 0");
    ensure!(
        (1..=1024).contains(&k_used),
        "Metal moe_weighted_sum requires 1 <= k_used <= 1024 (got {k_used})"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[allow(clippy::too_many_arguments)]
fn validate_flash_attn_decode(
    n_head: usize,
    n_head_kv: usize,
    head_dim: usize,
    start_pos: usize,
    end_pos: usize,
    kv_capacity: usize,
    scale: f32,
    logit_softcap: f32,
    label: &str,
) -> Result<()> {
    ensure!(
        n_head > 0 && n_head_kv > 0 && n_head.is_multiple_of(n_head_kv),
        "Metal {label} requires n_head ({n_head}) to be a positive multiple of n_head_kv ({n_head_kv})"
    );
    ensure!(
        head_dim > 0 && head_dim <= 512,
        "Metal {label} requires head_dim in 1..=512 (got {head_dim})"
    );
    ensure!(
        kv_capacity > 0,
        "Metal {label} requires kv_capacity > 0 (got 0)"
    );
    ensure!(
        start_pos < end_pos,
        "Metal {label} requires non-empty half-open range start_pos ({start_pos}) < end_pos ({end_pos})"
    );
    ensure!(
        end_pos - start_pos <= kv_capacity,
        "Metal {label} active window ({}) exceeds kv_capacity ({kv_capacity})",
        end_pos - start_pos
    );
    ensure!(
        scale.is_finite() && scale > 0.0,
        "Metal {label} requires finite scale > 0 (got {scale})"
    );
    ensure!(
        logit_softcap.is_finite(),
        "Metal {label} requires finite logit_softcap (got {logit_softcap})"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[allow(dead_code)]
fn validate_kv_write_q4_rot(
    n_head_kv: usize,
    head_dim: usize,
    kv_capacity: usize,
) -> Result<(usize, usize)> {
    let (padded, rot, _) = validate_kv_write_compressed(
        crate::engine::kv_cache::KvPrecision::RotatedQ4_0,
        n_head_kv,
        head_dim,
        kv_capacity,
    )?;
    Ok((padded, rot))
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_kv_write_compressed(
    precision: crate::engine::kv_cache::KvPrecision,
    n_head_kv: usize,
    head_dim: usize,
    kv_capacity: usize,
) -> Result<(usize, usize, u32)> {
    ensure!(
        n_head_kv > 0,
        "Metal kv_write_q4_rot requires n_head_kv > 0"
    );
    ensure!(
        head_dim > 0 && head_dim <= 512,
        "Metal kv_write_q4_rot requires head_dim in 1..=512 (got {head_dim})"
    );
    ensure!(
        kv_capacity > 0,
        "Metal kv_write_q4_rot requires kv_capacity > 0"
    );
    let kv_mode = metal_compressed_kv_mode(precision).ok_or_else(|| {
        anyhow::anyhow!("Metal compressed KV kernel requires GSQ or TurboQuant/Rotated KvPrecision, got {precision}")
    })?;
    let padded_head_dim = precision.padded_head_dim(head_dim);
    let rot_block_size = precision.rotation_block_size_for(head_dim);
    Ok((padded_head_dim, rot_block_size, kv_mode))
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
fn validate_kv_write_turboquant_k3v2(
    n_head_kv: usize,
    head_dim: usize,
    kv_capacity: usize,
) -> Result<(usize, usize)> {
    ensure!(
        n_head_kv > 0,
        "Metal kv_write_turboquant_k3v2 requires n_head_kv > 0"
    );
    ensure!(
        head_dim > 0 && head_dim <= 512,
        "Metal kv_write_turboquant_k3v2 requires head_dim in 1..=512 (got {head_dim})"
    );
    ensure!(
        kv_capacity > 0,
        "Metal kv_write_turboquant_k3v2 requires kv_capacity > 0"
    );
    let padded_head_dim = head_dim.div_ceil(64) * 64;
    let rot_block_size = crate::engine::kv_cache::KvPrecision::rotation_block_size(head_dim);
    Ok((padded_head_dim, rot_block_size))
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[allow(clippy::too_many_arguments)]
fn validate_gemma3_qkv_prep(
    n_head: usize,
    n_head_kv: usize,
    head_dim: usize,
    rope_dim: usize,
    rope_theta: f32,
    rope_scaling_factor: f32,
    kv_capacity: usize,
    rms_eps: f32,
) -> Result<()> {
    validate_bonsai_full_attn(n_head, n_head_kv, head_dim, rope_dim, rope_theta, rms_eps)?;
    ensure!(
        rope_scaling_factor.is_finite() && rope_scaling_factor > 0.0,
        "Metal gemma3_qkv_prep requires finite rope_scaling_factor > 0 (got {rope_scaling_factor})"
    );
    ensure!(
        kv_capacity > 0,
        "Metal gemma3_qkv_prep requires kv_capacity > 0"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_lfm3_shortconv(
    n_embd: usize,
    l_cache: usize,
    conv_cursor: u32,
    batch_size: usize,
) -> Result<()> {
    ensure!(n_embd > 0, "Metal lfm3_shortconv requires n_embd > 0");
    ensure!(
        l_cache > 1,
        "Metal lfm3_shortconv requires l_cache > 1 (got {l_cache})"
    );
    ensure!(
        batch_size > 0,
        "Metal lfm3_shortconv requires batch_size > 0"
    );
    let d_conv = l_cache - 1;
    ensure!(
        (conv_cursor as usize) < d_conv,
        "Metal lfm3_shortconv conv_cursor {conv_cursor} >= d_conv {d_conv}"
    );
    let weight_elems = l_cache
        .checked_mul(n_embd)
        .ok_or_else(|| anyhow::anyhow!("Metal lfm3_shortconv weight element count overflow"))?;
    ensure!(
        u32::try_from(weight_elems).is_ok(),
        "Metal lfm3_shortconv weight element count {weight_elems} exceeds u32::MAX"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[allow(clippy::too_many_arguments)]
fn validate_lfm3_qkv_prep(
    n_head: usize,
    n_head_kv: usize,
    head_dim: usize,
    rope_dim: usize,
    kv_capacity: usize,
    rms_eps: f32,
) -> Result<()> {
    ensure!(
        n_head > 0 && n_head_kv > 0 && n_head.is_multiple_of(n_head_kv),
        "Metal lfm3_qkv_prep requires n_head ({n_head}) to be a positive multiple of n_head_kv ({n_head_kv})"
    );
    ensure!(
        head_dim > 0 && head_dim <= 512 && head_dim.is_multiple_of(2),
        "Metal lfm3_qkv_prep requires even head_dim in 2..=512 (got {head_dim})"
    );
    ensure!(
        rope_dim > 0 && rope_dim <= head_dim && rope_dim.is_multiple_of(2),
        "Metal lfm3_qkv_prep requires even rope_dim in 2..={head_dim} (got {rope_dim})"
    );
    ensure!(
        kv_capacity > 0,
        "Metal lfm3_qkv_prep requires kv_capacity > 0"
    );
    ensure!(
        rms_eps.is_finite() && rms_eps > 0.0,
        "Metal lfm3_qkv_prep requires finite rms_eps > 0 (got {rms_eps})"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn validate_lfm3_head_gate(n_total_heads: usize, head_dim: usize) -> Result<()> {
    ensure!(
        n_total_heads > 0 && head_dim > 0,
        "Metal lfm3_head_sigmoid_gate requires non-zero n_total_heads ({n_total_heads}) and head_dim ({head_dim})"
    );
    let total = n_total_heads
        .checked_mul(head_dim)
        .ok_or_else(|| anyhow::anyhow!("Metal lfm3_head_sigmoid_gate element count overflow"))?;
    ensure!(
        u32::try_from(total).is_ok(),
        "Metal lfm3_head_sigmoid_gate element count {total} exceeds u32::MAX"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[allow(clippy::too_many_arguments)]
fn validate_multi_token_geometry(
    qtype: GgmlType,
    region_len: usize,
    byte_offset: usize,
    out_rows: usize,
    in_cols: usize,
    batch_size: usize,
    x_len: usize,
    out_len: usize,
) -> Result<(usize, usize, u32)> {
    ensure!(
        batch_size > 0,
        "Metal matvec_quant_multi_token requires batch_size > 0"
    );
    let expected_x = batch_size
        .checked_mul(in_cols)
        .ok_or_else(|| anyhow::anyhow!("Metal multi-token input length overflow"))?;
    let expected_out = batch_size
        .checked_mul(out_rows)
        .ok_or_else(|| anyhow::anyhow!("Metal multi-token output length overflow"))?;
    ensure!(
        x_len == expected_x,
        "Metal multi-token activation length {x_len} != batch_size * in_cols ({expected_x})"
    );
    ensure!(
        out_len == expected_out,
        "Metal multi-token output length {out_len} != batch_size * out_rows ({expected_out})"
    );
    validate_matvec_geometry(
        qtype,
        region_len,
        byte_offset,
        out_rows,
        in_cols,
        in_cols,
        out_rows,
    )
}

// ============================================================================
// Apple Silicon (macOS & iOS) Implementation: Pure-Rust ObjC / Metal FFI + MSL
// ============================================================================

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod imp {
    use std::collections::HashMap;
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::ptr::NonNull;
    use std::sync::{Arc, Mutex};

    use anyhow::{anyhow, bail, ensure, Context, Result};
    use tracing::{debug, info, warn};

    use super::{
        align_threadgroup_mem_16, enter_command_buffer_scope, is_gpu_backgrounded,
        kv_q2_rot_head_bytes, kv_turboquant_k3_head_bytes, validate_bonsai_full_attn,
        validate_dense_scalar_qtype, validate_device_max_tg_mem_bytes, validate_f16_buf_slice,
        validate_f32_buf_slice, validate_flash_attn_decode, validate_gate_mul, validate_gdn_conv1d,
        validate_gdn_recurrent, validate_gemma3_qkv_prep, validate_hadamard,
        validate_kv_write_compressed, validate_kv_write_turboquant_k3v2, validate_lfm3_head_gate,
        validate_lfm3_qkv_prep, validate_lfm3_shortconv, validate_matvec_geometry,
        validate_moe_weighted_sum, validate_multi_token_geometry, validate_rmsnorm,
        validate_situ_glu_batch, validate_u8_buf_slice, MetalDeviceInfo, MetalLifecycleError,
        MetalMatvecJob, MetalPod,
    };
    use crate::engine::gguf_preflight::GgmlType;
    use crate::engine::iq_lowbit::{IQ1S_GRID, IQ2S_GRID, IQ2XS_GRID, IQ2XXS_GRID, IQ3XXS_GRID};
    use crate::engine::k_quants::IQ3S_GRID;
    use crate::engine::kv_cache::KvPrecision;

    // ------------------------------------------------------------------------
    // Raw macOS Framework / libobjc FFI declarations (zero external crates)
    // ------------------------------------------------------------------------

    type ObjcId = *mut c_void;
    type ObjcSel = *mut c_void;

    const NIL: ObjcId = std::ptr::null_mut();

    /// `MTLResourceStorageModeShared` (`0 << 4`) with default CPU cache mode
    /// and default hazard tracking.
    const MTL_RESOURCE_STORAGE_MODE_SHARED: usize = 0;

    /// `MTLDispatchTypeConcurrent = 1` for parallel non-aliasing dispatches.
    const MTL_DISPATCH_TYPE_CONCURRENT: usize = 1;

    /// `MTLBarrierScopeBuffers = 1` for explicit compute buffer barriers.
    const MTL_BARRIER_SCOPE_BUFFERS: usize = 1;

    /// `MTLCommandBufferStatusCompleted = 4`.
    const MTL_CMD_BUF_STATUS_COMPLETED: usize = 4;

    /// `MTLGPUFamily` enum values from Apple `<Metal/MTLDevice.h>`.
    const MTL_GPU_FAMILY_APPLE7: isize = 1007;
    const MTL_GPU_FAMILY_APPLE8: isize = 1008;
    const MTL_GPU_FAMILY_APPLE9: isize = 1009;
    const MTL_GPU_FAMILY_METAL3: isize = 5001;
    const MTL_GPU_FAMILY_METAL4: isize = 5002;

    #[repr(C)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct MtlSize {
        width: usize,
        height: usize,
        depth: usize,
    }

    #[link(name = "Metal", kind = "framework")]
    extern "C" {
        fn MTLCreateSystemDefaultDevice() -> ObjcId;
    }

    #[link(name = "Foundation", kind = "framework")]
    extern "C" {}

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> ObjcId;
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_retain(obj: ObjcId) -> ObjcId;
        fn objc_release(obj: ObjcId);
    }

    extern "C" {
        fn getpagesize() -> i32;
    }

    /// RAII guard for Objective-C `NSAutoreleasePool` so temporary NSString,
    /// NSError, MTLCommandBuffer, and MTLComputeCommandEncoder objects never leak.
    struct AutoreleasePoolGuard {
        pool: *mut c_void,
    }

    impl AutoreleasePoolGuard {
        #[inline]
        fn new() -> Self {
            // SAFETY: Paired with `objc_autoreleasePoolPop` in `Drop`.
            let pool = unsafe { objc_autoreleasePoolPush() };
            Self { pool }
        }
    }

    impl Drop for AutoreleasePoolGuard {
        #[inline]
        fn drop(&mut self) {
            // SAFETY: `self.pool` came directly from `objc_autoreleasePoolPush`.
            unsafe { objc_autoreleasePoolPop(self.pool) };
        }
    }

    /// Owned (+1 retained) Objective-C object pointer that calls `objc_release`
    /// deterministically on `Drop`.
    struct OwnedObjc {
        ptr: NonNull<c_void>,
    }

    // SAFETY: Apple Metal core objects (`MTLDevice`, `MTLCommandQueue`,
    // `MTLLibrary`, `MTLComputePipelineState`, `MTLBuffer`) are thread-safe
    // per Apple's Metal Best Practices Guide. Mutable access to CPU-visible
    // buffer contents is serialized in Rust (`&mut` or `Mutex`).
    unsafe impl Send for OwnedObjc {}
    unsafe impl Sync for OwnedObjc {}

    impl OwnedObjc {
        /// Take ownership of a +1 retained object returned by `new*` / `MTLCreate*`.
        #[inline]
        unsafe fn from_owned(ptr: ObjcId) -> Option<Self> {
            NonNull::new(ptr).map(|ptr| Self { ptr })
        }

        /// Retain an autoreleased object pointer and take +1 ownership.
        #[inline]
        unsafe fn retain_from_autoreleased(ptr: ObjcId) -> Option<Self> {
            if ptr.is_null() {
                return None;
            }
            let retained = objc_retain(ptr);
            NonNull::new(retained).map(|ptr| Self { ptr })
        }

        #[inline]
        fn as_ptr(&self) -> ObjcId {
            self.ptr.as_ptr()
        }
    }

    impl Drop for OwnedObjc {
        #[inline]
        fn drop(&mut self) {
            // SAFETY: `self.ptr` holds a +1 retain count owned by this wrapper.
            unsafe { objc_release(self.ptr.as_ptr()) };
        }
    }

    #[inline]
    fn sel(name: &CStr) -> ObjcSel {
        // SAFETY: `name` is a valid NUL-terminated static C string.
        unsafe { sel_registerName(name.as_ptr()) }
    }

    #[inline]
    fn class(name: &CStr) -> ObjcId {
        // SAFETY: `name` is a valid NUL-terminated static C string.
        unsafe { objc_getClass(name.as_ptr()) }
    }

    // Non-variadic `objc_msgSend` trampolines (CRITICAL for ARM64 AAPCS64 ABI!).

    #[inline]
    unsafe fn msg_void_0(obj: ObjcId, s: ObjcSel) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s);
    }

    #[inline]
    unsafe fn msg_id_0(obj: ObjcId, s: ObjcSel) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_u64_0(obj: ObjcId, s: ObjcSel) -> u64 {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> u64 =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_usize_0(obj: ObjcId, s: ObjcSel) -> usize {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> usize =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_bool_0(obj: ObjcId, s: ObjcSel) -> bool {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s) != 0
    }

    #[inline]
    unsafe fn msg_bool_isize(obj: ObjcId, s: ObjcSel, arg: isize) -> bool {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, isize) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, arg) != 0
    }

    #[inline]
    unsafe fn msg_bool_sel(obj: ObjcId, s: ObjcSel, arg: ObjcSel) -> bool {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcSel) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, arg) != 0
    }

    #[inline]
    unsafe fn msg_cstr_0(obj: ObjcId, s: ObjcSel) -> *const c_char {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_ptr_0(obj: ObjcId, s: ObjcSel) -> *mut c_void {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_mtl_size_0(obj: ObjcId, s: ObjcSel) -> MtlSize {
        #[cfg(target_arch = "aarch64")]
        {
            let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> MtlSize =
                std::mem::transmute(objc_msgSend as *const ());
            f(obj, s)
        }
        #[cfg(target_arch = "x86_64")]
        {
            // On x86_64 SysV ABI, structs > 16 bytes (MtlSize is 24 bytes) use objc_msgSend_stret.
            let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> MtlSize =
                std::mem::transmute(objc_msgSend_stret as *const ());
            f(obj, s)
        }
    }

    #[inline]
    unsafe fn msg_id_cstr(obj: ObjcId, s: ObjcSel, cstr: *const c_char) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_char) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, cstr)
    }

    #[inline]
    unsafe fn msg_id_1id(obj: ObjcId, s: ObjcSel, a: ObjcId) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a)
    }

    #[inline]
    unsafe fn msg_id_id_err(obj: ObjcId, s: ObjcSel, a: ObjcId, err: *mut ObjcId) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId, *mut ObjcId) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a, err)
    }

    #[inline]
    unsafe fn msg_id_2id_err(
        obj: ObjcId,
        s: ObjcSel,
        a: ObjcId,
        b: ObjcId,
        err: *mut ObjcId,
    ) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId, ObjcId, *mut ObjcId) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a, b, err)
    }

    #[inline]
    unsafe fn msg_id_len_opts(obj: ObjcId, s: ObjcSel, len: usize, opts: usize) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize, usize) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, len, opts)
    }

    #[inline]
    unsafe fn msg_id_bytes_len_opts(
        obj: ObjcId,
        s: ObjcSel,
        bytes: *const c_void,
        len: usize,
        opts: usize,
    ) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_void, usize, usize) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, bytes, len, opts)
    }

    #[inline]
    unsafe fn msg_id_bytes_nocopy(
        obj: ObjcId,
        s: ObjcSel,
        bytes: *mut c_void,
        len: usize,
        opts: usize,
        dealloc: *mut c_void,
    ) -> ObjcId {
        let f: unsafe extern "C" fn(
            ObjcId,
            ObjcSel,
            *mut c_void,
            usize,
            usize,
            *mut c_void,
        ) -> ObjcId = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, bytes, len, opts, dealloc)
    }

    #[inline]
    unsafe fn msg_void_1id(obj: ObjcId, s: ObjcSel, a: ObjcId) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a);
    }

    #[inline]
    unsafe fn msg_void_buf_off_idx(
        obj: ObjcId,
        s: ObjcSel,
        buf: ObjcId,
        offset: usize,
        idx: usize,
    ) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId, usize, usize) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, buf, offset, idx);
    }

    #[inline]
    unsafe fn msg_void_bytes_len_idx(
        obj: ObjcId,
        s: ObjcSel,
        bytes: *const c_void,
        len: usize,
        idx: usize,
    ) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_void, usize, usize) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, bytes, len, idx);
    }

    #[inline]
    unsafe fn msg_id_usize(obj: ObjcId, s: ObjcSel, a: usize) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize) -> ObjcId =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a)
    }

    #[inline]
    unsafe fn msg_void_usize(obj: ObjcId, s: ObjcSel, a: usize) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a);
    }

    #[inline]
    unsafe fn msg_void_usize_usize(obj: ObjcId, s: ObjcSel, a: usize, b: usize) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize, usize) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a, b);
    }

    #[inline]
    unsafe fn msg_void_dispatch(obj: ObjcId, s: ObjcSel, grid: MtlSize, tg: MtlSize) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, MtlSize, MtlSize) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, grid, tg);
    }

    /// Create an autoreleased `NSString*` from a Rust `&str`.
    /// Must be called inside an active [`AutoreleasePoolGuard`].
    unsafe fn nsstring_from_str(s: &str) -> Result<ObjcId> {
        let cstr = CString::new(s).context("NSString source contains interior NUL byte")?;
        let ns_cls = class(c"NSString");
        ensure!(!ns_cls.is_null(), "NSString Objective-C class unavailable");
        let ns = msg_id_cstr(ns_cls, sel(c"stringWithUTF8String:"), cstr.as_ptr());
        ensure!(!ns.is_null(), "NSString::stringWithUTF8String returned nil");
        Ok(ns)
    }

    /// Convert an `NSString*` (valid in current autorelease pool) to a Rust `String`.
    unsafe fn nsstring_to_rust(ns: ObjcId) -> String {
        if ns.is_null() {
            return String::new();
        }
        let ptr = msg_cstr_0(ns, sel(c"UTF8String"));
        if ptr.is_null() {
            return String::new();
        }
        CStr::from_ptr(ptr).to_string_lossy().into_owned()
    }

    /// Extract `[NSError localizedDescription]` into a human-readable Rust `String`.
    unsafe fn nserror_to_string(err: ObjcId) -> String {
        if err.is_null() {
            return "unknown Metal error".to_string();
        }
        let desc = msg_id_0(err, sel(c"localizedDescription"));
        let text = nsstring_to_rust(desc);
        if text.is_empty() {
            "unknown Metal error".to_string()
        } else {
            text
        }
    }

    #[inline]
    fn host_page_size() -> usize {
        // SAFETY: `getpagesize()` is a pure POSIX/libSystem query.
        let p = unsafe { getpagesize() };
        if p > 0 {
            p as usize
        } else {
            16_384
        }
    }

    #[inline]
    fn align_up_usize(val: usize, align: usize) -> Option<usize> {
        debug_assert!(align.is_power_of_two());
        let mask = align - 1;
        val.checked_add(mask).map(|v| v & !mask)
    }

    #[inline]
    fn align_down_usize(val: usize, align: usize) -> usize {
        debug_assert!(align.is_power_of_two());
        val & !(align - 1)
    }

    // ------------------------------------------------------------------------
    // Cached Objective-C selectors (registered once per backend)
    // ------------------------------------------------------------------------

    struct MetalSelectors {
        command_buffer: ObjcSel,
        compute_command_encoder: ObjcSel,
        compute_command_encoder_with_dispatch_type: ObjcSel,
        memory_barrier_with_scope: ObjcSel,
        set_compute_pipeline_state: ObjcSel,
        set_buffer_offset_at_index: ObjcSel,
        set_bytes_length_at_index: ObjcSel,
        set_tg_mem_length_at_index: ObjcSel,
        dispatch_threadgroups: ObjcSel,
        end_encoding: ObjcSel,
        commit: ObjcSel,
        wait_until_completed: ObjcSel,
        status: ObjcSel,
        error: ObjcSel,
        new_buffer_with_length: ObjcSel,
        new_buffer_with_bytes: ObjcSel,
        new_buffer_nocopy: ObjcSel,
        contents: ObjcSel,
    }

    // SAFETY: Objective-C `SEL` handles are globally interned immutable pointers.
    unsafe impl Send for MetalSelectors {}
    unsafe impl Sync for MetalSelectors {}

    impl MetalSelectors {
        fn init() -> Self {
            Self {
                command_buffer: sel(c"commandBuffer"),
                compute_command_encoder: sel(c"computeCommandEncoder"),
                compute_command_encoder_with_dispatch_type: sel(
                    c"computeCommandEncoderWithDispatchType:",
                ),
                memory_barrier_with_scope: sel(c"memoryBarrierWithScope:"),
                set_compute_pipeline_state: sel(c"setComputePipelineState:"),
                set_buffer_offset_at_index: sel(c"setBuffer:offset:atIndex:"),
                set_bytes_length_at_index: sel(c"setBytes:length:atIndex:"),
                set_tg_mem_length_at_index: sel(c"setThreadgroupMemoryLength:atIndex:"),
                dispatch_threadgroups: sel(c"dispatchThreadgroups:threadsPerThreadgroup:"),
                end_encoding: sel(c"endEncoding"),
                commit: sel(c"commit"),
                wait_until_completed: sel(c"waitUntilCompleted"),
                status: sel(c"status"),
                error: sel(c"error"),
                new_buffer_with_length: sel(c"newBufferWithLength:options:"),
                new_buffer_with_bytes: sel(c"newBufferWithBytes:length:options:"),
                new_buffer_nocopy: sel(c"newBufferWithBytesNoCopy:length:options:deallocator:"),
                contents: sel(c"contents"),
            }
        }
    }

    // ------------------------------------------------------------------------
    // Uniform parameter structs (MUST match MSL structs byte-for-byte)
    // ------------------------------------------------------------------------

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MatvecParams {
        weight_byte_offset: u64,
        row_bytes: u64,
        out_rows: u32,
        in_cols: u32,
        n_blocks: u32,
        x_aligned16: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RmsNormParams {
        dim: u32,
        eps: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ElemParams {
        dim: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HadamardParams {
        dim: u32,
        block_size: u32,
        has_signs: u32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MatvecMultiTokenParams {
        weight_byte_offset: u64,
        row_bytes: u64,
        out_rows: u32,
        in_cols: u32,
        n_blocks: u32,
        batch_size: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RmsNormRegionParams {
        weight_byte_offset: u64,
        dim: u32,
        eps: f32,
        weight_type: u32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct GdnConv1dParams {
        weight_byte_offset: u64,
        conv_channels: u32,
        kernel_len: u32,
        conv_cursor: u32,
        weight_type: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct GdnRecurrentParams {
        ssm_a_byte_offset: u64,
        ssm_dt_bias_byte_offset: u64,
        ssm_norm_byte_offset: u64,
        num_k_heads: u32,
        num_v_heads: u32,
        key_dim: u32,
        val_dim: u32,
        rms_eps: f32,
        gdn_v_grouped: u32,
        ssm_a_type: u32,
        ssm_dt_bias_type: u32,
        ssm_norm_type: u32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BonsaiQkvPrepParams {
        q_norm_byte_offset: u64,
        k_norm_byte_offset: u64,
        n_head: u32,
        n_kv_heads: u32,
        head_dim: u32,
        rope_dim: u32,
        pos: u32,
        rms_eps: f32,
        neg_2_ln_base_over_rope_dim: f32,
        q_norm_type: u32,
        k_norm_type: u32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BonsaiFullAttnDecodeParams {
        n_head: u32,
        n_kv_heads: u32,
        head_dim: u32,
        pos: u32,
        attn_scale: f32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SituGluBatchParams {
        k_used: u32,
        inter_dim: u32,
        situ_beta: f32,
        inv_situ_beta: f32,
        situ_linear_beta: f32,
        inv_situ_linear_beta: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MoeWeightedSumParams {
        dim: u32,
        k_used: u32,
        has_shared: u32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FlashAttnDecodeParams {
        n_head: u32,
        n_head_kv: u32,
        head_dim: u32,
        padded_head_dim: u32,
        rot_block_size: u32,
        start_pos: u32,
        end_pos: u32,
        kv_capacity: u32,
        scale: f32,
        logit_softcap: f32,
        inv_logit_softcap: f32,
        has_gate: u32,
        kv_mode: u32,
        _pad0: u32,
        _pad1: u32,
        _pad2: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KvWriteQ4RotParams {
        n_head_kv: u32,
        head_dim: u32,
        padded_head_dim: u32,
        rot_block_size: u32,
        pos: u32,
        kv_capacity: u32,
        kv_mode: u32,
        _pad1: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct QkvPrepExtParams {
        q_norm_byte_offset: u64,
        k_norm_byte_offset: u64,
        n_head: u32,
        n_head_kv: u32,
        head_dim: u32,
        padded_head_dim: u32,
        rot_block_size: u32,
        rope_dim: u32,
        pos: u32,
        kv_capacity: u32,
        pos_scaled: f32,
        rms_eps: f32,
        neg_2_ln_base_over_rope_dim: f32,
        norm_weight_offset: f32,
        q_norm_type: u32,
        k_norm_type: u32,
        kv_mode: u32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct VecScaleParams {
        dim: u32,
        scale: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LogitSoftcapParams {
        dim: u32,
        cap: f32,
        inv_cap: f32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lfm3ShortConvParams {
        weight_byte_offset: u64,
        n_embd: u32,
        l_cache: u32,
        conv_cursor: u32,
        batch_size: u32,
        weight_type: u32,
        _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lfm3QkvPrepParams {
        q_norm_byte_offset: u64,
        k_norm_byte_offset: u64,
        n_head: u32,
        n_head_kv: u32,
        head_dim: u32,
        padded_head_dim: u32,
        rot_block_size: u32,
        rope_dim: u32,
        pos: u32,
        kv_capacity: u32,
        rms_eps: f32,
        q_norm_type: u32,
        k_norm_type: u32,
        kv_mode: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Lfm3HeadGateParams {
        n_total_heads: u32,
        head_dim: u32,
    }

    // ------------------------------------------------------------------------
    // Constant-cache LUT buffer layout (33 KiB total):
    // 6 IQ lattice grids. All offsets are 1024-byte aligned (>= Metal's 256B
    // constant alignment).
    // ------------------------------------------------------------------------

    const IQ_OFF_IQ3S: usize = 0; // 512 * 4 = 2048 B
    const IQ_OFF_IQ3XXS: usize = IQ_OFF_IQ3S + 512 * 4; // 256 * 4 = 1024 B (offset 2048)
    const IQ_OFF_IQ2XXS: usize = IQ_OFF_IQ3XXS + 256 * 4; // 256 * 8 = 2048 B (offset 3072)
    const IQ_OFF_IQ2XS: usize = IQ_OFF_IQ2XXS + 256 * 8; // 512 * 8 = 4096 B (offset 5120)
    const IQ_OFF_IQ2S: usize = IQ_OFF_IQ2XS + 512 * 8; // 1024 * 8 = 8192 B (offset 9216)
    const IQ_OFF_IQ1S: usize = IQ_OFF_IQ2S + 1024 * 8; // 2048 * 8 = 16384 B (offset 17408)
    const IQ_TOTAL_BYTES: usize = IQ_OFF_IQ1S + 2048 * 8; // 33792 B

    fn iq_codebook_offset(qtype: GgmlType) -> Option<usize> {
        match qtype {
            GgmlType::Iq3S => Some(IQ_OFF_IQ3S),
            GgmlType::Iq3Xxs => Some(IQ_OFF_IQ3XXS),
            GgmlType::Iq2Xxs => Some(IQ_OFF_IQ2XXS),
            GgmlType::Iq2Xs => Some(IQ_OFF_IQ2XS),
            GgmlType::Iq2S => Some(IQ_OFF_IQ2S),
            GgmlType::Iq1S | GgmlType::Iq1M => Some(IQ_OFF_IQ1S),
            _ => None,
        }
    }

    // ------------------------------------------------------------------------
    // MetalBuffer: Unified Shared Memory (`MTLResourceStorageModeShared`)
    // ------------------------------------------------------------------------

    /// An Apple Metal `MTLBuffer` backed by unified shared memory
    /// (`MTLResourceStorageModeShared`), allowing zero-copy CPU and GPU access.
    pub struct MetalBuffer {
        raw: OwnedObjc,
        contents: *mut u8,
        byte_len: usize,
        zero_copy: bool,
        writable: bool,
    }

    // SAFETY: `MTLBuffer` is thread-safe; Rust `&self`/`&mut self` enforces
    // aliasing rules on the CPU-mapped `contents` pointer.
    unsafe impl Send for MetalBuffer {}
    unsafe impl Sync for MetalBuffer {}

    impl MetalBuffer {
        fn new_shared(device: ObjcId, sels: &MetalSelectors, byte_len: usize) -> Result<Self> {
            let alloc_len = byte_len.max(16);
            let _pool = AutoreleasePoolGuard::new();
            // SAFETY: Valid `MTLDevice` and selector; returns +1 retained `MTLBuffer`.
            let raw_ptr = unsafe {
                msg_id_len_opts(
                    device,
                    sels.new_buffer_with_length,
                    alloc_len,
                    MTL_RESOURCE_STORAGE_MODE_SHARED,
                )
            };
            let raw = unsafe { OwnedObjc::from_owned(raw_ptr) }
                .ok_or_else(|| anyhow!("Metal newBufferWithLength:{alloc_len} returned nil"))?;
            let contents = unsafe { msg_ptr_0(raw.as_ptr(), sels.contents) }.cast::<u8>();
            ensure!(
                !contents.is_null(),
                "Metal shared buffer contents pointer was null"
            );
            Ok(Self {
                raw,
                contents,
                byte_len,
                zero_copy: false,
                writable: true,
            })
        }

        fn new_shared_copy(
            device: ObjcId,
            sels: &MetalSelectors,
            src: *const u8,
            byte_len: usize,
        ) -> Result<Self> {
            ensure!(byte_len > 0, "cannot create zero-length copied MetalBuffer");
            let _pool = AutoreleasePoolGuard::new();
            // SAFETY: Caller verified `src` points to `byte_len` readable bytes.
            let raw_ptr = unsafe {
                msg_id_bytes_len_opts(
                    device,
                    sels.new_buffer_with_bytes,
                    src.cast::<c_void>(),
                    byte_len,
                    MTL_RESOURCE_STORAGE_MODE_SHARED,
                )
            };
            let raw = unsafe { OwnedObjc::from_owned(raw_ptr) }.ok_or_else(|| {
                anyhow!("Metal newBufferWithBytes:length:{byte_len} returned nil")
            })?;
            let contents = unsafe { msg_ptr_0(raw.as_ptr(), sels.contents) }.cast::<u8>();
            ensure!(
                !contents.is_null(),
                "Metal copied shared buffer contents pointer was null"
            );
            Ok(Self {
                raw,
                contents,
                byte_len,
                zero_copy: false,
                writable: true,
            })
        }

        /// Attempt zero-copy UMA wrapping of a page-aligned host mapping
        /// (`mmap` or page-aligned whole-page allocation). Returns `None` if
        /// alignment preconditions fail or the OS rejects `newBufferWithBytesNoCopy`.
        ///
        /// # Safety
        /// `ptr` must be page-aligned and the entire OS-mapped page-rounded range
        /// `[ptr .. ptr + page_aligned_len)` (which may extend past `logical_len`
        /// to the end of the final VM page) must remain mapped, readable, and
        /// immutable for the entire lifetime of the returned [`MetalBuffer`].
        unsafe fn try_wrap_nocopy(
            device: ObjcId,
            sels: &MetalSelectors,
            ptr: *const u8,
            logical_len: usize,
            page_aligned_len: usize,
        ) -> Option<Self> {
            let page_size = host_page_size();
            if !(ptr as usize).is_multiple_of(page_size)
                || page_aligned_len == 0
                || !page_aligned_len.is_multiple_of(page_size)
                || page_aligned_len < logical_len
            {
                return None;
            }
            let _pool = AutoreleasePoolGuard::new();
            let raw_ptr = msg_id_bytes_nocopy(
                device,
                sels.new_buffer_nocopy,
                ptr as *mut c_void,
                page_aligned_len,
                MTL_RESOURCE_STORAGE_MODE_SHARED,
                NIL,
            );
            let raw = OwnedObjc::from_owned(raw_ptr)?;
            let contents = msg_ptr_0(raw.as_ptr(), sels.contents).cast::<u8>();
            if contents.is_null() {
                return None;
            }
            Some(Self {
                raw,
                contents,
                byte_len: logical_len,
                zero_copy: true,
                writable: false,
            })
        }

        #[inline]
        fn as_mtl_ptr(&self) -> ObjcId {
            self.raw.as_ptr()
        }

        /// Logical byte length of this buffer.
        #[inline]
        pub fn byte_len(&self) -> usize {
            self.byte_len
        }

        /// True when backed directly by a zero-copy `newBufferWithBytesNoCopy` UMA mapping.
        #[inline]
        pub fn is_zero_copy(&self) -> bool {
            self.zero_copy
        }

        /// Read-only CPU view of the shared unified memory buffer.
        #[inline]
        pub fn as_bytes(&self) -> &[u8] {
            if self.byte_len == 0 {
                return &[];
            }
            // SAFETY: `self.contents` is valid for `self.byte_len` bytes while `self` is alive.
            unsafe { std::slice::from_raw_parts(self.contents, self.byte_len) }
        }

        /// Mutable CPU view of a writable shared unified memory buffer.
        #[inline]
        pub fn as_bytes_mut(&mut self) -> Result<&mut [u8]> {
            ensure!(
                self.writable,
                "cannot mutably borrow a read-only zero-copy Metal weight buffer"
            );
            if self.byte_len == 0 {
                return Ok(&mut []);
            }
            // SAFETY: `self` is uniquely borrowed and `self.writable` is true.
            Ok(unsafe { std::slice::from_raw_parts_mut(self.contents, self.byte_len) })
        }

        /// Typed immutable view (e.g. `as_slice::<f32>()`) with zero CPU-GPU copy.
        pub fn as_slice<T: MetalPod>(&self) -> Result<&[T]> {
            let elem_size = std::mem::size_of::<T>();
            let elem_align = std::mem::align_of::<T>();
            ensure!(elem_size > 0, "zero-sized element type not supported");
            ensure!(
                (self.contents as usize).is_multiple_of(elem_align),
                "MetalBuffer contents pointer is not aligned to {elem_align} bytes"
            );
            ensure!(
                self.byte_len.is_multiple_of(elem_size),
                "MetalBuffer byte_len {} is not a multiple of element size {elem_size}",
                self.byte_len
            );
            let count = self.byte_len / elem_size;
            if count == 0 {
                return Ok(&[]);
            }
            // SAFETY: `T: MetalPod` is sealed to primitive numeric types with all bit patterns
            // valid and no padding bytes; alignment and bounds are validated immediately above.
            Ok(unsafe { std::slice::from_raw_parts(self.contents.cast::<T>(), count) })
        }

        /// Typed mutable view (e.g. `as_mut_slice::<f32>()`) with zero CPU-GPU copy.
        pub fn as_mut_slice<T: MetalPod>(&mut self) -> Result<&mut [T]> {
            ensure!(
                self.writable,
                "cannot mutably borrow a read-only zero-copy Metal weight buffer"
            );
            let elem_size = std::mem::size_of::<T>();
            let elem_align = std::mem::align_of::<T>();
            ensure!(elem_size > 0, "zero-sized element type not supported");
            ensure!(
                (self.contents as usize).is_multiple_of(elem_align),
                "MetalBuffer contents pointer is not aligned to {elem_align} bytes"
            );
            ensure!(
                self.byte_len.is_multiple_of(elem_size),
                "MetalBuffer byte_len {} is not a multiple of element size {elem_size}",
                self.byte_len
            );
            let count = self.byte_len / elem_size;
            if count == 0 {
                return Ok(&mut []);
            }
            // SAFETY: `T: MetalPod` is sealed to primitive numeric types with all bit patterns
            // valid and no padding bytes; alignment, bounds, writability, and unique borrow
            // are validated above.
            Ok(unsafe { std::slice::from_raw_parts_mut(self.contents.cast::<T>(), count) })
        }
    }

    // ------------------------------------------------------------------------
    // MetalWeightRegion: Zero-copy GGUF mmap base mapping (with chunking)
    // ------------------------------------------------------------------------

    struct WeightChunk {
        start_offset: usize,
        logical_len: usize,
        buffer: MetalBuffer,
    }

    /// A GGUF weight file or contiguous tensor slab registered with the Metal GPU.
    ///
    /// On Apple Silicon, a page-aligned `mmap` (such as `GgufModelFile::raw_bytes()`)
    /// is wrapped once via `newBufferWithBytesNoCopy` into one or more chunks up to
    /// `device.maxBufferLength`, giving every tensor inside the file zero-copy GPU
    /// access via its 64-bit byte offset.
    pub struct MetalWeightRegion {
        chunks: Vec<WeightChunk>,
        total_len: usize,
        zero_copy: bool,
        page_size: usize,
    }

    impl MetalWeightRegion {
        /// Total logical byte length of the registered weight region.
        #[inline]
        pub fn byte_len(&self) -> usize {
            self.total_len
        }

        /// True if ALL chunks are mapped zero-copy directly from host UMA pages
        /// (zero bytes duplicated).
        #[inline]
        pub fn is_zero_copy(&self) -> bool {
            self.zero_copy
        }

        /// Number of underlying `MTLBuffer` chunks (1 for models <= `maxBufferLength`).
        #[inline]
        pub fn chunk_count(&self) -> usize {
            self.chunks.len()
        }

        /// Host VM page size used for zero-copy alignment (16,384 B on Apple Silicon).
        #[inline]
        pub fn page_size(&self) -> usize {
            self.page_size
        }

        /// Resolve `(buffer, local_byte_offset)` for a contiguous tensor range
        /// `[byte_offset .. byte_offset + byte_len)`.
        fn resolve_slice(
            &self,
            byte_offset: usize,
            byte_len: usize,
        ) -> Result<(&MetalBuffer, u64)> {
            let end = byte_offset
                .checked_add(byte_len)
                .ok_or_else(|| anyhow!("weight slice offset overflow"))?;
            ensure!(
                end <= self.total_len,
                "weight slice [{byte_offset}..{end}] out of bounds (region len={})",
                self.total_len
            );
            for chunk in &self.chunks {
                let chunk_end = chunk.start_offset + chunk.logical_len;
                if byte_offset >= chunk.start_offset && end <= chunk_end {
                    let local_off = (byte_offset - chunk.start_offset) as u64;
                    return Ok((&chunk.buffer, local_off));
                }
            }
            bail!(
                "weight slice [{byte_offset}..{end}] straddles a Metal maxBufferLength chunk boundary"
            )
        }
    }

    // ------------------------------------------------------------------------
    // Reusable scratch staging pool for slice-based convenience APIs
    // ------------------------------------------------------------------------

    struct ScratchPool {
        x_buf: Option<MetalBuffer>,
        aux_buf: Option<MetalBuffer>,
        out_buf: Option<MetalBuffer>,
    }

    impl ScratchPool {
        fn new() -> Self {
            Self {
                x_buf: None,
                aux_buf: None,
                out_buf: None,
            }
        }

        fn ensure_buf<'a>(
            slot: &'a mut Option<MetalBuffer>,
            device: ObjcId,
            sels: &MetalSelectors,
            min_bytes: usize,
        ) -> Result<&'a mut MetalBuffer> {
            let need_realloc = match slot {
                Some(b) => b.byte_len() < min_bytes,
                None => true,
            };
            if need_realloc {
                // Round up to next 4 KiB multiple (at least 16 KiB) to avoid frequent reallocs.
                let cap = align_up_usize(min_bytes.max(16_384), 4096).unwrap_or(min_bytes);
                *slot = Some(MetalBuffer::new_shared(device, sels, cap)?);
            }
            Ok(slot.as_mut().expect("just initialized"))
        }
    }

    // ------------------------------------------------------------------------
    // Pipeline dispatch geometry table
    // ------------------------------------------------------------------------

    /// Per-kernel compute pipeline state and threadgroup dispatch geometry, lazily compiled
    /// on first dispatch and cached lock-free via `OnceLock` so mobile startup only compiles
    /// the kernels actually executed by the loaded model (e.g. `IQ4_XS`/`MXFP4` instead of
    /// all 65 desktop+mobile kernels).
    struct LazyKernelPipeline {
        fn_name: &'static str,
        pso: std::sync::OnceLock<OwnedObjc>,
        /// Threads per threadgroup (multiple of 32 = simdgroup width).
        tg_threads: usize,
        /// Output rows computed per threadgroup (`NSG * NR`).
        rows_per_tg: usize,
    }

    impl LazyKernelPipeline {
        fn new(fn_name: &'static str, tg_threads: usize, rows_per_tg: usize) -> Self {
            Self {
                fn_name,
                pso: std::sync::OnceLock::new(),
                tg_threads,
                rows_per_tg,
            }
        }

        #[inline]
        fn get_or_compile(&self, device: ObjcId, library: ObjcId) -> Result<ObjcId> {
            if let Some(pso) = self.pso.get() {
                return Ok(pso.as_ptr());
            }
            let pso = build_pipeline(device, library, self.fn_name)?;
            validate_pso_geometry(&pso, self.fn_name, self.tg_threads, true)?;
            let ptr = pso.as_ptr();
            match self.pso.set(pso) {
                Ok(()) => Ok(ptr),
                Err(_) => Ok(self
                    .pso
                    .get()
                    .expect("lazy Metal matvec PSO initialized by racing thread")
                    .as_ptr()),
            }
        }
    }

    /// Lazily compiled auxiliary `MTLComputePipelineState` + validated `maxTotalThreadsPerThreadgroup`.
    struct LazyPso {
        fn_name: &'static str,
        min_tg_threads: usize,
        require_simd32: bool,
        cell: std::sync::OnceLock<(OwnedObjc, usize)>,
    }

    impl LazyPso {
        fn new(fn_name: &'static str, min_tg_threads: usize, require_simd32: bool) -> Self {
            Self {
                fn_name,
                min_tg_threads,
                require_simd32,
                cell: std::sync::OnceLock::new(),
            }
        }

        #[inline]
        fn get_or_compile(&self, device: ObjcId, library: ObjcId) -> Result<(ObjcId, usize)> {
            if let Some((pso, max_tg)) = self.cell.get() {
                return Ok((pso.as_ptr(), *max_tg));
            }
            let pso = build_pipeline(device, library, self.fn_name)?;
            let max_tg = validate_pso_geometry(
                &pso,
                self.fn_name,
                self.min_tg_threads,
                self.require_simd32,
            )?;
            let ptr = pso.as_ptr();
            match self.cell.set((pso, max_tg)) {
                Ok(()) => Ok((ptr, max_tg)),
                Err(_) => {
                    let (existing, existing_max_tg) = self
                        .cell
                        .get()
                        .expect("lazy Metal aux PSO initialized by racing thread");
                    Ok((existing.as_ptr(), *existing_max_tg))
                }
            }
        }
    }

    // ------------------------------------------------------------------------
    // MetalBatchEncoder: Multi-op single-command-buffer GPU pipeline builder
    // ------------------------------------------------------------------------

    /// Encodes multiple quantized matvecs and elementwise/Hadamard ops into ONE
    /// `MTLCommandBuffer`, committing and synchronizing once via
    /// [`Self::commit_and_wait`].
    pub struct MetalBatchEncoder<'a> {
        backend: &'a MetalBackendInner,
        cmd_buf: OwnedObjc,
        encoder: Option<OwnedObjc>,
        dispatches: usize,
    }

    impl<'a> MetalBatchEncoder<'a> {
        /// Number of compute dispatches encoded so far.
        #[inline]
        pub fn dispatch_count(&self) -> usize {
            self.dispatches
        }

        /// Insert a compute buffer memory barrier (`MTLBarrierScopeBuffers`)
        /// inside a concurrent batch encoder between producer and consumer stages.
        pub fn memory_barrier(&mut self) -> Result<()> {
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            // SAFETY: Valid active compute command encoder.
            unsafe {
                msg_void_usize(
                    enc,
                    self.backend.sels.memory_barrier_with_scope,
                    MTL_BARRIER_SCOPE_BUFFERS,
                );
            }
            Ok(())
        }

        /// Encode `out[r] = dot(W[r], x)` directly on GPU-accessible unified buffers.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_matvec_quant(
            &mut self,
            qtype: GgmlType,
            region: &MetalWeightRegion,
            weight_byte_offset: usize,
            out_rows: usize,
            in_cols: usize,
            x: &MetalBuffer,
            x_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
        ) -> Result<()> {
            let x_need = in_cols
                .checked_mul(4)
                .and_then(|n| x_byte_offset.checked_add(n))
                .ok_or_else(|| anyhow!("x buffer offset overflow"))?;
            let out_need = out_rows
                .checked_mul(4)
                .and_then(|n| out_byte_offset.checked_add(n))
                .ok_or_else(|| anyhow!("out buffer offset overflow"))?;
            ensure!(
                x_need <= x.byte_len(),
                "x buffer slice [{x_byte_offset}..{x_need}] exceeds buffer length {}",
                x.byte_len()
            );
            ensure!(
                out_need <= out.byte_len(),
                "out buffer slice [{out_byte_offset}..{out_need}] exceeds buffer length {}",
                out.byte_len()
            );
            ensure!(
                x_byte_offset.is_multiple_of(4) && out_byte_offset.is_multiple_of(4),
                "x and out byte offsets must be 4-byte aligned"
            );

            let (row_bytes, total_w_bytes, n_blocks) = validate_matvec_geometry(
                qtype,
                region.byte_len(),
                weight_byte_offset,
                out_rows,
                in_cols,
                in_cols,
                out_rows,
            )?;
            let (w_buf, local_w_offset) =
                region.resolve_slice(weight_byte_offset, total_w_bytes)?;
            let (pipe_pso, pipe_tg_threads, pipe_rows_per_tg) =
                self.backend.matvec_pipeline(qtype)?;
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();

            let params = MatvecParams {
                weight_byte_offset: local_w_offset,
                row_bytes: row_bytes as u64,
                out_rows: u32::try_from(out_rows).context("out_rows exceeds u32::MAX")?,
                in_cols: u32::try_from(in_cols).context("in_cols exceeds u32::MAX")?,
                n_blocks,
                x_aligned16: u32::from(x_byte_offset.is_multiple_of(16)),
            };

            let grid_x = out_rows.div_ceil(pipe_rows_per_tg);
            let grid = MtlSize {
                width: grid_x,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: pipe_tg_threads,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;

            // SAFETY: All Metal handles are retained and alive; offsets/sizes validated above.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pipe_pso);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    w_buf.as_mtl_ptr(),
                    0,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    x.as_mtl_ptr(),
                    x_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    2,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const MatvecParams).cast::<c_void>(),
                    std::mem::size_of::<MatvecParams>(),
                    3,
                );
                if let Some(cb_off) = iq_codebook_offset(qtype) {
                    msg_void_buf_off_idx(
                        enc,
                        sels.set_buffer_offset_at_index,
                        self.backend.iq_codebooks.as_mtl_ptr(),
                        cb_off,
                        4,
                    );
                }
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode `out[i] = x[i] * rsqrt(mean(x^2) + eps) * weight[i]`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm(
            &mut self,
            x: &MetalBuffer,
            x_byte_offset: usize,
            weight: &MetalBuffer,
            weight_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
            eps: f32,
        ) -> Result<()> {
            validate_rmsnorm(dim, dim, dim, eps)?;
            validate_f32_buf_slice(x.byte_len(), x_byte_offset, dim, "rmsnorm x")?;
            validate_f32_buf_slice(weight.byte_len(), weight_byte_offset, dim, "rmsnorm weight")?;
            validate_f32_buf_slice(out.byte_len(), out_byte_offset, dim, "rmsnorm out")?;
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = RmsNormParams {
                dim: u32::try_from(dim).context("rmsnorm dim exceeds u32::MAX")?,
                eps,
            };
            let sels = &self.backend.sels;
            let grid = MtlSize {
                width: 1,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(
                    enc,
                    sels.set_compute_pipeline_state,
                    self.backend.pso_rmsnorm.as_ptr(),
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    x.as_mtl_ptr(),
                    x_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    weight.as_mtl_ptr(),
                    weight_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    2,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const RmsNormParams).cast::<c_void>(),
                    std::mem::size_of::<RmsNormParams>(),
                    3,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode batched `out[t*dim + i] = x[t*dim + i] * rsqrt(mean(x_t^2) + eps) * weight[i]`
        /// across `batch_size` contiguous tokens in ONE threadgroup-grid dispatch.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm_region_batch(
            &mut self,
            x: &MetalBuffer,
            x_byte_offset: usize,
            weight_region: &MetalWeightRegion,
            weight_byte_offset: usize,
            weight_qtype: GgmlType,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
            batch_size: usize,
            eps: f32,
        ) -> Result<()> {
            if batch_size == 0 {
                return Ok(());
            }
            validate_rmsnorm(dim, dim, dim, eps)?;
            let total_elems = batch_size
                .checked_mul(dim)
                .ok_or_else(|| anyhow!("rmsnorm_region_batch element count overflow"))?;
            let (weight_type, elem_bytes) =
                validate_dense_scalar_qtype(weight_qtype, "rmsnorm_region_batch")?;
            validate_f32_buf_slice(
                x.byte_len(),
                x_byte_offset,
                total_elems,
                "rmsnorm_region_batch x",
            )?;
            validate_f32_buf_slice(
                out.byte_len(),
                out_byte_offset,
                total_elems,
                "rmsnorm_region_batch out",
            )?;
            let w_bytes = dim
                .checked_mul(elem_bytes)
                .ok_or_else(|| anyhow!("rmsnorm_region_batch weight byte length overflow"))?;
            let (w_buf, local_w_off) = weight_region.resolve_slice(weight_byte_offset, w_bytes)?;
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = RmsNormRegionParams {
                weight_byte_offset: local_w_off,
                dim: u32::try_from(dim).context("rmsnorm_region_batch dim exceeds u32::MAX")?,
                eps,
                weight_type,
                _pad: 0,
            };
            let sels = &self.backend.sels;
            let grid = MtlSize {
                width: batch_size,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            let pso_rmsnorm_region = self.backend.get_pso(&self.backend.pso_rmsnorm_region)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_rmsnorm_region);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    x.as_mtl_ptr(),
                    x_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    w_buf.as_mtl_ptr(),
                    0,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    2,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const RmsNormRegionParams).cast::<c_void>(),
                    std::mem::size_of::<RmsNormRegionParams>(),
                    3,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode `out[i] = x[i] * rsqrt(mean(x^2) + eps) * weight[i]`, reading
        /// norm weights (`F32`, `F16`, or `BF16`) directly from a zero-copy
        /// [`MetalWeightRegion`] without uploading separate weight buffers.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm_region(
            &mut self,
            x: &MetalBuffer,
            x_byte_offset: usize,
            weight_region: &MetalWeightRegion,
            weight_byte_offset: usize,
            weight_qtype: GgmlType,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
            eps: f32,
        ) -> Result<()> {
            validate_rmsnorm(dim, dim, dim, eps)?;
            let (weight_type, elem_bytes) =
                validate_dense_scalar_qtype(weight_qtype, "rmsnorm_region")?;
            validate_f32_buf_slice(x.byte_len(), x_byte_offset, dim, "rmsnorm_region x")?;
            validate_f32_buf_slice(out.byte_len(), out_byte_offset, dim, "rmsnorm_region out")?;
            let w_bytes = dim
                .checked_mul(elem_bytes)
                .ok_or_else(|| anyhow!("rmsnorm_region weight byte length overflow"))?;
            let (w_buf, local_w_off) = weight_region.resolve_slice(weight_byte_offset, w_bytes)?;
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = RmsNormRegionParams {
                weight_byte_offset: local_w_off,
                dim: u32::try_from(dim).context("rmsnorm_region dim exceeds u32::MAX")?,
                eps,
                weight_type,
                _pad: 0,
            };
            let sels = &self.backend.sels;
            let grid = MtlSize {
                width: 1,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            let pso_rmsnorm_region = self.backend.get_pso(&self.backend.pso_rmsnorm_region)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_rmsnorm_region);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    x.as_mtl_ptr(),
                    x_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    w_buf.as_mtl_ptr(),
                    0,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    2,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const RmsNormRegionParams).cast::<c_void>(),
                    std::mem::size_of::<RmsNormRegionParams>(),
                    3,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Gemma 3 unit-offset RMSNorm (`x[i] * inv_rms * (1.0 + w[i])`)
        /// reading dense (`F32`, `F16`, or `BF16`) norm weights directly from a
        /// zero-copy [`MetalWeightRegion`].
        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm_unit_offset_region(
            &mut self,
            x: &MetalBuffer,
            x_byte_offset: usize,
            weight_region: &MetalWeightRegion,
            weight_byte_offset: usize,
            weight_qtype: GgmlType,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
            eps: f32,
        ) -> Result<()> {
            validate_rmsnorm(dim, dim, dim, eps)?;
            let (weight_type, elem_bytes) =
                validate_dense_scalar_qtype(weight_qtype, "rmsnorm_unit_offset_region")?;
            validate_f32_buf_slice(
                x.byte_len(),
                x_byte_offset,
                dim,
                "rmsnorm_unit_offset_region x",
            )?;
            validate_f32_buf_slice(
                out.byte_len(),
                out_byte_offset,
                dim,
                "rmsnorm_unit_offset_region out",
            )?;
            let w_bytes = dim
                .checked_mul(elem_bytes)
                .ok_or_else(|| anyhow!("rmsnorm_unit_offset_region weight byte length overflow"))?;
            let (w_buf, local_w_off) = weight_region.resolve_slice(weight_byte_offset, w_bytes)?;
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = RmsNormRegionParams {
                weight_byte_offset: local_w_off,
                dim: u32::try_from(dim)
                    .context("rmsnorm_unit_offset_region dim exceeds u32::MAX")?,
                eps,
                weight_type,
                _pad: 0,
            };
            let sels = &self.backend.sels;
            let grid = MtlSize {
                width: 1,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            let pso_rmsnorm_unit = self
                .backend
                .get_pso(&self.backend.pso_rmsnorm_unit_offset_region)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_rmsnorm_unit);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    x.as_mtl_ptr(),
                    x_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    w_buf.as_mtl_ptr(),
                    0,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    2,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const RmsNormRegionParams).cast::<c_void>(),
                    std::mem::size_of::<RmsNormRegionParams>(),
                    3,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode in-place vector scaling `buf[i] *= scale` (e.g. Gemma 3
        /// embedding `sqrt(n_embd)` scaling).
        pub fn encode_vec_scale_inplace(
            &mut self,
            buf: &MetalBuffer,
            byte_offset: usize,
            len: usize,
            scale: f32,
        ) -> Result<()> {
            ensure!(
                scale.is_finite(),
                "Metal vec_scale_inplace requires finite scale (got {scale})"
            );
            validate_f32_buf_slice(buf.byte_len(), byte_offset, len, "vec_scale_inplace")?;
            if len == 0 {
                return Ok(());
            }
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = VecScaleParams {
                dim: u32::try_from(len).context("vec_scale_inplace len exceeds u32::MAX")?,
                scale,
            };
            let sels = &self.backend.sels;
            let tg_w = 256usize;
            let grid = MtlSize {
                width: len.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let pso_vec_scale = self.backend.get_pso(&self.backend.pso_vec_scale_inplace)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_vec_scale);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    buf.as_mtl_ptr(),
                    byte_offset,
                    0,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const VecScaleParams).cast::<c_void>(),
                    std::mem::size_of::<VecScaleParams>(),
                    1,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode scaled residual accumulation `dst[i] += src[i] * scale`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_scale_and_add_residual(
            &mut self,
            dst: &MetalBuffer,
            dst_byte_offset: usize,
            src: &MetalBuffer,
            src_byte_offset: usize,
            len: usize,
            scale: f32,
        ) -> Result<()> {
            ensure!(
                scale.is_finite(),
                "Metal scale_and_add_residual requires finite scale (got {scale})"
            );
            validate_f32_buf_slice(
                dst.byte_len(),
                dst_byte_offset,
                len,
                "scale_and_add_residual dst",
            )?;
            validate_f32_buf_slice(
                src.byte_len(),
                src_byte_offset,
                len,
                "scale_and_add_residual src",
            )?;
            if len == 0 {
                return Ok(());
            }
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = VecScaleParams {
                dim: u32::try_from(len).context("scale_and_add_residual len exceeds u32::MAX")?,
                scale,
            };
            let sels = &self.backend.sels;
            let tg_w = 256usize;
            let grid = MtlSize {
                width: len.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let pso_scale_add = self.backend.get_pso(&self.backend.pso_scale_add_residual)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_scale_add);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    dst.as_mtl_ptr(),
                    dst_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    src.as_mtl_ptr(),
                    src_byte_offset,
                    1,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const VecScaleParams).cast::<c_void>(),
                    std::mem::size_of::<VecScaleParams>(),
                    2,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode in-place final logit softcapping `logits[i] = cap * tanh(logits[i] / cap)`
        /// (no-op when `cap <= 0.0`, matching `native_gemma3.rs`).
        pub fn encode_logit_softcap(
            &mut self,
            logits: &MetalBuffer,
            logits_byte_offset: usize,
            len: usize,
            cap: f32,
        ) -> Result<()> {
            ensure!(
                cap.is_finite(),
                "Metal logit_softcap requires finite cap (got {cap})"
            );
            validate_f32_buf_slice(logits.byte_len(), logits_byte_offset, len, "logit_softcap")?;
            if len == 0 || cap <= 0.0 {
                return Ok(());
            }
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = LogitSoftcapParams {
                dim: u32::try_from(len).context("logit_softcap len exceeds u32::MAX")?,
                cap,
                inv_cap: 1.0f32 / cap,
                _pad: 0,
            };
            let sels = &self.backend.sels;
            let tg_w = 256usize;
            let grid = MtlSize {
                width: len.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let pso_softcap = self.backend.get_pso(&self.backend.pso_logit_softcap)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_softcap);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    logits.as_mtl_ptr(),
                    logits_byte_offset,
                    0,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const LogitSoftcapParams).cast::<c_void>(),
                    std::mem::size_of::<LogitSoftcapParams>(),
                    1,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode in-place vector accumulation `dst[dst_off_f32 + i] += src[src_off_f32 + i]`.
        pub fn encode_vec_add(
            &mut self,
            dst: &MetalBuffer,
            dst_off_f32: usize,
            src: &MetalBuffer,
            src_off_f32: usize,
            len: usize,
        ) -> Result<()> {
            let dst_byte_off = dst_off_f32
                .checked_mul(4)
                .ok_or_else(|| anyhow!("vec_add dst offset overflow"))?;
            let src_byte_off = src_off_f32
                .checked_mul(4)
                .ok_or_else(|| anyhow!("vec_add src offset overflow"))?;
            validate_f32_buf_slice(dst.byte_len(), dst_byte_off, len, "vec_add dst")?;
            validate_f32_buf_slice(src.byte_len(), src_byte_off, len, "vec_add src")?;
            if len == 0 {
                return Ok(());
            }
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = ElemParams {
                dim: u32::try_from(len).context("vec_add len exceeds u32::MAX")?,
            };
            let sels = &self.backend.sels;
            let tg_w = 256usize;
            let grid = MtlSize {
                width: len.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let pso_vec_add = self.backend.get_pso(&self.backend.pso_vec_add)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_vec_add);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    dst.as_mtl_ptr(),
                    dst_byte_off,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    src.as_mtl_ptr(),
                    src_byte_off,
                    1,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const ElemParams).cast::<c_void>(),
                    std::mem::size_of::<ElemParams>(),
                    2,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode vector copy `dst[dst_off_f32 + i] = src[src_off_f32 + i]`.
        pub fn encode_vec_copy(
            &mut self,
            dst: &MetalBuffer,
            dst_off_f32: usize,
            src: &MetalBuffer,
            src_off_f32: usize,
            len: usize,
        ) -> Result<()> {
            let dst_byte_off = dst_off_f32
                .checked_mul(4)
                .ok_or_else(|| anyhow!("vec_copy dst offset overflow"))?;
            let src_byte_off = src_off_f32
                .checked_mul(4)
                .ok_or_else(|| anyhow!("vec_copy src offset overflow"))?;
            validate_f32_buf_slice(dst.byte_len(), dst_byte_off, len, "vec_copy dst")?;
            validate_f32_buf_slice(src.byte_len(), src_byte_off, len, "vec_copy src")?;
            if len == 0 {
                return Ok(());
            }
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = ElemParams {
                dim: u32::try_from(len).context("vec_copy len exceeds u32::MAX")?,
            };
            let sels = &self.backend.sels;
            let tg_w = 256usize;
            let grid = MtlSize {
                width: len.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let pso_vec_copy = self.backend.get_pso(&self.backend.pso_vec_copy)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_vec_copy);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    dst.as_mtl_ptr(),
                    dst_byte_off,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    src.as_mtl_ptr(),
                    src_byte_off,
                    1,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const ElemParams).cast::<c_void>(),
                    std::mem::size_of::<ElemParams>(),
                    2,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode `out[i] = silu(gate[i]) * up[i]`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_silu_mul(
            &mut self,
            gate: &MetalBuffer,
            gate_byte_offset: usize,
            up: &MetalBuffer,
            up_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
        ) -> Result<()> {
            let pso_silu = self.backend.get_pso(&self.backend.pso_silu_mul)?;
            self.encode_gate_mul_inner(
                pso_silu,
                gate,
                gate_byte_offset,
                up,
                up_byte_offset,
                out,
                out_byte_offset,
                dim,
                "silu_mul",
            )
        }

        /// Encode `out[i] = gelu_tanh(gate[i]) * up[i]`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_geglu_mul(
            &mut self,
            gate: &MetalBuffer,
            gate_byte_offset: usize,
            up: &MetalBuffer,
            up_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
        ) -> Result<()> {
            let pso_geglu = self.backend.get_pso(&self.backend.pso_geglu_mul)?;
            self.encode_gate_mul_inner(
                pso_geglu,
                gate,
                gate_byte_offset,
                up,
                up_byte_offset,
                out,
                out_byte_offset,
                dim,
                "geglu_mul",
            )
        }

        #[allow(clippy::too_many_arguments)]
        fn encode_gate_mul_inner(
            &mut self,
            pso: ObjcId,
            gate: &MetalBuffer,
            gate_byte_offset: usize,
            up: &MetalBuffer,
            up_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
            op_name: &str,
        ) -> Result<()> {
            validate_gate_mul(dim, dim, dim, op_name)?;
            validate_f32_buf_slice(gate.byte_len(), gate_byte_offset, dim, op_name)?;
            validate_f32_buf_slice(up.byte_len(), up_byte_offset, dim, op_name)?;
            validate_f32_buf_slice(out.byte_len(), out_byte_offset, dim, op_name)?;
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = ElemParams {
                dim: u32::try_from(dim).context("elementwise dim exceeds u32::MAX")?,
            };
            let sels = &self.backend.sels;
            let tg_w = 256usize;
            let grid = MtlSize {
                width: dim.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    gate.as_mtl_ptr(),
                    gate_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    up.as_mtl_ptr(),
                    up_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    2,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const ElemParams).cast::<c_void>(),
                    std::mem::size_of::<ElemParams>(),
                    3,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode optional sign flip + normalized Sylvester Walsh-Hadamard
        /// transform in-place over `data`.
        pub fn encode_prism_hadamard_inplace(
            &mut self,
            data: &MetalBuffer,
            data_byte_offset: usize,
            signs: Option<(&MetalBuffer, usize)>,
            dim: usize,
            block_size: usize,
        ) -> Result<()> {
            validate_hadamard(
                dim,
                block_size,
                signs.map(|_| dim),
                self.backend.max_tg_mem_bytes,
            )?;
            validate_f32_buf_slice(
                data.byte_len(),
                data_byte_offset,
                dim,
                "prism_hadamard data",
            )?;
            let (signs_ptr, signs_off, has_signs) = match signs {
                Some((sb, off)) => {
                    validate_f32_buf_slice(sb.byte_len(), off, dim, "prism_hadamard signs")?;
                    (sb.as_mtl_ptr(), off, 1u32)
                }
                None => (data.as_mtl_ptr(), data_byte_offset, 0u32),
            };
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = HadamardParams {
                dim: u32::try_from(dim).context("hadamard dim exceeds u32::MAX")?,
                block_size: u32::try_from(block_size).context("block_size exceeds u32::MAX")?,
                has_signs,
                _pad: 0,
            };
            let n_blocks = dim / block_size;
            let tg_w = (block_size / 2).clamp(1, 256);
            let grid = MtlSize {
                width: n_blocks,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let tg_mem_bytes = align_threadgroup_mem_16(
                block_size * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "prism_hadamard",
            )?;
            let sels = &self.backend.sels;
            let pso_hadamard = self.backend.get_pso(&self.backend.pso_prism_hadamard)?;
            // SAFETY: Retained Metal handles, validated bounds, dynamic threadgroup mem <= 32 KiB.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_hadamard);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    data.as_mtl_ptr(),
                    data_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    signs_ptr,
                    signs_off,
                    1,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const HadamardParams).cast::<c_void>(),
                    std::mem::size_of::<HadamardParams>(),
                    2,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Bonsai-27B causal depthwise `conv1d` + `SiLU` + ring-buffer
        /// state write directly on GPU.
        ///
        /// Supports both in-place (`qkv_out` aliasing `qkv_in`) and out-of-place
        /// execution: each thread reads its channel's pre-conv scalar into a
        /// register, accumulates the causal taps over `[conv_state, qkv_in]`,
        /// writes the pre-conv scalar into `conv_state[conv_cursor]`, and emits
        /// `silu(acc)` into `qkv_out`.
        ///
        /// Weight layout in `conv_weight_region` matches GGUF `ssm_conv1d.weight`
        /// (`[kernel_len, conv_channels]`, contiguous `kernel_len` taps per
        /// channel, `F32`/`F16`/`BF16`). The caller advances
        /// `conv_cursor = (conv_cursor + 1) % (kernel_len - 1)` per token step.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_gdn_conv1d_silu(
            &mut self,
            qkv_in: &MetalBuffer,
            qkv_in_byte_offset: usize,
            qkv_out: &MetalBuffer,
            qkv_out_byte_offset: usize,
            conv_state: &MetalBuffer,
            conv_state_byte_offset: usize,
            conv_weight_region: &MetalWeightRegion,
            conv_weight_byte_offset: usize,
            conv_weight_qtype: GgmlType,
            conv_cursor: u32,
            conv_channels: usize,
            kernel_len: usize,
        ) -> Result<()> {
            validate_gdn_conv1d(conv_channels, kernel_len, conv_cursor)?;
            let (weight_type, elem_bytes) =
                validate_dense_scalar_qtype(conv_weight_qtype, "gdn_conv1d_silu")?;
            validate_f32_buf_slice(
                qkv_in.byte_len(),
                qkv_in_byte_offset,
                conv_channels,
                "gdn_conv1d_silu qkv_in",
            )?;
            validate_f32_buf_slice(
                qkv_out.byte_len(),
                qkv_out_byte_offset,
                conv_channels,
                "gdn_conv1d_silu qkv_out",
            )?;
            let history_len = kernel_len - 1;
            let state_elems = history_len
                .checked_mul(conv_channels)
                .ok_or_else(|| anyhow!("gdn_conv1d_silu conv_state size overflow"))?;
            validate_f32_buf_slice(
                conv_state.byte_len(),
                conv_state_byte_offset,
                state_elems,
                "gdn_conv1d_silu conv_state",
            )?;
            let w_bytes = kernel_len
                .checked_mul(conv_channels)
                .and_then(|n| n.checked_mul(elem_bytes))
                .ok_or_else(|| anyhow!("gdn_conv1d_silu weight size overflow"))?;
            let (w_buf, local_w_off) =
                conv_weight_region.resolve_slice(conv_weight_byte_offset, w_bytes)?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = GdnConv1dParams {
                weight_byte_offset: local_w_off,
                conv_channels: u32::try_from(conv_channels)
                    .context("gdn_conv1d_silu conv_channels exceeds u32::MAX")?,
                kernel_len: u32::try_from(kernel_len)
                    .context("gdn_conv1d_silu kernel_len exceeds u32::MAX")?,
                conv_cursor,
                weight_type,
            };
            let tg_w = 256usize;
            let grid = MtlSize {
                width: conv_channels.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_gdn_conv = self.backend.get_pso(&self.backend.pso_gdn_conv1d_silu)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_gdn_conv);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qkv_in.as_mtl_ptr(),
                    qkv_in_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qkv_out.as_mtl_ptr(),
                    qkv_out_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    conv_state.as_mtl_ptr(),
                    conv_state_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    w_buf.as_mtl_ptr(),
                    0,
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const GdnConv1dParams).cast::<c_void>(),
                    std::mem::size_of::<GdnConv1dParams>(),
                    4,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Bonsai-27B fused on-GPU Gated DeltaNet recurrent step across
        /// all `num_v_heads` value heads (1 threadgroup per value head, coalesced
        /// `S[vh, k, v]` column streaming over unified memory).
        ///
        /// Matches `native_bonsai::gdn_recurrent_step` + per-head gated RMSNorm +
        /// optional `prism.hadamard.gdn_v_grouped` head permutation line-for-line:
        /// 1. Modulo key-head broadcast `kh = vh % num_k_heads`.
        /// 2. L2-normalizes `Q[kh]` and `K[kh]` via `1 / max(sqrt(sum(x^2)), rms_eps)`.
        /// 3. Computes `g = exp(ssm_a[vh] * softplus(alpha[vh] + ssm_dt_bias[vh]))`
        ///    and `beta_v = sigmoid(beta[vh])`.
        /// 4. Updates GPU state `S[vh, k, v]` (shape `[num_v_heads, key_dim, val_dim]`,
        ///    contiguous along `v` for 100% coalesced GPU loads/stores) and computes
        ///    `y[v] = (S^T q)[v] / sqrt(key_dim)`.
        /// 5. Applies per-head `rms_norm(y, ssm_norm, rms_eps) * silu(gate[vh])`.
        /// 6. Writes directly to `dst_head = (vh % num_k_heads) * (num_v_heads / num_k_heads) + (vh / num_k_heads)`
        ///    when `gdn_v_grouped == true`, else `dst_head = vh`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_gdn_recurrent_step(
            &mut self,
            qkv: &MetalBuffer,
            qkv_byte_offset: usize,
            gate: &MetalBuffer,
            gate_byte_offset: usize,
            alpha: &MetalBuffer,
            alpha_byte_offset: usize,
            beta: &MetalBuffer,
            beta_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            ssm_a_byte_offset: usize,
            ssm_a_qtype: GgmlType,
            ssm_dt_bias_byte_offset: usize,
            ssm_dt_bias_qtype: GgmlType,
            ssm_norm_byte_offset: usize,
            ssm_norm_qtype: GgmlType,
            state: &MetalBuffer,
            state_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
            num_k_heads: usize,
            num_v_heads: usize,
            key_dim: usize,
            val_dim: usize,
            rms_eps: f32,
            gdn_v_grouped: bool,
        ) -> Result<()> {
            let tg_mem_bytes = validate_gdn_recurrent(
                num_k_heads,
                num_v_heads,
                key_dim,
                val_dim,
                rms_eps,
                self.backend.max_tg_mem_bytes,
            )?;
            let (ssm_a_type, ssm_a_elem_bytes) =
                validate_dense_scalar_qtype(ssm_a_qtype, "gdn_recurrent_step ssm_a")?;
            let (ssm_dt_bias_type, ssm_dt_elem_bytes) =
                validate_dense_scalar_qtype(ssm_dt_bias_qtype, "gdn_recurrent_step ssm_dt_bias")?;
            let (ssm_norm_type, ssm_norm_elem_bytes) =
                validate_dense_scalar_qtype(ssm_norm_qtype, "gdn_recurrent_step ssm_norm")?;

            let qk_total = num_k_heads
                .checked_mul(key_dim)
                .ok_or_else(|| anyhow!("gdn_recurrent_step key_dim total overflow"))?;
            let v_total = num_v_heads
                .checked_mul(val_dim)
                .ok_or_else(|| anyhow!("gdn_recurrent_step val_dim total overflow"))?;
            let qkv_elems = qk_total
                .checked_mul(2)
                .and_then(|n| n.checked_add(v_total))
                .ok_or_else(|| anyhow!("gdn_recurrent_step qkv length overflow"))?;
            let state_elems = num_v_heads
                .checked_mul(key_dim)
                .and_then(|n| n.checked_mul(val_dim))
                .ok_or_else(|| anyhow!("gdn_recurrent_step state length overflow"))?;

            validate_f32_buf_slice(qkv.byte_len(), qkv_byte_offset, qkv_elems, "gdn qkv")?;
            validate_f32_buf_slice(gate.byte_len(), gate_byte_offset, v_total, "gdn gate")?;
            validate_f32_buf_slice(
                alpha.byte_len(),
                alpha_byte_offset,
                num_v_heads,
                "gdn alpha",
            )?;
            validate_f32_buf_slice(beta.byte_len(), beta_byte_offset, num_v_heads, "gdn beta")?;
            validate_f32_buf_slice(
                state.byte_len(),
                state_byte_offset,
                state_elems,
                "gdn state",
            )?;
            validate_f32_buf_slice(out.byte_len(), out_byte_offset, v_total, "gdn out")?;

            let (a_buf, a_local_off) = weights_region.resolve_slice(
                ssm_a_byte_offset,
                num_v_heads
                    .checked_mul(ssm_a_elem_bytes)
                    .ok_or_else(|| anyhow!("gdn ssm_a byte size overflow"))?,
            )?;
            let (dt_buf, dt_local_off) = weights_region.resolve_slice(
                ssm_dt_bias_byte_offset,
                num_v_heads
                    .checked_mul(ssm_dt_elem_bytes)
                    .ok_or_else(|| anyhow!("gdn ssm_dt_bias byte size overflow"))?,
            )?;
            let (norm_buf, norm_local_off) = weights_region.resolve_slice(
                ssm_norm_byte_offset,
                val_dim
                    .checked_mul(ssm_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("gdn ssm_norm byte size overflow"))?,
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = GdnRecurrentParams {
                ssm_a_byte_offset: a_local_off,
                ssm_dt_bias_byte_offset: dt_local_off,
                ssm_norm_byte_offset: norm_local_off,
                num_k_heads: u32::try_from(num_k_heads)
                    .context("gdn num_k_heads exceeds u32::MAX")?,
                num_v_heads: u32::try_from(num_v_heads)
                    .context("gdn num_v_heads exceeds u32::MAX")?,
                key_dim: u32::try_from(key_dim).context("gdn key_dim exceeds u32::MAX")?,
                val_dim: u32::try_from(val_dim).context("gdn val_dim exceeds u32::MAX")?,
                rms_eps,
                gdn_v_grouped: u32::from(gdn_v_grouped),
                ssm_a_type,
                ssm_dt_bias_type,
                ssm_norm_type,
                _pad: 0,
            };

            let (pso_ptr, tg_threads, effective_tg_mem_bytes) = if key_dim == 128 && val_dim == 128
            {
                let (fast_pso, fast_max_tg) = self
                    .backend
                    .get_pso_with_max_tg(&self.backend.pso_gdn_recurrent_128x128)?;
                if fast_max_tg >= 512 {
                    // 4 K-stripes x 128 V-threads = 512 threads/TG (16 simdgroups/head).
                    // tg_mem: tg_q[128] + tg_k[128] + tg_red[4*128] + tg_sg[64] = 832 f32 = 3328 B.
                    (
                        fast_pso,
                        512usize,
                        align_threadgroup_mem_16(
                            832usize * std::mem::size_of::<f32>(),
                            self.backend.max_tg_mem_bytes,
                            "gdn_recurrent_step_128x128",
                        )?,
                    )
                } else {
                    (
                        self.backend.get_pso(&self.backend.pso_gdn_recurrent_step)?,
                        val_dim.next_multiple_of(32).clamp(32, 256),
                        align_threadgroup_mem_16(
                            tg_mem_bytes,
                            self.backend.max_tg_mem_bytes,
                            "gdn_recurrent_step",
                        )?,
                    )
                }
            } else {
                (
                    self.backend.get_pso(&self.backend.pso_gdn_recurrent_step)?,
                    val_dim.next_multiple_of(32).clamp(32, 256),
                    align_threadgroup_mem_16(
                        tg_mem_bytes,
                        self.backend.max_tg_mem_bytes,
                        "gdn_recurrent_step",
                    )?,
                )
            };
            let grid = MtlSize {
                width: num_v_heads,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_threads,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            // SAFETY: Retained Metal handles, validated bounds, dynamic TG memory <= 32 KiB.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_ptr);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qkv.as_mtl_ptr(),
                    qkv_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    gate.as_mtl_ptr(),
                    gate_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    alpha.as_mtl_ptr(),
                    alpha_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    beta.as_mtl_ptr(),
                    beta_byte_offset,
                    3,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    a_buf.as_mtl_ptr(),
                    0,
                    4,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    dt_buf.as_mtl_ptr(),
                    0,
                    5,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    norm_buf.as_mtl_ptr(),
                    0,
                    6,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    state.as_mtl_ptr(),
                    state_byte_offset,
                    7,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    8,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const GdnRecurrentParams).cast::<c_void>(),
                    std::mem::size_of::<GdnRecurrentParams>(),
                    9,
                );
                msg_void_usize_usize(
                    enc,
                    sels.set_tg_mem_length_at_index,
                    effective_tg_mem_bytes,
                    0,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Bonsai-27B Full Attention Stage 1:
        /// - Reads interleaved `[Q_h, q_gate_h]` from `q_full`, applies per-head
        ///   `attn_q_norm` RMSNorm + partial NeoX RoPE (`rope_dim` of `head_dim`),
        ///   and writes normed+rotated `Q_h` back in-place while preserving `q_gate_h`.
        /// - Applies per-head `attn_k_norm` RMSNorm + partial NeoX RoPE to `k`,
        ///   and writes `K` and `V` as `half` (`F16`) into the layer's GPU KV
        ///   cache slice at token index `pos` (`[(pos * n_kv_heads + kh) * head_dim]`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_qkv_prep_and_kv_write(
            &mut self,
            q_full: &MetalBuffer,
            q_full_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            n_head: usize,
            n_kv_heads: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_freq_base: f32,
            pos: usize,
            rms_eps: f32,
        ) -> Result<()> {
            validate_bonsai_full_attn(
                n_head,
                n_kv_heads,
                head_dim,
                rope_dim,
                rope_freq_base,
                rms_eps,
            )?;
            let (q_norm_type, q_norm_elem_bytes) =
                validate_dense_scalar_qtype(q_norm_qtype, "bonsai_qkv_prep q_norm")?;
            let (k_norm_type, k_norm_elem_bytes) =
                validate_dense_scalar_qtype(k_norm_qtype, "bonsai_qkv_prep k_norm")?;

            let q_full_elems = n_head
                .checked_mul(head_dim)
                .and_then(|n| n.checked_mul(2))
                .ok_or_else(|| anyhow!("bonsai_qkv_prep q_full size overflow"))?;
            let kv_elems = n_kv_heads
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("bonsai_qkv_prep kv size overflow"))?;
            let kv_cache_elems = pos
                .checked_add(1)
                .and_then(|t| t.checked_mul(kv_elems))
                .ok_or_else(|| anyhow!("bonsai_qkv_prep kv_cache size overflow"))?;

            validate_f32_buf_slice(
                q_full.byte_len(),
                q_full_byte_offset,
                q_full_elems,
                "bonsai_qkv_prep q_full",
            )?;
            validate_f32_buf_slice(k.byte_len(), k_byte_offset, kv_elems, "bonsai_qkv_prep k")?;
            validate_f32_buf_slice(v.byte_len(), v_byte_offset, kv_elems, "bonsai_qkv_prep v")?;
            validate_f16_buf_slice(
                k_cache.byte_len(),
                k_cache_byte_offset,
                kv_cache_elems,
                "bonsai_qkv_prep k_cache",
            )?;
            validate_f16_buf_slice(
                v_cache.byte_len(),
                v_cache_byte_offset,
                kv_cache_elems,
                "bonsai_qkv_prep v_cache",
            )?;

            let (qn_buf, qn_local_off) = weights_region.resolve_slice(
                q_norm_byte_offset,
                head_dim
                    .checked_mul(q_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("bonsai_qkv_prep q_norm size overflow"))?,
            )?;
            let (kn_buf, kn_local_off) = weights_region.resolve_slice(
                k_norm_byte_offset,
                head_dim
                    .checked_mul(k_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("bonsai_qkv_prep k_norm size overflow"))?,
            )?;

            let neg_2_ln_base_over_rope_dim = if rope_dim > 0 {
                (-2.0 * f64::from(rope_freq_base).ln() / (rope_dim as f64)) as f32
            } else {
                0.0
            };

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = BonsaiQkvPrepParams {
                q_norm_byte_offset: qn_local_off,
                k_norm_byte_offset: kn_local_off,
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_kv_heads: u32::try_from(n_kv_heads).context("n_kv_heads exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                rope_dim: u32::try_from(rope_dim).context("rope_dim exceeds u32::MAX")?,
                pos: u32::try_from(pos).context("pos exceeds u32::MAX")?,
                rms_eps,
                neg_2_ln_base_over_rope_dim,
                q_norm_type,
                k_norm_type,
                _pad: 0,
            };

            let tg_threads = head_dim.next_multiple_of(32).clamp(32, 256);
            let tg_mem_bytes = align_threadgroup_mem_16(
                (head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "bonsai_qkv_prep",
            )?;
            let grid = MtlSize {
                width: n_head + n_kv_heads,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_threads,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_bonsai_qkv = self.backend.get_pso(&self.backend.pso_bonsai_qkv_prep)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_bonsai_qkv);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q_full.as_mtl_ptr(),
                    q_full_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k.as_mtl_ptr(),
                    k_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v.as_mtl_ptr(),
                    v_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qn_buf.as_mtl_ptr(),
                    0,
                    3,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    kn_buf.as_mtl_ptr(),
                    0,
                    4,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache.as_mtl_ptr(),
                    k_cache_byte_offset,
                    5,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache.as_mtl_ptr(),
                    v_cache_byte_offset,
                    6,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const BonsaiQkvPrepParams).cast::<c_void>(),
                    std::mem::size_of::<BonsaiQkvPrepParams>(),
                    7,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Bonsai-27B Full Attention Stage 2:
        /// Single-token causal GQA FlashDecoding over `0..=pos` from the GPU F16
        /// KV cache (1 threadgroup of 8 simdgroups per Q head, online softmax +
        /// FlashDecoding merge) fused with `sigmoid(q_gate)` output gating into
        /// `attn_out` (`[n_head * head_dim]`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_decode(
            &mut self,
            q_full: &MetalBuffer,
            q_full_byte_offset: usize,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_kv_heads: usize,
            head_dim: usize,
            pos: usize,
        ) -> Result<()> {
            validate_bonsai_full_attn(n_head, n_kv_heads, head_dim, 0, 10_000.0, 1e-6)?;
            let q_out_elems = n_head
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("bonsai_full_attn_decode out size overflow"))?;
            let q_full_elems = q_out_elems
                .checked_mul(2)
                .ok_or_else(|| anyhow!("bonsai_full_attn_decode q_full size overflow"))?;
            let kv_cache_elems = pos
                .checked_add(1)
                .and_then(|t| t.checked_mul(n_kv_heads))
                .and_then(|n| n.checked_mul(head_dim))
                .ok_or_else(|| anyhow!("bonsai_full_attn_decode kv_cache size overflow"))?;

            validate_f32_buf_slice(
                q_full.byte_len(),
                q_full_byte_offset,
                q_full_elems,
                "bonsai_full_attn_decode q_full",
            )?;
            validate_f16_buf_slice(
                k_cache.byte_len(),
                k_cache_byte_offset,
                kv_cache_elems,
                "bonsai_full_attn_decode k_cache",
            )?;
            validate_f16_buf_slice(
                v_cache.byte_len(),
                v_cache_byte_offset,
                kv_cache_elems,
                "bonsai_full_attn_decode v_cache",
            )?;
            validate_f32_buf_slice(
                attn_out.byte_len(),
                attn_out_byte_offset,
                q_out_elems,
                "bonsai_full_attn_decode attn_out",
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = BonsaiFullAttnDecodeParams {
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_kv_heads: u32::try_from(n_kv_heads).context("n_kv_heads exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                pos: u32::try_from(pos).context("pos exceeds u32::MAX")?,
                attn_scale: 1.0f32 / (head_dim as f32).sqrt(),
                _pad: 0,
            };

            // 8 simdgroups (256 threads): tg_mem stores [8 * head_dim (tg_o) + 16 (m/l)].
            let tg_mem_bytes = align_threadgroup_mem_16(
                (8 * head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "bonsai_full_attn_decode",
            )?;
            let grid = MtlSize {
                width: n_head,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_bonsai_attn = self
                .backend
                .get_pso(&self.backend.pso_bonsai_full_attn_decode)?;
            // SAFETY: Retained Metal handles, validated bounds, dynamic TG memory <= 16.1 KiB.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_bonsai_attn);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q_full.as_mtl_ptr(),
                    q_full_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache.as_mtl_ptr(),
                    k_cache_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache.as_mtl_ptr(),
                    v_cache_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    attn_out.as_mtl_ptr(),
                    attn_out_byte_offset,
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const BonsaiFullAttnDecodeParams).cast::<c_void>(),
                    std::mem::size_of::<BonsaiFullAttnDecodeParams>(),
                    4,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode the complete Bonsai-27B single-token Full Attention step
        /// (`encode_bonsai_qkv_prep_and_kv_write` -> `memory_barrier` ->
        /// `encode_bonsai_full_attn_decode`) inside the active command buffer.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_step(
            &mut self,
            q_full: &MetalBuffer,
            q_full_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_kv_heads: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_freq_base: f32,
            pos: usize,
            rms_eps: f32,
        ) -> Result<()> {
            self.encode_bonsai_qkv_prep_and_kv_write(
                q_full,
                q_full_byte_offset,
                k,
                k_byte_offset,
                v,
                v_byte_offset,
                weights_region,
                q_norm_byte_offset,
                q_norm_qtype,
                k_norm_byte_offset,
                k_norm_qtype,
                k_cache,
                k_cache_byte_offset,
                v_cache,
                v_cache_byte_offset,
                n_head,
                n_kv_heads,
                head_dim,
                rope_dim,
                rope_freq_base,
                pos,
                rms_eps,
            )?;
            self.memory_barrier()?;
            self.encode_bonsai_full_attn_decode(
                q_full,
                q_full_byte_offset,
                k_cache,
                k_cache_byte_offset,
                v_cache,
                v_cache_byte_offset,
                attn_out,
                attn_out_byte_offset,
                n_head,
                n_kv_heads,
                head_dim,
                pos,
            )
        }

        /// Encode FlashAttention-2 tiled online-softmax single-token decode over
        /// half-open logical range `start_pos..end_pos` in a ring-indexed F16
        /// GPU KV cache (`slot = pos % kv_capacity`).
        ///
        /// Supports all four local cohort architectures (`Gemma3`, `LFM3`,
        /// `Bonsai`, `Inkling2`) with $O(1)$ threadgroup memory independent of
        /// sequence length, GQA head broadcasting, optional `logit_softcap`
        /// (`<= 0.0` disables), and optional Bonsai interleaved `[q, gate]`
        /// `sigmoid(gate)` output gating (`has_gate == true`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_f16(
            &mut self,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            start_pos: usize,
            end_pos: usize,
            kv_capacity: usize,
            scale: f32,
            logit_softcap: f32,
            has_gate: bool,
        ) -> Result<()> {
            validate_flash_attn_decode(
                n_head,
                n_head_kv,
                head_dim,
                start_pos,
                end_pos,
                kv_capacity,
                scale,
                logit_softcap,
                "flash_attn_decode_f16",
            )?;
            let out_elems = n_head
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("flash_attn_decode_f16 out size overflow"))?;
            let q_elems = if has_gate {
                out_elems
                    .checked_mul(2)
                    .ok_or_else(|| anyhow!("flash_attn_decode_f16 q_full size overflow"))?
            } else {
                out_elems
            };
            let min_slots = end_pos.min(kv_capacity);
            let kv_elems = min_slots
                .checked_mul(n_head_kv)
                .and_then(|n| n.checked_mul(head_dim))
                .ok_or_else(|| anyhow!("flash_attn_decode_f16 kv_cache size overflow"))?;

            validate_f32_buf_slice(
                q.byte_len(),
                q_byte_offset,
                q_elems,
                "flash_attn_decode_f16 q",
            )?;
            validate_f16_buf_slice(
                k_cache.byte_len(),
                k_cache_byte_offset,
                kv_elems,
                "flash_attn_decode_f16 k_cache",
            )?;
            validate_f16_buf_slice(
                v_cache.byte_len(),
                v_cache_byte_offset,
                kv_elems,
                "flash_attn_decode_f16 v_cache",
            )?;
            validate_f32_buf_slice(
                attn_out.byte_len(),
                attn_out_byte_offset,
                out_elems,
                "flash_attn_decode_f16 attn_out",
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = FlashAttnDecodeParams {
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_head_kv: u32::try_from(n_head_kv).context("n_head_kv exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                rot_block_size: 32,
                start_pos: u32::try_from(start_pos).context("start_pos exceeds u32::MAX")?,
                end_pos: u32::try_from(end_pos).context("end_pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                scale,
                logit_softcap,
                inv_logit_softcap: if logit_softcap > 0.0 {
                    1.0f32 / logit_softcap
                } else {
                    0.0
                },
                has_gate: u32::from(has_gate),
                kv_mode: 0,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            };
            let tg_mem_bytes = align_threadgroup_mem_16(
                (8 * head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "flash_attn_decode_f16",
            )?;
            let grid = MtlSize {
                width: n_head,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_fa_f16 = self
                .backend
                .get_pso(&self.backend.pso_flash_attn_decode_f16)?;
            // SAFETY: Retained Metal handles, validated bounds, dynamic TG memory <= device limit.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_fa_f16);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q.as_mtl_ptr(),
                    q_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache.as_mtl_ptr(),
                    k_cache_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache.as_mtl_ptr(),
                    v_cache_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    attn_out.as_mtl_ptr(),
                    attn_out_byte_offset,
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const FlashAttnDecodeParams).cast::<c_void>(),
                    std::mem::size_of::<FlashAttnDecodeParams>(),
                    4,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode 4-bit `RotatedQ4_0` GPU KV write: pads `k_cur` and `v_cur`
        /// (`[n_head_kv * head_dim]` f32) to `div_ceil(head_dim, 32) * 32`,
        /// applies normalized Sylvester FWHT (`KvPrecision::rotation_block_size(head_dim)`),
        /// quantizes each 32-element block to exact 18-byte GGML `Q4_0`, and
        /// stores at ring slot `pos % kv_capacity`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_kv_write_q4_rot(
            &mut self,
            k_cur: &MetalBuffer,
            k_cur_byte_offset: usize,
            v_cur: &MetalBuffer,
            v_cur_byte_offset: usize,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            n_head_kv: usize,
            head_dim: usize,
            pos: usize,
            kv_capacity: usize,
        ) -> Result<()> {
            self.encode_kv_write_compressed(
                KvPrecision::RotatedQ4_0,
                k_cur,
                k_cur_byte_offset,
                v_cur,
                v_cur_byte_offset,
                k_cache_q4,
                k_cache_q4_byte_offset,
                v_cache_q4,
                v_cache_q4_byte_offset,
                n_head_kv,
                head_dim,
                pos,
                kv_capacity,
            )
        }

        /// Encode GPU KV write for any sub-byte compressed [`KvPrecision`]
        /// ([`KvPrecision::GsqQ4_0`], [`KvPrecision::RotatedQ4_0`],
        /// [`KvPrecision::RotatedQ4K2V`], [`KvPrecision::RotatedQ2_0`]).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_kv_write_compressed(
            &mut self,
            precision: KvPrecision,
            k_cur: &MetalBuffer,
            k_cur_byte_offset: usize,
            v_cur: &MetalBuffer,
            v_cur_byte_offset: usize,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            n_head_kv: usize,
            head_dim: usize,
            pos: usize,
            kv_capacity: usize,
        ) -> Result<()> {
            let (padded_head_dim, rot_block_size, kv_mode) =
                validate_kv_write_compressed(precision, n_head_kv, head_dim, kv_capacity)?;
            let kv_elems = n_head_kv
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("kv_write_q4_rot kv size overflow"))?;
            let slot = pos % kv_capacity;
            let k_head_bytes = precision.k_bytes_per_head_vec(head_dim);
            let v_head_bytes = precision.v_bytes_per_head_vec(head_dim);
            let min_k_cache_bytes = slot
                .checked_add(1)
                .and_then(|s| s.checked_mul(n_head_kv))
                .and_then(|n| n.checked_mul(k_head_bytes))
                .ok_or_else(|| anyhow!("kv_write_q4_rot K cache byte size overflow"))?;
            let min_v_cache_bytes = slot
                .checked_add(1)
                .and_then(|s| s.checked_mul(n_head_kv))
                .and_then(|n| n.checked_mul(v_head_bytes))
                .ok_or_else(|| anyhow!("kv_write_q4_rot V cache byte size overflow"))?;

            validate_f32_buf_slice(
                k_cur.byte_len(),
                k_cur_byte_offset,
                kv_elems,
                "kv_write_q4_rot k_cur",
            )?;
            validate_f32_buf_slice(
                v_cur.byte_len(),
                v_cur_byte_offset,
                kv_elems,
                "kv_write_q4_rot v_cur",
            )?;
            validate_u8_buf_slice(
                k_cache_q4.byte_len(),
                k_cache_q4_byte_offset,
                min_k_cache_bytes,
                "kv_write_q4_rot k_cache_q4",
            )?;
            validate_u8_buf_slice(
                v_cache_q4.byte_len(),
                v_cache_q4_byte_offset,
                min_v_cache_bytes,
                "kv_write_q4_rot v_cache_q4",
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = KvWriteQ4RotParams {
                n_head_kv: u32::try_from(n_head_kv).context("n_head_kv exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(padded_head_dim)
                    .context("padded_head_dim exceeds u32::MAX")?,
                rot_block_size: u32::try_from(rot_block_size)
                    .context("rot_block_size exceeds u32::MAX")?,
                pos: u32::try_from(pos).context("pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                kv_mode,
                _pad1: 0,
            };
            let tg_threads = padded_head_dim.clamp(32, 256);
            let tg_mem_bytes = align_threadgroup_mem_16(
                padded_head_dim * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "kv_write_q4_rot",
            )?;
            let grid = MtlSize {
                width: n_head_kv * 2,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_threads,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_kv_q4 = self.backend.get_pso(&self.backend.pso_kv_write_q4_rot)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_kv_q4);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cur.as_mtl_ptr(),
                    k_cur_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cur.as_mtl_ptr(),
                    v_cur_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache_q4.as_mtl_ptr(),
                    k_cache_q4_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache_q4.as_mtl_ptr(),
                    v_cache_q4_byte_offset,
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const KvWriteQ4RotParams).cast::<c_void>(),
                    std::mem::size_of::<KvWriteQ4RotParams>(),
                    4,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Bonsai-27B Q/K RMSNorm + partial NeoX RoPE fused with direct
        /// 4-bit `RotatedQ4_0` GPU KV write (normalized Sylvester FWHT + 18-byte
        /// GGML `Q4_0` block packing at ring slot `pos % kv_capacity`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_qkv_prep_and_kv_write_q4_rot(
            &mut self,
            q_full: &MetalBuffer,
            q_full_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            n_head: usize,
            n_kv_heads: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_freq_base: f32,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
        ) -> Result<()> {
            self.encode_bonsai_qkv_prep_and_kv_write_compressed(
                KvPrecision::RotatedQ4_0,
                q_full,
                q_full_byte_offset,
                k,
                k_byte_offset,
                v,
                v_byte_offset,
                weights_region,
                q_norm_byte_offset,
                q_norm_qtype,
                k_norm_byte_offset,
                k_norm_qtype,
                k_cache_q4,
                k_cache_q4_byte_offset,
                v_cache_q4,
                v_cache_q4_byte_offset,
                n_head,
                n_kv_heads,
                head_dim,
                rope_dim,
                rope_freq_base,
                pos,
                kv_capacity,
                rms_eps,
            )
        }

        /// Encode Bonsai-27B Q/K RMSNorm + partial NeoX RoPE fused with direct
        /// GPU KV write into any sub-byte compressed [`KvPrecision`]
        /// ([`KvPrecision::GsqQ4_0`], [`KvPrecision::RotatedQ4_0`],
        /// [`KvPrecision::RotatedQ4K2V`], [`KvPrecision::RotatedQ2_0`]).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_qkv_prep_and_kv_write_compressed(
            &mut self,
            precision: KvPrecision,
            q_full: &MetalBuffer,
            q_full_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            n_head: usize,
            n_kv_heads: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_freq_base: f32,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
        ) -> Result<()> {
            validate_bonsai_full_attn(
                n_head,
                n_kv_heads,
                head_dim,
                rope_dim,
                rope_freq_base,
                rms_eps,
            )?;
            let (padded_head_dim, rot_block_size, kv_mode) =
                validate_kv_write_compressed(precision, n_kv_heads, head_dim, kv_capacity)?;
            let (q_norm_type, q_norm_elem_bytes) =
                validate_dense_scalar_qtype(q_norm_qtype, "bonsai_qkv_prep_q4_rot q_norm")?;
            let (k_norm_type, k_norm_elem_bytes) =
                validate_dense_scalar_qtype(k_norm_qtype, "bonsai_qkv_prep_q4_rot k_norm")?;

            let q_full_elems = n_head
                .checked_mul(head_dim)
                .and_then(|n| n.checked_mul(2))
                .ok_or_else(|| anyhow!("bonsai_qkv_prep_q4_rot q_full size overflow"))?;
            let kv_elems = n_kv_heads
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("bonsai_qkv_prep_q4_rot kv size overflow"))?;
            let slot = pos % kv_capacity;
            let k_head_bytes = precision.k_bytes_per_head_vec(head_dim);
            let v_head_bytes = precision.v_bytes_per_head_vec(head_dim);
            let min_k_cache_bytes = slot
                .checked_add(1)
                .and_then(|s| s.checked_mul(n_kv_heads))
                .and_then(|n| n.checked_mul(k_head_bytes))
                .ok_or_else(|| anyhow!("bonsai_qkv_prep_q4_rot K cache size overflow"))?;
            let min_v_cache_bytes = slot
                .checked_add(1)
                .and_then(|s| s.checked_mul(n_kv_heads))
                .and_then(|n| n.checked_mul(v_head_bytes))
                .ok_or_else(|| anyhow!("bonsai_qkv_prep_q4_rot V cache size overflow"))?;

            validate_f32_buf_slice(
                q_full.byte_len(),
                q_full_byte_offset,
                q_full_elems,
                "bonsai_qkv_prep_q4_rot q_full",
            )?;
            validate_f32_buf_slice(
                k.byte_len(),
                k_byte_offset,
                kv_elems,
                "bonsai_qkv_prep_q4_rot k",
            )?;
            validate_f32_buf_slice(
                v.byte_len(),
                v_byte_offset,
                kv_elems,
                "bonsai_qkv_prep_q4_rot v",
            )?;
            validate_u8_buf_slice(
                k_cache_q4.byte_len(),
                k_cache_q4_byte_offset,
                min_k_cache_bytes,
                "bonsai_qkv_prep_q4_rot k_cache_q4",
            )?;
            validate_u8_buf_slice(
                v_cache_q4.byte_len(),
                v_cache_q4_byte_offset,
                min_v_cache_bytes,
                "bonsai_qkv_prep_q4_rot v_cache_q4",
            )?;

            let (qn_buf, qn_local_off) = weights_region.resolve_slice(
                q_norm_byte_offset,
                head_dim
                    .checked_mul(q_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("bonsai_qkv_prep_q4_rot q_norm size overflow"))?,
            )?;
            let (kn_buf, kn_local_off) = weights_region.resolve_slice(
                k_norm_byte_offset,
                head_dim
                    .checked_mul(k_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("bonsai_qkv_prep_q4_rot k_norm size overflow"))?,
            )?;

            let neg_2_ln_base_over_rope_dim = if rope_dim > 0 {
                (-2.0 * f64::from(rope_freq_base).ln() / (rope_dim as f64)) as f32
            } else {
                0.0
            };

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = QkvPrepExtParams {
                q_norm_byte_offset: qn_local_off,
                k_norm_byte_offset: kn_local_off,
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_head_kv: u32::try_from(n_kv_heads).context("n_kv_heads exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(padded_head_dim)
                    .context("padded_head_dim exceeds u32::MAX")?,
                rot_block_size: u32::try_from(rot_block_size)
                    .context("rot_block_size exceeds u32::MAX")?,
                rope_dim: u32::try_from(rope_dim).context("rope_dim exceeds u32::MAX")?,
                pos: u32::try_from(pos).context("pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                pos_scaled: pos as f32,
                rms_eps,
                neg_2_ln_base_over_rope_dim,
                norm_weight_offset: 0.0,
                q_norm_type,
                k_norm_type,
                kv_mode,
                _pad: 0,
            };

            let tg_threads = padded_head_dim.clamp(32, 256);
            let tg_mem_bytes = align_threadgroup_mem_16(
                (padded_head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "bonsai_qkv_prep_q4_rot",
            )?;
            let grid = MtlSize {
                width: n_head + 2 * n_kv_heads,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_threads,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_bonsai_q4 = self
                .backend
                .get_pso(&self.backend.pso_bonsai_qkv_prep_q4_rot)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_bonsai_q4);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q_full.as_mtl_ptr(),
                    q_full_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k.as_mtl_ptr(),
                    k_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v.as_mtl_ptr(),
                    v_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qn_buf.as_mtl_ptr(),
                    0,
                    3,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    kn_buf.as_mtl_ptr(),
                    0,
                    4,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache_q4.as_mtl_ptr(),
                    k_cache_q4_byte_offset,
                    5,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache_q4.as_mtl_ptr(),
                    v_cache_q4_byte_offset,
                    6,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const QkvPrepExtParams).cast::<c_void>(),
                    std::mem::size_of::<QkvPrepExtParams>(),
                    7,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode TRUE 4-bit GPU FlashAttention-2 decode directly over packed
        /// `RotatedQ4_0` (`18 B / 32`) GPU KV caches across half-open range
        /// `start_pos..end_pos` (`slot = pos % kv_capacity`).
        ///
        /// Rotates `q` once in threadgroup memory via normalized Sylvester FWHT,
        /// dequantizes 4-bit K/V blocks on the fly in registers (zero inverse
        /// FWHT inside the KV loop), merges 8-simdgroup online-softmax states
        /// in rotated space, applies ONE inverse FWHT at the end, and optionally
        /// applies Bonsai `sigmoid(gate)` when `has_gate == true`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_q4_rot(
            &mut self,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            start_pos: usize,
            end_pos: usize,
            kv_capacity: usize,
            scale: f32,
            logit_softcap: f32,
            has_gate: bool,
        ) -> Result<()> {
            self.encode_flash_attn_decode_compressed(
                KvPrecision::RotatedQ4_0,
                q,
                q_byte_offset,
                k_cache_q4,
                k_cache_q4_byte_offset,
                v_cache_q4,
                v_cache_q4_byte_offset,
                attn_out,
                attn_out_byte_offset,
                n_head,
                n_head_kv,
                head_dim,
                start_pos,
                end_pos,
                kv_capacity,
                scale,
                logit_softcap,
                has_gate,
            )
        }

        /// Encode GPU FlashAttention-2 decode directly over any sub-byte
        /// compressed [`KvPrecision`] (`GsqQ4_0`, `RotatedQ4_0`, `RotatedQ4K2V`,
        /// `RotatedQ2_0`) across `start_pos..end_pos`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_compressed(
            &mut self,
            precision: KvPrecision,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            start_pos: usize,
            end_pos: usize,
            kv_capacity: usize,
            scale: f32,
            logit_softcap: f32,
            has_gate: bool,
        ) -> Result<()> {
            validate_flash_attn_decode(
                n_head,
                n_head_kv,
                head_dim,
                start_pos,
                end_pos,
                kv_capacity,
                scale,
                logit_softcap,
                "flash_attn_decode_q4_rot",
            )?;
            let (padded_head_dim, rot_block_size, kv_mode) =
                validate_kv_write_compressed(precision, n_head_kv, head_dim, kv_capacity)?;
            let out_elems = n_head
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("flash_attn_decode_q4_rot out size overflow"))?;
            let q_elems = if has_gate {
                out_elems
                    .checked_mul(2)
                    .ok_or_else(|| anyhow!("flash_attn_decode_q4_rot q_full size overflow"))?
            } else {
                out_elems
            };
            let min_slots = end_pos.min(kv_capacity);
            let k_head_bytes = precision.k_bytes_per_head_vec(head_dim);
            let v_head_bytes = precision.v_bytes_per_head_vec(head_dim);
            let k_kv_bytes = min_slots
                .checked_mul(n_head_kv)
                .and_then(|n| n.checked_mul(k_head_bytes))
                .ok_or_else(|| anyhow!("flash_attn_decode_q4_rot K cache size overflow"))?;
            let v_kv_bytes = min_slots
                .checked_mul(n_head_kv)
                .and_then(|n| n.checked_mul(v_head_bytes))
                .ok_or_else(|| anyhow!("flash_attn_decode_q4_rot V cache size overflow"))?;

            validate_f32_buf_slice(
                q.byte_len(),
                q_byte_offset,
                q_elems,
                "flash_attn_decode_q4_rot q",
            )?;
            validate_u8_buf_slice(
                k_cache_q4.byte_len(),
                k_cache_q4_byte_offset,
                k_kv_bytes,
                "flash_attn_decode_q4_rot k_cache_q4",
            )?;
            validate_u8_buf_slice(
                v_cache_q4.byte_len(),
                v_cache_q4_byte_offset,
                v_kv_bytes,
                "flash_attn_decode_q4_rot v_cache_q4",
            )?;
            validate_f32_buf_slice(
                attn_out.byte_len(),
                attn_out_byte_offset,
                out_elems,
                "flash_attn_decode_q4_rot attn_out",
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = FlashAttnDecodeParams {
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_head_kv: u32::try_from(n_head_kv).context("n_head_kv exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(padded_head_dim)
                    .context("padded_head_dim exceeds u32::MAX")?,
                rot_block_size: u32::try_from(rot_block_size)
                    .context("rot_block_size exceeds u32::MAX")?,
                start_pos: u32::try_from(start_pos).context("start_pos exceeds u32::MAX")?,
                end_pos: u32::try_from(end_pos).context("end_pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                scale,
                logit_softcap,
                inv_logit_softcap: if logit_softcap > 0.0 {
                    1.0f32 / logit_softcap
                } else {
                    0.0
                },
                has_gate: u32::from(has_gate),
                kv_mode,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            };
            let tg_mem_bytes = align_threadgroup_mem_16(
                (8 * padded_head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "flash_attn_decode_q4_rot",
            )?;
            let grid = MtlSize {
                width: n_head,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_fa_q4 = self
                .backend
                .get_pso(&self.backend.pso_flash_attn_decode_q4_rot)?;
            // SAFETY: Retained Metal handles, validated bounds, dynamic TG memory <= device limit.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_fa_q4);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q.as_mtl_ptr(),
                    q_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache_q4.as_mtl_ptr(),
                    k_cache_q4_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache_q4.as_mtl_ptr(),
                    v_cache_q4_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    attn_out.as_mtl_ptr(),
                    attn_out_byte_offset,
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const FlashAttnDecodeParams).cast::<c_void>(),
                    std::mem::size_of::<FlashAttnDecodeParams>(),
                    4,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode FlashAttention-2 single-token decode reading 3.5-bit TurboQuant+QJL
        /// Keys (`28 B / 64 elems`) and 2.25-bit randomized-FWHT Lloyd-Max Values
        /// (`18 B / 64 elems`), achieving `5.57x` KV compression vs `F16` on Apple Metal.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_turboquant_k3v2(
            &mut self,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k_cache_tq: &MetalBuffer,
            k_cache_tq_byte_offset: usize,
            v_cache_q2: &MetalBuffer,
            v_cache_q2_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            start_pos: usize,
            end_pos: usize,
            kv_capacity: usize,
            scale: f32,
            logit_softcap: f32,
            has_gate: bool,
        ) -> Result<()> {
            validate_flash_attn_decode(
                n_head,
                n_head_kv,
                head_dim,
                start_pos,
                end_pos,
                kv_capacity,
                scale,
                logit_softcap,
                "flash_attn_decode_turboquant_k3v2",
            )?;
            let (padded_head_dim, rot_block_size) =
                validate_kv_write_turboquant_k3v2(n_head_kv, head_dim, kv_capacity)?;
            let out_elems = n_head
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("flash_attn_decode_turboquant_k3v2 out size overflow"))?;
            let q_elems = if has_gate {
                out_elems.checked_mul(2).ok_or_else(|| {
                    anyhow!("flash_attn_decode_turboquant_k3v2 q_full size overflow")
                })?
            } else {
                out_elems
            };
            let min_slots = end_pos.min(kv_capacity);
            let k_head_bytes = kv_turboquant_k3_head_bytes(head_dim);
            let v_head_bytes = kv_q2_rot_head_bytes(head_dim);
            let k_kv_bytes = min_slots
                .checked_mul(n_head_kv)
                .and_then(|n| n.checked_mul(k_head_bytes))
                .ok_or_else(|| {
                    anyhow!("flash_attn_decode_turboquant_k3v2 k_cache size overflow")
                })?;
            let v_kv_bytes = min_slots
                .checked_mul(n_head_kv)
                .and_then(|n| n.checked_mul(v_head_bytes))
                .ok_or_else(|| {
                    anyhow!("flash_attn_decode_turboquant_k3v2 v_cache size overflow")
                })?;

            validate_f32_buf_slice(
                q.byte_len(),
                q_byte_offset,
                q_elems,
                "flash_attn_decode_turboquant_k3v2 q",
            )?;
            validate_u8_buf_slice(
                k_cache_tq.byte_len(),
                k_cache_tq_byte_offset,
                k_kv_bytes,
                "flash_attn_decode_turboquant_k3v2 k_cache_tq",
            )?;
            validate_u8_buf_slice(
                v_cache_q2.byte_len(),
                v_cache_q2_byte_offset,
                v_kv_bytes,
                "flash_attn_decode_turboquant_k3v2 v_cache_q2",
            )?;
            validate_f32_buf_slice(
                attn_out.byte_len(),
                attn_out_byte_offset,
                out_elems,
                "flash_attn_decode_turboquant_k3v2 attn_out",
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = FlashAttnDecodeParams {
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_head_kv: u32::try_from(n_head_kv).context("n_head_kv exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(padded_head_dim)
                    .context("padded_head_dim exceeds u32::MAX")?,
                rot_block_size: u32::try_from(rot_block_size)
                    .context("rot_block_size exceeds u32::MAX")?,
                start_pos: u32::try_from(start_pos).context("start_pos exceeds u32::MAX")?,
                end_pos: u32::try_from(end_pos).context("end_pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                scale,
                logit_softcap,
                inv_logit_softcap: if logit_softcap > 0.0 {
                    1.0f32 / logit_softcap
                } else {
                    0.0
                },
                has_gate: u32::from(has_gate),
                kv_mode: 0,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            };
            let tg_mem_bytes = align_threadgroup_mem_16(
                (8 * padded_head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "flash_attn_decode_turboquant_k3v2",
            )?;
            let grid = MtlSize {
                width: n_head,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: 256,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_fa_tq = self
                .backend
                .get_pso(&self.backend.pso_flash_attn_decode_turboquant_k3v2)?;
            // SAFETY: Retained Metal handles, validated bounds, dynamic TG memory <= device limit.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_fa_tq);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q.as_mtl_ptr(),
                    q_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache_tq.as_mtl_ptr(),
                    k_cache_tq_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache_q2.as_mtl_ptr(),
                    v_cache_q2_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    attn_out.as_mtl_ptr(),
                    attn_out_byte_offset,
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const FlashAttnDecodeParams).cast::<c_void>(),
                    std::mem::size_of::<FlashAttnDecodeParams>(),
                    4,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode the complete Bonsai-27B single-token Full Attention step
        /// backed by 4-bit `RotatedQ4_0` GPU KV cache
        /// (`encode_bonsai_qkv_prep_and_kv_write_q4_rot` -> `memory_barrier` ->
        /// `encode_flash_attn_decode_q4_rot`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_step_q4_rot(
            &mut self,
            q_full: &MetalBuffer,
            q_full_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_kv_heads: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_freq_base: f32,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
        ) -> Result<()> {
            self.encode_bonsai_full_attn_step_compressed(
                KvPrecision::RotatedQ4_0,
                q_full,
                q_full_byte_offset,
                k,
                k_byte_offset,
                v,
                v_byte_offset,
                weights_region,
                q_norm_byte_offset,
                q_norm_qtype,
                k_norm_byte_offset,
                k_norm_qtype,
                k_cache_q4,
                k_cache_q4_byte_offset,
                v_cache_q4,
                v_cache_q4_byte_offset,
                attn_out,
                attn_out_byte_offset,
                n_head,
                n_kv_heads,
                head_dim,
                rope_dim,
                rope_freq_base,
                pos,
                kv_capacity,
                rms_eps,
            )
        }

        /// Encode the complete Bonsai-27B single-token Full Attention step
        /// backed by any sub-byte compressed [`KvPrecision`] (`GsqQ4_0`,
        /// `RotatedQ4_0`, `RotatedQ4K2V`, `RotatedQ2_0`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_step_compressed(
            &mut self,
            precision: KvPrecision,
            q_full: &MetalBuffer,
            q_full_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache_q4: &MetalBuffer,
            k_cache_q4_byte_offset: usize,
            v_cache_q4: &MetalBuffer,
            v_cache_q4_byte_offset: usize,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            n_head: usize,
            n_kv_heads: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_freq_base: f32,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
        ) -> Result<()> {
            self.encode_bonsai_qkv_prep_and_kv_write_compressed(
                precision,
                q_full,
                q_full_byte_offset,
                k,
                k_byte_offset,
                v,
                v_byte_offset,
                weights_region,
                q_norm_byte_offset,
                q_norm_qtype,
                k_norm_byte_offset,
                k_norm_qtype,
                k_cache_q4,
                k_cache_q4_byte_offset,
                v_cache_q4,
                v_cache_q4_byte_offset,
                n_head,
                n_kv_heads,
                head_dim,
                rope_dim,
                rope_freq_base,
                pos,
                kv_capacity,
                rms_eps,
            )?;
            self.memory_barrier()?;
            let end_pos = pos
                .checked_add(1)
                .ok_or_else(|| anyhow!("bonsai_full_attn_step_q4_rot pos overflow"))?;
            let start_pos = end_pos.saturating_sub(kv_capacity);
            self.encode_flash_attn_decode_compressed(
                precision,
                q_full,
                q_full_byte_offset,
                k_cache_q4,
                k_cache_q4_byte_offset,
                v_cache_q4,
                v_cache_q4_byte_offset,
                attn_out,
                attn_out_byte_offset,
                n_head,
                n_kv_heads,
                head_dim,
                start_pos,
                end_pos,
                kv_capacity,
                1.0f32 / (head_dim as f32).sqrt(),
                0.0,
                true,
            )
        }

        /// Encode Gemma 3 per-head `q_norm` / `k_norm` RMSNorm + NeoX half-split
        /// RoPE (`rope_theta`, `rope_scaling_factor`, `pos`) fused with GPU KV
        /// write into either `F16` (`use_q4_rot == false`) or 4-bit `RotatedQ4_0`
        /// (`use_q4_rot == true`) cache at ring slot `pos % kv_capacity`.
        ///
        /// Set `unit_offset_norm = true` for raw `(1.0 + w)` Gemma 3 weights or
        /// `false` for GGUF norm weights with `+1.0` already baked in (matching
        /// `native_gemma3.rs`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_gemma3_qkv_prep_and_kv_write(
            &mut self,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_theta: f32,
            rope_scaling_factor: f32,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
            unit_offset_norm: bool,
            use_q4_rot: bool,
        ) -> Result<()> {
            let prec = if use_q4_rot {
                KvPrecision::RotatedQ4_0
            } else {
                KvPrecision::F16
            };
            self.encode_gemma3_qkv_prep_and_kv_write_precision(
                prec,
                q,
                q_byte_offset,
                k,
                k_byte_offset,
                v,
                v_byte_offset,
                weights_region,
                q_norm_byte_offset,
                q_norm_qtype,
                k_norm_byte_offset,
                k_norm_qtype,
                k_cache,
                k_cache_byte_offset,
                v_cache,
                v_cache_byte_offset,
                n_head,
                n_head_kv,
                head_dim,
                rope_dim,
                rope_theta,
                rope_scaling_factor,
                pos,
                kv_capacity,
                rms_eps,
                unit_offset_norm,
            )
        }

        /// Encode Gemma 3 QKV prep + GPU KV write for `F16` or any sub-byte
        /// compressed [`KvPrecision`] (`GsqQ4_0`, `RotatedQ4_0`, `RotatedQ4K2V`,
        /// `RotatedQ2_0`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_gemma3_qkv_prep_and_kv_write_precision(
            &mut self,
            precision: KvPrecision,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            rope_dim: usize,
            rope_theta: f32,
            rope_scaling_factor: f32,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
            unit_offset_norm: bool,
        ) -> Result<()> {
            validate_gemma3_qkv_prep(
                n_head,
                n_head_kv,
                head_dim,
                rope_dim,
                rope_theta,
                rope_scaling_factor,
                kv_capacity,
                rms_eps,
            )?;
            let (q_norm_type, q_norm_elem_bytes) =
                validate_dense_scalar_qtype(q_norm_qtype, "gemma3_qkv_prep q_norm")?;
            let (k_norm_type, k_norm_elem_bytes) =
                validate_dense_scalar_qtype(k_norm_qtype, "gemma3_qkv_prep k_norm")?;

            let q_elems = n_head
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("gemma3_qkv_prep q size overflow"))?;
            let kv_elems = n_head_kv
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("gemma3_qkv_prep kv size overflow"))?;
            validate_f32_buf_slice(q.byte_len(), q_byte_offset, q_elems, "gemma3_qkv_prep q")?;
            validate_f32_buf_slice(k.byte_len(), k_byte_offset, kv_elems, "gemma3_qkv_prep k")?;
            validate_f32_buf_slice(v.byte_len(), v_byte_offset, kv_elems, "gemma3_qkv_prep v")?;

            let slot = pos % kv_capacity;
            let use_compressed = precision != KvPrecision::F16;
            let (padded_head_dim, rot_block_size, kv_mode) = if use_compressed {
                let (padded, rot, mode) =
                    validate_kv_write_compressed(precision, n_head_kv, head_dim, kv_capacity)?;
                let k_head_bytes = precision.k_bytes_per_head_vec(head_dim);
                let v_head_bytes = precision.v_bytes_per_head_vec(head_dim);
                let min_k_bytes = slot
                    .checked_add(1)
                    .and_then(|s| s.checked_mul(n_head_kv))
                    .and_then(|n| n.checked_mul(k_head_bytes))
                    .ok_or_else(|| anyhow!("gemma3_qkv_prep compressed K cache size overflow"))?;
                let min_v_bytes = slot
                    .checked_add(1)
                    .and_then(|s| s.checked_mul(n_head_kv))
                    .and_then(|n| n.checked_mul(v_head_bytes))
                    .ok_or_else(|| anyhow!("gemma3_qkv_prep compressed V cache size overflow"))?;
                validate_u8_buf_slice(
                    k_cache.byte_len(),
                    k_cache_byte_offset,
                    min_k_bytes,
                    "gemma3_qkv_prep k_cache_q4",
                )?;
                validate_u8_buf_slice(
                    v_cache.byte_len(),
                    v_cache_byte_offset,
                    min_v_bytes,
                    "gemma3_qkv_prep v_cache_q4",
                )?;
                (padded, rot, mode)
            } else {
                let min_elems = slot
                    .checked_add(1)
                    .and_then(|s| s.checked_mul(kv_elems))
                    .ok_or_else(|| anyhow!("gemma3_qkv_prep f16 cache size overflow"))?;
                validate_f16_buf_slice(
                    k_cache.byte_len(),
                    k_cache_byte_offset,
                    min_elems,
                    "gemma3_qkv_prep k_cache_f16",
                )?;
                validate_f16_buf_slice(
                    v_cache.byte_len(),
                    v_cache_byte_offset,
                    min_elems,
                    "gemma3_qkv_prep v_cache_f16",
                )?;
                (head_dim, 32, 0)
            };

            let (qn_buf, qn_local_off) = weights_region.resolve_slice(
                q_norm_byte_offset,
                head_dim
                    .checked_mul(q_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("gemma3_qkv_prep q_norm size overflow"))?,
            )?;
            let (kn_buf, kn_local_off) = weights_region.resolve_slice(
                k_norm_byte_offset,
                head_dim
                    .checked_mul(k_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("gemma3_qkv_prep k_norm size overflow"))?,
            )?;

            let neg_2_ln_base_over_rope_dim = if rope_dim > 0 {
                (-2.0 * f64::from(rope_theta).ln() / (rope_dim as f64)) as f32
            } else {
                0.0
            };
            let pos_scaled = ((pos as f64) / f64::from(rope_scaling_factor)) as f32;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = QkvPrepExtParams {
                q_norm_byte_offset: qn_local_off,
                k_norm_byte_offset: kn_local_off,
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_head_kv: u32::try_from(n_head_kv).context("n_head_kv exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(padded_head_dim)
                    .context("padded_head_dim exceeds u32::MAX")?,
                rot_block_size: u32::try_from(rot_block_size)
                    .context("rot_block_size exceeds u32::MAX")?,
                rope_dim: u32::try_from(rope_dim).context("rope_dim exceeds u32::MAX")?,
                pos: u32::try_from(pos).context("pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                pos_scaled,
                rms_eps,
                neg_2_ln_base_over_rope_dim,
                norm_weight_offset: if unit_offset_norm { 1.0f32 } else { 0.0f32 },
                q_norm_type,
                k_norm_type,
                kv_mode,
                _pad: 0,
            };

            let tg_threads = if use_compressed {
                padded_head_dim.clamp(32, 256)
            } else {
                head_dim.next_multiple_of(32).clamp(32, 256)
            };
            let tg_mem_bytes = align_threadgroup_mem_16(
                (padded_head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "gemma3_qkv_prep",
            )?;
            let grid = MtlSize {
                width: if use_compressed {
                    n_head + 2 * n_head_kv
                } else {
                    n_head + n_head_kv
                },
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_threads,
                height: 1,
                depth: 1,
            };
            let pso = if use_compressed {
                self.backend
                    .get_pso(&self.backend.pso_gemma3_qkv_prep_q4_rot)?
            } else {
                self.backend
                    .get_pso(&self.backend.pso_gemma3_qkv_prep_f16)?
            };
            let sels = &self.backend.sels;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q.as_mtl_ptr(),
                    q_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k.as_mtl_ptr(),
                    k_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v.as_mtl_ptr(),
                    v_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qn_buf.as_mtl_ptr(),
                    0,
                    3,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    kn_buf.as_mtl_ptr(),
                    0,
                    4,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache.as_mtl_ptr(),
                    k_cache_byte_offset,
                    5,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache.as_mtl_ptr(),
                    v_cache_byte_offset,
                    6,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const QkvPrepExtParams).cast::<c_void>(),
                    std::mem::size_of::<QkvPrepExtParams>(),
                    7,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode LFM3 fused causal depthwise `ShortConv` across `batch_size >= 1`
        /// sequential tokens in a single GPU dispatch (zero inter-token barriers):
        /// splits each token's `bcx` `[3 * n_embd]` into `(B, C, x)`, forms
        /// `bx = B * x`, evaluates causal depthwise conv1d over the `l_cache - 1`
        /// history ring plus current `bx`, updates the ring in-place, and writes
        /// post-gated `out = C * conv_out`.
        ///
        /// Caller advances its host cursor by `batch_size % (l_cache - 1)` after
        /// the command buffer succeeds.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_shortconv_step(
            &mut self,
            bcx: &MetalBuffer,
            bcx_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
            conv_state: &MetalBuffer,
            conv_state_byte_offset: usize,
            conv_weight_region: &MetalWeightRegion,
            conv_weight_byte_offset: usize,
            conv_weight_qtype: GgmlType,
            conv_cursor: u32,
            n_embd: usize,
            l_cache: usize,
            batch_size: usize,
        ) -> Result<()> {
            validate_lfm3_shortconv(n_embd, l_cache, conv_cursor, batch_size)?;
            let (weight_type, elem_bytes) =
                validate_dense_scalar_qtype(conv_weight_qtype, "lfm3_shortconv_step")?;

            let bcx_elems = batch_size
                .checked_mul(3)
                .and_then(|n| n.checked_mul(n_embd))
                .ok_or_else(|| anyhow!("lfm3_shortconv_step bcx size overflow"))?;
            let out_elems = batch_size
                .checked_mul(n_embd)
                .ok_or_else(|| anyhow!("lfm3_shortconv_step out size overflow"))?;
            let d_conv = l_cache - 1;
            let state_elems = d_conv
                .checked_mul(n_embd)
                .ok_or_else(|| anyhow!("lfm3_shortconv_step conv_state size overflow"))?;

            validate_f32_buf_slice(
                bcx.byte_len(),
                bcx_byte_offset,
                bcx_elems,
                "lfm3_shortconv_step bcx",
            )?;
            validate_f32_buf_slice(
                out.byte_len(),
                out_byte_offset,
                out_elems,
                "lfm3_shortconv_step out",
            )?;
            validate_f32_buf_slice(
                conv_state.byte_len(),
                conv_state_byte_offset,
                state_elems,
                "lfm3_shortconv_step conv_state",
            )?;
            let w_bytes = l_cache
                .checked_mul(n_embd)
                .and_then(|n| n.checked_mul(elem_bytes))
                .ok_or_else(|| anyhow!("lfm3_shortconv_step weight size overflow"))?;
            let (w_buf, local_w_off) =
                conv_weight_region.resolve_slice(conv_weight_byte_offset, w_bytes)?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = Lfm3ShortConvParams {
                weight_byte_offset: local_w_off,
                n_embd: u32::try_from(n_embd).context("lfm3_shortconv n_embd exceeds u32::MAX")?,
                l_cache: u32::try_from(l_cache)
                    .context("lfm3_shortconv l_cache exceeds u32::MAX")?,
                conv_cursor,
                batch_size: u32::try_from(batch_size)
                    .context("lfm3_shortconv batch_size exceeds u32::MAX")?,
                weight_type,
                _pad: 0,
            };
            let tg_w = 256usize;
            let grid = MtlSize {
                width: n_embd.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_sc = self
                .backend
                .get_pso(&self.backend.pso_lfm3_shortconv_step)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_sc);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    bcx.as_mtl_ptr(),
                    bcx_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    conv_state.as_mtl_ptr(),
                    conv_state_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    w_buf.as_mtl_ptr(),
                    0,
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const Lfm3ShortConvParams).cast::<c_void>(),
                    std::mem::size_of::<Lfm3ShortConvParams>(),
                    4,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode LFM3 fused per-head Q/K RMSNorm + partial/frequency-factored
        /// NeoX RoPE (using explicit `inv_freq` `[rope_dim / 2]` f32 table) +
        /// SWA/Full GPU KV write (`F16` when `use_q4_rot == false`, or 4-bit
        /// Sylvester-FWHT `RotatedQ4_0` when `use_q4_rot == true`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_qkv_prep_and_kv_write(
            &mut self,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            inv_freq: &MetalBuffer,
            inv_freq_byte_offset: usize,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            rope_dim: usize,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
            use_q4_rot: bool,
        ) -> Result<()> {
            let prec = if use_q4_rot {
                KvPrecision::RotatedQ4_0
            } else {
                KvPrecision::F16
            };
            self.encode_lfm3_qkv_prep_and_kv_write_precision(
                prec,
                q,
                q_byte_offset,
                k,
                k_byte_offset,
                v,
                v_byte_offset,
                weights_region,
                q_norm_byte_offset,
                q_norm_qtype,
                k_norm_byte_offset,
                k_norm_qtype,
                inv_freq,
                inv_freq_byte_offset,
                k_cache,
                k_cache_byte_offset,
                v_cache,
                v_cache_byte_offset,
                n_head,
                n_head_kv,
                head_dim,
                rope_dim,
                pos,
                kv_capacity,
                rms_eps,
            )
        }

        /// Encode LFM3 fused per-head Q/K RMSNorm + partial/frequency-factored
        /// NeoX RoPE + SWA/Full GPU KV write for `F16` or any sub-byte
        /// compressed [`KvPrecision`] (`GsqQ4_0`, `RotatedQ4_0`, `RotatedQ4K2V`,
        /// `RotatedQ2_0`).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_qkv_prep_and_kv_write_precision(
            &mut self,
            precision: KvPrecision,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            inv_freq: &MetalBuffer,
            inv_freq_byte_offset: usize,
            k_cache: &MetalBuffer,
            k_cache_byte_offset: usize,
            v_cache: &MetalBuffer,
            v_cache_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            rope_dim: usize,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
        ) -> Result<()> {
            validate_lfm3_qkv_prep(n_head, n_head_kv, head_dim, rope_dim, kv_capacity, rms_eps)?;
            let (q_norm_type, q_norm_elem_bytes) =
                validate_dense_scalar_qtype(q_norm_qtype, "lfm3_qkv_prep q_norm")?;
            let (k_norm_type, k_norm_elem_bytes) =
                validate_dense_scalar_qtype(k_norm_qtype, "lfm3_qkv_prep k_norm")?;

            let q_elems = n_head
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("lfm3_qkv_prep q size overflow"))?;
            let kv_elems = n_head_kv
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("lfm3_qkv_prep kv size overflow"))?;
            let half_rope = rope_dim / 2;
            validate_f32_buf_slice(q.byte_len(), q_byte_offset, q_elems, "lfm3_qkv_prep q")?;
            validate_f32_buf_slice(k.byte_len(), k_byte_offset, kv_elems, "lfm3_qkv_prep k")?;
            validate_f32_buf_slice(v.byte_len(), v_byte_offset, kv_elems, "lfm3_qkv_prep v")?;
            validate_f32_buf_slice(
                inv_freq.byte_len(),
                inv_freq_byte_offset,
                half_rope,
                "lfm3_qkv_prep inv_freq",
            )?;

            let slot = pos % kv_capacity;
            let use_compressed = precision != KvPrecision::F16;
            let (padded_head_dim, rot_block_size, kv_mode) = if use_compressed {
                let (padded, rot, mode) =
                    validate_kv_write_compressed(precision, n_head_kv, head_dim, kv_capacity)?;
                let k_head_bytes = precision.k_bytes_per_head_vec(head_dim);
                let v_head_bytes = precision.v_bytes_per_head_vec(head_dim);
                let min_k_bytes = slot
                    .checked_add(1)
                    .and_then(|s| s.checked_mul(n_head_kv))
                    .and_then(|n| n.checked_mul(k_head_bytes))
                    .ok_or_else(|| anyhow!("lfm3_qkv_prep compressed K cache size overflow"))?;
                let min_v_bytes = slot
                    .checked_add(1)
                    .and_then(|s| s.checked_mul(n_head_kv))
                    .and_then(|n| n.checked_mul(v_head_bytes))
                    .ok_or_else(|| anyhow!("lfm3_qkv_prep compressed V cache size overflow"))?;
                validate_u8_buf_slice(
                    k_cache.byte_len(),
                    k_cache_byte_offset,
                    min_k_bytes,
                    "lfm3_qkv_prep k_cache_q4",
                )?;
                validate_u8_buf_slice(
                    v_cache.byte_len(),
                    v_cache_byte_offset,
                    min_v_bytes,
                    "lfm3_qkv_prep v_cache_q4",
                )?;
                (padded, rot, mode)
            } else {
                let min_elems = slot
                    .checked_add(1)
                    .and_then(|s| s.checked_mul(kv_elems))
                    .ok_or_else(|| anyhow!("lfm3_qkv_prep f16 cache size overflow"))?;
                validate_f16_buf_slice(
                    k_cache.byte_len(),
                    k_cache_byte_offset,
                    min_elems,
                    "lfm3_qkv_prep k_cache_f16",
                )?;
                validate_f16_buf_slice(
                    v_cache.byte_len(),
                    v_cache_byte_offset,
                    min_elems,
                    "lfm3_qkv_prep v_cache_f16",
                )?;
                (head_dim, 32, 0)
            };

            let (qn_buf, qn_local_off) = weights_region.resolve_slice(
                q_norm_byte_offset,
                head_dim
                    .checked_mul(q_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("lfm3_qkv_prep q_norm size overflow"))?,
            )?;
            let (kn_buf, kn_local_off) = weights_region.resolve_slice(
                k_norm_byte_offset,
                head_dim
                    .checked_mul(k_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("lfm3_qkv_prep k_norm size overflow"))?,
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = Lfm3QkvPrepParams {
                q_norm_byte_offset: qn_local_off,
                k_norm_byte_offset: kn_local_off,
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_head_kv: u32::try_from(n_head_kv).context("n_head_kv exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(padded_head_dim)
                    .context("padded_head_dim exceeds u32::MAX")?,
                rot_block_size: u32::try_from(rot_block_size)
                    .context("rot_block_size exceeds u32::MAX")?,
                rope_dim: u32::try_from(rope_dim).context("rope_dim exceeds u32::MAX")?,
                pos: u32::try_from(pos).context("pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                rms_eps,
                q_norm_type,
                k_norm_type,
                kv_mode,
            };

            let tg_threads = if use_compressed {
                padded_head_dim.clamp(32, 256)
            } else {
                head_dim.next_multiple_of(32).clamp(32, 256)
            };
            let tg_mem_bytes = align_threadgroup_mem_16(
                (padded_head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "lfm3_qkv_prep",
            )?;
            let grid = MtlSize {
                width: if use_compressed {
                    n_head + 2 * n_head_kv
                } else {
                    n_head + n_head_kv
                },
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_threads,
                height: 1,
                depth: 1,
            };
            let pso = if use_compressed {
                self.backend
                    .get_pso(&self.backend.pso_lfm3_qkv_prep_q4_rot)?
            } else {
                self.backend.get_pso(&self.backend.pso_lfm3_qkv_prep_f16)?
            };
            let sels = &self.backend.sels;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q.as_mtl_ptr(),
                    q_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k.as_mtl_ptr(),
                    k_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v.as_mtl_ptr(),
                    v_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qn_buf.as_mtl_ptr(),
                    0,
                    3,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    kn_buf.as_mtl_ptr(),
                    0,
                    4,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache.as_mtl_ptr(),
                    k_cache_byte_offset,
                    5,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache.as_mtl_ptr(),
                    v_cache_byte_offset,
                    6,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    inv_freq.as_mtl_ptr(),
                    inv_freq_byte_offset,
                    7,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const Lfm3QkvPrepParams).cast::<c_void>(),
                    std::mem::size_of::<Lfm3QkvPrepParams>(),
                    8,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode LFM3 per-head Q/K RMSNorm + NeoX RoPE fused with direct
        /// `TurboQuantK3V2` GPU KV write (`28 B / 64` unbiased QJL Keys +
        /// `18 B / 64` 2-bit randomized-FWHT Lloyd-Max Values).
        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
            &mut self,
            q: &MetalBuffer,
            q_byte_offset: usize,
            k: &MetalBuffer,
            k_byte_offset: usize,
            v: &MetalBuffer,
            v_byte_offset: usize,
            weights_region: &MetalWeightRegion,
            q_norm_byte_offset: usize,
            q_norm_qtype: GgmlType,
            k_norm_byte_offset: usize,
            k_norm_qtype: GgmlType,
            inv_freq: &MetalBuffer,
            inv_freq_byte_offset: usize,
            k_cache_tq: &MetalBuffer,
            k_cache_tq_byte_offset: usize,
            v_cache_q2: &MetalBuffer,
            v_cache_q2_byte_offset: usize,
            n_head: usize,
            n_head_kv: usize,
            head_dim: usize,
            rope_dim: usize,
            pos: usize,
            kv_capacity: usize,
            rms_eps: f32,
        ) -> Result<()> {
            validate_lfm3_qkv_prep(n_head, n_head_kv, head_dim, rope_dim, kv_capacity, rms_eps)?;
            let (q_norm_type, q_norm_elem_bytes) =
                validate_dense_scalar_qtype(q_norm_qtype, "lfm3_qkv_prep_tq q_norm")?;
            let (k_norm_type, k_norm_elem_bytes) =
                validate_dense_scalar_qtype(k_norm_qtype, "lfm3_qkv_prep_tq k_norm")?;

            let q_elems = n_head
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("lfm3_qkv_prep_tq q size overflow"))?;
            let kv_elems = n_head_kv
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("lfm3_qkv_prep_tq kv size overflow"))?;
            let half_rope = rope_dim / 2;
            validate_f32_buf_slice(q.byte_len(), q_byte_offset, q_elems, "lfm3_qkv_prep_tq q")?;
            validate_f32_buf_slice(k.byte_len(), k_byte_offset, kv_elems, "lfm3_qkv_prep_tq k")?;
            validate_f32_buf_slice(v.byte_len(), v_byte_offset, kv_elems, "lfm3_qkv_prep_tq v")?;
            validate_f32_buf_slice(
                inv_freq.byte_len(),
                inv_freq_byte_offset,
                half_rope,
                "lfm3_qkv_prep_tq inv_freq",
            )?;

            let slot = pos % kv_capacity;
            let (padded_head_dim, rot_block_size) =
                validate_kv_write_turboquant_k3v2(n_head_kv, head_dim, kv_capacity)?;
            let k_head_bytes = kv_turboquant_k3_head_bytes(head_dim);
            let v_head_bytes = kv_q2_rot_head_bytes(head_dim);
            let min_k_bytes = slot
                .checked_add(1)
                .and_then(|s| s.checked_mul(n_head_kv))
                .and_then(|n| n.checked_mul(k_head_bytes))
                .ok_or_else(|| anyhow!("lfm3_qkv_prep_tq k_cache size overflow"))?;
            let min_v_bytes = slot
                .checked_add(1)
                .and_then(|s| s.checked_mul(n_head_kv))
                .and_then(|n| n.checked_mul(v_head_bytes))
                .ok_or_else(|| anyhow!("lfm3_qkv_prep_tq v_cache size overflow"))?;
            validate_u8_buf_slice(
                k_cache_tq.byte_len(),
                k_cache_tq_byte_offset,
                min_k_bytes,
                "lfm3_qkv_prep_tq k_cache_tq",
            )?;
            validate_u8_buf_slice(
                v_cache_q2.byte_len(),
                v_cache_q2_byte_offset,
                min_v_bytes,
                "lfm3_qkv_prep_tq v_cache_q2",
            )?;

            let (qn_buf, qn_local_off) = weights_region.resolve_slice(
                q_norm_byte_offset,
                head_dim
                    .checked_mul(q_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("lfm3_qkv_prep_tq q_norm size overflow"))?,
            )?;
            let (kn_buf, kn_local_off) = weights_region.resolve_slice(
                k_norm_byte_offset,
                head_dim
                    .checked_mul(k_norm_elem_bytes)
                    .ok_or_else(|| anyhow!("lfm3_qkv_prep_tq k_norm size overflow"))?,
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = Lfm3QkvPrepParams {
                q_norm_byte_offset: qn_local_off,
                k_norm_byte_offset: kn_local_off,
                n_head: u32::try_from(n_head).context("n_head exceeds u32::MAX")?,
                n_head_kv: u32::try_from(n_head_kv).context("n_head_kv exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
                padded_head_dim: u32::try_from(padded_head_dim)
                    .context("padded_head_dim exceeds u32::MAX")?,
                rot_block_size: u32::try_from(rot_block_size)
                    .context("rot_block_size exceeds u32::MAX")?,
                rope_dim: u32::try_from(rope_dim).context("rope_dim exceeds u32::MAX")?,
                pos: u32::try_from(pos).context("pos exceeds u32::MAX")?,
                kv_capacity: u32::try_from(kv_capacity).context("kv_capacity exceeds u32::MAX")?,
                rms_eps,
                q_norm_type,
                k_norm_type,
                kv_mode: 0,
            };

            let tg_threads = padded_head_dim.clamp(64, 256);
            let tg_mem_bytes = align_threadgroup_mem_16(
                (padded_head_dim + 16) * std::mem::size_of::<f32>(),
                self.backend.max_tg_mem_bytes,
                "lfm3_qkv_prep_turboquant_k3v2",
            )?;
            let grid = MtlSize {
                width: n_head + 2 * n_head_kv,
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_threads,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_lfm3_tq = self
                .backend
                .get_pso(&self.backend.pso_lfm3_qkv_prep_turboquant_k3v2)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_lfm3_tq);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    q.as_mtl_ptr(),
                    q_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k.as_mtl_ptr(),
                    k_byte_offset,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v.as_mtl_ptr(),
                    v_byte_offset,
                    2,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    qn_buf.as_mtl_ptr(),
                    0,
                    3,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    kn_buf.as_mtl_ptr(),
                    0,
                    4,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    k_cache_tq.as_mtl_ptr(),
                    k_cache_tq_byte_offset,
                    5,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    v_cache_q2.as_mtl_ptr(),
                    v_cache_q2_byte_offset,
                    6,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    inv_freq.as_mtl_ptr(),
                    inv_freq_byte_offset,
                    7,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const Lfm3QkvPrepParams).cast::<c_void>(),
                    std::mem::size_of::<Lfm3QkvPrepParams>(),
                    8,
                );
                msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_mem_bytes, 0);
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode LFM3 per-head scalar sigmoid attention output gate in-place:
        /// `attn_out[h * head_dim + d] *= sigmoid(gate[h])` for `h in 0..n_total_heads`.
        ///
        /// Supports both single-token decode (`n_total_heads = n_head`) and batched
        /// multi-token prefill (`n_total_heads = batch_size * n_head`) in ONE dispatch.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_head_sigmoid_gate_inplace(
            &mut self,
            attn_out: &MetalBuffer,
            attn_out_byte_offset: usize,
            gate: &MetalBuffer,
            gate_byte_offset: usize,
            n_total_heads: usize,
            head_dim: usize,
        ) -> Result<()> {
            validate_lfm3_head_gate(n_total_heads, head_dim)?;
            let total = n_total_heads
                .checked_mul(head_dim)
                .ok_or_else(|| anyhow!("lfm3_head_sigmoid_gate size overflow"))?;
            validate_f32_buf_slice(
                attn_out.byte_len(),
                attn_out_byte_offset,
                total,
                "lfm3_head_sigmoid_gate attn_out",
            )?;
            validate_f32_buf_slice(
                gate.byte_len(),
                gate_byte_offset,
                n_total_heads,
                "lfm3_head_sigmoid_gate gate",
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = Lfm3HeadGateParams {
                n_total_heads: u32::try_from(n_total_heads)
                    .context("n_total_heads exceeds u32::MAX")?,
                head_dim: u32::try_from(head_dim).context("head_dim exceeds u32::MAX")?,
            };
            let tg_w = 256usize;
            let grid = MtlSize {
                width: total.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_gate = self
                .backend
                .get_pso(&self.backend.pso_lfm3_head_sigmoid_gate)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_gate);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    attn_out.as_mtl_ptr(),
                    attn_out_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    gate.as_mtl_ptr(),
                    gate_byte_offset,
                    1,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const Lfm3HeadGateParams).cast::<c_void>(),
                    std::mem::size_of::<Lfm3HeadGateParams>(),
                    2,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Inkling-2-Mini batched exact SiTU-GLU across `k_used` active
        /// experts: `beta * tanh(g / beta) * sigmoid(g) * (lb > 0 ? lb * tanh(u / lb) : u)`.
        ///
        /// Input `gate_up` has layout `[k_used, 2 * inter_dim]` where each expert
        /// slice is split `[gate (inter_dim) | up (inter_dim)]` (matching
        /// `native_inkling2.rs`), writing `[k_used, inter_dim]` into `out`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_situ_glu_batch(
            &mut self,
            gate_up: &MetalBuffer,
            gate_up_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
            k_used: usize,
            inter_dim: usize,
            situ_beta: f32,
            situ_linear_beta: f32,
        ) -> Result<()> {
            validate_situ_glu_batch(k_used, inter_dim, situ_beta, situ_linear_beta)?;
            let out_elems = k_used
                .checked_mul(inter_dim)
                .ok_or_else(|| anyhow!("situ_glu_batch output length overflow"))?;
            let in_elems = out_elems
                .checked_mul(2)
                .ok_or_else(|| anyhow!("situ_glu_batch input length overflow"))?;
            validate_f32_buf_slice(
                gate_up.byte_len(),
                gate_up_byte_offset,
                in_elems,
                "situ_glu_batch gate_up",
            )?;
            validate_f32_buf_slice(
                out.byte_len(),
                out_byte_offset,
                out_elems,
                "situ_glu_batch out",
            )?;

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = SituGluBatchParams {
                k_used: u32::try_from(k_used).context("situ_glu_batch k_used exceeds u32::MAX")?,
                inter_dim: u32::try_from(inter_dim)
                    .context("situ_glu_batch inter_dim exceeds u32::MAX")?,
                situ_beta,
                inv_situ_beta: 1.0f32 / situ_beta,
                situ_linear_beta,
                inv_situ_linear_beta: if situ_linear_beta > 0.0 {
                    1.0f32 / situ_linear_beta
                } else {
                    0.0f32
                },
            };

            let tg_w = 256usize;
            let grid = MtlSize {
                width: out_elems.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_situ = self.backend.get_pso(&self.backend.pso_situ_glu_batch)?;
            // SAFETY: Retained Metal handles and validated bounds.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_situ);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    gate_up.as_mtl_ptr(),
                    gate_up_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    1,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const SituGluBatchParams).cast::<c_void>(),
                    std::mem::size_of::<SituGluBatchParams>(),
                    2,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode Inkling-2-Mini MoE weighted sum across `routing_weights.len()`
        /// active expert outputs (`[k_used, dim]` in `expert_outs`) plus an
        /// optional shared expert output (`shared_out`), writing `[dim]` into `out`.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_moe_weighted_sum(
            &mut self,
            expert_outs: &MetalBuffer,
            expert_outs_byte_offset: usize,
            routing_weights: &[f32],
            shared_out: Option<(&MetalBuffer, usize)>,
            out: &MetalBuffer,
            out_byte_offset: usize,
            dim: usize,
        ) -> Result<()> {
            let k_used = routing_weights.len();
            validate_moe_weighted_sum(dim, k_used)?;
            let exp_elems = k_used
                .checked_mul(dim)
                .ok_or_else(|| anyhow!("moe_weighted_sum expert_outs length overflow"))?;
            validate_f32_buf_slice(
                expert_outs.byte_len(),
                expert_outs_byte_offset,
                exp_elems,
                "moe_weighted_sum expert_outs",
            )?;
            validate_f32_buf_slice(out.byte_len(), out_byte_offset, dim, "moe_weighted_sum out")?;

            let (shared_ptr, shared_off, has_shared) = match shared_out {
                Some((sb, off)) => {
                    validate_f32_buf_slice(sb.byte_len(), off, dim, "moe_weighted_sum shared_out")?;
                    (sb.as_mtl_ptr(), off, 1u32)
                }
                None => (expert_outs.as_mtl_ptr(), expert_outs_byte_offset, 0u32),
            };

            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let params = MoeWeightedSumParams {
                dim: u32::try_from(dim).context("moe_weighted_sum dim exceeds u32::MAX")?,
                k_used: u32::try_from(k_used)
                    .context("moe_weighted_sum k_used exceeds u32::MAX")?,
                has_shared,
                _pad: 0,
            };

            let tg_w = 256usize;
            let grid = MtlSize {
                width: dim.div_ceil(tg_w),
                height: 1,
                depth: 1,
            };
            let tg = MtlSize {
                width: tg_w,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let pso_moe = self.backend.get_pso(&self.backend.pso_moe_weighted_sum)?;
            // SAFETY: Retained Metal handles, validated bounds, routing_weights <= 4096 B.
            unsafe {
                msg_void_1id(enc, sels.set_compute_pipeline_state, pso_moe);
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    expert_outs.as_mtl_ptr(),
                    expert_outs_byte_offset,
                    0,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    shared_ptr,
                    shared_off,
                    1,
                );
                msg_void_buf_off_idx(
                    enc,
                    sels.set_buffer_offset_at_index,
                    out.as_mtl_ptr(),
                    out_byte_offset,
                    2,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    routing_weights.as_ptr().cast::<c_void>(),
                    std::mem::size_of_val(routing_weights),
                    3,
                );
                msg_void_bytes_len_idx(
                    enc,
                    sels.set_bytes_length_at_index,
                    (&params as *const MoeWeightedSumParams).cast::<c_void>(),
                    std::mem::size_of::<MoeWeightedSumParams>(),
                    4,
                );
                msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
            }
            self.dispatches += 1;
            Ok(())
        }

        /// Encode multi-token batched quantized prefill GEMM:
        /// `out[t, r] = dot(W[r], x[t])` for `t in 0..batch_size` (`x`: `[B, in_cols]`,
        /// `out`: `[B, out_rows]`).
        ///
        /// - When `batch_size == 1`, delegates directly to [`Self::encode_matvec_quant`].
        /// - For the 12 high-impact cohort formats (`F32`, `F16`, `BF16`, `Q8_0`,
        ///   `Q4_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_NL`, `IQ4_XS`, `IQ3_S`, `PTQ1_0`),
        ///   reads each quantized weight block **ONCE** per 16-token tile and
        ///   accumulates all `B` tokens in registers.
        /// - For all remaining supported GGML formats, cleanly emits `batch_size`
        ///   offset dispatches of [`Self::encode_matvec_quant`] inside the same
        ///   command buffer.
        #[allow(clippy::too_many_arguments)]
        pub fn encode_matvec_multi_token(
            &mut self,
            qtype: GgmlType,
            region: &MetalWeightRegion,
            weight_byte_offset: usize,
            out_rows: usize,
            in_cols: usize,
            batch_size: usize,
            x: &MetalBuffer,
            x_byte_offset: usize,
            out: &MetalBuffer,
            out_byte_offset: usize,
        ) -> Result<()> {
            ensure!(
                batch_size > 0,
                "encode_matvec_multi_token requires batch_size > 0"
            );
            if batch_size == 1 {
                return self.encode_matvec_quant(
                    qtype,
                    region,
                    weight_byte_offset,
                    out_rows,
                    in_cols,
                    x,
                    x_byte_offset,
                    out,
                    out_byte_offset,
                );
            }

            let total_x_elems = batch_size
                .checked_mul(in_cols)
                .ok_or_else(|| anyhow!("multi-token x length overflow"))?;
            let total_out_elems = batch_size
                .checked_mul(out_rows)
                .ok_or_else(|| anyhow!("multi-token out length overflow"))?;
            validate_f32_buf_slice(x.byte_len(), x_byte_offset, total_x_elems, "multi-token x")?;
            validate_f32_buf_slice(
                out.byte_len(),
                out_byte_offset,
                total_out_elems,
                "multi-token out",
            )?;

            let (row_bytes, total_w_bytes, n_blocks) = validate_multi_token_geometry(
                qtype,
                region.byte_len(),
                weight_byte_offset,
                out_rows,
                in_cols,
                batch_size,
                total_x_elems,
                total_out_elems,
            )?;

            let Some((pipe_pso, pipe_tg_threads, pipe_rows_per_tg)) =
                self.backend.multi_token_pipeline(qtype)?
            else {
                // Clean batched fallback for the remaining 10 GGML formats inside
                // the SAME Metal command buffer.
                let x_stride_bytes = in_cols * 4;
                let out_stride_bytes = out_rows * 4;
                for t in 0..batch_size {
                    self.encode_matvec_quant(
                        qtype,
                        region,
                        weight_byte_offset,
                        out_rows,
                        in_cols,
                        x,
                        x_byte_offset + t * x_stride_bytes,
                        out,
                        out_byte_offset + t * out_stride_bytes,
                    )?;
                }
                return Ok(());
            };

            let (w_buf, local_w_offset) =
                region.resolve_slice(weight_byte_offset, total_w_bytes)?;
            let enc = self
                .encoder
                .as_ref()
                .ok_or_else(|| anyhow!("MetalBatchEncoder already finalized"))?
                .as_ptr();
            let out_rows_u32 = u32::try_from(out_rows).context("out_rows exceeds u32::MAX")?;
            let in_cols_u32 = u32::try_from(in_cols).context("in_cols exceeds u32::MAX")?;
            let tg = MtlSize {
                width: pipe_tg_threads,
                height: 1,
                depth: 1,
            };
            let sels = &self.backend.sels;
            let x_stride_bytes = in_cols * 4;
            let out_stride_bytes = out_rows * 4;
            // Cooperative tg_x SRAM tiling block width for the 6 superblock/ternary formats.
            let tg_x_block_elems: usize = match qtype {
                GgmlType::Ptq1_0 => 128,
                GgmlType::Q4K
                | GgmlType::Q5K
                | GgmlType::Q6K
                | GgmlType::Iq4Xs
                | GgmlType::Iq3S => 256,
                _ => 0,
            };
            // 256-element superblocks (Q4K/Q5K/Q6K/IQ4_XS/IQ3_S) stay at `max_chunk_b = 8`
            // (8 KiB SRAM + NR=2 rows/simdgroup) to avoid the 16 KiB / 32-register occupancy
            // cliff measured on Apple Silicon GPUs; smaller block formats tile 16 tokens.
            let max_chunk_b: usize = if tg_x_block_elems == 256 { 8 } else { 16 };

            let mut t0 = 0usize;
            while t0 < batch_size {
                let chunk_b = (batch_size - t0).min(max_chunk_b);
                let tile_b = if chunk_b <= 4 {
                    4usize
                } else if chunk_b <= 8 {
                    8usize
                } else {
                    16usize
                };
                // tg_x-tiled kernels compute 8 rows/TG (2 rows/sg) for TB <= 8 and 4 rows/TG for TB == 16.
                let rows_per_tg = if tg_x_block_elems > 0 && chunk_b <= 8 {
                    8usize
                } else {
                    pipe_rows_per_tg
                };
                let grid = MtlSize {
                    width: out_rows.div_ceil(rows_per_tg),
                    height: 1,
                    depth: 1,
                };
                let params = MatvecMultiTokenParams {
                    weight_byte_offset: local_w_offset,
                    row_bytes: row_bytes as u64,
                    out_rows: out_rows_u32,
                    in_cols: in_cols_u32,
                    n_blocks,
                    batch_size: chunk_b as u32,
                };
                // SAFETY: Retained Metal handles and validated bounds.
                unsafe {
                    msg_void_1id(enc, sels.set_compute_pipeline_state, pipe_pso);
                    msg_void_buf_off_idx(
                        enc,
                        sels.set_buffer_offset_at_index,
                        w_buf.as_mtl_ptr(),
                        0,
                        0,
                    );
                    msg_void_buf_off_idx(
                        enc,
                        sels.set_buffer_offset_at_index,
                        x.as_mtl_ptr(),
                        x_byte_offset + t0 * x_stride_bytes,
                        1,
                    );
                    msg_void_buf_off_idx(
                        enc,
                        sels.set_buffer_offset_at_index,
                        out.as_mtl_ptr(),
                        out_byte_offset + t0 * out_stride_bytes,
                        2,
                    );
                    msg_void_bytes_len_idx(
                        enc,
                        sels.set_bytes_length_at_index,
                        (&params as *const MatvecMultiTokenParams).cast::<c_void>(),
                        std::mem::size_of::<MatvecMultiTokenParams>(),
                        3,
                    );
                    if let Some(cb_off) = iq_codebook_offset(qtype) {
                        msg_void_buf_off_idx(
                            enc,
                            sels.set_buffer_offset_at_index,
                            self.backend.iq_codebooks.as_mtl_ptr(),
                            cb_off,
                            4,
                        );
                    }
                    if tg_x_block_elems > 0 {
                        let tg_bytes = align_threadgroup_mem_16(
                            tile_b * tg_x_block_elems * std::mem::size_of::<f32>(),
                            self.backend.max_tg_mem_bytes,
                            "matvec_multi_token",
                        )?;
                        msg_void_usize_usize(enc, sels.set_tg_mem_length_at_index, tg_bytes, 0);
                    }
                    msg_void_dispatch(enc, sels.dispatch_threadgroups, grid, tg);
                }
                self.dispatches += 1;
                t0 += chunk_b;
            }
            Ok(())
        }

        /// End compute encoding, commit the `MTLCommandBuffer`, and wait for GPU
        /// completion, returning any Metal runtime error honestly.
        ///
        /// Checks the process-wide [`super::MetalLifecycleGuard`] before calling
        /// `[MTLCommandBuffer commit]` so backgrounded iOS/macOS apps fail
        /// cleanly instead of triggering
        /// `kIOGPUCommandBufferCallbackErrorBackgroundExecutionNotPermitted`.
        pub fn commit_and_wait(mut self) -> Result<()> {
            let _pool = AutoreleasePoolGuard::new();
            let sels = &self.backend.sels;
            if let Some(enc) = self.encoder.take() {
                // SAFETY: Valid active compute command encoder.
                unsafe { msg_void_0(enc.as_ptr(), sels.end_encoding) };
            }
            if self.dispatches == 0 {
                return Ok(());
            }
            let _cb_guard = enter_command_buffer_scope()?;
            let cb = self.cmd_buf.as_ptr();
            // SAFETY: Valid committed command buffer; waited synchronously before returning.
            unsafe {
                msg_void_0(cb, sels.commit);
                msg_void_0(cb, sels.wait_until_completed);
                let status = msg_usize_0(cb, sels.status);
                if status != MTL_CMD_BUF_STATUS_COMPLETED {
                    let err = msg_id_0(cb, sels.error);
                    let msg = nserror_to_string(err);
                    bail!("Metal command buffer failed (status={status}): {msg}");
                }
            }
            Ok(())
        }
    }

    impl Drop for MetalBatchEncoder<'_> {
        fn drop(&mut self) {
            if let Some(enc) = self.encoder.take() {
                // SAFETY: Ensure an abandoned encoder is cleanly ended before release.
                unsafe { msg_void_0(enc.as_ptr(), self.backend.sels.end_encoding) };
            }
        }
    }

    // ------------------------------------------------------------------------
    // MetalComputeBackend: Runtime-Compiled MSL Compute Engine
    // ------------------------------------------------------------------------

    struct MetalBackendInner {
        device: OwnedObjc,
        queue: OwnedObjc,
        library: OwnedObjc,
        info: MetalDeviceInfo,
        simd_width: u32,
        max_tg_mem_bytes: usize,
        sels: MetalSelectors,
        matvec_pipelines: HashMap<GgmlType, LazyKernelPipeline>,
        multi_token_pipelines: HashMap<GgmlType, LazyKernelPipeline>,
        pso_rmsnorm: OwnedObjc,
        pso_rmsnorm_region: LazyPso,
        pso_rmsnorm_unit_offset_region: LazyPso,
        pso_vec_add: LazyPso,
        pso_vec_copy: LazyPso,
        pso_vec_scale_inplace: LazyPso,
        pso_scale_add_residual: LazyPso,
        pso_logit_softcap: LazyPso,
        pso_silu_mul: LazyPso,
        pso_geglu_mul: LazyPso,
        pso_prism_hadamard: LazyPso,
        pso_gdn_conv1d_silu: LazyPso,
        pso_gdn_recurrent_step: LazyPso,
        pso_gdn_recurrent_128x128: LazyPso,
        pso_bonsai_qkv_prep: LazyPso,
        pso_bonsai_qkv_prep_q4_rot: LazyPso,
        pso_bonsai_full_attn_decode: LazyPso,
        pso_flash_attn_decode_f16: LazyPso,
        pso_kv_write_q4_rot: LazyPso,
        pso_flash_attn_decode_q4_rot: LazyPso,
        pso_flash_attn_decode_turboquant_k3v2: LazyPso,
        pso_gemma3_qkv_prep_f16: LazyPso,
        pso_gemma3_qkv_prep_q4_rot: LazyPso,
        pso_lfm3_shortconv_step: LazyPso,
        pso_lfm3_qkv_prep_f16: LazyPso,
        pso_lfm3_qkv_prep_q4_rot: LazyPso,
        pso_lfm3_qkv_prep_turboquant_k3v2: LazyPso,
        pso_lfm3_head_sigmoid_gate: LazyPso,
        pso_situ_glu_batch: LazyPso,
        pso_moe_weighted_sum: LazyPso,
        iq_codebooks: MetalBuffer,
        scratch: Mutex<ScratchPool>,
    }

    impl MetalBackendInner {
        #[inline]
        fn matvec_pipeline(&self, qtype: GgmlType) -> Result<(ObjcId, usize, usize)> {
            let pipe = self.matvec_pipelines.get(&qtype).ok_or_else(|| {
                anyhow!(
                    "no compiled Metal pipeline for quantization type {}",
                    qtype.name()
                )
            })?;
            let pso = pipe.get_or_compile(self.device.as_ptr(), self.library.as_ptr())?;
            Ok((pso, pipe.tg_threads, pipe.rows_per_tg))
        }

        #[inline]
        fn multi_token_pipeline(&self, qtype: GgmlType) -> Result<Option<(ObjcId, usize, usize)>> {
            let Some(pipe) = self.multi_token_pipelines.get(&qtype) else {
                return Ok(None);
            };
            let pso = pipe.get_or_compile(self.device.as_ptr(), self.library.as_ptr())?;
            Ok(Some((pso, pipe.tg_threads, pipe.rows_per_tg)))
        }

        #[inline]
        fn get_pso(&self, lazy: &LazyPso) -> Result<ObjcId> {
            lazy.get_or_compile(self.device.as_ptr(), self.library.as_ptr())
                .map(|(ptr, _)| ptr)
        }

        #[inline]
        fn get_pso_with_max_tg(&self, lazy: &LazyPso) -> Result<(ObjcId, usize)> {
            lazy.get_or_compile(self.device.as_ptr(), self.library.as_ptr())
        }
    }

    /// Process-wide shared Apple Metal runtime singleton (`MTLDevice` + `MTLCommandQueue` +
    /// compiled `MTLLibrary` + lock-free lazily compiled `MTLComputePipelineState`s + IQ
    /// codebooks). Eliminates repeated 65-shader MSL recompilation across `probe_hardware()`,
    /// `FunctionGemma`, `LFM3`, and `device_probe` on iOS/macOS.
    static SHARED_METAL_RUNTIME: std::sync::OnceLock<
        std::result::Result<Arc<MetalBackendInner>, String>,
    > = std::sync::OnceLock::new();

    /// Pure-Rust Apple Metal GPU compute backend.
    ///
    /// Shares a process-wide cached `MTLDevice`, `MTLCommandQueue`, runtime-compiled
    /// `MTLLibrary`, lazily compiled `MTLComputePipelineState`s for all 24 GGML
    /// quantization formats + auxiliary kernels, a 33 KiB constant-cache IQ
    /// codebook buffer, and a thread-safe staging pool via `Arc<MetalBackendInner>`.
    pub struct MetalComputeBackend {
        inner: Arc<MetalBackendInner>,
    }

    impl MetalComputeBackend {
        /// Probe whether a verified 32-wide Apple Metal GPU compute pipeline is
        /// available on this host (`AGENTS.md` Rule 3: returns `false` on any
        /// non-32-wide, `< 256` threadgroup, or non-compilable Metal device).
        pub fn is_available() -> bool {
            static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            *AVAILABLE.get_or_init(|| Self::try_new().is_ok())
        }

        /// Query `[MTLDevice recommendedMaxWorkingSetSize]` in MiB from the live
        /// system default Metal GPU without compiling MSL pipelines. Returns `None`
        /// when no Metal GPU device exists or when the driver reports `0`.
        pub fn probe_recommended_working_set_mb() -> Option<u64> {
            static WS_MB: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
            *WS_MB.get_or_init(|| {
                let _pool = AutoreleasePoolGuard::new();
                // SAFETY: `MTLCreateSystemDefaultDevice` returns a +1 retained `MTLDevice` or nil.
                let dev_ptr = unsafe { MTLCreateSystemDefaultDevice() };
                let device = unsafe { OwnedObjc::from_owned(dev_ptr) }?;
                let info = unsafe { query_device_info(device.as_ptr()) };
                let mb = info.recommended_max_working_set_bytes / (1024 * 1024);
                (mb > 0).then_some(mb)
            })
        }

        /// Returns `true` if `gpu_metal` has a compiled MSL compute kernel for `qtype`.
        #[inline]
        pub fn supports_qtype(qtype: GgmlType) -> bool {
            super::supports_qtype(qtype)
        }

        /// Returns `true` if `gpu_metal` has a fused weight-reusing multi-token
        /// prefill GEMM kernel for `qtype`.
        #[inline]
        pub fn supports_fused_multi_token(qtype: GgmlType) -> bool {
            super::supports_fused_multi_token(qtype)
        }

        /// Initialize (or reuse the process-wide cached) Apple Metal GPU runtime,
        /// compile the embedded MSL library once, verify 32-wide simdgroup execution on
        /// `rmsnorm_f32`, and register all 65 compute kernels for lock-free lazy PSO
        /// compilation on first use.
        pub fn try_new() -> Result<Self> {
            let shared = SHARED_METAL_RUNTIME.get_or_init(|| {
                Self::init_shared_inner()
                    .map(Arc::new)
                    .map_err(|e| e.to_string())
            });
            match shared {
                Ok(inner) => Ok(Self {
                    inner: Arc::clone(inner),
                }),
                Err(msg) => bail!("{msg}"),
            }
        }

        fn init_shared_inner() -> Result<MetalBackendInner> {
            let _pool = AutoreleasePoolGuard::new();
            let sels = MetalSelectors::init();

            // SAFETY: `MTLCreateSystemDefaultDevice` returns a +1 retained `MTLDevice` or nil.
            let dev_ptr = unsafe { MTLCreateSystemDefaultDevice() };
            let device = unsafe { OwnedObjc::from_owned(dev_ptr) }.ok_or_else(|| {
                anyhow!("MTLCreateSystemDefaultDevice returned nil (no Metal GPU available)")
            })?;

            let mut info = unsafe { query_device_info(device.as_ptr()) };
            ensure!(
                info.max_threads_per_threadgroup >= 256,
                "Metal device `{}` maxThreadsPerThreadgroup ({}) is below required 256",
                info.name,
                info.max_threads_per_threadgroup
            );
            ensure!(
                info.has_unified_memory || info.simd_width() == 32,
                "Metal device `{}` ({}) lacks unified memory / Apple7+ 32-wide SIMD support",
                info.name,
                info.family_label()
            );
            let raw_max_tg_mem =
                unsafe { msg_usize_0(device.as_ptr(), sel(c"maxThreadgroupMemoryLength")) };
            let max_tg_mem_bytes = validate_device_max_tg_mem_bytes(raw_max_tg_mem, &info.name)?;
            debug!(
                gpu = %info.name,
                unified = info.has_unified_memory,
                working_set_gib = info.recommended_max_working_set_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                max_buf_gib = info.max_buffer_length as f64 / (1024.0 * 1024.0 * 1024.0),
                family = info.family_label(),
                "initialized Apple Metal GPU device"
            );

            // SAFETY: `newCommandQueue` returns +1 retained `MTLCommandQueue`.
            let queue_ptr = unsafe { msg_id_0(device.as_ptr(), sel(c"newCommandQueue")) };
            let queue = unsafe { OwnedObjc::from_owned(queue_ptr) }
                .ok_or_else(|| anyhow!("MTLDevice::newCommandQueue returned nil"))?;

            // Runtime-compile embedded MSL library ONCE per process (ZERO Xcode build dependency!).
            let library = compile_msl_library(device.as_ptr(), MSL_SHADER_SOURCE)?;

            // Register lazy pipeline descriptors for all 24 weight formats.
            let kernel_specs: &[(GgmlType, &'static str, usize, usize)] = &[
                // (GgmlType, MSL function name, threads_per_tg, rows_per_tg = NSG * NR)
                (GgmlType::F32, "matvec_f32", 64, 8),
                (GgmlType::F16, "matvec_f16", 64, 8),
                (GgmlType::Bf16, "matvec_bf16", 64, 8),
                (GgmlType::Q8_0, "matvec_q8_0", 64, 8),
                (GgmlType::Q4_0, "matvec_q4_0", 64, 8),
                (GgmlType::Q2_0, "matvec_q2_0", 64, 8),
                (GgmlType::Q1_0, "matvec_q1_0", 64, 8),
                (GgmlType::Ptq1_0, "matvec_ptq1_0", 64, 8),
                (GgmlType::Q2K, "matvec_q2_k", 64, 4),
                (GgmlType::Q3K, "matvec_q3_k", 64, 4),
                (GgmlType::Q4K, "matvec_q4_k", 64, 8),
                (GgmlType::Q5K, "matvec_q5_k", 64, 8),
                (GgmlType::Q6K, "matvec_q6_k", 64, 8),
                (GgmlType::Iq4Nl, "matvec_iq4_nl", 64, 8),
                (GgmlType::Iq4Xs, "matvec_iq4_xs", 64, 8),
                (GgmlType::Iq3S, "matvec_iq3_s", 64, 4),
                (GgmlType::Iq2Xxs, "matvec_iq2_xxs", 64, 4),
                (GgmlType::Iq2Xs, "matvec_iq2_xs", 64, 4),
                (GgmlType::Iq2S, "matvec_iq2_s", 64, 4),
                (GgmlType::Iq3Xxs, "matvec_iq3_xxs", 64, 4),
                (GgmlType::Iq1S, "matvec_iq1_s", 64, 4),
                (GgmlType::Iq1M, "matvec_iq1_m", 64, 4),
                (GgmlType::Mxfp4, "matvec_mxfp4", 64, 8),
                (GgmlType::Nvfp4, "matvec_nvfp4", 64, 8),
            ];
            let mut matvec_pipelines = HashMap::with_capacity(kernel_specs.len());
            for &(qtype, fn_name, tg_threads, rows_per_tg) in kernel_specs {
                matvec_pipelines.insert(
                    qtype,
                    LazyKernelPipeline::new(fn_name, tg_threads, rows_per_tg),
                );
            }

            // Register lazy fused multi-token prefill GEMM pipelines for the 13 high-impact formats.
            let mt_specs: &[(GgmlType, &'static str, usize, usize)] = &[
                (GgmlType::F32, "matmul_mt_f32", 128, 4),
                (GgmlType::F16, "matmul_mt_f16", 128, 4),
                (GgmlType::Bf16, "matmul_mt_bf16", 128, 4),
                (GgmlType::Q8_0, "matmul_mt_q8_0", 128, 4),
                (GgmlType::Q4_0, "matmul_mt_q4_0", 128, 4),
                (GgmlType::Q4K, "matmul_mt_q4_k", 128, 4),
                (GgmlType::Q5K, "matmul_mt_q5_k", 128, 4),
                (GgmlType::Q6K, "matmul_mt_q6_k", 128, 4),
                (GgmlType::Iq4Nl, "matmul_mt_iq4_nl", 128, 4),
                (GgmlType::Iq4Xs, "matmul_mt_iq4_xs", 128, 4),
                (GgmlType::Iq3S, "matmul_mt_iq3_s", 128, 4),
                (GgmlType::Ptq1_0, "matmul_mt_ptq1_0", 128, 4),
                (GgmlType::Mxfp4, "matmul_mt_mxfp4", 128, 4),
            ];
            let mut multi_token_pipelines = HashMap::with_capacity(mt_specs.len());
            for &(qtype, fn_name, tg_threads, rows_per_tg) in mt_specs {
                multi_token_pipelines.insert(
                    qtype,
                    LazyKernelPipeline::new(fn_name, tg_threads, rows_per_tg),
                );
            }

            // Eagerly compile ONLY `rmsnorm_f32` to measure & enforce 32-wide simdgroup execution.
            let pso_rmsnorm = build_pipeline(device.as_ptr(), library.as_ptr(), "rmsnorm_f32")?;
            validate_pso_geometry(&pso_rmsnorm, "rmsnorm_f32", 256, true)?;
            let simd_width = pso_thread_execution_width(&pso_rmsnorm) as u32;
            ensure!(
                simd_width == 32,
                "Metal device `{}` threadExecutionWidth is {simd_width}, expected 32",
                info.name
            );
            info.measured_simd_width = simd_width;
            let iq_codebooks = build_iq_codebook_buffer(device.as_ptr(), &sels)?;

            info!(
                gpu = %info.name,
                family = info.family_label(),
                simd_width,
                max_tg_mem_bytes,
                registered_kernels = matvec_pipelines.len() + multi_token_pipelines.len() + 28,
                "shared Metal MSL compute backend ready (lazy PSO compilation enabled)"
            );

            Ok(MetalBackendInner {
                device,
                queue,
                library,
                info,
                simd_width,
                max_tg_mem_bytes,
                sels,
                matvec_pipelines,
                multi_token_pipelines,
                pso_rmsnorm,
                pso_rmsnorm_region: LazyPso::new("rmsnorm_region_f32", 256, true),
                pso_rmsnorm_unit_offset_region: LazyPso::new(
                    "rmsnorm_unit_offset_region_f32",
                    256,
                    true,
                ),
                pso_vec_add: LazyPso::new("vec_add_f32", 256, false),
                pso_vec_copy: LazyPso::new("vec_copy_f32", 256, false),
                pso_vec_scale_inplace: LazyPso::new("vec_scale_inplace_f32", 256, true),
                pso_scale_add_residual: LazyPso::new("scale_add_residual_f32", 256, true),
                pso_logit_softcap: LazyPso::new("logit_softcap_inplace_f32", 256, true),
                pso_silu_mul: LazyPso::new("silu_mul_f32", 256, false),
                pso_geglu_mul: LazyPso::new("geglu_mul_f32", 256, false),
                pso_prism_hadamard: LazyPso::new("prism_hadamard_f32", 256, false),
                pso_gdn_conv1d_silu: LazyPso::new("gdn_conv1d_silu_f32", 256, false),
                pso_gdn_recurrent_step: LazyPso::new("gdn_recurrent_step_f32", 256, true),
                pso_gdn_recurrent_128x128: LazyPso::new("gdn_recurrent_step_128x128_f32", 32, true),
                pso_bonsai_qkv_prep: LazyPso::new("bonsai_qkv_prep_kv_write_f32", 256, true),
                pso_bonsai_qkv_prep_q4_rot: LazyPso::new(
                    "bonsai_qkv_prep_kv_write_q4_rot_f32",
                    256,
                    true,
                ),
                pso_bonsai_full_attn_decode: LazyPso::new("bonsai_full_attn_decode_f32", 256, true),
                pso_flash_attn_decode_f16: LazyPso::new("flash_attn_decode_f16", 256, true),
                pso_kv_write_q4_rot: LazyPso::new("kv_write_q4_rot", 256, true),
                pso_flash_attn_decode_q4_rot: LazyPso::new("flash_attn_decode_q4_rot", 256, true),
                pso_flash_attn_decode_turboquant_k3v2: LazyPso::new(
                    "flash_attn_decode_turboquant_k3v2",
                    256,
                    true,
                ),
                pso_gemma3_qkv_prep_f16: LazyPso::new("gemma3_qkv_prep_kv_write_f16", 256, true),
                pso_gemma3_qkv_prep_q4_rot: LazyPso::new(
                    "gemma3_qkv_prep_kv_write_q4_rot",
                    256,
                    true,
                ),
                pso_lfm3_shortconv_step: LazyPso::new("lfm3_shortconv_step_f32", 256, false),
                pso_lfm3_qkv_prep_f16: LazyPso::new("lfm3_qkv_prep_kv_write_f16", 256, true),
                pso_lfm3_qkv_prep_q4_rot: LazyPso::new("lfm3_qkv_prep_kv_write_q4_rot", 256, true),
                pso_lfm3_qkv_prep_turboquant_k3v2: LazyPso::new(
                    "lfm3_qkv_prep_kv_write_turboquant_k3v2",
                    256,
                    true,
                ),
                pso_lfm3_head_sigmoid_gate: LazyPso::new(
                    "lfm3_head_sigmoid_gate_inplace_f32",
                    256,
                    false,
                ),
                pso_situ_glu_batch: LazyPso::new("situ_glu_batch_f32", 256, false),
                pso_moe_weighted_sum: LazyPso::new("moe_weighted_sum_f32", 256, false),
                iq_codebooks,
                scratch: Mutex::new(ScratchPool::new()),
            })
        }

        /// Metadata queried directly from the live `MTLDevice`.
        #[inline]
        pub fn device_info(&self) -> &MetalDeviceInfo {
            &self.inner.info
        }

        /// Measured hardware simdgroup execution width (`[MTLComputePipelineState threadExecutionWidth]`, guaranteed `32`).
        #[inline]
        pub fn simd_width(&self) -> u32 {
            self.inner.simd_width
        }

        /// Allocate a writable shared-memory GPU buffer (`MTLResourceStorageModeShared`).
        pub fn alloc_shared_buffer(&self, byte_len: usize) -> Result<MetalBuffer> {
            MetalBuffer::new_shared(self.inner.device.as_ptr(), &self.inner.sels, byte_len)
        }

        /// Allocate a writable shared-memory GPU buffer sized for `len` raw bytes
        /// (e.g. packed 4-bit `RotatedQ4_0` GPU KV cache slabs).
        pub fn alloc_shared_bytes(&self, len: usize) -> Result<MetalBuffer> {
            self.alloc_shared_buffer(len)
        }

        /// Allocate a writable shared-memory GPU buffer sized for `len` `f32` elements.
        pub fn alloc_shared_f32(&self, len: usize) -> Result<MetalBuffer> {
            let byte_len = len
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or_else(|| anyhow!("alloc_shared_f32 byte length overflow"))?;
            self.alloc_shared_buffer(byte_len)
        }

        /// Allocate a writable shared-memory GPU buffer sized for `len` `f16` (`u16`)
        /// elements (e.g. GPU F16 KV cache slabs).
        pub fn alloc_shared_f16(&self, len: usize) -> Result<MetalBuffer> {
            let byte_len = len
                .checked_mul(std::mem::size_of::<u16>())
                .ok_or_else(|| anyhow!("alloc_shared_f16 byte length overflow"))?;
            self.alloc_shared_buffer(byte_len)
        }

        /// Upload an `f32` slice into a unified shared-memory GPU buffer.
        pub fn upload_f32(&self, data: &[f32]) -> Result<MetalBuffer> {
            let mut buf = self.alloc_shared_f32(data.len())?;
            if !data.is_empty() {
                buf.as_mut_slice::<f32>()?.copy_from_slice(data);
            }
            Ok(buf)
        }

        /// Upload an `i32` slice (e.g. Prism Hadamard signs) into a unified shared-memory GPU buffer.
        pub fn upload_i32(&self, data: &[i32]) -> Result<MetalBuffer> {
            let byte_len = data
                .len()
                .checked_mul(std::mem::size_of::<i32>())
                .ok_or_else(|| anyhow!("upload_i32 byte length overflow"))?;
            let mut buf = self.alloc_shared_buffer(byte_len)?;
            if !data.is_empty() {
                buf.as_mut_slice::<i32>()?.copy_from_slice(data);
            }
            Ok(buf)
        }

        /// Register a contiguous host weight memory slab `[base_ptr .. base_ptr + len)`
        /// for GPU access, attempting zero-copy UMA wrapping when `base_ptr` is
        /// page-aligned (`16,384` B on Apple Silicon, e.g. from `GgufModelFile::open`
        /// `mmap`).
        ///
        /// Delegates to [`Self::register_weight_slice_checked`] with
        /// `page_tail_mapped = true`. Automatically chunks files larger than
        /// `device.maxBufferLength`, and falls back to a shared-memory copy for
        /// unaligned pointers or OS rejection (setting `region.is_zero_copy() == false`
        /// honestly).
        ///
        /// # Safety
        /// - The memory range `[base_ptr .. base_ptr + len)` must remain valid,
        ///   readable, and immutable for the entire lifetime of the returned
        ///   [`MetalWeightRegion`] (for example, by keeping the owning
        ///   `GgufModelFile` alive longer than the `MetalWeightRegion`).
        /// - Furthermore, if `base_ptr` is page-aligned (`host_page_size()`),
        ///   zero-copy wrapping calls `newBufferWithBytesNoCopy` with
        ///   `align_up(len, page_size)`, so the entire page-rounded range
        ///   `[base_ptr .. base_ptr + align_up(len, page_size))` must remain
        ///   mapped by the OS for the lifetime of the region. This holds
        ///   automatically for file `mmap`s (which the OS maps in whole pages).
        ///   For arbitrary heap allocations (`Vec<u8>`) that cannot prove the
        ///   trailing page tail is mapped and immutable, call
        ///   [`Self::register_weight_slice_checked`] with `page_tail_mapped = false`
        ///   or [`Self::register_weight_bytes_copied`].
        pub unsafe fn register_weight_slice(
            &self,
            base_ptr: *const u8,
            len: usize,
        ) -> Result<MetalWeightRegion> {
            self.register_weight_slice_checked(base_ptr, len, true)
        }

        /// Register an OS page-mapped (`mmap`) weight slab (such as
        /// `GgufModelFile::raw_bytes()`) for zero-copy UMA GPU access.
        ///
        /// # Safety
        /// `base_ptr` must refer to an OS whole-page mapping where
        /// `[base_ptr .. base_ptr + align_up(len, page_size))` remains mapped,
        /// readable, and immutable for the entire lifetime of the returned
        /// [`MetalWeightRegion`].
        pub unsafe fn register_weight_mmap(
            &self,
            base_ptr: *const u8,
            len: usize,
        ) -> Result<MetalWeightRegion> {
            self.register_weight_slice_checked(base_ptr, len, true)
        }

        /// Register a contiguous host weight memory slab `[base_ptr .. base_ptr + len)`
        /// for GPU access with explicit page-tail mapping provenance.
        ///
        /// Zero-copy UMA wrapping (`newBufferWithBytesNoCopy`) is attempted
        /// **only** when `base_ptr` is aligned to the host VM page size AND
        /// either `page_tail_mapped` is `true` or `len` is already an exact
        /// multiple of the host page size. Otherwise this takes the safe shared
        /// copy path and sets `region.is_zero_copy() == false`.
        ///
        /// # Safety
        /// - `[base_ptr .. base_ptr + len)` must remain valid, readable, and
        ///   immutable for the entire lifetime of the returned
        ///   [`MetalWeightRegion`].
        /// - When `page_tail_mapped` is `true` and `base_ptr` is page-aligned,
        ///   the caller additionally guarantees that the OS maps the full
        ///   page-rounded range `[base_ptr .. base_ptr + align_up(len, page_size))`
        ///   for the entire lifetime of the returned [`MetalWeightRegion`].
        pub unsafe fn register_weight_slice_checked(
            &self,
            base_ptr: *const u8,
            len: usize,
            page_tail_mapped: bool,
        ) -> Result<MetalWeightRegion> {
            ensure!(
                !base_ptr.is_null(),
                "register_weight_slice received null pointer"
            );
            ensure!(len > 0, "register_weight_slice requires len > 0");

            let page_size = host_page_size();
            let max_buf = (self.inner.info.max_buffer_length as usize).max(page_size);
            let chunk_cap = align_down_usize(max_buf, page_size).max(page_size);

            // Try zero-copy UMA mapping ONLY when base_ptr is page-aligned AND
            // either the caller proved whole-page tail mapping (e.g. mmap) or
            // len is already an exact multiple of page_size.
            let can_nocopy = (base_ptr as usize).is_multiple_of(page_size)
                && (page_tail_mapped || len.is_multiple_of(page_size));
            if can_nocopy {
                let mut chunks = Vec::new();
                let mut offset = 0usize;
                let mut all_nocopy = true;

                while offset < len {
                    let rem = len - offset;
                    let logical_len = rem.min(chunk_cap);
                    let aligned_len = match align_up_usize(logical_len, page_size) {
                        Some(v) if v <= max_buf => v,
                        _ => {
                            all_nocopy = false;
                            break;
                        }
                    };
                    let ptr = base_ptr.add(offset);
                    if let Some(buf) = MetalBuffer::try_wrap_nocopy(
                        self.inner.device.as_ptr(),
                        &self.inner.sels,
                        ptr,
                        logical_len,
                        aligned_len,
                    ) {
                        chunks.push(WeightChunk {
                            start_offset: offset,
                            logical_len,
                            buffer: buf,
                        });
                        offset += logical_len;
                    } else {
                        all_nocopy = false;
                        break;
                    }
                }

                if all_nocopy && !chunks.is_empty() {
                    debug!(
                        bytes = len,
                        chunks = chunks.len(),
                        page_size,
                        "registered zero-copy Metal UMA weight region"
                    );
                    return Ok(MetalWeightRegion {
                        chunks,
                        total_len: len,
                        zero_copy: true,
                        page_size,
                    });
                }
                warn!(
                    bytes = len,
                    page_size,
                    "newBufferWithBytesNoCopy rejected page-aligned slice; falling back to shared copy"
                );
            }

            // Fallback: copy into shared-mode MetalBuffer chunk(s).
            let mut chunks = Vec::new();
            let mut offset = 0usize;
            while offset < len {
                let logical_len = (len - offset).min(chunk_cap);
                let ptr = base_ptr.add(offset);
                let buf = MetalBuffer::new_shared_copy(
                    self.inner.device.as_ptr(),
                    &self.inner.sels,
                    ptr,
                    logical_len,
                )?;
                chunks.push(WeightChunk {
                    start_offset: offset,
                    logical_len,
                    buffer: buf,
                });
                offset += logical_len;
            }
            Ok(MetalWeightRegion {
                chunks,
                total_len: len,
                zero_copy: false,
                page_size,
            })
        }

        /// Safe convenience helper that copies `data` into a shared-memory
        /// [`MetalWeightRegion`] (useful for synthetic tests and small in-memory
        /// tensors where lifetime management of a raw pointer is unnecessary).
        pub fn register_weight_bytes_copied(&self, data: &[u8]) -> Result<MetalWeightRegion> {
            ensure!(
                !data.is_empty(),
                "register_weight_bytes_copied requires non-empty slice"
            );
            let page_size = host_page_size();
            let max_buf = (self.inner.info.max_buffer_length as usize).max(page_size);
            let chunk_cap = align_down_usize(max_buf, page_size).max(page_size);
            let mut chunks = Vec::new();
            let mut offset = 0usize;
            while offset < data.len() {
                let logical_len = (data.len() - offset).min(chunk_cap);
                let buf = MetalBuffer::new_shared_copy(
                    self.inner.device.as_ptr(),
                    &self.inner.sels,
                    data[offset..].as_ptr(),
                    logical_len,
                )?;
                chunks.push(WeightChunk {
                    start_offset: offset,
                    logical_len,
                    buffer: buf,
                });
                offset += logical_len;
            }
            Ok(MetalWeightRegion {
                chunks,
                total_len: data.len(),
                zero_copy: false,
                page_size,
            })
        }

        /// Begin a single-command-buffer serial batch encoder for zero-copy
        /// dependent multi-op GPU pipelines (`rmsnorm` -> `matvec` -> `silu_mul` -> `matvec`).
        pub fn begin_batch(&self) -> Result<MetalBatchEncoder<'_>> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            let _pool = AutoreleasePoolGuard::new();
            // SAFETY: `commandBuffer` and `computeCommandEncoder` return autoreleased objects;
            // we immediately retain both into `OwnedObjc` so they outlive `_pool`.
            let cb_raw =
                unsafe { msg_id_0(self.inner.queue.as_ptr(), self.inner.sels.command_buffer) };
            let cmd_buf = unsafe { OwnedObjc::retain_from_autoreleased(cb_raw) }
                .ok_or_else(|| anyhow!("MTLCommandQueue::commandBuffer returned nil"))?;
            let enc_raw =
                unsafe { msg_id_0(cmd_buf.as_ptr(), self.inner.sels.compute_command_encoder) };
            let encoder = unsafe { OwnedObjc::retain_from_autoreleased(enc_raw) }
                .ok_or_else(|| anyhow!("MTLCommandBuffer::computeCommandEncoder returned nil"))?;
            Ok(MetalBatchEncoder {
                backend: &self.inner,
                cmd_buf,
                encoder: Some(encoder),
                dispatches: 0,
            })
        }

        /// Begin a single-command-buffer **concurrent** batch encoder
        /// (`MTLDispatchTypeConcurrent`) so independent projections (`Q/K/V`,
        /// `gate/up`, or multiple MoE experts writing to disjoint output buffers)
        /// execute in parallel across all GPU cores with zero serial pipeline drain.
        pub fn begin_concurrent_batch(&self) -> Result<MetalBatchEncoder<'_>> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            let _pool = AutoreleasePoolGuard::new();
            // SAFETY: `commandBuffer` and `computeCommandEncoderWithDispatchType:` return
            // autoreleased objects; we immediately retain both into `OwnedObjc`.
            let cb_raw =
                unsafe { msg_id_0(self.inner.queue.as_ptr(), self.inner.sels.command_buffer) };
            let cmd_buf = unsafe { OwnedObjc::retain_from_autoreleased(cb_raw) }
                .ok_or_else(|| anyhow!("MTLCommandQueue::commandBuffer returned nil"))?;
            let enc_raw = unsafe {
                msg_id_usize(
                    cmd_buf.as_ptr(),
                    self.inner.sels.compute_command_encoder_with_dispatch_type,
                    MTL_DISPATCH_TYPE_CONCURRENT,
                )
            };
            let encoder =
                unsafe { OwnedObjc::retain_from_autoreleased(enc_raw) }.ok_or_else(|| {
                    anyhow!("MTLCommandBuffer::computeCommandEncoderWithDispatchType: returned nil")
                })?;
            Ok(MetalBatchEncoder {
                backend: &self.inner,
                cmd_buf,
                encoder: Some(encoder),
                dispatches: 0,
            })
        }

        /// Execute a single quantized matrix-vector product `out[r] = dot(W[r], x)`
        /// on the Metal GPU.
        #[allow(clippy::too_many_arguments)]
        pub fn matvec_quant(
            &self,
            qtype: GgmlType,
            region: &MetalWeightRegion,
            byte_offset: usize,
            out_rows: usize,
            in_cols: usize,
            x: &[f32],
            out: &mut [f32],
        ) -> Result<()> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            let _ = validate_matvec_geometry(
                qtype,
                region.byte_len(),
                byte_offset,
                out_rows,
                in_cols,
                x.len(),
                out.len(),
            )?;

            let x_bytes = in_cols * std::mem::size_of::<f32>();
            let out_bytes = out_rows * std::mem::size_of::<f32>();
            let mut pool_guard = self
                .inner
                .scratch
                .lock()
                .map_err(|_| anyhow!("Metal scratch pool mutex poisoned"))?;
            let pool = &mut *pool_guard;
            let x_buf = ScratchPool::ensure_buf(
                &mut pool.x_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                x_bytes,
            )?;
            x_buf.as_mut_slice::<f32>()?[..in_cols].copy_from_slice(x);
            let out_buf = ScratchPool::ensure_buf(
                &mut pool.out_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                out_bytes,
            )?;

            let mut batch = self.begin_batch()?;
            batch.encode_matvec_quant(
                qtype,
                region,
                byte_offset,
                out_rows,
                in_cols,
                x_buf,
                0,
                out_buf,
                0,
            )?;
            batch.commit_and_wait()?;

            out.copy_from_slice(&out_buf.as_slice::<f32>()?[..out_rows]);
            Ok(())
        }

        /// Execute `N` quantized matrix-vector products inside **ONE** Metal
        /// command buffer (one commit, one wait), deduplicating shared `x`
        /// activation uploads across jobs (e.g. `Q/K/V` or `gate/up` or MoE experts).
        pub fn matvec_quant_batch(&self, jobs: &mut [MetalMatvecJob<'_>]) -> Result<()> {
            if jobs.is_empty() {
                return Ok(());
            }
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }

            // Validate every job up-front and compute deduplicated x / concatenated out offsets.
            let mut x_offsets = Vec::with_capacity(jobs.len());
            let mut out_offsets = Vec::with_capacity(jobs.len());
            let mut unique_x: Vec<(*const f32, usize, usize)> = Vec::new();
            let mut total_x_elems = 0usize;
            let mut total_out_elems = 0usize;

            for job in jobs.iter() {
                let _ = validate_matvec_geometry(
                    job.qtype,
                    job.region.byte_len(),
                    job.byte_offset,
                    job.out_rows,
                    job.in_cols,
                    job.x.len(),
                    job.out.len(),
                )?;
                let x_key = (job.x.as_ptr(), job.x.len());
                if let Some(&(_, _, existing_off)) = unique_x
                    .iter()
                    .find(|&&(p, l, _)| p == x_key.0 && l == x_key.1)
                {
                    x_offsets.push(existing_off);
                } else {
                    let off = total_x_elems;
                    unique_x.push((x_key.0, x_key.1, off));
                    x_offsets.push(off);
                    // Pad each packed activation slot to a multiple of 4 floats (16 bytes)
                    // so subsequent jobs stay 16-byte aligned for float4 vector loads.
                    let padded_cols = align_up_usize(job.in_cols, 4)
                        .ok_or_else(|| anyhow!("batch activation padding overflow"))?;
                    total_x_elems = total_x_elems
                        .checked_add(padded_cols)
                        .ok_or_else(|| anyhow!("batch activation size overflow"))?;
                }
                out_offsets.push(total_out_elems);
                total_out_elems = total_out_elems
                    .checked_add(job.out_rows)
                    .ok_or_else(|| anyhow!("batch output size overflow"))?;
            }

            let x_bytes = total_x_elems * std::mem::size_of::<f32>();
            let out_bytes = total_out_elems * std::mem::size_of::<f32>();
            let mut pool_guard = self
                .inner
                .scratch
                .lock()
                .map_err(|_| anyhow!("Metal scratch pool mutex poisoned"))?;
            let pool = &mut *pool_guard;

            let x_buf = ScratchPool::ensure_buf(
                &mut pool.x_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                x_bytes,
            )?;
            {
                let dst = x_buf.as_mut_slice::<f32>()?;
                for &(src_ptr, len, elem_off) in &unique_x {
                    // SAFETY: `src_ptr` is a live `&[f32]` of `len` elements from `jobs`.
                    let src = unsafe { std::slice::from_raw_parts(src_ptr, len) };
                    dst[elem_off..elem_off + len].copy_from_slice(src);
                    let padded_end = elem_off + align_up_usize(len, 4).unwrap_or(len);
                    dst[elem_off + len..padded_end].fill(0.0);
                }
            }

            let out_buf = ScratchPool::ensure_buf(
                &mut pool.out_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                out_bytes,
            )?;

            let mut batch = self.begin_concurrent_batch()?;
            for (idx, job) in jobs.iter().enumerate() {
                batch.encode_matvec_quant(
                    job.qtype,
                    job.region,
                    job.byte_offset,
                    job.out_rows,
                    job.in_cols,
                    x_buf,
                    x_offsets[idx] * std::mem::size_of::<f32>(),
                    out_buf,
                    out_offsets[idx] * std::mem::size_of::<f32>(),
                )?;
            }
            batch.commit_and_wait()?;

            let out_slice = out_buf.as_slice::<f32>()?;
            for (idx, job) in jobs.iter_mut().enumerate() {
                let off = out_offsets[idx];
                job.out.copy_from_slice(&out_slice[off..off + job.out_rows]);
            }
            Ok(())
        }

        /// Execute a multi-token batched quantized prefill GEMM on the Metal GPU:
        /// `out[t, r] = dot(W[r], x[t])` for `t in 0..batch_size`, where `x` has
        /// row-major shape `[batch_size, in_cols]` and `out` has row-major shape
        /// `[batch_size, out_rows]`.
        #[allow(clippy::too_many_arguments)]
        pub fn matvec_quant_multi_token(
            &self,
            qtype: GgmlType,
            region: &MetalWeightRegion,
            byte_offset: usize,
            out_rows: usize,
            in_cols: usize,
            batch_size: usize,
            x: &[f32],
            out: &mut [f32],
        ) -> Result<()> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            let _ = validate_multi_token_geometry(
                qtype,
                region.byte_len(),
                byte_offset,
                out_rows,
                in_cols,
                batch_size,
                x.len(),
                out.len(),
            )?;

            let x_bytes = std::mem::size_of_val(x);
            let out_bytes = std::mem::size_of_val(out);
            let mut pool_guard = self
                .inner
                .scratch
                .lock()
                .map_err(|_| anyhow!("Metal scratch pool mutex poisoned"))?;
            let pool = &mut *pool_guard;
            let x_buf = ScratchPool::ensure_buf(
                &mut pool.x_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                x_bytes,
            )?;
            x_buf.as_mut_slice::<f32>()?[..x.len()].copy_from_slice(x);
            let out_buf = ScratchPool::ensure_buf(
                &mut pool.out_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                out_bytes,
            )?;

            let mut batch = self.begin_batch()?;
            batch.encode_matvec_multi_token(
                qtype,
                region,
                byte_offset,
                out_rows,
                in_cols,
                batch_size,
                x_buf,
                0,
                out_buf,
                0,
            )?;
            batch.commit_and_wait()?;

            out.copy_from_slice(&out_buf.as_slice::<f32>()?[..out.len()]);
            Ok(())
        }

        /// Execute `out[i] = x[i] * rsqrt(mean(x^2) + eps) * weight[i]` on Metal GPU.
        pub fn rmsnorm(&self, x: &[f32], weight: &[f32], eps: f32, out: &mut [f32]) -> Result<()> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            validate_rmsnorm(x.len(), weight.len(), out.len(), eps)?;
            let dim = x.len();
            let bytes = std::mem::size_of_val(x);
            let mut pool_guard = self
                .inner
                .scratch
                .lock()
                .map_err(|_| anyhow!("Metal scratch pool mutex poisoned"))?;
            let pool = &mut *pool_guard;
            let x_buf = ScratchPool::ensure_buf(
                &mut pool.x_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;
            x_buf.as_mut_slice::<f32>()?[..dim].copy_from_slice(x);
            let w_buf = ScratchPool::ensure_buf(
                &mut pool.aux_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;
            w_buf.as_mut_slice::<f32>()?[..dim].copy_from_slice(weight);
            let out_buf = ScratchPool::ensure_buf(
                &mut pool.out_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;

            let mut batch = self.begin_batch()?;
            batch.encode_rmsnorm(x_buf, 0, w_buf, 0, out_buf, 0, dim, eps)?;
            batch.commit_and_wait()?;

            out.copy_from_slice(&out_buf.as_slice::<f32>()?[..dim]);
            Ok(())
        }

        /// Execute fused SwiGLU gate `out[i] = silu(gate[i]) * up[i]` on Metal GPU.
        pub fn silu_mul(&self, gate: &[f32], up: &[f32], out: &mut [f32]) -> Result<()> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            validate_gate_mul(gate.len(), up.len(), out.len(), "silu_mul")?;
            let dim = gate.len();
            let bytes = std::mem::size_of_val(gate);
            let mut pool_guard = self
                .inner
                .scratch
                .lock()
                .map_err(|_| anyhow!("Metal scratch pool mutex poisoned"))?;
            let pool = &mut *pool_guard;
            let g_buf = ScratchPool::ensure_buf(
                &mut pool.x_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;
            g_buf.as_mut_slice::<f32>()?[..dim].copy_from_slice(gate);
            let u_buf = ScratchPool::ensure_buf(
                &mut pool.aux_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;
            u_buf.as_mut_slice::<f32>()?[..dim].copy_from_slice(up);
            let out_buf = ScratchPool::ensure_buf(
                &mut pool.out_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;

            let mut batch = self.begin_batch()?;
            batch.encode_silu_mul(g_buf, 0, u_buf, 0, out_buf, 0, dim)?;
            batch.commit_and_wait()?;

            out.copy_from_slice(&out_buf.as_slice::<f32>()?[..dim]);
            Ok(())
        }

        /// Execute fused GeGLU gate `out[i] = gelu_tanh(gate[i]) * up[i]` on Metal GPU.
        pub fn geglu_mul(&self, gate: &[f32], up: &[f32], out: &mut [f32]) -> Result<()> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            validate_gate_mul(gate.len(), up.len(), out.len(), "geglu_mul")?;
            let dim = gate.len();
            let bytes = std::mem::size_of_val(gate);
            let mut pool_guard = self
                .inner
                .scratch
                .lock()
                .map_err(|_| anyhow!("Metal scratch pool mutex poisoned"))?;
            let pool = &mut *pool_guard;
            let g_buf = ScratchPool::ensure_buf(
                &mut pool.x_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;
            g_buf.as_mut_slice::<f32>()?[..dim].copy_from_slice(gate);
            let u_buf = ScratchPool::ensure_buf(
                &mut pool.aux_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;
            u_buf.as_mut_slice::<f32>()?[..dim].copy_from_slice(up);
            let out_buf = ScratchPool::ensure_buf(
                &mut pool.out_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;

            let mut batch = self.begin_batch()?;
            batch.encode_geglu_mul(g_buf, 0, u_buf, 0, out_buf, 0, dim)?;
            batch.commit_and_wait()?;

            out.copy_from_slice(&out_buf.as_slice::<f32>()?[..dim]);
            Ok(())
        }

        /// Execute PrismML optional sign flip + blockwise normalized Sylvester
        /// Fast Walsh-Hadamard Transform (`H * x / sqrt(block_size)`) in-place on
        /// Metal GPU.
        pub fn prism_hadamard_inplace(
            &self,
            data: &mut [f32],
            block_size: usize,
            signs: Option<&[i32]>,
        ) -> Result<()> {
            if is_gpu_backgrounded() {
                return Err(MetalLifecycleError::BackgroundExecutionPaused.into());
            }
            validate_hadamard(
                data.len(),
                block_size,
                signs.map(|s| s.len()),
                self.inner.max_tg_mem_bytes,
            )?;
            let dim = data.len();
            let bytes = std::mem::size_of_val(data);
            let mut pool_guard = self
                .inner
                .scratch
                .lock()
                .map_err(|_| anyhow!("Metal scratch pool mutex poisoned"))?;
            let pool = &mut *pool_guard;
            let d_buf = ScratchPool::ensure_buf(
                &mut pool.x_buf,
                self.inner.device.as_ptr(),
                &self.inner.sels,
                bytes,
            )?;
            d_buf.as_mut_slice::<f32>()?[..dim].copy_from_slice(data);

            let signs_buf = if let Some(s) = signs {
                let sb = ScratchPool::ensure_buf(
                    &mut pool.aux_buf,
                    self.inner.device.as_ptr(),
                    &self.inner.sels,
                    bytes,
                )?;
                sb.as_mut_slice::<i32>()?[..dim].copy_from_slice(s);
                Some((&*sb, 0usize))
            } else {
                None
            };

            let mut batch = self.begin_batch()?;
            batch.encode_prism_hadamard_inplace(d_buf, 0, signs_buf, dim, block_size)?;
            batch.commit_and_wait()?;

            data.copy_from_slice(&d_buf.as_slice::<f32>()?[..dim]);
            Ok(())
        }
    }

    // ------------------------------------------------------------------------
    // Device probing, MSL compilation, and IQ codebook buffer creation helpers
    // ------------------------------------------------------------------------

    unsafe fn query_device_info(device: ObjcId) -> MetalDeviceInfo {
        let responds_sel = sel(c"respondsToSelector:");
        let name_ns = msg_id_0(device, sel(c"name"));
        let name = nsstring_to_rust(name_ns);
        let has_unified_sel = sel(c"hasUnifiedMemory");
        let has_unified_memory = if msg_bool_sel(device, responds_sel, has_unified_sel) {
            msg_bool_0(device, has_unified_sel)
        } else {
            cfg!(target_os = "ios")
        };
        let rec_ws_sel = sel(c"recommendedMaxWorkingSetSize");
        let recommended_max_working_set_bytes = if msg_bool_sel(device, responds_sel, rec_ws_sel) {
            msg_u64_0(device, rec_ws_sel)
        } else {
            0
        };
        let max_buffer_length = msg_usize_0(device, sel(c"maxBufferLength")) as u64;
        let max_tg = msg_mtl_size_0(device, sel(c"maxThreadsPerThreadgroup"));
        let supports_family_sel = sel(c"supportsFamily:");
        let supports_apple7 = msg_bool_isize(device, supports_family_sel, MTL_GPU_FAMILY_APPLE7);
        let supports_apple8 = msg_bool_isize(device, supports_family_sel, MTL_GPU_FAMILY_APPLE8);
        let supports_apple9 = msg_bool_isize(device, supports_family_sel, MTL_GPU_FAMILY_APPLE9);
        let supports_metal3 = msg_bool_isize(device, supports_family_sel, MTL_GPU_FAMILY_METAL3);
        let supports_metal4 = msg_bool_isize(device, supports_family_sel, MTL_GPU_FAMILY_METAL4);
        MetalDeviceInfo {
            name,
            has_unified_memory,
            recommended_max_working_set_bytes,
            max_buffer_length,
            max_threads_per_threadgroup: max_tg.width,
            supports_apple7,
            supports_apple8,
            supports_apple9,
            supports_metal3,
            supports_metal4,
            measured_simd_width: 0,
        }
    }

    fn compile_msl_library(device: ObjcId, source: &str) -> Result<OwnedObjc> {
        let _pool = AutoreleasePoolGuard::new();
        // SAFETY: Valid `MTLDevice`, autoreleased `NSString`, and out-param `NSError*`.
        unsafe {
            let ns_src = nsstring_from_str(source)?;
            let mut err: ObjcId = NIL;
            let lib_ptr = msg_id_2id_err(
                device,
                sel(c"newLibraryWithSource:options:error:"),
                ns_src,
                NIL,
                &mut err,
            );
            match OwnedObjc::from_owned(lib_ptr) {
                Some(lib) => Ok(lib),
                None => {
                    let err_msg = nserror_to_string(err);
                    bail!("Metal MSL runtime shader compilation failed: {err_msg}");
                }
            }
        }
    }

    fn build_pipeline(device: ObjcId, library: ObjcId, fn_name: &str) -> Result<OwnedObjc> {
        let _pool = AutoreleasePoolGuard::new();
        // SAFETY: Valid `MTLDevice` and `MTLLibrary`; intermediate `MTLFunction` released via `OwnedObjc`.
        unsafe {
            let ns_name = nsstring_from_str(fn_name)?;
            let fn_ptr = msg_id_1id(library, sel(c"newFunctionWithName:"), ns_name);
            let func = OwnedObjc::from_owned(fn_ptr)
                .ok_or_else(|| anyhow!("Metal library missing compute kernel `{fn_name}`"))?;
            let mut err: ObjcId = NIL;
            let pso_ptr = msg_id_id_err(
                device,
                sel(c"newComputePipelineStateWithFunction:error:"),
                func.as_ptr(),
                &mut err,
            );
            match OwnedObjc::from_owned(pso_ptr) {
                Some(pso) => Ok(pso),
                None => {
                    let err_msg = nserror_to_string(err);
                    bail!("Metal pipeline state creation failed for `{fn_name}`: {err_msg}");
                }
            }
        }
    }

    fn pso_max_threads(pso: &OwnedObjc) -> usize {
        // SAFETY: Valid retained `MTLComputePipelineState`.
        unsafe { msg_usize_0(pso.as_ptr(), sel(c"maxTotalThreadsPerThreadgroup")) }
    }

    fn pso_thread_execution_width(pso: &OwnedObjc) -> usize {
        // SAFETY: Valid retained `MTLComputePipelineState`.
        unsafe { msg_usize_0(pso.as_ptr(), sel(c"threadExecutionWidth")) }
    }

    fn validate_pso_geometry(
        pso: &OwnedObjc,
        fn_name: &str,
        min_tg_threads: usize,
        require_simd32: bool,
    ) -> Result<usize> {
        let simd_width = pso_thread_execution_width(pso);
        if require_simd32 {
            ensure!(
                simd_width == 32,
                "Metal kernel `{fn_name}` threadExecutionWidth is {simd_width}, but kernels require a 32-wide simdgroup"
            );
        }
        let max_tg = pso_max_threads(pso);
        ensure!(
            max_tg >= min_tg_threads,
            "Metal kernel `{fn_name}` maxTotalThreadsPerThreadgroup ({max_tg}) is below required {min_tg_threads}"
        );
        Ok(max_tg)
    }

    fn build_iq_codebook_buffer(device: ObjcId, sels: &MetalSelectors) -> Result<MetalBuffer> {
        let mut buf = MetalBuffer::new_shared(device, sels, IQ_TOTAL_BYTES)?;
        let dst = buf.as_bytes_mut()?;
        dst.fill(0);

        let write_u32s = |dst: &mut [u8], off: usize, src: &[u32]| {
            for (i, &w) in src.iter().enumerate() {
                dst[off + i * 4..off + i * 4 + 4].copy_from_slice(&w.to_le_bytes());
            }
        };
        let write_u64s = |dst: &mut [u8], off: usize, src: &[u64]| {
            for (i, &w) in src.iter().enumerate() {
                dst[off + i * 8..off + i * 8 + 8].copy_from_slice(&w.to_le_bytes());
            }
        };

        write_u32s(dst, IQ_OFF_IQ3S, &IQ3S_GRID);
        write_u32s(dst, IQ_OFF_IQ3XXS, &IQ3XXS_GRID);
        write_u64s(dst, IQ_OFF_IQ2XXS, &IQ2XXS_GRID);
        write_u64s(dst, IQ_OFF_IQ2XS, &IQ2XS_GRID);
        write_u64s(dst, IQ_OFF_IQ2S, &IQ2S_GRID);
        write_u64s(dst, IQ_OFF_IQ1S, &IQ1S_GRID);
        Ok(buf)
    }

    // ------------------------------------------------------------------------
    // Embedded Metal Shading Language (MSL) Compute Kernels (ZERO Xcode!)
    // ------------------------------------------------------------------------

    const MSL_SHADER_SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct MatvecParams {
    ulong weight_byte_offset;
    ulong row_bytes;
    uint out_rows;
    uint in_cols;
    uint n_blocks;
    uint x_aligned16;
};

struct RmsNormParams {
    uint dim;
    float eps;
};

struct ElemParams {
    uint dim;
};

struct HadamardParams {
    uint dim;
    uint block_size;
    uint has_signs;
    uint _pad;
};

struct MatvecMultiTokenParams {
    ulong weight_byte_offset;
    ulong row_bytes;
    uint out_rows;
    uint in_cols;
    uint n_blocks;
    uint batch_size;
};

struct RmsNormRegionParams {
    ulong weight_byte_offset;
    uint dim;
    float eps;
    uint weight_type;
    uint _pad;
};

struct GdnConv1dParams {
    ulong weight_byte_offset;
    uint conv_channels;
    uint kernel_len;
    uint conv_cursor;
    uint weight_type;
};

struct GdnRecurrentParams {
    ulong ssm_a_byte_offset;
    ulong ssm_dt_bias_byte_offset;
    ulong ssm_norm_byte_offset;
    uint num_k_heads;
    uint num_v_heads;
    uint key_dim;
    uint val_dim;
    float rms_eps;
    uint gdn_v_grouped;
    uint ssm_a_type;
    uint ssm_dt_bias_type;
    uint ssm_norm_type;
    uint _pad;
};

struct BonsaiQkvPrepParams {
    ulong q_norm_byte_offset;
    ulong k_norm_byte_offset;
    uint n_head;
    uint n_kv_heads;
    uint head_dim;
    uint rope_dim;
    uint pos;
    float rms_eps;
    float neg_2_ln_base_over_rope_dim;
    uint q_norm_type;
    uint k_norm_type;
    uint _pad;
};

struct BonsaiFullAttnDecodeParams {
    uint n_head;
    uint n_kv_heads;
    uint head_dim;
    uint pos;
    float attn_scale;
    uint _pad;
};

struct SituGluBatchParams {
    uint k_used;
    uint inter_dim;
    float situ_beta;
    float inv_situ_beta;
    float situ_linear_beta;
    float inv_situ_linear_beta;
};

struct MoeWeightedSumParams {
    uint dim;
    uint k_used;
    uint has_shared;
    uint _pad;
};

struct FlashAttnDecodeParams {
    uint n_head;
    uint n_head_kv;
    uint head_dim;
    uint padded_head_dim;
    uint rot_block_size;
    uint start_pos;
    uint end_pos;
    uint kv_capacity;
    float scale;
    float logit_softcap;
    float inv_logit_softcap;
    uint has_gate;
    uint kv_mode;
    uint _pad0;
    uint _pad1;
    uint _pad2;
};

struct KvWriteQ4RotParams {
    uint n_head_kv;
    uint head_dim;
    uint padded_head_dim;
    uint rot_block_size;
    uint pos;
    uint kv_capacity;
    uint kv_mode;
    uint _pad1;
};

struct QkvPrepExtParams {
    ulong q_norm_byte_offset;
    ulong k_norm_byte_offset;
    uint n_head;
    uint n_head_kv;
    uint head_dim;
    uint padded_head_dim;
    uint rot_block_size;
    uint rope_dim;
    uint pos;
    uint kv_capacity;
    float pos_scaled;
    float rms_eps;
    float neg_2_ln_base_over_rope_dim;
    float norm_weight_offset;
    uint q_norm_type;
    uint k_norm_type;
    uint kv_mode;
    uint _pad;
};

struct VecScaleParams {
    uint dim;
    float scale;
};

struct LogitSoftcapParams {
    uint dim;
    float cap;
    float inv_cap;
    uint _pad;
};

struct Lfm3ShortConvParams {
    ulong weight_byte_offset;
    uint n_embd;
    uint l_cache;
    uint conv_cursor;
    uint batch_size;
    uint weight_type;
    uint _pad;
};

struct Lfm3QkvPrepParams {
    ulong q_norm_byte_offset;
    ulong k_norm_byte_offset;
    uint n_head;
    uint n_head_kv;
    uint head_dim;
    uint padded_head_dim;
    uint rot_block_size;
    uint rope_dim;
    uint pos;
    uint kv_capacity;
    float rms_eps;
    uint q_norm_type;
    uint k_norm_type;
    uint kv_mode;
};

struct Lfm3HeadGateParams {
    uint n_total_heads;
    uint head_dim;
};

constant char KVALUES_IQ4NL[16] = {
    -127, -104, -83, -65, -49, -35, -22, -10,
       1,   13,  25,  38,  53,  69,  89, 113
};

constant char KVALUES_MXFP4_X2[16] = {
    0,  1,  2,  3,  4,  6,  8,  12,
    0, -1, -2, -3, -4, -6, -8, -12
};

inline float msl_e8m0_to_f32_half(uchar x) {
    if (x == 255u) return 0.0f;
    uint bits = (x < 2u) ? (0x00200000u << uint(x)) : ((uint(x) - 1u) << 23);
    return as_type<float>(bits);
}

inline float msl_fp8_e4m3_to_f32_half(uchar b) {
    bool sign = (b & 0x80u) != 0u;
    uint exp = (b >> 3) & 0x0Fu;
    uint mant = b & 0x07u;
    if (exp == 0x0Fu && mant == 0x07u) return 0.0f;
    float val;
    if (exp == 0u) {
        val = float(mant) * (1.0f / 512.0f);
    } else {
        int e = int(exp) - 7;
        val = (1.0f + float(mant) * 0.125f) * as_type<float>(uint(e + 127) << 23);
    }
    float half_v = 0.5f * val;
    return sign ? -half_v : half_v;
}

inline ushort read_u16(device const uchar* p) {
    return ushort(p[0]) | (ushort(p[1]) << 8);
}

inline uint read_u32(device const uchar* p) {
    return uint(p[0]) | (uint(p[1]) << 8) | (uint(p[2]) << 16) | (uint(p[3]) << 24);
}

inline float read_f16(device const uchar* p) {
    return float(as_type<half>(read_u16(p)));
}

inline float read_bf16(device const uchar* p) {
    return as_type<float>(uint(read_u16(p)) << 16);
}

inline float read_f32(device const uchar* p) {
    return as_type<float>(read_u32(p));
}

inline float read_dense_scalar(device const uchar* base, ulong byte_off, uint idx, uint qtype_code) {
    if (qtype_code == 0u) return read_f32(base + byte_off + ulong(idx) * 4ul);
    if (qtype_code == 1u) return read_f16(base + byte_off + ulong(idx) * 2ul);
    return read_bf16(base + byte_off + ulong(idx) * 2ul);
}

inline float4 load_f32x4(device const float* p) {
    return float4(p[0], p[1], p[2], p[3]);
}

inline uint ksigns_iq2xs(uint s7) {
    return s7 | ((popcount(s7) & 1u) << 7);
}

// ============================================================================
// 1. Dense Formats: F32, F16, BF16 (2 simdgroups/TG, 4 rows/simdgroup = 8 rows/TG)
// ============================================================================

kernel void matvec_f32(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;
    const bool aligned16 = ((p.weight_byte_offset & 15ul) == 0ul) && (p.x_aligned16 != 0u);
    const uint cols = p.in_cols;

    if (aligned16 && ((cols & 3u) == 0u)) {
        const uint n4 = cols >> 2;
        device const float4* f0 = (device const float4*)r0;
        device const float4* f1 = (device const float4*)r1;
        device const float4* f2 = (device const float4*)r2;
        device const float4* f3 = (device const float4*)r3;
        device const float4* x4 = (device const float4*)x;
        for (uint i = lane; i < n4; i += 32u) {
            float4 xv = x4[i];
            a0 += dot(f0[i], xv);
            a1 += dot(f1[i], xv);
            a2 += dot(f2[i], xv);
            a3 += dot(f3[i], xv);
        }
    } else {
        for (uint i = lane; i < cols; i += 32u) {
            float xv = x[i];
            ulong off = ulong(i) * 4ul;
            a0 = fma(read_f32(r0 + off), xv, a0);
            a1 = fma(read_f32(r1 + off), xv, a1);
            a2 = fma(read_f32(r2 + off), xv, a2);
            a3 = fma(read_f32(r3 + off), xv, a3);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

kernel void matvec_f16(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;
    const uint cols = p.in_cols;
    if (((p.weight_byte_offset & 7ul) == 0ul) && (p.x_aligned16 != 0u) && ((cols & 3u) == 0u)) {
        const uint n4 = cols >> 2;
        device const half4* h0 = (device const half4*)r0;
        device const half4* h1 = (device const half4*)r1;
        device const half4* h2 = (device const half4*)r2;
        device const half4* h3 = (device const half4*)r3;
        device const float4* x4 = (device const float4*)x;
        for (uint i = lane; i < n4; i += 32u) {
            float4 xv = x4[i];
            a0 += dot(float4(h0[i]), xv);
            a1 += dot(float4(h1[i]), xv);
            a2 += dot(float4(h2[i]), xv);
            a3 += dot(float4(h3[i]), xv);
        }
    } else {
        for (uint i = lane; i < cols; i += 32u) {
            float xv = x[i];
            ulong off = ulong(i) * 2ul;
            a0 = fma(read_f16(r0 + off), xv, a0);
            a1 = fma(read_f16(r1 + off), xv, a1);
            a2 = fma(read_f16(r2 + off), xv, a2);
            a3 = fma(read_f16(r3 + off), xv, a3);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

kernel void matvec_bf16(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;
    const uint cols = p.in_cols;
    for (uint i = lane; i < cols; i += 32u) {
        float xv = x[i];
        ulong off = ulong(i) * 2ul;
        a0 = fma(read_bf16(r0 + off), xv, a0);
        a1 = fma(read_bf16(r1 + off), xv, a1);
        a2 = fma(read_bf16(r2 + off), xv, a2);
        a3 = fma(read_bf16(r3 + off), xv, a3);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// ============================================================================
// 2. Small-Block Formats: Q8_0, Q4_0, Q2_0, IQ4_NL, Q1_0, PTQ1_0 (8 rows/TG)
// ============================================================================

// Q8_0 (32 weights / 34 bytes): 8 threads per block (4 blocks/simdgroup), 4 rows/simdgroup,
// float4 activation loads + char4 coalesced weight reads.
kernel void matvec_q8_0(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint blk_lane = lane >> 3;
    const uint j4 = (lane & 7u) * 4u;
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = blk_lane; b < p.n_blocks; b += 4u) {
        const ulong boff = ulong(b) * 34ul;
        device const float* xp = x + b * 32u + j4;
        const float4 xv = (p.x_aligned16 != 0u) ? *(device const float4*)(xp) : load_f32x4(xp);

        device const uchar* b0 = r0 + boff;
        const float4 w0 = float4(char(b0[2u + j4]), char(b0[3u + j4]), char(b0[4u + j4]), char(b0[5u + j4]));
        a0 = fma(read_f16(b0), dot(w0, xv), a0);

        device const uchar* b1 = r1 + boff;
        const float4 w1 = float4(char(b1[2u + j4]), char(b1[3u + j4]), char(b1[4u + j4]), char(b1[5u + j4]));
        a1 = fma(read_f16(b1), dot(w1, xv), a1);

        device const uchar* b2 = r2 + boff;
        const float4 w2 = float4(char(b2[2u + j4]), char(b2[3u + j4]), char(b2[4u + j4]), char(b2[5u + j4]));
        a2 = fma(read_f16(b2), dot(w2, xv), a2);

        device const uchar* b3 = r3 + boff;
        const float4 w3 = float4(char(b3[2u + j4]), char(b3[3u + j4]), char(b3[4u + j4]), char(b3[5u + j4]));
        a3 = fma(read_f16(b3), dot(w3, xv), a3);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

kernel void matvec_q4_0(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        const ulong boff = ulong(b) * 18ul;
        const float x0 = x[b * 32u + j];
        const float x1 = x[b * 32u + 16u + j];

        device const uchar* b0 = r0 + boff;
        uchar q0 = b0[2u + j];
        a0 = fma(read_f16(b0), fma(float(int(q0 & 0x0fu) - 8), x0, float(int(q0 >> 4) - 8) * x1), a0);

        device const uchar* b1 = r1 + boff;
        uchar q1 = b1[2u + j];
        a1 = fma(read_f16(b1), fma(float(int(q1 & 0x0fu) - 8), x0, float(int(q1 >> 4) - 8) * x1), a1);

        device const uchar* b2 = r2 + boff;
        uchar q2 = b2[2u + j];
        a2 = fma(read_f16(b2), fma(float(int(q2 & 0x0fu) - 8), x0, float(int(q2 >> 4) - 8) * x1), a2);

        device const uchar* b3 = r3 + boff;
        uchar q3 = b3[2u + j];
        a3 = fma(read_f16(b3), fma(float(int(q3 & 0x0fu) - 8), x0, float(int(q3 >> 4) - 8) * x1), a3);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

kernel void matvec_q2_0(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        const ulong boff = ulong(b) * 18ul;
        const uint xoff = b * 64u + j * 4u;
        const float4 xv = float4(x[xoff], x[xoff + 1u], x[xoff + 2u], x[xoff + 3u]);

        device const uchar* blks[4] = { r0 + boff, r1 + boff, r2 + boff, r3 + boff };
        float accs[4];
        for (int k = 0; k < 4; ++k) {
            uchar qb = blks[k][2u + j];
            float4 qv = float4(
                float(int(qb & 3u) - 1),
                float(int((qb >> 2) & 3u) - 1),
                float(int((qb >> 4) & 3u) - 1),
                float(int((qb >> 6) & 3u) - 1)
            );
            accs[k] = read_f16(blks[k]) * dot(qv, xv);
        }
        a0 += accs[0];
        a1 += accs[1];
        a2 += accs[2];
        a3 += accs[3];
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

kernel void matvec_iq4_nl(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        const ulong boff = ulong(b) * 18ul;
        const float x0 = x[b * 32u + j];
        const float x1 = x[b * 32u + 16u + j];

        device const uchar* b0 = r0 + boff;
        uchar q0 = b0[2u + j];
        a0 = fma(read_f16(b0), fma(float(KVALUES_IQ4NL[q0 & 0x0fu]), x0, float(KVALUES_IQ4NL[q0 >> 4]) * x1), a0);

        device const uchar* b1 = r1 + boff;
        uchar q1 = b1[2u + j];
        a1 = fma(read_f16(b1), fma(float(KVALUES_IQ4NL[q1 & 0x0fu]), x0, float(KVALUES_IQ4NL[q1 >> 4]) * x1), a1);

        device const uchar* b2 = r2 + boff;
        uchar q2 = b2[2u + j];
        a2 = fma(read_f16(b2), fma(float(KVALUES_IQ4NL[q2 & 0x0fu]), x0, float(KVALUES_IQ4NL[q2 >> 4]) * x1), a2);

        device const uchar* b3 = r3 + boff;
        uchar q3 = b3[2u + j];
        a3 = fma(read_f16(b3), fma(float(KVALUES_IQ4NL[q3 & 0x0fu]), x0, float(KVALUES_IQ4NL[q3 >> 4]) * x1), a3);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// OCP MXFP4 (GGUF ID 39): 32 weights in 17 bytes = 1B E8M0 + 16B FP4 E2M1 nibbles
kernel void matvec_mxfp4(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        const ulong boff = ulong(b) * 17ul;
        const float x0 = x[b * 32u + j];
        const float x1 = x[b * 32u + 16u + j];

        device const uchar* b0 = r0 + boff;
        const uchar q0 = b0[1u + j];
        a0 = fma(msl_e8m0_to_f32_half(b0[0]), fma(float(KVALUES_MXFP4_X2[q0 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q0 >> 4]) * x1), a0);

        device const uchar* b1 = r1 + boff;
        const uchar q1 = b1[1u + j];
        a1 = fma(msl_e8m0_to_f32_half(b1[0]), fma(float(KVALUES_MXFP4_X2[q1 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q1 >> 4]) * x1), a1);

        device const uchar* b2 = r2 + boff;
        const uchar q2 = b2[1u + j];
        a2 = fma(msl_e8m0_to_f32_half(b2[0]), fma(float(KVALUES_MXFP4_X2[q2 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q2 >> 4]) * x1), a2);

        device const uchar* b3 = r3 + boff;
        const uchar q3 = b3[1u + j];
        a3 = fma(msl_e8m0_to_f32_half(b3[0]), fma(float(KVALUES_MXFP4_X2[q3 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q3 >> 4]) * x1), a3);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// NVFP4 (GGUF ID 40): 64 weights in 36 bytes = 4B FP8 E4M3 sub-scales + 32B FP4 E2M1 nibbles
kernel void matvec_nvfp4(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint sb = lane >> 3;      // 0..3
    const uint j = lane & 7u;       // 0..7
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 36ul;
        const uint xbase = b * 64u + sb * 16u;
        const float x0 = x[xbase + j];
        const float x1 = x[xbase + 8u + j];
        const uint qoff = 4u + sb * 8u + j;

        device const uchar* b0 = r0 + boff;
        uchar q0 = b0[qoff];
        a0 = fma(msl_fp8_e4m3_to_f32_half(b0[sb]), fma(float(KVALUES_MXFP4_X2[q0 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q0 >> 4]) * x1), a0);

        device const uchar* b1 = r1 + boff;
        uchar q1 = b1[qoff];
        a1 = fma(msl_fp8_e4m3_to_f32_half(b1[sb]), fma(float(KVALUES_MXFP4_X2[q1 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q1 >> 4]) * x1), a1);

        device const uchar* b2 = r2 + boff;
        uchar q2 = b2[qoff];
        a2 = fma(msl_fp8_e4m3_to_f32_half(b2[sb]), fma(float(KVALUES_MXFP4_X2[q2 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q2 >> 4]) * x1), a2);

        device const uchar* b3 = r3 + boff;
        uchar q3 = b3[qoff];
        a3 = fma(msl_fp8_e4m3_to_f32_half(b3[sb]), fma(float(KVALUES_MXFP4_X2[q3 & 0x0fu]), x0, float(KVALUES_MXFP4_X2[q3 >> 4]) * x1), a3);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// Q1_0 (GGUF ID 41): 128 weights in 18 bytes = 2B f16 scale + 16B 1-bit signs (0 -> -d, 1 -> +d)
kernel void matvec_q1_0(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        const ulong boff = ulong(b) * 18ul;
        const uint xoff = b * 128u + j * 8u;
        float xv[8];
        for (uint k = 0u; k < 8u; ++k) {
            xv[k] = x[xoff + k];
        }

        device const uchar* blks[4] = { r0 + boff, r1 + boff, r2 + boff, r3 + boff };
        float sums[4];
        for (int r = 0; r < 4; ++r) {
            uint bits = uint(blks[r][2u + j]);
            float s = 0.0f;
            for (uint k = 0u; k < 8u; ++k) {
                s += ((bits & (1u << k)) != 0u) ? xv[k] : -xv[k];
            }
            sums[r] = read_f16(blks[r]) * s;
        }
        a0 += sums[0];
        a1 += sums[1];
        a2 += sums[2];
        a3 += sums[3];
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// PTQ1_0 (PrismML GGUF ID 143 — Ternary-Bonsai-2.5-27B):
// 128 ternary weights in 28 bytes:
//   qs[0..16]  : 5 trits MSB-first, stride 16 (elements 0..80)
//   qs[16..24] : 5 trits MSB-first, stride 8  (elements 80..120)
//   qh[24..26] : 4 trits MSB-first, stride 2  (elements 120..128)
//   d[26..28]  : little-endian IEEE-754 f16 scale
// Zero-LUT, zero-branch single-stage 32-lane mapping using the identity
// sum((t_m - 1) * x_m) = sum(t_m * x_m) - x_sum (x_sum shared across 4 rows!).
inline float ptq1_0_dot_byte(
    device const uchar* blk,
    uint byte_idx,
    float x0, float x1, float x2, float x3, float x4,
    float x_sum
) {
    ushort v = ushort(blk[byte_idx]);
    v *= 3u; float s = fma(float(v >> 8), x0, -x_sum); v &= 0xffu;
    v *= 3u; s = fma(float(v >> 8), x1, s);            v &= 0xffu;
    v *= 3u; s = fma(float(v >> 8), x2, s);            v &= 0xffu;
    v *= 3u; s = fma(float(v >> 8), x3, s);            v &= 0xffu;
    v *= 3u; s = fma(float(v >> 8), x4, s);
    return s * read_f16(blk + 26u);
}

kernel void matvec_ptq1_0(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    // Precompute lane-invariant element offsets within each 128-weight block.
    const uint byte_idx = (lane < 26u) ? lane : 0u;
    uint off0 = 0u, off1 = 0u, off2 = 0u, off3 = 0u, off4 = 0u;
    float mask03 = 0.0f;
    float mask4 = 0.0f;
    if (lane < 16u) {
        off0 = lane; off1 = 16u + lane; off2 = 32u + lane; off3 = 48u + lane; off4 = 64u + lane;
        mask03 = 1.0f; mask4 = 1.0f;
    } else if (lane < 24u) {
        uint j = lane - 16u;
        off0 = 80u + j; off1 = 88u + j; off2 = 96u + j; off3 = 104u + j; off4 = 112u + j;
        mask03 = 1.0f; mask4 = 1.0f;
    } else if (lane < 26u) {
        uint j = lane - 24u;
        off0 = 120u + j; off1 = 122u + j; off2 = 124u + j; off3 = 126u + j; off4 = 0u;
        mask03 = 1.0f; mask4 = 0.0f;
    }

    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;
    for (uint b = 0u; b < p.n_blocks; ++b) {
        device const float* xb = x + b * 128u;
        const float x0 = xb[off0] * mask03;
        const float x1 = xb[off1] * mask03;
        const float x2 = xb[off2] * mask03;
        const float x3 = xb[off3] * mask03;
        const float x4 = xb[off4] * mask4;
        const float x_sum = (x0 + x1) + (x2 + x3) + x4;

        const ulong boff = ulong(b) * 28ul;
        a0 += ptq1_0_dot_byte(r0 + boff, byte_idx, x0, x1, x2, x3, x4, x_sum);
        a1 += ptq1_0_dot_byte(r1 + boff, byte_idx, x0, x1, x2, x3, x4, x_sum);
        a2 += ptq1_0_dot_byte(r2 + boff, byte_idx, x0, x1, x2, x3, x4, x_sum);
        a3 += ptq1_0_dot_byte(r3 + boff, byte_idx, x0, x1, x2, x3, x4, x_sum);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// ============================================================================
// 3. K-Quant Superblock Formats (256 weights/block, 2 simdgroups/TG, 2 rows/sg = 4 rows/TG)
// ============================================================================

kernel void matvec_q2_k(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint sub = lane >> 4;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 84ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u;

        const float d0 = read_f16(b0 + 80u);
        const float dm0 = read_f16(b0 + 82u);
        const float d1 = read_f16(b1 + 80u);
        const float dm1 = read_f16(b1 + 82u);

        for (uint hidx = 0u; hidx < 2u; ++hidx) {
            const uchar q0 = b0[16u + hidx * 32u + lane];
            const uchar q1 = b1[16u + hidx * 32u + lane];
            for (uint j = 0u; j < 4u; ++j) {
                const uint shift = j * 2u;
                const uint is = hidx * 8u + j * 2u + sub;
                const float xv = xb[hidx * 128u + j * 32u + lane];

                const uchar sc0 = b0[is];
                const float w0 = d0 * float(sc0 & 0x0fu) * float((q0 >> shift) & 3u)
                               - dm0 * float(sc0 >> 4);
                a0 = fma(w0, xv, a0);

                const uchar sc1 = b1[is];
                const float w1 = d1 * float(sc1 & 0x0fu) * float((q1 >> shift) & 3u)
                               - dm1 * float(sc1 >> 4);
                a1 = fma(w1, xv, a1);
            }
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

inline float q3_k_scale_at(uint is, uint s0, uint s1, uint s2, uint s3) {
    uint word = (is < 4u) ? s0 : ((is < 8u) ? s1 : ((is < 12u) ? s2 : s3));
    uint byte_val = (word >> ((is & 3u) * 8u)) & 0xffu;
    return float(int(byte_val) - 32);
}

kernel void matvec_q3_k(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint KMASK1 = 0x03030303u;
    const uint KMASK2 = 0x0f0f0f0fu;
    const uint sub = lane >> 4;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 110ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u;

        const float d0 = read_f16(b0 + 108u);
        const uint u0_0 = read_u32(b0 + 96u), u0_1 = read_u32(b0 + 100u), t0 = read_u32(b0 + 104u);
        const uint s0_0 = (u0_0 & KMASK2) | ((t0 & KMASK1) << 4);
        const uint s0_1 = (u0_1 & KMASK2) | (((t0 >> 2) & KMASK1) << 4);
        const uint s0_2 = ((u0_0 >> 4) & KMASK2) | (((t0 >> 4) & KMASK1) << 4);
        const uint s0_3 = ((u0_1 >> 4) & KMASK2) | (((t0 >> 6) & KMASK1) << 4);
        const uchar hm0 = b0[lane];

        const float d1 = read_f16(b1 + 108u);
        const uint u1_0 = read_u32(b1 + 96u), u1_1 = read_u32(b1 + 100u), t1 = read_u32(b1 + 104u);
        const uint s1_0 = (u1_0 & KMASK2) | ((t1 & KMASK1) << 4);
        const uint s1_1 = (u1_1 & KMASK2) | (((t1 >> 2) & KMASK1) << 4);
        const uint s1_2 = ((u1_0 >> 4) & KMASK2) | (((t1 >> 4) & KMASK1) << 4);
        const uint s1_3 = ((u1_1 >> 4) & KMASK2) | (((t1 >> 6) & KMASK1) << 4);
        const uchar hm1 = b1[lane];

        float sum0 = 0.0f, sum1 = 0.0f;
        for (uint hidx = 0u; hidx < 2u; ++hidx) {
            const uchar q0 = b0[32u + hidx * 32u + lane];
            const uchar q1 = b1[32u + hidx * 32u + lane];
            for (uint j = 0u; j < 4u; ++j) {
                const uint shift = j * 2u;
                const uint m = 1u << (hidx * 4u + j);
                const uint is = hidx * 8u + j * 2u + sub;
                const float xv = xb[hidx * 128u + j * 32u + lane];

                const int qv0 = int((q0 >> shift) & 3u) - (((hm0 & m) != 0u) ? 0 : 4);
                sum0 = fma(q3_k_scale_at(is, s0_0, s0_1, s0_2, s0_3) * float(qv0), xv, sum0);

                const int qv1 = int((q1 >> shift) & 3u) - (((hm1 & m) != 0u) ? 0 : 4);
                sum1 = fma(q3_k_scale_at(is, s1_0, s1_1, s1_2, s1_3) * float(qv1), xv, sum1);
            }
        }
        a0 = fma(d0, sum0, a0);
        a1 = fma(d1, sum1, a1);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

// Zero-loop 128-byte coalesced Q4_K: 32 lanes cover all 4 chunks x 32 bytes in ONE shot
// (chunk = lane >> 3, q4 = (lane & 7) * 4, float4 activation loads shared across 4 rows!).
inline float q4_k_dot_4b(
    device const uchar* blk,
    uint lane,
    uint chunk,
    float4 x_lo,
    float4 x_hi,
    float sum_x_lo,
    float sum_x_hi
) {
    const float d = read_f16(blk);
    const float dm = read_f16(blk + 2u);
    device const uchar* sc = blk + 4u;
    const uint is = chunk * 2u;
    uint sc1, m1, sc2, m2;
    if (chunk < 2u) {
        sc1 = sc[is] & 63u;
        m1  = sc[is + 4u] & 63u;
        sc2 = sc[is + 1u] & 63u;
        m2  = sc[is + 5u] & 63u;
    } else {
        sc1 = (sc[is + 4u] & 0x0fu) | ((sc[is - 4u] >> 6) << 4);
        m1  = (sc[is + 4u] >> 4)    | ((sc[is] >> 6) << 4);
        sc2 = (sc[is + 5u] & 0x0fu) | ((sc[is - 3u] >> 6) << 4);
        m2  = (sc[is + 5u] >> 4)    | ((sc[is + 1u] >> 6) << 4);
    }

    device const uchar* qp = blk + 16u + lane * 4u;
    const uchar q0 = qp[0], q1 = qp[1], q2 = qp[2], q3 = qp[3];
    const float4 vlo = float4(q0 & 0x0fu, q1 & 0x0fu, q2 & 0x0fu, q3 & 0x0fu);
    const float4 vhi = float4(q0 >> 4,    q1 >> 4,    q2 >> 4,    q3 >> 4);
    const float dot_q = fma(float(sc1), dot(vlo, x_lo), float(sc2) * dot(vhi, x_hi));
    const float dot_m = fma(float(m1), sum_x_lo, float(m2) * sum_x_hi);
    return fma(d, dot_q, -dm * dot_m);
}

kernel void matvec_q4_k(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint chunk = lane >> 3;
    const uint q4 = (lane & 7u) * 4u;
    const uint x_lo_off = chunk * 64u + q4;
    const uint x_hi_off = x_lo_off + 32u;

    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;
    for (uint b = 0u; b < p.n_blocks; ++b) {
        device const float* xb = x + b * 256u;
        const float4 x_lo = (p.x_aligned16 != 0u)
            ? *(device const float4*)(xb + x_lo_off)
            : load_f32x4(xb + x_lo_off);
        const float4 x_hi = (p.x_aligned16 != 0u)
            ? *(device const float4*)(xb + x_hi_off)
            : load_f32x4(xb + x_hi_off);
        const float sum_x_lo = (x_lo.x + x_lo.y) + (x_lo.z + x_lo.w);
        const float sum_x_hi = (x_hi.x + x_hi.y) + (x_hi.z + x_hi.w);

        const ulong boff = ulong(b) * 144ul;
        a0 += q4_k_dot_4b(r0 + boff, lane, chunk, x_lo, x_hi, sum_x_lo, sum_x_hi);
        a1 += q4_k_dot_4b(r1 + boff, lane, chunk, x_lo, x_hi, sum_x_lo, sum_x_hi);
        a2 += q4_k_dot_4b(r2 + boff, lane, chunk, x_lo, x_hi, sum_x_lo, sum_x_hi);
        a3 += q4_k_dot_4b(r3 + boff, lane, chunk, x_lo, x_hi, sum_x_lo, sum_x_hi);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// Zero-loop 128-byte coalesced Q5_K: 32 lanes cover all 4 chunks in ONE shot!
inline float q5_k_dot_4b(
    device const uchar* blk,
    uint lane,
    uint chunk,
    uint q4,
    float4 x_lo,
    float4 x_hi,
    float sum_x_lo,
    float sum_x_hi
) {
    const float d = read_f16(blk);
    const float dm = read_f16(blk + 2u);
    device const uchar* sc = blk + 4u;
    const uint is = chunk * 2u;
    uint sc1, m1, sc2, m2;
    if (chunk < 2u) {
        sc1 = sc[is] & 63u;
        m1  = sc[is + 4u] & 63u;
        sc2 = sc[is + 1u] & 63u;
        m2  = sc[is + 5u] & 63u;
    } else {
        sc1 = (sc[is + 4u] & 0x0fu) | ((sc[is - 4u] >> 6) << 4);
        m1  = (sc[is + 4u] >> 4)    | ((sc[is] >> 6) << 4);
        sc2 = (sc[is + 5u] & 0x0fu) | ((sc[is - 3u] >> 6) << 4);
        m2  = (sc[is + 5u] >> 4)    | ((sc[is + 1u] >> 6) << 4);
    }

    const uchar u1 = uchar(1u << (2u * chunk));
    const uchar u2 = uchar(1u << (2u * chunk + 1u));
    device const uchar* qhp = blk + 16u + q4;
    device const uchar* qp = blk + 48u + lane * 4u;
    const uchar h0 = qhp[0], h1 = qhp[1], h2 = qhp[2], h3 = qhp[3];
    const uchar q0 = qp[0],  q1 = qp[1],  q2 = qp[2],  q3 = qp[3];

    const float4 vlo = float4(
        uint(q0 & 0x0fu) + (((h0 & u1) != 0u) ? 16u : 0u),
        uint(q1 & 0x0fu) + (((h1 & u1) != 0u) ? 16u : 0u),
        uint(q2 & 0x0fu) + (((h2 & u1) != 0u) ? 16u : 0u),
        uint(q3 & 0x0fu) + (((h3 & u1) != 0u) ? 16u : 0u)
    );
    const float4 vhi = float4(
        uint(q0 >> 4) + (((h0 & u2) != 0u) ? 16u : 0u),
        uint(q1 >> 4) + (((h1 & u2) != 0u) ? 16u : 0u),
        uint(q2 >> 4) + (((h2 & u2) != 0u) ? 16u : 0u),
        uint(q3 >> 4) + (((h3 & u2) != 0u) ? 16u : 0u)
    );
    const float dot_q = fma(float(sc1), dot(vlo, x_lo), float(sc2) * dot(vhi, x_hi));
    const float dot_m = fma(float(m1), sum_x_lo, float(m2) * sum_x_hi);
    return fma(d, dot_q, -dm * dot_m);
}

kernel void matvec_q5_k(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint chunk = lane >> 3;
    const uint q4 = (lane & 7u) * 4u;
    const uint x_lo_off = chunk * 64u + q4;
    const uint x_hi_off = x_lo_off + 32u;

    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;
    for (uint b = 0u; b < p.n_blocks; ++b) {
        device const float* xb = x + b * 256u;
        const float4 x_lo = (p.x_aligned16 != 0u)
            ? *(device const float4*)(xb + x_lo_off)
            : load_f32x4(xb + x_lo_off);
        const float4 x_hi = (p.x_aligned16 != 0u)
            ? *(device const float4*)(xb + x_hi_off)
            : load_f32x4(xb + x_hi_off);
        const float sum_x_lo = (x_lo.x + x_lo.y) + (x_lo.z + x_lo.w);
        const float sum_x_hi = (x_hi.x + x_hi.y) + (x_hi.z + x_hi.w);

        const ulong boff = ulong(b) * 176ul;
        a0 += q5_k_dot_4b(r0 + boff, lane, chunk, q4, x_lo, x_hi, sum_x_lo, sum_x_hi);
        a1 += q5_k_dot_4b(r1 + boff, lane, chunk, q4, x_lo, x_hi, sum_x_lo, sum_x_hi);
        a2 += q5_k_dot_4b(r2 + boff, lane, chunk, q4, x_lo, x_hi, sum_x_lo, sum_x_hi);
        a3 += q5_k_dot_4b(r3 + boff, lane, chunk, q4, x_lo, x_hi, sum_x_lo, sum_x_hi);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// Q6_K (256 weights / 210 bytes): 32-lane contiguous coalesced loads (hidx = 0..2)
// with 4-row activation reuse (118+ GB/s on Apple M2 Max!).
inline float q6_k_dot_half_lane(
    device const uchar* blk,
    uint hidx,
    uint lane,
    uint is,
    float x0, float x1, float x2, float x3
) {
    device const uchar* ql = blk + hidx * 64u;
    device const uchar* qh = blk + 128u + hidx * 32u;
    device const uchar* sc = blk + 192u + hidx * 8u;
    const uchar ql_a = ql[lane];
    const uchar ql_b = ql[lane + 32u];
    const uchar qh_v = qh[lane];
    const int q1 = int((ql_a & 0x0fu) | ((qh_v & 0x03u) << 4)) - 32;
    const int q2 = int((ql_b & 0x0fu) | (((qh_v >> 2) & 0x03u) << 4)) - 32;
    const int q3 = int((ql_a >> 4)    | (((qh_v >> 4) & 0x03u) << 4)) - 32;
    const int q4 = int((ql_b >> 4)    | (((qh_v >> 6) & 0x03u) << 4)) - 32;
    float s = float(char(sc[is])) * float(q1) * x0;
    s = fma(float(char(sc[is + 2u])) * float(q2), x1, s);
    s = fma(float(char(sc[is + 4u])) * float(q3), x2, s);
    return fma(float(char(sc[is + 6u])) * float(q4), x3, s);
}

kernel void matvec_q6_k(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    const uint is = lane >> 4;
    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 210ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const uchar* b2 = r2 + boff;
        device const uchar* b3 = r3 + boff;
        device const float* xb = x + b * 256u;

        float s0 = 0.0f, s1 = 0.0f, s2 = 0.0f, s3 = 0.0f;
        for (uint hidx = 0u; hidx < 2u; ++hidx) {
            const uint y_off = hidx * 128u;
            const float x0 = xb[y_off + lane];
            const float x1 = xb[y_off + lane + 32u];
            const float x2 = xb[y_off + lane + 64u];
            const float x3 = xb[y_off + lane + 96u];
            s0 += q6_k_dot_half_lane(b0, hidx, lane, is, x0, x1, x2, x3);
            s1 += q6_k_dot_half_lane(b1, hidx, lane, is, x0, x1, x2, x3);
            s2 += q6_k_dot_half_lane(b2, hidx, lane, is, x0, x1, x2, x3);
            s3 += q6_k_dot_half_lane(b3, hidx, lane, is, x0, x1, x2, x3);
        }
        a0 = fma(read_f16(b0 + 208u), s0, a0);
        a1 = fma(read_f16(b1 + 208u), s1, a1);
        a2 = fma(read_f16(b2 + 208u), s2, a2);
        a3 = fma(read_f16(b3 + 208u), s3, a3);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

// ============================================================================
// 4. IQ Superblock Formats: IQ4_XS (zero-loop 128B coalesced, 8 rows/TG),
//    IQ3_S, IQ2_XXS, IQ2_XS, IQ2_S, IQ3_XXS, IQ1_S, IQ1_M (4 rows/TG)
// ============================================================================

inline float iq4_xs_dot_4b(
    device const uchar* blk,
    uint lane,
    uint ib,
    bool aligned4,
    float4 x_lo,
    float4 x_hi
) {
    float d;
    uint sh, ls, q0, q1, q2, q3;
    if (aligned4) {
        const uint h0 = *(device const uint*)(blk);
        const uint h1 = *(device const uint*)(blk + 4u);
        d = float(as_type<half>(ushort(h0 & 0xffffu)));
        sh = h0 >> 16;
        ls = ((h1 >> (4u * ib)) & 0x0fu) | (((sh >> (2u * ib)) & 3u) << 4);
        const uint qw = *(device const uint*)(blk + 8u + lane * 4u);
        q0 = qw & 0xffu;
        q1 = (qw >> 8) & 0xffu;
        q2 = (qw >> 16) & 0xffu;
        q3 = qw >> 24;
    } else {
        d = read_f16(blk);
        sh = uint(read_u16(blk + 2u));
        ls = uint((blk[4u + (ib >> 1)] >> (4u * (ib & 1u))) & 0x0fu)
           | (((sh >> (2u * ib)) & 3u) << 4);
        device const uchar* qp = blk + 8u + lane * 4u;
        q0 = qp[0]; q1 = qp[1]; q2 = qp[2]; q3 = qp[3];
    }
    const float4 vlo = float4(
        KVALUES_IQ4NL[q0 & 0x0fu],
        KVALUES_IQ4NL[q1 & 0x0fu],
        KVALUES_IQ4NL[q2 & 0x0fu],
        KVALUES_IQ4NL[q3 & 0x0fu]
    );
    const float4 vhi = float4(
        KVALUES_IQ4NL[q0 >> 4],
        KVALUES_IQ4NL[q1 >> 4],
        KVALUES_IQ4NL[q2 >> 4],
        KVALUES_IQ4NL[q3 >> 4]
    );
    return (d * float(int(ls) - 32)) * (dot(vlo, x_lo) + dot(vhi, x_hi));
}

kernel void matvec_iq4_xs(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 4u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;
    device const uchar* r2 = (row0 + 2u < p.out_rows) ? (r1 + p.row_bytes) : r0;
    device const uchar* r3 = (row0 + 3u < p.out_rows) ? (r2 + p.row_bytes) : r0;

    // IQ4_XS block stride is 136B (multiple of 4), so 4B alignment is loop-invariant.
    const bool aligned4 = ((ulong(base) & 3ul) == 0ul) && ((p.row_bytes & 3u) == 0u);

    const uint ib = lane >> 2;
    const uint q4 = (lane & 3u) * 4u;
    const uint x_lo_off = ib * 32u + q4;
    const uint x_hi_off = x_lo_off + 16u;

    float a0 = 0.0f, a1 = 0.0f, a2 = 0.0f, a3 = 0.0f;
    for (uint b = 0u; b < p.n_blocks; ++b) {
        device const float* xb = x + b * 256u;
        const float4 x_lo = (p.x_aligned16 != 0u)
            ? *(device const float4*)(xb + x_lo_off)
            : load_f32x4(xb + x_lo_off);
        const float4 x_hi = (p.x_aligned16 != 0u)
            ? *(device const float4*)(xb + x_hi_off)
            : load_f32x4(xb + x_hi_off);

        const ulong boff = ulong(b) * 136ul;
        a0 += iq4_xs_dot_4b(r0 + boff, lane, ib, aligned4, x_lo, x_hi);
        a1 += iq4_xs_dot_4b(r1 + boff, lane, ib, aligned4, x_lo, x_hi);
        a2 += iq4_xs_dot_4b(r2 + boff, lane, ib, aligned4, x_lo, x_hi);
        a3 += iq4_xs_dot_4b(r3 + boff, lane, ib, aligned4, x_lo, x_hi);
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    a2 = simd_sum(a2);
    a3 = simd_sum(a3);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
        if (row0 + 2u < p.out_rows) out[row0 + 2u] = a2;
        if (row0 + 3u < p.out_rows) out[row0 + 3u] = a3;
    }
}

inline float dot8_iq_u32_pair(uint g1, uint g2, uint sig, thread const float* xv) {
    float s = 0.0f;
    for (uint j = 0u; j < 4u; ++j) {
        float w1 = float((g1 >> (8u * j)) & 0xffu) * (((sig & (1u << j)) != 0u) ? -1.0f : 1.0f);
        float w2 = float((g2 >> (8u * j)) & 0xffu) * (((sig & (1u << (j + 4u))) != 0u) ? -1.0f : 1.0f);
        s = fma(w1, xv[j], fma(w2, xv[j + 4u], s));
    }
    return s;
}

inline float dot8_iq_u64_signed(ulong grid, uint sig, thread const float* xv) {
    float s = 0.0f;
    for (uint j = 0u; j < 8u; ++j) {
        float mag = float((grid >> (8u * j)) & 0xfful);
        float w = ((sig & (1u << j)) != 0u) ? -mag : mag;
        s = fma(w, xv[j], s);
    }
    return s;
}

inline float dot8_iq1_trit_delta(ulong grid, float delta, thread const float* xv) {
    float s = 0.0f;
    for (uint j = 0u; j < 8u; ++j) {
        float g = float(char((grid >> (8u * j)) & 0xfful));
        s = fma(g + delta, xv[j], s);
    }
    return s;
}

kernel void matvec_iq3_s(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    constant uint* iq3s_grid    [[buffer(4)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint ib32 = lane >> 2;
    const uint l = lane & 3u;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 110ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u + lane * 8u;
        float xv[8];
        for (uint j = 0u; j < 8u; ++j) xv[j] = xb[j];

        // Row 0
        {
            const float d = read_f16(b0);
            const uchar sc_b = b0[106u + (ib32 >> 1)];
            const uint sc = ((ib32 & 1u) == 0u) ? (sc_b & 0x0fu) : (sc_b >> 4);
            const float db = d * float(1u + 2u * sc);
            const uint qh = uint(b0[66u + ib32]);
            const uint idx1 = uint(b0[2u + 2u * lane])      | ((qh << (8u - 2u * l)) & 256u);
            const uint idx2 = uint(b0[2u + 2u * lane + 1u]) | ((qh << (7u - 2u * l)) & 256u);
            const uint sig = uint(b0[74u + lane]);
            a0 = fma(db, dot8_iq_u32_pair(iq3s_grid[idx1], iq3s_grid[idx2], sig, xv), a0);
        }
        // Row 1
        {
            const float d = read_f16(b1);
            const uchar sc_b = b1[106u + (ib32 >> 1)];
            const uint sc = ((ib32 & 1u) == 0u) ? (sc_b & 0x0fu) : (sc_b >> 4);
            const float db = d * float(1u + 2u * sc);
            const uint qh = uint(b1[66u + ib32]);
            const uint idx1 = uint(b1[2u + 2u * lane])      | ((qh << (8u - 2u * l)) & 256u);
            const uint idx2 = uint(b1[2u + 2u * lane + 1u]) | ((qh << (7u - 2u * l)) & 256u);
            const uint sig = uint(b1[74u + lane]);
            a1 = fma(db, dot8_iq_u32_pair(iq3s_grid[idx1], iq3s_grid[idx2], sig, xv), a1);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

kernel void matvec_iq2_xxs(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    constant ulong* iq2xxs_grid [[buffer(4)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint ib32 = lane >> 2;
    const uint l = lane & 3u;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 66ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u + lane * 8u;
        float xv[8];
        for (uint j = 0u; j < 8u; ++j) xv[j] = xb[j];

        {
            const float d = read_f16(b0);
            device const uchar* q = b0 + 2u + ib32 * 8u;
            const uint aux = read_u32(q + 4u);
            const float db = d * (0.5f + float(aux >> 28)) * 0.25f;
            const uint sig = ksigns_iq2xs((aux >> (7u * l)) & 127u);
            a0 = fma(db, dot8_iq_u64_signed(iq2xxs_grid[q[l]], sig, xv), a0);
        }
        {
            const float d = read_f16(b1);
            device const uchar* q = b1 + 2u + ib32 * 8u;
            const uint aux = read_u32(q + 4u);
            const float db = d * (0.5f + float(aux >> 28)) * 0.25f;
            const uint sig = ksigns_iq2xs((aux >> (7u * l)) & 127u);
            a1 = fma(db, dot8_iq_u64_signed(iq2xxs_grid[q[l]], sig, xv), a1);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

kernel void matvec_iq2_xs(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    constant ulong* iq2xs_grid  [[buffer(4)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint ib32 = lane >> 2;
    const uint l = lane & 3u;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 74ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u + lane * 8u;
        float xv[8];
        for (uint j = 0u; j < 8u; ++j) xv[j] = xb[j];

        {
            const float d = read_f16(b0);
            const uchar sc = b0[66u + ib32];
            const float db = d * (0.5f + float((l < 2u) ? (sc & 0x0fu) : (sc >> 4))) * 0.25f;
            const uint q16 = uint(read_u16(b0 + 2u + 2u * lane));
            const uint sig = ksigns_iq2xs(q16 >> 9);
            a0 = fma(db, dot8_iq_u64_signed(iq2xs_grid[q16 & 511u], sig, xv), a0);
        }
        {
            const float d = read_f16(b1);
            const uchar sc = b1[66u + ib32];
            const float db = d * (0.5f + float((l < 2u) ? (sc & 0x0fu) : (sc >> 4))) * 0.25f;
            const uint q16 = uint(read_u16(b1 + 2u + 2u * lane));
            const uint sig = ksigns_iq2xs(q16 >> 9);
            a1 = fma(db, dot8_iq_u64_signed(iq2xs_grid[q16 & 511u], sig, xv), a1);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

kernel void matvec_iq2_s(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    constant ulong* iq2s_grid   [[buffer(4)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint ib32 = lane >> 2;
    const uint l = lane & 3u;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 82ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u + lane * 8u;
        float xv[8];
        for (uint j = 0u; j < 8u; ++j) xv[j] = xb[j];

        {
            const float d = read_f16(b0);
            const uchar sc = b0[74u + ib32];
            const float db = d * (0.5f + float((l < 2u) ? (sc & 0x0fu) : (sc >> 4))) * 0.25f;
            const uint h = uint(b0[66u + ib32]);
            const uint idx = uint(b0[2u + lane]) | ((h << (8u - 2u * l)) & 0x300u);
            const uint sig = uint(b0[34u + lane]);
            a0 = fma(db, dot8_iq_u64_signed(iq2s_grid[idx], sig, xv), a0);
        }
        {
            const float d = read_f16(b1);
            const uchar sc = b1[74u + ib32];
            const float db = d * (0.5f + float((l < 2u) ? (sc & 0x0fu) : (sc >> 4))) * 0.25f;
            const uint h = uint(b1[66u + ib32]);
            const uint idx = uint(b1[2u + lane]) | ((h << (8u - 2u * l)) & 0x300u);
            const uint sig = uint(b1[34u + lane]);
            a1 = fma(db, dot8_iq_u64_signed(iq2s_grid[idx], sig, xv), a1);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

kernel void matvec_iq3_xxs(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    constant uint* iq3xxs_grid  [[buffer(4)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint ib32 = lane >> 2;
    const uint l = lane & 3u;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 98ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u + lane * 8u;
        float xv[8];
        for (uint j = 0u; j < 8u; ++j) xv[j] = xb[j];

        {
            const float d = read_f16(b0);
            const uint aux = read_u32(b0 + 66u + 4u * ib32);
            const float db = d * (0.5f + float(aux >> 28)) * 0.5f;
            const uint sig = ksigns_iq2xs((aux >> (7u * l)) & 127u);
            const uint g1 = iq3xxs_grid[b0[2u + 2u * lane]];
            const uint g2 = iq3xxs_grid[b0[2u + 2u * lane + 1u]];
            a0 = fma(db, dot8_iq_u32_pair(g1, g2, sig, xv), a0);
        }
        {
            const float d = read_f16(b1);
            const uint aux = read_u32(b1 + 66u + 4u * ib32);
            const float db = d * (0.5f + float(aux >> 28)) * 0.5f;
            const uint sig = ksigns_iq2xs((aux >> (7u * l)) & 127u);
            const uint g1 = iq3xxs_grid[b1[2u + 2u * lane]];
            const uint g2 = iq3xxs_grid[b1[2u + 2u * lane + 1u]];
            a1 = fma(db, dot8_iq_u32_pair(g1, g2, sig, xv), a1);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

kernel void matvec_iq1_s(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    constant ulong* iq1s_grid   [[buffer(4)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint ib = lane >> 2;
    const uint l = lane & 3u;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 50ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u + lane * 8u;
        float xv[8];
        for (uint j = 0u; j < 8u; ++j) xv[j] = xb[j];

        {
            const float d = read_f16(b0);
            const uint qh = uint(read_u16(b0 + 34u + 2u * ib));
            const float dl = d * float(2u * ((qh >> 12) & 7u) + 1u);
            const float delta = ((qh & 0x8000u) != 0u) ? -0.125f : 0.125f;
            const uint idx = uint(b0[2u + lane]) | (((qh >> (3u * l)) & 7u) << 8);
            a0 = fma(dl, dot8_iq1_trit_delta(iq1s_grid[idx], delta, xv), a0);
        }
        {
            const float d = read_f16(b1);
            const uint qh = uint(read_u16(b1 + 34u + 2u * ib));
            const float dl = d * float(2u * ((qh >> 12) & 7u) + 1u);
            const float delta = ((qh & 0x8000u) != 0u) ? -0.125f : 0.125f;
            const uint idx = uint(b1[2u + lane]) | (((qh >> (3u * l)) & 7u) << 8);
            a1 = fma(dl, dot8_iq1_trit_delta(iq1s_grid[idx], delta, xv), a1);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

kernel void matvec_iq1_m(
    device const uchar* weights [[buffer(0)]],
    device const float* x       [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant MatvecParams& p    [[buffer(3)]],
    constant ulong* iq1s_grid   [[buffer(4)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row0 = (tg_id * 2u + sg_id) * 2u;
    if (row0 >= p.out_rows) return;

    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(row0) * p.row_bytes;
    device const uchar* r1 = (row0 + 1u < p.out_rows) ? (r0 + p.row_bytes) : r0;

    const uint ib = lane >> 2;
    const uint l = lane & 3u;
    const uint s_shift = 6u * (ib & 1u) + ((l < 2u) ? 0u : 3u);
    const uint h_idx = ib * 2u + (l >> 1);
    const uint idx_shift = ((l & 1u) == 0u) ? 8u : 4u;
    const uint delta_mask = ((l & 1u) == 0u) ? 0x08u : 0x80u;
    float a0 = 0.0f, a1 = 0.0f;

    for (uint b = 0u; b < p.n_blocks; ++b) {
        const ulong boff = ulong(b) * 56ul;
        device const uchar* b0 = r0 + boff;
        device const uchar* b1 = r1 + boff;
        device const float* xb = x + b * 256u + lane * 8u;
        float xv[8];
        for (uint j = 0u; j < 8u; ++j) xv[j] = xb[j];

        {
            const uint sc0 = uint(read_u16(b0 + 48u));
            const uint sc1 = uint(read_u16(b0 + 50u));
            const uint sc2 = uint(read_u16(b0 + 52u));
            const uint sc3 = uint(read_u16(b0 + 54u));
            const ushort d_bits = ushort((sc0 >> 12) | ((sc1 >> 8) & 0x00f0u)
                                       | ((sc2 >> 4) & 0x0f00u) | (sc3 & 0xf000u));
            const float d = float(as_type<half>(d_bits));
            const uint sw = uint(read_u16(b0 + 48u + 2u * (ib >> 1)));
            const float dl = d * float(2u * ((sw >> s_shift) & 7u) + 1u);
            const uint hb = uint(b0[32u + h_idx]);
            const uint idx = uint(b0[lane]) | ((hb << idx_shift) & 0x700u);
            const float delta = ((hb & delta_mask) != 0u) ? -0.125f : 0.125f;
            a0 = fma(dl, dot8_iq1_trit_delta(iq1s_grid[idx], delta, xv), a0);
        }
        {
            const uint sc0 = uint(read_u16(b1 + 48u));
            const uint sc1 = uint(read_u16(b1 + 50u));
            const uint sc2 = uint(read_u16(b1 + 52u));
            const uint sc3 = uint(read_u16(b1 + 54u));
            const ushort d_bits = ushort((sc0 >> 12) | ((sc1 >> 8) & 0x00f0u)
                                       | ((sc2 >> 4) & 0x0f00u) | (sc3 & 0xf000u));
            const float d = float(as_type<half>(d_bits));
            const uint sw = uint(read_u16(b1 + 48u + 2u * (ib >> 1)));
            const float dl = d * float(2u * ((sw >> s_shift) & 7u) + 1u);
            const uint hb = uint(b1[32u + h_idx]);
            const uint idx = uint(b1[lane]) | ((hb << idx_shift) & 0x700u);
            const float delta = ((hb & delta_mask) != 0u) ? -0.125f : 0.125f;
            a1 = fma(dl, dot8_iq1_trit_delta(iq1s_grid[idx], delta, xv), a1);
        }
    }

    a0 = simd_sum(a0);
    a1 = simd_sum(a1);
    if (lane == 0u) {
        out[row0] = a0;
        if (row0 + 1u < p.out_rows) out[row0 + 1u] = a1;
    }
}

// ============================================================================
// 5. Fused RMSNorm, SwiGLU (SiLU*mul), GeGLU (GELU_tanh*mul), Prism Hadamard
// ============================================================================

kernel void rmsnorm_f32(
    device const float* x       [[buffer(0)]],
    device const float* weight  [[buffer(1)]],
    device float* out           [[buffer(2)]],
    constant RmsNormParams& p   [[buffer(3)]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    threadgroup float sg_sums[8];
    float local_sq = 0.0f;
    for (uint i = tid; i < p.dim; i += 256u) {
        float v = x[i];
        local_sq = fma(v, v, local_sq);
    }
    float s = simd_sum(local_sq);
    if (lane == 0u) {
        sg_sums[sg_id] = s;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid == 0u) {
        float total = 0.0f;
        for (uint k = 0u; k < 8u; ++k) total += sg_sums[k];
        sg_sums[0] = rsqrt(total / float(p.dim) + p.eps);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    const float inv_rms = sg_sums[0];
    for (uint i = tid; i < p.dim; i += 256u) {
        out[i] = x[i] * inv_rms * weight[i];
    }
}

kernel void silu_mul_f32(
    device const float* gate [[buffer(0)]],
    device const float* up   [[buffer(1)]],
    device float* out        [[buffer(2)]],
    constant ElemParams& p   [[buffer(3)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    float g = gate[gid];
    float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
    out[gid] = (g * sig) * up[gid];
}

kernel void geglu_mul_f32(
    device const float* gate [[buffer(0)]],
    device const float* up   [[buffer(1)]],
    device float* out        [[buffer(2)]],
    constant ElemParams& p   [[buffer(3)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    const float SQRT_2_OVER_PI = 0.7978846f;
    const float GELU_COEF_A = 0.044715f;
    float g = gate[gid];
    float inner = clamp(SQRT_2_OVER_PI * g * (1.0f + GELU_COEF_A * g * g), -12.0f, 12.0f);
    float gelu = 0.5f * g * (1.0f + tanh(inner));
    out[gid] = gelu * up[gid];
}

kernel void prism_hadamard_f32(
    device float* data          [[buffer(0)]],
    device const int* signs     [[buffer(1)]],
    constant HadamardParams& p  [[buffer(2)]],
    threadgroup float* buf      [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]]
) {
    const uint n = p.block_size;
    const uint base_off = tg_id * n;
    for (uint i = tid; i < n; i += tg_size) {
        float v = data[base_off + i];
        if (p.has_signs != 0u && signs[base_off + i] < 0) {
            v = -v;
        }
        buf[i] = v;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    const uint half_n = n >> 1;
    for (uint h = 1u; h < n; h <<= 1) {
        for (uint pair = tid; pair < half_n; pair += tg_size) {
            uint j = pair & (h - 1u);
            uint idx0 = ((pair ^ j) << 1) + j;
            uint idx1 = idx0 + h;
            float u = buf[idx0];
            float v = buf[idx1];
            buf[idx0] = u + v;
            buf[idx1] = u - v;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    const float scale = rsqrt(float(n));
    for (uint i = tid; i < n; i += tg_size) {
        data[base_off + i] = buf[i] * scale;
    }
}

// ============================================================================
// 6. Vector Helpers & Zero-Copy Weight-Region RMSNorm
// ============================================================================

kernel void vec_add_f32(
    device float* dst        [[buffer(0)]],
    device const float* src  [[buffer(1)]],
    constant ElemParams& p   [[buffer(2)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    dst[gid] += src[gid];
}

kernel void vec_copy_f32(
    device float* dst        [[buffer(0)]],
    device const float* src  [[buffer(1)]],
    constant ElemParams& p   [[buffer(2)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    dst[gid] = src[gid];
}

kernel void rmsnorm_region_f32(
    device const float* x          [[buffer(0)]],
    device const uchar* weights    [[buffer(1)]],
    device float* out              [[buffer(2)]],
    constant RmsNormRegionParams& p [[buffer(3)]],
    uint token_id [[threadgroup_position_in_grid]],
    uint tid      [[thread_index_in_threadgroup]],
    uint lane     [[thread_index_in_simdgroup]],
    uint sg_id    [[simdgroup_index_in_threadgroup]]
) {
    device const float* x_t = x + ulong(token_id) * ulong(p.dim);
    device float* out_t = out + ulong(token_id) * ulong(p.dim);
    threadgroup float sg_sums[8];
    float local_sq = 0.0f;
    for (uint i = tid; i < p.dim; i += 256u) {
        float v = x_t[i];
        local_sq = fma(v, v, local_sq);
    }
    float s = simd_sum(local_sq);
    if (lane == 0u) {
        sg_sums[sg_id] = s;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid == 0u) {
        float total = 0.0f;
        for (uint k = 0u; k < 8u; ++k) total += sg_sums[k];
        sg_sums[0] = rsqrt(total / float(p.dim) + p.eps);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    const float inv_rms = sg_sums[0];
    for (uint i = tid; i < p.dim; i += 256u) {
        float w = read_dense_scalar(weights, p.weight_byte_offset, i, p.weight_type);
        out_t[i] = x_t[i] * inv_rms * w;
    }
}

kernel void rmsnorm_unit_offset_region_f32(
    device const float* x           [[buffer(0)]],
    device const uchar* weights     [[buffer(1)]],
    device float* out               [[buffer(2)]],
    constant RmsNormRegionParams& p [[buffer(3)]],
    uint token_id [[threadgroup_position_in_grid]],
    uint tid      [[thread_index_in_threadgroup]],
    uint lane     [[thread_index_in_simdgroup]],
    uint sg_id    [[simdgroup_index_in_threadgroup]]
) {
    device const float* x_t = x + ulong(token_id) * ulong(p.dim);
    device float* out_t = out + ulong(token_id) * ulong(p.dim);
    threadgroup float sg_sums[8];
    float local_sq = 0.0f;
    for (uint i = tid; i < p.dim; i += 256u) {
        float v = x_t[i];
        local_sq = fma(v, v, local_sq);
    }
    float s = simd_sum(local_sq);
    if (lane == 0u) {
        sg_sums[sg_id] = s;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid == 0u) {
        float total = 0.0f;
        for (uint k = 0u; k < 8u; ++k) total += sg_sums[k];
        sg_sums[0] = rsqrt(total / float(p.dim) + p.eps);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    const float inv_rms = sg_sums[0];
    for (uint i = tid; i < p.dim; i += 256u) {
        float w = 1.0f + read_dense_scalar(weights, p.weight_byte_offset, i, p.weight_type);
        out_t[i] = x_t[i] * inv_rms * w;
    }
}

kernel void vec_scale_inplace_f32(
    device float* buf            [[buffer(0)]],
    constant VecScaleParams& p   [[buffer(1)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    buf[gid] *= p.scale;
}

kernel void scale_add_residual_f32(
    device float* dst            [[buffer(0)]],
    device const float* src      [[buffer(1)]],
    constant VecScaleParams& p   [[buffer(2)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    dst[gid] = fma(src[gid], p.scale, dst[gid]);
}

kernel void logit_softcap_inplace_f32(
    device float* logits           [[buffer(0)]],
    constant LogitSoftcapParams& p [[buffer(1)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    float x = logits[gid];
    logits[gid] = p.cap * tanh(clamp(x * p.inv_cap, -15.0f, 15.0f));
}

// ============================================================================
// 7. Bonsai-27B Full On-GPU Gated DeltaNet (Causal Conv1d+SiLU + Recurrence)
// ============================================================================

kernel void gdn_conv1d_silu_f32(
    device const float* qkv_in     [[buffer(0)]],
    device float* qkv_out          [[buffer(1)]],
    device float* conv_state       [[buffer(2)]],
    device const uchar* conv_w     [[buffer(3)]],
    constant GdnConv1dParams& p    [[buffer(4)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.conv_channels) return;
    const float x_cur = qkv_in[gid];
    const uint k_len = p.kernel_len;
    const uint w_base = gid * k_len;
    float acc = x_cur * read_dense_scalar(conv_w, p.weight_byte_offset, w_base + (k_len - 1u), p.weight_type);

    const uint hist_len = k_len - 1u;
    if (hist_len > 0u) {
        for (uint tap = 0u; tap < hist_len; ++tap) {
            const uint slot = (p.conv_cursor + tap) % hist_len;
            const float h_val = conv_state[ulong(slot) * ulong(p.conv_channels) + ulong(gid)];
            acc = fma(h_val, read_dense_scalar(conv_w, p.weight_byte_offset, w_base + tap, p.weight_type), acc);
        }
        conv_state[ulong(p.conv_cursor) * ulong(p.conv_channels) + ulong(gid)] = x_cur;
    }

    const float sig = (acc >= -80.0f) ? (1.0f / (1.0f + exp(-acc))) : 0.0f;
    qkv_out[gid] = acc * sig;
}

kernel void gdn_recurrent_step_f32(
    device const float* qkv_buf         [[buffer(0)]],
    device const float* gate_buf        [[buffer(1)]],
    device const float* alpha_buf       [[buffer(2)]],
    device const float* beta_buf        [[buffer(3)]],
    device const uchar* ssm_a_w         [[buffer(4)]],
    device const uchar* ssm_dt_bias_w   [[buffer(5)]],
    device const uchar* ssm_norm_w      [[buffer(6)]],
    device float* state_buf             [[buffer(7)]],
    device float* out_buf               [[buffer(8)]],
    constant GdnRecurrentParams& p      [[buffer(9)]],
    threadgroup float* tg_mem           [[threadgroup(0)]],
    uint vh      [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    if (vh >= p.num_v_heads) return;

    // Qwen3.5 broadcasts K/Q across V heads via modulo: kh = vh % num_k_heads.
    const uint kh = vh % p.num_k_heads;

    threadgroup float* tg_q  = tg_mem;
    threadgroup float* tg_k  = tg_mem + p.key_dim;
    threadgroup float* tg_y  = tg_mem + 2u * p.key_dim;
    threadgroup float* tg_sg = tg_mem + 2u * p.key_dim + p.val_dim;

    device const float* q_head = qkv_buf + ulong(kh) * ulong(p.key_dim);
    device const float* k_head = qkv_buf + ulong(p.num_k_heads + kh) * ulong(p.key_dim);
    device const float* v_head = qkv_buf
        + ulong(2u * p.num_k_heads) * ulong(p.key_dim)
        + ulong(vh) * ulong(p.val_dim);
    device const float* gate_head = gate_buf + ulong(vh) * ulong(p.val_dim);
    device float* s_head = state_buf + ulong(vh) * ulong(p.key_dim) * ulong(p.val_dim);

    // 1. Load & L2-normalize Q[kh] and K[kh]: x / max(sqrt(sum(x^2)), rms_eps).
    float q_sq = 0.0f;
    float k_sq = 0.0f;
    for (uint i = tid; i < p.key_dim; i += tg_size) {
        float qv = q_head[i];
        float kv = k_head[i];
        tg_q[i] = qv;
        tg_k[i] = kv;
        q_sq = fma(qv, qv, q_sq);
        k_sq = fma(kv, kv, k_sq);
    }
    q_sq = simd_sum(q_sq);
    k_sq = simd_sum(k_sq);
    if (lane == 0u) {
        tg_sg[sg_id] = q_sq;
        tg_sg[8u + sg_id] = k_sq;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid == 0u) {
        float qs = 0.0f;
        float ks = 0.0f;
        for (uint s = 0u; s < n_sg; ++s) {
            qs += tg_sg[s];
            ks += tg_sg[8u + s];
        }
        tg_sg[0] = 1.0f / max(sqrt(qs), p.rms_eps);
        tg_sg[1] = 1.0f / max(sqrt(ks), p.rms_eps);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    const float q_inv = tg_sg[0];
    const float k_inv = tg_sg[1];
    for (uint i = tid; i < p.key_dim; i += tg_size) {
        tg_q[i] *= q_inv;
        tg_k[i] *= k_inv;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 2. Per-head decay g and delta learning rate beta.
    const float b_raw = beta_buf[vh];
    const float beta_val = (b_raw >= -80.0f) ? (1.0f / (1.0f + exp(-b_raw))) : 0.0f;
    const float dt_bias = read_dense_scalar(ssm_dt_bias_w, p.ssm_dt_bias_byte_offset, vh, p.ssm_dt_bias_type);
    const float a_w = read_dense_scalar(ssm_a_w, p.ssm_a_byte_offset, vh, p.ssm_a_type);
    const float a_in = alpha_buf[vh] + dt_bias;
    const float sp = (a_in > 20.0f) ? a_in : ((a_in < -80.0f) ? 0.0f : log(1.0f + exp(a_in)));
    const float g_val = exp(a_w * sp);
    const float q_scale = 1.0f / sqrt(float(p.key_dim));

    // 3. Coalesced column-major recurrence over S[k, v] (contiguous along v).
    float y_reg = 0.0f;
    float local_y_sq = 0.0f;
    const ulong v_stride = ulong(p.val_dim);

    if (p.val_dim <= tg_size) {
        if (tid < p.val_dim) {
            const uint v = tid;
            float sk = 0.0f;
            uint k = 0u;
            for (; k + 4u <= p.key_dim; k += 4u) {
                ulong base_k = ulong(k) * v_stride + ulong(v);
                sk = fma(s_head[base_k],                  tg_k[k],      sk);
                sk = fma(s_head[base_k + v_stride],       tg_k[k + 1u], sk);
                sk = fma(s_head[base_k + 2ul * v_stride], tg_k[k + 2u], sk);
                sk = fma(s_head[base_k + 3ul * v_stride], tg_k[k + 3u], sk);
            }
            for (; k < p.key_dim; ++k) {
                sk = fma(s_head[ulong(k) * v_stride + ulong(v)], tg_k[k], sk);
            }
            const float delta_v = (v_head[v] - sk * g_val) * beta_val;

            float y_acc = 0.0f;
            k = 0u;
            for (; k + 4u <= p.key_dim; k += 4u) {
                ulong idx0 = ulong(k) * v_stride + ulong(v);
                ulong idx1 = idx0 + v_stride;
                ulong idx2 = idx1 + v_stride;
                ulong idx3 = idx2 + v_stride;
                float u0 = fma(s_head[idx0], g_val, delta_v * tg_k[k]);
                float u1 = fma(s_head[idx1], g_val, delta_v * tg_k[k + 1u]);
                float u2 = fma(s_head[idx2], g_val, delta_v * tg_k[k + 2u]);
                float u3 = fma(s_head[idx3], g_val, delta_v * tg_k[k + 3u]);
                s_head[idx0] = u0;
                s_head[idx1] = u1;
                s_head[idx2] = u2;
                s_head[idx3] = u3;
                y_acc = fma(u0, tg_q[k],      y_acc);
                y_acc = fma(u1, tg_q[k + 1u], y_acc);
                y_acc = fma(u2, tg_q[k + 2u], y_acc);
                y_acc = fma(u3, tg_q[k + 3u], y_acc);
            }
            for (; k < p.key_dim; ++k) {
                ulong idx = ulong(k) * v_stride + ulong(v);
                float u = fma(s_head[idx], g_val, delta_v * tg_k[k]);
                s_head[idx] = u;
                y_acc = fma(u, tg_q[k], y_acc);
            }
            y_reg = y_acc * q_scale;
            local_y_sq = y_reg * y_reg;
        }
    } else {
        for (uint v = tid; v < p.val_dim; v += tg_size) {
            float sk = 0.0f;
            for (uint k = 0u; k < p.key_dim; ++k) {
                sk = fma(s_head[ulong(k) * v_stride + ulong(v)], tg_k[k], sk);
            }
            const float delta_v = (v_head[v] - sk * g_val) * beta_val;
            float y_acc = 0.0f;
            for (uint k = 0u; k < p.key_dim; ++k) {
                ulong idx = ulong(k) * v_stride + ulong(v);
                float u = fma(s_head[idx], g_val, delta_v * tg_k[k]);
                s_head[idx] = u;
                y_acc = fma(u, tg_q[k], y_acc);
            }
            float yv = y_acc * q_scale;
            tg_y[v] = yv;
            local_y_sq = fma(yv, yv, local_y_sq);
        }
    }

    // 4. Per-head RMSNorm with ssm_norm + silu(gate) + optional gdn_v_grouped permute.
    float sg_y_sq = simd_sum(local_y_sq);
    if (lane == 0u) {
        tg_sg[sg_id] = sg_y_sq;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid == 0u) {
        float total = 0.0f;
        for (uint s = 0u; s < n_sg; ++s) {
            total += tg_sg[s];
        }
        tg_sg[0] = rsqrt(total / float(p.val_dim) + p.rms_eps);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    const float inv_rms = tg_sg[0];
    const uint ratio = p.num_v_heads / p.num_k_heads;
    const uint dst_head = (p.gdn_v_grouped != 0u) ? (kh * ratio + (vh / p.num_k_heads)) : vh;
    device float* out_head = out_buf + ulong(dst_head) * ulong(p.val_dim);

    if (p.val_dim <= tg_size) {
        if (tid < p.val_dim) {
            const float wn = read_dense_scalar(ssm_norm_w, p.ssm_norm_byte_offset, tid, p.ssm_norm_type);
            const float z = gate_head[tid];
            const float sig_z = (z >= -80.0f) ? (1.0f / (1.0f + exp(-z))) : 0.0f;
            out_head[tid] = (y_reg * inv_rms * wn) * (z * sig_z);
        }
    } else {
        for (uint v = tid; v < p.val_dim; v += tg_size) {
            const float wn = read_dense_scalar(ssm_norm_w, p.ssm_norm_byte_offset, v, p.ssm_norm_type);
            const float z = gate_head[v];
            const float sig_z = (z >= -80.0f) ? (1.0f / (1.0f + exp(-z))) : 0.0f;
            out_head[v] = (tg_y[v] * inv_rms * wn) * (z * sig_z);
        }
    }
}

// High-occupancy Bonsai-27B GDN fast path (key_dim == 128, val_dim == 128):
// 512 threads/TG (4 K-stripes x 128 V-threads = 16 simdgroups/head, low register count,
// 3.25 KiB SRAM). Each stripe covers 32 contiguous k-rows (16 KiB/stripe, L1-resident
// between Pass 1 and Pass 2) with coalesced 128-wide v-reads/writes.
kernel void gdn_recurrent_step_128x128_f32(
    device const float* qkv_buf         [[buffer(0)]],
    device const float* gate_buf        [[buffer(1)]],
    device const float* alpha_buf       [[buffer(2)]],
    device const float* beta_buf        [[buffer(3)]],
    device const uchar* ssm_a_w         [[buffer(4)]],
    device const uchar* ssm_dt_bias_w   [[buffer(5)]],
    device const uchar* ssm_norm_w      [[buffer(6)]],
    device float* state_buf             [[buffer(7)]],
    device float* out_buf               [[buffer(8)]],
    constant GdnRecurrentParams& p      [[buffer(9)]],
    threadgroup float* tg_mem           [[threadgroup(0)]],
    uint vh      [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]]
) {
    if (vh >= p.num_v_heads) return;

    const uint kh = vh % p.num_k_heads;
    const uint v  = tid & 127u;
    const uint ks = tid >> 7;        // 0..3
    const uint k_start = ks * 32u;

    threadgroup float* tg_q   = tg_mem;             // [128]
    threadgroup float* tg_k   = tg_mem + 128u;      // [128]
    threadgroup float* tg_red = tg_mem + 256u;      // [4 * 128]
    threadgroup float* tg_sg  = tg_mem + 768u;      // [64]

    device const float* q_head = qkv_buf + ulong(kh) * 128ul;
    device const float* k_head = qkv_buf + ulong(p.num_k_heads + kh) * 128ul;
    device const float* v_head = qkv_buf + ulong(2u * p.num_k_heads + vh) * 128ul;
    device const float* gate_head = gate_buf + ulong(vh) * 128ul;
    device float* s_head = state_buf + ulong(vh) * 16384ul;

    // 1. L2-normalize Q[kh] and K[kh] using simdgroups 0..3 (tid < 128).
    if (tid < 128u) {
        float qv = q_head[v];
        float kv = k_head[v];
        tg_q[v] = qv;
        tg_k[v] = kv;
        float qs = simd_sum(qv * qv);
        float ks_sq = simd_sum(kv * kv);
        if (lane == 0u) {
            tg_sg[sg_id] = qs;
            tg_sg[4u + sg_id] = ks_sq;
        }
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid == 0u) {
        float qs = (tg_sg[0] + tg_sg[1]) + (tg_sg[2] + tg_sg[3]);
        float ks_sq = (tg_sg[4] + tg_sg[5]) + (tg_sg[6] + tg_sg[7]);
        tg_sg[0] = 1.0f / max(sqrt(qs), p.rms_eps);
        tg_sg[1] = 1.0f / max(sqrt(ks_sq), p.rms_eps);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid < 128u) {
        tg_q[v] *= tg_sg[0];
        tg_k[v] *= tg_sg[1];
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 2. Per-head decay g and delta learning rate beta.
    const float b_raw = beta_buf[vh];
    const float beta_val = (b_raw >= -80.0f) ? (1.0f / (1.0f + exp(-b_raw))) : 0.0f;
    const float dt_bias = read_dense_scalar(ssm_dt_bias_w, p.ssm_dt_bias_byte_offset, vh, p.ssm_dt_bias_type);
    const float a_w = read_dense_scalar(ssm_a_w, p.ssm_a_byte_offset, vh, p.ssm_a_type);
    const float a_in = alpha_buf[vh] + dt_bias;
    const float sp = (a_in > 20.0f) ? a_in : ((a_in < -80.0f) ? 0.0f : log(1.0f + exp(a_in)));
    const float g_val = exp(a_w * sp);

    // 3. Pass 1: 4-way unrolled coalesced dot(S[k_start..k_start+32, v], k) (L1-resident!).
    float sk_part = 0.0f;
    for (uint k = k_start; k < k_start + 32u; k += 4u) {
        uint idx = k * 128u + v;
        sk_part = fma(s_head[idx],        tg_k[k],      sk_part);
        sk_part = fma(s_head[idx + 128u], tg_k[k + 1u], sk_part);
        sk_part = fma(s_head[idx + 256u], tg_k[k + 2u], sk_part);
        sk_part = fma(s_head[idx + 384u], tg_k[k + 3u], sk_part);
    }
    tg_red[ks * 128u + v] = sk_part;
    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 4. Pass 2: reduce sk across 4 K-stripes, fuse state update + query readout.
    const float sk_total = (tg_red[v] + tg_red[128u + v]) + (tg_red[256u + v] + tg_red[384u + v]);
    const float delta_v = (v_head[v] - sk_total * g_val) * beta_val;

    float y_part = 0.0f;
    for (uint k = k_start; k < k_start + 32u; k += 4u) {
        uint idx0 = k * 128u + v;
        uint idx1 = idx0 + 128u;
        uint idx2 = idx0 + 256u;
        uint idx3 = idx0 + 384u;
        float u0 = fma(s_head[idx0], g_val, delta_v * tg_k[k]);
        float u1 = fma(s_head[idx1], g_val, delta_v * tg_k[k + 1u]);
        float u2 = fma(s_head[idx2], g_val, delta_v * tg_k[k + 2u]);
        float u3 = fma(s_head[idx3], g_val, delta_v * tg_k[k + 3u]);
        s_head[idx0] = u0;
        s_head[idx1] = u1;
        s_head[idx2] = u2;
        s_head[idx3] = u3;
        y_part = fma(u0, tg_q[k],      y_part);
        y_part = fma(u1, tg_q[k + 1u], y_part);
        y_part = fma(u2, tg_q[k + 2u], y_part);
        y_part = fma(u3, tg_q[k + 3u], y_part);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    tg_red[ks * 128u + v] = y_part;
    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 5. Reduce y across 4 K-stripes + per-head RMSNorm + silu(gate) + optional gdn_v_grouped permute.
    float y_v = 0.0f;
    if (tid < 128u) {
        const float y_total = (tg_red[v] + tg_red[128u + v]) + (tg_red[256u + v] + tg_red[384u + v]);
        y_v = y_total * 0.08838834764831845f; // 1.0f / sqrt(128.0f)
        const float y_sq = simd_sum(y_v * y_v);
        if (lane == 0u) tg_sg[sg_id] = y_sq;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid == 0u) {
        const float total = (tg_sg[0] + tg_sg[1]) + (tg_sg[2] + tg_sg[3]);
        tg_sg[0] = rsqrt(total * 0.0078125f + p.rms_eps); // total / 128.0f
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    if (tid < 128u) {
        const float inv_rms = tg_sg[0];
        const uint ratio = p.num_v_heads / p.num_k_heads;
        const uint dst_head = (p.gdn_v_grouped != 0u) ? (kh * ratio + (vh / p.num_k_heads)) : vh;
        const float wn = read_dense_scalar(ssm_norm_w, p.ssm_norm_byte_offset, v, p.ssm_norm_type);
        const float z = gate_head[v];
        const float sig_z = (z >= -80.0f) ? (1.0f / (1.0f + exp(-z))) : 0.0f;
        out_buf[ulong(dst_head) * 128ul + ulong(v)] = (y_v * inv_rms * wn) * (z * sig_z);
    }
}

// ============================================================================
// 8. Bonsai-27B On-GPU Full Attention (Q/K Norm + Partial NeoX RoPE + F16 KV)
// ============================================================================

kernel void bonsai_qkv_prep_kv_write_f32(
    device float* q_full              [[buffer(0)]],
    device const float* k_buf         [[buffer(1)]],
    device const float* v_buf         [[buffer(2)]],
    device const uchar* q_norm_w      [[buffer(3)]],
    device const uchar* k_norm_w      [[buffer(4)]],
    device half* k_cache              [[buffer(5)]],
    device half* v_cache              [[buffer(6)]],
    constant BonsaiQkvPrepParams& p   [[buffer(7)]],
    threadgroup float* tg_mem         [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    const uint half_rope = p.rope_dim >> 1;
    threadgroup float* tg_vec = tg_mem;
    threadgroup float* tg_sg  = tg_mem + p.head_dim;

    if (tg_id < p.n_head) {
        // Query head: de-interleave Q_h from [Q_h, q_gate_h], RMSNorm, partial RoPE,
        // write back to Q_h slot while leaving q_gate_h intact.
        device float* q_h = q_full + ulong(tg_id) * ulong(p.head_dim) * 2ul;
        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float v = q_h[d];
            tg_vec[d] = v;
            local_sq = fma(v, v, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(q_norm_w, p.q_norm_byte_offset, d, p.q_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float out_val;
            if (d < half_rope) {
                float angle = (d == 0u)
                    ? float(p.pos)
                    : (float(p.pos) * exp(float(d) * p.neg_2_ln_base_over_rope_dim));
                float c;
                float sn = sincos(angle, c);
                out_val = tg_vec[d] * c - tg_vec[d + half_rope] * sn;
            } else if (d < p.rope_dim) {
                uint j = d - half_rope;
                float angle = (j == 0u)
                    ? float(p.pos)
                    : (float(p.pos) * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
                float c;
                float sn = sincos(angle, c);
                out_val = tg_vec[j] * sn + tg_vec[d] * c;
            } else {
                out_val = tg_vec[d];
            }
            q_h[d] = out_val;
        }
    } else {
        // KV head: RMSNorm + partial RoPE on K, then store K and V into F16 KV cache.
        const uint kh = tg_id - p.n_head;
        if (kh >= p.n_kv_heads) return;
        device const float* k_h = k_buf + ulong(kh) * ulong(p.head_dim);
        device const float* v_h = v_buf + ulong(kh) * ulong(p.head_dim);
        const ulong cache_off = (ulong(p.pos) * ulong(p.n_kv_heads) + ulong(kh)) * ulong(p.head_dim);
        device half* kc = k_cache + cache_off;
        device half* vc = v_cache + cache_off;

        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float kv = k_h[d];
            tg_vec[d] = kv;
            local_sq = fma(kv, kv, local_sq);
            vc[d] = half(v_h[d]);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(k_norm_w, p.k_norm_byte_offset, d, p.k_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float out_val;
            if (d < half_rope) {
                float angle = (d == 0u)
                    ? float(p.pos)
                    : (float(p.pos) * exp(float(d) * p.neg_2_ln_base_over_rope_dim));
                float c;
                float sn = sincos(angle, c);
                out_val = tg_vec[d] * c - tg_vec[d + half_rope] * sn;
            } else if (d < p.rope_dim) {
                uint j = d - half_rope;
                float angle = (j == 0u)
                    ? float(p.pos)
                    : (float(p.pos) * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
                float c;
                float sn = sincos(angle, c);
                out_val = tg_vec[j] * sn + tg_vec[d] * c;
            } else {
                out_val = tg_vec[d];
            }
            kc[d] = half(out_val);
        }
    }
}

kernel void bonsai_full_attn_decode_f32(
    device const float* q_full              [[buffer(0)]],
    device const half* k_cache              [[buffer(1)]],
    device const half* v_cache              [[buffer(2)]],
    device float* attn_out                  [[buffer(3)]],
    constant BonsaiFullAttnDecodeParams& p  [[buffer(4)]],
    threadgroup float* tg_mem               [[threadgroup(0)]],
    uint h     [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (h >= p.n_head) return;
    const uint gqa_group = p.n_head / p.n_kv_heads;
    const uint kv_h = h / gqa_group;
    device const float* q_h = q_full + ulong(h) * ulong(p.head_dim) * 2ul;
    device const float* gate_h = q_h + p.head_dim;

    threadgroup float* tg_o = tg_mem;
    threadgroup float* tg_m = tg_mem + 8u * p.head_dim;
    threadgroup float* tg_l = tg_m + 8u;

    float m_sg = -INFINITY;
    float l_sg = 0.0f;

    if (p.head_dim == 256u) {
        // Fast register-resident Bonsai-27B path (head_dim == 256 -> 8 floats/lane).
        const float q0 = q_h[lane];
        const float q1 = q_h[lane + 32u];
        const float q2 = q_h[lane + 64u];
        const float q3 = q_h[lane + 96u];
        const float q4 = q_h[lane + 128u];
        const float q5 = q_h[lane + 160u];
        const float q6 = q_h[lane + 192u];
        const float q7 = q_h[lane + 224u];

        float o0 = 0.0f, o1 = 0.0f, o2 = 0.0f, o3 = 0.0f;
        float o4 = 0.0f, o5 = 0.0f, o6 = 0.0f, o7 = 0.0f;

        for (uint t = sg_id; t <= p.pos; t += 8u) {
            const ulong kv_off = (ulong(t) * ulong(p.n_kv_heads) + ulong(kv_h)) * 256ul;
            device const half* kt = k_cache + kv_off;
            float dot_p = q0 * float(kt[lane]);
            dot_p = fma(q1, float(kt[lane + 32u]),  dot_p);
            dot_p = fma(q2, float(kt[lane + 64u]),  dot_p);
            dot_p = fma(q3, float(kt[lane + 96u]),  dot_p);
            dot_p = fma(q4, float(kt[lane + 128u]), dot_p);
            dot_p = fma(q5, float(kt[lane + 160u]), dot_p);
            dot_p = fma(q6, float(kt[lane + 192u]), dot_p);
            dot_p = fma(q7, float(kt[lane + 224u]), dot_p);
            const float score = simd_sum(dot_p) * p.attn_scale;

            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const half* vt = v_cache + kv_off;
            o0 = fma(o0, alpha, w * float(vt[lane]));
            o1 = fma(o1, alpha, w * float(vt[lane + 32u]));
            o2 = fma(o2, alpha, w * float(vt[lane + 64u]));
            o3 = fma(o3, alpha, w * float(vt[lane + 96u]));
            o4 = fma(o4, alpha, w * float(vt[lane + 128u]));
            o5 = fma(o5, alpha, w * float(vt[lane + 160u]));
            o6 = fma(o6, alpha, w * float(vt[lane + 192u]));
            o7 = fma(o7, alpha, w * float(vt[lane + 224u]));
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * 256u;
        dst_o[lane]        = o0 * w_sg;
        dst_o[lane + 32u]  = o1 * w_sg;
        dst_o[lane + 64u]  = o2 * w_sg;
        dst_o[lane + 96u]  = o3 * w_sg;
        dst_o[lane + 128u] = o4 * w_sg;
        dst_o[lane + 160u] = o5 * w_sg;
        dst_o[lane + 192u] = o6 * w_sg;
        dst_o[lane + 224u] = o7 * w_sg;
    } else {
        // General FlashDecoding path for any even head_dim <= 512.
        const uint n_chunks = (p.head_dim + 31u) >> 5;
        float q_reg[16];
        float o_reg[16];
        for (uint k = 0u; k < n_chunks; ++k) {
            uint d = k * 32u + lane;
            q_reg[k] = (d < p.head_dim) ? q_h[d] : 0.0f;
            o_reg[k] = 0.0f;
        }

        for (uint t = sg_id; t <= p.pos; t += 8u) {
            const ulong kv_off = (ulong(t) * ulong(p.n_kv_heads) + ulong(kv_h)) * ulong(p.head_dim);
            device const half* kt = k_cache + kv_off;
            float dot_p = 0.0f;
            for (uint k = 0u; k < n_chunks; ++k) {
                uint d = k * 32u + lane;
                if (d < p.head_dim) {
                    dot_p = fma(q_reg[k], float(kt[d]), dot_p);
                }
            }
            const float score = simd_sum(dot_p) * p.attn_scale;

            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const half* vt = v_cache + kv_off;
            for (uint k = 0u; k < n_chunks; ++k) {
                uint d = k * 32u + lane;
                float vv = (d < p.head_dim) ? float(vt[d]) : 0.0f;
                o_reg[k] = fma(o_reg[k], alpha, w * vv);
            }
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * p.head_dim;
        for (uint k = 0u; k < n_chunks; ++k) {
            uint d = k * 32u + lane;
            if (d < p.head_dim) {
                dst_o[d] = o_reg[k] * w_sg;
            }
        }
    }

    threadgroup_barrier(mem_flags::mem_threadgroup);

    float l_global = 0.0f;
    for (uint s = 0u; s < 8u; ++s) l_global += tg_l[s];
    const float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    device float* out_h = attn_out + ulong(h) * ulong(p.head_dim);
    for (uint d = tid; d < p.head_dim; d += 256u) {
        float acc = 0.0f;
        for (uint s = 0u; s < 8u; ++s) {
            acc += tg_o[s * p.head_dim + d];
        }
        const float g = gate_h[d];
        const float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
        out_h[d] = (acc * inv_l) * sig;
    }
}

// ============================================================================
// 8b. Generalized FlashAttention-2 (F16 & True 4-Bit RotatedQ4_0) + Gemma 3 QKV
// ============================================================================

inline void tg_fwht_normalized_inplace(
    threadgroup float* buf,
    uint padded_dim,
    uint rot_block_size,
    uint tid,
    uint tg_size
) {
    const uint half_total = padded_dim >> 1;
    const uint half_blk = rot_block_size >> 1;
    for (uint h = 1u; h < rot_block_size; h <<= 1) {
        for (uint pair = tid; pair < half_total; pair += tg_size) {
            const uint local_pair = pair & (half_blk - 1u);
            const uint blk_base = (pair - local_pair) << 1;
            const uint j = local_pair & (h - 1u);
            const uint idx0 = blk_base + (((local_pair ^ j) << 1) + j);
            const uint idx1 = idx0 + h;
            const float u = buf[idx0];
            const float v = buf[idx1];
            buf[idx0] = u + v;
            buf[idx1] = u - v;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    const float scale = rsqrt(float(rot_block_size));
    for (uint i = tid; i < padded_dim; i += tg_size) {
        buf[i] *= scale;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
}

inline void simd_quantize_q4_0_block(
    threadgroup const float* src32,
    device uchar* dst18,
    uint lane
) {
    const float raw_v = src32[lane];
    const float v = isfinite(raw_v) ? raw_v : 0.0f;
    const float av = fabs(v);
    const float max_av = simd_max(av);
    const uint match_lane = (av == max_av) ? lane : 32u;
    uint winner = simd_min(match_lane);
    if (winner >= 32u) winner = 0u;
    const float max_signed = simd_broadcast(v, ushort(winner));
    const float d = (max_av > 0.0f) ? (max_signed * (-0.125f)) : 0.0f;
    const float inv_d = (d != 0.0f) ? (1.0f / d) : 0.0f;

    if (lane == 0u) {
        const ushort d_bits = as_type<ushort>(half(d));
        dst18[0] = uchar(d_bits & 0xFFu);
        dst18[1] = uchar(d_bits >> 8);
    }
    if (lane < 16u) {
        const float raw0 = src32[lane];
        const float raw1 = src32[lane + 16u];
        const float v0 = isfinite(raw0) ? raw0 : 0.0f;
        const float v1 = isfinite(raw1) ? raw1 : 0.0f;
        const int q0 = clamp(int(floor(v0 * inv_d + 8.5f)), 0, 15);
        const int q1 = clamp(int(floor(v1 * inv_d + 8.5f)), 0, 15);
        dst18[2u + lane] = uchar(q0 | (q1 << 4));
    }
}

constant float LLOYD_MAX_Q2_CENTROIDS_MSL[4] = {
    -1.5104176f, -0.45278004f, 0.45278004f, 1.5104176f
};

inline uint q2_lloyd_code_msl(float x, float t_lo, float t_hi) {
    return (x < t_lo) ? 0u : ((x < 0.0f) ? 1u : ((x < t_hi) ? 2u : 3u));
}

inline void simd_quantize_q2_0_lloyd_block(
    threadgroup const float* src64,
    device uchar* dst18,
    uint lane
) {
    const float a_raw = src64[lane];
    const float b_raw = src64[lane + 32u];
    const float a = isfinite(a_raw) ? a_raw : 0.0f;
    const float b = isfinite(b_raw) ? b_raw : 0.0f;
    const float sum_sq = simd_sum(fma(a, a, b * b));
    const float sigma = sqrt(sum_sq * (1.0f / 64.0f));
    const ushort d_bits = (isfinite(sigma) && sigma > 0.0f) ? as_type<ushort>(half(sigma)) : 0u;
    const float d = float(as_type<half>(d_bits));

    if (lane == 0u) {
        dst18[0] = uchar(d_bits & 0xFFu);
        dst18[1] = uchar(d_bits >> 8);
    }
    if (lane < 16u) {
        if (!isfinite(d) || d <= 0.0f) {
            dst18[2u + lane] = 0u;
        } else {
            const float t_hi = d * 0.9815988f;
            const float t_lo = -t_hi;
            const uint c0 = q2_lloyd_code_msl(src64[lane], t_lo, t_hi);
            const uint c1 = q2_lloyd_code_msl(src64[lane + 16u], t_lo, t_hi);
            const uint c2 = q2_lloyd_code_msl(src64[lane + 32u], t_lo, t_hi);
            const uint c3 = q2_lloyd_code_msl(src64[lane + 48u], t_lo, t_hi);
            dst18[2u + lane] = uchar(c0 | (c1 << 2) | (c2 << 4) | (c3 << 6));
        }
    }
}

inline float dequant_q2_0_lloyd_lane(device const uchar* blk18, uint half_idx, uint lane) {
    const float d = read_f16(blk18);
    const uint j = lane & 15u;
    const uint plane = (half_idx << 1) | (lane >> 4);
    const uint code = (uint(blk18[2u + j]) >> (plane << 1)) & 0x03u;
    return d * LLOYD_MAX_Q2_CENTROIDS_MSL[code];
}

inline ulong compressed_k_head_bytes(uint padded_head_dim, uint kv_mode) {
    if (kv_mode == 2u) {
        return ulong(padded_head_dim >> 6) * 18ul;
    } else if (kv_mode == 3u) {
        return ulong(padded_head_dim >> 6) * 42ul;
    } else {
        return ulong(padded_head_dim >> 5) * 18ul;
    }
}

inline ulong compressed_v_head_bytes(uint padded_head_dim, uint kv_mode) {
    if (kv_mode == 1u || kv_mode == 2u) {
        return ulong(padded_head_dim >> 6) * 18ul;
    } else if (kv_mode == 3u) {
        return ulong(padded_head_dim >> 6) * 42ul;
    } else {
        return ulong(padded_head_dim >> 5) * 18ul;
    }
}

inline void tg_extract_gsq_salient_inplace(
    threadgroup float* tg_vec,
    device uchar* trailer_dst,
    uint n_groups,
    uint tid,
    uint tg_size
) {
    for (uint g = tid; g < n_groups; g += tg_size) {
        threadgroup float* grp = tg_vec + g * 64u;
        uint idx0 = 0u;
        float max0 = -1.0f;
        for (uint i = 0u; i < 64u; ++i) {
            const float raw = grp[i];
            const float av = isfinite(raw) ? fabs(raw) : 0.0f;
            if (av > max0) {
                max0 = av;
                idx0 = i;
            }
        }
        uint idx1 = (idx0 == 0u) ? 1u : 0u;
        float max1 = -1.0f;
        for (uint i = 0u; i < 64u; ++i) {
            if (i == idx0) continue;
            const float raw = grp[i];
            const float av = isfinite(raw) ? fabs(raw) : 0.0f;
            if (av > max1) {
                max1 = av;
                idx1 = i;
            }
        }
        const float raw0 = grp[idx0];
        const float raw1 = grp[idx1];
        const ushort s0_bits = isfinite(raw0) ? as_type<ushort>(half(raw0)) : 0u;
        const ushort s1_bits = isfinite(raw1) ? as_type<ushort>(half(raw1)) : 0u;
        grp[idx0] -= float(as_type<half>(s0_bits));
        grp[idx1] -= float(as_type<half>(s1_bits));

        device uchar* tr = trailer_dst + ulong(g) * 6ul;
        tr[0] = uchar(idx0);
        tr[1] = uchar(idx1);
        tr[2] = uchar(s0_bits & 0xFFu);
        tr[3] = uchar(s0_bits >> 8);
        tr[4] = uchar(s1_bits & 0xFFu);
        tr[5] = uchar(s1_bits >> 8);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
}

inline void encode_compressed_head_from_tg(
    threadgroup float* tg_vec,
    device uchar* dst,
    uint padded_head_dim,
    uint rot_block_size,
    uint kv_mode,
    bool is_key,
    uint tid,
    uint lane,
    uint sg_id,
    uint tg_size,
    uint n_sg
) {
    if (kv_mode == 3u) {
        const uint n_groups = padded_head_dim >> 6;
        const uint n_q4_blocks = n_groups << 1;
        const ulong bulk_bytes = ulong(n_q4_blocks) * 18ul;
        tg_extract_gsq_salient_inplace(tg_vec, dst + bulk_bytes, n_groups, tid, tg_size);
        tg_fwht_normalized_inplace(tg_vec, padded_head_dim, rot_block_size, tid, tg_size);
        for (uint b = sg_id; b < n_q4_blocks; b += n_sg) {
            simd_quantize_q4_0_block(tg_vec + b * 32u, dst + ulong(b) * 18ul, lane);
        }
    } else {
        tg_fwht_normalized_inplace(tg_vec, padded_head_dim, rot_block_size, tid, tg_size);
        const bool use_q2 = (kv_mode == 2u) || (kv_mode == 1u && !is_key);
        if (use_q2) {
            const uint n_q2_blocks = padded_head_dim >> 6;
            for (uint b = sg_id; b < n_q2_blocks; b += n_sg) {
                simd_quantize_q2_0_lloyd_block(tg_vec + b * 64u, dst + ulong(b) * 18ul, lane);
            }
        } else {
            const uint n_q4_blocks = padded_head_dim >> 5;
            for (uint b = sg_id; b < n_q4_blocks; b += n_sg) {
                simd_quantize_q4_0_block(tg_vec + b * 32u, dst + ulong(b) * 18ul, lane);
            }
        }
    }
}

kernel void kv_write_q4_rot(
    device const float* k_cur      [[buffer(0)]],
    device const float* v_cur      [[buffer(1)]],
    device uchar* k_cache_q4       [[buffer(2)]],
    device uchar* v_cache_q4       [[buffer(3)]],
    constant KvWriteQ4RotParams& p [[buffer(4)]],
    threadgroup float* tg_vec      [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    if (tg_id >= 2u * p.n_head_kv) return;
    const bool is_key = (tg_id < p.n_head_kv);
    const uint kh = is_key ? tg_id : (tg_id - p.n_head_kv);
    const uint slot = p.pos % p.kv_capacity;
    const ulong head_bytes = is_key
        ? compressed_k_head_bytes(p.padded_head_dim, p.kv_mode)
        : compressed_v_head_bytes(p.padded_head_dim, p.kv_mode);
    const ulong dst_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * head_bytes;

    device const float* src = (is_key ? k_cur : v_cur) + ulong(kh) * ulong(p.head_dim);
    device uchar* dst = (is_key ? k_cache_q4 : v_cache_q4) + dst_off;

    for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
        tg_vec[d] = (d < p.head_dim) ? src[d] : 0.0f;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    encode_compressed_head_from_tg(
        tg_vec,
        dst,
        p.padded_head_dim,
        p.rot_block_size,
        p.kv_mode,
        is_key,
        tid,
        lane,
        sg_id,
        tg_size,
        n_sg
    );
}

kernel void bonsai_qkv_prep_kv_write_q4_rot_f32(
    device float* q_full           [[buffer(0)]],
    device const float* k_buf      [[buffer(1)]],
    device const float* v_buf      [[buffer(2)]],
    device const uchar* q_norm_w   [[buffer(3)]],
    device const uchar* k_norm_w   [[buffer(4)]],
    device uchar* k_cache_q4       [[buffer(5)]],
    device uchar* v_cache_q4       [[buffer(6)]],
    constant QkvPrepExtParams& p   [[buffer(7)]],
    threadgroup float* tg_mem      [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    const uint half_rope = p.rope_dim >> 1;
    const ulong k_head_bytes = compressed_k_head_bytes(p.padded_head_dim, p.kv_mode);
    const ulong v_head_bytes = compressed_v_head_bytes(p.padded_head_dim, p.kv_mode);
    threadgroup float* tg_vec = tg_mem;
    threadgroup float* tg_sg  = tg_mem + p.padded_head_dim;

    if (tg_id < p.n_head) {
        device float* q_h = q_full + ulong(tg_id) * ulong(p.head_dim) * 2ul;
        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float v = q_h[d];
            tg_vec[d] = v;
            local_sq = fma(v, v, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(q_norm_w, p.q_norm_byte_offset, d, p.q_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = (j == 0u)
                ? p.pos_scaled
                : (p.pos_scaled * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            q_h[d] = tg_vec[d];
        }
    } else if (tg_id < p.n_head + p.n_head_kv) {
        const uint kh = tg_id - p.n_head;
        const uint slot = p.pos % p.kv_capacity;
        device const float* k_h = k_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* kc = k_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * k_head_bytes;

        float local_sq = 0.0f;
        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            float kv = (d < p.head_dim) ? k_h[d] : 0.0f;
            tg_vec[d] = kv;
            local_sq = fma(kv, kv, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(k_norm_w, p.k_norm_byte_offset, d, p.k_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = (j == 0u)
                ? p.pos_scaled
                : (p.pos_scaled * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        encode_compressed_head_from_tg(
            tg_vec, kc, p.padded_head_dim, p.rot_block_size, p.kv_mode, true,
            tid, lane, sg_id, tg_size, n_sg
        );
    } else {
        const uint kh = tg_id - p.n_head - p.n_head_kv;
        if (kh >= p.n_head_kv) return;
        const uint slot = p.pos % p.kv_capacity;
        device const float* v_h = v_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* vc = v_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * v_head_bytes;

        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            tg_vec[d] = (d < p.head_dim) ? v_h[d] : 0.0f;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        encode_compressed_head_from_tg(
            tg_vec, vc, p.padded_head_dim, p.rot_block_size, p.kv_mode, false,
            tid, lane, sg_id, tg_size, n_sg
        );
    }
}


kernel void gemma3_qkv_prep_kv_write_f16(
    device float* q_buf          [[buffer(0)]],
    device const float* k_buf    [[buffer(1)]],
    device const float* v_buf    [[buffer(2)]],
    device const uchar* q_norm_w [[buffer(3)]],
    device const uchar* k_norm_w [[buffer(4)]],
    device half* k_cache         [[buffer(5)]],
    device half* v_cache         [[buffer(6)]],
    constant QkvPrepExtParams& p [[buffer(7)]],
    threadgroup float* tg_mem    [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    const uint half_rope = p.rope_dim >> 1;
    threadgroup float* tg_vec = tg_mem;
    threadgroup float* tg_sg  = tg_mem + p.head_dim;

    if (tg_id < p.n_head) {
        device float* q_h = q_buf + ulong(tg_id) * ulong(p.head_dim);
        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float v = q_h[d];
            tg_vec[d] = v;
            local_sq = fma(v, v, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = p.norm_weight_offset + read_dense_scalar(q_norm_w, p.q_norm_byte_offset, d, p.q_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = (j == 0u)
                ? p.pos_scaled
                : (p.pos_scaled * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            q_h[d] = tg_vec[d];
        }
    } else {
        const uint kh = tg_id - p.n_head;
        if (kh >= p.n_head_kv) return;
        const uint slot = p.pos % p.kv_capacity;
        device const float* k_h = k_buf + ulong(kh) * ulong(p.head_dim);
        device const float* v_h = v_buf + ulong(kh) * ulong(p.head_dim);
        const ulong cache_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * ulong(p.head_dim);
        device half* kc = k_cache + cache_off;
        device half* vc = v_cache + cache_off;

        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float kv = k_h[d];
            tg_vec[d] = kv;
            local_sq = fma(kv, kv, local_sq);
            vc[d] = half(v_h[d]);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = p.norm_weight_offset + read_dense_scalar(k_norm_w, p.k_norm_byte_offset, d, p.k_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = (j == 0u)
                ? p.pos_scaled
                : (p.pos_scaled * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            kc[d] = half(tg_vec[d]);
        }
    }
}

kernel void gemma3_qkv_prep_kv_write_q4_rot(
    device float* q_buf          [[buffer(0)]],
    device const float* k_buf    [[buffer(1)]],
    device const float* v_buf    [[buffer(2)]],
    device const uchar* q_norm_w [[buffer(3)]],
    device const uchar* k_norm_w [[buffer(4)]],
    device uchar* k_cache_q4     [[buffer(5)]],
    device uchar* v_cache_q4     [[buffer(6)]],
    constant QkvPrepExtParams& p [[buffer(7)]],
    threadgroup float* tg_mem    [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    const uint half_rope = p.rope_dim >> 1;
    const ulong k_head_bytes = compressed_k_head_bytes(p.padded_head_dim, p.kv_mode);
    const ulong v_head_bytes = compressed_v_head_bytes(p.padded_head_dim, p.kv_mode);
    threadgroup float* tg_vec = tg_mem;
    threadgroup float* tg_sg  = tg_mem + p.padded_head_dim;

    if (tg_id < p.n_head) {
        device float* q_h = q_buf + ulong(tg_id) * ulong(p.head_dim);
        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float v = q_h[d];
            tg_vec[d] = v;
            local_sq = fma(v, v, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = p.norm_weight_offset + read_dense_scalar(q_norm_w, p.q_norm_byte_offset, d, p.q_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = (j == 0u)
                ? p.pos_scaled
                : (p.pos_scaled * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            q_h[d] = tg_vec[d];
        }
    } else if (tg_id < p.n_head + p.n_head_kv) {
        const uint kh = tg_id - p.n_head;
        const uint slot = p.pos % p.kv_capacity;
        device const float* k_h = k_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* kc = k_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * k_head_bytes;

        float local_sq = 0.0f;
        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            float kv = (d < p.head_dim) ? k_h[d] : 0.0f;
            tg_vec[d] = kv;
            local_sq = fma(kv, kv, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = p.norm_weight_offset + read_dense_scalar(k_norm_w, p.k_norm_byte_offset, d, p.k_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = (j == 0u)
                ? p.pos_scaled
                : (p.pos_scaled * exp(float(j) * p.neg_2_ln_base_over_rope_dim));
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        encode_compressed_head_from_tg(
            tg_vec, kc, p.padded_head_dim, p.rot_block_size, p.kv_mode, true,
            tid, lane, sg_id, tg_size, n_sg
        );
    } else {
        const uint kh = tg_id - p.n_head - p.n_head_kv;
        if (kh >= p.n_head_kv) return;
        const uint slot = p.pos % p.kv_capacity;
        device const float* v_h = v_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* vc = v_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * v_head_bytes;

        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            tg_vec[d] = (d < p.head_dim) ? v_h[d] : 0.0f;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        encode_compressed_head_from_tg(
            tg_vec, vc, p.padded_head_dim, p.rot_block_size, p.kv_mode, false,
            tid, lane, sg_id, tg_size, n_sg
        );
    }
}


// ============================================================================
// 8b. LFM3 Hybrid Kernels (ShortConv, Partial/Factor RoPE QKV Prep, Head Gate)
// ============================================================================

kernel void lfm3_shortconv_step_f32(
    device const float* bcx         [[buffer(0)]],
    device float* out               [[buffer(1)]],
    device float* conv_state        [[buffer(2)]],
    device const uchar* conv_w      [[buffer(3)]],
    constant Lfm3ShortConvParams& p [[buffer(4)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.n_embd) return;
    const uint l_cache = p.l_cache;
    const uint d_conv = l_cache - 1u;
    const ulong n_embd = ulong(p.n_embd);
    const uint w_base = gid * l_cache;
    uint cur = p.conv_cursor;

    for (uint t = 0u; t < p.batch_size; ++t) {
        const ulong bcx_base = ulong(t) * 3ul * n_embd + ulong(gid);
        const float b_val = bcx[bcx_base];
        const float c_val = bcx[bcx_base + n_embd];
        const float x_val = bcx[bcx_base + 2ul * n_embd];
        const float bx = b_val * x_val;

        float acc = bx * read_dense_scalar(conv_w, p.weight_byte_offset, w_base + d_conv, p.weight_type);
        for (uint j = 0u; j < d_conv; ++j) {
            const uint slot = (cur + j) % d_conv;
            const float h_val = conv_state[ulong(slot) * n_embd + ulong(gid)];
            const float w_val = read_dense_scalar(conv_w, p.weight_byte_offset, w_base + j, p.weight_type);
            acc = fma(h_val, w_val, acc);
        }
        conv_state[ulong(cur) * n_embd + ulong(gid)] = bx;
        cur = (cur + 1u) % d_conv;

        out[ulong(t) * n_embd + ulong(gid)] = c_val * acc;
    }
}

kernel void lfm3_qkv_prep_kv_write_f16(
    device float* q_buf          [[buffer(0)]],
    device const float* k_buf    [[buffer(1)]],
    device const float* v_buf    [[buffer(2)]],
    device const uchar* q_norm_w [[buffer(3)]],
    device const uchar* k_norm_w [[buffer(4)]],
    device half* k_cache         [[buffer(5)]],
    device half* v_cache         [[buffer(6)]],
    device const float* inv_freq [[buffer(7)]],
    constant Lfm3QkvPrepParams& p [[buffer(8)]],
    threadgroup float* tg_mem    [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    const uint half_rope = p.rope_dim >> 1;
    const float pos_f = float(p.pos);
    threadgroup float* tg_vec = tg_mem;
    threadgroup float* tg_sg  = tg_mem + p.head_dim;

    if (tg_id < p.n_head) {
        device float* q_h = q_buf + ulong(tg_id) * ulong(p.head_dim);
        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float v = q_h[d];
            tg_vec[d] = v;
            local_sq = fma(v, v, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(q_norm_w, p.q_norm_byte_offset, d, p.q_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = pos_f * inv_freq[j];
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            q_h[d] = tg_vec[d];
        }
    } else {
        const uint kh = tg_id - p.n_head;
        if (kh >= p.n_head_kv) return;
        const uint slot = p.pos % p.kv_capacity;
        device const float* k_h = k_buf + ulong(kh) * ulong(p.head_dim);
        device const float* v_h = v_buf + ulong(kh) * ulong(p.head_dim);
        const ulong cache_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * ulong(p.head_dim);
        device half* kc = k_cache + cache_off;
        device half* vc = v_cache + cache_off;

        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float kv = k_h[d];
            tg_vec[d] = kv;
            local_sq = fma(kv, kv, local_sq);
            vc[d] = half(v_h[d]);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(k_norm_w, p.k_norm_byte_offset, d, p.k_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = pos_f * inv_freq[j];
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            kc[d] = half(tg_vec[d]);
        }
    }
}

kernel void lfm3_qkv_prep_kv_write_q4_rot(
    device float* q_buf          [[buffer(0)]],
    device const float* k_buf    [[buffer(1)]],
    device const float* v_buf    [[buffer(2)]],
    device const uchar* q_norm_w [[buffer(3)]],
    device const uchar* k_norm_w [[buffer(4)]],
    device uchar* k_cache_q4     [[buffer(5)]],
    device uchar* v_cache_q4     [[buffer(6)]],
    device const float* inv_freq [[buffer(7)]],
    constant Lfm3QkvPrepParams& p [[buffer(8)]],
    threadgroup float* tg_mem    [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]],
    uint n_sg    [[simdgroups_per_threadgroup]]
) {
    const uint half_rope = p.rope_dim >> 1;
    const float pos_f = float(p.pos);
    const ulong k_head_bytes = compressed_k_head_bytes(p.padded_head_dim, p.kv_mode);
    const ulong v_head_bytes = compressed_v_head_bytes(p.padded_head_dim, p.kv_mode);
    threadgroup float* tg_vec = tg_mem;
    threadgroup float* tg_sg  = tg_mem + p.padded_head_dim;

    if (tg_id < p.n_head) {
        device float* q_h = q_buf + ulong(tg_id) * ulong(p.head_dim);
        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float v = q_h[d];
            tg_vec[d] = v;
            local_sq = fma(v, v, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(q_norm_w, p.q_norm_byte_offset, d, p.q_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = pos_f * inv_freq[j];
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            q_h[d] = tg_vec[d];
        }
    } else if (tg_id < p.n_head + p.n_head_kv) {
        const uint kh = tg_id - p.n_head;
        const uint slot = p.pos % p.kv_capacity;
        device const float* k_h = k_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* kc = k_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * k_head_bytes;

        float local_sq = 0.0f;
        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            float kv = (d < p.head_dim) ? k_h[d] : 0.0f;
            tg_vec[d] = kv;
            local_sq = fma(kv, kv, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(k_norm_w, p.k_norm_byte_offset, d, p.k_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = pos_f * inv_freq[j];
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        encode_compressed_head_from_tg(
            tg_vec, kc, p.padded_head_dim, p.rot_block_size, p.kv_mode, true,
            tid, lane, sg_id, tg_size, n_sg
        );
    } else {
        const uint kh = tg_id - p.n_head - p.n_head_kv;
        if (kh >= p.n_head_kv) return;
        const uint slot = p.pos % p.kv_capacity;
        device const float* v_h = v_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* vc = v_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * v_head_bytes;

        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            tg_vec[d] = (d < p.head_dim) ? v_h[d] : 0.0f;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        encode_compressed_head_from_tg(
            tg_vec, vc, p.padded_head_dim, p.rot_block_size, p.kv_mode, false,
            tid, lane, sg_id, tg_size, n_sg
        );
    }
}

// ============================================================================
// 8c. TurboQuant + QJL 3.5-Bit K / 2.25-Bit V Metal Kernels (5.57x vs F16)
// ============================================================================

inline uint tq_splitmix64_sign_mask(ulong seed, uint idx) {
    ulong z = seed + ulong(idx) * 0x9E3779B97F4A7C15ul;
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ul;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBul;
    z ^= (z >> 31);
    return ((z & 1ul) != 0ul) ? 0x80000000u : 0u;
}

inline float tq_apply_d1(float x, uint idx) {
    return as_type<float>(as_type<uint>(x) ^ tq_splitmix64_sign_mask(0x9E3779B97F4A7C15ul, idx));
}

inline float tq_apply_d2(float x, uint idx64) {
    return as_type<float>(as_type<uint>(x) ^ tq_splitmix64_sign_mask(0xD2B74407B1CE6E93ul, idx64 & 63u));
}

inline uint tq_q2_code(float x, float t_lo, float t_hi) {
    if (x < t_lo) return 0u;
    if (x < 0.0f) return 1u;
    if (x < t_hi) return 2u;
    return 3u;
}

inline float tq_q2_centroid(uint code) {
    const float lut[4] = { -1.5104176f, -0.45278004f, 0.45278004f, 1.5104176f };
    return lut[code & 3u];
}

inline void simd_quantize_tq_q2_block(
    threadgroup float* src64,
    device uchar* dst18,
    uint lane,
    bool write_residual_d2,
    device uchar* dst_gamma_opt
) {
    const float raw0 = src64[lane];
    const float raw1 = src64[lane + 32u];
    const float v0 = isfinite(raw0) ? raw0 : 0.0f;
    const float v1 = isfinite(raw1) ? raw1 : 0.0f;
    const float sum_sq = simd_sum(fma(v0, v0, v1 * v1));
    const float sigma = sqrt(sum_sq * (1.0f / 64.0f));
    const half d_h = isfinite(sigma) ? half(sigma) : half(0.0h);
    const float d = float(d_h);

    if (d == 0.0f || !isfinite(d)) {
        if (lane < 18u) dst18[lane] = 0u;
        if (write_residual_d2) {
            if (lane < 2u) dst_gamma_opt[lane] = 0u;
            src64[lane] = 0.0f;
            src64[lane + 32u] = 0.0f;
        }
        return;
    }

    if (lane == 0u) {
        const ushort d_bits = as_type<ushort>(d_h);
        dst18[0] = uchar(d_bits & 0xFFu);
        dst18[1] = uchar(d_bits >> 8);
    }

    const float t_hi = d * 0.9815988f;
    const float t_lo = -t_hi;
    if (lane < 16u) {
        const float x0 = isfinite(src64[lane]) ? src64[lane] : 0.0f;
        const float x1 = isfinite(src64[lane + 16u]) ? src64[lane + 16u] : 0.0f;
        const float x2 = isfinite(src64[lane + 32u]) ? src64[lane + 32u] : 0.0f;
        const float x3 = isfinite(src64[lane + 48u]) ? src64[lane + 48u] : 0.0f;
        const uint c0 = tq_q2_code(x0, t_lo, t_hi);
        const uint c1 = tq_q2_code(x1, t_lo, t_hi);
        const uint c2 = tq_q2_code(x2, t_lo, t_hi);
        const uint c3 = tq_q2_code(x3, t_lo, t_hi);
        dst18[2u + lane] = uchar(c0 | (c1 << 2) | (c2 << 4) | (c3 << 6));
    }
    simdgroup_barrier(mem_flags::mem_threadgroup);

    if (write_residual_d2) {
        const float r0 = v0 - d * tq_q2_centroid(tq_q2_code(v0, t_lo, t_hi));
        const float r1 = v1 - d * tq_q2_centroid(tq_q2_code(v1, t_lo, t_hi));
        const float gamma = sqrt(simd_sum(fma(r0, r0, r1 * r1)));
        const half g_h = isfinite(gamma) ? half(gamma) : half(0.0h);
        const float g_dec = float(g_h);
        if (lane == 0u) {
            const ushort g_bits = (g_dec > 0.0f && isfinite(g_dec)) ? as_type<ushort>(g_h) : ushort(0u);
            dst_gamma_opt[0] = uchar(g_bits & 0xFFu);
            dst_gamma_opt[1] = uchar(g_bits >> 8);
        }
        src64[lane] = (g_dec > 0.0f) ? tq_apply_d2(r0, lane) : 0.0f;
        src64[lane + 32u] = (g_dec > 0.0f) ? tq_apply_d2(r1, lane + 32u) : 0.0f;
    }
}

kernel void lfm3_qkv_prep_kv_write_turboquant_k3v2(
    device float* q_buf          [[buffer(0)]],
    device const float* k_buf    [[buffer(1)]],
    device const float* v_buf    [[buffer(2)]],
    device const uchar* q_norm_w [[buffer(3)]],
    device const uchar* k_norm_w [[buffer(4)]],
    device uchar* k_cache_tq     [[buffer(5)]],
    device uchar* v_cache_q2     [[buffer(6)]],
    device const float* inv_freq [[buffer(7)]],
    constant Lfm3QkvPrepParams& p [[buffer(8)]],
    threadgroup float* tg_mem    [[threadgroup(0)]],
    uint tg_id   [[threadgroup_position_in_grid]],
    uint tid     [[thread_index_in_threadgroup]],
    uint lane    [[thread_index_in_simdgroup]],
    uint sg_id   [[simdgroup_index_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]]
) {
    const uint n_sg = tg_size >> 5;
    const uint half_rope = p.rope_dim >> 1;
    const float pos_f = float(p.pos);
    const uint n_blocks64 = p.padded_head_dim >> 6;
    const ulong k_head_bytes = ulong(n_blocks64) * 28ul;
    const ulong v_head_bytes = ulong(n_blocks64) * 18ul;
    threadgroup float* tg_vec = tg_mem;
    threadgroup float* tg_sg  = tg_mem + p.padded_head_dim;

    if (tg_id < p.n_head) {
        device float* q_h = q_buf + ulong(tg_id) * ulong(p.head_dim);
        float local_sq = 0.0f;
        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float v = q_h[d];
            tg_vec[d] = v;
            local_sq = fma(v, v, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(q_norm_w, p.q_norm_byte_offset, d, p.q_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = pos_f * inv_freq[j];
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            q_h[d] = tg_vec[d];
        }
    } else if (tg_id < p.n_head + p.n_head_kv) {
        const uint kh = tg_id - p.n_head;
        const uint slot = p.pos % p.kv_capacity;
        device const float* k_h = k_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* kc = k_cache_tq + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * k_head_bytes;

        float local_sq = 0.0f;
        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            float kv = (d < p.head_dim) ? k_h[d] : 0.0f;
            tg_vec[d] = kv;
            local_sq = fma(kv, kv, local_sq);
        }
        float s = simd_sum(local_sq);
        if (lane == 0u) tg_sg[sg_id] = s;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        if (tid == 0u) {
            float total = 0.0f;
            for (uint k = 0u; k < n_sg; ++k) total += tg_sg[k];
            tg_sg[0] = rsqrt(total / float(p.head_dim) + p.rms_eps);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        const float inv_rms = tg_sg[0];

        for (uint d = tid; d < p.head_dim; d += tg_size) {
            float w = read_dense_scalar(k_norm_w, p.k_norm_byte_offset, d, p.k_norm_type);
            tg_vec[d] = tg_vec[d] * inv_rms * w;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint j = tid; j < half_rope; j += tg_size) {
            float angle = pos_f * inv_freq[j];
            float c;
            float sn = sincos(angle, c);
            float x0 = tg_vec[j];
            float x1 = tg_vec[j + half_rope];
            tg_vec[j] = x0 * c - x1 * sn;
            tg_vec[j + half_rope] = x0 * sn + x1 * c;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        // TurboQuant R_1 = H_{rot} D_1
        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            tg_vec[d] = tq_apply_d1(tg_vec[d], d);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
        tg_fwht_normalized_inplace(tg_vec, p.padded_head_dim, p.rot_block_size, tid, tg_size);

        // Stage 1: 2-bit Gaussian Lloyd-Max + in-place D_2 * residual + gamma
        for (uint b = sg_id; b < n_blocks64; b += n_sg) {
            device uchar* dst_blk = kc + ulong(b) * 28ul;
            simd_quantize_tq_q2_block(tg_vec + b * 64u, dst_blk, lane, true, dst_blk + 18ul);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        // Stage 2: 64-element QJL projection H_64 (D_2 r) + 1-bit sign pack
        tg_fwht_normalized_inplace(tg_vec, p.padded_head_dim, 64u, tid, tg_size);

        for (uint b = sg_id; b < n_blocks64; b += n_sg) {
            device uchar* dst_blk = kc + ulong(b) * 28ul;
            const ushort g_bits = ushort(dst_blk[18]) | (ushort(dst_blk[19]) << 8);
            if (lane < 8u) {
                uchar bits = 0u;
                if (g_bits != 0u) {
                    const uint base = b * 64u + lane * 8u;
                    for (uint bit = 0u; bit < 8u; ++bit) {
                        if (tg_vec[base + bit] >= 0.0f) {
                            bits |= uchar(1u << bit);
                        }
                    }
                }
                dst_blk[20u + lane] = bits;
            }
        }
    } else {
        const uint kh = tg_id - p.n_head - p.n_head_kv;
        if (kh >= p.n_head_kv) return;
        const uint slot = p.pos % p.kv_capacity;
        device const float* v_h = v_buf + ulong(kh) * ulong(p.head_dim);
        device uchar* vc = v_cache_q2 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kh)) * v_head_bytes;

        for (uint d = tid; d < p.padded_head_dim; d += tg_size) {
            float vv = (d < p.head_dim) ? v_h[d] : 0.0f;
            tg_vec[d] = tq_apply_d1(vv, d);
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        tg_fwht_normalized_inplace(tg_vec, p.padded_head_dim, p.rot_block_size, tid, tg_size);

        for (uint b = sg_id; b < n_blocks64; b += n_sg) {
            simd_quantize_tq_q2_block(tg_vec + b * 64u, vc + ulong(b) * 18ul, lane, false, nullptr);
        }
    }
}

kernel void lfm3_head_sigmoid_gate_inplace_f32(
    device float* attn_out         [[buffer(0)]],
    device const float* gate       [[buffer(1)]],
    constant Lfm3HeadGateParams& p [[buffer(2)]],
    uint gid [[thread_position_in_grid]]
) {
    const uint total = p.n_total_heads * p.head_dim;
    if (gid >= total) return;
    const uint h = gid / p.head_dim;
    const float g = gate[h];
    const float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
    attn_out[gid] *= sig;
}

kernel void flash_attn_decode_f16(
    device const float* q             [[buffer(0)]],
    device const half* k_cache        [[buffer(1)]],
    device const half* v_cache        [[buffer(2)]],
    device float* attn_out            [[buffer(3)]],
    constant FlashAttnDecodeParams& p [[buffer(4)]],
    threadgroup float* tg_mem         [[threadgroup(0)]],
    uint h     [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (h >= p.n_head) return;
    const uint gqa_group = p.n_head / p.n_head_kv;
    const uint kv_h = h / gqa_group;
    const ulong q_stride = (p.has_gate != 0u) ? (ulong(p.head_dim) * 2ul) : ulong(p.head_dim);
    device const float* q_h = q + ulong(h) * q_stride;
    device const float* gate_h = q_h + p.head_dim;

    threadgroup float* tg_o = tg_mem;
    threadgroup float* tg_m = tg_mem + 8u * p.head_dim;
    threadgroup float* tg_l = tg_m + 8u;

    float m_sg = -INFINITY;
    float l_sg = 0.0f;

    if (p.head_dim == 128u) {
        const float q0 = q_h[lane];
        const float q1 = q_h[lane + 32u];
        const float q2 = q_h[lane + 64u];
        const float q3 = q_h[lane + 96u];
        float o0 = 0.0f, o1 = 0.0f, o2 = 0.0f, o3 = 0.0f;

        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong kv_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * 128ul;
            device const half* kt = k_cache + kv_off;
            float dot_p = q0 * float(kt[lane]);
            dot_p = fma(q1, float(kt[lane + 32u]), dot_p);
            dot_p = fma(q2, float(kt[lane + 64u]), dot_p);
            dot_p = fma(q3, float(kt[lane + 96u]), dot_p);
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const half* vt = v_cache + kv_off;
            o0 = fma(o0, alpha, w * float(vt[lane]));
            o1 = fma(o1, alpha, w * float(vt[lane + 32u]));
            o2 = fma(o2, alpha, w * float(vt[lane + 64u]));
            o3 = fma(o3, alpha, w * float(vt[lane + 96u]));
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * 128u;
        dst_o[lane]       = o0 * w_sg;
        dst_o[lane + 32u] = o1 * w_sg;
        dst_o[lane + 64u] = o2 * w_sg;
        dst_o[lane + 96u] = o3 * w_sg;
    } else if (p.head_dim == 256u) {
        const float q0 = q_h[lane];
        const float q1 = q_h[lane + 32u];
        const float q2 = q_h[lane + 64u];
        const float q3 = q_h[lane + 96u];
        const float q4 = q_h[lane + 128u];
        const float q5 = q_h[lane + 160u];
        const float q6 = q_h[lane + 192u];
        const float q7 = q_h[lane + 224u];
        float o0 = 0.0f, o1 = 0.0f, o2 = 0.0f, o3 = 0.0f;
        float o4 = 0.0f, o5 = 0.0f, o6 = 0.0f, o7 = 0.0f;

        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong kv_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * 256ul;
            device const half* kt = k_cache + kv_off;
            float dot_p = q0 * float(kt[lane]);
            dot_p = fma(q1, float(kt[lane + 32u]),  dot_p);
            dot_p = fma(q2, float(kt[lane + 64u]),  dot_p);
            dot_p = fma(q3, float(kt[lane + 96u]),  dot_p);
            dot_p = fma(q4, float(kt[lane + 128u]), dot_p);
            dot_p = fma(q5, float(kt[lane + 160u]), dot_p);
            dot_p = fma(q6, float(kt[lane + 192u]), dot_p);
            dot_p = fma(q7, float(kt[lane + 224u]), dot_p);
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const half* vt = v_cache + kv_off;
            o0 = fma(o0, alpha, w * float(vt[lane]));
            o1 = fma(o1, alpha, w * float(vt[lane + 32u]));
            o2 = fma(o2, alpha, w * float(vt[lane + 64u]));
            o3 = fma(o3, alpha, w * float(vt[lane + 96u]));
            o4 = fma(o4, alpha, w * float(vt[lane + 128u]));
            o5 = fma(o5, alpha, w * float(vt[lane + 160u]));
            o6 = fma(o6, alpha, w * float(vt[lane + 192u]));
            o7 = fma(o7, alpha, w * float(vt[lane + 224u]));
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * 256u;
        dst_o[lane]        = o0 * w_sg;
        dst_o[lane + 32u]  = o1 * w_sg;
        dst_o[lane + 64u]  = o2 * w_sg;
        dst_o[lane + 96u]  = o3 * w_sg;
        dst_o[lane + 128u] = o4 * w_sg;
        dst_o[lane + 160u] = o5 * w_sg;
        dst_o[lane + 192u] = o6 * w_sg;
        dst_o[lane + 224u] = o7 * w_sg;
    } else {
        const uint n_chunks = (p.head_dim + 31u) >> 5;
        float q_reg[16];
        float o_reg[16];
        for (uint k = 0u; k < n_chunks; ++k) {
            uint d = k * 32u + lane;
            q_reg[k] = (d < p.head_dim) ? q_h[d] : 0.0f;
            o_reg[k] = 0.0f;
        }

        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong kv_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * ulong(p.head_dim);
            device const half* kt = k_cache + kv_off;
            float dot_p = 0.0f;
            for (uint k = 0u; k < n_chunks; ++k) {
                uint d = k * 32u + lane;
                if (d < p.head_dim) {
                    dot_p = fma(q_reg[k], float(kt[d]), dot_p);
                }
            }
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const half* vt = v_cache + kv_off;
            for (uint k = 0u; k < n_chunks; ++k) {
                uint d = k * 32u + lane;
                float vv = (d < p.head_dim) ? float(vt[d]) : 0.0f;
                o_reg[k] = fma(o_reg[k], alpha, w * vv);
            }
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * p.head_dim;
        for (uint k = 0u; k < n_chunks; ++k) {
            uint d = k * 32u + lane;
            if (d < p.head_dim) {
                dst_o[d] = o_reg[k] * w_sg;
            }
        }
    }

    threadgroup_barrier(mem_flags::mem_threadgroup);

    float l_global = 0.0f;
    for (uint s = 0u; s < 8u; ++s) l_global += tg_l[s];
    const float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    device float* out_h = attn_out + ulong(h) * ulong(p.head_dim);
    for (uint d = tid; d < p.head_dim; d += 256u) {
        float acc = 0.0f;
        for (uint s = 0u; s < 8u; ++s) {
            acc += tg_o[s * p.head_dim + d];
        }
        float val = acc * inv_l;
        if (p.has_gate != 0u) {
            const float g = gate_h[d];
            const float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
            val *= sig;
        }
        out_h[d] = val;
    }
}

inline float dequant_q4_0_lane(device const uchar* blk18, uint q_byte_idx, uint q_shift) {
    const float d = read_f16(blk18);
    const int q = int((blk18[q_byte_idx] >> q_shift) & 0x0Fu) - 8;
    return float(q) * d;
}

kernel void flash_attn_decode_q4_rot(
    device const float* q             [[buffer(0)]],
    device const uchar* k_cache_q4    [[buffer(1)]],
    device const uchar* v_cache_q4    [[buffer(2)]],
    device float* attn_out            [[buffer(3)]],
    constant FlashAttnDecodeParams& p [[buffer(4)]],
    threadgroup float* tg_mem         [[threadgroup(0)]],
    uint h     [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (h >= p.n_head) return;
    const uint gqa_group = p.n_head / p.n_head_kv;
    const uint kv_h = h / gqa_group;
    const ulong q_stride = (p.has_gate != 0u) ? (ulong(p.head_dim) * 2ul) : ulong(p.head_dim);
    device const float* q_h = q + ulong(h) * q_stride;
    device const float* gate_h = q_h + p.head_dim;

    const uint n_blocks = p.padded_head_dim >> 5;
    const ulong head_bytes = ulong(n_blocks) * 18ul;
    const uint q_byte_idx = 2u + (lane & 15u);
    const uint q_shift = (lane >> 4) << 2;

    threadgroup float* tg_o = tg_mem;
    threadgroup float* tg_m = tg_mem + 8u * p.padded_head_dim;
    threadgroup float* tg_l = tg_m + 8u;

    // 1. Load Q[0..head_dim] + zero-pad to padded_head_dim, apply ONE normalized FWHT.
    for (uint d = tid; d < p.padded_head_dim; d += 256u) {
        tg_o[d] = (d < p.head_dim) ? q_h[d] : 0.0f;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    tg_fwht_normalized_inplace(tg_o, p.padded_head_dim, p.rot_block_size, tid, 256u);

    float m_sg = -INFINITY;
    float l_sg = 0.0f;
    float o_sal_reg[16];
    for (uint b = 0u; b < 16u; ++b) {
        o_sal_reg[b] = 0.0f;
    }
    float w_sg_saved = 0.0f;

    if (p.kv_mode == 0u && n_blocks == 4u) {
        const float q0 = tg_o[lane];
        const float q1 = tg_o[lane + 32u];
        const float q2 = tg_o[lane + 64u];
        const float q3 = tg_o[lane + 96u];
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float o0 = 0.0f, o1 = 0.0f, o2 = 0.0f, o3 = 0.0f;
        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong kv_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * 72ul;
            device const uchar* kt = k_cache_q4 + kv_off;
            float dot_p = q0 * dequant_q4_0_lane(kt,        q_byte_idx, q_shift);
            dot_p = fma(q1, dequant_q4_0_lane(kt + 18ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q2, dequant_q4_0_lane(kt + 36ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q3, dequant_q4_0_lane(kt + 54ul, q_byte_idx, q_shift), dot_p);
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const uchar* vt = v_cache_q4 + kv_off;
            o0 = fma(o0, alpha, w * dequant_q4_0_lane(vt,        q_byte_idx, q_shift));
            o1 = fma(o1, alpha, w * dequant_q4_0_lane(vt + 18ul, q_byte_idx, q_shift));
            o2 = fma(o2, alpha, w * dequant_q4_0_lane(vt + 36ul, q_byte_idx, q_shift));
            o3 = fma(o3, alpha, w * dequant_q4_0_lane(vt + 54ul, q_byte_idx, q_shift));
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * 128u;
        dst_o[lane]       = o0 * w_sg;
        dst_o[lane + 32u] = o1 * w_sg;
        dst_o[lane + 64u] = o2 * w_sg;
        dst_o[lane + 96u] = o3 * w_sg;
    } else if (p.kv_mode == 0u && n_blocks == 8u) {
        const float q0 = tg_o[lane];
        const float q1 = tg_o[lane + 32u];
        const float q2 = tg_o[lane + 64u];
        const float q3 = tg_o[lane + 96u];
        const float q4 = tg_o[lane + 128u];
        const float q5 = tg_o[lane + 160u];
        const float q6 = tg_o[lane + 192u];
        const float q7 = tg_o[lane + 224u];
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float o0 = 0.0f, o1 = 0.0f, o2 = 0.0f, o3 = 0.0f;
        float o4 = 0.0f, o5 = 0.0f, o6 = 0.0f, o7 = 0.0f;
        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong kv_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * 144ul;
            device const uchar* kt = k_cache_q4 + kv_off;
            float dot_p = q0 * dequant_q4_0_lane(kt,         q_byte_idx, q_shift);
            dot_p = fma(q1, dequant_q4_0_lane(kt +  18ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q2, dequant_q4_0_lane(kt +  36ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q3, dequant_q4_0_lane(kt +  54ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q4, dequant_q4_0_lane(kt +  72ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q5, dequant_q4_0_lane(kt +  90ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q6, dequant_q4_0_lane(kt + 108ul, q_byte_idx, q_shift), dot_p);
            dot_p = fma(q7, dequant_q4_0_lane(kt + 126ul, q_byte_idx, q_shift), dot_p);
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const uchar* vt = v_cache_q4 + kv_off;
            o0 = fma(o0, alpha, w * dequant_q4_0_lane(vt,         q_byte_idx, q_shift));
            o1 = fma(o1, alpha, w * dequant_q4_0_lane(vt +  18ul, q_byte_idx, q_shift));
            o2 = fma(o2, alpha, w * dequant_q4_0_lane(vt +  36ul, q_byte_idx, q_shift));
            o3 = fma(o3, alpha, w * dequant_q4_0_lane(vt +  54ul, q_byte_idx, q_shift));
            o4 = fma(o4, alpha, w * dequant_q4_0_lane(vt +  72ul, q_byte_idx, q_shift));
            o5 = fma(o5, alpha, w * dequant_q4_0_lane(vt +  90ul, q_byte_idx, q_shift));
            o6 = fma(o6, alpha, w * dequant_q4_0_lane(vt + 108ul, q_byte_idx, q_shift));
            o7 = fma(o7, alpha, w * dequant_q4_0_lane(vt + 126ul, q_byte_idx, q_shift));
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * 256u;
        dst_o[lane]        = o0 * w_sg;
        dst_o[lane + 32u]  = o1 * w_sg;
        dst_o[lane + 64u]  = o2 * w_sg;
        dst_o[lane + 96u]  = o3 * w_sg;
        dst_o[lane + 128u] = o4 * w_sg;
        dst_o[lane + 160u] = o5 * w_sg;
        dst_o[lane + 192u] = o6 * w_sg;
        dst_o[lane + 224u] = o7 * w_sg;
    } else if (p.kv_mode != 0u) {
        const ulong k_head_bytes = compressed_k_head_bytes(p.padded_head_dim, p.kv_mode);
        const ulong v_head_bytes = compressed_v_head_bytes(p.padded_head_dim, p.kv_mode);
        const uint n_groups = p.padded_head_dim >> 6;
        const ulong gsq_bulk_bytes = ulong(n_blocks) * 18ul;
        float q_reg[16];
        float o_reg[16];
        for (uint b = 0u; b < n_blocks; ++b) {
            q_reg[b] = tg_o[b * 32u + lane];
            o_reg[b] = 0.0f;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            device const uchar* kt =
                k_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * k_head_bytes;
            float dot_p = 0.0f;
            if (p.kv_mode == 2u) {
                for (uint b = 0u; b < n_blocks; ++b) {
                    dot_p = fma(
                        q_reg[b],
                        dequant_q2_0_lloyd_lane(kt + ulong(b >> 1) * 18ul, b & 1u, lane),
                        dot_p
                    );
                }
            } else {
                for (uint b = 0u; b < n_blocks; ++b) {
                    dot_p = fma(
                        q_reg[b],
                        dequant_q4_0_lane(kt + ulong(b) * 18ul, q_byte_idx, q_shift),
                        dot_p
                    );
                }
                if (p.kv_mode == 3u && lane < n_groups) {
                    device const uchar* tr = kt + gsq_bulk_bytes + ulong(lane) * 6ul;
                    const uint idx0 = lane * 64u + (uint(tr[0]) & 63u);
                    const uint idx1 = lane * 64u + (uint(tr[1]) & 63u);
                    const float q0_u = (idx0 < p.head_dim) ? q_h[idx0] : 0.0f;
                    const float q1_u = (idx1 < p.head_dim) ? q_h[idx1] : 0.0f;
                    dot_p = fma(q0_u, read_f16(tr + 2ul), fma(q1_u, read_f16(tr + 4ul), dot_p));
                }
            }
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const uchar* vt =
                v_cache_q4 + (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * v_head_bytes;
            if (p.kv_mode == 1u || p.kv_mode == 2u) {
                for (uint b = 0u; b < n_blocks; ++b) {
                    o_reg[b] = fma(
                        o_reg[b],
                        alpha,
                        w * dequant_q2_0_lloyd_lane(vt + ulong(b >> 1) * 18ul, b & 1u, lane)
                    );
                }
            } else {
                for (uint b = 0u; b < n_blocks; ++b) {
                    o_reg[b] = fma(
                        o_reg[b],
                        alpha,
                        w * dequant_q4_0_lane(vt + ulong(b) * 18ul, q_byte_idx, q_shift)
                    );
                }
                for (uint g = 0u; g < n_groups; ++g) {
                    device const uchar* tr = vt + gsq_bulk_bytes + ulong(g) * 6ul;
                    const uint i0 = uint(tr[0]) & 63u;
                    const uint i1 = uint(tr[1]) & 63u;
                    const float s0 = read_f16(tr + 2ul);
                    const float s1 = read_f16(tr + 4ul);
                    const float add_even =
                        ((i0 == lane) ? (w * s0) : 0.0f) + ((i1 == lane) ? (w * s1) : 0.0f);
                    const float add_odd = ((i0 == (lane + 32u)) ? (w * s0) : 0.0f)
                        + ((i1 == (lane + 32u)) ? (w * s1) : 0.0f);
                    o_sal_reg[2u * g] = fma(o_sal_reg[2u * g], alpha, add_even);
                    o_sal_reg[2u * g + 1u] = fma(o_sal_reg[2u * g + 1u], alpha, add_odd);
                }
            }
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        w_sg_saved = w_sg;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * p.padded_head_dim;
        for (uint b = 0u; b < n_blocks; ++b) {
            dst_o[b * 32u + lane] = o_reg[b] * w_sg;
        }
    } else {
        float q_reg[16];
        float o_reg[16];
        for (uint b = 0u; b < n_blocks; ++b) {
            q_reg[b] = tg_o[b * 32u + lane];
            o_reg[b] = 0.0f;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong kv_off = (ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h)) * head_bytes;
            device const uchar* kt = k_cache_q4 + kv_off;
            float dot_p = 0.0f;
            for (uint b = 0u; b < n_blocks; ++b) {
                dot_p = fma(q_reg[b], dequant_q4_0_lane(kt + ulong(b) * 18ul, q_byte_idx, q_shift), dot_p);
            }
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const uchar* vt = v_cache_q4 + kv_off;
            for (uint b = 0u; b < n_blocks; ++b) {
                o_reg[b] = fma(o_reg[b], alpha, w * dequant_q4_0_lane(vt + ulong(b) * 18ul, q_byte_idx, q_shift));
            }
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) {
            tg_l[sg_id] = l_sg * w_sg;
        }
        threadgroup float* dst_o = tg_o + sg_id * p.padded_head_dim;
        for (uint b = 0u; b < n_blocks; ++b) {
            dst_o[b * 32u + lane] = o_reg[b] * w_sg;
        }
    }

    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 2. Reduce 8 simdgroups and normalize in rotated space into tg_o[0..padded_head_dim].
    float l_global = 0.0f;
    for (uint s = 0u; s < 8u; ++s) l_global += tg_l[s];
    const float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;
    for (uint d = tid; d < p.padded_head_dim; d += 256u) {
        float acc = 0.0f;
        for (uint s = 0u; s < 8u; ++s) {
            acc += tg_o[s * p.padded_head_dim + d];
        }
        tg_o[d] = acc * inv_l;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 3. ONE inverse normalized Sylvester FWHT on the merged output vector.
    tg_fwht_normalized_inplace(tg_o, p.padded_head_dim, p.rot_block_size, tid, 256u);

    // 4. Write [0..head_dim] (merging exact GSQ unrotated salient values when kv_mode == 3)
    //    with optional Bonsai sigmoid(gate).
    device float* out_h = attn_out + ulong(h) * ulong(p.head_dim);
    if (p.kv_mode == 3u) {
        for (uint d = tid; d < p.head_dim; d += 256u) {
            out_h[d] = tg_o[d];
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        threadgroup float* dst_sal = tg_o + sg_id * p.padded_head_dim;
        for (uint b = 0u; b < n_blocks; ++b) {
            dst_sal[b * 32u + lane] = o_sal_reg[b] * w_sg_saved;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint d = tid; d < p.head_dim; d += 256u) {
            float sal_acc = 0.0f;
            for (uint s = 0u; s < 8u; ++s) {
                sal_acc += tg_o[s * p.padded_head_dim + d];
            }
            float val = out_h[d] + sal_acc * inv_l;
            if (p.has_gate != 0u) {
                const float g = gate_h[d];
                const float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
                val *= sig;
            }
            out_h[d] = val;
        }
    } else {
        for (uint d = tid; d < p.head_dim; d += 256u) {
            float val = tg_o[d];
            if (p.has_gate != 0u) {
                const float g = gate_h[d];
                const float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
                val *= sig;
            }
            out_h[d] = val;
        }
    }
}

inline float tq_k3_block_dot_lane(
    device const uchar* k_blk,
    float qr0,
    float qr1,
    float qq0,
    float qq1,
    uint q2_byte_idx,
    uint q2_shift0,
    uint q2_shift1,
    uint qjl_byte0,
    uint qjl_byte1,
    uint qjl_bit
) {
    const float sigma = float(as_type<half>(ushort(ushort(k_blk[0]) | (ushort(k_blk[1]) << 8))));
    const uchar q2_b = k_blk[q2_byte_idx];
    const float c0 = tq_q2_centroid((q2_b >> q2_shift0) & 3u);
    const float c1 = tq_q2_centroid((q2_b >> q2_shift1) & 3u);
    const float mse_p = sigma * fma(qr0, c0, qr1 * c1);

    const float gamma = float(as_type<half>(ushort(ushort(k_blk[18]) | (ushort(k_blk[19]) << 8))));
    const float s0 = (((k_blk[qjl_byte0] >> qjl_bit) & 1u) != 0u) ? 1.0f : -1.0f;
    const float s1 = (((k_blk[qjl_byte1] >> qjl_bit) & 1u) != 0u) ? 1.0f : -1.0f;
    const float qjl_p = (gamma * 0.15666427f) * fma(qq0, s0, qq1 * s1);
    return mse_p + qjl_p;
}

kernel void flash_attn_decode_turboquant_k3v2(
    device const float* q             [[buffer(0)]],
    device const uchar* k_cache_tq    [[buffer(1)]],
    device const uchar* v_cache_q2    [[buffer(2)]],
    device float* attn_out            [[buffer(3)]],
    constant FlashAttnDecodeParams& p [[buffer(4)]],
    threadgroup float* tg_mem         [[threadgroup(0)]],
    uint h     [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (h >= p.n_head) return;
    const uint gqa_group = p.n_head / p.n_head_kv;
    const uint kv_h = h / gqa_group;
    const ulong q_stride = (p.has_gate != 0u) ? (ulong(p.head_dim) * 2ul) : ulong(p.head_dim);
    device const float* q_h = q + ulong(h) * q_stride;
    device const float* gate_h = q_h + p.head_dim;

    const uint n_blocks64 = p.padded_head_dim >> 6;
    const ulong k_head_bytes = ulong(n_blocks64) * 28ul;
    const ulong v_head_bytes = ulong(n_blocks64) * 18ul;
    const uint q2_byte_idx = 2u + (lane & 15u);
    const uint q2_shift0 = (lane >> 4) << 1;
    const uint q2_shift1 = 4u + q2_shift0;
    const uint qjl_byte0 = 20u + (lane >> 3);
    const uint qjl_byte1 = 24u + (lane >> 3);
    const uint qjl_bit = lane & 7u;

    threadgroup float* tg_o = tg_mem;
    threadgroup float* tg_qjl = tg_mem + p.padded_head_dim;
    threadgroup float* tg_m = tg_mem + 8u * p.padded_head_dim;
    threadgroup float* tg_l = tg_m + 8u;

    // 1a. Compute q_rot = H_{rot} (D_1 q) in tg_o[0..padded_head_dim].
    for (uint d = tid; d < p.padded_head_dim; d += 256u) {
        float qv = (d < p.head_dim) ? q_h[d] : 0.0f;
        tg_o[d] = tq_apply_d1(qv, d);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    tg_fwht_normalized_inplace(tg_o, p.padded_head_dim, p.rot_block_size, tid, 256u);

    // 1b. Compute q_qjl = H_64 (D_2 q_rot) in tg_qjl[0..padded_head_dim].
    for (uint d = tid; d < p.padded_head_dim; d += 256u) {
        tg_qjl[d] = tq_apply_d2(tg_o[d], d & 63u);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    tg_fwht_normalized_inplace(tg_qjl, p.padded_head_dim, 64u, tid, 256u);

    float m_sg = -INFINITY;
    float l_sg = 0.0f;

    if (n_blocks64 == 1u) {
        const float qr0 = tg_o[lane];
        const float qr1 = tg_o[lane + 32u];
        const float qq0 = tg_qjl[lane];
        const float qq1 = tg_qjl[lane + 32u];
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float o0 = 0.0f, o1 = 0.0f;
        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong slot_h = ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h);
            device const uchar* kt = k_cache_tq + slot_h * 28ul;
            float dot_p = tq_k3_block_dot_lane(
                kt, qr0, qr1, qq0, qq1,
                q2_byte_idx, q2_shift0, q2_shift1, qjl_byte0, qjl_byte1, qjl_bit
            );
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const uchar* vt = v_cache_q2 + slot_h * 18ul;
            const float w_sv = w * float(as_type<half>(ushort(ushort(vt[0]) | (ushort(vt[1]) << 8))));
            const uchar vb = vt[q2_byte_idx];
            o0 = fma(o0, alpha, w_sv * tq_q2_centroid((vb >> q2_shift0) & 3u));
            o1 = fma(o1, alpha, w_sv * tq_q2_centroid((vb >> q2_shift1) & 3u));
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) tg_l[sg_id] = l_sg * w_sg;
        threadgroup float* dst_o = tg_o + sg_id * 64u;
        dst_o[lane]       = o0 * w_sg;
        dst_o[lane + 32u] = o1 * w_sg;
    } else {
        float qr0_r[8], qr1_r[8], qq0_r[8], qq1_r[8], o0_r[8], o1_r[8];
        for (uint b = 0u; b < n_blocks64; ++b) {
            qr0_r[b] = tg_o[b * 64u + lane];
            qr1_r[b] = tg_o[b * 64u + lane + 32u];
            qq0_r[b] = tg_qjl[b * 64u + lane];
            qq1_r[b] = tg_qjl[b * 64u + lane + 32u];
            o0_r[b] = 0.0f;
            o1_r[b] = 0.0f;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        for (uint t = p.start_pos + sg_id; t < p.end_pos; t += 8u) {
            const uint slot = t % p.kv_capacity;
            const ulong slot_h = ulong(slot) * ulong(p.n_head_kv) + ulong(kv_h);
            device const uchar* kt = k_cache_tq + slot_h * k_head_bytes;
            float dot_p = 0.0f;
            for (uint b = 0u; b < n_blocks64; ++b) {
                dot_p += tq_k3_block_dot_lane(
                    kt + ulong(b) * 28ul,
                    qr0_r[b], qr1_r[b], qq0_r[b], qq1_r[b],
                    q2_byte_idx, q2_shift0, q2_shift1, qjl_byte0, qjl_byte1, qjl_bit
                );
            }
            float score = simd_sum(dot_p) * p.scale;
            if (p.logit_softcap > 0.0f) {
                score = p.logit_softcap * tanh(clamp(score * p.inv_logit_softcap, -15.0f, 15.0f));
            }
            const float m_new = max(m_sg, score);
            const float alpha = (l_sg > 0.0f) ? exp(m_sg - m_new) : 0.0f;
            const float w = exp(score - m_new);
            l_sg = fma(l_sg, alpha, w);
            m_sg = m_new;

            device const uchar* vt = v_cache_q2 + slot_h * v_head_bytes;
            for (uint b = 0u; b < n_blocks64; ++b) {
                device const uchar* vb_ptr = vt + ulong(b) * 18ul;
                const float w_sv = w * float(as_type<half>(ushort(ushort(vb_ptr[0]) | (ushort(vb_ptr[1]) << 8))));
                const uchar vb = vb_ptr[q2_byte_idx];
                o0_r[b] = fma(o0_r[b], alpha, w_sv * tq_q2_centroid((vb >> q2_shift0) & 3u));
                o1_r[b] = fma(o1_r[b], alpha, w_sv * tq_q2_centroid((vb >> q2_shift1) & 3u));
            }
        }

        if (lane == 0u) {
            tg_m[sg_id] = m_sg;
            tg_l[sg_id] = l_sg;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);

        float m_global = tg_m[0];
        for (uint s = 1u; s < 8u; ++s) m_global = max(m_global, tg_m[s]);
        const float w_sg = (l_sg > 0.0f) ? exp(m_sg - m_global) : 0.0f;
        if (lane == 0u) tg_l[sg_id] = l_sg * w_sg;
        threadgroup float* dst_o = tg_o + sg_id * p.padded_head_dim;
        for (uint b = 0u; b < n_blocks64; ++b) {
            dst_o[b * 64u + lane]       = o0_r[b] * w_sg;
            dst_o[b * 64u + lane + 32u] = o1_r[b] * w_sg;
        }
    }

    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 2. Reduce 8 simdgroups and normalize in rotated space into tg_o[0..padded_head_dim].
    float l_global = 0.0f;
    for (uint s = 0u; s < 8u; ++s) l_global += tg_l[s];
    const float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;
    for (uint d = tid; d < p.padded_head_dim; d += 256u) {
        float acc = 0.0f;
        for (uint s = 0u; s < 8u; ++s) {
            acc += tg_o[s * p.padded_head_dim + d];
        }
        tg_o[d] = acc * inv_l;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    // 3. Inverse R_1^{-1} = D_1 H_{rot} on the merged output vector.
    tg_fwht_normalized_inplace(tg_o, p.padded_head_dim, p.rot_block_size, tid, 256u);

    // 4. Apply D_1 sign flip and write [0..head_dim] with optional sigmoid gate.
    device float* out_h = attn_out + ulong(h) * ulong(p.head_dim);
    for (uint d = tid; d < p.head_dim; d += 256u) {
        float val = tq_apply_d1(tg_o[d], d);
        if (p.has_gate != 0u) {
            const float g = gate_h[d];
            const float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
            val *= sig;
        }
        out_h[d] = val;
    }
}

// ============================================================================
// 9. Inkling-2-Mini Fused MoE (Batched SiTU-GLU + Weighted Expert Reduction)
// ============================================================================

kernel void situ_glu_batch_f32(
    device const float* gate_up       [[buffer(0)]],
    device float* out                 [[buffer(1)]],
    constant SituGluBatchParams& p    [[buffer(2)]],
    uint gid [[thread_position_in_grid]]
) {
    const uint total = p.k_used * p.inter_dim;
    if (gid >= total) return;

    const uint e = gid / p.inter_dim;
    const uint i = gid - e * p.inter_dim;
    const ulong base = ulong(e) * ulong(p.inter_dim) * 2ul;
    const float g = gate_up[base + ulong(i)];
    const float u = gate_up[base + ulong(p.inter_dim) + ulong(i)];

    const float sig = (g >= -80.0f) ? (1.0f / (1.0f + exp(-g))) : 0.0f;
    const float act = p.situ_beta * tanh(clamp(g * p.inv_situ_beta, -15.0f, 15.0f)) * sig;
    const float lin = (p.situ_linear_beta > 0.0f)
        ? (p.situ_linear_beta * tanh(clamp(u * p.inv_situ_linear_beta, -15.0f, 15.0f)))
        : u;
    out[gid] = act * lin;
}

kernel void moe_weighted_sum_f32(
    device const float* expert_outs     [[buffer(0)]],
    device const float* shared_out      [[buffer(1)]],
    device float* out                   [[buffer(2)]],
    constant float* routing_weights     [[buffer(3)]],
    constant MoeWeightedSumParams& p    [[buffer(4)]],
    uint gid [[thread_position_in_grid]]
) {
    if (gid >= p.dim) return;
    float acc = (p.has_shared != 0u) ? shared_out[gid] : 0.0f;
    for (uint e = 0u; e < p.k_used; ++e) {
        acc = fma(routing_weights[e], expert_outs[ulong(e) * ulong(p.dim) + ulong(gid)], acc);
    }
    out[gid] = acc;
}

// ============================================================================
// 10. Multi-Token Batched Quantized Prefill GEMM (B = 1..=16 Weight Reuse!)
//     4 simdgroups/TG (128 threads), 1 row/sg (4 rows/TG), compile-time
//     unrolled TB in {4, 8, 16} keeping every token accumulator in registers.
// ============================================================================

template<uint TB>
inline void mt_store_row(
    thread float (&acc)[TB],
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) {
        const float val = simd_sum(acc[t]);
        if (lane == 0u && row < p.out_rows && t < p.batch_size) {
            out[ulong(t) * ulong(p.out_rows) + ulong(row)] = val;
        }
    }
}

template<uint TB>
inline void mt_load_tg_x_128(
    threadgroup float* tg_x,
    device const float* x,
    ulong cols,
    ulong b_xoff,
    uint batch_size,
    uint tid
) {
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) {
        const uint tb = min(t, batch_size - 1u);
        tg_x[t * 128u + tid] = x[ulong(tb) * cols + b_xoff + ulong(tid)];
    }
}

template<uint TB>
inline void mt_load_tg_x_256(
    threadgroup float* tg_x,
    device const float* x,
    ulong cols,
    ulong b_xoff,
    uint batch_size,
    uint tid
) {
    if (tid < 64u) {
        const ulong vec_off = ulong(tid) * 4ul;
        #pragma unroll
        for (uint t = 0u; t < TB; ++t) {
            const uint tb = min(t, batch_size - 1u);
            device const float* xt = x + ulong(tb) * cols + b_xoff + vec_off;
            *(threadgroup float4*)(tg_x + t * 256u + tid * 4u) = load_f32x4(xt);
        }
    }
}

template<uint TB>
inline void matmul_mt_f32_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    device const uchar* r0 = weights + p.weight_byte_offset + ulong(row) * p.row_bytes;
    float acc[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) acc[t] = 0.0f;

    const uint cols = p.in_cols;
    if ((cols & 3u) == 0u) {
        const uint n4 = cols >> 2;
        for (uint i = lane; i < n4; i += 32u) {
            const ulong woff = ulong(i) * 16ul;
            const float4 wv = float4(
                read_f32(r0 + woff),
                read_f32(r0 + woff + 4ul),
                read_f32(r0 + woff + 8ul),
                read_f32(r0 + woff + 12ul)
            );
            const uint xoff = i * 4u;
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                const uint tb = min(t, p.batch_size - 1u);
                const float4 xv = load_f32x4(x + ulong(tb) * ulong(cols) + ulong(xoff));
                acc[t] += dot(wv, xv);
            }
        }
    } else {
        for (uint i = lane; i < cols; i += 32u) {
            const float wv = read_f32(r0 + ulong(i) * 4ul);
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                const uint tb = min(t, p.batch_size - 1u);
                acc[t] = fma(wv, x[ulong(tb) * ulong(cols) + ulong(i)], acc[t]);
            }
        }
    }
    mt_store_row<TB>(acc, out, p, row, lane);
}

kernel void matmul_mt_f32(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row = tg_id * 4u + sg_id;
    if (row >= p.out_rows) return;
    if (p.batch_size <= 4u) {
        matmul_mt_f32_impl<4u>(weights, x, out, p, row, lane);
    } else if (p.batch_size <= 8u) {
        matmul_mt_f32_impl<8u>(weights, x, out, p, row, lane);
    } else {
        matmul_mt_f32_impl<16u>(weights, x, out, p, row, lane);
    }
}

template<uint TB>
inline void matmul_mt_f16_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    device const uchar* r0 = weights + p.weight_byte_offset + ulong(row) * p.row_bytes;
    float acc[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) acc[t] = 0.0f;

    const uint cols = p.in_cols;
    if ((cols & 3u) == 0u) {
        const uint n4 = cols >> 2;
        for (uint i = lane; i < n4; i += 32u) {
            const ulong woff = ulong(i) * 8ul;
            const float4 wv = float4(
                read_f16(r0 + woff),
                read_f16(r0 + woff + 2ul),
                read_f16(r0 + woff + 4ul),
                read_f16(r0 + woff + 6ul)
            );
            const uint xoff = i * 4u;
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                const uint tb = min(t, p.batch_size - 1u);
                const float4 xv = load_f32x4(x + ulong(tb) * ulong(cols) + ulong(xoff));
                acc[t] += dot(wv, xv);
            }
        }
    } else {
        for (uint i = lane; i < cols; i += 32u) {
            const float wv = read_f16(r0 + ulong(i) * 2ul);
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                const uint tb = min(t, p.batch_size - 1u);
                acc[t] = fma(wv, x[ulong(tb) * ulong(cols) + ulong(i)], acc[t]);
            }
        }
    }
    mt_store_row<TB>(acc, out, p, row, lane);
}

kernel void matmul_mt_f16(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row = tg_id * 4u + sg_id;
    if (row >= p.out_rows) return;
    if (p.batch_size <= 4u) {
        matmul_mt_f16_impl<4u>(weights, x, out, p, row, lane);
    } else if (p.batch_size <= 8u) {
        matmul_mt_f16_impl<8u>(weights, x, out, p, row, lane);
    } else {
        matmul_mt_f16_impl<16u>(weights, x, out, p, row, lane);
    }
}

template<uint TB>
inline void matmul_mt_bf16_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    device const uchar* r0 = weights + p.weight_byte_offset + ulong(row) * p.row_bytes;
    float acc[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) acc[t] = 0.0f;

    const uint cols = p.in_cols;
    if ((cols & 3u) == 0u) {
        const uint n4 = cols >> 2;
        for (uint i = lane; i < n4; i += 32u) {
            const ulong woff = ulong(i) * 8ul;
            const float4 wv = float4(
                read_bf16(r0 + woff),
                read_bf16(r0 + woff + 2ul),
                read_bf16(r0 + woff + 4ul),
                read_bf16(r0 + woff + 6ul)
            );
            const uint xoff = i * 4u;
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                const uint tb = min(t, p.batch_size - 1u);
                const float4 xv = load_f32x4(x + ulong(tb) * ulong(cols) + ulong(xoff));
                acc[t] += dot(wv, xv);
            }
        }
    } else {
        for (uint i = lane; i < cols; i += 32u) {
            const float wv = read_bf16(r0 + ulong(i) * 2ul);
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                const uint tb = min(t, p.batch_size - 1u);
                acc[t] = fma(wv, x[ulong(tb) * ulong(cols) + ulong(i)], acc[t]);
            }
        }
    }
    mt_store_row<TB>(acc, out, p, row, lane);
}

kernel void matmul_mt_bf16(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row = tg_id * 4u + sg_id;
    if (row >= p.out_rows) return;
    if (p.batch_size <= 4u) {
        matmul_mt_bf16_impl<4u>(weights, x, out, p, row, lane);
    } else if (p.batch_size <= 8u) {
        matmul_mt_bf16_impl<8u>(weights, x, out, p, row, lane);
    } else {
        matmul_mt_bf16_impl<16u>(weights, x, out, p, row, lane);
    }
}

template<uint TB>
inline void matmul_mt_q8_0_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    device const uchar* r0 = weights + p.weight_byte_offset + ulong(row) * p.row_bytes;
    const uint blk_lane = lane >> 3;
    const uint j4 = (lane & 7u) * 4u;
    const ulong cols = ulong(p.in_cols);

    float acc[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) acc[t] = 0.0f;

    for (uint b = blk_lane; b < p.n_blocks; b += 4u) {
        device const uchar* blk = r0 + ulong(b) * 34ul;
        const float d = read_f16(blk);
        const float4 wv = d * float4(
            char(blk[2u + j4]),
            char(blk[3u + j4]),
            char(blk[4u + j4]),
            char(blk[5u + j4])
        );
        const ulong xoff = ulong(b) * 32ul + ulong(j4);
        #pragma unroll
        for (uint t = 0u; t < TB; ++t) {
            const uint tb = min(t, p.batch_size - 1u);
            acc[t] += dot(wv, load_f32x4(x + ulong(tb) * cols + xoff));
        }
    }
    mt_store_row<TB>(acc, out, p, row, lane);
}

kernel void matmul_mt_q8_0(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row = tg_id * 4u + sg_id;
    if (row >= p.out_rows) return;
    if (p.batch_size <= 4u) {
        matmul_mt_q8_0_impl<4u>(weights, x, out, p, row, lane);
    } else if (p.batch_size <= 8u) {
        matmul_mt_q8_0_impl<8u>(weights, x, out, p, row, lane);
    } else {
        matmul_mt_q8_0_impl<16u>(weights, x, out, p, row, lane);
    }
}

template<uint TB>
inline void matmul_mt_q4_0_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    device const uchar* r0 = weights + p.weight_byte_offset + ulong(row) * p.row_bytes;
    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    const ulong cols = ulong(p.in_cols);

    float acc[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) acc[t] = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        device const uchar* blk = r0 + ulong(b) * 18ul;
        const float d = read_f16(blk);
        const uchar q = blk[2u + j];
        const float w0 = d * float(int(q & 0x0fu) - 8);
        const float w1 = d * float(int(q >> 4) - 8);
        const ulong xoff0 = ulong(b) * 32ul + ulong(j);
        const ulong xoff1 = xoff0 + 16ul;
        #pragma unroll
        for (uint t = 0u; t < TB; ++t) {
            const uint tb = min(t, p.batch_size - 1u);
            device const float* xt = x + ulong(tb) * cols;
            acc[t] = fma(w0, xt[xoff0], fma(w1, xt[xoff1], acc[t]));
        }
    }
    mt_store_row<TB>(acc, out, p, row, lane);
}

kernel void matmul_mt_q4_0(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row = tg_id * 4u + sg_id;
    if (row >= p.out_rows) return;
    if (p.batch_size <= 4u) {
        matmul_mt_q4_0_impl<4u>(weights, x, out, p, row, lane);
    } else if (p.batch_size <= 8u) {
        matmul_mt_q4_0_impl<8u>(weights, x, out, p, row, lane);
    } else {
        matmul_mt_q4_0_impl<16u>(weights, x, out, p, row, lane);
    }
}

template<uint TB>
inline void matmul_mt_iq4_nl_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    device const uchar* r0 = weights + p.weight_byte_offset + ulong(row) * p.row_bytes;
    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    const ulong cols = ulong(p.in_cols);

    float acc[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) acc[t] = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        device const uchar* blk = r0 + ulong(b) * 18ul;
        const float d = read_f16(blk);
        const uchar q = blk[2u + j];
        const float w0 = d * float(KVALUES_IQ4NL[q & 0x0fu]);
        const float w1 = d * float(KVALUES_IQ4NL[q >> 4]);
        const ulong xoff0 = ulong(b) * 32ul + ulong(j);
        const ulong xoff1 = xoff0 + 16ul;
        #pragma unroll
        for (uint t = 0u; t < TB; ++t) {
            const uint tb = min(t, p.batch_size - 1u);
            device const float* xt = x + ulong(tb) * cols;
            acc[t] = fma(w0, xt[xoff0], fma(w1, xt[xoff1], acc[t]));
        }
    }
    mt_store_row<TB>(acc, out, p, row, lane);
}

kernel void matmul_mt_iq4_nl(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row = tg_id * 4u + sg_id;
    if (row >= p.out_rows) return;
    if (p.batch_size <= 4u) {
        matmul_mt_iq4_nl_impl<4u>(weights, x, out, p, row, lane);
    } else if (p.batch_size <= 8u) {
        matmul_mt_iq4_nl_impl<8u>(weights, x, out, p, row, lane);
    } else {
        matmul_mt_iq4_nl_impl<16u>(weights, x, out, p, row, lane);
    }
}

template<uint TB>
inline void matmul_mt_mxfp4_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    uint row,
    uint lane
) {
    device const uchar* r0 = weights + p.weight_byte_offset + ulong(row) * p.row_bytes;
    const uint half_id = lane >> 4;
    const uint j = lane & 15u;
    const ulong cols = ulong(p.in_cols);

    float acc[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) acc[t] = 0.0f;

    for (uint b = half_id; b < p.n_blocks; b += 2u) {
        device const uchar* blk = r0 + ulong(b) * 17ul;
        const float d_half = msl_e8m0_to_f32_half(blk[0]);
        const uchar q = blk[1u + j];
        const float w0 = d_half * float(KVALUES_MXFP4_X2[q & 0x0fu]);
        const float w1 = d_half * float(KVALUES_MXFP4_X2[q >> 4]);
        const ulong xoff0 = ulong(b) * 32ul + ulong(j);
        const ulong xoff1 = xoff0 + 16ul;
        #pragma unroll
        for (uint t = 0u; t < TB; ++t) {
            const uint tb = min(t, p.batch_size - 1u);
            device const float* xt = x + ulong(tb) * cols;
            acc[t] = fma(w0, xt[xoff0], fma(w1, xt[xoff1], acc[t]));
        }
    }
    mt_store_row<TB>(acc, out, p, row, lane);
}

kernel void matmul_mt_mxfp4(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    const uint row = tg_id * 4u + sg_id;
    if (row >= p.out_rows) return;
    if (p.batch_size <= 4u) {
        matmul_mt_mxfp4_impl<4u>(weights, x, out, p, row, lane);
    } else if (p.batch_size <= 8u) {
        matmul_mt_mxfp4_impl<8u>(weights, x, out, p, row, lane);
    } else {
        matmul_mt_mxfp4_impl<16u>(weights, x, out, p, row, lane);
    }
}

template<uint TB, uint NR>
inline void matmul_mt_ptq1_0_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    threadgroup float* tg_x,
    uint tg_id,
    uint tid,
    uint lane,
    uint sg_id
) {
    const uint row0 = (tg_id * 4u + sg_id) * NR;
    const uint r0_idx = min(row0, p.out_rows - 1u);
    const uint r1_idx = min(row0 + 1u, p.out_rows - 1u);
    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(r0_idx) * p.row_bytes;
    device const uchar* r1 = base + ulong(r1_idx) * p.row_bytes;
    const ulong cols = ulong(p.in_cols);

    const uint byte_idx = (lane < 26u) ? lane : 0u;
    uint off0 = 0u, off1 = 0u, off2 = 0u, off3 = 0u, off4 = 0u;
    float mask03 = 0.0f;
    float mask4 = 0.0f;
    if (lane < 16u) {
        off0 = lane; off1 = 16u + lane; off2 = 32u + lane; off3 = 48u + lane; off4 = 64u + lane;
        mask03 = 1.0f; mask4 = 1.0f;
    } else if (lane < 24u) {
        uint j = lane - 16u;
        off0 = 80u + j; off1 = 88u + j; off2 = 96u + j; off3 = 104u + j; off4 = 112u + j;
        mask03 = 1.0f; mask4 = 1.0f;
    } else if (lane < 26u) {
        uint j = lane - 24u;
        off0 = 120u + j; off1 = 122u + j; off2 = 124u + j; off3 = 126u + j; off4 = 0u;
        mask03 = 1.0f; mask4 = 0.0f;
    }

    float a0[TB];
    float a1[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) { a0[t] = 0.0f; a1[t] = 0.0f; }

    for (uint b = 0u; b < p.n_blocks; ++b) {
        mt_load_tg_x_128<TB>(tg_x, x, cols, ulong(b) * 128ul, p.batch_size, tid);
        threadgroup_barrier(mem_flags::mem_threadgroup);

        const ulong boff = ulong(b) * 28ul;
        {
            device const uchar* blk = r0 + boff;
            const float d = read_f16(blk + 26u);
            const float d03 = d * mask03;
            const float d4 = d * mask4;
            ushort v = ushort(blk[byte_idx]);
            v *= 3u; const float w0 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w1 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w2 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w3 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w4 = float(int(v >> 8) - 1) * d4;
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 128u;
                float s = w0 * xt[off0];
                s = fma(w1, xt[off1], s);
                s = fma(w2, xt[off2], s);
                s = fma(w3, xt[off3], s);
                a0[t] = fma(w4, xt[off4], a0[t] + s);
            }
        }
        if (NR == 2u) {
            device const uchar* blk = r1 + boff;
            const float d = read_f16(blk + 26u);
            const float d03 = d * mask03;
            const float d4 = d * mask4;
            ushort v = ushort(blk[byte_idx]);
            v *= 3u; const float w0 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w1 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w2 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w3 = float(int(v >> 8) - 1) * d03; v &= 0xffu;
            v *= 3u; const float w4 = float(int(v >> 8) - 1) * d4;
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 128u;
                float s = w0 * xt[off0];
                s = fma(w1, xt[off1], s);
                s = fma(w2, xt[off2], s);
                s = fma(w3, xt[off3], s);
                a1[t] = fma(w4, xt[off4], a1[t] + s);
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    mt_store_row<TB>(a0, out, p, row0, lane);
    if (NR == 2u) {
        mt_store_row<TB>(a1, out, p, row0 + 1u, lane);
    }
}

kernel void matmul_mt_ptq1_0(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    threadgroup float* tg_x              [[threadgroup(0)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (p.batch_size <= 4u) {
        matmul_mt_ptq1_0_impl<4u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else if (p.batch_size <= 8u) {
        matmul_mt_ptq1_0_impl<8u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else {
        matmul_mt_ptq1_0_impl<16u, 1u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    }
}

template<uint TB, uint NR>
inline void matmul_mt_q4_k_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    threadgroup float* tg_x,
    uint tg_id,
    uint tid,
    uint lane,
    uint sg_id
) {
    const uint row0 = (tg_id * 4u + sg_id) * NR;
    const uint r0_idx = min(row0, p.out_rows - 1u);
    const uint r1_idx = min(row0 + 1u, p.out_rows - 1u);
    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(r0_idx) * p.row_bytes;
    device const uchar* r1 = base + ulong(r1_idx) * p.row_bytes;
    const uint chunk = lane >> 3;
    const uint q4 = (lane & 7u) * 4u;
    const uint x_lo_off = chunk * 64u + q4;
    const uint x_hi_off = x_lo_off + 32u;
    const uint is = chunk * 2u;
    const ulong cols = ulong(p.in_cols);

    float a0[TB];
    float a1[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) { a0[t] = 0.0f; a1[t] = 0.0f; }

    for (uint b = 0u; b < p.n_blocks; ++b) {
        mt_load_tg_x_256<TB>(tg_x, x, cols, ulong(b) * 256ul, p.batch_size, tid);
        threadgroup_barrier(mem_flags::mem_threadgroup);

        const ulong boff = ulong(b) * 144ul;
        {
            device const uchar* blk = r0 + boff;
            const float d = read_f16(blk);
            const float dm = read_f16(blk + 2u);
            device const uchar* sc = blk + 4u;
            uint sc1, m1, sc2, m2;
            if (chunk < 2u) {
                sc1 = sc[is] & 63u;      m1 = sc[is + 4u] & 63u;
                sc2 = sc[is + 1u] & 63u; m2 = sc[is + 5u] & 63u;
            } else {
                sc1 = (sc[is + 4u] & 0x0fu) | ((sc[is - 4u] >> 6) << 4);
                m1  = (sc[is + 4u] >> 4)    | ((sc[is] >> 6) << 4);
                sc2 = (sc[is + 5u] & 0x0fu) | ((sc[is - 3u] >> 6) << 4);
                m2  = (sc[is + 5u] >> 4)    | ((sc[is + 1u] >> 6) << 4);
            }
            device const uchar* qp = blk + 16u + lane * 4u;
            const uchar q0 = qp[0], q1 = qp[1], q2 = qp[2], q3 = qp[3];
            const float4 wlo = (d * float(sc1)) * float4(q0 & 0x0fu, q1 & 0x0fu, q2 & 0x0fu, q3 & 0x0fu) - (dm * float(m1));
            const float4 whi = (d * float(sc2)) * float4(q0 >> 4,    q1 >> 4,    q2 >> 4,    q3 >> 4)    - (dm * float(m2));
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u;
                a0[t] += dot(wlo, *(threadgroup const float4*)(xt + x_lo_off))
                       + dot(whi, *(threadgroup const float4*)(xt + x_hi_off));
            }
        }
        if (NR == 2u) {
            device const uchar* blk = r1 + boff;
            const float d = read_f16(blk);
            const float dm = read_f16(blk + 2u);
            device const uchar* sc = blk + 4u;
            uint sc1, m1, sc2, m2;
            if (chunk < 2u) {
                sc1 = sc[is] & 63u;      m1 = sc[is + 4u] & 63u;
                sc2 = sc[is + 1u] & 63u; m2 = sc[is + 5u] & 63u;
            } else {
                sc1 = (sc[is + 4u] & 0x0fu) | ((sc[is - 4u] >> 6) << 4);
                m1  = (sc[is + 4u] >> 4)    | ((sc[is] >> 6) << 4);
                sc2 = (sc[is + 5u] & 0x0fu) | ((sc[is - 3u] >> 6) << 4);
                m2  = (sc[is + 5u] >> 4)    | ((sc[is + 1u] >> 6) << 4);
            }
            device const uchar* qp = blk + 16u + lane * 4u;
            const uchar q0 = qp[0], q1 = qp[1], q2 = qp[2], q3 = qp[3];
            const float4 wlo = (d * float(sc1)) * float4(q0 & 0x0fu, q1 & 0x0fu, q2 & 0x0fu, q3 & 0x0fu) - (dm * float(m1));
            const float4 whi = (d * float(sc2)) * float4(q0 >> 4,    q1 >> 4,    q2 >> 4,    q3 >> 4)    - (dm * float(m2));
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u;
                a1[t] += dot(wlo, *(threadgroup const float4*)(xt + x_lo_off))
                       + dot(whi, *(threadgroup const float4*)(xt + x_hi_off));
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    mt_store_row<TB>(a0, out, p, row0, lane);
    if (NR == 2u) {
        mt_store_row<TB>(a1, out, p, row0 + 1u, lane);
    }
}

kernel void matmul_mt_q4_k(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    threadgroup float* tg_x              [[threadgroup(0)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (p.batch_size <= 4u) {
        matmul_mt_q4_k_impl<4u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else if (p.batch_size <= 8u) {
        matmul_mt_q4_k_impl<8u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else {
        matmul_mt_q4_k_impl<16u, 1u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    }
}

template<uint TB, uint NR>
inline void matmul_mt_q5_k_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    threadgroup float* tg_x,
    uint tg_id,
    uint tid,
    uint lane,
    uint sg_id
) {
    const uint row0 = (tg_id * 4u + sg_id) * NR;
    const uint r0_idx = min(row0, p.out_rows - 1u);
    const uint r1_idx = min(row0 + 1u, p.out_rows - 1u);
    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(r0_idx) * p.row_bytes;
    device const uchar* r1 = base + ulong(r1_idx) * p.row_bytes;
    const uint chunk = lane >> 3;
    const uint q4 = (lane & 7u) * 4u;
    const uint x_lo_off = chunk * 64u + q4;
    const uint x_hi_off = x_lo_off + 32u;
    const uint is = chunk * 2u;
    const uchar u1 = uchar(1u << (2u * chunk));
    const uchar u2 = uchar(1u << (2u * chunk + 1u));
    const ulong cols = ulong(p.in_cols);

    float a0[TB];
    float a1[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) { a0[t] = 0.0f; a1[t] = 0.0f; }

    for (uint b = 0u; b < p.n_blocks; ++b) {
        mt_load_tg_x_256<TB>(tg_x, x, cols, ulong(b) * 256ul, p.batch_size, tid);
        threadgroup_barrier(mem_flags::mem_threadgroup);

        const ulong boff = ulong(b) * 176ul;
        {
            device const uchar* blk = r0 + boff;
            const float d = read_f16(blk);
            const float dm = read_f16(blk + 2u);
            device const uchar* sc = blk + 4u;
            uint sc1, m1, sc2, m2;
            if (chunk < 2u) {
                sc1 = sc[is] & 63u;      m1 = sc[is + 4u] & 63u;
                sc2 = sc[is + 1u] & 63u; m2 = sc[is + 5u] & 63u;
            } else {
                sc1 = (sc[is + 4u] & 0x0fu) | ((sc[is - 4u] >> 6) << 4);
                m1  = (sc[is + 4u] >> 4)    | ((sc[is] >> 6) << 4);
                sc2 = (sc[is + 5u] & 0x0fu) | ((sc[is - 3u] >> 6) << 4);
                m2  = (sc[is + 5u] >> 4)    | ((sc[is + 1u] >> 6) << 4);
            }
            device const uchar* qhp = blk + 16u + q4;
            device const uchar* qp = blk + 48u + lane * 4u;
            const uchar h0 = qhp[0], h1 = qhp[1], h2 = qhp[2], h3 = qhp[3];
            const uchar q0 = qp[0],  q1 = qp[1],  q2 = qp[2],  q3 = qp[3];
            const float4 vlo = float4(
                uint(q0 & 0x0fu) + (((h0 & u1) != 0u) ? 16u : 0u),
                uint(q1 & 0x0fu) + (((h1 & u1) != 0u) ? 16u : 0u),
                uint(q2 & 0x0fu) + (((h2 & u1) != 0u) ? 16u : 0u),
                uint(q3 & 0x0fu) + (((h3 & u1) != 0u) ? 16u : 0u)
            );
            const float4 vhi = float4(
                uint(q0 >> 4) + (((h0 & u2) != 0u) ? 16u : 0u),
                uint(q1 >> 4) + (((h1 & u2) != 0u) ? 16u : 0u),
                uint(q2 >> 4) + (((h2 & u2) != 0u) ? 16u : 0u),
                uint(q3 >> 4) + (((h3 & u2) != 0u) ? 16u : 0u)
            );
            const float4 wlo = (d * float(sc1)) * vlo - (dm * float(m1));
            const float4 whi = (d * float(sc2)) * vhi - (dm * float(m2));
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u;
                a0[t] += dot(wlo, *(threadgroup const float4*)(xt + x_lo_off))
                       + dot(whi, *(threadgroup const float4*)(xt + x_hi_off));
            }
        }
        if (NR == 2u) {
            device const uchar* blk = r1 + boff;
            const float d = read_f16(blk);
            const float dm = read_f16(blk + 2u);
            device const uchar* sc = blk + 4u;
            uint sc1, m1, sc2, m2;
            if (chunk < 2u) {
                sc1 = sc[is] & 63u;      m1 = sc[is + 4u] & 63u;
                sc2 = sc[is + 1u] & 63u; m2 = sc[is + 5u] & 63u;
            } else {
                sc1 = (sc[is + 4u] & 0x0fu) | ((sc[is - 4u] >> 6) << 4);
                m1  = (sc[is + 4u] >> 4)    | ((sc[is] >> 6) << 4);
                sc2 = (sc[is + 5u] & 0x0fu) | ((sc[is - 3u] >> 6) << 4);
                m2  = (sc[is + 5u] >> 4)    | ((sc[is + 1u] >> 6) << 4);
            }
            device const uchar* qhp = blk + 16u + q4;
            device const uchar* qp = blk + 48u + lane * 4u;
            const uchar h0 = qhp[0], h1 = qhp[1], h2 = qhp[2], h3 = qhp[3];
            const uchar q0 = qp[0],  q1 = qp[1],  q2 = qp[2],  q3 = qp[3];
            const float4 vlo = float4(
                uint(q0 & 0x0fu) + (((h0 & u1) != 0u) ? 16u : 0u),
                uint(q1 & 0x0fu) + (((h1 & u1) != 0u) ? 16u : 0u),
                uint(q2 & 0x0fu) + (((h2 & u1) != 0u) ? 16u : 0u),
                uint(q3 & 0x0fu) + (((h3 & u1) != 0u) ? 16u : 0u)
            );
            const float4 vhi = float4(
                uint(q0 >> 4) + (((h0 & u2) != 0u) ? 16u : 0u),
                uint(q1 >> 4) + (((h1 & u2) != 0u) ? 16u : 0u),
                uint(q2 >> 4) + (((h2 & u2) != 0u) ? 16u : 0u),
                uint(q3 >> 4) + (((h3 & u2) != 0u) ? 16u : 0u)
            );
            const float4 wlo = (d * float(sc1)) * vlo - (dm * float(m1));
            const float4 whi = (d * float(sc2)) * vhi - (dm * float(m2));
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u;
                a1[t] += dot(wlo, *(threadgroup const float4*)(xt + x_lo_off))
                       + dot(whi, *(threadgroup const float4*)(xt + x_hi_off));
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    mt_store_row<TB>(a0, out, p, row0, lane);
    if (NR == 2u) {
        mt_store_row<TB>(a1, out, p, row0 + 1u, lane);
    }
}

kernel void matmul_mt_q5_k(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    threadgroup float* tg_x              [[threadgroup(0)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (p.batch_size <= 4u) {
        matmul_mt_q5_k_impl<4u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else if (p.batch_size <= 8u) {
        matmul_mt_q5_k_impl<8u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else {
        matmul_mt_q5_k_impl<16u, 1u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    }
}

template<uint TB, uint NR>
inline void matmul_mt_q6_k_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    threadgroup float* tg_x,
    uint tg_id,
    uint tid,
    uint lane,
    uint sg_id
) {
    const uint row0 = (tg_id * 4u + sg_id) * NR;
    const uint r0_idx = min(row0, p.out_rows - 1u);
    const uint r1_idx = min(row0 + 1u, p.out_rows - 1u);
    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(r0_idx) * p.row_bytes;
    device const uchar* r1 = base + ulong(r1_idx) * p.row_bytes;
    const uint is = lane >> 4;
    const ulong cols = ulong(p.in_cols);

    float a0[TB];
    float a1[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) { a0[t] = 0.0f; a1[t] = 0.0f; }

    for (uint b = 0u; b < p.n_blocks; ++b) {
        mt_load_tg_x_256<TB>(tg_x, x, cols, ulong(b) * 256ul, p.batch_size, tid);
        threadgroup_barrier(mem_flags::mem_threadgroup);

        const ulong boff = ulong(b) * 210ul;
        device const uchar* b0 = r0 + boff;
        const float d0 = read_f16(b0 + 208u);
        device const uchar* b1 = r1 + boff;
        const float d1 = (NR == 2u) ? read_f16(b1 + 208u) : 0.0f;

        for (uint hidx = 0u; hidx < 2u; ++hidx) {
            const uint y_off = hidx * 128u + lane;
            {
                device const uchar* ql = b0 + hidx * 64u;
                device const uchar* qh = b0 + 128u + hidx * 32u;
                device const uchar* sc = b0 + 192u + hidx * 8u;
                const uchar ql_a = ql[lane];
                const uchar ql_b = ql[lane + 32u];
                const uchar qh_v = qh[lane];
                const float w0 = d0 * float(char(sc[is]))      * float(int((ql_a & 0x0fu) | ((qh_v & 0x03u) << 4)) - 32);
                const float w1 = d0 * float(char(sc[is + 2u])) * float(int((ql_b & 0x0fu) | (((qh_v >> 2) & 0x03u) << 4)) - 32);
                const float w2 = d0 * float(char(sc[is + 4u])) * float(int((ql_a >> 4)    | (((qh_v >> 4) & 0x03u) << 4)) - 32);
                const float w3 = d0 * float(char(sc[is + 6u])) * float(int((ql_b >> 4)    | (((qh_v >> 6) & 0x03u) << 4)) - 32);
                #pragma unroll
                for (uint t = 0u; t < TB; ++t) {
                    threadgroup const float* xt = tg_x + t * 256u + y_off;
                    float s = w0 * xt[0];
                    s = fma(w1, xt[32], s);
                    s = fma(w2, xt[64], s);
                    a0[t] = fma(w3, xt[96], a0[t] + s);
                }
            }
            if (NR == 2u) {
                device const uchar* ql = b1 + hidx * 64u;
                device const uchar* qh = b1 + 128u + hidx * 32u;
                device const uchar* sc = b1 + 192u + hidx * 8u;
                const uchar ql_a = ql[lane];
                const uchar ql_b = ql[lane + 32u];
                const uchar qh_v = qh[lane];
                const float w0 = d1 * float(char(sc[is]))      * float(int((ql_a & 0x0fu) | ((qh_v & 0x03u) << 4)) - 32);
                const float w1 = d1 * float(char(sc[is + 2u])) * float(int((ql_b & 0x0fu) | (((qh_v >> 2) & 0x03u) << 4)) - 32);
                const float w2 = d1 * float(char(sc[is + 4u])) * float(int((ql_a >> 4)    | (((qh_v >> 4) & 0x03u) << 4)) - 32);
                const float w3 = d1 * float(char(sc[is + 6u])) * float(int((ql_b >> 4)    | (((qh_v >> 6) & 0x03u) << 4)) - 32);
                #pragma unroll
                for (uint t = 0u; t < TB; ++t) {
                    threadgroup const float* xt = tg_x + t * 256u + y_off;
                    float s = w0 * xt[0];
                    s = fma(w1, xt[32], s);
                    s = fma(w2, xt[64], s);
                    a1[t] = fma(w3, xt[96], a1[t] + s);
                }
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    mt_store_row<TB>(a0, out, p, row0, lane);
    if (NR == 2u) {
        mt_store_row<TB>(a1, out, p, row0 + 1u, lane);
    }
}

kernel void matmul_mt_q6_k(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    threadgroup float* tg_x              [[threadgroup(0)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (p.batch_size <= 4u) {
        matmul_mt_q6_k_impl<4u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else if (p.batch_size <= 8u) {
        matmul_mt_q6_k_impl<8u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else {
        matmul_mt_q6_k_impl<16u, 1u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    }
}

template<uint TB, uint NR>
inline void matmul_mt_iq4_xs_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    threadgroup float* tg_x,
    uint tg_id,
    uint tid,
    uint lane,
    uint sg_id
) {
    const uint row0 = (tg_id * 4u + sg_id) * NR;
    const uint r0_idx = min(row0, p.out_rows - 1u);
    const uint r1_idx = min(row0 + 1u, p.out_rows - 1u);
    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(r0_idx) * p.row_bytes;
    device const uchar* r1 = base + ulong(r1_idx) * p.row_bytes;
    const uint ib = lane >> 2;
    const uint q4 = (lane & 3u) * 4u;
    const uint x_lo_off = ib * 32u + q4;
    const uint x_hi_off = x_lo_off + 16u;
    const ulong cols = ulong(p.in_cols);
    const bool aligned4 = ((ulong(base) & 3ul) == 0ul) && ((p.row_bytes & 3u) == 0u);

    float a0[TB];
    float a1[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) { a0[t] = 0.0f; a1[t] = 0.0f; }

    for (uint b = 0u; b < p.n_blocks; ++b) {
        mt_load_tg_x_256<TB>(tg_x, x, cols, ulong(b) * 256ul, p.batch_size, tid);
        threadgroup_barrier(mem_flags::mem_threadgroup);

        const ulong boff = ulong(b) * 136ul;
        {
            device const uchar* blk = r0 + boff;
            float d;
            uint sh, ls, q0, q1, q2, q3;
            if (aligned4) {
                const uint h0 = *(device const uint*)(blk);
                const uint h1 = *(device const uint*)(blk + 4u);
                d = float(as_type<half>(ushort(h0 & 0xffffu)));
                sh = h0 >> 16;
                ls = ((h1 >> (4u * ib)) & 0x0fu) | (((sh >> (2u * ib)) & 3u) << 4);
                const uint qw = *(device const uint*)(blk + 8u + lane * 4u);
                q0 = qw & 0xffu; q1 = (qw >> 8) & 0xffu; q2 = (qw >> 16) & 0xffu; q3 = qw >> 24;
            } else {
                d = read_f16(blk);
                sh = uint(read_u16(blk + 2u));
                ls = uint((blk[4u + (ib >> 1)] >> (4u * (ib & 1u))) & 0x0fu)
                   | (((sh >> (2u * ib)) & 3u) << 4);
                device const uchar* qp = blk + 8u + lane * 4u;
                q0 = qp[0]; q1 = qp[1]; q2 = qp[2]; q3 = qp[3];
            }
            const float dl = d * float(int(ls) - 32);
            const float4 wlo = dl * float4(
                KVALUES_IQ4NL[q0 & 0x0fu], KVALUES_IQ4NL[q1 & 0x0fu],
                KVALUES_IQ4NL[q2 & 0x0fu], KVALUES_IQ4NL[q3 & 0x0fu]
            );
            const float4 whi = dl * float4(
                KVALUES_IQ4NL[q0 >> 4], KVALUES_IQ4NL[q1 >> 4],
                KVALUES_IQ4NL[q2 >> 4], KVALUES_IQ4NL[q3 >> 4]
            );
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u;
                a0[t] += dot(wlo, *(threadgroup const float4*)(xt + x_lo_off))
                       + dot(whi, *(threadgroup const float4*)(xt + x_hi_off));
            }
        }
        if (NR == 2u) {
            device const uchar* blk = r1 + boff;
            float d;
            uint sh, ls, q0, q1, q2, q3;
            if (aligned4) {
                const uint h0 = *(device const uint*)(blk);
                const uint h1 = *(device const uint*)(blk + 4u);
                d = float(as_type<half>(ushort(h0 & 0xffffu)));
                sh = h0 >> 16;
                ls = ((h1 >> (4u * ib)) & 0x0fu) | (((sh >> (2u * ib)) & 3u) << 4);
                const uint qw = *(device const uint*)(blk + 8u + lane * 4u);
                q0 = qw & 0xffu; q1 = (qw >> 8) & 0xffu; q2 = (qw >> 16) & 0xffu; q3 = qw >> 24;
            } else {
                d = read_f16(blk);
                sh = uint(read_u16(blk + 2u));
                ls = uint((blk[4u + (ib >> 1)] >> (4u * (ib & 1u))) & 0x0fu)
                   | (((sh >> (2u * ib)) & 3u) << 4);
                device const uchar* qp = blk + 8u + lane * 4u;
                q0 = qp[0]; q1 = qp[1]; q2 = qp[2]; q3 = qp[3];
            }
            const float dl = d * float(int(ls) - 32);
            const float4 wlo = dl * float4(
                KVALUES_IQ4NL[q0 & 0x0fu], KVALUES_IQ4NL[q1 & 0x0fu],
                KVALUES_IQ4NL[q2 & 0x0fu], KVALUES_IQ4NL[q3 & 0x0fu]
            );
            const float4 whi = dl * float4(
                KVALUES_IQ4NL[q0 >> 4], KVALUES_IQ4NL[q1 >> 4],
                KVALUES_IQ4NL[q2 >> 4], KVALUES_IQ4NL[q3 >> 4]
            );
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u;
                a1[t] += dot(wlo, *(threadgroup const float4*)(xt + x_lo_off))
                       + dot(whi, *(threadgroup const float4*)(xt + x_hi_off));
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    mt_store_row<TB>(a0, out, p, row0, lane);
    if (NR == 2u) {
        mt_store_row<TB>(a1, out, p, row0 + 1u, lane);
    }
}

kernel void matmul_mt_iq4_xs(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    threadgroup float* tg_x              [[threadgroup(0)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (p.batch_size <= 4u) {
        matmul_mt_iq4_xs_impl<4u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else if (p.batch_size <= 8u) {
        matmul_mt_iq4_xs_impl<8u, 2u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    } else {
        matmul_mt_iq4_xs_impl<16u, 1u>(weights, x, out, p, tg_x, tg_id, tid, lane, sg_id);
    }
}

template<uint TB, uint NR>
inline void matmul_mt_iq3_s_impl(
    device const uchar* weights,
    device const float* x,
    device float* out,
    constant MatvecMultiTokenParams& p,
    constant uint* iq3s_grid,
    threadgroup float* tg_x,
    uint tg_id,
    uint tid,
    uint lane,
    uint sg_id
) {
    const uint row0 = (tg_id * 4u + sg_id) * NR;
    const uint r0_idx = min(row0, p.out_rows - 1u);
    const uint r1_idx = min(row0 + 1u, p.out_rows - 1u);
    device const uchar* base = weights + p.weight_byte_offset;
    device const uchar* r0 = base + ulong(r0_idx) * p.row_bytes;
    device const uchar* r1 = base + ulong(r1_idx) * p.row_bytes;
    const uint ib32 = lane >> 2;
    const uint l = lane & 3u;
    const uint x_off = lane * 8u;
    const ulong cols = ulong(p.in_cols);

    float a0[TB];
    float a1[TB];
    #pragma unroll
    for (uint t = 0u; t < TB; ++t) { a0[t] = 0.0f; a1[t] = 0.0f; }

    for (uint b = 0u; b < p.n_blocks; ++b) {
        mt_load_tg_x_256<TB>(tg_x, x, cols, ulong(b) * 256ul, p.batch_size, tid);
        threadgroup_barrier(mem_flags::mem_threadgroup);

        const ulong boff = ulong(b) * 110ul;
        {
            device const uchar* blk = r0 + boff;
            const float d = read_f16(blk);
            const uchar sc_b = blk[106u + (ib32 >> 1)];
            const uint sc = ((ib32 & 1u) == 0u) ? (sc_b & 0x0fu) : (sc_b >> 4);
            const float db = d * float(1u + 2u * sc);
            const uint qh = uint(blk[66u + ib32]);
            const uint idx1 = uint(blk[2u + 2u * lane])      | ((qh << (8u - 2u * l)) & 256u);
            const uint idx2 = uint(blk[2u + 2u * lane + 1u]) | ((qh << (7u - 2u * l)) & 256u);
            const uint sig = uint(blk[74u + lane]);
            const uint g1 = iq3s_grid[idx1];
            const uint g2 = iq3s_grid[idx2];
            const float4 wlo = db * float4(
                float(g1 & 0xffu)         * (((sig & 0x01u) != 0u) ? -1.0f : 1.0f),
                float((g1 >> 8)  & 0xffu) * (((sig & 0x02u) != 0u) ? -1.0f : 1.0f),
                float((g1 >> 16) & 0xffu) * (((sig & 0x04u) != 0u) ? -1.0f : 1.0f),
                float((g1 >> 24) & 0xffu) * (((sig & 0x08u) != 0u) ? -1.0f : 1.0f)
            );
            const float4 whi = db * float4(
                float(g2 & 0xffu)         * (((sig & 0x10u) != 0u) ? -1.0f : 1.0f),
                float((g2 >> 8)  & 0xffu) * (((sig & 0x20u) != 0u) ? -1.0f : 1.0f),
                float((g2 >> 16) & 0xffu) * (((sig & 0x40u) != 0u) ? -1.0f : 1.0f),
                float((g2 >> 24) & 0xffu) * (((sig & 0x80u) != 0u) ? -1.0f : 1.0f)
            );
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u + x_off;
                a0[t] += dot(wlo, *(threadgroup const float4*)xt)
                       + dot(whi, *(threadgroup const float4*)(xt + 4));
            }
        }
        if (NR == 2u) {
            device const uchar* blk = r1 + boff;
            const float d = read_f16(blk);
            const uchar sc_b = blk[106u + (ib32 >> 1)];
            const uint sc = ((ib32 & 1u) == 0u) ? (sc_b & 0x0fu) : (sc_b >> 4);
            const float db = d * float(1u + 2u * sc);
            const uint qh = uint(blk[66u + ib32]);
            const uint idx1 = uint(blk[2u + 2u * lane])      | ((qh << (8u - 2u * l)) & 256u);
            const uint idx2 = uint(blk[2u + 2u * lane + 1u]) | ((qh << (7u - 2u * l)) & 256u);
            const uint sig = uint(blk[74u + lane]);
            const uint g1 = iq3s_grid[idx1];
            const uint g2 = iq3s_grid[idx2];
            const float4 wlo = db * float4(
                float(g1 & 0xffu)         * (((sig & 0x01u) != 0u) ? -1.0f : 1.0f),
                float((g1 >> 8)  & 0xffu) * (((sig & 0x02u) != 0u) ? -1.0f : 1.0f),
                float((g1 >> 16) & 0xffu) * (((sig & 0x04u) != 0u) ? -1.0f : 1.0f),
                float((g1 >> 24) & 0xffu) * (((sig & 0x08u) != 0u) ? -1.0f : 1.0f)
            );
            const float4 whi = db * float4(
                float(g2 & 0xffu)         * (((sig & 0x10u) != 0u) ? -1.0f : 1.0f),
                float((g2 >> 8)  & 0xffu) * (((sig & 0x20u) != 0u) ? -1.0f : 1.0f),
                float((g2 >> 16) & 0xffu) * (((sig & 0x40u) != 0u) ? -1.0f : 1.0f),
                float((g2 >> 24) & 0xffu) * (((sig & 0x80u) != 0u) ? -1.0f : 1.0f)
            );
            #pragma unroll
            for (uint t = 0u; t < TB; ++t) {
                threadgroup const float* xt = tg_x + t * 256u + x_off;
                a1[t] += dot(wlo, *(threadgroup const float4*)xt)
                       + dot(whi, *(threadgroup const float4*)(xt + 4));
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    mt_store_row<TB>(a0, out, p, row0, lane);
    if (NR == 2u) {
        mt_store_row<TB>(a1, out, p, row0 + 1u, lane);
    }
}

kernel void matmul_mt_iq3_s(
    device const uchar* weights          [[buffer(0)]],
    device const float* x                [[buffer(1)]],
    device float* out                    [[buffer(2)]],
    constant MatvecMultiTokenParams& p   [[buffer(3)]],
    constant uint* iq3s_grid             [[buffer(4)]],
    threadgroup float* tg_x              [[threadgroup(0)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid   [[thread_index_in_threadgroup]],
    uint lane  [[thread_index_in_simdgroup]],
    uint sg_id [[simdgroup_index_in_threadgroup]]
) {
    if (p.batch_size <= 4u) {
        matmul_mt_iq3_s_impl<4u, 2u>(weights, x, out, p, iq3s_grid, tg_x, tg_id, tid, lane, sg_id);
    } else if (p.batch_size <= 8u) {
        matmul_mt_iq3_s_impl<8u, 2u>(weights, x, out, p, iq3s_grid, tg_x, tg_id, tid, lane, sg_id);
    } else {
        matmul_mt_iq3_s_impl<16u, 1u>(weights, x, out, p, iq3s_grid, tg_x, tg_id, tid, lane, sg_id);
    }
}
"#;
}

// ============================================================================
// Non-Apple Stub: Honest `Unavailable` Implementation (Zero Platform Link Errors)
// ============================================================================

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
mod imp {
    use anyhow::{bail, Result};

    use super::{MetalDeviceInfo, MetalMatvecJob, MetalPod};
    use crate::engine::gguf_preflight::GgmlType;

    const UNAVAILABLE_MSG: &str =
        "Apple Metal GPU compute backend is unavailable on this platform (requires macOS or iOS)";

    /// Non-macOS placeholder for a Metal shared buffer (never constructed).
    pub struct MetalBuffer {
        _private: (),
    }

    impl MetalBuffer {
        #[inline]
        pub fn byte_len(&self) -> usize {
            0
        }

        #[inline]
        pub fn is_zero_copy(&self) -> bool {
            false
        }

        #[inline]
        pub fn as_bytes(&self) -> &[u8] {
            &[]
        }

        #[inline]
        pub fn as_bytes_mut(&mut self) -> Result<&mut [u8]> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn as_slice<T: MetalPod>(&self) -> Result<&[T]> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn as_mut_slice<T: MetalPod>(&mut self) -> Result<&mut [T]> {
            bail!("{UNAVAILABLE_MSG}")
        }
    }

    /// Non-macOS placeholder for a Metal weight region (never constructed).
    pub struct MetalWeightRegion {
        _private: (),
    }

    impl MetalWeightRegion {
        #[inline]
        pub fn byte_len(&self) -> usize {
            0
        }

        #[inline]
        pub fn is_zero_copy(&self) -> bool {
            false
        }

        #[inline]
        pub fn chunk_count(&self) -> usize {
            0
        }

        #[inline]
        pub fn page_size(&self) -> usize {
            4096
        }
    }

    /// Non-macOS placeholder for a Metal batch command encoder (never constructed).
    pub struct MetalBatchEncoder<'a> {
        _marker: std::marker::PhantomData<&'a ()>,
    }

    impl MetalBatchEncoder<'_> {
        #[inline]
        pub fn dispatch_count(&self) -> usize {
            0
        }

        pub fn memory_barrier(&mut self) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_matvec_quant(
            &mut self,
            _qtype: GgmlType,
            _region: &MetalWeightRegion,
            _weight_byte_offset: usize,
            _out_rows: usize,
            _in_cols: usize,
            _x: &MetalBuffer,
            _x_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm(
            &mut self,
            _x: &MetalBuffer,
            _x_byte_offset: usize,
            _weight: &MetalBuffer,
            _weight_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _dim: usize,
            _eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm_region_batch(
            &mut self,
            _x: &MetalBuffer,
            _x_byte_offset: usize,
            _weight_region: &MetalWeightRegion,
            _weight_byte_offset: usize,
            _weight_qtype: GgmlType,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _dim: usize,
            _batch_size: usize,
            _eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm_region(
            &mut self,
            _x: &MetalBuffer,
            _x_byte_offset: usize,
            _weight_region: &MetalWeightRegion,
            _weight_byte_offset: usize,
            _weight_qtype: GgmlType,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _dim: usize,
            _eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_rmsnorm_unit_offset_region(
            &mut self,
            _x: &MetalBuffer,
            _x_byte_offset: usize,
            _weight_region: &MetalWeightRegion,
            _weight_byte_offset: usize,
            _weight_qtype: GgmlType,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _dim: usize,
            _eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn encode_vec_scale_inplace(
            &mut self,
            _buf: &MetalBuffer,
            _byte_offset: usize,
            _len: usize,
            _scale: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_scale_and_add_residual(
            &mut self,
            _dst: &MetalBuffer,
            _dst_byte_offset: usize,
            _src: &MetalBuffer,
            _src_byte_offset: usize,
            _len: usize,
            _scale: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn encode_logit_softcap(
            &mut self,
            _logits: &MetalBuffer,
            _logits_byte_offset: usize,
            _len: usize,
            _cap: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn encode_vec_add(
            &mut self,
            _dst: &MetalBuffer,
            _dst_off_f32: usize,
            _src: &MetalBuffer,
            _src_off_f32: usize,
            _len: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn encode_vec_copy(
            &mut self,
            _dst: &MetalBuffer,
            _dst_off_f32: usize,
            _src: &MetalBuffer,
            _src_off_f32: usize,
            _len: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_silu_mul(
            &mut self,
            _gate: &MetalBuffer,
            _gate_byte_offset: usize,
            _up: &MetalBuffer,
            _up_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _dim: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_geglu_mul(
            &mut self,
            _gate: &MetalBuffer,
            _gate_byte_offset: usize,
            _up: &MetalBuffer,
            _up_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _dim: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn encode_prism_hadamard_inplace(
            &mut self,
            _data: &MetalBuffer,
            _data_byte_offset: usize,
            _signs: Option<(&MetalBuffer, usize)>,
            _dim: usize,
            _block_size: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_gdn_conv1d_silu(
            &mut self,
            _qkv_in: &MetalBuffer,
            _qkv_in_byte_offset: usize,
            _qkv_out: &MetalBuffer,
            _qkv_out_byte_offset: usize,
            _conv_state: &MetalBuffer,
            _conv_state_byte_offset: usize,
            _conv_weight_region: &MetalWeightRegion,
            _conv_weight_byte_offset: usize,
            _conv_weight_qtype: GgmlType,
            _conv_cursor: u32,
            _conv_channels: usize,
            _kernel_len: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_gdn_recurrent_step(
            &mut self,
            _qkv: &MetalBuffer,
            _qkv_byte_offset: usize,
            _gate: &MetalBuffer,
            _gate_byte_offset: usize,
            _alpha: &MetalBuffer,
            _alpha_byte_offset: usize,
            _beta: &MetalBuffer,
            _beta_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _ssm_a_byte_offset: usize,
            _ssm_a_qtype: GgmlType,
            _ssm_dt_bias_byte_offset: usize,
            _ssm_dt_bias_qtype: GgmlType,
            _ssm_norm_byte_offset: usize,
            _ssm_norm_qtype: GgmlType,
            _state: &MetalBuffer,
            _state_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _num_k_heads: usize,
            _num_v_heads: usize,
            _key_dim: usize,
            _val_dim: usize,
            _rms_eps: f32,
            _gdn_v_grouped: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_qkv_prep_and_kv_write(
            &mut self,
            _q_full: &MetalBuffer,
            _q_full_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _n_head: usize,
            _n_kv_heads: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_freq_base: f32,
            _pos: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_decode(
            &mut self,
            _q_full: &MetalBuffer,
            _q_full_byte_offset: usize,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_kv_heads: usize,
            _head_dim: usize,
            _pos: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_step(
            &mut self,
            _q_full: &MetalBuffer,
            _q_full_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_kv_heads: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_freq_base: f32,
            _pos: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_f16(
            &mut self,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _start_pos: usize,
            _end_pos: usize,
            _kv_capacity: usize,
            _scale: f32,
            _logit_softcap: f32,
            _has_gate: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_kv_write_q4_rot(
            &mut self,
            _k_cur: &MetalBuffer,
            _k_cur_byte_offset: usize,
            _v_cur: &MetalBuffer,
            _v_cur_byte_offset: usize,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _pos: usize,
            _kv_capacity: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_qkv_prep_and_kv_write_q4_rot(
            &mut self,
            _q_full: &MetalBuffer,
            _q_full_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _n_head: usize,
            _n_kv_heads: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_freq_base: f32,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_q4_rot(
            &mut self,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _start_pos: usize,
            _end_pos: usize,
            _kv_capacity: usize,
            _scale: f32,
            _logit_softcap: f32,
            _has_gate: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_turboquant_k3v2(
            &mut self,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k_cache_tq: &MetalBuffer,
            _k_cache_tq_byte_offset: usize,
            _v_cache_q2: &MetalBuffer,
            _v_cache_q2_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _start_pos: usize,
            _end_pos: usize,
            _kv_capacity: usize,
            _scale: f32,
            _logit_softcap: f32,
            _has_gate: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_step_q4_rot(
            &mut self,
            _q_full: &MetalBuffer,
            _q_full_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_kv_heads: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_freq_base: f32,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_gemma3_qkv_prep_and_kv_write(
            &mut self,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_theta: f32,
            _rope_scaling_factor: f32,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
            _unit_offset_norm: bool,
            _use_q4_rot: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_shortconv_step(
            &mut self,
            _bcx: &MetalBuffer,
            _bcx_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _conv_state: &MetalBuffer,
            _conv_state_byte_offset: usize,
            _conv_weight_region: &MetalWeightRegion,
            _conv_weight_byte_offset: usize,
            _conv_weight_qtype: GgmlType,
            _conv_cursor: u32,
            _n_embd: usize,
            _l_cache: usize,
            _batch_size: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_qkv_prep_and_kv_write(
            &mut self,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _inv_freq: &MetalBuffer,
            _inv_freq_byte_offset: usize,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
            _use_q4_rot: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_kv_write_compressed(
            &mut self,
            _precision: crate::engine::kv_cache::KvPrecision,
            _k_cur: &MetalBuffer,
            _k_cur_byte_offset: usize,
            _v_cur: &MetalBuffer,
            _v_cur_byte_offset: usize,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _pos: usize,
            _kv_capacity: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_qkv_prep_and_kv_write_compressed(
            &mut self,
            _precision: crate::engine::kv_cache::KvPrecision,
            _q_full: &MetalBuffer,
            _q_full_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _n_head: usize,
            _n_kv_heads: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_freq_base: f32,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_flash_attn_decode_compressed(
            &mut self,
            _precision: crate::engine::kv_cache::KvPrecision,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _start_pos: usize,
            _end_pos: usize,
            _kv_capacity: usize,
            _scale: f32,
            _logit_softcap: f32,
            _has_gate: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_bonsai_full_attn_step_compressed(
            &mut self,
            _precision: crate::engine::kv_cache::KvPrecision,
            _q_full: &MetalBuffer,
            _q_full_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache_q4: &MetalBuffer,
            _k_cache_q4_byte_offset: usize,
            _v_cache_q4: &MetalBuffer,
            _v_cache_q4_byte_offset: usize,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _n_head: usize,
            _n_kv_heads: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_freq_base: f32,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_gemma3_qkv_prep_and_kv_write_precision(
            &mut self,
            _precision: crate::engine::kv_cache::KvPrecision,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _rope_theta: f32,
            _rope_scaling_factor: f32,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
            _unit_offset_norm: bool,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_qkv_prep_and_kv_write_precision(
            &mut self,
            _precision: crate::engine::kv_cache::KvPrecision,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _inv_freq: &MetalBuffer,
            _inv_freq_byte_offset: usize,
            _k_cache: &MetalBuffer,
            _k_cache_byte_offset: usize,
            _v_cache: &MetalBuffer,
            _v_cache_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
            &mut self,
            _q: &MetalBuffer,
            _q_byte_offset: usize,
            _k: &MetalBuffer,
            _k_byte_offset: usize,
            _v: &MetalBuffer,
            _v_byte_offset: usize,
            _weights_region: &MetalWeightRegion,
            _q_norm_byte_offset: usize,
            _q_norm_qtype: GgmlType,
            _k_norm_byte_offset: usize,
            _k_norm_qtype: GgmlType,
            _inv_freq: &MetalBuffer,
            _inv_freq_byte_offset: usize,
            _k_cache_tq: &MetalBuffer,
            _k_cache_tq_byte_offset: usize,
            _v_cache_q2: &MetalBuffer,
            _v_cache_q2_byte_offset: usize,
            _n_head: usize,
            _n_head_kv: usize,
            _head_dim: usize,
            _rope_dim: usize,
            _pos: usize,
            _kv_capacity: usize,
            _rms_eps: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_lfm3_head_sigmoid_gate_inplace(
            &mut self,
            _attn_out: &MetalBuffer,
            _attn_out_byte_offset: usize,
            _gate: &MetalBuffer,
            _gate_byte_offset: usize,
            _n_total_heads: usize,
            _head_dim: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_situ_glu_batch(
            &mut self,
            _gate_up: &MetalBuffer,
            _gate_up_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _k_used: usize,
            _inter_dim: usize,
            _situ_beta: f32,
            _situ_linear_beta: f32,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_moe_weighted_sum(
            &mut self,
            _expert_outs: &MetalBuffer,
            _expert_outs_byte_offset: usize,
            _routing_weights: &[f32],
            _shared_out: Option<(&MetalBuffer, usize)>,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
            _dim: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn encode_matvec_multi_token(
            &mut self,
            _qtype: GgmlType,
            _region: &MetalWeightRegion,
            _weight_byte_offset: usize,
            _out_rows: usize,
            _in_cols: usize,
            _batch_size: usize,
            _x: &MetalBuffer,
            _x_byte_offset: usize,
            _out: &MetalBuffer,
            _out_byte_offset: usize,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn commit_and_wait(self) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }
    }

    /// Honest non-macOS stub for the Apple Metal GPU compute backend.
    pub struct MetalComputeBackend {
        info: MetalDeviceInfo,
    }

    impl MetalComputeBackend {
        /// Always returns `false` on non-macOS targets.
        #[inline]
        pub fn is_available() -> bool {
            false
        }

        /// Returns `true` if the Metal MSL kernel set supports `qtype`.
        #[inline]
        pub fn supports_qtype(qtype: GgmlType) -> bool {
            super::supports_qtype(qtype)
        }

        /// Returns `true` if the Metal MSL kernel set has a fused weight-reusing
        /// multi-token prefill GEMM kernel for `qtype`.
        #[inline]
        pub fn supports_fused_multi_token(qtype: GgmlType) -> bool {
            super::supports_fused_multi_token(qtype)
        }

        /// Always returns an honest unavailable error on non-macOS targets.
        pub fn try_new() -> Result<Self> {
            bail!("{UNAVAILABLE_MSG}")
        }

        /// Always returns `None` on non-Apple targets.
        pub fn probe_recommended_working_set_mb() -> Option<u64> {
            None
        }

        #[inline]
        pub fn device_info(&self) -> &MetalDeviceInfo {
            &self.info
        }

        #[inline]
        pub fn simd_width(&self) -> u32 {
            0
        }

        pub fn alloc_shared_buffer(&self, _byte_len: usize) -> Result<MetalBuffer> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn alloc_shared_bytes(&self, _len: usize) -> Result<MetalBuffer> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn alloc_shared_f32(&self, _len: usize) -> Result<MetalBuffer> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn alloc_shared_f16(&self, _len: usize) -> Result<MetalBuffer> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn upload_f32(&self, _data: &[f32]) -> Result<MetalBuffer> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn upload_i32(&self, _data: &[i32]) -> Result<MetalBuffer> {
            bail!("{UNAVAILABLE_MSG}")
        }

        /// # Safety
        /// Always fails on non-macOS targets without dereferencing `base_ptr`.
        pub unsafe fn register_weight_slice(
            &self,
            _base_ptr: *const u8,
            _len: usize,
        ) -> Result<MetalWeightRegion> {
            bail!("{UNAVAILABLE_MSG}")
        }

        /// # Safety
        /// Always fails on non-macOS targets without dereferencing `base_ptr`.
        pub unsafe fn register_weight_mmap(
            &self,
            _base_ptr: *const u8,
            _len: usize,
        ) -> Result<MetalWeightRegion> {
            bail!("{UNAVAILABLE_MSG}")
        }

        /// # Safety
        /// Always fails on non-macOS targets without dereferencing `base_ptr`.
        pub unsafe fn register_weight_slice_checked(
            &self,
            _base_ptr: *const u8,
            _len: usize,
            _page_tail_mapped: bool,
        ) -> Result<MetalWeightRegion> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn register_weight_bytes_copied(&self, _data: &[u8]) -> Result<MetalWeightRegion> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn begin_batch(&self) -> Result<MetalBatchEncoder<'_>> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn begin_concurrent_batch(&self) -> Result<MetalBatchEncoder<'_>> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn matvec_quant(
            &self,
            _qtype: GgmlType,
            _region: &MetalWeightRegion,
            _byte_offset: usize,
            _out_rows: usize,
            _in_cols: usize,
            _x: &[f32],
            _out: &mut [f32],
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn matvec_quant_batch(&self, _jobs: &mut [MetalMatvecJob<'_>]) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        #[allow(clippy::too_many_arguments)]
        pub fn matvec_quant_multi_token(
            &self,
            _qtype: GgmlType,
            _region: &MetalWeightRegion,
            _byte_offset: usize,
            _out_rows: usize,
            _in_cols: usize,
            _batch_size: usize,
            _x: &[f32],
            _out: &mut [f32],
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn rmsnorm(
            &self,
            _x: &[f32],
            _weight: &[f32],
            _eps: f32,
            _out: &mut [f32],
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn silu_mul(&self, _gate: &[f32], _up: &[f32], _out: &mut [f32]) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn geglu_mul(&self, _gate: &[f32], _up: &[f32], _out: &mut [f32]) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }

        pub fn prism_hadamard_inplace(
            &self,
            _data: &mut [f32],
            _block_size: usize,
            _signs: Option<&[i32]>,
        ) -> Result<()> {
            bail!("{UNAVAILABLE_MSG}")
        }
    }
}

pub use imp::{MetalBatchEncoder, MetalBuffer, MetalComputeBackend, MetalWeightRegion};

// ============================================================================
// Comprehensive Unit Tests (Live Apple Silicon Metal + Cross-Platform Checks)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_qtype_and_validation_invariants() {
        for qtype in [
            GgmlType::F32,
            GgmlType::F16,
            GgmlType::Bf16,
            GgmlType::Q8_0,
            GgmlType::Q4_0,
            GgmlType::Q2_0,
            GgmlType::Q1_0,
            GgmlType::Ptq1_0,
            GgmlType::Q2K,
            GgmlType::Q3K,
            GgmlType::Q4K,
            GgmlType::Q5K,
            GgmlType::Q6K,
            GgmlType::Iq4Nl,
            GgmlType::Iq4Xs,
            GgmlType::Iq3S,
            GgmlType::Iq2Xxs,
            GgmlType::Iq2Xs,
            GgmlType::Iq2S,
            GgmlType::Iq3Xxs,
            GgmlType::Iq1S,
            GgmlType::Iq1M,
        ] {
            assert!(
                supports_qtype(qtype) && MetalComputeBackend::supports_qtype(qtype),
                "expected Metal backend to support {}",
                qtype.name()
            );
            let rb = metal_row_byte_size(qtype, 256).expect("row byte size for 256 cols");
            assert!(rb > 0);
            assert!(validate_matvec_geometry(qtype, rb * 4, 0, 4, 256, 256, 4).is_ok());
        }
        assert!(!supports_qtype(GgmlType::Unknown(999)));
        assert!(validate_matvec_geometry(GgmlType::Q4K, 10, 0, 4, 256, 256, 4).is_err());
        assert!(validate_rmsnorm(0, 0, 0, 1e-6).is_err());
        assert!(validate_rmsnorm(16, 16, 16, 0.0).is_err());
        assert!(validate_gate_mul(0, 0, 0, "silu_mul").is_err());
        assert!(validate_gate_mul(16, 8, 16, "geglu_mul").is_err());
        assert!(validate_hadamard(128, 2, None, 32_768).is_err());
        assert!(validate_hadamard(4, 4, None, 0).is_err());
        assert!(validate_hadamard(4, 4, None, 16_384).is_ok());
        assert!(validate_hadamard(128, 128, None, 16_384).is_ok());
        assert!(validate_hadamard(8192, 8192, None, 0).is_err());
        assert!(validate_hadamard(8192, 8192, None, 16_384).is_err());
        assert!(validate_hadamard(8192, 8192, None, 32_768).is_ok());
        assert!(validate_hadamard(16_384, 16_384, None, 32_768).is_err());
        assert!(validate_hadamard(16_384, 16_384, None, 65_536).is_ok());
        assert!(validate_hadamard(128, 100, None, 32_768).is_err());
        assert!(validate_hadamard(130, 128, None, 32_768).is_err());
        assert!(validate_hadamard(128, 128, Some(64), 32_768).is_err());
        assert!(validate_device_max_tg_mem_bytes(0, "unmeasured").is_err());
        assert!(validate_device_max_tg_mem_bytes(16_383, "below_floor").is_err());
        assert_eq!(
            validate_device_max_tg_mem_bytes(16_384, "min_floor").unwrap(),
            16_384
        );
        assert_eq!(
            validate_device_max_tg_mem_bytes(32_768, "apple7").unwrap(),
            32_768
        );
        assert!(align_tg_mem_bytes(8, 0).is_err());
        assert_eq!(align_tg_mem_bytes(8, 32_768).unwrap(), 16);
        assert_eq!(align_tg_mem_bytes(72, 32_768).unwrap(), 80);
        assert_eq!(align_tg_mem_bytes(88, 32_768).unwrap(), 96);
        assert_eq!(align_tg_mem_bytes(32_768, 32_768).unwrap(), 32_768);
        assert!(align_tg_mem_bytes(32_769, 32_768).is_err());
        assert_eq!(align_tg_mem_bytes(49_152, 65_536).unwrap(), 49_152);
        assert_eq!(align_tg_mem_bytes(65_536, 65_536).unwrap(), 65_536);
        assert!(align_tg_mem_bytes(65_537, 65_536).is_err());
        assert_eq!(
            validate_gdn_recurrent(1, 1, 1, 1, 1e-6, 32_768).unwrap() % 16,
            0
        );
        assert!(validate_gdn_recurrent(1, 1, 1, 1, 1e-6, 0).is_err());

        fn assert_metal_pod<T: MetalPod>() {}
        assert_metal_pod::<u8>();
        assert_metal_pod::<i8>();
        assert_metal_pod::<u16>();
        assert_metal_pod::<i16>();
        assert_metal_pod::<u32>();
        assert_metal_pod::<i32>();
        assert_metal_pod::<u64>();
        assert_metal_pod::<i64>();
        assert_metal_pod::<f32>();
        assert_metal_pod::<f64>();

        for qtype in [
            GgmlType::F32,
            GgmlType::F16,
            GgmlType::Bf16,
            GgmlType::Q8_0,
            GgmlType::Q4_0,
            GgmlType::Q4K,
            GgmlType::Q5K,
            GgmlType::Q6K,
            GgmlType::Iq4Nl,
            GgmlType::Iq4Xs,
            GgmlType::Iq3S,
            GgmlType::Ptq1_0,
        ] {
            assert!(
                supports_fused_multi_token(qtype)
                    && MetalComputeBackend::supports_fused_multi_token(qtype),
                "expected fused multi-token kernel for {}",
                qtype.name()
            );
        }
        assert!(!supports_fused_multi_token(GgmlType::Q2K));
        assert!(!supports_fused_multi_token(GgmlType::Iq1S));
        assert!(validate_dense_scalar_qtype(GgmlType::F32, "test").is_ok());
        assert!(validate_dense_scalar_qtype(GgmlType::F16, "test").is_ok());
        assert!(validate_dense_scalar_qtype(GgmlType::Bf16, "test").is_ok());
        assert!(validate_dense_scalar_qtype(GgmlType::Q8_0, "test").is_err());
        assert!(validate_gdn_conv1d(10240, 4, 2).is_ok());
        assert!(validate_gdn_conv1d(10240, 4, 3).is_err());
        assert!(validate_gdn_conv1d(10240, 1, 0).is_ok());
        assert!(validate_gdn_conv1d(10240, 1, 1).is_err());
        assert!(validate_gdn_recurrent(16, 48, 128, 128, 1e-6, 32_768).is_ok());
        assert!(validate_gdn_recurrent(16, 48, 128, 128, 1e-6, 0).is_err());
        assert!(validate_gdn_recurrent(16, 47, 128, 128, 1e-6, 32_768).is_err());
        assert!(validate_bonsai_full_attn(24, 4, 256, 64, 10_000_000.0, 1e-6).is_ok());
        assert!(validate_bonsai_full_attn(24, 5, 256, 64, 10_000_000.0, 1e-6).is_err());
        assert!(validate_bonsai_full_attn(24, 4, 256, 65, 10_000_000.0, 1e-6).is_err());
        assert!(validate_situ_glu_batch(8, 1152, 4.0, 25.0).is_ok());
        assert!(validate_situ_glu_batch(8, 1152, 4.0, 0.0).is_ok());
        assert!(validate_situ_glu_batch(8, 1152, 0.0, 25.0).is_err());
        assert!(validate_moe_weighted_sum(2304, 8).is_ok());
        assert!(validate_moe_weighted_sum(2304, 0).is_err());
        assert!(validate_moe_weighted_sum(2304, 1025).is_err());
        assert!(validate_multi_token_geometry(
            GgmlType::Ptq1_0,
            28 * 2 * 4,
            0,
            4,
            256,
            8,
            8 * 256,
            8 * 4,
        )
        .is_ok());
        assert!(
            validate_multi_token_geometry(GgmlType::Ptq1_0, 28 * 2 * 4, 0, 4, 256, 0, 0, 0,)
                .is_err()
        );
    }

    #[test]
    fn unit_hadamard_and_align_threadgroup_mem_16_invariants() {
        assert!(validate_hadamard(128, 2, None, 32_768).is_err());
        assert!(validate_hadamard(128, 4, None, 0).is_err());
        assert!(validate_hadamard(128, 4, None, 32_768).is_ok());
        assert_eq!(align_threadgroup_mem_16(1, 32_768, "hadamard").unwrap(), 16);
        assert_eq!(align_threadgroup_mem_16(8, 32_768, "hadamard").unwrap(), 16);
        assert_eq!(
            align_threadgroup_mem_16(16, 32_768, "hadamard").unwrap(),
            16
        );
        assert_eq!(
            align_threadgroup_mem_16(88, 32_768, "bonsai_qkv").unwrap(),
            96
        );
        assert_eq!(
            align_threadgroup_mem_16(16_384, 16_384, "exact_cap").unwrap(),
            16_384
        );
        assert!(align_threadgroup_mem_16(16_385, 16_384, "over_cap").is_err());
    }

    #[test]
    fn unit_matvec_geometry_misaligned_offsets_and_device_info_simd_width() {
        // Non-multiple-of-4 in_cols (5 and 131) with 4-mod-16 weight_byte_offset (4 and 12).
        for in_cols in [5usize, 131] {
            let rb = metal_row_byte_size(GgmlType::F32, in_cols).unwrap();
            assert_eq!(rb, in_cols * 4);
            for w_off in [4usize, 12] {
                let (row_b, total_b, n_blocks) = validate_matvec_geometry(
                    GgmlType::F32,
                    w_off + rb * 9,
                    w_off,
                    9,
                    in_cols,
                    in_cols,
                    9,
                )
                .unwrap();
                assert_eq!(row_b, rb);
                assert_eq!(total_b, rb * 9);
                assert_eq!(n_blocks as usize, in_cols);
            }
        }

        let def = MetalDeviceInfo::default();
        assert_eq!(def.simd_width(), 0);
        let unprobed_apple_gpu = MetalDeviceInfo {
            name: "Apple M3 Max".into(),
            has_unified_memory: true,
            max_threads_per_threadgroup: 1024,
            supports_apple7: true,
            supports_apple8: true,
            supports_apple9: true,
            supports_metal4: true,
            ..MetalDeviceInfo::default()
        };
        assert_eq!(unprobed_apple_gpu.simd_width(), 0);
        let probed_apple_gpu = MetalDeviceInfo {
            measured_simd_width: 32,
            ..unprobed_apple_gpu
        };
        assert_eq!(probed_apple_gpu.simd_width(), 32);
    }

    #[test]
    fn unit_flash_attn_q4_rot_and_gemma3_validation_invariants() {
        use crate::engine::kv_cache::KvPrecision;

        for hd in [0usize, 6, 32, 48, 64, 96, 128, 192, 256, 512] {
            assert_eq!(
                kv_q4_rot_head_bytes(hd),
                KvPrecision::RotatedQ4_0.bytes_per_head_vec(hd)
            );
        }
        assert_eq!(kv_q4_rot_head_bytes(128), 72);
        assert_eq!(kv_q4_rot_head_bytes(256), 144);

        assert!(
            validate_flash_attn_decode(8, 2, 128, 128, 192, 64, 0.08838835, 50.0, "test").is_ok()
        );
        assert!(
            validate_flash_attn_decode(8, 2, 128, 128, 128, 64, 0.08838835, 0.0, "test").is_err()
        );
        assert!(
            validate_flash_attn_decode(8, 2, 128, 0, 100, 64, 0.08838835, 0.0, "test").is_err()
        );
        assert!(validate_flash_attn_decode(8, 3, 128, 0, 16, 64, 0.08838835, 0.0, "test").is_err());
        assert!(validate_flash_attn_decode(8, 2, 513, 0, 16, 64, 0.08838835, 0.0, "test").is_err());

        assert_eq!(validate_kv_write_q4_rot(2, 128, 64).unwrap(), (128, 128));
        assert_eq!(validate_kv_write_q4_rot(2, 96, 64).unwrap(), (96, 32));
        assert_eq!(validate_kv_write_q4_rot(2, 256, 64).unwrap(), (256, 256));
        assert_eq!(validate_kv_write_q4_rot(2, 512, 64).unwrap(), (512, 256));
        assert_eq!(validate_kv_write_q4_rot(2, 6, 64).unwrap(), (32, 32));
        assert!(validate_kv_write_q4_rot(0, 128, 64).is_err());
        assert!(validate_kv_write_q4_rot(2, 0, 64).is_err());
        assert!(validate_kv_write_q4_rot(2, 128, 0).is_err());

        assert!(validate_gemma3_qkv_prep(4, 1, 256, 256, 1_000_000.0, 8.0, 512, 1e-6).is_ok());
        assert!(validate_gemma3_qkv_prep(4, 1, 256, 256, 1_000_000.0, 0.0, 512, 1e-6).is_err());
        assert!(validate_gemma3_qkv_prep(4, 1, 256, 256, 1_000_000.0, 1.0, 0, 1e-6).is_err());

        // LFM3 kernel validators
        assert!(validate_lfm3_shortconv(2048, 7, 0, 1).is_ok());
        assert!(validate_lfm3_shortconv(2048, 7, 5, 16).is_ok());
        assert!(validate_lfm3_shortconv(0, 7, 0, 1).is_err());
        assert!(validate_lfm3_shortconv(2048, 1, 0, 1).is_err());
        assert!(validate_lfm3_shortconv(2048, 7, 6, 1).is_err());
        assert!(validate_lfm3_shortconv(2048, 7, 0, 0).is_err());

        assert!(validate_lfm3_qkv_prep(16, 4, 128, 64, 256, 1e-5).is_ok());
        assert!(validate_lfm3_qkv_prep(16, 3, 128, 64, 256, 1e-5).is_err());
        assert!(validate_lfm3_qkv_prep(16, 4, 127, 64, 256, 1e-5).is_err());
        assert!(validate_lfm3_qkv_prep(16, 4, 128, 0, 256, 1e-5).is_err());
        assert!(validate_lfm3_qkv_prep(16, 4, 128, 130, 256, 1e-5).is_err());
        assert!(validate_lfm3_qkv_prep(16, 4, 128, 64, 0, 1e-5).is_err());
        assert!(validate_lfm3_qkv_prep(16, 4, 128, 64, 256, 0.0).is_err());

        assert!(validate_lfm3_head_gate(16, 128).is_ok());
        assert!(validate_lfm3_head_gate(0, 128).is_err());
        assert!(validate_lfm3_head_gate(16, 0).is_err());
    }

    #[test]
    fn ios_background_gpu_guard_cancels_in_flight_work() {
        use std::sync::{Arc, Barrier};

        // Sanity-check global lifecycle guard helpers without backgrounding the
        // process-global guard (parallel Metal tests run concurrently in `cargo test`).
        assert!(!is_gpu_backgrounded());
        {
            let _global_scope =
                enter_command_buffer_scope().expect("foreground global CB scope must succeed");
            assert!(in_flight_command_buffers() >= 1);
        }

        // Exercise the complete pause -> drain -> reject -> resume lifecycle on an
        // isolated guard instance.
        let guard = MetalLifecycleGuard::new();
        assert!(!guard.is_gpu_backgrounded());
        assert_eq!(guard.in_flight_command_buffers(), 0);

        // 1. Normal foreground command buffer scope acquisition + automatic drop.
        {
            let scope = guard
                .enter_command_buffer_scope()
                .expect("foreground enter_command_buffer_scope must succeed");
            assert_eq!(guard.in_flight_command_buffers(), 1);
            drop(scope);
        }
        assert_eq!(guard.in_flight_command_buffers(), 0);

        // 2. Active in-flight command buffer is cleanly drained before pause returns.
        let entered = Arc::new(Barrier::new(2));
        let worker_guard = guard.clone();
        let worker_entered = Arc::clone(&entered);
        let worker = std::thread::spawn(move || {
            let _cb = worker_guard
                .enter_command_buffer_scope()
                .expect("worker CB scope must succeed before pause");
            worker_entered.wait();
            std::thread::sleep(Duration::from_millis(25));
        });

        entered.wait();
        assert_eq!(guard.in_flight_command_buffers(), 1);
        let t0 = Instant::now();
        guard.pause_gpu_for_background();
        let drain_elapsed = t0.elapsed();
        assert!(guard.is_gpu_backgrounded());
        assert_eq!(
            guard.in_flight_command_buffers(),
            0,
            "pause_gpu_for_background must wait for in-flight command buffer drain"
        );
        assert!(
            drain_elapsed >= Duration::from_millis(15),
            "expected pause_gpu_for_background to wait for worker completion, took {drain_elapsed:?}"
        );
        worker.join().expect("worker thread must complete cleanly");

        // 3. New command buffer submissions fail cleanly with typed error while paused.
        let err = guard
            .enter_command_buffer_scope()
            .expect_err("submission while backgrounded must fail cleanly");
        assert_eq!(
            err.downcast_ref::<MetalLifecycleError>(),
            Some(&MetalLifecycleError::BackgroundExecutionPaused)
        );
        assert!(
            err.to_string()
                .contains("Metal GPU submission paused while application is backgrounded"),
            "unexpected error message: {err}"
        );
        assert_eq!(guard.in_flight_command_buffers(), 0);

        // 4. Resume foreground execution: submissions succeed again.
        guard.resume_gpu_from_background();
        assert!(!guard.is_gpu_backgrounded());
        {
            let _scope = guard
                .enter_command_buffer_scope()
                .expect("post-resume enter_command_buffer_scope must succeed");
            assert_eq!(guard.in_flight_command_buffers(), 1);
        }
        assert_eq!(guard.in_flight_command_buffers(), 0);

        // 5. Bounded wait cap (<= 150 ms) guarantees pause never deadlocks even if a CB hangs.
        let stuck_guard = MetalLifecycleGuard::new();
        let _stuck_cb = stuck_guard
            .enter_command_buffer_scope()
            .expect("stuck CB enters cleanly");
        let stuck_t0 = Instant::now();
        let drained = stuck_guard.pause_gpu_for_background_with_timeout(Duration::from_secs(5));
        let stuck_elapsed = stuck_t0.elapsed();
        assert!(!drained);
        assert!(stuck_guard.is_gpu_backgrounded());
        assert!(
            stuck_elapsed >= Duration::from_millis(130)
                && stuck_elapsed < Duration::from_millis(1_000),
            "expected bounded <=150 ms drain wait, took {stuck_elapsed:?}"
        );
    }

    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    #[test]
    fn non_macos_stub_reports_unavailable_honestly() {
        assert!(!MetalComputeBackend::is_available());
        assert!(MetalComputeBackend::try_new().is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    mod macos_live_tests {
        use super::*;
        use crate::engine::gguf_loader::GgufModelFile;
        use crate::engine::k_quants::{
            vec_dot_row_f32, BYTES_IQ3_S, BYTES_IQ4_NL, BYTES_IQ4_XS, BYTES_Q2_K, BYTES_Q3_K,
            BYTES_Q4_K, BYTES_Q5_K, BYTES_Q6_K,
        };
        use crate::engine::kv_cache::{KvPrecision, PagedKvLayer};
        use crate::engine::quant_kernels::{
            apply_prism_hadamard_activation, detect_cpu_isa, f32_to_bf16, f32_to_f16,
            fwht_normalized_inplace, pack_ptq1_0_block, pack_q2_0_block, quantize_q4_0_block,
            quantize_q8_0_block, CpuIsa, BYTES_PTQ1_0, QK_PTQ1_0, QK_Q2_0, QK_Q4_0, QK_Q8_0,
        };

        struct TestRng(u64);

        impl TestRng {
            fn new(seed: u64) -> Self {
                Self(seed ^ 0x9e37_79b9_7f4a_7c15)
            }

            fn next_u64(&mut self) -> u64 {
                self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = self.0;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                z ^ (z >> 31)
            }

            fn next_u8(&mut self) -> u8 {
                (self.next_u64() >> 24) as u8
            }

            fn next_f32(&mut self, scale: f32) -> f32 {
                let u = ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32);
                (u * 2.0 - 1.0) * scale
            }
        }

        /// Build deterministic valid synthetic bytes for any supported GGML type
        /// (ensuring all f16 scale fields are well-conditioned finite floats so
        /// NaN/Inf cannot pollute random payloads).
        fn make_synthetic_weights(
            qtype: GgmlType,
            rows: usize,
            cols: usize,
            rng: &mut TestRng,
        ) -> Vec<u8> {
            let row_bytes = metal_row_byte_size(qtype, cols).expect("valid geometry");
            let mut buf = vec![0u8; rows * row_bytes];

            let write_f16 = |dst: &mut [u8], val: f32| {
                dst[..2].copy_from_slice(&f32_to_f16(val).to_le_bytes());
            };

            match qtype {
                GgmlType::F32 => {
                    for chunk in buf.as_chunks_mut::<4>().0 {
                        chunk.copy_from_slice(&rng.next_f32(1.0).to_le_bytes());
                    }
                }
                GgmlType::F16 => {
                    for chunk in buf.as_chunks_mut::<2>().0 {
                        chunk.copy_from_slice(&f32_to_f16(rng.next_f32(1.0)).to_le_bytes());
                    }
                }
                GgmlType::Bf16 => {
                    for chunk in buf.as_chunks_mut::<2>().0 {
                        chunk.copy_from_slice(&f32_to_bf16(rng.next_f32(1.0)).to_le_bytes());
                    }
                }
                GgmlType::Q8_0 => {
                    for blk in buf.as_chunks_mut::<34>().0 {
                        let vals: [f32; QK_Q8_0] = std::array::from_fn(|_| rng.next_f32(1.5));
                        blk.copy_from_slice(&quantize_q8_0_block(&vals));
                    }
                }
                GgmlType::Q4_0 => {
                    for blk in buf.as_chunks_mut::<18>().0 {
                        let vals: [f32; QK_Q4_0] = std::array::from_fn(|_| rng.next_f32(1.5));
                        blk.copy_from_slice(&quantize_q4_0_block(&vals));
                    }
                }
                GgmlType::Q2_0 => {
                    for blk in buf.as_chunks_mut::<18>().0 {
                        let vals: [i8; QK_Q2_0] =
                            std::array::from_fn(|_| (rng.next_u64() % 4) as i8 - 1);
                        let scale = rng.next_f32(0.5);
                        blk.copy_from_slice(&pack_q2_0_block(&vals, scale));
                    }
                }
                GgmlType::Q1_0 => {
                    for blk in buf.as_chunks_mut::<18>().0 {
                        write_f16(&mut blk[0..2], rng.next_f32(0.5));
                        for b in &mut blk[2..18] {
                            *b = rng.next_u8();
                        }
                    }
                }
                GgmlType::Ptq1_0 => {
                    for blk in buf.as_chunks_mut::<BYTES_PTQ1_0>().0 {
                        let trits: [i8; QK_PTQ1_0] =
                            std::array::from_fn(|_| (rng.next_u64() % 3) as i8 - 1);
                        let scale = rng.next_f32(0.5);
                        blk.copy_from_slice(&pack_ptq1_0_block(&trits, scale));
                    }
                }
                GgmlType::Q2K => {
                    for blk in buf.as_chunks_mut::<BYTES_Q2_K>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[80..82], rng.next_f32(0.05));
                        write_f16(&mut blk[82..84], rng.next_f32(0.05));
                    }
                }
                GgmlType::Q3K => {
                    for blk in buf.as_chunks_mut::<BYTES_Q3_K>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[108..110], rng.next_f32(0.02));
                    }
                }
                GgmlType::Q4K => {
                    for blk in buf.as_chunks_mut::<BYTES_Q4_K>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.02));
                        write_f16(&mut blk[2..4], rng.next_f32(0.02));
                    }
                }
                GgmlType::Q5K => {
                    for blk in buf.as_chunks_mut::<BYTES_Q5_K>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.01));
                        write_f16(&mut blk[2..4], rng.next_f32(0.01));
                    }
                }
                GgmlType::Q6K => {
                    for blk in buf.as_chunks_mut::<BYTES_Q6_K>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[208..210], rng.next_f32(0.005));
                    }
                }
                GgmlType::Iq4Nl => {
                    for blk in buf.as_chunks_mut::<BYTES_IQ4_NL>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.01));
                    }
                }
                GgmlType::Iq4Xs => {
                    for blk in buf.as_chunks_mut::<BYTES_IQ4_XS>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.002));
                    }
                }
                GgmlType::Iq3S => {
                    for blk in buf.as_chunks_mut::<BYTES_IQ3_S>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.01));
                    }
                }
                GgmlType::Iq2Xxs => {
                    for blk in buf.as_chunks_mut::<66>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.01));
                    }
                }
                GgmlType::Iq2Xs => {
                    for blk in buf.as_chunks_mut::<74>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.01));
                    }
                }
                GgmlType::Iq2S => {
                    for blk in buf.as_chunks_mut::<82>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.01));
                    }
                }
                GgmlType::Iq3Xxs => {
                    for blk in buf.as_chunks_mut::<98>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.005));
                    }
                }
                GgmlType::Iq1S => {
                    for blk in buf.as_chunks_mut::<50>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        write_f16(&mut blk[0..2], rng.next_f32(0.05));
                    }
                }
                GgmlType::Mxfp4 => {
                    for blk in buf.as_chunks_mut::<17>().0 {
                        // Valid finite E8M0 exponent around 2^-6 .. 2^-1 (biased 121..126).
                        blk[0] = 121 + (rng.next_u8() % 6);
                        for b in &mut blk[1..17] {
                            *b = rng.next_u8();
                        }
                    }
                }
                GgmlType::Iq1M => {
                    for blk in buf.as_chunks_mut::<56>().0 {
                        for b in blk.iter_mut() {
                            *b = rng.next_u8();
                        }
                        // Encode a finite f16 scale into the top nibbles of the 4 u16 scale words.
                        let d_bits = f32_to_f16(rng.next_f32(0.05));
                        let mut sc = [
                            u16::from_le_bytes([blk[48], blk[49]]) & 0x0fff,
                            u16::from_le_bytes([blk[50], blk[51]]) & 0x0fff,
                            u16::from_le_bytes([blk[52], blk[53]]) & 0x0fff,
                            u16::from_le_bytes([blk[54], blk[55]]) & 0x0fff,
                        ];
                        sc[0] |= (d_bits & 0x000f) << 12;
                        sc[1] |= (d_bits & 0x00f0) << 8;
                        sc[2] |= (d_bits & 0x0f00) << 4;
                        sc[3] |= d_bits & 0xf000;
                        for i in 0..4 {
                            blk[48 + i * 2..50 + i * 2].copy_from_slice(&sc[i].to_le_bytes());
                        }
                    }
                }
                other => panic!("unexpected qtype in synthetic test: {}", other.name()),
            }
            buf
        }

        fn cpu_reference_q1_0(raw: &[u8], x: &[f32]) -> f32 {
            let mut total = 0.0f32;
            for (b, blk) in raw.as_chunks::<18>().0.iter().enumerate() {
                let d =
                    crate::engine::quant_kernels::f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
                let mut sum = 0.0f32;
                for j in 0..16 {
                    let bits = blk[2 + j];
                    for k in 0..8 {
                        let w = if (bits & (1u8 << k)) != 0 { 1.0 } else { -1.0 };
                        sum += w * x[b * 128 + j * 8 + k];
                    }
                }
                total += d * sum;
            }
            total
        }

        #[test]
        fn metal_device_init_and_real_metadata() {
            assert!(MetalComputeBackend::is_available());
            let backend = MetalComputeBackend::try_new().expect("Metal backend init");
            assert_eq!(backend.simd_width(), 32);
            let info = backend.device_info();
            assert_eq!(info.simd_width(), 32);
            assert!(!info.name.is_empty(), "Metal GPU name must be non-empty");
            assert!(
                info.recommended_max_working_set_bytes > 0,
                "working set must be > 0"
            );
            assert!(info.max_buffer_length > 0, "max_buffer_length must be > 0");
            assert!(
                info.max_threads_per_threadgroup >= 256,
                "max_threads_per_threadgroup={}",
                info.max_threads_per_threadgroup
            );
            #[cfg(target_arch = "aarch64")]
            {
                assert!(info.has_unified_memory, "Apple Silicon must report UMA");
                assert!(
                    info.supports_apple7 || info.name.contains("Paravirtual"),
                    "Apple Silicon must support Apple7+ (or Paravirtual VM Metal): {info:?}"
                );
            }
        }

        #[test]
        fn metal_matvec_matches_cpu_across_all_22_ggml_formats() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x5eed_cafe_1234_5678);

            // Odd row count (37) exercises tail-row clamping (NR=4 and NR=2)!
            let rows = 37usize;
            let cols = 512usize;
            let x: Vec<f32> = (0..cols).map(|_| rng.next_f32(0.8)).collect();

            let all_types = [
                GgmlType::F32,
                GgmlType::F16,
                GgmlType::Bf16,
                GgmlType::Q8_0,
                GgmlType::Q4_0,
                GgmlType::Q2_0,
                GgmlType::Q1_0,
                GgmlType::Ptq1_0,
                GgmlType::Q2K,
                GgmlType::Q3K,
                GgmlType::Q4K,
                GgmlType::Q5K,
                GgmlType::Q6K,
                GgmlType::Iq4Nl,
                GgmlType::Iq4Xs,
                GgmlType::Iq3S,
                GgmlType::Iq2Xxs,
                GgmlType::Iq2Xs,
                GgmlType::Iq2S,
                GgmlType::Iq3Xxs,
                GgmlType::Iq1S,
                GgmlType::Iq1M,
            ];

            for qtype in all_types {
                // Prepend a non-zero 32-byte header to verify byte_offset handling too!
                let offset = 32usize;
                let w = make_synthetic_weights(qtype, rows, cols, &mut rng);
                let mut slab = vec![0xa5u8; offset];
                slab.extend_from_slice(&w);
                let region = backend
                    .register_weight_bytes_copied(&slab)
                    .expect("register weights");

                let mut gpu_out = vec![0.0f32; rows];
                backend
                    .matvec_quant(qtype, &region, offset, rows, cols, &x, &mut gpu_out)
                    .unwrap_or_else(|e| panic!("Metal matvec failed for {}: {e:#}", qtype.name()));

                let row_bytes = metal_row_byte_size(qtype, cols).unwrap();
                let mut max_diff = 0.0f32;
                for r in 0..rows {
                    let row_slice = &w[r * row_bytes..(r + 1) * row_bytes];
                    let cpu_val = if qtype == GgmlType::Q1_0 {
                        cpu_reference_q1_0(row_slice, &x)
                    } else {
                        vec_dot_row_f32(qtype, row_slice, &x, CpuIsa::Scalar).unwrap()
                    };
                    let diff = (gpu_out[r] - cpu_val).abs();
                    max_diff = max_diff.max(diff);
                    assert!(
                        gpu_out[r].is_finite(),
                        "{} row {r} produced non-finite value {}",
                        qtype.name(),
                        gpu_out[r]
                    );
                }
                assert!(
                    max_diff < 1e-3,
                    "Metal vs CPU mismatch for {}: max_abs_diff={max_diff:.6e} (>= 1e-3)",
                    qtype.name()
                );
            }
        }

        #[test]
        fn metal_batched_dispatch_and_low_level_encoder_pipeline() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x1337_babe_0001);

            let cols = 256usize;
            let q_rows = 64usize;
            let k_rows = 32usize;
            let v_rows = 48usize;

            let wq = make_synthetic_weights(GgmlType::Ptq1_0, q_rows, cols, &mut rng);
            let wk = make_synthetic_weights(GgmlType::Q6K, k_rows, cols, &mut rng);
            let wv = make_synthetic_weights(GgmlType::Iq4Xs, v_rows, cols, &mut rng);

            let off_q = 0usize;
            let off_k = wq.len();
            let off_v = off_k + wk.len();
            let mut combined = Vec::with_capacity(off_v + wv.len());
            combined.extend_from_slice(&wq);
            combined.extend_from_slice(&wk);
            combined.extend_from_slice(&wv);

            let region = backend.register_weight_bytes_copied(&combined).unwrap();
            let x: Vec<f32> = (0..cols).map(|_| rng.next_f32(1.0)).collect();

            let mut out_q = vec![0.0f32; q_rows];
            let mut out_k = vec![0.0f32; k_rows];
            let mut out_v = vec![0.0f32; v_rows];

            // All 3 projections share `x` and execute in ONE Metal command buffer!
            let mut jobs = [
                MetalMatvecJob {
                    qtype: GgmlType::Ptq1_0,
                    region: &region,
                    byte_offset: off_q,
                    out_rows: q_rows,
                    in_cols: cols,
                    x: &x,
                    out: &mut out_q,
                },
                MetalMatvecJob {
                    qtype: GgmlType::Q6K,
                    region: &region,
                    byte_offset: off_k,
                    out_rows: k_rows,
                    in_cols: cols,
                    x: &x,
                    out: &mut out_k,
                },
                MetalMatvecJob {
                    qtype: GgmlType::Iq4Xs,
                    region: &region,
                    byte_offset: off_v,
                    out_rows: v_rows,
                    in_cols: cols,
                    x: &x,
                    out: &mut out_v,
                },
            ];
            backend.matvec_quant_batch(&mut jobs).unwrap();

            for (label, qtype, raw, rows, gpu) in [
                ("Q", GgmlType::Ptq1_0, &wq, q_rows, &out_q),
                ("K", GgmlType::Q6K, &wk, k_rows, &out_k),
                ("V", GgmlType::Iq4Xs, &wv, v_rows, &out_v),
            ] {
                let rb = metal_row_byte_size(qtype, cols).unwrap();
                for r in 0..rows {
                    let cpu =
                        vec_dot_row_f32(qtype, &raw[r * rb..(r + 1) * rb], &x, CpuIsa::Scalar)
                            .unwrap();
                    let diff = (gpu[r] - cpu).abs();
                    assert!(
                        diff < 1e-3,
                        "batched {label} row {r} mismatch: gpu={} cpu={} diff={diff}",
                        gpu[r],
                        cpu
                    );
                }
            }

            // Also verify chained multi-op `MetalBatchEncoder` (rmsnorm -> matvec -> silu_mul).
            let norm_w: Vec<f32> = (0..cols).map(|_| rng.next_f32(1.0) + 1.0).collect();
            let x_buf = backend.upload_f32(&x).unwrap();
            let nw_buf = backend.upload_f32(&norm_w).unwrap();
            let norm_out = backend.alloc_shared_f32(cols).unwrap();
            let gate_out = backend.alloc_shared_f32(q_rows).unwrap();
            let up_out = backend.alloc_shared_f32(q_rows).unwrap();
            let ffn_out = backend.alloc_shared_f32(q_rows).unwrap();

            let mut enc = backend.begin_batch().unwrap();
            enc.encode_rmsnorm(&x_buf, 0, &nw_buf, 0, &norm_out, 0, cols, 1e-6)
                .unwrap();
            enc.encode_matvec_quant(
                GgmlType::Ptq1_0,
                &region,
                off_q,
                q_rows,
                cols,
                &norm_out,
                0,
                &gate_out,
                0,
            )
            .unwrap();
            enc.encode_matvec_quant(
                GgmlType::Ptq1_0,
                &region,
                off_q,
                q_rows,
                cols,
                &norm_out,
                0,
                &up_out,
                0,
            )
            .unwrap();
            enc.encode_silu_mul(&gate_out, 0, &up_out, 0, &ffn_out, 0, q_rows)
                .unwrap();
            assert_eq!(enc.dispatch_count(), 4);
            enc.commit_and_wait().unwrap();

            // Verify against CPU chain.
            let sum_sq: f64 = x.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            let inv_rms = (1.0 / (sum_sq / cols as f64 + 1e-6).sqrt()) as f32;
            let norm_cpu: Vec<f32> = x
                .iter()
                .zip(norm_w.iter())
                .map(|(&v, &w)| v * inv_rms * w)
                .collect();
            let rb = metal_row_byte_size(GgmlType::Ptq1_0, cols).unwrap();
            let gpu_ffn = ffn_out.as_slice::<f32>().unwrap();
            for r in 0..q_rows {
                let g = vec_dot_row_f32(
                    GgmlType::Ptq1_0,
                    &wq[r * rb..(r + 1) * rb],
                    &norm_cpu,
                    CpuIsa::Scalar,
                )
                .unwrap();
                let expected = (g / (1.0 + (-g).exp())) * g;
                let diff = (gpu_ffn[r] - expected).abs();
                assert!(
                    diff < 1e-3,
                    "chained batch encoder row {r} mismatch: gpu={} expected={expected} diff={diff}",
                    gpu_ffn[r]
                );
            }
        }

        #[test]
        fn metal_rmsnorm_silu_geglu_and_prism_hadamard_match_cpu() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0xdead_beef_4242);

            // 1. RMSNorm (dim=5120, Bonsai hidden size)
            let dim = 5120usize;
            let x: Vec<f32> = (0..dim).map(|_| rng.next_f32(2.0)).collect();
            let w: Vec<f32> = (0..dim).map(|_| rng.next_f32(1.0) + 0.5).collect();
            let eps = 1e-6f32;
            let mut gpu_rms = vec![0.0f32; dim];
            backend.rmsnorm(&x, &w, eps, &mut gpu_rms).unwrap();
            let sum_sq: f64 = x.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            let inv_rms = (1.0 / (sum_sq / dim as f64 + f64::from(eps)).sqrt()) as f32;
            let max_rms_diff = gpu_rms
                .iter()
                .enumerate()
                .map(|(i, &g)| (g - x[i] * inv_rms * w[i]).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_rms_diff < 1e-5,
                "rmsnorm max_abs_diff={max_rms_diff:.6e}"
            );

            // 2. SiLU * mul (including large negative outlier to test NaN-safety)
            let mut gate: Vec<f32> = (0..dim).map(|_| rng.next_f32(6.0)).collect();
            gate[0] = -120.0;
            gate[1] = 80.0;
            let up: Vec<f32> = (0..dim).map(|_| rng.next_f32(2.0)).collect();
            let mut gpu_silu = vec![0.0f32; dim];
            backend.silu_mul(&gate, &up, &mut gpu_silu).unwrap();
            let mut max_silu_diff = 0.0f32;
            for i in 0..dim {
                assert!(gpu_silu[i].is_finite());
                let cpu = (gate[i] / (1.0 + (-gate[i]).exp())) * up[i];
                max_silu_diff = max_silu_diff.max((gpu_silu[i] - cpu).abs());
            }
            assert!(
                max_silu_diff < 1e-4,
                "silu_mul max_abs_diff={max_silu_diff:.6e}"
            );

            // 3. GeGLU * mul (including large magnitude outliers)
            let mut gpu_geglu = vec![0.0f32; dim];
            backend.geglu_mul(&gate, &up, &mut gpu_geglu).unwrap();
            let mut max_geglu_diff = 0.0f32;
            for i in 0..dim {
                assert!(gpu_geglu[i].is_finite());
                let g = gate[i];
                let cpu =
                    0.5 * g * (1.0 + (0.797_884_6 * g * (1.0 + 0.044_715 * g * g)).tanh()) * up[i];
                max_geglu_diff = max_geglu_diff.max((gpu_geglu[i] - cpu).abs());
            }
            assert!(
                max_geglu_diff < 1e-4,
                "geglu_mul max_abs_diff={max_geglu_diff:.6e}"
            );

            // 4. Prism Hadamard (both unsigned FWHT block_size=128 and signed Bonsai block_size=1024)
            let mut h_cpu: Vec<f32> = (0..dim).map(|_| rng.next_f32(1.5)).collect();
            let mut h_gpu = h_cpu.clone();
            fwht_normalized_inplace(&mut h_cpu, 128).unwrap();
            backend
                .prism_hadamard_inplace(&mut h_gpu, 128, None)
                .unwrap();
            let max_fwht_diff = h_cpu
                .iter()
                .zip(h_gpu.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_fwht_diff < 1e-4,
                "prism_hadamard(128, None) max_abs_diff={max_fwht_diff:.6e}"
            );

            let signs: Vec<i32> = (0..dim)
                .map(|_| if (rng.next_u64() & 1) == 0 { 1 } else { -1 })
                .collect();
            let mut hs_cpu: Vec<f32> = (0..dim).map(|_| rng.next_f32(1.5)).collect();
            let mut hs_gpu = hs_cpu.clone();
            apply_prism_hadamard_activation(&mut hs_cpu, 1024, &signs).unwrap();
            backend
                .prism_hadamard_inplace(&mut hs_gpu, 1024, Some(&signs))
                .unwrap();
            let max_signed_diff = hs_cpu
                .iter()
                .zip(hs_gpu.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_signed_diff < 1e-4,
                "prism_hadamard(1024, Some(signs)) max_abs_diff={max_signed_diff:.6e}"
            );
        }

        #[test]
        fn metal_zero_copy_mmap_on_real_or_synthetic_gguf_file() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            // Create a page-aligned (>64 KiB) temp GGUF file on disk, mmap via GgufModelFile,
            // and verify true zero-copy UMA mapping + bit-exact GPU execution.
            let dir = tempfile::tempdir().expect("tempdir");
            let gguf_path = dir.path().join("metal_zerocopy_test.gguf");

            let rows = 64usize;
            let cols = 512usize;
            let mut rng = TestRng::new(0xabcd_9876_5432);
            let w_bytes = make_synthetic_weights(GgmlType::Q6K, rows, cols, &mut rng);

            // Build a valid minimal GGUF v3 file with 1 tensor (`blk.0.ffn_gate.weight`).
            let mut file_bytes = Vec::new();
            file_bytes.extend_from_slice(b"GGUF");
            file_bytes.extend_from_slice(&3u32.to_le_bytes()); // version 3
            file_bytes.extend_from_slice(&1u64.to_le_bytes()); // tensor_count = 1
            file_bytes.extend_from_slice(&0u64.to_le_bytes()); // kv_count = 0
            let name = b"blk.0.ffn_gate.weight";
            file_bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
            file_bytes.extend_from_slice(name);
            file_bytes.extend_from_slice(&2u32.to_le_bytes()); // n_dims = 2
            file_bytes.extend_from_slice(&(cols as u64).to_le_bytes()); // ne[0]
            file_bytes.extend_from_slice(&(rows as u64).to_le_bytes()); // ne[1]
            file_bytes.extend_from_slice(&GgmlType::Q6K.id().to_le_bytes());
            file_bytes.extend_from_slice(&0u64.to_le_bytes()); // rel offset 0
            while file_bytes.len() % 32 != 0 {
                file_bytes.push(0);
            }
            file_bytes.extend_from_slice(&w_bytes);
            std::fs::write(&gguf_path, &file_bytes).expect("write synthetic gguf");

            let gguf = GgufModelFile::open(&gguf_path).expect("open mmap gguf");
            assert!(gguf.is_mmap(), "GgufModelFile::open should mmap on macOS");

            let raw = gguf.raw_bytes();
            // SAFETY: `gguf` lives for the remainder of this test scope, outliving `region`.
            let region = unsafe {
                backend
                    .register_weight_slice(raw.as_ptr(), raw.len())
                    .expect("register mmap weight region")
            };
            assert!(
                region.is_zero_copy(),
                "expected zero-copy UMA mapping for page-aligned mmap GGUF (page_size={})",
                region.page_size()
            );

            let (info, range) = gguf.tensor_range("blk.0.ffn_gate.weight").unwrap();
            let x: Vec<f32> = (0..cols).map(|_| rng.next_f32(1.0)).collect();
            let mut gpu_out = vec![0.0f32; rows];
            backend
                .matvec_quant(
                    info.qtype,
                    &region,
                    range.start,
                    rows,
                    cols,
                    &x,
                    &mut gpu_out,
                )
                .unwrap();

            let rb = metal_row_byte_size(info.qtype, cols).unwrap();
            for r in 0..rows {
                let cpu = vec_dot_row_f32(
                    info.qtype,
                    &w_bytes[r * rb..(r + 1) * rb],
                    &x,
                    CpuIsa::Scalar,
                )
                .unwrap();
                let diff = (gpu_out[r] - cpu).abs();
                assert!(
                    diff < 1e-3,
                    "mmap zero-copy row {r} mismatch: gpu={} cpu={cpu} diff={diff}",
                    gpu_out[r]
                );
            }

            // Suggestion 5 verification: explicit mmap registration stays zero-copy,
            // while page_tail_mapped = false on a non-page-multiple length takes the
            // safe shared-copy path (`is_zero_copy() == false`) and matches CPU.
            assert!(
                !raw.len().is_multiple_of(region.page_size()),
                "synthetic GGUF file length {} should not be a page multiple",
                raw.len()
            );
            let mmap_region = unsafe {
                backend
                    .register_weight_mmap(raw.as_ptr(), raw.len())
                    .expect("register_weight_mmap")
            };
            assert!(mmap_region.is_zero_copy());

            let checked_copy = unsafe {
                backend
                    .register_weight_slice_checked(raw.as_ptr(), raw.len(), false)
                    .expect("register_weight_slice_checked(false)")
            };
            assert!(
                !checked_copy.is_zero_copy(),
                "page_tail_mapped=false with non-page-multiple len must copy instead of zero-copy"
            );
            let mut copy_out = vec![0.0f32; rows];
            backend
                .matvec_quant(
                    info.qtype,
                    &checked_copy,
                    range.start,
                    rows,
                    cols,
                    &x,
                    &mut copy_out,
                )
                .unwrap();
            for r in 0..rows {
                let diff = (copy_out[r] - gpu_out[r]).abs();
                assert!(
                    diff < 1e-5,
                    "checked copy vs mmap zero-copy row {r} diff={diff:.6e}"
                );
            }

            // Exact page-multiple length is safe for zero-copy even when page_tail_mapped=false.
            let exact_page_len = region.page_size();
            assert!(raw.len() >= exact_page_len);
            let checked_exact = unsafe {
                backend
                    .register_weight_slice_checked(raw.as_ptr(), exact_page_len, false)
                    .expect("register_weight_slice_checked exact page")
            };
            assert!(
                checked_exact.is_zero_copy(),
                "exact page-multiple len with page-aligned ptr should use zero-copy"
            );
        }

        fn f32_slice_to_le_bytes(vals: &[f32]) -> Vec<u8> {
            let mut out = Vec::with_capacity(vals.len() * 4);
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        }

        fn f32_slice_to_f16_bytes(vals: &[f32]) -> Vec<u8> {
            let mut out = Vec::with_capacity(vals.len() * 2);
            for &v in vals {
                out.extend_from_slice(&f32_to_f16(v).to_le_bytes());
            }
            out
        }

        fn f32_slice_to_bf16_bytes(vals: &[f32]) -> Vec<u8> {
            let mut out = Vec::with_capacity(vals.len() * 2);
            for &v in vals {
                out.extend_from_slice(&f32_to_bf16(v).to_le_bytes());
            }
            out
        }

        #[test]
        fn metal_vec_add_vec_copy_and_rmsnorm_region_match_cpu() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x1122_3344_5566_7788);

            // 1. vec_add & vec_copy with non-zero f32 offsets in shared buffers.
            let total = 4096usize;
            let len = 1537usize; // odd length exercises tail threads!
            let dst_off = 131usize;
            let src_off = 519usize;

            let a_init: Vec<f32> = (0..total).map(|_| rng.next_f32(3.0)).collect();
            let b_init: Vec<f32> = (0..total).map(|_| rng.next_f32(3.0)).collect();
            let dst_buf = backend.upload_f32(&a_init).unwrap();
            let src_buf = backend.upload_f32(&b_init).unwrap();
            let copy_buf = backend.alloc_shared_f32(total).unwrap();

            let mut batch = backend.begin_batch().unwrap();
            batch
                .encode_vec_copy(&copy_buf, dst_off, &dst_buf, dst_off, len)
                .unwrap();
            batch
                .encode_vec_add(&dst_buf, dst_off, &src_buf, src_off, len)
                .unwrap();
            batch.commit_and_wait().unwrap();

            let dst_gpu = dst_buf.as_slice::<f32>().unwrap();
            let copy_gpu = copy_buf.as_slice::<f32>().unwrap();
            let mut max_add_diff = 0.0f32;
            let mut max_copy_diff = 0.0f32;
            for i in 0..total {
                if (dst_off..dst_off + len).contains(&i) {
                    let k = i - dst_off;
                    max_copy_diff = max_copy_diff.max((copy_gpu[i] - a_init[i]).abs());
                    let expected = a_init[i] + b_init[src_off + k];
                    max_add_diff = max_add_diff.max((dst_gpu[i] - expected).abs());
                } else {
                    assert_eq!(dst_gpu[i], a_init[i], "untouched element {i} corrupted");
                    assert_eq!(copy_gpu[i], 0.0, "untouched copy slot {i} corrupted");
                }
            }
            assert!(max_copy_diff == 0.0, "vec_copy diff={max_copy_diff}");
            assert!(max_add_diff < 1e-6, "vec_add diff={max_add_diff}");

            // 2. encode_rmsnorm_region reading F32, F16, and BF16 directly from MetalWeightRegion
            // at non-zero unaligned/aligned byte offsets + offset x/out slices.
            let dim = 2304usize;
            let eps = 1e-6f32;
            let x: Vec<f32> = (0..dim).map(|_| rng.next_f32(2.0)).collect();
            let w: Vec<f32> = (0..dim).map(|_| rng.next_f32(0.8) + 1.0).collect();

            let mut slab = vec![0x5au8; 19]; // intentionally non-16B-aligned offset!
            let off_f32 = slab.len();
            slab.extend_from_slice(&f32_slice_to_le_bytes(&w));
            let off_f16 = slab.len();
            slab.extend_from_slice(&f32_slice_to_f16_bytes(&w));
            let off_bf16 = slab.len();
            slab.extend_from_slice(&f32_slice_to_bf16_bytes(&w));
            let region = backend.register_weight_bytes_copied(&slab).unwrap();

            let mut x_padded = vec![0.0f32; 32 + dim];
            x_padded[32..].copy_from_slice(&x);
            let x_buf = backend.upload_f32(&x_padded).unwrap();
            let out_buf = backend.alloc_shared_f32(3 * dim + 16).unwrap();

            let mut batch = backend.begin_concurrent_batch().unwrap();
            batch
                .encode_rmsnorm_region(
                    &x_buf,
                    32 * 4,
                    &region,
                    off_f32,
                    GgmlType::F32,
                    &out_buf,
                    0,
                    dim,
                    eps,
                )
                .unwrap();
            batch
                .encode_rmsnorm_region(
                    &x_buf,
                    32 * 4,
                    &region,
                    off_f16,
                    GgmlType::F16,
                    &out_buf,
                    dim * 4,
                    dim,
                    eps,
                )
                .unwrap();
            batch
                .encode_rmsnorm_region(
                    &x_buf,
                    32 * 4,
                    &region,
                    off_bf16,
                    GgmlType::Bf16,
                    &out_buf,
                    (2 * dim + 4) * 4,
                    dim,
                    eps,
                )
                .unwrap();
            batch.commit_and_wait().unwrap();

            let sum_sq: f64 = x.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            let inv_rms = (1.0 / (sum_sq / dim as f64 + f64::from(eps)).sqrt()) as f32;
            let gpu_all = out_buf.as_slice::<f32>().unwrap();

            let mut max_f32_diff = 0.0f32;
            let mut max_f16_diff = 0.0f32;
            let mut max_bf16_diff = 0.0f32;
            for i in 0..dim {
                let wf32 = w[i];
                let wf16 = crate::engine::quant_kernels::f16_to_f32(f32_to_f16(w[i]));
                let wbf16 = f32::from_bits(u32::from(f32_to_bf16(w[i])) << 16);
                max_f32_diff = max_f32_diff.max((gpu_all[i] - x[i] * inv_rms * wf32).abs());
                max_f16_diff = max_f16_diff.max((gpu_all[dim + i] - x[i] * inv_rms * wf16).abs());
                max_bf16_diff =
                    max_bf16_diff.max((gpu_all[2 * dim + 4 + i] - x[i] * inv_rms * wbf16).abs());
            }
            eprintln!(
                "[Metal Accuracy] vec_copy={max_copy_diff:.3e} vec_add={max_add_diff:.3e} rmsnorm_region(F32={max_f32_diff:.3e}, F16={max_f16_diff:.3e}, BF16={max_bf16_diff:.3e})"
            );
            assert!(
                max_f32_diff < 1e-5,
                "rmsnorm_region F32 diff={max_f32_diff:.6e}"
            );
            assert!(
                max_f16_diff < 1e-5,
                "rmsnorm_region F16 diff={max_f16_diff:.6e}"
            );
            assert!(
                max_bf16_diff < 1e-5,
                "rmsnorm_region BF16 diff={max_bf16_diff:.6e}"
            );
        }

        #[test]
        fn metal_gdn_conv1d_silu_and_recurrent_step_match_cpu() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0xb005_a127_0000_0048);

            // Test BOTH real Bonsai-27B 128x128 fast path (16 K, 48 V) AND general 64x64 path (4 K, 12 V).
            for (num_k_heads, num_v_heads, key_dim, val_dim) in [
                (16usize, 48usize, 128usize, 128usize),
                (4usize, 12usize, 64usize, 64usize),
            ] {
                let kernel_len = 4usize;
                let history_len = kernel_len - 1;
                let key_total = num_k_heads * key_dim;
                let val_total = num_v_heads * val_dim;
                let conv_channels = 2 * key_total + val_total;
                let rms_eps = 1e-6f32;
                let q_scale = 1.0f32 / (key_dim as f32).sqrt();

                // Pack conv1d weights [kernel_len, conv_channels], ssm_a, ssm_dt_bias, ssm_norm
                // directly into one zero-copy-style MetalWeightRegion slab.
                let conv_w: Vec<f32> = (0..conv_channels * kernel_len)
                    .map(|_| rng.next_f32(0.4))
                    .collect();
                let ssm_a: Vec<f32> = (0..num_v_heads)
                    .map(|_| -(rng.next_f32(0.5).abs() + 0.05))
                    .collect();
                let ssm_dt_bias: Vec<f32> = (0..num_v_heads).map(|_| rng.next_f32(1.0)).collect();
                let ssm_norm: Vec<f32> = (0..val_dim).map(|_| rng.next_f32(0.5) + 0.8).collect();

                let mut slab = vec![0u8; 32];
                let conv_w_off = slab.len();
                slab.extend_from_slice(&f32_slice_to_le_bytes(&conv_w));
                let ssm_a_off = slab.len();
                slab.extend_from_slice(&f32_slice_to_le_bytes(&ssm_a));
                let ssm_dt_off = slab.len();
                slab.extend_from_slice(&f32_slice_to_le_bytes(&ssm_dt_bias));
                let ssm_norm_off = slab.len();
                slab.extend_from_slice(&f32_slice_to_le_bytes(&ssm_norm));
                let region = backend.register_weight_bytes_copied(&slab).unwrap();

                for gdn_v_grouped in [false, true] {
                    let mut conv_state_gpu = backend
                        .alloc_shared_f32(history_len * conv_channels)
                        .unwrap();
                    conv_state_gpu.as_mut_slice::<f32>().unwrap().fill(0.0);
                    let mut gdn_state_gpu = backend
                        .alloc_shared_f32(num_v_heads * key_dim * val_dim)
                        .unwrap();
                    gdn_state_gpu.as_mut_slice::<f32>().unwrap().fill(0.0);

                    let mut qkv_buf = backend.alloc_shared_f32(conv_channels).unwrap();
                    let mut gate_buf = backend.alloc_shared_f32(val_total).unwrap();
                    let mut alpha_buf = backend.alloc_shared_f32(num_v_heads).unwrap();
                    let mut beta_buf = backend.alloc_shared_f32(num_v_heads).unwrap();
                    let out_buf = backend.alloc_shared_f32(val_total).unwrap();

                    // CPU reference state (matching native_bonsai.rs exactly).
                    let mut conv_hist_cpu = vec![0.0f32; history_len * conv_channels];
                    let mut conv_cursor = 0usize;
                    let mut state_cpu = vec![0.0f32; num_v_heads * val_dim * key_dim];

                    let mut max_conv_diff = 0.0f32;
                    let mut max_out_diff = 0.0f32;

                    // Run 5 sequential tokens to verify ring buffer wraparound AND multi-step state decay/update!
                    for _step in 0..5 {
                        let qkv_raw: Vec<f32> =
                            (0..conv_channels).map(|_| rng.next_f32(0.8)).collect();
                        let z_gate: Vec<f32> = (0..val_total).map(|_| rng.next_f32(2.0)).collect();
                        let alpha_raw: Vec<f32> =
                            (0..num_v_heads).map(|_| rng.next_f32(1.5)).collect();
                        let beta_raw: Vec<f32> =
                            (0..num_v_heads).map(|_| rng.next_f32(1.5)).collect();

                        qkv_buf
                            .as_mut_slice::<f32>()
                            .unwrap()
                            .copy_from_slice(&qkv_raw);
                        gate_buf
                            .as_mut_slice::<f32>()
                            .unwrap()
                            .copy_from_slice(&z_gate);
                        alpha_buf
                            .as_mut_slice::<f32>()
                            .unwrap()
                            .copy_from_slice(&alpha_raw);
                        beta_buf
                            .as_mut_slice::<f32>()
                            .unwrap()
                            .copy_from_slice(&beta_raw);

                        // Execute conv1d_silu (IN-PLACE!) -> memory_barrier -> gdn_recurrent_step in ONE command buffer!
                        let mut batch = backend.begin_concurrent_batch().unwrap();
                        batch
                            .encode_gdn_conv1d_silu(
                                &qkv_buf,
                                0,
                                &qkv_buf,
                                0,
                                &conv_state_gpu,
                                0,
                                &region,
                                conv_w_off,
                                GgmlType::F32,
                                conv_cursor as u32,
                                conv_channels,
                                kernel_len,
                            )
                            .unwrap();
                        batch.memory_barrier().unwrap();
                        batch
                            .encode_gdn_recurrent_step(
                                &qkv_buf,
                                0,
                                &gate_buf,
                                0,
                                &alpha_buf,
                                0,
                                &beta_buf,
                                0,
                                &region,
                                ssm_a_off,
                                GgmlType::F32,
                                ssm_dt_off,
                                GgmlType::F32,
                                ssm_norm_off,
                                GgmlType::F32,
                                &gdn_state_gpu,
                                0,
                                &out_buf,
                                0,
                                num_k_heads,
                                num_v_heads,
                                key_dim,
                                val_dim,
                                rms_eps,
                                gdn_v_grouped,
                            )
                            .unwrap();
                        batch.commit_and_wait().unwrap();

                        // CPU reference for this step (exact native_bonsai.rs math).
                        let mut conv_out_cpu = vec![0.0f32; conv_channels];
                        for c in 0..conv_channels {
                            let w_row = &conv_w[c * kernel_len..(c + 1) * kernel_len];
                            let mut acc = qkv_raw[c] * w_row[kernel_len - 1];
                            for (tap, &w_tap) in w_row.iter().enumerate().take(history_len) {
                                let lag = history_len - tap;
                                let slot = (conv_cursor + history_len - lag) % history_len;
                                acc += conv_hist_cpu[slot * conv_channels + c] * w_tap;
                            }
                            conv_out_cpu[c] = acc / (1.0 + (-acc).exp());
                        }
                        conv_hist_cpu
                            [conv_cursor * conv_channels..(conv_cursor + 1) * conv_channels]
                            .copy_from_slice(&qkv_raw);
                        conv_cursor = (conv_cursor + 1) % history_len;

                        let qkv_gpu_post = qkv_buf.as_slice::<f32>().unwrap();
                        for c in 0..conv_channels {
                            max_conv_diff =
                                max_conv_diff.max((qkv_gpu_post[c] - conv_out_cpu[c]).abs());
                        }

                        // L2-normalize Q and K heads (`x / max(sqrt(sum(x^2)), rms_eps)`).
                        for head in conv_out_cpu[..2 * key_total].chunks_exact_mut(key_dim) {
                            let sum_sq: f64 =
                                head.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
                            let scale = 1.0f32 / (sum_sq.sqrt() as f32).max(rms_eps);
                            for v in head.iter_mut() {
                                *v *= scale;
                            }
                        }

                        let mut gdn_out_cpu = vec![0.0f32; val_total];
                        let head_mat = key_dim * val_dim;
                        for vh in 0..num_v_heads {
                            let kh = vh % num_k_heads;
                            let q_d = &conv_out_cpu[kh * key_dim..(kh + 1) * key_dim];
                            let k_d = &conv_out_cpu
                                [key_total + kh * key_dim..key_total + (kh + 1) * key_dim];
                            let v_d = &conv_out_cpu
                                [2 * key_total + vh * val_dim..2 * key_total + (vh + 1) * val_dim];

                            let beta_val = 1.0 / (1.0 + (-beta_raw[vh]).exp());
                            let a_in = alpha_raw[vh] + ssm_dt_bias[vh];
                            let sp = if a_in > 20.0 {
                                a_in
                            } else {
                                (1.0 + a_in.exp()).ln()
                            };
                            let g_val = (ssm_a[vh] * sp).exp();

                            let s_head = &mut state_cpu[vh * head_mat..(vh + 1) * head_mat];
                            let mut y_head = vec![0.0f32; val_dim];
                            for j in 0..val_dim {
                                let row = &mut s_head[j * key_dim..(j + 1) * key_dim];
                                let mut sk = 0.0f32;
                                for i in 0..key_dim {
                                    sk += row[i] * k_d[i];
                                }
                                let delta_j = (v_d[j] - sk * g_val) * beta_val;
                                let mut y_acc = 0.0f32;
                                for i in 0..key_dim {
                                    let u = row[i] * g_val + delta_j * k_d[i];
                                    row[i] = u;
                                    y_acc += u * q_d[i];
                                }
                                y_head[j] = y_acc * q_scale;
                            }

                            // Per-head gated RMSNorm: rms_norm(y, ssm_norm, rms_eps) * silu(z).
                            let sum_sq: f64 =
                                y_head.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
                            let inv_rms = (1.0
                                / (sum_sq / val_dim as f64 + f64::from(rms_eps)).sqrt())
                                as f32;
                            let dst_head = if gdn_v_grouped {
                                let ratio = num_v_heads / num_k_heads;
                                kh * ratio + (vh / num_k_heads)
                            } else {
                                vh
                            };
                            for j in 0..val_dim {
                                let z = z_gate[vh * val_dim + j];
                                let silu_z = z / (1.0 + (-z).exp());
                                gdn_out_cpu[dst_head * val_dim + j] =
                                    (y_head[j] * inv_rms * ssm_norm[j]) * silu_z;
                            }
                        }

                        let gpu_out = out_buf.as_slice::<f32>().unwrap();
                        for i in 0..val_total {
                            max_out_diff = max_out_diff.max((gpu_out[i] - gdn_out_cpu[i]).abs());
                        }
                    }

                    // Also verify final GPU state S_gpu[vh, k, v] matches transposed CPU state S_cpu[vh, v, k]!
                    let s_gpu = gdn_state_gpu.as_slice::<f32>().unwrap();
                    let mut max_state_diff = 0.0f32;
                    for vh in 0..num_v_heads {
                        for k in 0..key_dim {
                            for v in 0..val_dim {
                                let gpu_val = s_gpu[(vh * key_dim + k) * val_dim + v];
                                let cpu_val = state_cpu[(vh * val_dim + v) * key_dim + k];
                                max_state_diff = max_state_diff.max((gpu_val - cpu_val).abs());
                            }
                        }
                    }

                    eprintln!(
                        "[Metal Accuracy] GDN {num_v_heads}x{key_dim}x{val_dim} (grouped={gdn_v_grouped}): conv={max_conv_diff:.3e} out={max_out_diff:.3e} state={max_state_diff:.3e}"
                    );
                    assert!(
                        max_conv_diff < 1e-5,
                        "gdn_conv1d_silu ({key_dim}x{val_dim}, grouped={gdn_v_grouped}) max_abs_diff={max_conv_diff:.6e}"
                    );
                    assert!(
                        max_out_diff < 1e-4,
                        "gdn_recurrent_step ({key_dim}x{val_dim}, grouped={gdn_v_grouped}) output max_abs_diff={max_out_diff:.6e}"
                    );
                    assert!(
                        max_state_diff < 1e-4,
                        "gdn_recurrent_step ({key_dim}x{val_dim}, grouped={gdn_v_grouped}) state max_abs_diff={max_state_diff:.6e}"
                    );
                }
            }
        }

        #[test]
        fn metal_bonsai_full_attn_step_matches_cpu() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0xfa11_a77e_0024_0256);

            // Test BOTH Bonsai-27B fast path (head_dim=256, rope_dim=64) AND general path (head_dim=128, rope_dim=32).
            for (n_head, n_kv_heads, head_dim, rope_dim, n_steps) in [
                (24usize, 4usize, 256usize, 64usize, 12usize),
                (8usize, 2usize, 128usize, 32usize, 10usize),
            ] {
                let rope_freq_base = 10_000_000.0f32;
                let rms_eps = 1e-6f32;
                let attn_scale = 1.0f32 / (head_dim as f32).sqrt();
                let gqa_group = n_head / n_kv_heads;
                let max_ctx = n_steps + 4;

                let q_norm: Vec<f32> = (0..head_dim).map(|_| rng.next_f32(0.5) + 0.9).collect();
                let k_norm: Vec<f32> = (0..head_dim).map(|_| rng.next_f32(0.5) + 0.9).collect();

                let mut slab = vec![0u8; 24];
                let qn_off = slab.len();
                slab.extend_from_slice(&f32_slice_to_le_bytes(&q_norm));
                let kn_off = slab.len();
                slab.extend_from_slice(&f32_slice_to_le_bytes(&k_norm));
                let region = backend.register_weight_bytes_copied(&slab).unwrap();

                let k_cache_gpu = backend
                    .alloc_shared_f16(max_ctx * n_kv_heads * head_dim)
                    .unwrap();
                let v_cache_gpu = backend
                    .alloc_shared_f16(max_ctx * n_kv_heads * head_dim)
                    .unwrap();
                let mut q_full_buf = backend.alloc_shared_f32(n_head * head_dim * 2).unwrap();
                let mut k_buf = backend.alloc_shared_f32(n_kv_heads * head_dim).unwrap();
                let mut v_buf = backend.alloc_shared_f32(n_kv_heads * head_dim).unwrap();
                let attn_out_buf = backend.alloc_shared_f32(n_head * head_dim).unwrap();

                // CPU reference with F16 KV cache (exact apples-to-apples precision).
                let mut k_cache_cpu: Vec<Vec<f32>> = Vec::with_capacity(n_steps);
                let mut v_cache_cpu: Vec<Vec<f32>> = Vec::with_capacity(n_steps);
                let half_rope = rope_dim / 2;
                let inv_freq: Vec<f64> = (0..half_rope)
                    .map(|i| f64::from(rope_freq_base).powf(-(2.0 * i as f64) / (rope_dim as f64)))
                    .collect();

                let mut max_diff = 0.0f32;
                for pos in 0..n_steps {
                    let q_full_raw: Vec<f32> = (0..n_head * head_dim * 2)
                        .map(|_| rng.next_f32(1.2))
                        .collect();
                    let k_raw: Vec<f32> = (0..n_kv_heads * head_dim)
                        .map(|_| rng.next_f32(1.2))
                        .collect();
                    let v_raw: Vec<f32> = (0..n_kv_heads * head_dim)
                        .map(|_| rng.next_f32(1.0))
                        .collect();

                    q_full_buf
                        .as_mut_slice::<f32>()
                        .unwrap()
                        .copy_from_slice(&q_full_raw);
                    k_buf.as_mut_slice::<f32>().unwrap().copy_from_slice(&k_raw);
                    v_buf.as_mut_slice::<f32>().unwrap().copy_from_slice(&v_raw);

                    let mut batch = backend.begin_concurrent_batch().unwrap();
                    batch
                        .encode_bonsai_full_attn_step(
                            &q_full_buf,
                            0,
                            &k_buf,
                            0,
                            &v_buf,
                            0,
                            &region,
                            qn_off,
                            GgmlType::F32,
                            kn_off,
                            GgmlType::F32,
                            &k_cache_gpu,
                            0,
                            &v_cache_gpu,
                            0,
                            &attn_out_buf,
                            0,
                            n_head,
                            n_kv_heads,
                            head_dim,
                            rope_dim,
                            rope_freq_base,
                            pos,
                            rms_eps,
                        )
                        .unwrap();
                    batch.commit_and_wait().unwrap();

                    // CPU reference step.
                    let cos: Vec<f32> = inv_freq
                        .iter()
                        .map(|&f| (pos as f64 * f).cos() as f32)
                        .collect();
                    let sin: Vec<f32> = inv_freq
                        .iter()
                        .map(|&f| (pos as f64 * f).sin() as f32)
                        .collect();

                    let rms_and_rope = |vec: &mut [f32], w: &[f32]| {
                        let sum_sq: f64 = vec.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
                        let inv_rms =
                            (1.0 / (sum_sq / vec.len() as f64 + f64::from(rms_eps)).sqrt()) as f32;
                        for (x, &wi) in vec.iter_mut().zip(w.iter()) {
                            *x = *x * inv_rms * wi;
                        }
                        for i in 0..half_rope {
                            let a = vec[i];
                            let b = vec[i + half_rope];
                            vec[i] = a * cos[i] - b * sin[i];
                            vec[i + half_rope] = a * sin[i] + b * cos[i];
                        }
                    };

                    let mut k_step = k_raw.clone();
                    for kh in 0..n_kv_heads {
                        rms_and_rope(&mut k_step[kh * head_dim..(kh + 1) * head_dim], &k_norm);
                    }
                    // Quantize CPU KV to F16 identically to GPU F16 KV cache.
                    let k_f16: Vec<f32> = k_step
                        .iter()
                        .map(|&x| crate::engine::quant_kernels::f16_to_f32(f32_to_f16(x)))
                        .collect();
                    let v_f16: Vec<f32> = v_raw
                        .iter()
                        .map(|&x| crate::engine::quant_kernels::f16_to_f32(f32_to_f16(x)))
                        .collect();
                    k_cache_cpu.push(k_f16);
                    v_cache_cpu.push(v_f16);

                    let gpu_out = attn_out_buf.as_slice::<f32>().unwrap();
                    for h in 0..n_head {
                        let kv_h = h / gqa_group;
                        let mut q_h =
                            q_full_raw[h * 2 * head_dim..h * 2 * head_dim + head_dim].to_vec();
                        let q_gate =
                            &q_full_raw[h * 2 * head_dim + head_dim..(h + 1) * 2 * head_dim];
                        rms_and_rope(&mut q_h, &q_norm);

                        let mut scores = Vec::with_capacity(pos + 1);
                        let mut max_s = f32::NEG_INFINITY;
                        for kt_all in &k_cache_cpu {
                            let kt = &kt_all[kv_h * head_dim..(kv_h + 1) * head_dim];
                            let dot: f32 = q_h.iter().zip(kt.iter()).map(|(&a, &b)| a * b).sum();
                            let s = dot * attn_scale;
                            scores.push(s);
                            max_s = max_s.max(s);
                        }
                        let mut exp_sum = 0.0f32;
                        for s in &mut scores {
                            *s = (*s - max_s).exp();
                            exp_sum += *s;
                        }
                        for s in &mut scores {
                            *s /= exp_sum;
                        }
                        let mut ctx = vec![0.0f32; head_dim];
                        for (t, &w) in scores.iter().enumerate() {
                            let vt = &v_cache_cpu[t][kv_h * head_dim..(kv_h + 1) * head_dim];
                            for d in 0..head_dim {
                                ctx[d] += w * vt[d];
                            }
                        }
                        for d in 0..head_dim {
                            let sig = 1.0 / (1.0 + (-q_gate[d]).exp());
                            let expected = ctx[d] * sig;
                            let diff = (gpu_out[h * head_dim + d] - expected).abs();
                            max_diff = max_diff.max(diff);
                        }
                    }
                }
                eprintln!(
                    "[Metal Accuracy] bonsai_full_attn_step (n_head={n_head}, head_dim={head_dim}, rope_dim={rope_dim}, steps={n_steps}): max_abs_diff={max_diff:.3e}"
                );
                assert!(
                    max_diff < 1e-4,
                    "bonsai_full_attn_step (head_dim={head_dim}) max_abs_diff={max_diff:.6e}"
                );
            }
        }

        #[test]
        fn metal_inkling2_fused_moe_situ_glu_and_weighted_sum_match_cpu() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x1a41_0008_1152_2304);

            // Exact Inkling-2-Mini MoE dimensions (scaled cols for fast test, exact k_used=8,
            // beta=4.0, lb=25.0) executing ALL 8 experts + SiTU-GLU + 8 downs + weighted sum
            // in ONE SINGLE Metal command buffer!
            let k_used = 8usize;
            let n_embd = 512usize;
            let inter_dim = 256usize;
            let gate_up_rows = 2 * inter_dim;
            let situ_beta = 4.0f32;
            let situ_lb = 25.0f32;

            let mut slab = Vec::new();
            let mut gu_offs = Vec::with_capacity(k_used);
            let mut dn_offs = Vec::with_capacity(k_used);
            let mut gu_raws = Vec::with_capacity(k_used);
            let mut dn_raws = Vec::with_capacity(k_used);
            for _ in 0..k_used {
                let gu = make_synthetic_weights(GgmlType::Iq4Nl, gate_up_rows, n_embd, &mut rng);
                gu_offs.push(slab.len());
                slab.extend_from_slice(&gu);
                gu_raws.push(gu);

                let dn = make_synthetic_weights(GgmlType::Q4K, n_embd, inter_dim, &mut rng);
                dn_offs.push(slab.len());
                slab.extend_from_slice(&dn);
                dn_raws.push(dn);
            }
            let region = backend.register_weight_bytes_copied(&slab).unwrap();

            let x: Vec<f32> = (0..n_embd).map(|_| rng.next_f32(0.08)).collect();
            let raw_w: Vec<f32> = (0..k_used).map(|_| rng.next_f32(1.0).abs() + 0.1).collect();
            let w_sum: f32 = raw_w.iter().sum();
            let routing_weights: Vec<f32> = raw_w.iter().map(|&w| w / w_sum).collect();
            let shared_vec: Vec<f32> = (0..n_embd).map(|_| rng.next_f32(0.5)).collect();

            // Standalone SiTU-GLU and moe_weighted_sum verification (< 1e-5 max abs diff).
            let raw_gu: Vec<f32> = (0..k_used * gate_up_rows)
                .map(|_| rng.next_f32(6.0))
                .collect();
            let raw_gu_buf = backend.upload_f32(&raw_gu).unwrap();
            let standalone_hid_buf = backend.alloc_shared_f32(k_used * inter_dim).unwrap();
            let raw_exp_outs: Vec<f32> = (0..k_used * n_embd).map(|_| rng.next_f32(2.0)).collect();
            let raw_exp_outs_buf = backend.upload_f32(&raw_exp_outs).unwrap();
            let standalone_sum_buf = backend.alloc_shared_f32(n_embd).unwrap();
            {
                let mut sb = backend.begin_concurrent_batch().unwrap();
                sb.encode_situ_glu_batch(
                    &raw_gu_buf,
                    0,
                    &standalone_hid_buf,
                    0,
                    k_used,
                    inter_dim,
                    situ_beta,
                    situ_lb,
                )
                .unwrap();
                sb.encode_moe_weighted_sum(
                    &raw_exp_outs_buf,
                    0,
                    &routing_weights,
                    None,
                    &standalone_sum_buf,
                    0,
                    n_embd,
                )
                .unwrap();
                sb.commit_and_wait().unwrap();
            }
            let st_hid_gpu = standalone_hid_buf.as_slice::<f32>().unwrap();
            let mut max_situ_diff = 0.0f32;
            for e in 0..k_used {
                for i in 0..inter_dim {
                    let g = raw_gu[e * gate_up_rows + i];
                    let u = raw_gu[e * gate_up_rows + inter_dim + i];
                    let cpu = (situ_beta * (g / situ_beta).tanh() / (1.0 + (-g).exp()))
                        * (situ_lb * (u / situ_lb).tanh());
                    max_situ_diff = max_situ_diff.max((st_hid_gpu[e * inter_dim + i] - cpu).abs());
                }
            }
            assert!(
                max_situ_diff < 1e-5,
                "standalone situ_glu_batch max_abs_diff={max_situ_diff:.6e}"
            );
            let st_sum_gpu = standalone_sum_buf.as_slice::<f32>().unwrap();
            let mut max_sum_diff = 0.0f32;
            for i in 0..n_embd {
                let cpu: f32 = (0..k_used)
                    .map(|e| routing_weights[e] * raw_exp_outs[e * n_embd + i])
                    .sum();
                max_sum_diff = max_sum_diff.max((st_sum_gpu[i] - cpu).abs());
            }
            assert!(
                max_sum_diff < 1e-5,
                "standalone moe_weighted_sum max_abs_diff={max_sum_diff:.6e}"
            );

            let x_buf = backend.upload_f32(&x).unwrap();
            let shared_buf = backend.upload_f32(&shared_vec).unwrap();
            let gu_buf = backend.alloc_shared_f32(k_used * gate_up_rows).unwrap();
            let hid_buf = backend.alloc_shared_f32(k_used * inter_dim).unwrap();
            let exp_out_buf = backend.alloc_shared_f32(k_used * n_embd).unwrap();
            let moe_out_no_shared = backend.alloc_shared_f32(n_embd).unwrap();
            let moe_out_with_shared = backend.alloc_shared_f32(n_embd).unwrap();

            // ONE single concurrent Metal command buffer for the ENTIRE 8-expert MoE block!
            let mut batch = backend.begin_concurrent_batch().unwrap();
            for (e, &gu_off) in gu_offs.iter().enumerate().take(k_used) {
                batch
                    .encode_matvec_quant(
                        GgmlType::Iq4Nl,
                        &region,
                        gu_off,
                        gate_up_rows,
                        n_embd,
                        &x_buf,
                        0,
                        &gu_buf,
                        e * gate_up_rows * 4,
                    )
                    .unwrap();
            }
            batch.memory_barrier().unwrap();
            batch
                .encode_situ_glu_batch(
                    &gu_buf, 0, &hid_buf, 0, k_used, inter_dim, situ_beta, situ_lb,
                )
                .unwrap();
            batch.memory_barrier().unwrap();
            for (e, &dn_off) in dn_offs.iter().enumerate().take(k_used) {
                batch
                    .encode_matvec_quant(
                        GgmlType::Q4K,
                        &region,
                        dn_off,
                        n_embd,
                        inter_dim,
                        &hid_buf,
                        e * inter_dim * 4,
                        &exp_out_buf,
                        e * n_embd * 4,
                    )
                    .unwrap();
            }
            batch.memory_barrier().unwrap();
            batch
                .encode_moe_weighted_sum(
                    &exp_out_buf,
                    0,
                    &routing_weights,
                    None,
                    &moe_out_no_shared,
                    0,
                    n_embd,
                )
                .unwrap();
            batch
                .encode_moe_weighted_sum(
                    &exp_out_buf,
                    0,
                    &routing_weights,
                    Some((&shared_buf, 0)),
                    &moe_out_with_shared,
                    0,
                    n_embd,
                )
                .unwrap();
            assert_eq!(batch.dispatch_count(), k_used + 1 + k_used + 2);
            batch.commit_and_wait().unwrap();

            // Exact CPU reference matching native_inkling2.rs.
            let gu_rb = metal_row_byte_size(GgmlType::Iq4Nl, n_embd).unwrap();
            let dn_rb = metal_row_byte_size(GgmlType::Q4K, inter_dim).unwrap();
            let mut cpu_moe = vec![0.0f32; n_embd];
            for e in 0..k_used {
                let mut gu_cpu = vec![0.0f32; gate_up_rows];
                for r in 0..gate_up_rows {
                    gu_cpu[r] = vec_dot_row_f32(
                        GgmlType::Iq4Nl,
                        &gu_raws[e][r * gu_rb..(r + 1) * gu_rb],
                        &x,
                        CpuIsa::Scalar,
                    )
                    .unwrap();
                }
                let (gate_s, up_s) = gu_cpu.split_at(inter_dim);
                let mut hid_cpu = vec![0.0f32; inter_dim];
                for i in 0..inter_dim {
                    let g = gate_s[i];
                    let u = up_s[i];
                    let sig = 1.0 / (1.0 + (-g).exp());
                    let act = situ_beta * (g / situ_beta).tanh() * sig;
                    let lin = situ_lb * (u / situ_lb).tanh();
                    hid_cpu[i] = act * lin;
                }
                for r in 0..n_embd {
                    let v = vec_dot_row_f32(
                        GgmlType::Q4K,
                        &dn_raws[e][r * dn_rb..(r + 1) * dn_rb],
                        &hid_cpu,
                        CpuIsa::Scalar,
                    )
                    .unwrap();
                    cpu_moe[r] += routing_weights[e] * v;
                }
            }

            let gpu_no_sh = moe_out_no_shared.as_slice::<f32>().unwrap();
            let gpu_with_sh = moe_out_with_shared.as_slice::<f32>().unwrap();
            let mut max_diff_no_sh = 0.0f32;
            let mut max_diff_with_sh = 0.0f32;
            for r in 0..n_embd {
                max_diff_no_sh = max_diff_no_sh.max((gpu_no_sh[r] - cpu_moe[r]).abs());
                max_diff_with_sh =
                    max_diff_with_sh.max((gpu_with_sh[r] - (cpu_moe[r] + shared_vec[r])).abs());
            }
            eprintln!(
                "[Metal Accuracy] Inkling-2 MoE: situ_glu={max_situ_diff:.3e} weighted_sum={max_sum_diff:.3e} fused_8exp_no_shared={max_diff_no_sh:.3e} fused_8exp_with_shared={max_diff_with_sh:.3e}"
            );
            assert!(
                max_diff_no_sh < 1e-4,
                "fused 8-expert MoE (no shared) max_abs_diff={max_diff_no_sh:.6e}"
            );
            assert!(
                max_diff_with_sh < 1e-4,
                "fused 8-expert MoE (with shared) max_abs_diff={max_diff_with_sh:.6e}"
            );

            // Also verify SiTU-GLU edge case: situ_linear_beta = 0.0 (unbounded linear up) + extreme gate outliers.
            let mut edge_in = vec![0.0f32; 2 * 64];
            for i in 0..64 {
                edge_in[i] = rng.next_f32(8.0);
                edge_in[64 + i] = rng.next_f32(10.0);
            }
            edge_in[0] = -120.0;
            edge_in[1] = 120.0;
            let edge_in_buf = backend.upload_f32(&edge_in).unwrap();
            let edge_out_buf = backend.alloc_shared_f32(64).unwrap();
            let mut batch = backend.begin_batch().unwrap();
            batch
                .encode_situ_glu_batch(&edge_in_buf, 0, &edge_out_buf, 0, 1, 64, 4.0, 0.0)
                .unwrap();
            batch.commit_and_wait().unwrap();
            let edge_gpu = edge_out_buf.as_slice::<f32>().unwrap();
            let mut max_edge_diff = 0.0f32;
            for i in 0..64 {
                assert!(edge_gpu[i].is_finite());
                let g = edge_in[i];
                let u = edge_in[64 + i];
                let expected = 4.0 * (g / 4.0).tanh() * (1.0 / (1.0 + (-g).exp())) * u;
                max_edge_diff = max_edge_diff.max((edge_gpu[i] - expected).abs());
            }
            assert!(
                max_edge_diff < 1e-5,
                "situ_glu_batch (lb=0) max_abs_diff={max_edge_diff:.6e}"
            );
        }

        #[test]
        fn metal_multi_token_prefill_gemm_matches_cpu_across_all_formats() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x000b_a7c4_9876_5432);

            // Odd row count (37) exercises tail-row clamping; cols=512 covers all block sizes!
            let rows = 37usize;
            let cols = 512usize;

            // Test all 12 fused multi-token formats + representative fallback formats!
            let test_qtypes = [
                GgmlType::F32,
                GgmlType::F16,
                GgmlType::Bf16,
                GgmlType::Q8_0,
                GgmlType::Q4_0,
                GgmlType::Q4K,
                GgmlType::Q5K,
                GgmlType::Q6K,
                GgmlType::Iq4Nl,
                GgmlType::Iq4Xs,
                GgmlType::Iq3S,
                GgmlType::Ptq1_0,
                // Fallback formats (single-token batched inside same command buffer):
                GgmlType::Q2_0,
                GgmlType::Q3K,
                GgmlType::Iq2Xxs,
                GgmlType::Iq1S,
                GgmlType::Iq1M,
            ];

            // Test B=8 across all formats, plus B in {1, 3, 4, 8, 13, 16, 19} on PTQ1_0 & Q6_K
            // to cover all three compile-time tile sizes (4, 8, 16) AND multi-chunk B > 16!
            let mut worst_mt_diff = 0.0f32;
            let x8: Vec<f32> = (0..8 * cols).map(|_| rng.next_f32(0.8)).collect();
            for qtype in test_qtypes {
                let offset = 32usize;
                let w = make_synthetic_weights(qtype, rows, cols, &mut rng);
                let mut slab = vec![0x3cu8; offset];
                slab.extend_from_slice(&w);
                let region = backend.register_weight_bytes_copied(&slab).unwrap();

                let mut gpu_out = vec![0.0f32; 8 * rows];
                backend
                    .matvec_quant_multi_token(
                        qtype,
                        &region,
                        offset,
                        rows,
                        cols,
                        8,
                        &x8,
                        &mut gpu_out,
                    )
                    .unwrap_or_else(|e| {
                        panic!("multi-token B=8 failed for {}: {e:#}", qtype.name())
                    });

                let rb = metal_row_byte_size(qtype, cols).unwrap();
                let mut max_diff = 0.0f32;
                for t in 0..8 {
                    let xt = &x8[t * cols..(t + 1) * cols];
                    for r in 0..rows {
                        let cpu =
                            vec_dot_row_f32(qtype, &w[r * rb..(r + 1) * rb], xt, CpuIsa::Scalar)
                                .unwrap();
                        let diff = (gpu_out[t * rows + r] - cpu).abs();
                        max_diff = max_diff.max(diff);
                    }
                }
                worst_mt_diff = worst_mt_diff.max(max_diff);
                assert!(
                    max_diff < 1e-4,
                    "matvec_quant_multi_token(B=8) mismatch for {}: max_abs_diff={max_diff:.6e}",
                    qtype.name()
                );
            }
            eprintln!(
                "[Metal Accuracy] matvec_quant_multi_token(B=8) across 17 formats: worst_max_abs_diff={worst_mt_diff:.3e}"
            );

            // Verify all tile regimes: B=1 (delegates to single-token), B=3 (<=4), B=4, B=8, B=13 (<=16), B=16, B=19 (>16 chunked).
            for qtype in [GgmlType::Ptq1_0, GgmlType::Q6K, GgmlType::F32] {
                let w = make_synthetic_weights(qtype, rows, cols, &mut rng);
                let region = backend.register_weight_bytes_copied(&w).unwrap();
                let rb = metal_row_byte_size(qtype, cols).unwrap();

                for batch_size in [1usize, 3, 4, 8, 13, 16, 19] {
                    let xb: Vec<f32> = (0..batch_size * cols).map(|_| rng.next_f32(0.7)).collect();
                    let mut gpu_out = vec![0.0f32; batch_size * rows];
                    backend
                        .matvec_quant_multi_token(
                            qtype,
                            &region,
                            0,
                            rows,
                            cols,
                            batch_size,
                            &xb,
                            &mut gpu_out,
                        )
                        .unwrap();

                    let mut max_diff = 0.0f32;
                    for t in 0..batch_size {
                        let xt = &xb[t * cols..(t + 1) * cols];
                        for r in 0..rows {
                            let cpu = vec_dot_row_f32(
                                qtype,
                                &w[r * rb..(r + 1) * rb],
                                xt,
                                CpuIsa::Scalar,
                            )
                            .unwrap();
                            max_diff = max_diff.max((gpu_out[t * rows + r] - cpu).abs());
                        }
                    }
                    assert!(
                        max_diff < 1e-4,
                        "multi-token {} B={batch_size} max_abs_diff={max_diff:.6e}",
                        qtype.name()
                    );
                }
            }
        }

        #[test]
        fn metal_benchmark_gdn_and_multi_token_gemm() {
            use std::time::Instant;

            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0xbe4c_4aa0_2026);
            let gpu_name = backend.device_info().name.clone();

            // 1. Benchmark Bonsai-27B GDN recurrent step (48 heads x 128 x 128 = 3.0 MiB state/layer,
            // 48 layers chained in ONE command buffer to reflect true single-command-buffer decode!).
            let num_k_heads = 16usize;
            let num_v_heads = 48usize;
            let key_dim = 128usize;
            let val_dim = 128usize;
            let n_layers = 48usize;
            let layer_state_elems = num_v_heads * key_dim * val_dim;
            let layer_state_bytes = layer_state_elems * 4;

            let qkv_buf = backend
                .upload_f32(&vec![
                    0.1f32;
                    2 * num_k_heads * key_dim + num_v_heads * val_dim
                ])
                .unwrap();
            let gate_buf = backend
                .upload_f32(&vec![0.5f32; num_v_heads * val_dim])
                .unwrap();
            let alpha_buf = backend.upload_f32(&vec![0.1f32; num_v_heads]).unwrap();
            let beta_buf = backend.upload_f32(&vec![0.2f32; num_v_heads]).unwrap();
            let out_buf = backend.alloc_shared_f32(num_v_heads * val_dim).unwrap();
            let all_states = backend
                .alloc_shared_f32(n_layers * layer_state_elems)
                .unwrap();

            let mut w_slab = Vec::new();
            let a_off = 0usize;
            w_slab.extend_from_slice(&f32_slice_to_le_bytes(&vec![-0.1f32; num_v_heads]));
            let dt_off = w_slab.len();
            w_slab.extend_from_slice(&f32_slice_to_le_bytes(&vec![0.0f32; num_v_heads]));
            let norm_off = w_slab.len();
            w_slab.extend_from_slice(&f32_slice_to_le_bytes(&vec![1.0f32; val_dim]));
            let w_region = backend.register_weight_bytes_copied(&w_slab).unwrap();

            // Warmup (ramp GPU clocks to steady-state boost before timing).
            for _ in 0..4 {
                let mut b = backend.begin_batch().unwrap();
                for l in 0..n_layers {
                    b.encode_gdn_recurrent_step(
                        &qkv_buf,
                        0,
                        &gate_buf,
                        0,
                        &alpha_buf,
                        0,
                        &beta_buf,
                        0,
                        &w_region,
                        a_off,
                        GgmlType::F32,
                        dt_off,
                        GgmlType::F32,
                        norm_off,
                        GgmlType::F32,
                        &all_states,
                        l * layer_state_bytes,
                        &out_buf,
                        0,
                        num_k_heads,
                        num_v_heads,
                        key_dim,
                        val_dim,
                        1e-6,
                        true,
                    )
                    .unwrap();
                }
                b.commit_and_wait().unwrap();
            }

            let gdn_iters = 10usize;
            let t0 = Instant::now();
            for _ in 0..gdn_iters {
                let mut b = backend.begin_batch().unwrap();
                for l in 0..n_layers {
                    b.encode_gdn_recurrent_step(
                        &qkv_buf,
                        0,
                        &gate_buf,
                        0,
                        &alpha_buf,
                        0,
                        &beta_buf,
                        0,
                        &w_region,
                        a_off,
                        GgmlType::F32,
                        dt_off,
                        GgmlType::F32,
                        norm_off,
                        GgmlType::F32,
                        &all_states,
                        l * layer_state_bytes,
                        &out_buf,
                        0,
                        num_k_heads,
                        num_v_heads,
                        key_dim,
                        val_dim,
                        1e-6,
                        true,
                    )
                    .unwrap();
                }
                b.commit_and_wait().unwrap();
            }
            let gdn_48l_ms = t0.elapsed().as_secs_f64() * 1000.0 / (gdn_iters as f64);
            let gdn_1l_ms = gdn_48l_ms / (n_layers as f64);
            // Each layer reads + writes 3.0 MiB state (6.0 MiB minimum DRAM traffic per layer).
            let gdn_traffic_bytes = (n_layers * layer_state_bytes * 2) as f64;
            let gdn_gb_s = gdn_traffic_bytes / (gdn_48l_ms / 1000.0) / 1e9;
            eprintln!(
                "[Metal Bench | {gpu_name}] GDN 48x(48x128x128): {gdn_48l_ms:.3} ms total ({gdn_1l_ms:.4} ms/layer, {gdn_gb_s:.1} GB/s R+W)"
            );
            assert!(gdn_48l_ms > 0.0 && gdn_48l_ms.is_finite());

            // 2. Benchmark multi-token GEMM (B=8 and B=16 vs B=1) on real 5120x5120 PTQ1_0, IQ4_XS, Q6_K!
            let rows = 5120usize;
            let cols = 5120usize;
            let x16: Vec<f32> = (0..16 * cols).map(|_| rng.next_f32(0.5)).collect();
            let x_buf = backend.upload_f32(&x16).unwrap();
            let out_buf = backend.alloc_shared_f32(16 * rows).unwrap();

            for qtype in [GgmlType::Ptq1_0, GgmlType::Iq4Xs, GgmlType::Q6K] {
                let w = make_synthetic_weights(qtype, rows, cols, &mut rng);
                let w_bytes = w.len() as f64;
                let region = backend.register_weight_bytes_copied(&w).unwrap();

                // Warmup + measure B=1, B=8, B=16 (10 dispatches in one command buffer to amortize submit).
                let n_rep = 8usize;
                let bench_b = |bs: usize| -> f64 {
                    {
                        let mut enc = backend.begin_batch().unwrap();
                        enc.encode_matvec_multi_token(
                            qtype, &region, 0, rows, cols, bs, &x_buf, 0, &out_buf, 0,
                        )
                        .unwrap();
                        enc.commit_and_wait().unwrap();
                    }
                    let start = Instant::now();
                    let mut enc = backend.begin_batch().unwrap();
                    for _ in 0..n_rep {
                        enc.encode_matvec_multi_token(
                            qtype, &region, 0, rows, cols, bs, &x_buf, 0, &out_buf, 0,
                        )
                        .unwrap();
                    }
                    enc.commit_and_wait().unwrap();
                    start.elapsed().as_secs_f64() * 1000.0 / (n_rep as f64)
                };

                let ms_b1 = bench_b(1);
                let ms_b8 = bench_b(8);
                let ms_b16 = bench_b(16);
                let bw_b1 = w_bytes / (ms_b1 / 1000.0) / 1e9;
                let eff_bw_b8 = (w_bytes * 8.0) / (ms_b8 / 1000.0) / 1e9;
                let raw_bw_b8 = w_bytes / (ms_b8 / 1000.0) / 1e9;
                let speedup_b8 = (ms_b1 * 8.0) / ms_b8;
                let speedup_b16 = (ms_b1 * 16.0) / ms_b16;
                eprintln!(
                    "[Metal Bench | {gpu_name}] {:6} 5120x5120 ({:.2} MiB): B=1 {:.3} ms ({:.1} GB/s) | B=8 {:.3} ms ({:.1} GB/s weight / {:.1} GB/s eff, {:.2}x) | B=16 {:.3} ms ({:.2}x)",
                    qtype.name(),
                    w_bytes / (1024.0 * 1024.0),
                    ms_b1,
                    bw_b1,
                    ms_b8,
                    raw_bw_b8,
                    eff_bw_b8,
                    speedup_b8,
                    ms_b16,
                    speedup_b16
                );
                assert!(ms_b8 > 0.0 && ms_b8.is_finite());
            }
        }

        #[test]
        fn metal_misaligned_offsets_and_packed_batch_match_cpu() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x16b0_a119_face_cafe);

            // 1. Packed `matvec_quant_batch` with a leading non-multiple-of-4 F32 job
            // (in_cols = 5 -> previously misaligned all subsequent packed activations!).
            let rows = 37usize;
            let cols_odd = 5usize;
            let cols_q = 256usize;
            let w_odd = make_synthetic_weights(GgmlType::F32, rows, cols_odd, &mut rng);
            let r_odd = backend.register_weight_bytes_copied(&w_odd).unwrap();
            let x_odd: Vec<f32> = (0..cols_odd).map(|_| rng.next_f32(1.0)).collect();

            let quant_types = [
                GgmlType::F32,
                GgmlType::F16,
                GgmlType::Q8_0,
                GgmlType::Q4K,
                GgmlType::Q5K,
                GgmlType::Iq4Xs,
            ];
            let cpu_matvec_ref = |qt: GgmlType,
                                  w: &[u8],
                                  n_rows: usize,
                                  n_cols: usize,
                                  x: &[f32],
                                  out: &mut [f32]| {
                let rb = metal_row_byte_size(qt, n_cols).unwrap();
                for r in 0..n_rows {
                    out[r] =
                        vec_dot_row_f32(qt, &w[r * rb..(r + 1) * rb], x, CpuIsa::Scalar).unwrap();
                }
            };
            let mut q_weights = Vec::new();
            let mut q_regions = Vec::new();
            let mut q_xs = Vec::new();
            let mut q_cpu_refs = Vec::new();
            for &qt in &quant_types {
                let w = make_synthetic_weights(qt, rows, cols_q, &mut rng);
                let x: Vec<f32> = (0..cols_q).map(|_| rng.next_f32(0.8)).collect();
                let mut ref_out = vec![0.0f32; rows];
                cpu_matvec_ref(qt, &w, rows, cols_q, &x, &mut ref_out);
                let reg = backend.register_weight_bytes_copied(&w).unwrap();
                q_weights.push(w);
                q_regions.push(reg);
                q_xs.push(x);
                q_cpu_refs.push(ref_out);
            }

            let mut cpu_odd = vec![0.0f32; rows];
            cpu_matvec_ref(GgmlType::F32, &w_odd, rows, cols_odd, &x_odd, &mut cpu_odd);

            let mut gpu_odd = vec![0.0f32; rows];
            let mut gpu_outs: Vec<Vec<f32>> =
                (0..quant_types.len()).map(|_| vec![0.0f32; rows]).collect();
            {
                let mut jobs: Vec<MetalMatvecJob<'_>> = Vec::with_capacity(1 + quant_types.len());
                jobs.push(MetalMatvecJob {
                    qtype: GgmlType::F32,
                    region: &r_odd,
                    byte_offset: 0,
                    out_rows: rows,
                    in_cols: cols_odd,
                    x: &x_odd,
                    out: &mut gpu_odd,
                });
                for (idx, out_vec) in gpu_outs.iter_mut().enumerate() {
                    jobs.push(MetalMatvecJob {
                        qtype: quant_types[idx],
                        region: &q_regions[idx],
                        byte_offset: 0,
                        out_rows: rows,
                        in_cols: cols_q,
                        x: &q_xs[idx],
                        out: out_vec.as_mut_slice(),
                    });
                }
                backend.matvec_quant_batch(&mut jobs).unwrap();
            }

            let odd_diff = gpu_odd
                .iter()
                .zip(cpu_odd.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                odd_diff < 1e-4,
                "packed batch leading F32(in_cols=5) diff={odd_diff:.6e}"
            );
            for (idx, &qt) in quant_types.iter().enumerate() {
                let diff = gpu_outs[idx]
                    .iter()
                    .zip(q_cpu_refs[idx].iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    diff < 1e-4,
                    "packed batch after in_cols=5 {} diff={diff:.6e}",
                    qt.name()
                );
            }

            // 2. Direct `encode_matvec_quant` with explicitly non-16B-aligned
            // `x_byte_offset` (4, 8, 12 bytes) AND non-16B-aligned `weight_byte_offset`
            // (including 4/8/12 for F32 and 2/6/10 for F16).
            for (idx, &qt) in quant_types.iter().enumerate() {
                let w_offsets: &[usize] = match qt {
                    GgmlType::F16 => &[2, 6, 10],
                    _ => &[4, 8, 12],
                };
                for (&x_elem_pad, &w_byte_pad) in [1usize, 2, 3].iter().zip(w_offsets.iter()) {
                    let mut padded_w = vec![0xA5u8; w_byte_pad];
                    padded_w.extend_from_slice(&q_weights[idx]);
                    let reg = backend.register_weight_bytes_copied(&padded_w).unwrap();

                    let mut padded_x = vec![99.0f32; x_elem_pad];
                    padded_x.extend_from_slice(&q_xs[idx]);
                    let x_buf = backend.upload_f32(&padded_x).unwrap();
                    let out_buf = backend.alloc_shared_f32(rows + 3).unwrap();

                    let mut enc = backend.begin_batch().unwrap();
                    enc.encode_matvec_quant(
                        qt,
                        &reg,
                        w_byte_pad,
                        rows,
                        cols_q,
                        &x_buf,
                        x_elem_pad * 4,
                        &out_buf,
                        4, // 4-byte-aligned non-16B out_byte_offset
                    )
                    .unwrap();
                    enc.commit_and_wait().unwrap();

                    let gpu = &out_buf.as_slice::<f32>().unwrap()[1..1 + rows];
                    let diff = gpu
                        .iter()
                        .zip(q_cpu_refs[idx].iter())
                        .map(|(&a, &b)| (a - b).abs())
                        .fold(0.0f32, f32::max);
                    assert!(
                        diff < 1e-4,
                        "misaligned {} (w_off={w_byte_pad}, x_off={}) diff={diff:.6e}",
                        qt.name(),
                        x_elem_pad * 4
                    );
                }
            }

            // 3. `matvec_f32` (`matvec_quant` + `matvec_quant_batch`) with non-multiple-of-4
            // `in_cols` (5 and 131) AND 4-mod-16 `weight_byte_offset` (`byte_offset = 4` and `12`).
            for non4_cols in [5usize, 131] {
                let raw_w = make_synthetic_weights(GgmlType::F32, rows, non4_cols, &mut rng);
                let x_non4: Vec<f32> = (0..non4_cols).map(|_| rng.next_f32(1.0)).collect();
                let mut ref_non4 = vec![0.0f32; rows];
                cpu_matvec_ref(
                    GgmlType::F32,
                    &raw_w,
                    rows,
                    non4_cols,
                    &x_non4,
                    &mut ref_non4,
                );

                for w_off in [4usize, 12] {
                    let mut slab = vec![0x3Cu8; w_off];
                    slab.extend_from_slice(&raw_w);
                    let reg = backend.register_weight_bytes_copied(&slab).unwrap();

                    let mut single_out = vec![0.0f32; rows];
                    backend
                        .matvec_quant(
                            GgmlType::F32,
                            &reg,
                            w_off,
                            rows,
                            non4_cols,
                            &x_non4,
                            &mut single_out,
                        )
                        .unwrap();

                    let mut batch_out_0 = vec![0.0f32; rows];
                    let mut batch_out_1 = vec![0.0f32; rows];
                    {
                        let mut jobs = [
                            MetalMatvecJob {
                                qtype: GgmlType::F32,
                                region: &reg,
                                byte_offset: w_off,
                                out_rows: rows,
                                in_cols: non4_cols,
                                x: &x_non4,
                                out: &mut batch_out_0,
                            },
                            MetalMatvecJob {
                                qtype: GgmlType::Q8_0,
                                region: &q_regions[2],
                                byte_offset: 0,
                                out_rows: rows,
                                in_cols: cols_q,
                                x: &q_xs[2],
                                out: &mut batch_out_1,
                            },
                        ];
                        backend.matvec_quant_batch(&mut jobs).unwrap();
                    }

                    for (label, got) in [("single", &single_out), ("batch", &batch_out_0)] {
                        let d = got
                            .iter()
                            .zip(ref_non4.iter())
                            .map(|(&a, &b)| (a - b).abs())
                            .fold(0.0f32, f32::max);
                        assert!(
                            d < 1e-4,
                            "matvec_f32 {label} (in_cols={non4_cols}, byte_offset={w_off}) diff={d:.6e}"
                        );
                    }
                    let q8_diff = batch_out_1
                        .iter()
                        .zip(q_cpu_refs[2].iter())
                        .map(|(&a, &b)| (a - b).abs())
                        .fold(0.0f32, f32::max);
                    assert!(
                        q8_diff < 1e-4,
                        "matvec_quant_batch trailing Q8_0 after (in_cols={non4_cols}, off={w_off}) diff={q8_diff:.6e}"
                    );
                }
            }
        }

        #[test]
        fn metal_tg_mem_16b_alignment_hadamard4_and_bonsai_head_dim6() {
            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x7654_3210_9876_abcd);

            // 1. Hadamard block_size=2 must be rejected; block_size=4 (16B TG mem) must succeed.
            let mut bad = vec![1.0f32; 8];
            assert!(backend.prism_hadamard_inplace(&mut bad, 2, None).is_err());

            let mut h_cpu: Vec<f32> = (0..32).map(|_| rng.next_f32(1.0)).collect();
            let mut h_gpu = h_cpu.clone();
            let inv = 0.5f32; // 1 / sqrt(4)
            for blk in h_cpu.as_chunks_mut::<4>().0 {
                let (a, b, c, d) = (blk[0], blk[1], blk[2], blk[3]);
                let (x0, x1) = (a + b, a - b);
                let (x2, x3) = (c + d, c - d);
                blk[0] = (x0 + x2) * inv;
                blk[1] = (x1 + x3) * inv;
                blk[2] = (x0 - x2) * inv;
                blk[3] = (x1 - x3) * inv;
            }
            backend.prism_hadamard_inplace(&mut h_gpu, 4, None).unwrap();
            let h_diff = h_cpu
                .iter()
                .zip(h_gpu.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(h_diff < 1e-5, "hadamard(block_size=4) diff={h_diff:.6e}");

            // 2. Bonsai Full Attention with head_dim=6 (non-multiple-of-4 even head_dim:
            // raw `(head_dim + 16) * 4 = 88` B, rounded to 96 B by align_tg_mem_bytes).
            let n_head = 4usize;
            let n_kv_heads = 2usize;
            let head_dim = 6usize;
            let rope_dim = 2usize;
            let rope_base = 10_000.0f32;
            let eps = 1e-6f32;
            let steps = 5usize;

            let q_norm_w: Vec<f32> = (0..head_dim).map(|_| 0.8 + rng.next_f32(0.3)).collect();
            let k_norm_w: Vec<f32> = (0..head_dim).map(|_| 0.8 + rng.next_f32(0.3)).collect();
            let mut blob = Vec::new();
            let qn_off = blob.len();
            for &v in &q_norm_w {
                blob.extend_from_slice(&v.to_le_bytes());
            }
            let kn_off = blob.len();
            for &v in &k_norm_w {
                blob.extend_from_slice(&v.to_le_bytes());
            }
            let weights_region = backend.register_weight_bytes_copied(&blob).unwrap();

            let k_cache = backend
                .alloc_shared_f16(steps * n_kv_heads * head_dim)
                .unwrap();
            let v_cache = backend
                .alloc_shared_f16(steps * n_kv_heads * head_dim)
                .unwrap();
            let mut cpu_k_cache: Vec<Vec<f32>> = Vec::with_capacity(steps);
            let mut cpu_v_cache: Vec<Vec<f32>> = Vec::with_capacity(steps);

            for pos in 0..steps {
                let q_full: Vec<f32> = (0..n_head * head_dim * 2)
                    .map(|_| rng.next_f32(0.7))
                    .collect();
                let k_in: Vec<f32> = (0..n_kv_heads * head_dim)
                    .map(|_| rng.next_f32(0.7))
                    .collect();
                let v_in: Vec<f32> = (0..n_kv_heads * head_dim)
                    .map(|_| rng.next_f32(0.7))
                    .collect();

                let q_buf = backend.upload_f32(&q_full).unwrap();
                let k_buf = backend.upload_f32(&k_in).unwrap();
                let v_buf = backend.upload_f32(&v_in).unwrap();
                let out_buf = backend.alloc_shared_f32(n_head * head_dim).unwrap();

                let mut enc = backend.begin_batch().unwrap();
                enc.encode_bonsai_full_attn_step(
                    &q_buf,
                    0,
                    &k_buf,
                    0,
                    &v_buf,
                    0,
                    &weights_region,
                    qn_off,
                    GgmlType::F32,
                    kn_off,
                    GgmlType::F32,
                    &k_cache,
                    0,
                    &v_cache,
                    0,
                    &out_buf,
                    0,
                    n_head,
                    n_kv_heads,
                    head_dim,
                    rope_dim,
                    rope_base,
                    pos,
                    eps,
                )
                .unwrap();
                enc.commit_and_wait().unwrap();

                // CPU reference (same F16 KV quantization)
                let rms_rope = |vec: &mut [f32], w: &[f32]| {
                    let sq: f32 = vec.iter().map(|v| v * v).sum();
                    let inv = 1.0f32 / (sq / (head_dim as f32) + eps).sqrt();
                    for i in 0..head_dim {
                        vec[i] = vec[i] * inv * w[i];
                    }
                    let half_r = rope_dim / 2;
                    for j in 0..half_r {
                        let freq = rope_base.powf(-2.0 * (j as f32) / (rope_dim as f32));
                        let angle = (pos as f32) * freq;
                        let (s, c) = angle.sin_cos();
                        let x0 = vec[j];
                        let x1 = vec[j + half_r];
                        vec[j] = x0 * c - x1 * s;
                        vec[j + half_r] = x0 * s + x1 * c;
                    }
                };
                let mut q_heads = vec![0.0f32; n_head * head_dim];
                let mut q_gates = vec![0.0f32; n_head * head_dim];
                for h in 0..n_head {
                    let src = &q_full[h * 2 * head_dim..(h + 1) * 2 * head_dim];
                    q_heads[h * head_dim..(h + 1) * head_dim].copy_from_slice(&src[..head_dim]);
                    q_gates[h * head_dim..(h + 1) * head_dim].copy_from_slice(&src[head_dim..]);
                    rms_rope(&mut q_heads[h * head_dim..(h + 1) * head_dim], &q_norm_w);
                }
                let mut k_step = k_in.clone();
                for kh in 0..n_kv_heads {
                    rms_rope(&mut k_step[kh * head_dim..(kh + 1) * head_dim], &k_norm_w);
                }
                let k_q: Vec<f32> = k_step
                    .iter()
                    .map(|&v| crate::engine::f16_to_f32(f32_to_f16(v)))
                    .collect();
                let v_q: Vec<f32> = v_in
                    .iter()
                    .map(|&v| crate::engine::f16_to_f32(f32_to_f16(v)))
                    .collect();
                cpu_k_cache.push(k_q);
                cpu_v_cache.push(v_q);

                let mut cpu_out = vec![0.0f32; n_head * head_dim];
                let scale = 1.0f32 / (head_dim as f32).sqrt();
                let gqa = n_head / n_kv_heads;
                for h in 0..n_head {
                    let kv_h = h / gqa;
                    let qh = &q_heads[h * head_dim..(h + 1) * head_dim];
                    let mut scores = Vec::with_capacity(pos + 1);
                    let mut m = f32::NEG_INFINITY;
                    for kt_step in &cpu_k_cache {
                        let kt = &kt_step[kv_h * head_dim..(kv_h + 1) * head_dim];
                        let s: f32 =
                            qh.iter().zip(kt.iter()).map(|(a, b)| a * b).sum::<f32>() * scale;
                        m = m.max(s);
                        scores.push(s);
                    }
                    let mut denom = 0.0f32;
                    for s in &mut scores {
                        *s = (*s - m).exp();
                        denom += *s;
                    }
                    for d in 0..head_dim {
                        let mut acc = 0.0f32;
                        for (t, &w) in scores.iter().enumerate() {
                            acc += (w / denom) * cpu_v_cache[t][kv_h * head_dim + d];
                        }
                        let g = q_gates[h * head_dim + d];
                        let sig = 1.0f32 / (1.0f32 + (-g).exp());
                        cpu_out[h * head_dim + d] = acc * sig;
                    }
                }
                let gpu_out = out_buf.as_slice::<f32>().unwrap();
                let diff = gpu_out
                    .iter()
                    .zip(cpu_out.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    diff < 1e-4,
                    "bonsai_full_attn(head_dim=6, pos={pos}) diff={diff:.6e}"
                );
            }
        }

        #[test]
        fn metal_flash_attn_f16_and_q4_rot_match_cpu_with_swa_softcap_and_gate() {
            use crate::engine::kv_cache::{KvPrecision, PagedKvLayer};

            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0xf1a5_4a77_0004_b170);

            let cpu_flash_ref = |kv_layer: &PagedKvLayer,
                                 q_in: &[f32],
                                 n_head: usize,
                                 n_head_kv: usize,
                                 head_dim: usize,
                                 start_pos: usize,
                                 end_pos: usize,
                                 scale: f32,
                                 softcap: f32,
                                 has_gate: bool|
             -> Vec<f32> {
                let gqa = n_head / n_head_kv;
                let mut scratch = vec![0.0f32; kv_layer.padded_head_dim().max(head_dim)];
                let mut out = vec![0.0f32; n_head * head_dim];
                for h in 0..n_head {
                    let kv_h = h / gqa;
                    let q_base = if has_gate {
                        h * head_dim * 2
                    } else {
                        h * head_dim
                    };
                    let q_h = &q_in[q_base..q_base + head_dim];
                    let mut scores = Vec::with_capacity(end_pos - start_pos);
                    let mut m = f32::NEG_INFINITY;
                    for t in start_pos..end_pos {
                        let dot = kv_layer
                            .dot_q_k_head(t, kv_h, q_h, &mut scratch, CpuIsa::Scalar)
                            .unwrap();
                        let mut s = dot * scale;
                        if softcap > 0.0 {
                            s = softcap * (s / softcap).tanh();
                        }
                        m = m.max(s);
                        scores.push(s);
                    }
                    let mut l = 0.0f32;
                    for s in &mut scores {
                        *s = (*s - m).exp();
                        l += *s;
                    }
                    let inv_l = 1.0f32 / l;
                    let out_h = &mut out[h * head_dim..(h + 1) * head_dim];
                    for (idx, t) in (start_pos..end_pos).enumerate() {
                        kv_layer
                            .axpy_v_head(t, kv_h, scores[idx] * inv_l, out_h, &mut scratch)
                            .unwrap();
                    }
                    if has_gate {
                        let gate_h = &q_in[q_base + head_dim..q_base + 2 * head_dim];
                        for d in 0..head_dim {
                            let sig = 1.0f32 / (1.0f32 + (-gate_h[d]).exp());
                            out_h[d] *= sig;
                        }
                    }
                }
                out
            };

            let cosine_sim = |a: &[f32], b: &[f32]| -> f64 {
                let mut dot = 0.0f64;
                let mut na = 0.0f64;
                let mut nb = 0.0f64;
                for (&x, &y) in a.iter().zip(b.iter()) {
                    let xf = f64::from(x);
                    let yf = f64::from(y);
                    dot += xf * yf;
                    na += xf * xf;
                    nb += yf * yf;
                }
                dot / (na.sqrt() * nb.sqrt())
            };

            struct Case {
                label: &'static str,
                n_head: usize,
                n_head_kv: usize,
                head_dim: usize,
                total_tokens: usize,
                kv_capacity: usize,
                start_pos: usize,
                end_pos: usize,
                softcap: f32,
                has_gate: bool,
            }

            let cases = [
                Case {
                    label: "gqa_full_128",
                    n_head: 8,
                    n_head_kv: 2,
                    head_dim: 128,
                    total_tokens: 192,
                    kv_capacity: 192,
                    start_pos: 0,
                    end_pos: 192,
                    softcap: 0.0,
                    has_gate: false,
                },
                Case {
                    label: "swa_ring_wrap_128",
                    n_head: 8,
                    n_head_kv: 2,
                    head_dim: 128,
                    total_tokens: 192,
                    kv_capacity: 64,
                    start_pos: 128,
                    end_pos: 192,
                    softcap: 0.0,
                    has_gate: false,
                },
                Case {
                    label: "gemma3_softcap_256",
                    n_head: 4,
                    n_head_kv: 1,
                    head_dim: 256,
                    total_tokens: 96,
                    kv_capacity: 64,
                    start_pos: 32,
                    end_pos: 96,
                    softcap: 50.0,
                    has_gate: false,
                },
                Case {
                    label: "bonsai_gated_128",
                    n_head: 8,
                    n_head_kv: 2,
                    head_dim: 128,
                    total_tokens: 72,
                    kv_capacity: 128,
                    start_pos: 0,
                    end_pos: 72,
                    softcap: 0.0,
                    has_gate: true,
                },
                Case {
                    label: "bonsai_gated_256",
                    n_head: 8,
                    n_head_kv: 2,
                    head_dim: 256,
                    total_tokens: 48,
                    kv_capacity: 64,
                    start_pos: 0,
                    end_pos: 48,
                    softcap: 0.0,
                    has_gate: true,
                },
                Case {
                    label: "non_pow2_head_dim_96",
                    n_head: 4,
                    n_head_kv: 2,
                    head_dim: 96,
                    total_tokens: 40,
                    kv_capacity: 32,
                    start_pos: 8,
                    end_pos: 40,
                    softcap: 30.0,
                    has_gate: false,
                },
                Case {
                    label: "unaligned_hd_48",
                    n_head: 4,
                    n_head_kv: 2,
                    head_dim: 48,
                    total_tokens: 36,
                    kv_capacity: 32,
                    start_pos: 4,
                    end_pos: 36,
                    softcap: 0.0,
                    has_gate: true,
                },
                Case {
                    label: "max_head_dim_512",
                    n_head: 2,
                    n_head_kv: 1,
                    head_dim: 512,
                    total_tokens: 24,
                    kv_capacity: 24,
                    start_pos: 0,
                    end_pos: 24,
                    softcap: 50.0,
                    has_gate: false,
                },
            ];

            for c in &cases {
                let scale = 1.0f32 / (c.head_dim as f32).sqrt();
                let window = if c.kv_capacity < c.total_tokens {
                    Some(c.kv_capacity)
                } else {
                    None
                };

                let mut cpu_f32 = PagedKvLayer::new(
                    c.n_head_kv,
                    c.head_dim,
                    c.total_tokens.max(c.kv_capacity),
                    window,
                    KvPrecision::F32,
                    64,
                )
                .unwrap();
                let mut cpu_f16 = PagedKvLayer::new(
                    c.n_head_kv,
                    c.head_dim,
                    c.total_tokens.max(c.kv_capacity),
                    window,
                    KvPrecision::F16,
                    64,
                )
                .unwrap();
                let mut cpu_q4 = PagedKvLayer::new(
                    c.n_head_kv,
                    c.head_dim,
                    c.total_tokens.max(c.kv_capacity),
                    window,
                    KvPrecision::RotatedQ4_0,
                    64,
                )
                .unwrap();

                let mut k_cache_f16 = backend
                    .alloc_shared_f16(c.kv_capacity * c.n_head_kv * c.head_dim)
                    .unwrap();
                let mut v_cache_f16 = backend
                    .alloc_shared_f16(c.kv_capacity * c.n_head_kv * c.head_dim)
                    .unwrap();
                let head_q4_bytes = kv_q4_rot_head_bytes(c.head_dim);
                let k_cache_q4 = backend
                    .alloc_shared_bytes(c.kv_capacity * c.n_head_kv * head_q4_bytes)
                    .unwrap();
                let v_cache_q4 = backend
                    .alloc_shared_bytes(c.kv_capacity * c.n_head_kv * head_q4_bytes)
                    .unwrap();

                let kv_elems = c.n_head_kv * c.head_dim;
                let mut k_cur_buf = backend.alloc_shared_f32(kv_elems).unwrap();
                let mut v_cur_buf = backend.alloc_shared_f32(kv_elems).unwrap();

                // Realistic structured K/V channel baselines (including channel outliers that
                // motivate Sylvester FWHT rotation) + per-token residual variation.
                let k_base: Vec<f32> = (0..kv_elems)
                    .map(|i| {
                        let base = rng.next_f32(0.7);
                        if i % 31 == 0 {
                            base + 3.5
                        } else {
                            base
                        }
                    })
                    .collect();
                let v_base: Vec<f32> = (0..kv_elems)
                    .map(|i| {
                        let base = rng.next_f32(0.7);
                        if i % 29 == 0 {
                            base - 3.2
                        } else {
                            base
                        }
                    })
                    .collect();

                // Append all tokens into CPU KV caches, GPU F16 cache, and GPU RotatedQ4_0 cache.
                for pos in 0..c.total_tokens {
                    let phase = (pos as f32) * 0.13;
                    let k_vec: Vec<f32> = (0..kv_elems)
                        .map(|i| {
                            k_base[i]
                                + 0.35 * (phase + (i as f32) * 0.07).sin()
                                + rng.next_f32(0.25)
                        })
                        .collect();
                    let v_vec: Vec<f32> = (0..kv_elems)
                        .map(|i| {
                            v_base[i]
                                + 0.35 * (phase + (i as f32) * 0.11).cos()
                                + rng.next_f32(0.25)
                        })
                        .collect();

                    cpu_f32.append_kv(pos, &k_vec, &v_vec).unwrap();
                    cpu_f16.append_kv(pos, &k_vec, &v_vec).unwrap();
                    cpu_q4.append_kv(pos, &k_vec, &v_vec).unwrap();

                    let slot = pos % c.kv_capacity;
                    let f16_off = slot * kv_elems;
                    {
                        let kf = &mut k_cache_f16.as_mut_slice::<u16>().unwrap()
                            [f16_off..f16_off + kv_elems];
                        for (dst, &val) in kf.iter_mut().zip(k_vec.iter()) {
                            *dst = f32_to_f16(val);
                        }
                        let vf = &mut v_cache_f16.as_mut_slice::<u16>().unwrap()
                            [f16_off..f16_off + kv_elems];
                        for (dst, &val) in vf.iter_mut().zip(v_vec.iter()) {
                            *dst = f32_to_f16(val);
                        }
                    }

                    k_cur_buf
                        .as_mut_slice::<f32>()
                        .unwrap()
                        .copy_from_slice(&k_vec);
                    v_cur_buf
                        .as_mut_slice::<f32>()
                        .unwrap()
                        .copy_from_slice(&v_vec);
                    let mut enc = backend.begin_batch().unwrap();
                    enc.encode_kv_write_q4_rot(
                        &k_cur_buf,
                        0,
                        &v_cur_buf,
                        0,
                        &k_cache_q4,
                        0,
                        &v_cache_q4,
                        0,
                        c.n_head_kv,
                        c.head_dim,
                        pos,
                        c.kv_capacity,
                    )
                    .unwrap();
                    enc.commit_and_wait().unwrap();
                }

                let q_len = if c.has_gate {
                    c.n_head * c.head_dim * 2
                } else {
                    c.n_head * c.head_dim
                };
                let q_vec: Vec<f32> = (0..q_len).map(|_| rng.next_f32(0.8)).collect();
                let q_buf = backend.upload_f32(&q_vec).unwrap();
                let out_f16_buf = backend.alloc_shared_f32(c.n_head * c.head_dim).unwrap();
                let out_q4_buf = backend.alloc_shared_f32(c.n_head * c.head_dim).unwrap();

                let mut enc = backend.begin_concurrent_batch().unwrap();
                enc.encode_flash_attn_decode_f16(
                    &q_buf,
                    0,
                    &k_cache_f16,
                    0,
                    &v_cache_f16,
                    0,
                    &out_f16_buf,
                    0,
                    c.n_head,
                    c.n_head_kv,
                    c.head_dim,
                    c.start_pos,
                    c.end_pos,
                    c.kv_capacity,
                    scale,
                    c.softcap,
                    c.has_gate,
                )
                .unwrap();
                enc.encode_flash_attn_decode_q4_rot(
                    &q_buf,
                    0,
                    &k_cache_q4,
                    0,
                    &v_cache_q4,
                    0,
                    &out_q4_buf,
                    0,
                    c.n_head,
                    c.n_head_kv,
                    c.head_dim,
                    c.start_pos,
                    c.end_pos,
                    c.kv_capacity,
                    scale,
                    c.softcap,
                    c.has_gate,
                )
                .unwrap();
                enc.commit_and_wait().unwrap();

                let ref_f32 = cpu_flash_ref(
                    &cpu_f32,
                    &q_vec,
                    c.n_head,
                    c.n_head_kv,
                    c.head_dim,
                    c.start_pos,
                    c.end_pos,
                    scale,
                    c.softcap,
                    c.has_gate,
                );
                let ref_f16 = cpu_flash_ref(
                    &cpu_f16,
                    &q_vec,
                    c.n_head,
                    c.n_head_kv,
                    c.head_dim,
                    c.start_pos,
                    c.end_pos,
                    scale,
                    c.softcap,
                    c.has_gate,
                );
                let ref_q4 = cpu_flash_ref(
                    &cpu_q4,
                    &q_vec,
                    c.n_head,
                    c.n_head_kv,
                    c.head_dim,
                    c.start_pos,
                    c.end_pos,
                    scale,
                    c.softcap,
                    c.has_gate,
                );

                let gpu_f16 = out_f16_buf.as_slice::<f32>().unwrap();
                let gpu_q4 = out_q4_buf.as_slice::<f32>().unwrap();

                let f16_max_err = gpu_f16
                    .iter()
                    .zip(ref_f16.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                let q4_max_err = gpu_q4
                    .iter()
                    .zip(ref_q4.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                let q4_cos_vs_f32 = cosine_sim(gpu_q4, &ref_f32);

                eprintln!(
                    "[Metal FlashAttn2 | {:20}] f16_max_err={f16_max_err:.3e} q4_rot_max_err={q4_max_err:.3e} q4_cos_vs_f32={q4_cos_vs_f32:.6}",
                    c.label
                );

                assert!(
                    f16_max_err < 2e-3,
                    "{}: flash_attn_decode_f16 max_err={f16_max_err:.6e} >= 2e-3",
                    c.label
                );
                assert!(
                    q4_max_err < 5e-3,
                    "{}: flash_attn_decode_q4_rot max_err={q4_max_err:.6e} >= 5e-3",
                    c.label
                );
                assert!(
                    q4_cos_vs_f32 > 0.999,
                    "{}: flash_attn_decode_q4_rot cosine_sim vs F32={q4_cos_vs_f32:.6} <= 0.999",
                    c.label
                );
            }

            // Also verify fused Bonsai full-attention 4-bit RotatedQ4_0 step (QK-norm + partial RoPE + Q4_0 KV + FlashAttn2 + gate).
            let b_n_head = 8usize;
            let b_n_kv = 2usize;
            let b_hd = 256usize;
            let b_rope = 64usize;
            let b_base = 10_000_000.0f32;
            let b_eps = 1e-6f32;
            let b_cap = 32usize;
            let b_steps = 12usize;

            let qn_w: Vec<f32> = (0..b_hd).map(|_| 0.9 + rng.next_f32(0.2)).collect();
            let kn_w: Vec<f32> = (0..b_hd).map(|_| 0.9 + rng.next_f32(0.2)).collect();
            let mut w_blob = f32_slice_to_le_bytes(&qn_w);
            let kn_off = w_blob.len();
            w_blob.extend_from_slice(&f32_slice_to_le_bytes(&kn_w));
            let w_reg = backend.register_weight_bytes_copied(&w_blob).unwrap();

            let k_q4 = backend
                .alloc_shared_bytes(b_cap * b_n_kv * kv_q4_rot_head_bytes(b_hd))
                .unwrap();
            let v_q4 = backend
                .alloc_shared_bytes(b_cap * b_n_kv * kv_q4_rot_head_bytes(b_hd))
                .unwrap();
            let mut cpu_b_q4 =
                PagedKvLayer::new(b_n_kv, b_hd, b_cap, None, KvPrecision::RotatedQ4_0, 32).unwrap();
            let mut worst_bonsai_q4 = 0.0f32;
            for pos in 0..b_steps {
                let q_full: Vec<f32> = (0..b_n_head * b_hd * 2)
                    .map(|_| rng.next_f32(0.7))
                    .collect();
                let k_in: Vec<f32> = (0..b_n_kv * b_hd).map(|_| rng.next_f32(0.7)).collect();
                let v_in: Vec<f32> = (0..b_n_kv * b_hd).map(|_| rng.next_f32(0.7)).collect();

                let q_buf = backend.upload_f32(&q_full).unwrap();
                let k_buf = backend.upload_f32(&k_in).unwrap();
                let v_buf = backend.upload_f32(&v_in).unwrap();
                let out_buf = backend.alloc_shared_f32(b_n_head * b_hd).unwrap();

                let mut enc = backend.begin_batch().unwrap();
                enc.encode_bonsai_full_attn_step_q4_rot(
                    &q_buf,
                    0,
                    &k_buf,
                    0,
                    &v_buf,
                    0,
                    &w_reg,
                    0,
                    GgmlType::F32,
                    kn_off,
                    GgmlType::F32,
                    &k_q4,
                    0,
                    &v_q4,
                    0,
                    &out_buf,
                    0,
                    b_n_head,
                    b_n_kv,
                    b_hd,
                    b_rope,
                    b_base,
                    pos,
                    b_cap,
                    b_eps,
                )
                .unwrap();
                enc.commit_and_wait().unwrap();

                let rms_rope = |vec: &mut [f32], w: &[f32]| {
                    let sq: f32 = vec.iter().map(|v| v * v).sum();
                    let inv = 1.0f32 / (sq / (b_hd as f32) + b_eps).sqrt();
                    for i in 0..b_hd {
                        vec[i] = vec[i] * inv * w[i];
                    }
                    let half_r = b_rope / 2;
                    for j in 0..half_r {
                        let freq = b_base.powf(-2.0 * (j as f32) / (b_rope as f32));
                        let (s, c) = ((pos as f32) * freq).sin_cos();
                        let x0 = vec[j];
                        let x1 = vec[j + half_r];
                        vec[j] = x0 * c - x1 * s;
                        vec[j + half_r] = x0 * s + x1 * c;
                    }
                };
                let mut q_ref = q_full.clone();
                for h in 0..b_n_head {
                    rms_rope(&mut q_ref[h * 2 * b_hd..h * 2 * b_hd + b_hd], &qn_w);
                }
                let mut k_ref = k_in.clone();
                for kh in 0..b_n_kv {
                    rms_rope(&mut k_ref[kh * b_hd..(kh + 1) * b_hd], &kn_w);
                }
                cpu_b_q4.append_kv(pos, &k_ref, &v_in).unwrap();
                let cpu_out = cpu_flash_ref(
                    &cpu_b_q4,
                    &q_ref,
                    b_n_head,
                    b_n_kv,
                    b_hd,
                    0,
                    pos + 1,
                    1.0f32 / (b_hd as f32).sqrt(),
                    0.0,
                    true,
                );
                let gpu_out = out_buf.as_slice::<f32>().unwrap();
                for (&a, &b) in gpu_out.iter().zip(cpu_out.iter()) {
                    worst_bonsai_q4 = worst_bonsai_q4.max((a - b).abs());
                }
            }
            eprintln!(
                "[Metal FlashAttn2 | bonsai_step_q4_256  ] worst_max_err={worst_bonsai_q4:.3e}"
            );
            assert!(
                worst_bonsai_q4 < 5e-3,
                "bonsai_full_attn_step_q4_rot max_err={worst_bonsai_q4:.6e}"
            );
        }

        #[test]
        fn metal_gemma3_unit_rmsnorm_geglu_and_softcap_match_cpu() {
            use crate::engine::kv_cache::{KvPrecision, PagedKvLayer};

            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let mut rng = TestRng::new(0x9e3a_3000_270a_beef);

            // 1. Unit-offset RMSNorm across F32, F16, and BF16 region weights.
            let dim = 640usize;
            let eps = 1e-6f32;
            let x: Vec<f32> = (0..dim).map(|_| rng.next_f32(1.5)).collect();
            let w: Vec<f32> = (0..dim).map(|_| rng.next_f32(0.4)).collect();
            let mut blob = Vec::new();
            let off_f32 = blob.len();
            blob.extend_from_slice(&f32_slice_to_le_bytes(&w));
            let off_f16 = blob.len();
            blob.extend_from_slice(&f32_slice_to_f16_bytes(&w));
            let off_bf16 = blob.len();
            blob.extend_from_slice(&f32_slice_to_bf16_bytes(&w));
            let region = backend.register_weight_bytes_copied(&blob).unwrap();

            let x_buf = backend.upload_f32(&x).unwrap();
            let out_f32 = backend.alloc_shared_f32(dim).unwrap();
            let out_f16 = backend.alloc_shared_f32(dim).unwrap();
            let out_bf16 = backend.alloc_shared_f32(dim).unwrap();

            let mut enc = backend.begin_concurrent_batch().unwrap();
            enc.encode_rmsnorm_unit_offset_region(
                &x_buf,
                0,
                &region,
                off_f32,
                GgmlType::F32,
                &out_f32,
                0,
                dim,
                eps,
            )
            .unwrap();
            enc.encode_rmsnorm_unit_offset_region(
                &x_buf,
                0,
                &region,
                off_f16,
                GgmlType::F16,
                &out_f16,
                0,
                dim,
                eps,
            )
            .unwrap();
            enc.encode_rmsnorm_unit_offset_region(
                &x_buf,
                0,
                &region,
                off_bf16,
                GgmlType::Bf16,
                &out_bf16,
                0,
                dim,
                eps,
            )
            .unwrap();
            enc.commit_and_wait().unwrap();

            let sum_sq: f64 = x.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            let inv_rms = (1.0 / (sum_sq / (dim as f64) + f64::from(eps)).sqrt()) as f32;
            let mut max_rms_f32 = 0.0f32;
            let mut max_rms_f16 = 0.0f32;
            let mut max_rms_bf16 = 0.0f32;
            let g_f32 = out_f32.as_slice::<f32>().unwrap();
            let g_f16 = out_f16.as_slice::<f32>().unwrap();
            let g_bf16 = out_bf16.as_slice::<f32>().unwrap();
            for i in 0..dim {
                let ref_f32 = x[i] * inv_rms * (1.0 + w[i]);
                let ref_f16 = x[i] * inv_rms * (1.0 + crate::engine::f16_to_f32(f32_to_f16(w[i])));
                let ref_bf16 = x[i]
                    * inv_rms
                    * (1.0 + crate::engine::quant_kernels::bf16_to_f32(f32_to_bf16(w[i])));
                max_rms_f32 = max_rms_f32.max((g_f32[i] - ref_f32).abs());
                max_rms_f16 = max_rms_f16.max((g_f16[i] - ref_f16).abs());
                max_rms_bf16 = max_rms_bf16.max((g_bf16[i] - ref_bf16).abs());
            }
            assert!(max_rms_f32 < 1e-5, "unit rmsnorm F32 err={max_rms_f32:.3e}");
            assert!(max_rms_f16 < 1e-5, "unit rmsnorm F16 err={max_rms_f16:.3e}");
            assert!(
                max_rms_bf16 < 1e-5,
                "unit rmsnorm BF16 err={max_rms_bf16:.3e}"
            );

            // 2. GeGLU + vec_scale_inplace (sqrt(n_embd)) + scale_and_add_residual + logit_softcap.
            let n_ff = 2048usize;
            let gate: Vec<f32> = (0..n_ff).map(|_| rng.next_f32(4.0)).collect();
            let up: Vec<f32> = (0..n_ff).map(|_| rng.next_f32(2.0)).collect();
            let gate_buf = backend.upload_f32(&gate).unwrap();
            let up_buf = backend.upload_f32(&up).unwrap();
            let geglu_buf = backend.alloc_shared_f32(n_ff).unwrap();

            let emb: Vec<f32> = (0..dim).map(|_| rng.next_f32(1.0)).collect();
            let delta: Vec<f32> = (0..dim).map(|_| rng.next_f32(0.5)).collect();
            let emb_buf = backend.upload_f32(&emb).unwrap();
            let delta_buf = backend.upload_f32(&delta).unwrap();

            let logits_in: Vec<f32> = (0..1024).map(|_| rng.next_f32(80.0)).collect();
            let logits_buf = backend.upload_f32(&logits_in).unwrap();
            let logits_noop_buf = backend.upload_f32(&logits_in).unwrap();
            let emb_scale = (dim as f32).sqrt();
            let res_scale = 0.75f32;
            let cap = 30.0f32;

            let mut enc = backend.begin_batch().unwrap();
            enc.encode_geglu_mul(&gate_buf, 0, &up_buf, 0, &geglu_buf, 0, n_ff)
                .unwrap();
            enc.encode_vec_scale_inplace(&emb_buf, 0, dim, emb_scale)
                .unwrap();
            enc.encode_scale_and_add_residual(&emb_buf, 0, &delta_buf, 0, dim, res_scale)
                .unwrap();
            enc.encode_logit_softcap(&logits_buf, 0, logits_in.len(), cap)
                .unwrap();
            enc.encode_logit_softcap(&logits_noop_buf, 0, logits_in.len(), 0.0)
                .unwrap();
            enc.commit_and_wait().unwrap();

            let gpu_geglu = geglu_buf.as_slice::<f32>().unwrap();
            let mut max_geglu_err = 0.0f32;
            for i in 0..n_ff {
                let g = gate[i];
                let expected = 0.5
                    * g
                    * (1.0 + (0.797_884_6f32 * g * (1.0 + 0.044_715f32 * g * g)).tanh())
                    * up[i];
                max_geglu_err = max_geglu_err.max((gpu_geglu[i] - expected).abs());
            }
            assert!(max_geglu_err < 1e-5, "geglu_mul err={max_geglu_err:.3e}");

            let gpu_emb = emb_buf.as_slice::<f32>().unwrap();
            let mut max_scale_res_err = 0.0f32;
            for i in 0..dim {
                let expected = emb[i] * emb_scale + delta[i] * res_scale;
                max_scale_res_err = max_scale_res_err.max((gpu_emb[i] - expected).abs());
            }
            assert!(
                max_scale_res_err < 1e-4,
                "vec_scale + scale_add_residual err={max_scale_res_err:.3e}"
            );

            let gpu_logits = logits_buf.as_slice::<f32>().unwrap();
            let mut max_softcap_err = 0.0f32;
            for i in 0..logits_in.len() {
                let expected = cap * (logits_in[i] / cap).tanh();
                max_softcap_err = max_softcap_err.max((gpu_logits[i] - expected).abs());
            }
            assert!(
                max_softcap_err < 1e-5,
                "logit_softcap err={max_softcap_err:.3e}"
            );
            assert_eq!(logits_noop_buf.as_slice::<f32>().unwrap(), &logits_in[..]);

            // 3. Gemma 3 QKV prep + ring-wrapped KV write (BOTH F16 & RotatedQ4_0, unit_offset_norm=true & false, rope_scaling_factor=8.0)
            //    chained straight into FlashAttention-2 with Gemma3 softcap=50.0!
            let n_head = 4usize;
            let n_head_kv = 1usize;
            let head_dim = 256usize;
            let rope_dim = 256usize;
            let rope_theta = 1_000_000.0f32;
            let rope_scaling = 8.0f32;
            let kv_cap = 16usize;
            let total_steps = 24usize;
            let attn_cap = 50.0f32;
            let attn_scale = 1.0f32 / (head_dim as f32).sqrt();

            let qn_w: Vec<f32> = (0..head_dim).map(|_| rng.next_f32(0.3)).collect();
            let kn_w: Vec<f32> = (0..head_dim).map(|_| rng.next_f32(0.3)).collect();
            let mut norm_blob = f32_slice_to_le_bytes(&qn_w);
            let kn_off = norm_blob.len();
            norm_blob.extend_from_slice(&f32_slice_to_le_bytes(&kn_w));
            let norm_reg = backend.register_weight_bytes_copied(&norm_blob).unwrap();

            for &unit_offset in &[true, false] {
                let k_f16 = backend
                    .alloc_shared_f16(kv_cap * n_head_kv * head_dim)
                    .unwrap();
                let v_f16 = backend
                    .alloc_shared_f16(kv_cap * n_head_kv * head_dim)
                    .unwrap();
                let k_q4 = backend
                    .alloc_shared_bytes(kv_cap * n_head_kv * kv_q4_rot_head_bytes(head_dim))
                    .unwrap();
                let v_q4 = backend
                    .alloc_shared_bytes(kv_cap * n_head_kv * kv_q4_rot_head_bytes(head_dim))
                    .unwrap();
                let mut cpu_f16 = PagedKvLayer::new(
                    n_head_kv,
                    head_dim,
                    total_steps,
                    Some(kv_cap),
                    KvPrecision::F16,
                    16,
                )
                .unwrap();
                let mut cpu_q4 = PagedKvLayer::new(
                    n_head_kv,
                    head_dim,
                    total_steps,
                    Some(kv_cap),
                    KvPrecision::RotatedQ4_0,
                    16,
                )
                .unwrap();

                let mut max_g3_f16 = 0.0f32;
                let mut max_g3_q4 = 0.0f32;
                let norm_add = if unit_offset { 1.0f32 } else { 0.0f32 };

                for pos in 0..total_steps {
                    let q_raw: Vec<f32> =
                        (0..n_head * head_dim).map(|_| rng.next_f32(0.9)).collect();
                    let k_raw: Vec<f32> = (0..n_head_kv * head_dim)
                        .map(|_| rng.next_f32(0.9))
                        .collect();
                    let v_raw: Vec<f32> = (0..n_head_kv * head_dim)
                        .map(|_| rng.next_f32(0.9))
                        .collect();

                    let q_f16_buf = backend.upload_f32(&q_raw).unwrap();
                    let q_q4_buf = backend.upload_f32(&q_raw).unwrap();
                    let k_buf = backend.upload_f32(&k_raw).unwrap();
                    let v_buf = backend.upload_f32(&v_raw).unwrap();
                    let out_f16_buf = backend.alloc_shared_f32(n_head * head_dim).unwrap();
                    let out_q4_buf = backend.alloc_shared_f32(n_head * head_dim).unwrap();

                    let end_pos = pos + 1;
                    let start_pos = end_pos.saturating_sub(kv_cap);

                    let mut enc = backend.begin_batch().unwrap();
                    enc.encode_gemma3_qkv_prep_and_kv_write(
                        &q_f16_buf,
                        0,
                        &k_buf,
                        0,
                        &v_buf,
                        0,
                        &norm_reg,
                        0,
                        GgmlType::F32,
                        kn_off,
                        GgmlType::F32,
                        &k_f16,
                        0,
                        &v_f16,
                        0,
                        n_head,
                        n_head_kv,
                        head_dim,
                        rope_dim,
                        rope_theta,
                        rope_scaling,
                        pos,
                        kv_cap,
                        eps,
                        unit_offset,
                        false,
                    )
                    .unwrap();
                    enc.encode_gemma3_qkv_prep_and_kv_write(
                        &q_q4_buf,
                        0,
                        &k_buf,
                        0,
                        &v_buf,
                        0,
                        &norm_reg,
                        0,
                        GgmlType::F32,
                        kn_off,
                        GgmlType::F32,
                        &k_q4,
                        0,
                        &v_q4,
                        0,
                        n_head,
                        n_head_kv,
                        head_dim,
                        rope_dim,
                        rope_theta,
                        rope_scaling,
                        pos,
                        kv_cap,
                        eps,
                        unit_offset,
                        true,
                    )
                    .unwrap();
                    enc.memory_barrier().unwrap();
                    enc.encode_flash_attn_decode_f16(
                        &q_f16_buf,
                        0,
                        &k_f16,
                        0,
                        &v_f16,
                        0,
                        &out_f16_buf,
                        0,
                        n_head,
                        n_head_kv,
                        head_dim,
                        start_pos,
                        end_pos,
                        kv_cap,
                        attn_scale,
                        attn_cap,
                        false,
                    )
                    .unwrap();
                    enc.encode_flash_attn_decode_q4_rot(
                        &q_q4_buf,
                        0,
                        &k_q4,
                        0,
                        &v_q4,
                        0,
                        &out_q4_buf,
                        0,
                        n_head,
                        n_head_kv,
                        head_dim,
                        start_pos,
                        end_pos,
                        kv_cap,
                        attn_scale,
                        attn_cap,
                        false,
                    )
                    .unwrap();
                    enc.commit_and_wait().unwrap();

                    // CPU reference matching native_gemma3.rs exactly.
                    let half_r = rope_dim / 2;
                    let rope_cos: Vec<f32> = (0..half_r)
                        .map(|i| {
                            let inv_f = (1.0 / f64::from(rope_scaling))
                                * f64::from(rope_theta).powf(-(2.0 * i as f64) / (rope_dim as f64));
                            ((pos as f64) * inv_f).cos() as f32
                        })
                        .collect();
                    let rope_sin: Vec<f32> = (0..half_r)
                        .map(|i| {
                            let inv_f = (1.0 / f64::from(rope_scaling))
                                * f64::from(rope_theta).powf(-(2.0 * i as f64) / (rope_dim as f64));
                            ((pos as f64) * inv_f).sin() as f32
                        })
                        .collect();

                    let prep_head = |v: &mut [f32], nw: &[f32]| {
                        let sq: f64 = v.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
                        let inv = (1.0 / (sq / (head_dim as f64) + f64::from(eps)).sqrt()) as f32;
                        for i in 0..head_dim {
                            v[i] = v[i] * inv * (norm_add + nw[i]);
                        }
                        for j in 0..half_r {
                            let a = v[j];
                            let b = v[j + half_r];
                            v[j] = a * rope_cos[j] - b * rope_sin[j];
                            v[j + half_r] = a * rope_sin[j] + b * rope_cos[j];
                        }
                    };

                    let mut q_cpu = q_raw.clone();
                    for h in 0..n_head {
                        prep_head(&mut q_cpu[h * head_dim..(h + 1) * head_dim], &qn_w);
                    }
                    let mut k_cpu = k_raw.clone();
                    for kh in 0..n_head_kv {
                        prep_head(&mut k_cpu[kh * head_dim..(kh + 1) * head_dim], &kn_w);
                    }
                    cpu_f16.append_kv(pos, &k_cpu, &v_raw).unwrap();
                    cpu_q4.append_kv(pos, &k_cpu, &v_raw).unwrap();

                    let run_cpu_attn = |layer: &PagedKvLayer| -> Vec<f32> {
                        let mut scratch = vec![0.0f32; layer.padded_head_dim().max(head_dim)];
                        let mut out = vec![0.0f32; n_head * head_dim];
                        let gqa = n_head / n_head_kv;
                        for h in 0..n_head {
                            let kv_h = h / gqa;
                            let qh = &q_cpu[h * head_dim..(h + 1) * head_dim];
                            let mut scores = Vec::with_capacity(end_pos - start_pos);
                            let mut m = f32::NEG_INFINITY;
                            for t in start_pos..end_pos {
                                let dot = layer
                                    .dot_q_k_head(t, kv_h, qh, &mut scratch, CpuIsa::Scalar)
                                    .unwrap();
                                let s = attn_cap * (dot * attn_scale / attn_cap).tanh();
                                m = m.max(s);
                                scores.push(s);
                            }
                            let mut l = 0.0f32;
                            for s in &mut scores {
                                *s = (*s - m).exp();
                                l += *s;
                            }
                            let inv_l = 1.0f32 / l;
                            let out_h = &mut out[h * head_dim..(h + 1) * head_dim];
                            for (idx, t) in (start_pos..end_pos).enumerate() {
                                layer
                                    .axpy_v_head(t, kv_h, scores[idx] * inv_l, out_h, &mut scratch)
                                    .unwrap();
                            }
                        }
                        out
                    };

                    let ref_f16 = run_cpu_attn(&cpu_f16);
                    let ref_q4 = run_cpu_attn(&cpu_q4);
                    for (&a, &b) in out_f16_buf
                        .as_slice::<f32>()
                        .unwrap()
                        .iter()
                        .zip(ref_f16.iter())
                    {
                        max_g3_f16 = max_g3_f16.max((a - b).abs());
                    }
                    for (&a, &b) in out_q4_buf
                        .as_slice::<f32>()
                        .unwrap()
                        .iter()
                        .zip(ref_q4.iter())
                    {
                        max_g3_q4 = max_g3_q4.max((a - b).abs());
                    }
                }
                eprintln!(
                    "[Metal Gemma3 | unit_offset={unit_offset:<5}] f16_max_err={max_g3_f16:.3e} q4_rot_max_err={max_g3_q4:.3e}"
                );
                assert!(
                    max_g3_f16 < 2e-3,
                    "gemma3(unit_offset={unit_offset}) F16 err={max_g3_f16:.6e}"
                );
                assert!(
                    max_g3_q4 < 5e-3,
                    "gemma3(unit_offset={unit_offset}) RotatedQ4_0 err={max_g3_q4:.6e}"
                );
            }
            eprintln!(
                "[Metal Gemma3 Ops] unit_rmsnorm(f32={max_rms_f32:.3e}, f16={max_rms_f16:.3e}, bf16={max_rms_bf16:.3e}) geglu={max_geglu_err:.3e} scale_res={max_scale_res_err:.3e} softcap={max_softcap_err:.3e}"
            );
        }

        #[test]
        fn metal_lfm3_shortconv_qkv_prep_and_head_gate_match_cpu() {
            use crate::engine::kv_cache::{KvPrecision, PagedKvLayer, ShortConvState};
            use crate::engine::quant_kernels::CpuIsa;

            let backend = MetalComputeBackend::try_new().expect("Metal backend on macOS");
            let mut rng = TestRng::new(0x1F30_CAFE_BABE_4201);

            // 1. LFM3 ShortConv kernel: single-token sequential vs batched multi-token
            //    vs CPU ShortConvState across F32, F16, and BF16 conv weights.
            let n_embd = 384usize;
            let l_cache = 7usize;
            let d_conv = l_cache - 1;
            let total_steps = 15usize; // wraps d_conv=6 more than twice

            let conv_w_f32: Vec<f32> = (0..n_embd * l_cache).map(|_| rng.next_f32(0.45)).collect();
            let mut w_raw = Vec::new();
            let off_f32 = 0usize;
            for &v in &conv_w_f32 {
                w_raw.extend_from_slice(&v.to_le_bytes());
            }
            let off_f16 = w_raw.len();
            for &v in &conv_w_f32 {
                w_raw.extend_from_slice(&f32_to_f16(v).to_le_bytes());
            }
            let off_bf16 = w_raw.len();
            for &v in &conv_w_f32 {
                w_raw.extend_from_slice(&f32_to_bf16(v).to_le_bytes());
            }
            let w_reg =
                unsafe { backend.register_weight_slice(w_raw.as_ptr(), w_raw.len()) }.unwrap();

            let bcx_all: Vec<f32> = (0..total_steps * 3 * n_embd)
                .map(|_| rng.next_f32(0.85))
                .collect();

            for (label, qtype, w_off, tol) in [
                ("F32", GgmlType::F32, off_f32, 1e-5f32),
                ("F16", GgmlType::F16, off_f16, 2e-3f32),
                ("BF16", GgmlType::Bf16, off_bf16, 1.5e-2f32),
            ] {
                // CPU reference using exact ShortConvState ring semantics.
                let mut cpu_sc = ShortConvState::new(n_embd, l_cache).unwrap();
                let mut cpu_outs = vec![0.0f32; total_steps * n_embd];
                let mut bx = vec![0.0f32; n_embd];
                for t in 0..total_steps {
                    let bcx_t = &bcx_all[t * 3 * n_embd..(t + 1) * 3 * n_embd];
                    let b = &bcx_t[0..n_embd];
                    let c = &bcx_t[n_embd..2 * n_embd];
                    let x = &bcx_t[2 * n_embd..3 * n_embd];
                    for ch in 0..n_embd {
                        bx[ch] = b[ch] * x[ch];
                        let mut acc = bx[ch] * conv_w_f32[ch * l_cache + d_conv];
                        for j in 0..d_conv {
                            let hist = cpu_sc.history_lag(d_conv - j).unwrap();
                            acc += hist[ch] * conv_w_f32[ch * l_cache + j];
                        }
                        cpu_outs[t * n_embd + ch] = c[ch] * acc;
                    }
                    cpu_sc.push(&bx).unwrap();
                }

                // GPU A: single-token steps inside ONE command buffer.
                let bcx_buf = backend.upload_f32(&bcx_all).unwrap();
                let out_single = backend.alloc_shared_f32(total_steps * n_embd).unwrap();
                let mut state_single = backend.alloc_shared_f32(d_conv * n_embd).unwrap();
                state_single.as_mut_slice::<f32>().unwrap().fill(0.0);
                {
                    let mut enc = backend.begin_concurrent_batch().unwrap();
                    let mut cur = 0u32;
                    for t in 0..total_steps {
                        enc.encode_lfm3_shortconv_step(
                            &bcx_buf,
                            t * 3 * n_embd * 4,
                            &out_single,
                            t * n_embd * 4,
                            &state_single,
                            0,
                            &w_reg,
                            w_off,
                            qtype,
                            cur,
                            n_embd,
                            l_cache,
                            1,
                        )
                        .unwrap();
                        enc.memory_barrier().unwrap();
                        cur = ((cur as usize + 1) % d_conv) as u32;
                    }
                    enc.commit_and_wait().unwrap();
                }

                // GPU B: batched multi-token chunking (B=7, then B=8).
                let out_batch = backend.alloc_shared_f32(total_steps * n_embd).unwrap();
                let mut state_batch = backend.alloc_shared_f32(d_conv * n_embd).unwrap();
                state_batch.as_mut_slice::<f32>().unwrap().fill(0.0);
                {
                    let mut enc = backend.begin_concurrent_batch().unwrap();
                    enc.encode_lfm3_shortconv_step(
                        &bcx_buf,
                        0,
                        &out_batch,
                        0,
                        &state_batch,
                        0,
                        &w_reg,
                        w_off,
                        qtype,
                        0,
                        n_embd,
                        l_cache,
                        7,
                    )
                    .unwrap();
                    enc.memory_barrier().unwrap();
                    enc.encode_lfm3_shortconv_step(
                        &bcx_buf,
                        7 * 3 * n_embd * 4,
                        &out_batch,
                        7 * n_embd * 4,
                        &state_batch,
                        0,
                        &w_reg,
                        w_off,
                        qtype,
                        (7 % d_conv) as u32,
                        n_embd,
                        l_cache,
                        total_steps - 7,
                    )
                    .unwrap();
                    enc.commit_and_wait().unwrap();
                }

                let gs = out_single.as_slice::<f32>().unwrap();
                let gb = out_batch.as_slice::<f32>().unwrap();
                let max_err_cpu = gs
                    .iter()
                    .zip(cpu_outs.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                let max_err_batch = gs
                    .iter()
                    .zip(gb.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                let max_state_diff = state_single
                    .as_slice::<f32>()
                    .unwrap()
                    .iter()
                    .zip(state_batch.as_slice::<f32>().unwrap().iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                eprintln!(
                    "[Metal LFM3 ShortConv | {label}] max_err_cpu={max_err_cpu:.3e} single_vs_batch={max_err_batch:.3e} state_diff={max_state_diff:.3e}"
                );
                assert!(
                    max_err_cpu < tol,
                    "LFM3 ShortConv ({label}) GPU vs CPU err={max_err_cpu:.6e} >= {tol}"
                );
                assert_eq!(
                    max_err_batch, 0.0,
                    "LFM3 ShortConv ({label}) batched vs single-token must be bit-exact"
                );
                assert_eq!(max_state_diff, 0.0);
                if qtype == GgmlType::F32 {
                    let state_cpu_err = state_single
                        .as_slice::<f32>()
                        .unwrap()
                        .iter()
                        .zip(cpu_sc.as_slice().iter())
                        .map(|(&a, &b)| (a - b).abs())
                        .fold(0.0f32, f32::max);
                    assert!(
                        state_cpu_err < 1e-6,
                        "LFM3 ShortConv F32 ring state mismatch={state_cpu_err:.6e}"
                    );
                }
            }

            // 2. LFM3 per-head scalar sigmoid gate (single + batched + extreme negative).
            let gate_heads = 5 * 16usize; // B=5, n_head=16
            let gate_hd = 64usize;
            let mut attn_host: Vec<f32> = (0..gate_heads * gate_hd)
                .map(|_| rng.next_f32(1.5))
                .collect();
            let mut gate_vals: Vec<f32> = (0..gate_heads).map(|_| rng.next_f32(4.0)).collect();
            gate_vals[0] = -120.0; // extreme negative saturation check
            gate_vals[1] = 120.0; // extreme positive saturation check
            let attn_buf = backend.upload_f32(&attn_host).unwrap();
            let gate_buf = backend.upload_f32(&gate_vals).unwrap();
            {
                let mut enc = backend.begin_batch().unwrap();
                enc.encode_lfm3_head_sigmoid_gate_inplace(
                    &attn_buf, 0, &gate_buf, 0, gate_heads, gate_hd,
                )
                .unwrap();
                enc.commit_and_wait().unwrap();
            }
            for h in 0..gate_heads {
                let g = gate_vals[h];
                let sig = 1.0f32 / (1.0 + (-g).exp());
                for d in 0..gate_hd {
                    attn_host[h * gate_hd + d] *= sig;
                }
            }
            let gate_gpu = attn_buf.as_slice::<f32>().unwrap();
            assert!(gate_gpu.iter().all(|v| v.is_finite()));
            let max_gate_err = gate_gpu
                .iter()
                .zip(attn_host.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_gate_err < 1e-5,
                "LFM3 head sigmoid gate max_err={max_gate_err:.6e}"
            );

            // 3. LFM3 QKV prep (partial RoPE + custom rope_freqs 1e30 NoPE tail +
            //    plain Q/K RMSNorm + SWA wrap) + FlashAttention-2 (F16 & RotatedQ4_0) +
            //    per-head sigmoid gate vs exact CPU reference.
            for (head_dim, rope_dim) in [(64usize, 48usize), (128usize, 128usize)] {
                let n_head = 8usize;
                let n_head_kv = 2usize;
                let kv_cap = 5usize; // forces SWA wrap-around across 12 steps
                let steps = 12usize;
                let eps = 1e-5f32;
                let attn_scale = 1.0f32 / (head_dim as f32).sqrt();
                let half_rope = rope_dim / 2;

                // Mix active rotated frequencies + frozen `1e30` NoPE tail factors.
                let inv_freq_f64: Vec<f64> = (0..half_rope)
                    .map(|i| {
                        let base = 1_000_000.0f64.powf(-(2.0 * i as f64) / (rope_dim as f64));
                        if i >= half_rope / 2 {
                            base / 1e30f64
                        } else {
                            base / 1.5f64
                        }
                    })
                    .collect();
                let inv_freq_f32: Vec<f32> = inv_freq_f64.iter().map(|&v| v as f32).collect();
                let inv_freq_buf = backend.upload_f32(&inv_freq_f32).unwrap();

                let qn_w: Vec<f32> = (0..head_dim).map(|_| 0.8 + rng.next_f32(0.3)).collect();
                let kn_w: Vec<f32> = (0..head_dim).map(|_| 0.8 + rng.next_f32(0.3)).collect();
                let mut norm_bytes = Vec::new();
                for &v in &qn_w {
                    norm_bytes.extend_from_slice(&v.to_le_bytes());
                }
                let kn_off = norm_bytes.len();
                for &v in &kn_w {
                    norm_bytes.extend_from_slice(&v.to_le_bytes());
                }
                let norm_reg =
                    unsafe { backend.register_weight_slice(norm_bytes.as_ptr(), norm_bytes.len()) }
                        .unwrap();

                let k_f16 = backend
                    .alloc_shared_f16(kv_cap * n_head_kv * head_dim)
                    .unwrap();
                let v_f16 = backend
                    .alloc_shared_f16(kv_cap * n_head_kv * head_dim)
                    .unwrap();
                let q4_bytes = kv_cap * n_head_kv * kv_q4_rot_head_bytes(head_dim);
                let k_q4 = backend.alloc_shared_bytes(q4_bytes).unwrap();
                let v_q4 = backend.alloc_shared_bytes(q4_bytes).unwrap();

                let mut cpu_f16 =
                    PagedKvLayer::new(n_head_kv, head_dim, 32, Some(kv_cap), KvPrecision::F16, 16)
                        .unwrap();
                let mut cpu_q4 = PagedKvLayer::new(
                    n_head_kv,
                    head_dim,
                    32,
                    Some(kv_cap),
                    KvPrecision::RotatedQ4_0,
                    16,
                )
                .unwrap();

                let mut max_f16_err = 0.0f32;
                let mut max_q4_err = 0.0f32;
                for pos in 0..steps {
                    let q_raw: Vec<f32> =
                        (0..n_head * head_dim).map(|_| rng.next_f32(0.9)).collect();
                    let k_raw: Vec<f32> = (0..n_head_kv * head_dim)
                        .map(|_| rng.next_f32(0.9))
                        .collect();
                    let v_raw: Vec<f32> = (0..n_head_kv * head_dim)
                        .map(|_| rng.next_f32(0.9))
                        .collect();
                    let g_raw: Vec<f32> = (0..n_head).map(|_| rng.next_f32(2.0)).collect();

                    let q_f16_buf = backend.upload_f32(&q_raw).unwrap();
                    let q_q4_buf = backend.upload_f32(&q_raw).unwrap();
                    let k_buf = backend.upload_f32(&k_raw).unwrap();
                    let v_buf = backend.upload_f32(&v_raw).unwrap();
                    let g_buf = backend.upload_f32(&g_raw).unwrap();
                    let out_f16 = backend.alloc_shared_f32(n_head * head_dim).unwrap();
                    let out_q4 = backend.alloc_shared_f32(n_head * head_dim).unwrap();

                    let end_pos = pos + 1;
                    let start_pos = end_pos.saturating_sub(kv_cap);

                    let mut enc = backend.begin_concurrent_batch().unwrap();
                    enc.encode_lfm3_qkv_prep_and_kv_write(
                        &q_f16_buf,
                        0,
                        &k_buf,
                        0,
                        &v_buf,
                        0,
                        &norm_reg,
                        0,
                        GgmlType::F32,
                        kn_off,
                        GgmlType::F32,
                        &inv_freq_buf,
                        0,
                        &k_f16,
                        0,
                        &v_f16,
                        0,
                        n_head,
                        n_head_kv,
                        head_dim,
                        rope_dim,
                        pos,
                        kv_cap,
                        eps,
                        false,
                    )
                    .unwrap();
                    enc.encode_lfm3_qkv_prep_and_kv_write(
                        &q_q4_buf,
                        0,
                        &k_buf,
                        0,
                        &v_buf,
                        0,
                        &norm_reg,
                        0,
                        GgmlType::F32,
                        kn_off,
                        GgmlType::F32,
                        &inv_freq_buf,
                        0,
                        &k_q4,
                        0,
                        &v_q4,
                        0,
                        n_head,
                        n_head_kv,
                        head_dim,
                        rope_dim,
                        pos,
                        kv_cap,
                        eps,
                        true,
                    )
                    .unwrap();
                    enc.memory_barrier().unwrap();
                    enc.encode_flash_attn_decode_f16(
                        &q_f16_buf, 0, &k_f16, 0, &v_f16, 0, &out_f16, 0, n_head, n_head_kv,
                        head_dim, start_pos, end_pos, kv_cap, attn_scale, 0.0, false,
                    )
                    .unwrap();
                    enc.encode_flash_attn_decode_q4_rot(
                        &q_q4_buf, 0, &k_q4, 0, &v_q4, 0, &out_q4, 0, n_head, n_head_kv, head_dim,
                        start_pos, end_pos, kv_cap, attn_scale, 0.0, false,
                    )
                    .unwrap();
                    enc.memory_barrier().unwrap();
                    enc.encode_lfm3_head_sigmoid_gate_inplace(
                        &out_f16, 0, &g_buf, 0, n_head, head_dim,
                    )
                    .unwrap();
                    enc.encode_lfm3_head_sigmoid_gate_inplace(
                        &out_q4, 0, &g_buf, 0, n_head, head_dim,
                    )
                    .unwrap();
                    enc.commit_and_wait().unwrap();

                    // CPU reference matching native_lfm3.rs.
                    let prep_head = |v: &mut [f32], nw: &[f32]| {
                        let sq: f64 = v.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
                        let inv = (1.0 / (sq / (head_dim as f64) + f64::from(eps)).sqrt()) as f32;
                        for i in 0..head_dim {
                            v[i] = v[i] * inv * nw[i];
                        }
                        for j in 0..half_rope {
                            let (s, c) = ((pos as f64) * inv_freq_f64[j]).sin_cos();
                            let a = v[j];
                            let b = v[j + half_rope];
                            v[j] = a * (c as f32) - b * (s as f32);
                            v[j + half_rope] = a * (s as f32) + b * (c as f32);
                        }
                    };
                    let mut q_cpu = q_raw.clone();
                    for h in 0..n_head {
                        prep_head(&mut q_cpu[h * head_dim..(h + 1) * head_dim], &qn_w);
                    }
                    let mut k_cpu = k_raw.clone();
                    for kh in 0..n_head_kv {
                        prep_head(&mut k_cpu[kh * head_dim..(kh + 1) * head_dim], &kn_w);
                    }
                    cpu_f16.append_kv(pos, &k_cpu, &v_raw).unwrap();
                    cpu_q4.append_kv(pos, &k_cpu, &v_raw).unwrap();

                    let run_cpu = |layer: &PagedKvLayer| -> Vec<f32> {
                        let mut scratch = vec![0.0f32; layer.padded_head_dim().max(head_dim) * 2];
                        let mut out = vec![0.0f32; n_head * head_dim];
                        let gqa = n_head / n_head_kv;
                        for h in 0..n_head {
                            let kv_h = h / gqa;
                            let qh = &q_cpu[h * head_dim..(h + 1) * head_dim];
                            let oh = &mut out[h * head_dim..(h + 1) * head_dim];
                            layer
                                .flash_attention_head(
                                    start_pos..end_pos,
                                    kv_h,
                                    qh,
                                    attn_scale,
                                    None,
                                    oh,
                                    &mut scratch,
                                    CpuIsa::Scalar,
                                )
                                .unwrap();
                            let sig = 1.0f32 / (1.0 + (-g_raw[h]).exp());
                            for val in oh.iter_mut() {
                                *val *= sig;
                            }
                        }
                        out
                    };

                    let ref_f16 = run_cpu(&cpu_f16);
                    let ref_q4 = run_cpu(&cpu_q4);
                    for (&a, &b) in out_f16
                        .as_slice::<f32>()
                        .unwrap()
                        .iter()
                        .zip(ref_f16.iter())
                    {
                        max_f16_err = max_f16_err.max((a - b).abs());
                    }
                    for (&a, &b) in out_q4.as_slice::<f32>().unwrap().iter().zip(ref_q4.iter()) {
                        max_q4_err = max_q4_err.max((a - b).abs());
                    }
                }
                eprintln!(
                    "[Metal LFM3 Attn | hd={head_dim} rope={rope_dim}] f16_max_err={max_f16_err:.3e} q4_rot_max_err={max_q4_err:.3e}"
                );
                assert!(
                    max_f16_err < 2e-3,
                    "LFM3 Attn (hd={head_dim}, rope={rope_dim}) F16 err={max_f16_err:.6e}"
                );
                assert!(
                    max_q4_err < 5e-3,
                    "LFM3 Attn (hd={head_dim}, rope={rope_dim}) RotatedQ4_0 err={max_q4_err:.6e}"
                );
            }
        }

        #[test]
        fn metal_compressed_kv_gsq_and_turboquant_match_cpu_paged_kv() {
            let gpu = MetalComputeBackend::try_new().expect("Metal backend must initialize");
            let n_head = 4usize;
            let n_head_kv = 2usize;
            let kv_cap = 16usize;
            let seq_len = 13usize;

            for head_dim in [64usize, 256usize] {
                let attn_scale = (head_dim as f32).powf(-0.5);
                for precision in [
                    KvPrecision::GsqQ4_0,
                    KvPrecision::RotatedQ4K2V,
                    KvPrecision::RotatedQ2_0,
                ] {
                    let (k_head_bytes, v_head_bytes) = precision.kv_head_byte_sizes(head_dim);
                    let k_cache_gpu = gpu
                        .alloc_shared_bytes(kv_cap * n_head_kv * k_head_bytes)
                        .unwrap();
                    let v_cache_gpu = gpu
                        .alloc_shared_bytes(kv_cap * n_head_kv * v_head_bytes)
                        .unwrap();
                    let out_gpu = gpu.alloc_shared_f32(n_head * head_dim).unwrap();

                    let mut cpu_layer =
                        PagedKvLayer::new(n_head_kv, head_dim, kv_cap, None, precision, 16)
                            .unwrap();
                    let mut max_err = 0.0f32;

                    for pos in 0..seq_len {
                        let q_raw: Vec<f32> = (0..n_head * head_dim)
                            .map(|i| {
                                let base = ((pos * 23 + i * 7 + 3) % 97) as f32 * 0.015 - 0.7;
                                if i % 64 == 5 {
                                    base + 3.25
                                } else {
                                    base
                                }
                            })
                            .collect();
                        let k_raw: Vec<f32> = (0..n_head_kv * head_dim)
                            .map(|i| {
                                let base = ((pos * 31 + i * 11 + 9) % 101) as f32 * 0.014 - 0.68;
                                // Realistic RoPE / attention-sink outlier channels for GSQ salient test
                                if i % 64 == 5 {
                                    base + 8.5
                                } else if i % 64 == 41 {
                                    base - 6.25
                                } else {
                                    base
                                }
                            })
                            .collect();
                        let v_raw: Vec<f32> = (0..n_head_kv * head_dim)
                            .map(|i| {
                                let base = ((pos * 19 + i * 13 + 5) % 89) as f32 * 0.016 - 0.65;
                                if i % 64 == 17 {
                                    base + 5.75
                                } else if i % 64 == 52 {
                                    base - 4.5
                                } else {
                                    base
                                }
                            })
                            .collect();

                        let q_buf = gpu.upload_f32(&q_raw).unwrap();
                        let k_buf = gpu.upload_f32(&k_raw).unwrap();
                        let v_buf = gpu.upload_f32(&v_raw).unwrap();

                        let mut enc = gpu.begin_concurrent_batch().unwrap();
                        enc.encode_kv_write_compressed(
                            precision,
                            &k_buf,
                            0,
                            &v_buf,
                            0,
                            &k_cache_gpu,
                            0,
                            &v_cache_gpu,
                            0,
                            n_head_kv,
                            head_dim,
                            pos,
                            kv_cap,
                        )
                        .unwrap();
                        enc.memory_barrier().unwrap();
                        enc.encode_flash_attn_decode_compressed(
                            precision,
                            &q_buf,
                            0,
                            &k_cache_gpu,
                            0,
                            &v_cache_gpu,
                            0,
                            &out_gpu,
                            0,
                            n_head,
                            n_head_kv,
                            head_dim,
                            0,
                            pos + 1,
                            kv_cap,
                            attn_scale,
                            30.0,
                            false,
                        )
                        .unwrap();
                        enc.commit_and_wait().unwrap();

                        cpu_layer.append_kv(pos, &k_raw, &v_raw).unwrap();
                        let mut scratch =
                            vec![0.0f32; cpu_layer.padded_head_dim().max(head_dim) * 2];
                        let mut ref_out = vec![0.0f32; n_head * head_dim];
                        let gqa = n_head / n_head_kv;
                        let isa = detect_cpu_isa();
                        for h in 0..n_head {
                            cpu_layer
                                .flash_attention_head(
                                    0..(pos + 1),
                                    h / gqa,
                                    &q_raw[h * head_dim..(h + 1) * head_dim],
                                    attn_scale,
                                    Some(30.0),
                                    &mut ref_out[h * head_dim..(h + 1) * head_dim],
                                    &mut scratch,
                                    isa,
                                )
                                .unwrap();
                        }

                        for (&a, &b) in out_gpu.as_slice::<f32>().unwrap().iter().zip(&ref_out) {
                            max_err = max_err.max((a - b).abs());
                        }
                    }
                    eprintln!(
                        "[Metal Compressed KV | {} hd={head_dim}] max_err_vs_cpu={max_err:.3e}",
                        precision.as_str()
                    );
                    assert!(
                        max_err < 6e-3,
                        "Metal compressed KV ({}, hd={head_dim}) diverged from CPU PagedKvLayer: max_err={max_err:.6e}",
                        precision.as_str()
                    );
                }
            }
        }

        #[test]
        fn metal_page_aligned_immutable_anon_slab_is_zero_copy_and_matches_cpu() {
            use crate::engine::gguf_loader::{GgufModelFile, PageAlignedImmutableBytes};
            use std::sync::Arc;

            let backend = MetalComputeBackend::try_new().expect("Metal init");
            let dir = tempfile::tempdir().expect("tempdir");
            let mut rng = TestRng::new(0x51a9_a190_cafe_babe);

            // Verify both IQ4_XS (32-bit aligned + byte fallback, B=8 SRAM tile) and MXFP4
            // directly over a PageAlignedImmutableBytes zero-copy slab.
            for (qtype, unaligned_pad) in [
                (GgmlType::Iq4Xs, 0usize),
                (GgmlType::Iq4Xs, 2usize),
                (GgmlType::Mxfp4, 0usize),
            ] {
                let rows = 64usize;
                let cols = 512usize;
                let w_bytes = make_synthetic_weights(qtype, rows, cols, &mut rng);

                // Minimal valid GGUF v3 file > 16 KiB with non-page-multiple length.
                let mut file_bytes = Vec::new();
                file_bytes.extend_from_slice(b"GGUF");
                file_bytes.extend_from_slice(&3u32.to_le_bytes());
                file_bytes.extend_from_slice(&1u64.to_le_bytes());
                file_bytes.extend_from_slice(&0u64.to_le_bytes());
                let name = b"blk.0.ffn_down.weight";
                file_bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
                file_bytes.extend_from_slice(name);
                file_bytes.extend_from_slice(&2u32.to_le_bytes());
                file_bytes.extend_from_slice(&(cols as u64).to_le_bytes());
                file_bytes.extend_from_slice(&(rows as u64).to_le_bytes());
                file_bytes.extend_from_slice(&qtype.id().to_le_bytes());
                file_bytes.extend_from_slice(&(unaligned_pad as u64).to_le_bytes());
                while file_bytes.len() % 32 != 0 {
                    file_bytes.push(0);
                }
                file_bytes.resize(file_bytes.len() + unaligned_pad, 0);
                file_bytes.extend_from_slice(&w_bytes);
                // Ensure non-page-multiple length > 16 KiB so tail-page zero-copy is exercised.
                if file_bytes.len() < 20_000 {
                    file_bytes.resize(20_013, 0);
                }

                let gguf_path =
                    dir.path()
                        .join(format!("anon_{}_{}.gguf", qtype.name(), unaligned_pad));
                std::fs::write(&gguf_path, &file_bytes).expect("write synthetic gguf");
                let mut f = std::fs::File::open(&gguf_path).expect("open synthetic gguf");
                let (slab, sha256) =
                    PageAlignedImmutableBytes::read_from_file_with_sha256(&mut f, file_bytes.len())
                        .expect("single-pass PageAlignedImmutableBytes read");
                assert_eq!(slab.len(), file_bytes.len());
                assert_eq!(sha256.len(), 64);

                let gguf = GgufModelFile::from_shared_anon(Arc::new(slab), Some(sha256))
                    .expect("parse GgufModelFile::from_shared_anon");
                assert!(
                    !gguf.is_mmap(),
                    "SharedAnon slab must report is_mmap() == false so Jetsam credit accounting stays exact"
                );
                assert!(
                    gguf.is_page_aligned_zero_copy(),
                    "SharedAnon slab must unlock page-aligned Metal zero-copy"
                );

                let raw = gguf.raw_bytes();
                // SAFETY: `gguf` outlives `region` within this loop iteration.
                let region = unsafe {
                    backend
                        .register_weight_slice_checked(
                            raw.as_ptr(),
                            raw.len(),
                            gguf.is_page_aligned_zero_copy(),
                        )
                        .expect("register SharedAnon zero-copy weight region")
                };
                assert!(
                    region.is_zero_copy(),
                    "Apple Metal newBufferWithBytesNoCopy MUST succeed zero-copy on PageAlignedImmutableBytes (qtype={}, len={}, page_size={})",
                    qtype.name(),
                    raw.len(),
                    region.page_size()
                );

                let (info, range) = gguf.tensor_range("blk.0.ffn_down.weight").unwrap();
                let rb = metal_row_byte_size(info.qtype, cols).unwrap();

                // 1. Decode B=1 matvec parity
                let x: Vec<f32> = (0..cols).map(|_| rng.next_f32(0.8)).collect();
                let mut gpu_out = vec![0.0f32; rows];
                backend
                    .matvec_quant(
                        info.qtype,
                        &region,
                        range.start,
                        rows,
                        cols,
                        &x,
                        &mut gpu_out,
                    )
                    .unwrap();
                for r in 0..rows {
                    let cpu = vec_dot_row_f32(
                        info.qtype,
                        &w_bytes[r * rb..(r + 1) * rb],
                        &x,
                        CpuIsa::Scalar,
                    )
                    .unwrap();
                    let diff = (gpu_out[r] - cpu).abs();
                    assert!(
                        diff < 2e-3,
                        "SharedAnon {} (pad={unaligned_pad}) B=1 row {r} mismatch: gpu={} cpu={cpu} diff={diff}",
                        qtype.name(),
                        gpu_out[r]
                    );
                }

                // 2. Prefill B=16 multi-token GEMM parity (exercises 2x B=8 IQ4_XS SRAM tile + MXFP4)
                let batch = 16usize;
                let x16: Vec<f32> = (0..batch * cols).map(|_| rng.next_f32(0.6)).collect();
                let x_buf = backend.upload_f32(&x16).unwrap();
                let out_buf = backend.alloc_shared_f32(batch * rows).unwrap();
                let mut enc = backend.begin_batch().unwrap();
                enc.encode_matvec_multi_token(
                    info.qtype,
                    &region,
                    range.start,
                    rows,
                    cols,
                    batch,
                    &x_buf,
                    0,
                    &out_buf,
                    0,
                )
                .unwrap();
                enc.commit_and_wait().unwrap();
                let gpu_mt = out_buf.as_slice::<f32>().unwrap();
                for b in 0..batch {
                    let xb = &x16[b * cols..(b + 1) * cols];
                    for r in 0..rows {
                        let cpu = vec_dot_row_f32(
                            info.qtype,
                            &w_bytes[r * rb..(r + 1) * rb],
                            xb,
                            CpuIsa::Scalar,
                        )
                        .unwrap();
                        let gpu_v = gpu_mt[b * rows + r];
                        let diff = (gpu_v - cpu).abs();
                        assert!(
                            diff < 3e-3,
                            "SharedAnon {} (pad={unaligned_pad}) B=16 token={b} row={r} mismatch: gpu={gpu_v} cpu={cpu} diff={diff}",
                            qtype.name()
                        );
                    }
                }
            }
        }

        #[test]
        fn metal_singleton_try_new_reuses_compiled_library_sub_millisecond() {
            let _warm = MetalComputeBackend::try_new().expect("initial Metal init");
            let t0 = Instant::now();
            for _ in 0..10 {
                let handle = MetalComputeBackend::try_new().expect("cached Metal init");
                assert_eq!(handle.device_info().simd_width(), 32);
            }
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            eprintln!("[Metal Singleton] 10x try_new() took {elapsed_ms:.4} ms total");
            assert!(
                elapsed_ms < 25.0,
                "10 cached MetalComputeBackend::try_new() calls took {elapsed_ms:.2} ms (expected < 25 ms, no shader recompilation)"
            );
        }
    }
}
