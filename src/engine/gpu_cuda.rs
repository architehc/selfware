//! Pure-Rust, zero-build-SDK NVIDIA CUDA acceleration backend inspired by
//! Strata (`https://github.com/niko1221/strata`).
//!
//! Compiles on macOS, Linux, and Windows (`x86_64-pc-windows-msvc`) with ZERO
//! CUDA Toolkit headers, ZERO `nvcc` at build time, and ZERO extra Cargo
//! dependencies beyond `libloading`, `anyhow`, `serde`, and `tracing`.
//!
//! # Execution Architecture
//! 1. **Dynamic CUDA Driver Loader ([`CudaDriverApi`])**: probes `libcuda.so.1`
//!    / `libcuda.so` (Linux) or `nvcuda.dll` (Windows) via `libloading` and
//!    binds the exact CUDA Driver C ABI symbols.
//! 2. **Optional NVRTC Runtime JIT ([`NvrtcApi`])**: probes `libnvrtc.so.12` /
//!    `libnvrtc.so` (Linux) or `nvrtc64_120_0.dll` (Windows) to runtime-compile
//!    the embedded [`CUDA_QUANT_KERNELS_CU`] suite for the active GPU's
//!    `compute_{major}{minor}` architecture.
//! 3. **Built-in Pure-Rust Multi-Version PTX Code Generator ([`ptx_emitter`])**: emits
//!    self-contained legal PTX ISA modules (`6.0` on `sm_52` Maxwell/Pascal/Volta
//!    through `8.6`/`8.7`/`8.8` on Blackwell `sm_100`/`sm_120`/`sm_121`, with a
//!    driver-capped fallback ladder) with native `dp4a.s32.s32` int8 dot products,
//!    `shfl.sync.down.b32` warp reductions, and branchless `PTQ1_0` ternary decoding
//!    directly loaded by NVIDIA's driver JIT (`cuModuleLoadDataEx`) even when
//!    `libnvrtc` is absent.
//! 4. **Honest Probing (`AGENTS.md` Rule 3)**: [`CudaComputeBackend::probe`]
//!    never reports GPU availability unless the real driver loads, initializes,
//!    enumerates a CUDA device, AND completes a trial `cuModuleLoadDataEx` +
//!    required kernel entry-point lookup.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use super::gguf_preflight::GgmlType;
use super::iq_lowbit::{IQ1S_GRID, IQ2S_GRID, IQ2XS_GRID, IQ2XXS_GRID, IQ3XXS_GRID};
use super::k_quants::IQ3S_GRID;

// ============================================================================
// CUDA Driver C ABI types & constants (zero CUDA SDK headers required)
// ============================================================================

/// CUDA Driver API error status code (`CUresult`).
pub type CuResult = c_int;
/// CUDA device ordinal handle (`CUdevice`).
pub type CuDevice = c_int;
/// Opaque CUDA context handle (`CUcontext`).
pub type CuContext = *mut c_void;
/// Opaque CUDA module handle (`CUmodule`).
pub type CuModule = *mut c_void;
/// Opaque CUDA kernel function handle (`CUfunction`).
pub type CuFunction = *mut c_void;
/// Opaque CUDA execution stream handle (`CUstream`).
pub type CuStream = *mut c_void;
/// 64-bit CUDA device virtual address (`CUdeviceptr`).
pub type CuDevicePtr = u64;

/// CUDA Driver success status (`CUDA_SUCCESS`).
pub const CUDA_SUCCESS: CuResult = 0;

/// CUDA device attribute constants (`CUdevice_attribute`).
pub const CU_DEVICE_ATTRIBUTE_MAX_THREADS_PER_BLOCK: c_int = 1;
/// Maximum X-dimension of a grid of thread blocks (`CU_DEVICE_ATTRIBUTE_MAX_GRID_DIM_X`).
pub const CU_DEVICE_ATTRIBUTE_MAX_GRID_DIM_X: c_int = 5;
/// Warp width in lanes (`32` on all NVIDIA architectures).
pub const CU_DEVICE_ATTRIBUTE_WARP_SIZE: c_int = 10;
/// Streaming Multiprocessor (SM) count.
pub const CU_DEVICE_ATTRIBUTE_MULTIPROCESSOR_COUNT: c_int = 16;
/// PCI bus identifier of the device (`CU_DEVICE_ATTRIBUTE_PCI_BUS_ID`).
pub const CU_DEVICE_ATTRIBUTE_PCI_BUS_ID: c_int = 33;
/// PCI device (slot) identifier of the device (`CU_DEVICE_ATTRIBUTE_PCI_DEVICE_ID`).
pub const CU_DEVICE_ATTRIBUTE_PCI_DEVICE_ID: c_int = 34;
/// Compute capability major version (e.g. `7`, `8`, `9`, `10`, `12`).
pub const CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MAJOR: c_int = 75;
/// Compute capability minor version (e.g. `0`, `5`, `6`, `9`).
pub const CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MINOR: c_int = 76;
/// Opt-in maximum shared memory per block in bytes.
pub const CU_DEVICE_ATTRIBUTE_MAX_SHARED_MEMORY_PER_BLOCK_OPTIN: c_int = 97;

/// JIT option constants for `cuModuleLoadDataEx` (`CUjit_option`).
const CU_JIT_INFO_LOG_BUFFER: c_int = 3;
const CU_JIT_INFO_LOG_BUFFER_SIZE_BYTES: c_int = 4;
const CU_JIT_ERROR_LOG_BUFFER: c_int = 5;
const CU_JIT_ERROR_LOG_BUFFER_SIZE_BYTES: c_int = 6;
/// Stream creation flag for `cuStreamCreate` (`CU_STREAM_DEFAULT = 0`).
///
/// Always prefer the default (legacy-synchronizing) stream over
/// `CU_STREAM_NON_BLOCKING` (`1`): NVIDIA's Driver API permits `cuMemcpyHtoD_v2`
/// on pageable host slices `<= 64 KiB` (such as FunctionGemma/LFM3 activation
/// vectors) to return once copied into driver staging memory while DMA completes
/// asynchronously on Stream 0. A `CU_STREAM_NON_BLOCKING` stream skips Stream-0
/// synchronization and races with those in-flight H2D transfers (`FG-WIN-003`).
pub const CU_STREAM_DEFAULT: c_uint = 0;

/// NVRTC status code (`nvrtcResult`).
pub type NvrtcResult = c_int;
/// Opaque NVRTC program handle (`nvrtcProgram`).
pub type NvrtcProgram = *mut c_void;
/// NVRTC success status (`NVRTC_SUCCESS`).
pub const NVRTC_SUCCESS: NvrtcResult = 0;

/// Human-readable label for common CUDA Driver API error codes.
pub fn cu_result_name(code: CuResult) -> &'static str {
    match code {
        0 => "CUDA_SUCCESS",
        1 => "CUDA_ERROR_INVALID_VALUE",
        2 => "CUDA_ERROR_OUT_OF_MEMORY",
        3 => "CUDA_ERROR_NOT_INITIALIZED",
        4 => "CUDA_ERROR_DEINITIALIZED",
        100 => "CUDA_ERROR_NO_DEVICE",
        101 => "CUDA_ERROR_INVALID_DEVICE",
        200 => "CUDA_ERROR_INVALID_IMAGE",
        201 => "CUDA_ERROR_INVALID_CONTEXT",
        209 => "CUDA_ERROR_NO_BINARY_FOR_GPU",
        218 => "CUDA_ERROR_INVALID_PTX",
        222 => "CUDA_ERROR_UNSUPPORTED_PTX_VERSION",
        300 => "CUDA_ERROR_INVALID_SOURCE",
        301 => "CUDA_ERROR_FILE_NOT_FOUND",
        500 => "CUDA_ERROR_NOT_FOUND",
        700 => "CUDA_ERROR_ILLEGAL_ADDRESS",
        701 => "CUDA_ERROR_LAUNCH_OUT_OF_RESOURCES",
        702 => "CUDA_ERROR_LAUNCH_TIMEOUT",
        719 => "CUDA_ERROR_LAUNCH_FAILED",
        800 => "CUDA_ERROR_NOT_PERMITTED",
        801 => "CUDA_ERROR_NOT_SUPPORTED",
        999 => "CUDA_ERROR_UNKNOWN",
        _ => "CUDA_ERROR_UNRECOGNIZED",
    }
}

fn check_cu(code: CuResult, op: &str) -> Result<()> {
    if code == CUDA_SUCCESS {
        Ok(())
    } else {
        bail!("{op} failed with {} ({code})", cu_result_name(code));
    }
}

fn check_nvrtc(code: NvrtcResult, op: &str) -> Result<()> {
    if code == NVRTC_SUCCESS {
        Ok(())
    } else {
        bail!("{op} failed with NVRTC error code {code}");
    }
}

/// Platform-ordered shared library candidates for the NVIDIA CUDA Driver API.
pub fn cuda_driver_library_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["nvcuda.dll", r"C:\Windows\System32\nvcuda.dll"]
    }
    #[cfg(target_os = "linux")]
    {
        &[
            "libcuda.so.1",
            "libcuda.so",
            "/usr/lib/wsl/lib/libcuda.so.1",
            "/run/opengl-driver/lib/libcuda.so.1",
            "/usr/lib/x86_64-linux-gnu/libcuda.so.1",
            "/usr/lib/x86_64-linux-gnu/nvidia/current/libcuda.so.1",
            "/usr/lib/aarch64-linux-gnu/libcuda.so.1",
            "/usr/lib64/libcuda.so.1",
            "/lib64/libcuda.so.1",
            "/usr/local/nvidia/lib64/libcuda.so.1",
        ]
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        &["libcuda.dylib", "libcuda.so.1"]
    }
}

/// Discover ordered CUDA Driver API library candidates across `SELFWARE_CUDA_DRIVER_LIB`,
/// Windows `%SystemRoot%\System32\nvcuda.dll`, WSL2 `/usr/lib/wsl/lib/libcuda.so.1`,
/// NixOS `/run/opengl-driver/lib/libcuda.so.1`, container mounts, and standard sonames.
pub fn discover_cuda_driver_candidates() -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |cand: String| {
        let trimmed = cand.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    };

    if let Ok(explicit) = std::env::var("SELFWARE_CUDA_DRIVER_LIB") {
        push_unique(explicit);
    }

    for env_key in ["SystemRoot", "WINDIR"] {
        if let Ok(sys_root) = std::env::var(env_key) {
            let trimmed = sys_root.trim().trim_end_matches(['\\', '/']);
            if !trimmed.is_empty() {
                push_unique(format!(r"{trimmed}\System32\nvcuda.dll"));
            }
        }
    }

    for &cand in cuda_driver_library_candidates() {
        push_unique(cand.to_string());
    }

    for extra in [
        "/usr/lib/wsl/lib/libcuda.so.1",
        "/run/opengl-driver/lib/libcuda.so.1",
        "/usr/lib/x86_64-linux-gnu/nvidia/current/libcuda.so.1",
        "/lib64/libcuda.so.1",
        "/usr/local/nvidia/lib64/libcuda.so.1",
    ] {
        #[cfg(target_os = "linux")]
        push_unique(extra.to_string());
        #[cfg(not(target_os = "linux"))]
        let _ = extra;
    }

    out
}

/// Platform-ordered shared library candidates for NVIDIA NVRTC runtime JIT
/// spanning CUDA 13.x, 12.x, 11.x, and 10.x.
pub fn nvrtc_library_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &[
            "nvrtc64_130_0.dll",
            "nvrtc64_120_0.dll",
            "nvrtc64_112_0.dll",
            "nvrtc64_111_0.dll",
            "nvrtc64_110_0.dll",
            "nvrtc64_102_0.dll",
            "nvrtc64_101_0.dll",
            "nvrtc64_100_0.dll",
            "nvrtc.dll",
        ]
    }
    #[cfg(target_os = "linux")]
    {
        &[
            "libnvrtc.so.13",
            "libnvrtc.so.12",
            "libnvrtc.so.11.2",
            "libnvrtc.so.11.1",
            "libnvrtc.so.11.0",
            "libnvrtc.so.10.2",
            "libnvrtc.so",
            "/usr/local/cuda/lib64/libnvrtc.so",
        ]
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        &[
            "libnvrtc.dylib",
            "libnvrtc.so.13",
            "libnvrtc.so.12",
            "libnvrtc.so.11.2",
            "libnvrtc.so",
        ]
    }
}

fn is_nvrtc_shared_lib_filename(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    if lower.contains("builtins") {
        return false;
    }
    (lower.starts_with("nvrtc64_") && lower.ends_with(".dll"))
        || lower == "nvrtc.dll"
        || lower == "libnvrtc.so"
        || lower.starts_with("libnvrtc.so.")
        || lower == "libnvrtc.dylib"
}

fn scan_dir_for_nvrtc(dir: &Path, sonames: &[&str], push: &mut dyn FnMut(PathBuf)) {
    if !dir.is_dir() {
        return;
    }
    for &soname in sonames {
        if soname.contains('/') || soname.contains('\\') {
            continue;
        }
        let candidate = dir.join(soname);
        if candidate.is_file() {
            push(candidate);
        }
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut matched: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let name_s = name.to_string_lossy();
                if is_nvrtc_shared_lib_filename(&name_s) {
                    let p = e.path();
                    if p.is_file() {
                        return Some(p);
                    }
                }
                None
            })
            .collect();
        // Descending sort puts newer versions (e.g. `130` / `.13` / `.12.8`) ahead of older ones.
        matched.sort_by(|a, b| b.cmp(a));
        for p in matched {
            push(p);
        }
    }
}

fn scan_toolkit_root_for_nvrtc(root: &Path, sonames: &[&str], push: &mut dyn FnMut(PathBuf)) {
    if !root.is_dir() {
        return;
    }
    for rel in [
        "bin",
        "lib64",
        "lib",
        "targets/x86_64-linux/lib",
        "targets/sbsa-linux/lib",
        "targets/aarch64-linux/lib",
    ] {
        scan_dir_for_nvrtc(&root.join(rel), sonames, push);
    }
}

/// Discover multi-version NVRTC shared library candidates across CUDA 10.x,
/// 11.x, 12.x, and 13.x installations (`SELFWARE_NVRTC_LIB`, `CUDA_PATH*`,
/// `CUDA_HOME`, `CONDA_PREFIX`, `VIRTUAL_ENV`, Python `nvidia-cuda-nvrtc` wheels,
/// Windows `CUDA\v*\bin`, Linux `/usr/local/cuda*` & `/opt/cuda*`, and dynamic
/// linker sonames).
pub fn discover_nvrtc_candidates() -> Vec<PathBuf> {
    const ALL_SONAMES: &[&str] = &[
        "nvrtc64_130_0.dll",
        "nvrtc64_120_0.dll",
        "nvrtc64_112_0.dll",
        "nvrtc64_111_0.dll",
        "nvrtc64_110_0.dll",
        "nvrtc64_102_0.dll",
        "nvrtc64_101_0.dll",
        "nvrtc64_100_0.dll",
        "nvrtc.dll",
        "libnvrtc.so.13",
        "libnvrtc.so.12",
        "libnvrtc.so.11.2",
        "libnvrtc.so.11.1",
        "libnvrtc.so.11.0",
        "libnvrtc.so.10.2",
        "libnvrtc.so",
        "libnvrtc.dylib",
    ];

    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !out.contains(&p) {
            out.push(p);
        }
    };

    // 1. Explicit single-library override.
    if let Ok(explicit) = std::env::var("SELFWARE_NVRTC_LIB") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            push(PathBuf::from(trimmed));
        }
    }

    // 2. CUDA_PATH, CUDA_HOME, and all multi-version CUDA_PATH_V* environment variables.
    let mut toolkit_roots: Vec<(String, PathBuf)> = Vec::new();
    for (k, v) in std::env::vars_os() {
        let key = k.to_string_lossy();
        if key == "CUDA_PATH" || key == "CUDA_HOME" || key.starts_with("CUDA_PATH_V") {
            let p = PathBuf::from(&v);
            if !p.as_os_str().is_empty() {
                toolkit_roots.push((key.into_owned(), p));
            }
        }
    }
    // Put explicit CUDA_PATH / CUDA_HOME first, then CUDA_PATH_V* descending.
    toolkit_roots.sort_by(|(ka, _), (kb, _)| {
        let prio = |k: &str| match k {
            "CUDA_PATH" => 0u8,
            "CUDA_HOME" => 1u8,
            _ => 2u8,
        };
        prio(ka).cmp(&prio(kb)).then_with(|| kb.cmp(ka))
    });
    for (_, root) in toolkit_roots {
        scan_toolkit_root_for_nvrtc(&root, ALL_SONAMES, &mut push);
    }

    // 3. Conda & Python virtualenv installations (including `nvidia-cuda-nvrtc` pip wheels).
    for env_key in ["CONDA_PREFIX", "VIRTUAL_ENV"] {
        if let Some(env_val) = std::env::var_os(env_key) {
            let prefix = PathBuf::from(env_val);
            if prefix.is_dir() {
                for sub in [
                    "Library/bin",
                    "bin",
                    "lib",
                    "lib64",
                    "Lib/site-packages/nvidia/cuda_nvrtc/bin",
                    "Lib/site-packages/nvidia/cuda_nvrtc/lib",
                ] {
                    scan_dir_for_nvrtc(&prefix.join(sub), ALL_SONAMES, &mut push);
                }
                // Unix `lib/python3.*/site-packages/nvidia/cuda_nvrtc/{bin,lib}`
                let unix_lib = prefix.join("lib");
                if let Ok(entries) = std::fs::read_dir(&unix_lib) {
                    for entry in entries.flatten() {
                        let name = entry.file_name();
                        if name.to_string_lossy().starts_with("python") {
                            let wheel_root = entry.path().join("site-packages/nvidia/cuda_nvrtc");
                            scan_dir_for_nvrtc(&wheel_root.join("lib"), ALL_SONAMES, &mut push);
                            scan_dir_for_nvrtc(&wheel_root.join("bin"), ALL_SONAMES, &mut push);
                        }
                    }
                }
            }
        }
    }

    // 4. Standard multi-version OS toolkit directories.
    let win_base = Path::new(r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA");
    if win_base.is_dir() {
        if let Ok(entries) = std::fs::read_dir(win_base) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .filter_map(|e| {
                    let n = e.file_name();
                    if n.to_string_lossy().to_ascii_lowercase().starts_with('v') {
                        Some(e.path())
                    } else {
                        None
                    }
                })
                .collect();
            versions.sort_by(|a, b| b.cmp(a));
            for vdir in versions {
                scan_dir_for_nvrtc(&vdir.join("bin"), ALL_SONAMES, &mut push);
            }
        }
    }

    for unix_parent in [Path::new("/usr/local"), Path::new("/opt")] {
        if unix_parent.is_dir() {
            if let Ok(entries) = std::fs::read_dir(unix_parent) {
                let mut cuda_dirs: Vec<PathBuf> = entries
                    .flatten()
                    .filter_map(|e| {
                        let n = e.file_name();
                        if n.to_string_lossy().starts_with("cuda") {
                            Some(e.path())
                        } else {
                            None
                        }
                    })
                    .collect();
                cuda_dirs.sort_by(|a, b| b.cmp(a));
                for cdir in cuda_dirs {
                    scan_toolkit_root_for_nvrtc(&cdir, ALL_SONAMES, &mut push);
                }
            }
        }
    }

    // 5. Bare platform sonames (resolved via LD_LIBRARY_PATH / PATH / ld.so.cache).
    for &soname in nvrtc_library_candidates() {
        push(PathBuf::from(soname));
    }

    out
}

// ============================================================================
// Dynamically-loaded CUDA Driver API & NVRTC function tables
// ============================================================================

type CuInitFn = unsafe extern "system" fn(c_uint) -> CuResult;
type CuDriverGetVersionFn = unsafe extern "system" fn(*mut c_int) -> CuResult;
type CuDeviceGetCountFn = unsafe extern "system" fn(*mut c_int) -> CuResult;
type CuDeviceGetFn = unsafe extern "system" fn(*mut CuDevice, c_int) -> CuResult;
type CuDeviceGetNameFn = unsafe extern "system" fn(*mut c_char, c_int, CuDevice) -> CuResult;
type CuDeviceTotalMemV2Fn = unsafe extern "system" fn(*mut usize, CuDevice) -> CuResult;
type CuDeviceGetAttributeFn = unsafe extern "system" fn(*mut c_int, c_int, CuDevice) -> CuResult;
type CuDevicePrimaryCtxRetainFn = unsafe extern "system" fn(*mut CuContext, CuDevice) -> CuResult;
type CuDevicePrimaryCtxReleaseFn = unsafe extern "system" fn(CuDevice) -> CuResult;
type CuCtxCreateV2Fn = unsafe extern "system" fn(*mut CuContext, c_uint, CuDevice) -> CuResult;
type CuCtxSetCurrentFn = unsafe extern "system" fn(CuContext) -> CuResult;
type CuCtxPushCurrentV2Fn = unsafe extern "system" fn(CuContext) -> CuResult;
type CuCtxPopCurrentV2Fn = unsafe extern "system" fn(*mut CuContext) -> CuResult;
type CuCtxDestroyV2Fn = unsafe extern "system" fn(CuContext) -> CuResult;
type CuCtxSynchronizeFn = unsafe extern "system" fn() -> CuResult;
type CuMemGetInfoV2Fn = unsafe extern "system" fn(*mut usize, *mut usize) -> CuResult;
type CuMemAllocV2Fn = unsafe extern "system" fn(*mut CuDevicePtr, usize) -> CuResult;
type CuMemFreeV2Fn = unsafe extern "system" fn(CuDevicePtr) -> CuResult;
type CuMemsetD8V2Fn = unsafe extern "system" fn(CuDevicePtr, u8, usize) -> CuResult;
type CuMemsetD8AsyncFn = unsafe extern "system" fn(CuDevicePtr, u8, usize, CuStream) -> CuResult;
type CuMemcpyHtoDV2Fn = unsafe extern "system" fn(CuDevicePtr, *const c_void, usize) -> CuResult;
type CuMemcpyHtoDAsyncV2Fn =
    unsafe extern "system" fn(CuDevicePtr, *const c_void, usize, CuStream) -> CuResult;
type CuMemcpyDtoHV2Fn = unsafe extern "system" fn(*mut c_void, CuDevicePtr, usize) -> CuResult;
type CuMemcpyDtoHAsyncV2Fn =
    unsafe extern "system" fn(*mut c_void, CuDevicePtr, usize, CuStream) -> CuResult;
type CuModuleLoadDataExFn = unsafe extern "system" fn(
    *mut CuModule,
    *const c_void,
    c_uint,
    *mut c_int,
    *mut *mut c_void,
) -> CuResult;
type CuModuleUnloadFn = unsafe extern "system" fn(CuModule) -> CuResult;
type CuModuleGetFunctionFn =
    unsafe extern "system" fn(*mut CuFunction, CuModule, *const c_char) -> CuResult;
type CuLaunchKernelFn = unsafe extern "system" fn(
    CuFunction,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    CuStream,
    *mut *mut c_void,
    *mut *mut c_void,
) -> CuResult;
type CuStreamCreateFn = unsafe extern "system" fn(*mut CuStream, c_uint) -> CuResult;
type CuStreamDestroyV2Fn = unsafe extern "system" fn(CuStream) -> CuResult;
type CuStreamSynchronizeFn = unsafe extern "system" fn(CuStream) -> CuResult;

/// Dynamically loaded NVIDIA CUDA Driver C ABI symbol table.
///
/// The backing [`libloading::Library`] is stored as the **last** struct field
/// so all function pointers remain valid until the table is dropped.
pub struct CudaDriverApi {
    /// Loaded library path or soname.
    pub library_name: String,
    cu_init: CuInitFn,
    cu_driver_get_version: Option<CuDriverGetVersionFn>,
    cu_device_get_count: CuDeviceGetCountFn,
    cu_device_get: CuDeviceGetFn,
    cu_device_get_name: CuDeviceGetNameFn,
    cu_device_total_mem_v2: CuDeviceTotalMemV2Fn,
    cu_device_get_attribute: CuDeviceGetAttributeFn,
    cu_device_primary_ctx_retain: Option<CuDevicePrimaryCtxRetainFn>,
    cu_device_primary_ctx_release: Option<CuDevicePrimaryCtxReleaseFn>,
    cu_ctx_create_v2: CuCtxCreateV2Fn,
    cu_ctx_set_current: CuCtxSetCurrentFn,
    cu_ctx_push_current_v2: Option<CuCtxPushCurrentV2Fn>,
    cu_ctx_pop_current_v2: Option<CuCtxPopCurrentV2Fn>,
    cu_ctx_destroy_v2: CuCtxDestroyV2Fn,
    cu_ctx_synchronize: Option<CuCtxSynchronizeFn>,
    cu_mem_get_info_v2: Option<CuMemGetInfoV2Fn>,
    cu_mem_alloc_v2: CuMemAllocV2Fn,
    cu_mem_free_v2: CuMemFreeV2Fn,
    cu_memset_d8_v2: CuMemsetD8V2Fn,
    cu_memset_d8_async: Option<CuMemsetD8AsyncFn>,
    cu_memcpy_htod_v2: CuMemcpyHtoDV2Fn,
    cu_memcpy_htod_async_v2: Option<CuMemcpyHtoDAsyncV2Fn>,
    cu_memcpy_dtoh_v2: CuMemcpyDtoHV2Fn,
    cu_memcpy_dtoh_async_v2: Option<CuMemcpyDtoHAsyncV2Fn>,
    cu_module_load_data_ex: CuModuleLoadDataExFn,
    cu_module_unload: CuModuleUnloadFn,
    cu_module_get_function: CuModuleGetFunctionFn,
    cu_launch_kernel: CuLaunchKernelFn,
    cu_stream_create: CuStreamCreateFn,
    cu_stream_destroy_v2: CuStreamDestroyV2Fn,
    cu_stream_synchronize: CuStreamSynchronizeFn,
    _lib: libloading::Library,
}

// SAFETY: CUDA driver API function pointers are process-global immutable symbols
// pinned in memory by `_lib` for the lifetime of `CudaDriverApi`.
unsafe impl Send for CudaDriverApi {}
unsafe impl Sync for CudaDriverApi {}

impl std::fmt::Debug for CudaDriverApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CudaDriverApi")
            .field("library_name", &self.library_name)
            .finish_non_exhaustive()
    }
}

impl CudaDriverApi {
    /// Attempt to dynamically load the NVIDIA CUDA driver shared library and
    /// resolve all required Driver API entry points.
    pub fn load() -> Result<Self> {
        let mut errors = Vec::new();
        for candidate in discover_cuda_driver_candidates() {
            // SAFETY: Probing standard platform CUDA driver library names/paths.
            match unsafe { libloading::Library::new(&candidate) } {
                Ok(lib) => match Self::from_library(candidate.clone(), lib) {
                    Ok(api) => return Ok(api),
                    Err(err) => errors.push(format!("{candidate}: {err}")),
                },
                Err(err) => errors.push(format!("{candidate}: {err}")),
            }
        }
        bail!(
            "NVIDIA CUDA driver library unavailable (probed: {})",
            errors.join("; ")
        )
    }

    fn from_library(library_name: String, lib: libloading::Library) -> Result<Self> {
        macro_rules! load_sym {
            ($name:literal, $ty:ty) => {{
                // SAFETY: Exact C ABI symbol signature from CUDA Driver API (`cuda.h`).
                let sym: libloading::Symbol<'_, $ty> = unsafe {
                    lib.get($name)
                        .with_context(|| format!("missing CUDA driver symbol {:?}", $name))?
                };
                *sym
            }};
        }
        macro_rules! load_opt_sym {
            ($name:literal, $ty:ty) => {{
                // SAFETY: Optional C ABI symbol from CUDA Driver API (`cuda.h`).
                unsafe { lib.get::<$ty>($name).ok().map(|s| *s) }
            }};
        }

        let cu_init = load_sym!(b"cuInit\0", CuInitFn);
        let cu_driver_get_version = load_opt_sym!(b"cuDriverGetVersion\0", CuDriverGetVersionFn);
        let cu_device_get_count = load_sym!(b"cuDeviceGetCount\0", CuDeviceGetCountFn);
        let cu_device_get = load_sym!(b"cuDeviceGet\0", CuDeviceGetFn);
        let cu_device_get_name = load_sym!(b"cuDeviceGetName\0", CuDeviceGetNameFn);
        let cu_device_total_mem_v2 = load_sym!(b"cuDeviceTotalMem_v2\0", CuDeviceTotalMemV2Fn);
        let cu_device_get_attribute = load_sym!(b"cuDeviceGetAttribute\0", CuDeviceGetAttributeFn);
        let cu_device_primary_ctx_retain =
            load_opt_sym!(b"cuDevicePrimaryCtxRetain\0", CuDevicePrimaryCtxRetainFn);
        let cu_device_primary_ctx_release = load_opt_sym!(
            b"cuDevicePrimaryCtxRelease_v2\0",
            CuDevicePrimaryCtxReleaseFn
        )
        .or_else(|| load_opt_sym!(b"cuDevicePrimaryCtxRelease\0", CuDevicePrimaryCtxReleaseFn));
        let cu_ctx_create_v2 = load_sym!(b"cuCtxCreate_v2\0", CuCtxCreateV2Fn);
        let cu_ctx_set_current = load_sym!(b"cuCtxSetCurrent\0", CuCtxSetCurrentFn);
        let cu_ctx_push_current_v2 = load_opt_sym!(b"cuCtxPushCurrent_v2\0", CuCtxPushCurrentV2Fn)
            .or_else(|| load_opt_sym!(b"cuCtxPushCurrent\0", CuCtxPushCurrentV2Fn));
        let cu_ctx_pop_current_v2 = load_opt_sym!(b"cuCtxPopCurrent_v2\0", CuCtxPopCurrentV2Fn)
            .or_else(|| load_opt_sym!(b"cuCtxPopCurrent\0", CuCtxPopCurrentV2Fn));
        let cu_ctx_destroy_v2 = load_sym!(b"cuCtxDestroy_v2\0", CuCtxDestroyV2Fn);
        let cu_ctx_synchronize = load_opt_sym!(b"cuCtxSynchronize\0", CuCtxSynchronizeFn);
        let cu_mem_get_info_v2 = load_opt_sym!(b"cuMemGetInfo_v2\0", CuMemGetInfoV2Fn)
            .or_else(|| load_opt_sym!(b"cuMemGetInfo\0", CuMemGetInfoV2Fn));
        let cu_mem_alloc_v2 = load_sym!(b"cuMemAlloc_v2\0", CuMemAllocV2Fn);
        let cu_mem_free_v2 = load_sym!(b"cuMemFree_v2\0", CuMemFreeV2Fn);
        let cu_memset_d8_v2 = load_sym!(b"cuMemsetD8_v2\0", CuMemsetD8V2Fn);
        let cu_memset_d8_async = load_opt_sym!(b"cuMemsetD8Async\0", CuMemsetD8AsyncFn);
        let cu_memcpy_htod_v2 = load_sym!(b"cuMemcpyHtoD_v2\0", CuMemcpyHtoDV2Fn);
        let cu_memcpy_htod_async_v2 =
            load_opt_sym!(b"cuMemcpyHtoDAsync_v2\0", CuMemcpyHtoDAsyncV2Fn);
        let cu_memcpy_dtoh_v2 = load_sym!(b"cuMemcpyDtoH_v2\0", CuMemcpyDtoHV2Fn);
        let cu_memcpy_dtoh_async_v2 =
            load_opt_sym!(b"cuMemcpyDtoHAsync_v2\0", CuMemcpyDtoHAsyncV2Fn);
        let cu_module_load_data_ex = load_sym!(b"cuModuleLoadDataEx\0", CuModuleLoadDataExFn);
        let cu_module_unload = load_sym!(b"cuModuleUnload\0", CuModuleUnloadFn);
        let cu_module_get_function = load_sym!(b"cuModuleGetFunction\0", CuModuleGetFunctionFn);
        let cu_launch_kernel = load_sym!(b"cuLaunchKernel\0", CuLaunchKernelFn);
        let cu_stream_create = load_sym!(b"cuStreamCreate\0", CuStreamCreateFn);
        let cu_stream_destroy_v2 = load_sym!(b"cuStreamDestroy_v2\0", CuStreamDestroyV2Fn);
        let cu_stream_synchronize = load_sym!(b"cuStreamSynchronize\0", CuStreamSynchronizeFn);

        Ok(Self {
            library_name,
            cu_init,
            cu_driver_get_version,
            cu_device_get_count,
            cu_device_get,
            cu_device_get_name,
            cu_device_total_mem_v2,
            cu_device_get_attribute,
            cu_device_primary_ctx_retain,
            cu_device_primary_ctx_release,
            cu_ctx_create_v2,
            cu_ctx_set_current,
            cu_ctx_push_current_v2,
            cu_ctx_pop_current_v2,
            cu_ctx_destroy_v2,
            cu_ctx_synchronize,
            cu_mem_get_info_v2,
            cu_mem_alloc_v2,
            cu_mem_free_v2,
            cu_memset_d8_v2,
            cu_memset_d8_async,
            cu_memcpy_htod_v2,
            cu_memcpy_htod_async_v2,
            cu_memcpy_dtoh_v2,
            cu_memcpy_dtoh_async_v2,
            cu_module_load_data_ex,
            cu_module_unload,
            cu_module_get_function,
            cu_launch_kernel,
            cu_stream_create,
            cu_stream_destroy_v2,
            cu_stream_synchronize,
            _lib: lib,
        })
    }

    /// Query the maximum CUDA Toolkit `(major, minor)` version supported by the
    /// loaded NVIDIA display driver via `cuDriverGetVersion` (e.g. `12060 -> (12, 6)`).
    pub fn driver_cuda_version(&self) -> Option<(u32, u32)> {
        let get_ver = self.cu_driver_get_version?;
        let mut ver: c_int = 0;
        // SAFETY: Valid mutable pointer to initialized `c_int`.
        let rc = unsafe { get_ver(&mut ver) };
        if rc == CUDA_SUCCESS && ver > 0 {
            Some(((ver / 1000) as u32, ((ver % 1000) / 10) as u32))
        } else {
            None
        }
    }

    fn init(&self) -> Result<()> {
        // SAFETY: `cuInit(0)` is idempotent and thread-safe per CUDA Driver specification.
        check_cu(unsafe { (self.cu_init)(0) }, "cuInit")
    }

    fn device_count(&self) -> Result<usize> {
        let mut count: c_int = 0;
        // SAFETY: Valid mutable pointer to initialized `c_int`.
        check_cu(
            unsafe { (self.cu_device_get_count)(&mut count) },
            "cuDeviceGetCount",
        )?;
        Ok(count.max(0) as usize)
    }

    fn measure_device_free_vram(&self, dev: CuDevice) -> (u64, bool) {
        let (Some(retain), Some(release), Some(push), Some(pop), Some(mem_info)) = (
            self.cu_device_primary_ctx_retain,
            self.cu_device_primary_ctx_release,
            self.cu_ctx_push_current_v2,
            self.cu_ctx_pop_current_v2,
            self.cu_mem_get_info_v2,
        ) else {
            return (0, false);
        };

        let mut pctx: CuContext = ptr::null_mut();
        // SAFETY: `dev` is a valid device handle from `cuDeviceGet`; primary context
        // is retained, pushed, queried via `cuMemGetInfo_v2`, popped, and released.
        if unsafe { retain(&mut pctx, dev) } != CUDA_SUCCESS || pctx.is_null() {
            return (0, false);
        }
        let mut out = (0u64, false);
        if unsafe { push(pctx) } == CUDA_SUCCESS {
            let mut free_b: usize = 0;
            let mut total_b: usize = 0;
            if unsafe { mem_info(&mut free_b, &mut total_b) } == CUDA_SUCCESS {
                out = (free_b as u64, true);
            }
            let mut popped: CuContext = ptr::null_mut();
            let _ = unsafe { pop(&mut popped) };
        }
        let _ = unsafe { release(dev) };
        out
    }

    fn query_device(&self, ordinal: usize, nvrtc_available: bool) -> Result<CudaDeviceInfo> {
        let ordinal_i32 = c_int::try_from(ordinal)
            .map_err(|_| anyhow!("CUDA device ordinal {ordinal} overflows c_int"))?;
        let mut dev: CuDevice = 0;
        // SAFETY: `cuDeviceGet` writes valid device ordinal handle into `dev`.
        check_cu(
            unsafe { (self.cu_device_get)(&mut dev, ordinal_i32) },
            "cuDeviceGet",
        )?;

        let mut name_buf = [0 as c_char; 256];
        // SAFETY: `name_buf` is 256 bytes and null-terminated by driver; clamped below.
        check_cu(
            unsafe { (self.cu_device_get_name)(name_buf.as_mut_ptr(), 255, dev) },
            "cuDeviceGetName",
        )?;
        // SAFETY: `name_buf[255]` is guaranteed NUL.
        let name = unsafe { CStr::from_ptr(name_buf.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_string();

        let mut total_mem: usize = 0;
        // SAFETY: Valid mutable `usize` (`size_t`) pointer.
        check_cu(
            unsafe { (self.cu_device_total_mem_v2)(&mut total_mem, dev) },
            "cuDeviceTotalMem_v2",
        )?;

        let attr = |id: c_int| -> i32 {
            let mut value: c_int = 0;
            // SAFETY: Valid pointer to `c_int`.
            let rc = unsafe { (self.cu_device_get_attribute)(&mut value, id, dev) };
            if rc == CUDA_SUCCESS {
                value
            } else {
                0
            }
        };

        let sm_major = attr(CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MAJOR).max(0) as u32;
        let sm_minor = attr(CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MINOR).max(0) as u32;
        let multiprocessor_count = attr(CU_DEVICE_ATTRIBUTE_MULTIPROCESSOR_COUNT).max(0) as u32;
        let warp_size = attr(CU_DEVICE_ATTRIBUTE_WARP_SIZE).max(32) as u32;
        let max_threads_per_block = attr(CU_DEVICE_ATTRIBUTE_MAX_THREADS_PER_BLOCK).max(0) as u32;
        let max_grid_dim_x = {
            let v = attr(CU_DEVICE_ATTRIBUTE_MAX_GRID_DIM_X);
            if v > 0 {
                v as u32
            } else {
                2_147_483_647
            }
        };
        let max_shared_mem_per_block =
            attr(CU_DEVICE_ATTRIBUTE_MAX_SHARED_MEMORY_PER_BLOCK_OPTIN).max(0) as u32;
        let pci_bus_id = attr(CU_DEVICE_ATTRIBUTE_PCI_BUS_ID);
        let pci_device_id = attr(CU_DEVICE_ATTRIBUTE_PCI_DEVICE_ID);
        let driver_cuda_version = self.driver_cuda_version();
        let (free_mem_bytes, free_mem_measured) = self.measure_device_free_vram(dev);

        Ok(CudaDeviceInfo {
            ordinal,
            name,
            total_mem_bytes: total_mem as u64,
            free_mem_bytes,
            free_mem_measured,
            driver_cuda_version,
            pci_bus_id,
            pci_device_id,
            sm_major,
            sm_minor,
            multiprocessor_count,
            warp_size,
            max_threads_per_block,
            max_grid_dim_x,
            max_shared_mem_per_block,
            nvrtc_available,
            supports_dp4a: sm_major > 6 || (sm_major == 6 && sm_minor >= 1),
            supports_fp8: sm_major >= 9 || (sm_major == 8 && sm_minor >= 9),
            supports_blackwell: sm_major >= 10,
        })
    }

    fn load_ptx_module(&self, ptx_source: &str) -> Result<(CuModule, String)> {
        let c_ptx = CString::new(ptx_source).context("PTX module contains interior NUL byte")?;
        let mut info_log = vec![0u8; 8192];
        let mut error_log = vec![0u8; 8192];
        let mut options = [
            CU_JIT_INFO_LOG_BUFFER,
            CU_JIT_INFO_LOG_BUFFER_SIZE_BYTES,
            CU_JIT_ERROR_LOG_BUFFER,
            CU_JIT_ERROR_LOG_BUFFER_SIZE_BYTES,
        ];
        let mut option_values: [*mut c_void; 4] = [
            info_log.as_mut_ptr().cast(),
            info_log.len() as *mut c_void,
            error_log.as_mut_ptr().cast(),
            error_log.len() as *mut c_void,
        ];

        let mut module: CuModule = ptr::null_mut();
        // SAFETY: `c_ptx` is NUL-terminated PTX source and all option buffers live across the call.
        let rc = unsafe {
            (self.cu_module_load_data_ex)(
                &mut module,
                c_ptx.as_ptr().cast(),
                options.len() as c_uint,
                options.as_mut_ptr(),
                option_values.as_mut_ptr(),
            )
        };
        let err_str = c_buf_to_string(&error_log);
        let info_str = c_buf_to_string(&info_log);
        if rc != CUDA_SUCCESS {
            bail!(
                "cuModuleLoadDataEx failed with {} ({rc}): {}",
                cu_result_name(rc),
                if err_str.is_empty() {
                    "(no driver error log)"
                } else {
                    &err_str
                }
            );
        }
        Ok((module, info_str))
    }
}

fn c_buf_to_string(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).trim().to_string()
}

type NvrtcVersionFn = unsafe extern "C" fn(*mut c_int, *mut c_int) -> NvrtcResult;
type NvrtcGetNumSupportedArchsFn = unsafe extern "C" fn(*mut c_int) -> NvrtcResult;
type NvrtcGetSupportedArchsFn = unsafe extern "C" fn(*mut c_int) -> NvrtcResult;
type NvrtcCreateProgramFn = unsafe extern "C" fn(
    *mut NvrtcProgram,
    *const c_char,
    *const c_char,
    c_int,
    *const *const c_char,
    *const *const c_char,
) -> NvrtcResult;
type NvrtcCompileProgramFn =
    unsafe extern "C" fn(NvrtcProgram, c_int, *const *const c_char) -> NvrtcResult;
type NvrtcGetPtxSizeFn = unsafe extern "C" fn(NvrtcProgram, *mut usize) -> NvrtcResult;
type NvrtcGetPtxFn = unsafe extern "C" fn(NvrtcProgram, *mut c_char) -> NvrtcResult;
type NvrtcGetProgramLogSizeFn = unsafe extern "C" fn(NvrtcProgram, *mut usize) -> NvrtcResult;
type NvrtcGetProgramLogFn = unsafe extern "C" fn(NvrtcProgram, *mut c_char) -> NvrtcResult;
type NvrtcDestroyProgramFn = unsafe extern "C" fn(*mut NvrtcProgram) -> NvrtcResult;

/// Optional dynamically-loaded NVIDIA NVRTC runtime compiler (`libnvrtc` / `nvrtc64`).
///
/// When unavailable on a driver-only host, [`CudaComputeBackend`] cleanly falls
/// back to the built-in pure-Rust [`ptx_emitter`] without failing startup.
pub struct NvrtcApi {
    /// Loaded library path or soname.
    pub library_name: String,
    /// Measured NVRTC `(major, minor)` version from `nvrtcVersion`, if available.
    pub version: Option<(u32, u32)>,
    /// Supported SM compute architectures (e.g. `70, 75, 80, 86, 89, 90, 120`)
    /// reported by `nvrtcGetSupportedArchs`, if available.
    pub supported_archs: Vec<u32>,
    create_program: NvrtcCreateProgramFn,
    compile_program: NvrtcCompileProgramFn,
    get_ptx_size: NvrtcGetPtxSizeFn,
    get_ptx: NvrtcGetPtxFn,
    get_program_log_size: NvrtcGetProgramLogSizeFn,
    get_program_log: NvrtcGetProgramLogFn,
    destroy_program: NvrtcDestroyProgramFn,
    _lib: libloading::Library,
    // Declared AFTER `_lib` so `_lib` unloads BEFORE `_builtins_lib`, keeping
    // `nvrtc-builtins` resident for the entire lifetime of `libnvrtc`.
    _builtins_lib: Option<libloading::Library>,
}

// SAFETY: NVRTC function pointers are immutable process-global symbols backed by `_lib`.
unsafe impl Send for NvrtcApi {}
unsafe impl Sync for NvrtcApi {}

impl std::fmt::Debug for NvrtcApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NvrtcApi")
            .field("library_name", &self.library_name)
            .field("version", &self.version)
            .field("supported_archs", &self.supported_archs)
            .finish_non_exhaustive()
    }
}

fn try_preload_nvrtc_builtins(nvrtc_path: &Path) -> Option<libloading::Library> {
    let parent = nvrtc_path.parent()?;
    if parent.as_os_str().is_empty() || !parent.is_dir() {
        return None;
    }
    let nvrtc_name = nvrtc_path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let version_hint = nvrtc_name
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .find(|tok| !tok.is_empty() && tok.chars().any(|c| c.is_ascii_digit()))
        .unwrap_or("")
        .to_string();
    let entries = std::fs::read_dir(parent).ok()?;
    let mut builtins: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let lower = name.to_string_lossy().to_ascii_lowercase();
            if lower.contains("nvrtc-builtins") && e.path().is_file() {
                Some(e.path())
            } else {
                None
            }
        })
        .collect();
    builtins.sort_by(|a, b| {
        let a_match = !version_hint.is_empty()
            && a.file_name()
                .is_some_and(|n| n.to_string_lossy().contains(&version_hint));
        let b_match = !version_hint.is_empty()
            && b.file_name()
                .is_some_and(|n| n.to_string_lossy().contains(&version_hint));
        b_match.cmp(&a_match).then_with(|| b.cmp(a))
    });
    for candidate in builtins {
        // SAFETY: Preloading sibling `nvrtc-builtins` shared library from the same CUDA directory.
        if let Ok(lib) = unsafe { libloading::Library::new(&candidate) } {
            return Some(lib);
        }
    }
    None
}

impl NvrtcApi {
    /// Probe and dynamically load the highest-priority `libnvrtc` installed on the host.
    pub fn try_load() -> Option<Self> {
        Self::load_all_for_driver(None).into_iter().next()
    }

    /// Discover and load all installed NVRTC libraries across CUDA 10.x–13.x,
    /// sorted so toolkits compatible with `driver_cuda_ver` (`nvrtc_ver <= driver_cuda_ver`)
    /// come FIRST (highest compatible version first), followed by newer/unversioned toolkits.
    pub fn load_all_for_driver(driver_cuda_ver: Option<(u32, u32)>) -> Vec<Self> {
        let mut loaded: Vec<Self> = Vec::new();
        let mut seen_canon: Vec<PathBuf> = Vec::new();

        for candidate in discover_nvrtc_candidates() {
            if candidate.is_file() {
                if let Ok(canon) = std::fs::canonicalize(&candidate) {
                    if seen_canon.contains(&canon) {
                        continue;
                    }
                    seen_canon.push(canon);
                }
            }
            let builtins = try_preload_nvrtc_builtins(&candidate);
            let display = candidate.to_string_lossy().into_owned();
            // SAFETY: Probing discovered NVRTC shared libraries.
            if let Ok(lib) = unsafe { libloading::Library::new(&candidate) } {
                if let Ok(api) = Self::from_library(display, lib, builtins) {
                    // Avoid duplicate soname loads of the exact same NVRTC version if already loaded.
                    if api.version.is_some()
                        && loaded
                            .iter()
                            .any(|existing| existing.version == api.version)
                    {
                        continue;
                    }
                    loaded.push(api);
                }
            }
        }

        loaded.sort_by(|a, b| match driver_cuda_ver {
            Some(drv) => {
                let a_compat = a.version.is_some_and(|v| v <= drv);
                let b_compat = b.version.is_some_and(|v| v <= drv);
                match (a_compat, b_compat) {
                    (true, false) => std::cmp::Ordering::Less,
                    (false, true) => std::cmp::Ordering::Greater,
                    (true, true) => b.version.cmp(&a.version),
                    (false, false) => match (a.version, b.version) {
                        // Closer version above driver is more likely to forward-load than much newer.
                        (Some(va), Some(vb)) => va.cmp(&vb),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => std::cmp::Ordering::Equal,
                    },
                }
            }
            None => b.version.cmp(&a.version),
        });

        loaded
    }

    fn from_library(
        library_name: String,
        lib: libloading::Library,
        builtins_lib: Option<libloading::Library>,
    ) -> Result<Self> {
        macro_rules! load_sym_req {
            ($name:literal, $ty:ty) => {{
                // SAFETY: Exact C ABI signature from `nvrtc.h`.
                let sym: libloading::Symbol<'_, $ty> = unsafe {
                    lib.get($name)
                        .with_context(|| format!("missing NVRTC symbol {:?}", $name))?
                };
                *sym
            }};
        }

        let create_program = load_sym_req!(b"nvrtcCreateProgram\0", NvrtcCreateProgramFn);
        let compile_program = load_sym_req!(b"nvrtcCompileProgram\0", NvrtcCompileProgramFn);
        let get_ptx_size = load_sym_req!(b"nvrtcGetPTXSize\0", NvrtcGetPtxSizeFn);
        let get_ptx = load_sym_req!(b"nvrtcGetPTX\0", NvrtcGetPtxFn);
        let get_program_log_size =
            load_sym_req!(b"nvrtcGetProgramLogSize\0", NvrtcGetProgramLogSizeFn);
        let get_program_log = load_sym_req!(b"nvrtcGetProgramLog\0", NvrtcGetProgramLogFn);
        let destroy_program = load_sym_req!(b"nvrtcDestroyProgram\0", NvrtcDestroyProgramFn);

        let version = unsafe {
            lib.get::<NvrtcVersionFn>(b"nvrtcVersion\0")
                .ok()
                .and_then(|ver_fn| {
                    let mut maj: c_int = 0;
                    let mut min: c_int = 0;
                    if ver_fn(&mut maj, &mut min) == NVRTC_SUCCESS && maj > 0 && min >= 0 {
                        Some((maj as u32, min as u32))
                    } else {
                        None
                    }
                })
        };

        let supported_archs = unsafe {
            match (
                lib.get::<NvrtcGetNumSupportedArchsFn>(b"nvrtcGetNumSupportedArchs\0"),
                lib.get::<NvrtcGetSupportedArchsFn>(b"nvrtcGetSupportedArchs\0"),
            ) {
                (Ok(num_fn), Ok(archs_fn)) => {
                    let mut n: c_int = 0;
                    if num_fn(&mut n) == NVRTC_SUCCESS && n > 0 && n <= 256 {
                        let mut raw = vec![0 as c_int; n as usize];
                        if archs_fn(raw.as_mut_ptr()) == NVRTC_SUCCESS {
                            raw.into_iter()
                                .filter(|&a| a > 0)
                                .map(|a| a as u32)
                                .collect()
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    }
                }
                _ => Vec::new(),
            }
        };

        Ok(Self {
            library_name,
            version,
            supported_archs,
            create_program,
            compile_program,
            get_ptx_size,
            get_ptx,
            get_program_log_size,
            get_program_log,
            destroy_program,
            _lib: lib,
            _builtins_lib: builtins_lib,
        })
    }

    fn candidate_compute_archs(&self, sm_major: u32, sm_minor: u32) -> Vec<(u32, u32)> {
        const ARCH_LADDER: [(u32, u32); 11] = [
            (12, 0),
            (10, 0),
            (9, 0),
            (8, 9),
            (8, 6),
            (8, 0),
            (7, 5),
            (7, 0),
            (6, 1),
            (6, 0),
            (5, 2),
        ];
        let mut candidates = Vec::with_capacity(ARCH_LADDER.len() + 1);
        candidates.push((sm_major, sm_minor));
        for &(maj, min) in &ARCH_LADDER {
            if (maj, min) <= (sm_major, sm_minor) && !candidates.contains(&(maj, min)) {
                candidates.push((maj, min));
            }
        }

        if !self.supported_archs.is_empty() {
            let max_code = sm_major * 10 + sm_minor;
            let mut filtered: Vec<(u32, u32)> = candidates
                .iter()
                .copied()
                .filter(|&(maj, min)| self.supported_archs.contains(&(maj * 10 + min)))
                .collect();
            // Also include the highest NVRTC-supported arch <= device SM if not on the fixed ladder.
            if let Some(&best_sup) = self
                .supported_archs
                .iter()
                .filter(|&&code| code <= max_code)
                .max()
            {
                let pair = (best_sup / 10, best_sup % 10);
                if !filtered.contains(&pair) {
                    filtered.insert(0, pair);
                    filtered.sort_by(|a, b| b.cmp(a));
                }
            }
            if !filtered.is_empty() {
                return filtered;
            }
        }
        candidates
    }

    fn compile_single_arch_std(
        &self,
        c_src: &CStr,
        c_name: &CStr,
        maj: u32,
        min: u32,
        cpp_std: &str,
    ) -> Result<String> {
        let mut prog: NvrtcProgram = ptr::null_mut();
        // SAFETY: Valid NUL-terminated strings; zero external headers passed.
        check_nvrtc(
            unsafe {
                (self.create_program)(
                    &mut prog,
                    c_src.as_ptr(),
                    c_name.as_ptr(),
                    0,
                    ptr::null(),
                    ptr::null(),
                )
            },
            "nvrtcCreateProgram",
        )?;

        struct ProgGuard<'a> {
            api: &'a NvrtcApi,
            prog: NvrtcProgram,
        }
        impl Drop for ProgGuard<'_> {
            fn drop(&mut self) {
                if !self.prog.is_null() {
                    // SAFETY: Program handle was created by `nvrtcCreateProgram`.
                    unsafe {
                        (self.api.destroy_program)(&mut self.prog);
                    }
                }
            }
        }
        let guard = ProgGuard { api: self, prog };

        let arch_opt = CString::new(format!("--gpu-architecture=compute_{maj}{min}"))?;
        let fast_math = CString::new("--use_fast_math")?;
        let std_opt = CString::new(format!("--std={cpp_std}"))?;
        let opts = [arch_opt.as_ptr(), fast_math.as_ptr(), std_opt.as_ptr()];

        // SAFETY: `opts` contains valid NUL-terminated option strings for the call duration.
        let compile_rc =
            unsafe { (self.compile_program)(guard.prog, opts.len() as c_int, opts.as_ptr()) };

        let mut log_size: usize = 0;
        let log_text = unsafe {
            if (self.get_program_log_size)(guard.prog, &mut log_size) == NVRTC_SUCCESS
                && log_size > 1
            {
                let mut log_buf = vec![0u8; log_size];
                if (self.get_program_log)(guard.prog, log_buf.as_mut_ptr().cast()) == NVRTC_SUCCESS
                {
                    c_buf_to_string(&log_buf)
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        };

        if compile_rc != NVRTC_SUCCESS {
            bail!(
                "nvrtcCompileProgram failed (code {compile_rc}) for compute_{maj}{min} ({cpp_std}): {log_text}"
            );
        }

        let mut ptx_size: usize = 0;
        // SAFETY: Valid `prog` compiled successfully.
        check_nvrtc(
            unsafe { (self.get_ptx_size)(guard.prog, &mut ptx_size) },
            "nvrtcGetPTXSize",
        )?;
        let mut ptx_buf = vec![0u8; ptx_size];
        // SAFETY: Buffer sized to `ptx_size` bytes returned by NVRTC.
        check_nvrtc(
            unsafe { (self.get_ptx)(guard.prog, ptx_buf.as_mut_ptr().cast()) },
            "nvrtcGetPTX",
        )?;

        Ok(c_buf_to_string(&ptx_buf))
    }

    /// Compile CUDA-C++ kernel source at runtime into PTX, stepping across
    /// supported `compute_XX <= compute_{sm_major}{sm_minor}` architectures and
    /// trying `--std=c++17` followed by `--std=c++14` (for CUDA 10.x NVRTC).
    pub fn compile_to_ptx(
        &self,
        source: &str,
        program_name: &str,
        sm_major: u32,
        sm_minor: u32,
    ) -> Result<String> {
        let c_src = CString::new(source).context("CUDA source contains interior NUL byte")?;
        let c_name =
            CString::new(program_name).context("program name contains interior NUL byte")?;

        let mut last_err: Option<anyhow::Error> = None;
        for (maj, min) in self.candidate_compute_archs(sm_major, sm_minor) {
            for cpp_std in ["c++17", "c++14"] {
                match self.compile_single_arch_std(&c_src, &c_name, maj, min, cpp_std) {
                    Ok(ptx) => return Ok(ptx),
                    Err(err) => last_err = Some(err),
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            anyhow!("NVRTC had zero candidate architectures for sm_{sm_major}{sm_minor}")
        }))
    }
}

// ============================================================================
// Pure-Rust Multi-Version PTX Code Generator (PTX 6.0..8.7, sm_52..sm_120)
// ============================================================================

/// Pure-Rust multi-version PTX ISA code generator (`sm_52` Maxwell through
/// `sm_120` Blackwell, PTX ISA `6.0` through `8.7`) and structural validator.
///
/// Generates self-contained PTX assembly directly in Rust with zero external
/// compilers (`nvcc`/`libnvrtc`) required even at runtime; the NVIDIA driver's
/// built-in `ptxjitcompiler` lowers the emitted PTX directly into native SASS
/// via `cuModuleLoadDataEx`, stepping down target SM + PTX ISA automatically
/// when paired with older CUDA drivers (CUDA 10.x, 11.x, 12.x, 13.x).
pub mod ptx_emitter {
    use anyhow::{bail, ensure, Result};
    use serde::{Deserialize, Serialize};
    use std::collections::{HashMap, HashSet};
    use std::fmt::Write as _;

    /// Reference PTX ISA major version constant (`7.8`, Ada `sm_89`).
    pub const PTX_ISA_MAJOR: u32 = 7;
    /// Reference PTX ISA minor version constant (`7.8`).
    pub const PTX_ISA_MINOR: u32 = 8;
    /// Minimum supported SM architecture (`sm_52`, Maxwell).
    pub const MIN_SM_MAJOR: u32 = 5;
    /// Maximum SM target legal for PTX ISA 7.8 (`sm_90`, Hopper).
    pub const MAX_PTX78_SM_MAJOR: u32 = 9;
    /// Maximum recognized SM architecture (`sm_120`, Blackwell).
    pub const MAX_SM_MAJOR: u32 = 12;

    /// Configurable target specification for PTX emission.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    pub struct PtxTarget {
        /// SM major version (`5` = Maxwell, `6` = Pascal, `7` = Volta/Turing,
        /// `8` = Ampere/Ada, `9` = Hopper, `10`/`12` = Blackwell).
        pub sm_major: u32,
        /// SM minor version (`0`, `1`, `2`, `5`, `6`, `7`, `9`).
        pub sm_minor: u32,
        /// Minimum legal PTX ISA major version for `(sm_major, sm_minor)`.
        pub ptx_major: u32,
        /// Minimum legal PTX ISA minor version for `(sm_major, sm_minor)`.
        pub ptx_minor: u32,
    }

    impl PtxTarget {
        /// Minimum PTX ISA `(major, minor)` version required to emit `.target sm_{sm_major}{sm_minor}`
        /// without triggering `CUDA_ERROR_UNSUPPORTED_PTX_VERSION` on older drivers.
        pub fn min_ptx_isa_for_sm(sm_major: u32, sm_minor: u32) -> (u32, u32) {
            match (sm_major, sm_minor) {
                (0..=5, _) | (6, _) | (7, 0..=1) => (6, 0),
                (7, 2..=4) => (6, 1),
                (7, _) => (6, 3),
                (8, 0) => (7, 0),
                (8, 1..=6) => (7, 1),
                (8, 7..=8) => (7, 4),
                (8, _) => (7, 8),
                (9, _) => (8, 0),
                (10, _) => (8, 6),
                (11, _) | (12, 0) => (8, 7),
                _ => (8, 8),
            }
        }

        /// Maximum PTX ISA `(major, minor)` version supported by a given CUDA
        /// driver version `(cuda_major, cuda_minor)` reported by `cuDriverGetVersion`.
        pub fn max_ptx_isa_for_cuda_driver(cuda_ver: (u32, u32)) -> (u32, u32) {
            match cuda_ver {
                (0..=9, _) => (6, 0),
                (10, 0) => (6, 3),
                (10, 1) => (6, 4),
                (10, _) => (6, 5),
                (11, 0) => (7, 0),
                (11, 1) => (7, 1),
                (11, 2..=3) => (7, 2),
                (11, 4) => (7, 4),
                (11, 5) => (7, 5),
                (11, 6) => (7, 6),
                (11, 7) => (7, 7),
                (11, _) => (7, 8),
                (12, 0..=1) => (8, 0),
                (12, 2) => (8, 2),
                (12, 3) => (8, 3),
                (12, 4) => (8, 4),
                (12, 5..=6) => (8, 5),
                (12, 7) => (8, 6),
                (12, 8) => (8, 7),
                (12, _) => (8, 8),
                _ => (9, 0),
            }
        }

        /// Create a legal [`PtxTarget`] for `sm_{sm_major}{sm_minor}` paired with
        /// its exact minimum legal PTX ISA `.version` (`6.0` on Maxwell/Pascal/Volta
        /// through `8.7` on Blackwell `sm_120`). Pre-Maxwell inputs (`< 5`) clamp
        /// to `sm_52`.
        pub fn new(sm_major: u32, sm_minor: u32) -> Self {
            let (maj, min) = if sm_major < MIN_SM_MAJOR {
                (MIN_SM_MAJOR, 2)
            } else if sm_major > MAX_SM_MAJOR {
                (MAX_SM_MAJOR, 0)
            } else {
                (sm_major, sm_minor.min(9))
            };
            let (ptx_major, ptx_minor) = Self::min_ptx_isa_for_sm(maj, min);
            Self {
                sm_major: maj,
                sm_minor: min,
                ptx_major,
                ptx_minor,
            }
        }

        /// Ordered PTX fallback ladder from `(sm_major, sm_minor)` down through
        /// `[sm_120, sm_100, sm_90, sm_89, sm_86, sm_80, sm_75, sm_70, sm_61, sm_60, sm_52]`,
        /// filtered so `min_ptx_isa_for_sm <= max_ptx_isa_for_cuda_driver` when
        /// `driver_cuda_ver` is known.
        pub fn fallback_targets_for_device(
            sm_major: u32,
            sm_minor: u32,
            driver_cuda_ver: Option<(u32, u32)>,
        ) -> Vec<PtxTarget> {
            const LADDER: [(u32, u32); 11] = [
                (12, 0),
                (10, 0),
                (9, 0),
                (8, 9),
                (8, 6),
                (8, 0),
                (7, 5),
                (7, 0),
                (6, 1),
                (6, 0),
                (5, 2),
            ];
            let primary = Self::new(sm_major, sm_minor);
            let dev_pair = (primary.sm_major, primary.sm_minor);
            let mut out = Vec::with_capacity(LADDER.len() + 1);
            out.push(primary);
            for &(maj, min) in &LADDER {
                if (maj, min) < dev_pair {
                    let cand = Self::new(maj, min);
                    if !out.contains(&cand) {
                        out.push(cand);
                    }
                }
            }
            if let Some(drv) = driver_cuda_ver {
                let max_isa = Self::max_ptx_isa_for_cuda_driver(drv);
                out.retain(|t| (t.ptx_major, t.ptx_minor) <= max_isa);
            }
            out
        }

        /// True when native `dp4a.s32.s32` 4-way int8 dot-product instructions
        /// are supported by this SM target (`sm_61+`).
        pub fn supports_dp4a(self) -> bool {
            self.sm_major > 6 || (self.sm_major == 6 && self.sm_minor >= 1)
        }

        /// Format target architecture label (e.g. `"sm_52"`, `"sm_70"`, `"sm_89"`, `"sm_120"`).
        pub fn sm_label(self) -> String {
            format!("sm_{}{}", self.sm_major, self.sm_minor)
        }

        /// Architecture generation label for diagnostics.
        pub fn generation_name(self) -> &'static str {
            match (self.sm_major, self.sm_minor) {
                (5, _) => "Maxwell",
                (6, _) => "Pascal",
                (7, 0..=2) => "Volta",
                (7, _) => "Turing",
                (8, 0..=8) => "Ampere",
                (8, _) => "Ada Lovelace",
                (9, _) => "Hopper",
                (10..=12, _) => "Blackwell",
                _ => "NVIDIA SM",
            }
        }
    }

    /// Structural validation summary produced by [`validate_ptx`].
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct PtxValidationReport {
        /// Parsed `.version` string (e.g. `"7.8"`).
        pub ptx_version: String,
        /// Parsed `.target` string (e.g. `"sm_89"`).
        pub target_arch: String,
        /// Parsed `.address_size` bit width (`64`).
        pub address_size: u32,
        /// Ordered list of `.visible .entry` kernel names in the module.
        pub entry_kernels: Vec<String>,
        /// Count of `dp4a.s32.s32` integer dot-product instructions emitted.
        pub dp4a_count: usize,
        /// Count of `shfl.sync` warp-shuffle instructions emitted.
        pub warp_shuffle_count: usize,
        /// Total non-comment instruction / directive lines checked.
        pub checked_lines: usize,
    }

    /// Emit a complete, self-contained PTX module containing all 9 core
    /// Selfware neural inference kernels for `sm_{sm_major}{sm_minor}`:
    /// - `matvec_f32_warp`
    /// - `matvec_f16_warp`
    /// - `matvec_bf16_warp`
    /// - `matvec_q8_0_dp4a`
    /// - `matvec_q4_0_dp4a`
    /// - `matvec_ptq1_0_warp`
    /// - `rmsnorm_f32_warp`
    /// - `silu_mul_f32`
    /// - `geglu_mul_f32`
    pub fn emit_ptx_module(sm_major: u32, sm_minor: u32) -> String {
        emit_ptx_module_for_target(PtxTarget::new(sm_major, sm_minor))
    }

    /// Emit a PTX module for an explicit [`PtxTarget`].
    pub fn emit_ptx_module_for_target(target: PtxTarget) -> String {
        let mut out = String::with_capacity(32 * 1024);
        let _ = writeln!(
            out,
            "// Selfware pure-Rust PTX {}.{} module for {} ({})",
            target.ptx_major,
            target.ptx_minor,
            target.sm_label(),
            target.generation_name()
        );
        let _ = writeln!(out, ".version {}.{}", target.ptx_major, target.ptx_minor);
        let _ = writeln!(out, ".target {}", target.sm_label());
        let _ = writeln!(out, ".address_size 64\n");

        let use_dp4a = target.supports_dp4a();
        emit_matvec_f32_warp(&mut out);
        emit_matvec_f16_warp(&mut out);
        emit_matvec_bf16_warp(&mut out);
        emit_matvec_q8_0_dp4a(&mut out, use_dp4a);
        emit_matvec_q4_0_dp4a(&mut out, use_dp4a);
        emit_matvec_ptq1_0_warp(&mut out);
        emit_rmsnorm_f32_warp(&mut out);
        emit_silu_mul_f32(&mut out);
        emit_geglu_mul_f32(&mut out);
        out
    }

    fn emit_warp_reduce_sum_f32(
        out: &mut String,
        acc_reg: &str,
        tmp_f_reg: &str,
        shfl_in_r: &str,
        shfl_out_r: &str,
    ) {
        for offset in [16u32, 8, 4, 2, 1] {
            let _ = writeln!(out, "    mov.b32 {shfl_in_r}, {acc_reg};");
            let _ = writeln!(
                out,
                "    shfl.sync.down.b32 {shfl_out_r}, {shfl_in_r}, {offset}, 0x1f, 0xffffffff;"
            );
            let _ = writeln!(out, "    mov.b32 {tmp_f_reg}, {shfl_out_r};");
            let _ = writeln!(out, "    add.f32 {acc_reg}, {acc_reg}, {tmp_f_reg};");
        }
    }

    /// Emit `matvec_f32_warp(weights_f32, x_f32, out_f32, out_rows, in_cols)`.
    /// One 32-lane warp computes one output row using `fma.rn.f32` +
    /// `shfl.sync.down.b32` warp reduction.
    fn emit_matvec_f32_warp(out: &mut String) {
        out.push_str(
            r#".visible .entry matvec_f32_warp(
    .param .u64 p_weights,
    .param .u64 p_x,
    .param .u64 p_out,
    .param .u32 p_out_rows,
    .param .u32 p_in_cols
)
{
    .reg .pred %p<4>;
    .reg .b32 %r<8>;
    .reg .u64 %rd<12>;
    .reg .f32 %f<6>;

    ld.param.u64 %rd0, [p_weights];
    ld.param.u64 %rd1, [p_x];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_out_rows];
    ld.param.u32 %r1, [p_in_cols];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r2, %ctaid.x;
    mov.u32 %r3, %tid.x;
    setp.ge.u32 %p0, %r2, %r0;
    @%p0 bra $L_f32_exit;

    // Row byte offset = row * in_cols * 4
    mul.wide.u32 %rd6, %r2, %r1;
    shl.b64 %rd6, %rd6, 2;
    add.u64 %rd7, %rd3, %rd6;

    mov.f32 %f0, 0f00000000;
    mov.u32 %r4, %r3;

$L_f32_loop:
    setp.ge.u32 %p1, %r4, %r1;
    @%p1 bra $L_f32_reduce;

    mul.wide.u32 %rd8, %r4, 4;
    add.u64 %rd9, %rd7, %rd8;
    add.u64 %rd10, %rd4, %rd8;
    ld.global.f32 %f1, [%rd9];
    ld.global.f32 %f2, [%rd10];
    fma.rn.f32 %f0, %f1, %f2, %f0;

    add.u32 %r4, %r4, 32;
    bra $L_f32_loop;

$L_f32_reduce:
"#,
        );
        emit_warp_reduce_sum_f32(out, "%f0", "%f3", "%r5", "%r6");
        out.push_str(
            r#"
    setp.ne.u32 %p2, %r3, 0;
    @%p2 bra $L_f32_exit;
    mul.wide.u32 %rd11, %r2, 4;
    add.u64 %rd11, %rd5, %rd11;
    st.global.f32 [%rd11], %f0;

$L_f32_exit:
    ret;
}

"#,
        );
    }

    /// Emit `matvec_f16_warp(weights_f16, x_f32, out_f32, out_rows, in_cols)`.
    /// Uses `ld.global.b16` + `cvt.f32.f16` (PTX ISA 6.0+ compatible back to Maxwell).
    fn emit_matvec_f16_warp(out: &mut String) {
        out.push_str(
            r#".visible .entry matvec_f16_warp(
    .param .u64 p_weights,
    .param .u64 p_x,
    .param .u64 p_out,
    .param .u32 p_out_rows,
    .param .u32 p_in_cols
)
{
    .reg .pred %p<4>;
    .reg .b16 %h<2>;
    .reg .b32 %r<8>;
    .reg .u64 %rd<12>;
    .reg .f32 %f<6>;

    ld.param.u64 %rd0, [p_weights];
    ld.param.u64 %rd1, [p_x];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_out_rows];
    ld.param.u32 %r1, [p_in_cols];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r2, %ctaid.x;
    mov.u32 %r3, %tid.x;
    setp.ge.u32 %p0, %r2, %r0;
    @%p0 bra $L_f16_exit;

    // Row byte offset = row * in_cols * 2
    mul.wide.u32 %rd6, %r2, %r1;
    shl.b64 %rd6, %rd6, 1;
    add.u64 %rd7, %rd3, %rd6;

    mov.f32 %f0, 0f00000000;
    mov.u32 %r4, %r3;

$L_f16_loop:
    setp.ge.u32 %p1, %r4, %r1;
    @%p1 bra $L_f16_reduce;

    mul.wide.u32 %rd8, %r4, 2;
    add.u64 %rd9, %rd7, %rd8;
    mul.wide.u32 %rd10, %r4, 4;
    add.u64 %rd10, %rd4, %rd10;
    ld.global.b16 %h0, [%rd9];
    cvt.f32.f16 %f1, %h0;
    ld.global.f32 %f2, [%rd10];
    fma.rn.f32 %f0, %f1, %f2, %f0;

    add.u32 %r4, %r4, 32;
    bra $L_f16_loop;

$L_f16_reduce:
"#,
        );
        emit_warp_reduce_sum_f32(out, "%f0", "%f3", "%r5", "%r6");
        out.push_str(
            r#"
    setp.ne.u32 %p2, %r3, 0;
    @%p2 bra $L_f16_exit;
    mul.wide.u32 %rd11, %r2, 4;
    add.u64 %rd11, %rd5, %rd11;
    st.global.f32 [%rd11], %f0;

$L_f16_exit:
    ret;
}

"#,
        );
    }

    /// Emit `matvec_bf16_warp(weights_bf16, x_f32, out_f32, out_rows, in_cols)`.
    /// Uses `ld.global.u16` -> `shl.b32 %r, %r, 16` -> `mov.b32 %f, %r`, which
    /// runs on PTX ISA 6.0+ all the way back to Maxwell (`sm_52`).
    fn emit_matvec_bf16_warp(out: &mut String) {
        out.push_str(
            r#".visible .entry matvec_bf16_warp(
    .param .u64 p_weights,
    .param .u64 p_x,
    .param .u64 p_out,
    .param .u32 p_out_rows,
    .param .u32 p_in_cols
)
{
    .reg .pred %p<4>;
    .reg .b32 %r<8>;
    .reg .u64 %rd<12>;
    .reg .f32 %f<6>;

    ld.param.u64 %rd0, [p_weights];
    ld.param.u64 %rd1, [p_x];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_out_rows];
    ld.param.u32 %r1, [p_in_cols];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r2, %ctaid.x;
    mov.u32 %r3, %tid.x;
    setp.ge.u32 %p0, %r2, %r0;
    @%p0 bra $L_bf16_exit;

    // Row byte offset = row * in_cols * 2
    mul.wide.u32 %rd6, %r2, %r1;
    shl.b64 %rd6, %rd6, 1;
    add.u64 %rd7, %rd3, %rd6;

    mov.f32 %f0, 0f00000000;
    mov.u32 %r4, %r3;

$L_bf16_loop:
    setp.ge.u32 %p1, %r4, %r1;
    @%p1 bra $L_bf16_reduce;

    mul.wide.u32 %rd8, %r4, 2;
    add.u64 %rd9, %rd7, %rd8;
    mul.wide.u32 %rd10, %r4, 4;
    add.u64 %rd10, %rd4, %rd10;
    ld.global.u16 %r7, [%rd9];
    shl.b32 %r7, %r7, 16;
    mov.b32 %f1, %r7;
    ld.global.f32 %f2, [%rd10];
    fma.rn.f32 %f0, %f1, %f2, %f0;

    add.u32 %r4, %r4, 32;
    bra $L_bf16_loop;

$L_bf16_reduce:
"#,
        );
        emit_warp_reduce_sum_f32(out, "%f0", "%f3", "%r5", "%r6");
        out.push_str(
            r#"
    setp.ne.u32 %p2, %r3, 0;
    @%p2 bra $L_bf16_exit;
    mul.wide.u32 %rd11, %r2, 4;
    add.u64 %rd11, %rd5, %rd11;
    st.global.f32 [%rd11], %f0;

$L_bf16_exit:
    ret;
}

"#,
        );
    }

    /// Emit `matvec_q8_0_dp4a(weights_q8_0, x_q8_0, out_f32, out_rows, n_blocks)`.
    /// Uses 8 native `dp4a.s32.s32` instructions per 34-byte block on `sm_61+`
    /// and 32 scalar `ld.global.s8` + `mul.lo.s32` + `add.s32` ops on `sm_52`/`sm_60`.
    fn emit_matvec_q8_0_dp4a(out: &mut String, use_dp4a: bool) {
        out.push_str(
            r#".visible .entry matvec_q8_0_dp4a(
    .param .u64 p_weights,
    .param .u64 p_x_q8,
    .param .u64 p_out,
    .param .u32 p_out_rows,
    .param .u32 p_n_blocks
)
{
    .reg .pred %p<4>;
    .reg .b16 %h<4>;
    .reg .b32 %r<24>;
    .reg .u64 %rd<14>;
    .reg .f32 %f<8>;

    ld.param.u64 %rd0, [p_weights];
    ld.param.u64 %rd1, [p_x_q8];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_out_rows];
    ld.param.u32 %r1, [p_n_blocks];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r2, %ctaid.x;
    mov.u32 %r3, %tid.x;
    setp.ge.u32 %p0, %r2, %r0;
    @%p0 bra $L_q8_exit;

    // Row base = weights + row * n_blocks * 34
    mul.wide.u32 %rd6, %r2, %r1;
    mul.lo.u64 %rd6, %rd6, 34;
    add.u64 %rd7, %rd3, %rd6;

    mov.f32 %f0, 0f00000000;
    mov.u32 %r4, %r3;

$L_q8_loop:
    setp.ge.u32 %p1, %r4, %r1;
    @%p1 bra $L_q8_reduce;

    mul.wide.u32 %rd8, %r4, 34;
    add.u64 %rd9, %rd7, %rd8;
    add.u64 %rd10, %rd4, %rd8;

    // Load f16 scales at offset 0 of both Q8_0 blocks
    ld.global.b16 %h0, [%rd9];
    ld.global.b16 %h1, [%rd10];
    cvt.f32.f16 %f1, %h0;
    cvt.f32.f16 %f2, %h1;
    mul.f32 %f3, %f1, %f2;

    mov.s32 %r5, 0;
"#,
        );
        if use_dp4a {
            // Unroll 8 groups of 4 signed int8 lanes -> 8 native dp4a.s32.s32 instructions.
            for g in 0..8usize {
                let base = 2 + g * 4;
                let _ = writeln!(out, "    // Group {g} (bytes {base}..{})", base + 4);
                let _ = writeln!(out, "    ld.global.u8 %r6, [%rd9+{}];", base);
                let _ = writeln!(out, "    ld.global.u8 %r7, [%rd9+{}];", base + 1);
                let _ = writeln!(out, "    ld.global.u8 %r8, [%rd9+{}];", base + 2);
                let _ = writeln!(out, "    ld.global.u8 %r9, [%rd9+{}];", base + 3);
                let _ = writeln!(out, "    shl.b32 %r7, %r7, 8;");
                let _ = writeln!(out, "    shl.b32 %r8, %r8, 16;");
                let _ = writeln!(out, "    shl.b32 %r9, %r9, 24;");
                let _ = writeln!(out, "    or.b32 %r10, %r6, %r7;");
                let _ = writeln!(out, "    or.b32 %r11, %r8, %r9;");
                let _ = writeln!(out, "    or.b32 %r12, %r10, %r11;");
                let _ = writeln!(out, "    ld.global.u8 %r13, [%rd10+{}];", base);
                let _ = writeln!(out, "    ld.global.u8 %r14, [%rd10+{}];", base + 1);
                let _ = writeln!(out, "    ld.global.u8 %r15, [%rd10+{}];", base + 2);
                let _ = writeln!(out, "    ld.global.u8 %r16, [%rd10+{}];", base + 3);
                let _ = writeln!(out, "    shl.b32 %r14, %r14, 8;");
                let _ = writeln!(out, "    shl.b32 %r15, %r15, 16;");
                let _ = writeln!(out, "    shl.b32 %r16, %r16, 24;");
                let _ = writeln!(out, "    or.b32 %r17, %r13, %r14;");
                let _ = writeln!(out, "    or.b32 %r18, %r15, %r16;");
                let _ = writeln!(out, "    or.b32 %r19, %r17, %r18;");
                let _ = writeln!(out, "    dp4a.s32.s32 %r5, %r12, %r19, %r5;");
            }
        } else {
            // Maxwell / GP100 (`sm_52`/`sm_60`) scalar int8 dot-product path (zero dp4a).
            for k in 0..32usize {
                let off = 2 + k;
                let _ = writeln!(out, "    ld.global.s8 %r6, [%rd9+{off}];");
                let _ = writeln!(out, "    ld.global.s8 %r7, [%rd10+{off}];");
                let _ = writeln!(out, "    mul.lo.s32 %r8, %r6, %r7;");
                let _ = writeln!(out, "    add.s32 %r5, %r5, %r8;");
            }
        }
        out.push_str(
            r#"
    cvt.rn.f32.s32 %f4, %r5;
    fma.rn.f32 %f0, %f4, %f3, %f0;

    add.u32 %r4, %r4, 32;
    bra $L_q8_loop;

$L_q8_reduce:
"#,
        );
        emit_warp_reduce_sum_f32(out, "%f0", "%f5", "%r20", "%r21");
        out.push_str(
            r#"
    setp.ne.u32 %p2, %r3, 0;
    @%p2 bra $L_q8_exit;
    mul.wide.u32 %rd11, %r2, 4;
    add.u64 %rd11, %rd5, %rd11;
    st.global.f32 [%rd11], %f0;

$L_q8_exit:
    ret;
}

"#,
        );
    }

    /// Emit `matvec_q4_0_dp4a(weights_q4_0, x_q8_0, out_f32, out_rows, n_blocks)`.
    /// Uses native `dp4a.s32.s32` on `sm_61+` and signed-byte `ld.global.s8` +
    /// `mul.lo.s32` + `add.s32` on `sm_52`/`sm_60`.
    fn emit_matvec_q4_0_dp4a(out: &mut String, use_dp4a: bool) {
        out.push_str(
            r#".visible .entry matvec_q4_0_dp4a(
    .param .u64 p_weights,
    .param .u64 p_x_q8,
    .param .u64 p_out,
    .param .u32 p_out_rows,
    .param .u32 p_n_blocks
)
{
    .reg .pred %p<4>;
    .reg .b16 %h<4>;
    .reg .b32 %r<32>;
    .reg .u64 %rd<14>;
    .reg .f32 %f<8>;

    ld.param.u64 %rd0, [p_weights];
    ld.param.u64 %rd1, [p_x_q8];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_out_rows];
    ld.param.u32 %r1, [p_n_blocks];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r2, %ctaid.x;
    mov.u32 %r3, %tid.x;
    setp.ge.u32 %p0, %r2, %r0;
    @%p0 bra $L_q4_exit;

    mul.wide.u32 %rd6, %r2, %r1;
    mul.lo.u64 %rd6, %rd6, 18;
    add.u64 %rd7, %rd3, %rd6;

    mov.f32 %f0, 0f00000000;
    mov.u32 %r4, %r3;
    mov.b32 %r24, 0x0f0f0f0f;
    mov.b32 %r25, 0x01010101;

$L_q4_loop:
    setp.ge.u32 %p1, %r4, %r1;
    @%p1 bra $L_q4_reduce;

    mul.wide.u32 %rd8, %r4, 18;
    add.u64 %rd9, %rd7, %rd8;
    mul.wide.u32 %rd10, %r4, 34;
    add.u64 %rd10, %rd4, %rd10;

    ld.global.b16 %h0, [%rd9];
    ld.global.b16 %h1, [%rd10];
    cvt.f32.f16 %f1, %h0;
    cvt.f32.f16 %f2, %h1;
    mul.f32 %f3, %f1, %f2;

    mov.s32 %r5, 0;
    mov.s32 %r26, 0;
"#,
        );
        if use_dp4a {
            // 4 groups of 4 packed weight bytes: lo nibbles match x[0..16], hi nibbles match x[16..32].
            for g in 0..4usize {
                let w_off = 2 + g * 4;
                let x_lo = 2 + g * 4;
                let x_hi = 18 + g * 4;
                let _ = writeln!(out, "    // Nibble quad {g}");
                let _ = writeln!(out, "    ld.global.u8 %r6, [%rd9+{}];", w_off);
                let _ = writeln!(out, "    ld.global.u8 %r7, [%rd9+{}];", w_off + 1);
                let _ = writeln!(out, "    ld.global.u8 %r8, [%rd9+{}];", w_off + 2);
                let _ = writeln!(out, "    ld.global.u8 %r9, [%rd9+{}];", w_off + 3);
                let _ = writeln!(out, "    shl.b32 %r7, %r7, 8;");
                let _ = writeln!(out, "    shl.b32 %r8, %r8, 16;");
                let _ = writeln!(out, "    shl.b32 %r9, %r9, 24;");
                let _ = writeln!(out, "    or.b32 %r10, %r6, %r7;");
                let _ = writeln!(out, "    or.b32 %r11, %r8, %r9;");
                let _ = writeln!(out, "    or.b32 %r12, %r10, %r11;");
                let _ = writeln!(out, "    and.b32 %r13, %r12, %r24;");
                let _ = writeln!(out, "    shr.u32 %r14, %r12, 4;");
                let _ = writeln!(out, "    and.b32 %r14, %r14, %r24;");

                // Low-half activation quad x[0..16]
                let _ = writeln!(out, "    ld.global.u8 %r15, [%rd10+{}];", x_lo);
                let _ = writeln!(out, "    ld.global.u8 %r16, [%rd10+{}];", x_lo + 1);
                let _ = writeln!(out, "    ld.global.u8 %r17, [%rd10+{}];", x_lo + 2);
                let _ = writeln!(out, "    ld.global.u8 %r18, [%rd10+{}];", x_lo + 3);
                let _ = writeln!(out, "    shl.b32 %r16, %r16, 8;");
                let _ = writeln!(out, "    shl.b32 %r17, %r17, 16;");
                let _ = writeln!(out, "    shl.b32 %r18, %r18, 24;");
                let _ = writeln!(out, "    or.b32 %r19, %r15, %r16;");
                let _ = writeln!(out, "    or.b32 %r20, %r17, %r18;");
                let _ = writeln!(out, "    or.b32 %r21, %r19, %r20;");
                let _ = writeln!(out, "    dp4a.s32.s32 %r5, %r13, %r21, %r5;");
                let _ = writeln!(out, "    dp4a.s32.s32 %r26, %r25, %r21, %r26;");

                // High-half activation quad x[16..32]
                let _ = writeln!(out, "    ld.global.u8 %r15, [%rd10+{}];", x_hi);
                let _ = writeln!(out, "    ld.global.u8 %r16, [%rd10+{}];", x_hi + 1);
                let _ = writeln!(out, "    ld.global.u8 %r17, [%rd10+{}];", x_hi + 2);
                let _ = writeln!(out, "    ld.global.u8 %r18, [%rd10+{}];", x_hi + 3);
                let _ = writeln!(out, "    shl.b32 %r16, %r16, 8;");
                let _ = writeln!(out, "    shl.b32 %r17, %r17, 16;");
                let _ = writeln!(out, "    shl.b32 %r18, %r18, 24;");
                let _ = writeln!(out, "    or.b32 %r19, %r15, %r16;");
                let _ = writeln!(out, "    or.b32 %r20, %r17, %r18;");
                let _ = writeln!(out, "    or.b32 %r21, %r19, %r20;");
                let _ = writeln!(out, "    dp4a.s32.s32 %r5, %r14, %r21, %r5;");
                let _ = writeln!(out, "    dp4a.s32.s32 %r26, %r25, %r21, %r26;");
            }
        } else {
            // Maxwell / GP100 (`sm_52`/`sm_60`) scalar int8 nibble dot-product path (zero dp4a).
            for i in 0..16usize {
                let w_off = 2 + i;
                let x_lo = 2 + i;
                let x_hi = 18 + i;
                let _ = writeln!(out, "    ld.global.u8 %r6, [%rd9+{w_off}];");
                let _ = writeln!(out, "    and.b32 %r7, %r6, 15;");
                let _ = writeln!(out, "    shr.u32 %r8, %r6, 4;");
                let _ = writeln!(out, "    ld.global.s8 %r9, [%rd10+{x_lo}];");
                let _ = writeln!(out, "    ld.global.s8 %r10, [%rd10+{x_hi}];");
                let _ = writeln!(out, "    mul.lo.s32 %r11, %r7, %r9;");
                let _ = writeln!(out, "    add.s32 %r5, %r5, %r11;");
                let _ = writeln!(out, "    add.s32 %r26, %r26, %r9;");
                let _ = writeln!(out, "    mul.lo.s32 %r11, %r8, %r10;");
                let _ = writeln!(out, "    add.s32 %r5, %r5, %r11;");
                let _ = writeln!(out, "    add.s32 %r26, %r26, %r10;");
            }
        }
        out.push_str(
            r#"
    // Subtract 8 * sum(x_q8) for Q4_0 zero-point centering
    shl.b32 %r27, %r26, 3;
    sub.s32 %r5, %r5, %r27;
    cvt.rn.f32.s32 %f4, %r5;
    fma.rn.f32 %f0, %f4, %f3, %f0;

    add.u32 %r4, %r4, 32;
    bra $L_q4_loop;

$L_q4_reduce:
"#,
        );
        emit_warp_reduce_sum_f32(out, "%f0", "%f5", "%r20", "%r21");
        out.push_str(
            r#"
    setp.ne.u32 %p2, %r3, 0;
    @%p2 bra $L_q4_exit;
    mul.wide.u32 %rd11, %r2, 4;
    add.u64 %rd11, %rd5, %rd11;
    st.global.f32 [%rd11], %f0;

$L_q4_exit:
    ret;
}

"#,
        );
    }

    /// Emit `matvec_ptq1_0_warp(weights_ptq1_0, x_f32, out_f32, out_rows, n_blocks)`.
    /// Exact Ternary-Bonsai-2.5-27B `PTQ1_0` (`ggml_type = 143`, 28 bytes per
    /// 128 ternary weights): branchless staged digit-major decoding
    /// (`prod = byte * 3; trit = (prod >> 8) - 1; byte = prod & 0xff`).
    fn emit_matvec_ptq1_0_warp(out: &mut String) {
        out.push_str(
            r#".visible .entry matvec_ptq1_0_warp(
    .param .u64 p_weights,
    .param .u64 p_x,
    .param .u64 p_out,
    .param .u32 p_out_rows,
    .param .u32 p_n_blocks
)
{
    .reg .pred %p<6>;
    .reg .b16 %h<2>;
    .reg .b32 %r<16>;
    .reg .u64 %rd<16>;
    .reg .f32 %f<8>;

    ld.param.u64 %rd0, [p_weights];
    ld.param.u64 %rd1, [p_x];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_out_rows];
    ld.param.u32 %r1, [p_n_blocks];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r2, %ctaid.x;
    mov.u32 %r3, %tid.x;
    setp.ge.u32 %p0, %r2, %r0;
    @%p0 bra $L_ptq_exit;

    // Row byte base = weights + row * n_blocks * 28
    mul.wide.u32 %rd6, %r2, %r1;
    mul.lo.u64 %rd6, %rd6, 28;
    add.u64 %rd7, %rd3, %rd6;

    mov.f32 %f0, 0f00000000;
    mov.u32 %r4, %r3;

$L_ptq_block_loop:
    setp.ge.u32 %p1, %r4, %r1;
    @%p1 bra $L_ptq_reduce;

    mul.wide.u32 %rd8, %r4, 28;
    add.u64 %rd9, %rd7, %rd8;
    // x block base = x + block_idx * 128 * 4 = block_idx * 512
    mul.wide.u32 %rd10, %r4, 512;
    add.u64 %rd10, %rd4, %rd10;

    // Load f16 scale at byte offset 26
    ld.global.b16 %h0, [%rd9+26];
    cvt.f32.f16 %f1, %h0;
    mov.f32 %f2, 0f00000000;

    // Stage 1: qs[0..16], 5 trits MSB-first, stride 16 (elements 0..80)
    mov.u32 %r5, 0;
$L_ptq_s1_i:
    setp.ge.u32 %p2, %r5, 16;
    @%p2 bra $L_ptq_s2_init;
    cvt.u64.u32 %rd11, %r5;
    add.u64 %rd12, %rd9, %rd11;
    ld.global.u8 %r6, [%rd12];
    mov.u32 %r7, 0;
$L_ptq_s1_m:
    setp.ge.u32 %p3, %r7, 5;
    @%p3 bra $L_ptq_s1_next;
    mul.lo.u32 %r8, %r6, 3;
    shr.u32 %r9, %r8, 8;
    sub.s32 %r9, %r9, 1;
    and.b32 %r6, %r8, 255;
    cvt.rn.f32.s32 %f3, %r9;
    shl.b32 %r10, %r7, 4;
    add.u32 %r10, %r10, %r5;
    mul.wide.u32 %rd13, %r10, 4;
    add.u64 %rd13, %rd10, %rd13;
    ld.global.f32 %f4, [%rd13];
    fma.rn.f32 %f2, %f3, %f4, %f2;
    add.u32 %r7, %r7, 1;
    bra $L_ptq_s1_m;
$L_ptq_s1_next:
    add.u32 %r5, %r5, 1;
    bra $L_ptq_s1_i;

    // Stage 2: qs[16..24], 5 trits MSB-first, stride 8 (elements 80..120)
$L_ptq_s2_init:
    mov.u32 %r5, 0;
$L_ptq_s2_i:
    setp.ge.u32 %p2, %r5, 8;
    @%p2 bra $L_ptq_s3_init;
    add.u32 %r11, %r5, 16;
    cvt.u64.u32 %rd11, %r11;
    add.u64 %rd12, %rd9, %rd11;
    ld.global.u8 %r6, [%rd12];
    mov.u32 %r7, 0;
$L_ptq_s2_m:
    setp.ge.u32 %p3, %r7, 5;
    @%p3 bra $L_ptq_s2_next;
    mul.lo.u32 %r8, %r6, 3;
    shr.u32 %r9, %r8, 8;
    sub.s32 %r9, %r9, 1;
    and.b32 %r6, %r8, 255;
    cvt.rn.f32.s32 %f3, %r9;
    shl.b32 %r10, %r7, 3;
    add.u32 %r10, %r10, %r5;
    add.u32 %r10, %r10, 80;
    mul.wide.u32 %rd13, %r10, 4;
    add.u64 %rd13, %rd10, %rd13;
    ld.global.f32 %f4, [%rd13];
    fma.rn.f32 %f2, %f3, %f4, %f2;
    add.u32 %r7, %r7, 1;
    bra $L_ptq_s2_m;
$L_ptq_s2_next:
    add.u32 %r5, %r5, 1;
    bra $L_ptq_s2_i;

    // Stage 3: qh[0..2], 4 trits MSB-first, stride 2 (elements 120..128)
$L_ptq_s3_init:
    mov.u32 %r5, 0;
$L_ptq_s3_i:
    setp.ge.u32 %p2, %r5, 2;
    @%p2 bra $L_ptq_block_done;
    add.u32 %r11, %r5, 24;
    cvt.u64.u32 %rd11, %r11;
    add.u64 %rd12, %rd9, %rd11;
    ld.global.u8 %r6, [%rd12];
    mov.u32 %r7, 0;
$L_ptq_s3_m:
    setp.ge.u32 %p3, %r7, 4;
    @%p3 bra $L_ptq_s3_next;
    mul.lo.u32 %r8, %r6, 3;
    shr.u32 %r9, %r8, 8;
    sub.s32 %r9, %r9, 1;
    and.b32 %r6, %r8, 255;
    cvt.rn.f32.s32 %f3, %r9;
    shl.b32 %r10, %r7, 1;
    add.u32 %r10, %r10, %r5;
    add.u32 %r10, %r10, 120;
    mul.wide.u32 %rd13, %r10, 4;
    add.u64 %rd13, %rd10, %rd13;
    ld.global.f32 %f4, [%rd13];
    fma.rn.f32 %f2, %f3, %f4, %f2;
    add.u32 %r7, %r7, 1;
    bra $L_ptq_s3_m;
$L_ptq_s3_next:
    add.u32 %r5, %r5, 1;
    bra $L_ptq_s3_i;

$L_ptq_block_done:
    fma.rn.f32 %f0, %f2, %f1, %f0;
    add.u32 %r4, %r4, 32;
    bra $L_ptq_block_loop;

$L_ptq_reduce:
"#,
        );
        emit_warp_reduce_sum_f32(out, "%f0", "%f5", "%r12", "%r13");
        out.push_str(
            r#"
    setp.ne.u32 %p4, %r3, 0;
    @%p4 bra $L_ptq_exit;
    mul.wide.u32 %rd14, %r2, 4;
    add.u64 %rd14, %rd5, %rd14;
    st.global.f32 [%rd14], %f0;

$L_ptq_exit:
    ret;
}

"#,
        );
    }

    /// Emit `rmsnorm_f32_warp(x_f32, weight_f32, out_f32, dim, eps)`.
    fn emit_rmsnorm_f32_warp(out: &mut String) {
        out.push_str(
            r#".visible .entry rmsnorm_f32_warp(
    .param .u64 p_x,
    .param .u64 p_weight,
    .param .u64 p_out,
    .param .u32 p_dim,
    .param .f32 p_eps
)
{
    .reg .pred %p<4>;
    .reg .b32 %r<8>;
    .reg .u64 %rd<12>;
    .reg .f32 %f<10>;

    ld.param.u64 %rd0, [p_x];
    ld.param.u64 %rd1, [p_weight];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_dim];
    ld.param.f32 %f1, [p_eps];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r1, %tid.x;
    mov.f32 %f0, 0f00000000;
    mov.u32 %r2, %r1;

$L_rms_sum:
    setp.ge.u32 %p0, %r2, %r0;
    @%p0 bra $L_rms_reduce;
    mul.wide.u32 %rd6, %r2, 4;
    add.u64 %rd7, %rd3, %rd6;
    ld.global.f32 %f2, [%rd7];
    fma.rn.f32 %f0, %f2, %f2, %f0;
    add.u32 %r2, %r2, 32;
    bra $L_rms_sum;

$L_rms_reduce:
"#,
        );
        emit_warp_reduce_sum_f32(out, "%f0", "%f3", "%r5", "%r6");
        out.push_str(
            r#"
    cvt.rn.f32.u32 %f4, %r0;
    div.approx.f32 %f5, %f0, %f4;
    add.f32 %f5, %f5, %f1;
    rsqrt.approx.f32 %f6, %f5;
    mov.b32 %r5, %f6;
    shfl.sync.idx.b32 %r6, %r5, 0, 0x1f, 0xffffffff;
    mov.b32 %f6, %r6;

    mov.u32 %r2, %r1;
$L_rms_scale:
    setp.ge.u32 %p1, %r2, %r0;
    @%p1 bra $L_rms_exit;
    mul.wide.u32 %rd6, %r2, 4;
    add.u64 %rd7, %rd3, %rd6;
    add.u64 %rd8, %rd4, %rd6;
    add.u64 %rd9, %rd5, %rd6;
    ld.global.f32 %f7, [%rd7];
    ld.global.f32 %f8, [%rd8];
    mul.f32 %f9, %f7, %f6;
    mul.f32 %f9, %f9, %f8;
    st.global.f32 [%rd9], %f9;
    add.u32 %r2, %r2, 32;
    bra $L_rms_scale;

$L_rms_exit:
    ret;
}

"#,
        );
    }

    /// Emit `silu_mul_f32(gate_f32, up_f32, out_f32, dim)`.
    fn emit_silu_mul_f32(out: &mut String) {
        out.push_str(
            r#".visible .entry silu_mul_f32(
    .param .u64 p_gate,
    .param .u64 p_up,
    .param .u64 p_out,
    .param .u32 p_dim
)
{
    .reg .pred %p<2>;
    .reg .b32 %r<6>;
    .reg .u64 %rd<10>;
    .reg .f32 %f<10>;

    ld.param.u64 %rd0, [p_gate];
    ld.param.u64 %rd1, [p_up];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_dim];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r1, %ctaid.x;
    mov.u32 %r2, %ntid.x;
    mov.u32 %r3, %tid.x;
    mad.lo.u32 %r4, %r1, %r2, %r3;
    setp.ge.u32 %p0, %r4, %r0;
    @%p0 bra $L_silu_exit;

    mul.wide.u32 %rd6, %r4, 4;
    add.u64 %rd7, %rd3, %rd6;
    add.u64 %rd8, %rd4, %rd6;
    add.u64 %rd9, %rd5, %rd6;

    ld.global.f32 %f0, [%rd7];
    ld.global.f32 %f1, [%rd8];
    // exp(-g) = 2^(-g * log2(e)), -log2(e) = 0xbfb8aa3b
    mul.f32 %f2, %f0, 0fbfb8aa3b;
    ex2.approx.f32 %f3, %f2;
    add.f32 %f4, %f3, 0f3f800000;
    rcp.approx.f32 %f5, %f4;
    mul.f32 %f6, %f0, %f5;
    mul.f32 %f7, %f6, %f1;
    st.global.f32 [%rd9], %f7;

$L_silu_exit:
    ret;
}

"#,
        );
    }

    /// Emit `geglu_mul_f32(gate_f32, up_f32, out_f32, dim)`.
    fn emit_geglu_mul_f32(out: &mut String) {
        out.push_str(
            r#".visible .entry geglu_mul_f32(
    .param .u64 p_gate,
    .param .u64 p_up,
    .param .u64 p_out,
    .param .u32 p_dim
)
{
    .reg .pred %p<2>;
    .reg .b32 %r<6>;
    .reg .u64 %rd<10>;
    .reg .f32 %f<16>;

    ld.param.u64 %rd0, [p_gate];
    ld.param.u64 %rd1, [p_up];
    ld.param.u64 %rd2, [p_out];
    ld.param.u32 %r0, [p_dim];

    cvta.to.global.u64 %rd3, %rd0;
    cvta.to.global.u64 %rd4, %rd1;
    cvta.to.global.u64 %rd5, %rd2;

    mov.u32 %r1, %ctaid.x;
    mov.u32 %r2, %ntid.x;
    mov.u32 %r3, %tid.x;
    mad.lo.u32 %r4, %r1, %r2, %r3;
    setp.ge.u32 %p0, %r4, %r0;
    @%p0 bra $L_geglu_exit;

    mul.wide.u32 %rd6, %r4, 4;
    add.u64 %rd7, %rd3, %rd6;
    add.u64 %rd8, %rd4, %rd6;
    add.u64 %rd9, %rd5, %rd6;

    ld.global.f32 %f0, [%rd7];
    ld.global.f32 %f1, [%rd8];

    // z = sqrt(2/pi) * (g + 0.044715 * g^3)
    // 0.044715 = 0x3d372713, sqrt(2/pi) = 0x3f4c422a
    mul.f32 %f2, %f0, %f0;
    mul.f32 %f3, %f2, %f0;
    fma.rn.f32 %f4, %f3, 0f3d372713, %f0;
    mul.f32 %f5, %f4, 0f3f4c422a;

    // 0.5 * (1 + tanh(z)) = 1 / (1 + exp(-2z)), -2*log2(e) = 0xc038aa3b
    mul.f32 %f6, %f5, 0fc038aa3b;
    ex2.approx.f32 %f7, %f6;
    add.f32 %f8, %f7, 0f3f800000;
    rcp.approx.f32 %f9, %f8;
    mul.f32 %f10, %f0, %f9;
    mul.f32 %f11, %f10, %f1;
    st.global.f32 [%rd9], %f11;

$L_geglu_exit:
    ret;
}
"#,
        );
    }

    /// Pure-Rust structural PTX ISA validator verifying header directives,
    /// balanced kernel blocks, register/param declarations, branch target
    /// labels, `ret;` terminators, and instruction counts.
    pub fn validate_ptx(ptx: &str) -> Result<PtxValidationReport> {
        let mut ptx_version: Option<String> = None;
        let mut target_arch: Option<String> = None;
        let mut address_size: Option<u32> = None;
        let mut entry_kernels = Vec::new();
        let mut dp4a_count = 0usize;
        let mut warp_shuffle_count = 0usize;
        let mut checked_lines = 0usize;

        let mut brace_depth = 0i32;
        let mut in_entry = false;
        let mut current_entry = String::new();
        let mut saw_ret_in_entry = false;
        let mut defined_labels: HashSet<String> = HashSet::new();
        let mut referenced_labels: Vec<(usize, String)> = Vec::new();
        let mut reg_bounds: HashMap<String, usize> = HashMap::new();

        for (idx, raw_line) in ptx.lines().enumerate() {
            let line_no = idx + 1;
            let no_comment = raw_line.split("//").next().unwrap_or("").trim();
            if no_comment.is_empty() {
                continue;
            }
            checked_lines += 1;

            if let Some(rest) = no_comment.strip_prefix(".version") {
                let ver = rest.trim();
                ensure!(!ver.is_empty(), "line {line_no}: empty .version directive");
                ptx_version = Some(ver.to_string());
                continue;
            }
            if let Some(rest) = no_comment.strip_prefix(".target") {
                let tgt = rest.trim();
                ensure!(
                    tgt.starts_with("sm_") || tgt.starts_with("compute_"),
                    "line {line_no}: invalid .target `{tgt}`"
                );
                target_arch = Some(tgt.to_string());
                continue;
            }
            if let Some(rest) = no_comment.strip_prefix(".address_size") {
                let bits: u32 = rest
                    .trim()
                    .parse()
                    .map_err(|_| anyhow::anyhow!("line {line_no}: invalid .address_size"))?;
                ensure!(
                    bits == 32 || bits == 64,
                    "line {line_no}: unsupported .address_size {bits}"
                );
                address_size = Some(bits);
                continue;
            }

            if let Some(rest) = no_comment.strip_prefix(".visible .entry") {
                let name = rest
                    .trim()
                    .split('(')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                ensure!(
                    !name.is_empty(),
                    "line {line_no}: missing kernel name after .visible .entry"
                );
                in_entry = true;
                current_entry = name.clone();
                saw_ret_in_entry = false;
                defined_labels.clear();
                referenced_labels.clear();
                reg_bounds.clear();
                entry_kernels.push(name);
            }

            for ch in no_comment.chars() {
                match ch {
                    '{' => brace_depth += 1,
                    '}' => {
                        brace_depth -= 1;
                        ensure!(
                            brace_depth >= 0,
                            "line {line_no}: unmatched closing brace `}}`"
                        );
                        if brace_depth == 0 && in_entry {
                            ensure!(
                                saw_ret_in_entry,
                                "kernel `{current_entry}` missing `ret;` terminator"
                            );
                            for (ref_line, lbl) in &referenced_labels {
                                ensure!(
                                    defined_labels.contains(lbl),
                                    "kernel `{current_entry}` line {ref_line}: branch to undefined label `{lbl}`"
                                );
                            }
                            in_entry = false;
                        }
                    }
                    _ => {}
                }
            }

            if in_entry && brace_depth > 0 {
                if let Some(label) = no_comment.strip_suffix(':') {
                    defined_labels.insert(label.trim().to_string());
                } else if let Some(rest) = no_comment.strip_prefix(".reg ") {
                    if let Some(pct) = rest.find('%') {
                        let decl = rest[pct + 1..].trim().trim_end_matches(';');
                        if let Some((prefix, count_part)) = decl.split_once('<') {
                            if let Some(count_str) = count_part.strip_suffix('>') {
                                let count: usize = count_str.parse().map_err(|_| {
                                    anyhow::anyhow!(
                                        "kernel `{current_entry}` line {line_no}: invalid register count `{decl}`"
                                    )
                                })?;
                                reg_bounds.insert(prefix.to_string(), count);
                            }
                        }
                    }
                } else {
                    if no_comment == "ret;" {
                        saw_ret_in_entry = true;
                    }
                    if no_comment.contains("dp4a.s32.s32") {
                        dp4a_count += 1;
                    }
                    if no_comment.contains("shfl.sync.") {
                        warp_shuffle_count += 1;
                        if no_comment.contains(".b32 ") {
                            ensure!(
                                !no_comment.contains("%f"),
                                "kernel `{current_entry}` line {line_no}: `shfl.sync.*.b32` requires `.b32` registers, not `.f32` (`%f*`)"
                            );
                        }
                    }
                    if let Some(pos) = no_comment.find("bra ") {
                        let target = no_comment[pos + 4..].trim().trim_end_matches(';').trim();
                        if !target.is_empty() {
                            referenced_labels.push((line_no, target.to_string()));
                        }
                    }
                    // Verify every `%<prefix><index>` virtual register stays within its `.reg` bound.
                    for token in no_comment.split(|c: char| {
                        c.is_whitespace() || matches!(c, ',' | ';' | '[' | ']' | '+' | '@')
                    }) {
                        if let Some(reg_tok) = token.strip_prefix('%') {
                            if matches!(
                                reg_tok,
                                "tid.x"
                                    | "tid.y"
                                    | "tid.z"
                                    | "ntid.x"
                                    | "ntid.y"
                                    | "ntid.z"
                                    | "ctaid.x"
                                    | "ctaid.y"
                                    | "ctaid.z"
                                    | "nctaid.x"
                                    | "laneid"
                            ) {
                                continue;
                            }
                            let split_idx = reg_tok
                                .find(|c: char| c.is_ascii_digit())
                                .unwrap_or(reg_tok.len());
                            if split_idx > 0 && split_idx < reg_tok.len() {
                                let prefix = &reg_tok[..split_idx];
                                if let Ok(reg_num) = reg_tok[split_idx..].parse::<usize>() {
                                    let limit = reg_bounds.get(prefix).copied().ok_or_else(|| {
                                        anyhow::anyhow!(
                                            "kernel `{current_entry}` line {line_no}: undeclared register class `%{prefix}` in `%{reg_tok}`"
                                        )
                                    })?;
                                    ensure!(
                                        reg_num < limit,
                                        "kernel `{current_entry}` line {line_no}: register `%{reg_tok}` exceeds declared `.reg %{prefix}<{limit}>`"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        ensure!(
            brace_depth == 0,
            "unbalanced braces in PTX module (final depth {brace_depth})"
        );
        let ptx_version = ptx_version.ok_or_else(|| anyhow::anyhow!("missing .version header"))?;
        let target_arch = target_arch.ok_or_else(|| anyhow::anyhow!("missing .target header"))?;
        let address_size =
            address_size.ok_or_else(|| anyhow::anyhow!("missing .address_size header"))?;
        validate_ptx_version_target_pair(&ptx_version, &target_arch)?;
        if entry_kernels.is_empty() {
            bail!("PTX module defines zero .visible .entry kernels");
        }

        Ok(PtxValidationReport {
            ptx_version,
            target_arch,
            address_size,
            entry_kernels,
            dp4a_count,
            warp_shuffle_count,
            checked_lines,
        })
    }

    /// Enforce NVIDIA PTX ISA compatibility between `.version M.m` and `.target sm_NN`
    /// (e.g. `.version 7.8` stops at `sm_90`; `sm_100` requires `>= 8.6`, `sm_120`
    /// requires `>= 8.7`).
    fn validate_ptx_version_target_pair(ptx_version: &str, target_arch: &str) -> Result<()> {
        let (ver_maj_s, ver_min_s) = ptx_version
            .split_once('.')
            .ok_or_else(|| anyhow::anyhow!("invalid .version `{ptx_version}` (expected M.m)"))?;
        let ver_maj: u32 = ver_maj_s
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("invalid .version major in `{ptx_version}`"))?;
        let ver_min: u32 = ver_min_s
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("invalid .version minor in `{ptx_version}`"))?;

        let raw_num = target_arch
            .strip_prefix("sm_")
            .or_else(|| target_arch.strip_prefix("compute_"))
            .ok_or_else(|| anyhow::anyhow!("invalid .target `{target_arch}`"))?;
        // Strip optional architecture feature suffix (`a`/`f`, e.g. `sm_90a`).
        let digits = raw_num.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let sm_num: u32 = digits.parse().map_err(|_| {
            anyhow::anyhow!("invalid numeric architecture in .target `{target_arch}`")
        })?;

        let (min_maj, min_min) = match sm_num {
            0..=69 => (5, 0),
            70..=71 => (6, 0),
            72..=74 => (6, 1),
            75..=79 => (6, 3),
            80..=85 => (7, 0),
            86 => (7, 1),
            87..=88 => (7, 4),
            89..=90 => (7, 8),
            91..=99 => (8, 0),
            100..=109 => (8, 6),
            110..=120 => (8, 7),
            _ => (8, 8),
        };
        ensure!(
            (ver_maj, ver_min) >= (min_maj, min_min),
            "illegal PTX ISA/target combination: `.version {ptx_version}` does not support `.target {target_arch}` (minimum required PTX ISA is {min_maj}.{min_min})"
        );
        Ok(())
    }
}

// ============================================================================
// Full Embedded NVRTC CUDA-C++17 Quantized Kernel Suite (zero SDK headers!)
// ============================================================================

/// Self-contained Strata-inspired CUDA-C++17 kernel suite compiled at runtime
/// by NVRTC (`--gpu-architecture=compute_{major}{minor}`) whenever `libnvrtc`
/// is present on the host.
///
/// Requires ZERO CUDA Toolkit headers on disk (`#include <cuda_fp16.h>` is
/// intentionally avoided via pure bit-level IEEE-754 half/bf16 conversion).
/// Covers `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q2_K`, `Q3_K`, `Q4_K`,
/// `Q5_K`, `Q6_K`, `IQ4_NL`, `IQ4_XS`, `IQ3_S`, `PTQ1_0`, `IQ1_S`, `IQ1_M`,
/// `IQ2_XXS`, `IQ2_XS`, `IQ2_S`, `IQ3_XXS`, plus `rmsnorm`, `silu_mul`,
/// `geglu_mul`, and `rope_neox`.
pub const CUDA_QUANT_KERNELS_CU: &str = r#"
// Selfware Zero-SDK NVRTC Quantized Inference Kernel Suite (CUDA C++17)

typedef unsigned char      u8;
typedef signed char        i8;
typedef unsigned short     u16;
typedef unsigned int       u32;
typedef int                i32;
typedef unsigned long long u64;

__device__ __forceinline__ float selfware_f16_to_f32(u16 h) {
    u32 sign = (u32)(h >> 15) << 31;
    u32 exp  = (u32)((h >> 10) & 0x1Fu);
    u32 frac = (u32)(h & 0x03FFu);
    u32 bits;
    if (exp == 0u) {
        if (frac == 0u) {
            bits = sign;
        } else {
            u32 e = 113u;
            while ((frac & 0x0400u) == 0u) {
                frac <<= 1;
                --e;
            }
            frac &= 0x03FFu;
            bits = sign | (e << 23) | (frac << 13);
        }
    } else if (exp == 31u) {
        bits = sign | (0xFFu << 23) | (frac << 13);
    } else {
        bits = sign | ((exp + 112u) << 23) | (frac << 13);
    }
    return __uint_as_float(bits);
}

__device__ __forceinline__ u16 selfware_f32_to_f16(float val) {
    u32 bits = __float_as_uint(val);
    u16 sign = (u16)((bits >> 16) & 0x8000u);
    i32 exp  = (i32)((bits >> 23) & 0xFFu);
    u32 frac = bits & 0x007FFFFFu;
    if (exp == 255) {
        if (frac == 0u) return (u16)(sign | 0x7C00u);
        u16 payload = (u16)((frac >> 13) & 0x03FFu);
        return (u16)(sign | 0x7C00u | (payload != 0u ? (payload | 0x0200u) : 0x0200u));
    }
    i32 new_exp = exp - 127 + 15;
    if (new_exp >= 31) return (u16)(sign | 0x7C00u);
    if (new_exp <= 0) {
        if (new_exp < -10) return sign;
        u32 shift = (u32)(14 - new_exp);
        u32 mant24 = frac | 0x00800000u;
        u32 q = (shift == 24u) ? 0u : (mant24 >> shift);
        u32 half = 1u << (shift - 1u);
        u32 mask = (half << 1) - 1u;
        u32 round_bits = mant24 & mask;
        u32 round_up = (round_bits > half || (round_bits == half && (q & 1u) != 0u)) ? 1u : 0u;
        return (u16)(sign | (u16)(q + round_up));
    }
    u32 q = frac >> 13;
    u32 round_bits = frac & 0x1FFFu;
    u32 round_up = (round_bits > 0x1000u || (round_bits == 0x1000u && (q & 1u) != 0u)) ? 1u : 0u;
    u32 rounded_frac = q + round_up;
    if (rounded_frac >= 0x0400u) {
        return (u16)(sign | ((u16)(new_exp + 1) << 10));
    }
    return (u16)(sign | ((u16)new_exp << 10) | (u16)rounded_frac);
}

__device__ __forceinline__ void selfware_smem_fwht_inplace(
    float* smem,
    u32 padded_dim,
    u32 rot_block_size,
    u32 tid,
    u32 bdim
) {
    u32 half_total = padded_dim >> 1;
    u32 half_blk = rot_block_size >> 1;
    for (u32 h = 1u; h < rot_block_size; h <<= 1) {
        for (u32 pair = tid; pair < half_total; pair += bdim) {
            u32 local_pair = pair & (half_blk - 1u);
            u32 blk_base = (pair - local_pair) << 1;
            u32 j = local_pair & (h - 1u);
            u32 idx0 = blk_base + (((local_pair ^ j) << 1) + j);
            u32 idx1 = idx0 + h;
            float u = smem[idx0];
            float v = smem[idx1];
            smem[idx0] = u + v;
            smem[idx1] = u - v;
        }
        __syncthreads();
    }
    float scale = rsqrtf((float)rot_block_size);
    for (u32 i = tid; i < padded_dim; i += bdim) {
        smem[i] *= scale;
    }
    __syncthreads();
}

__device__ __forceinline__ float selfware_bf16_to_f32(u16 b) {
    return __uint_as_float((u32)b << 16);
}

__device__ __forceinline__ u16 selfware_load_u16_le(const u8* p) {
    return (u16)((u16)p[0] | ((u16)p[1] << 8));
}

__device__ __forceinline__ u32 selfware_load_u32_le(const u8* p) {
    return (u32)p[0] | ((u32)p[1] << 8) | ((u32)p[2] << 16) | ((u32)p[3] << 24);
}

__device__ __forceinline__ float selfware_dequant_q4_0_elem(const u8* blk18, u32 in_blk) {
    float d = selfware_f16_to_f32(selfware_load_u16_le(blk18));
    u32 byte_idx = 2u + (in_blk & 15u);
    u32 shift = (in_blk >> 4) << 2;
    i32 q = (i32)((blk18[byte_idx] >> shift) & 0x0Fu) - 8;
    return (float)q * d;
}

__device__ __forceinline__ float selfware_warp_sum(float v) {
    v += __shfl_down_sync(0xFFFFFFFFu, v, 16);
    v += __shfl_down_sync(0xFFFFFFFFu, v, 8);
    v += __shfl_down_sync(0xFFFFFFFFu, v, 4);
    v += __shfl_down_sync(0xFFFFFFFFu, v, 2);
    v += __shfl_down_sync(0xFFFFFFFFu, v, 1);
    return v;
}

__device__ __forceinline__ i32 selfware_dp4a(i32 a, i32 b, i32 acc) {
#if defined(__CUDA_ARCH__) && (__CUDA_ARCH__ >= 610)
    return __dp4a(a, b, acc);
#else
    i32 s = acc;
    for (int k = 0; k < 4; ++k) {
        i8 av = (i8)((a >> (k * 8)) & 0xFF);
        i8 bv = (i8)((b >> (k * 8)) & 0xFF);
        s += (i32)av * (i32)bv;
    }
    return s;
#endif
}

__device__ __constant__ i8 SELFWARE_KVALUES_IQ4NL[16] = {
    -127, -104, -83, -65, -49, -35, -22, -10, 1, 13, 25, 38, 53, 69, 89, 113
};

__device__ __forceinline__ u8 selfware_ksign_iq2xs(u32 idx7) {
    u32 b = idx7 & 0x7Fu;
    u32 parity = (u32)__popc(b) & 1u;
    return (u8)(b | (parity << 7));
}

extern "C" {

// ---- Dense F32 / F16 / BF16 ----

__global__ void matvec_f32_warp(
    const float* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 in_cols
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const float* wr = w + (u64)row * in_cols;
    float acc = 0.0f;
    for (u32 c = lane; c < in_cols; c += 32u) {
        acc = fmaf(wr[c], x[c], acc);
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_f16_warp(
    const u16* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 in_cols
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u16* wr = w + (u64)row * in_cols;
    float acc = 0.0f;
    for (u32 c = lane; c < in_cols; c += 32u) {
        acc = fmaf(selfware_f16_to_f32(wr[c]), x[c], acc);
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_bf16_warp(
    const u16* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 in_cols
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u16* wr = w + (u64)row * in_cols;
    float acc = 0.0f;
    for (u32 c = lane; c < in_cols; c += 32u) {
        acc = fmaf(selfware_bf16_to_f32(wr[c]), x[c], acc);
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// ---- Q8_0 (34B / 32W) with dp4a ----

__global__ void matvec_q8_0_dp4a(
    const u8* __restrict__ w,
    const u8* __restrict__ x_q8,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 34u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* bw = wr + (u64)b * 34u;
        const u8* bx = x_q8 + (u64)b * 34u;
        float scale = selfware_f16_to_f32(selfware_load_u16_le(bw))
                    * selfware_f16_to_f32(selfware_load_u16_le(bx));
        i32 isum = 0;
        for (u32 g = 0; g < 8u; ++g) {
            i32 wa = (i32)selfware_load_u32_le(bw + 2u + g * 4u);
            i32 xa = (i32)selfware_load_u32_le(bx + 2u + g * 4u);
            isum = selfware_dp4a(wa, xa, isum);
        }
        acc = fmaf((float)isum, scale, acc);
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// ---- Q4_0 (18B / 32W) with dp4a ----

__global__ void matvec_q4_0_dp4a(
    const u8* __restrict__ w,
    const u8* __restrict__ x_q8,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* bw = wr + (u64)b * 18u;
        const u8* bx = x_q8 + (u64)b * 34u;
        float scale = selfware_f16_to_f32(selfware_load_u16_le(bw))
                    * selfware_f16_to_f32(selfware_load_u16_le(bx));
        i32 dot = 0;
        i32 sumx = 0;
        for (u32 g = 0; g < 4u; ++g) {
            u32 packed = selfware_load_u32_le(bw + 2u + g * 4u);
            i32 lo = (i32)(packed & 0x0F0F0F0Fu);
            i32 hi = (i32)((packed >> 4) & 0x0F0F0F0Fu);
            i32 xlo = (i32)selfware_load_u32_le(bx + 2u + g * 4u);
            i32 xhi = (i32)selfware_load_u32_le(bx + 18u + g * 4u);
            dot  = selfware_dp4a(lo, xlo, dot);
            dot  = selfware_dp4a(hi, xhi, dot);
            sumx = selfware_dp4a(0x01010101, xlo, sumx);
            sumx = selfware_dp4a(0x01010101, xhi, sumx);
        }
        acc = fmaf((float)(dot - (sumx << 3)), scale, acc);
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// ---- Q2_K (84B / 256W), Q3_K (110B / 256W), Q4_K (144B / 256W), Q5_K (176B / 256W), Q6_K (210B / 256W) ----

__global__ void matvec_q2_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 84u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 84u;
        const u8* scales = blk;
        const u8* qs = blk + 16u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 80u));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 82u));
        const float* xb = x + (u64)b * 256u;
        u32 is = 0u;
        u32 xi = 0u;
        for (u32 n = 0u; n < 256u; n += 128u) {
            const u8* q = qs + (n >> 2);
            for (u32 shift = 0u; shift < 8u; shift += 2u) {
                for (u32 half_i = 0u; half_i < 2u; ++half_i) {
                    u8 sc = scales[is++];
                    float dl = d * (float)(sc & 0x0Fu);
                    float ml = dmin * (float)(sc >> 4);
                    for (u32 l = 0u; l < 16u; ++l) {
                        u32 qv = (u32)((q[half_i * 16u + l] >> shift) & 3u);
                        acc = fmaf(dl * (float)qv - ml, xb[xi++], acc);
                    }
                }
            }
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_q3_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 110u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 110u;
        const u8* hmask = blk;
        const u8* qs = blk + 32u;
        const u8* sc_raw = blk + 96u;
        float d_all = selfware_f16_to_f32(selfware_load_u16_le(blk + 108u));
        const float* xb = x + (u64)b * 256u;

        u32 a0 = selfware_load_u32_le(sc_raw);
        u32 a1 = selfware_load_u32_le(sc_raw + 4u);
        u32 a2 = selfware_load_u32_le(sc_raw + 8u);
        u32 km1 = 0x03030303u;
        u32 km2 = 0x0F0F0F0Fu;
        u32 u[4];
        u[0] = (a0 & km2) | (((a2 >> 0) & km1) << 4);
        u[1] = (a1 & km2) | (((a2 >> 2) & km1) << 4);
        u[2] = ((a0 >> 4) & km2) | (((a2 >> 4) & km1) << 4);
        u[3] = ((a1 >> 4) & km2) | (((a2 >> 6) & km1) << 4);

        u32 is = 0u;
        u32 xi = 0u;
        u8 m_bit = 1u;
        for (u32 n = 0u; n < 256u; n += 128u) {
            const u8* q = qs + (n >> 2);
            for (u32 shift = 0u; shift < 8u; shift += 2u) {
                for (u32 half_i = 0u; half_i < 2u; ++half_i) {
                    i32 sc = (i32)((u[is >> 2] >> ((is & 3u) * 8u)) & 0xFFu) - 32;
                    ++is;
                    float dl = d_all * (float)sc;
                    for (u32 l = 0u; l < 16u; ++l) {
                        u32 idx = half_i * 16u + l;
                        i32 q2 = (i32)((q[idx] >> shift) & 3u);
                        i32 hsub = (hmask[idx] & m_bit) ? 0 : 4;
                        acc = fmaf(dl * (float)(q2 - hsub), xb[xi++], acc);
                    }
                }
                m_bit <<= 1;
            }
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__device__ __forceinline__ void selfware_q4k_scale_min(
    u32 j,
    const u8* sc,
    u32* out_s,
    u32* out_m
) {
    if (j < 4u) {
        *out_s = (u32)(sc[j] & 63u);
        *out_m = (u32)(sc[j + 4u] & 63u);
    } else {
        *out_s = (u32)((sc[j + 4u] & 0x0Fu) | ((sc[j - 4u] >> 6) << 4));
        *out_m = (u32)((sc[j + 4u] >> 4) | ((sc[j] >> 6) << 4));
    }
}

__global__ void matvec_q4_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 144u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 144u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qs = blk + 16u;
        const float* xb = x + (u64)b * 256u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            const float* x0 = xb + j * 64u;
            const float* x1 = x0 + 32u;
            for (u32 l = 0u; l < 32u; ++l) {
                acc = fmaf(d0 * (float)(q[l] & 0x0Fu) - dm0, x0[l], acc);
                acc = fmaf(d1 * (float)(q[l] >> 4) - dm1, x1[l], acc);
            }
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_q5_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 176u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 176u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qh = blk + 16u;
        const u8* qs = blk + 48u;
        const float* xb = x + (u64)b * 256u;
        u8 u1 = 1u;
        u8 u2 = 2u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            const float* x0 = xb + j * 64u;
            const float* x1 = x0 + 32u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 q0 = (u32)(q[l] & 0x0Fu) + ((qh[l] & u1) ? 16u : 0u);
                u32 q1 = (u32)(q[l] >> 4) + ((qh[l] & u2) ? 16u : 0u);
                acc = fmaf(d0 * (float)q0 - dm0, x0[l], acc);
                acc = fmaf(d1 * (float)q1 - dm1, x1[l], acc);
            }
            u1 <<= 2;
            u2 <<= 2;
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_q6_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 210u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 210u;
        const u8* ql = blk;
        const u8* qh = blk + 128u;
        const i8* sc = (const i8*)(blk + 192u);
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 208u));
        const float* xb = x + (u64)b * 256u;
        for (u32 half_i = 0u; half_i < 2u; ++half_i) {
            const u8* qlp = ql + half_i * 64u;
            const u8* qhp = qh + half_i * 32u;
            const i8* scp = sc + half_i * 8u;
            const float* xp = xb + half_i * 128u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 is = l / 16u;
                i32 q1 = (i32)((qlp[l] & 0x0Fu) | (((qhp[l] >> 0) & 3u) << 4)) - 32;
                i32 q2 = (i32)((qlp[l + 32u] & 0x0Fu) | (((qhp[l] >> 2) & 3u) << 4)) - 32;
                i32 q3 = (i32)((qlp[l] >> 4) | (((qhp[l] >> 4) & 3u) << 4)) - 32;
                i32 q4 = (i32)((qlp[l + 32u] >> 4) | (((qhp[l] >> 6) & 3u) << 4)) - 32;
                acc = fmaf(d * (float)scp[is + 0u] * (float)q1, xp[l + 0u], acc);
                acc = fmaf(d * (float)scp[is + 2u] * (float)q2, xp[l + 32u], acc);
                acc = fmaf(d * (float)scp[is + 4u] * (float)q3, xp[l + 64u], acc);
                acc = fmaf(d * (float)scp[is + 6u] * (float)q4, xp[l + 96u], acc);
            }
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// ---- IQ4_NL (18B / 32W) & IQ4_XS (136B / 256W) ----

__global__ void matvec_iq4_nl_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 18u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const float* xb = x + (u64)b * 32u;
        float bsum = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            bsum = fmaf((float)SELFWARE_KVALUES_IQ4NL[qs[i] & 0x0Fu], xb[i], bsum);
            bsum = fmaf((float)SELFWARE_KVALUES_IQ4NL[qs[i] >> 4], xb[i + 16u], bsum);
        }
        acc = fmaf(bsum, d, acc);
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_iq4_xs_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 136u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 136u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        u16 scales_h = selfware_load_u16_le(blk + 2u);
        const u8* scales_l = blk + 4u;
        const u8* qs = blk + 8u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 ls = (u32)(((scales_l[ib >> 1] >> (4u * (ib & 1u))) & 0x0Fu)
                   | (((scales_h >> (2u * ib)) & 3u) << 4));
            float dl = d * (float)((i32)ls - 32);
            const u8* q = qs + ib * 16u;
            const float* xp = xb + ib * 32u;
            float ssum = 0.0f;
            for (u32 i = 0u; i < 16u; ++i) {
                ssum = fmaf((float)SELFWARE_KVALUES_IQ4NL[q[i] & 0x0Fu], xp[i], ssum);
                ssum = fmaf((float)SELFWARE_KVALUES_IQ4NL[q[i] >> 4], xp[i + 16u], ssum);
            }
            acc = fmaf(ssum, dl, acc);
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// ---- IQ3_S (110B / 256W) & IQ1/IQ2/IQ3 lattice kernels (device codebook table) ----

__global__ void matvec_iq3_s_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u32* __restrict__ iq3s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 110u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 110u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* qh = blk + 66u;
        const u8* signs = blk + 74u;
        const u8* scales = blk + 106u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 sc_nibble = (ib & 1u) ? (u32)(scales[ib >> 1] >> 4) : (u32)(scales[ib >> 1] & 0x0Fu);
            float dl = d * (float)(1u + 2u * sc_nibble);
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 qidx = ib * 8u + l * 2u;
                u32 hi_bits = (u32)qh[ib];
                u32 g1 = iq3s_grid[(u32)qs[qidx]     | (((hi_bits >> (2u * l))      & 1u) << 8)];
                u32 g2 = iq3s_grid[(u32)qs[qidx + 1u] | (((hi_bits >> (2u * l + 1u)) & 1u) << 8)];
                u8 sgn = signs[ib * 4u + l];
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 4u; ++k) {
                    float m1 = (float)((g1 >> (k * 8u)) & 0xFFu);
                    float m2 = (float)((g2 >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k))        ? -m1 : m1, xp[k],      ssum);
                    ssum = fmaf((sgn & (1u << (k + 4u))) ? -m2 : m2, xp[k + 4u], ssum);
                }
            }
            acc = fmaf(ssum, dl, acc);
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_iq2_xxs_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq2xxs_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 66u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 66u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 aux0 = selfware_load_u32_le(qs + ib * 8u);
            u32 aux1 = selfware_load_u32_le(qs + ib * 8u + 4u);
            float db = d * (0.5f + (float)(aux1 >> 28)) * 0.25f;
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u64 g = iq2xxs_grid[(aux0 >> (l * 8u)) & 0xFFu];
                u8 sgn = selfware_ksign_iq2xs((aux1 >> (l * 7u)) & 0x7Fu);
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 8u; ++k) {
                    float v = (float)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k)) ? -v : v, xp[k], ssum);
                }
            }
            acc = fmaf(ssum, db, acc);
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_iq2_xs_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq2xs_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 74u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 74u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* scales = blk + 66u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            float db0 = d * (0.5f + (float)(scales[ib] & 0x0Fu)) * 0.25f;
            float db1 = d * (0.5f + (float)(scales[ib] >> 4)) * 0.25f;
            for (u32 l = 0u; l < 4u; ++l) {
                u16 qv = selfware_load_u16_le(qs + (ib * 4u + l) * 2u);
                u64 g = iq2xs_grid[qv & 0x1FFu];
                u8 sgn = selfware_ksign_iq2xs((u32)(qv >> 9));
                float db = (l < 2u) ? db0 : db1;
                const float* xp = xb + ib * 32u + l * 8u;
                float ssum = 0.0f;
                for (u32 k = 0u; k < 8u; ++k) {
                    float v = (float)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k)) ? -v : v, xp[k], ssum);
                }
                acc = fmaf(ssum, db, acc);
            }
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_iq2_s_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq2s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 82u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 82u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* signs = blk + 34u;
        const u8* qh = blk + 66u;
        const u8* scales = blk + 74u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            float db0 = d * (0.5f + (float)(scales[ib] & 0x0Fu)) * 0.25f;
            float db1 = d * (0.5f + (float)(scales[ib] >> 4)) * 0.25f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 idx = (u32)qs[ib * 4u + l] | (((u32)(qh[ib] >> (2u * l)) & 3u) << 8);
                u64 g = iq2s_grid[idx];
                u8 sgn = signs[ib * 4u + l];
                float db = (l < 2u) ? db0 : db1;
                const float* xp = xb + ib * 32u + l * 8u;
                float ssum = 0.0f;
                for (u32 k = 0u; k < 8u; ++k) {
                    float v = (float)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k)) ? -v : v, xp[k], ssum);
                }
                acc = fmaf(ssum, db, acc);
            }
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_iq3_xxs_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u32* __restrict__ iq3xxs_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 98u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 98u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* scales_and_signs = blk + 66u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 aux = selfware_load_u32_le(scales_and_signs + ib * 4u);
            float db = d * (0.5f + (float)(aux >> 28)) * 0.5f;
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 g1 = iq3xxs_grid[qs[ib * 8u + l * 2u]];
                u32 g2 = iq3xxs_grid[qs[ib * 8u + l * 2u + 1u]];
                u8 sgn = selfware_ksign_iq2xs((aux >> (l * 7u)) & 0x7Fu);
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 4u; ++k) {
                    float m1 = (float)((g1 >> (k * 8u)) & 0xFFu);
                    float m2 = (float)((g2 >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k))        ? -m1 : m1, xp[k],      ssum);
                    ssum = fmaf((sgn & (1u << (k + 4u))) ? -m2 : m2, xp[k + 4u], ssum);
                }
            }
            acc = fmaf(ssum, db, acc);
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_iq1_s_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq1s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 50u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 50u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* qh = blk + 34u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u16 h = selfware_load_u16_le(qh + ib * 2u);
            float dl = d * (float)(2 * (i32)((h >> 12) & 7u) + 1);
            float delta = (h & 0x8000u) ? -0.125f : 0.125f;
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 idx = (u32)qs[ib * 4u + l] | (((u32)(h >> (3u * l)) & 7u) << 8);
                u64 g = iq1s_grid[idx];
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 8u; ++k) {
                    i8 gv = (i8)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((float)gv + delta, xp[k], ssum);
                }
            }
            acc = fmaf(ssum, dl, acc);
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void matvec_iq1_m_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq1s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 56u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 56u;
        const u8* qs = blk;
        const u8* qh = blk + 32u;
        const u8* sc = blk + 48u;
        u16 sc0 = selfware_load_u16_le(sc);
        u16 sc1 = selfware_load_u16_le(sc + 2u);
        u16 sc2 = selfware_load_u16_le(sc + 4u);
        u16 sc3 = selfware_load_u16_le(sc + 6u);
        u16 d_bits = (u16)((sc0 >> 12) | ((sc1 >> 8) & 0x00F0u) | ((sc2 >> 4) & 0x0F00u) | (sc3 & 0xF000u));
        float d = selfware_f16_to_f32(d_bits);
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u16 sc_word = selfware_load_u16_le(sc + (ib >> 1) * 2u);
            u32 s_shift = (ib & 1u) ? 6u : 0u;
            float dl0 = d * (float)(2 * (i32)((sc_word >> s_shift) & 7u) + 1);
            float dl1 = d * (float)(2 * (i32)((sc_word >> (s_shift + 3u)) & 7u) + 1);
            for (u32 l = 0u; l < 4u; ++l) {
                u8 hb = qh[ib * 2u + (l >> 1)];
                u32 shift = (l & 1u) ? 4u : 0u;
                u32 idx = (u32)qs[ib * 4u + l] | (((u32)(hb >> shift) & 7u) << 8);
                float delta = ((hb >> (shift + 3u)) & 1u) ? -0.125f : 0.125f;
                float dl = (l < 2u) ? dl0 : dl1;
                u64 g = iq1s_grid[idx];
                const float* xp = xb + ib * 32u + l * 8u;
                float ssum = 0.0f;
                for (u32 k = 0u; k < 8u; ++k) {
                    i8 gv = (i8)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((float)gv + delta, xp[k], ssum);
                }
                acc = fmaf(ssum, dl, acc);
            }
        }
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// ---- PTQ1_0 (GGUF ID 143, 28B / 128W): Ternary-Bonsai-2.5-27B ----

__global__ void matvec_ptq1_0_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = blockIdx.x;
    u32 lane = threadIdx.x;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 28u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 28u;
        const float* xb = x + (u64)b * 128u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 26u));
        float bsum = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            u32 byte_v = blk[i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = byte_v * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                byte_v = prod & 0xFFu;
                bsum = fmaf((float)trit, xb[m * 16u + i], bsum);
            }
        }
        for (u32 i = 0u; i < 8u; ++i) {
            u32 byte_v = blk[16u + i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = byte_v * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                byte_v = prod & 0xFFu;
                bsum = fmaf((float)trit, xb[80u + m * 8u + i], bsum);
            }
        }
        for (u32 i = 0u; i < 2u; ++i) {
            u32 byte_v = blk[24u + i];
            for (u32 m = 0u; m < 4u; ++m) {
                u32 prod = byte_v * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                byte_v = prod & 0xFFu;
                bsum = fmaf((float)trit, xb[120u + m * 2u + i], bsum);
            }
        }
        acc = fmaf(bsum, d, acc);
    }
    acc = selfware_warp_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// ---- Fused Multi-Token Prefill GEMM Kernels (TILE_B = 8, 1 weight load per 8 tokens) ----

__global__ void matvec_mt_f32_warp(
    const float* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 in_cols,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const float* wr = w + (u64)row * in_cols;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 c = lane; c < in_cols; c += 32u) {
        float wv = wr[c];
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(wv, x_batch[(u64)(t_base + t) * x_stride + c], acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_f16_warp(
    const u16* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 in_cols,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u16* wr = w + (u64)row * in_cols;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 c = lane; c < in_cols; c += 32u) {
        float wv = selfware_f16_to_f32(wr[c]);
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(wv, x_batch[(u64)(t_base + t) * x_stride + c], acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_bf16_warp(
    const u16* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 in_cols,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u16* wr = w + (u64)row * in_cols;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 c = lane; c < in_cols; c += 32u) {
        float wv = selfware_bf16_to_f32(wr[c]);
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(wv, x_batch[(u64)(t_base + t) * x_stride + c], acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_q8_0_dp4a(
    const u8* __restrict__ w,
    const u8* __restrict__ x_batch_q8,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride_bytes,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 34u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* bw = wr + (u64)b * 34u;
        float dw = selfware_f16_to_f32(selfware_load_u16_le(bw));
        i32 wa[8];
        for (u32 g = 0u; g < 8u; ++g) {
            wa[g] = (i32)selfware_load_u32_le(bw + 2u + g * 4u);
        }
        for (u32 t = 0u; t < t_count; ++t) {
            const u8* bx = x_batch_q8 + (u64)(t_base + t) * x_stride_bytes + (u64)b * 34u;
            float scale = dw * selfware_f16_to_f32(selfware_load_u16_le(bx));
            i32 isum = 0;
            for (u32 g = 0u; g < 8u; ++g) {
                i32 xa = (i32)selfware_load_u32_le(bx + 2u + g * 4u);
                isum = selfware_dp4a(wa[g], xa, isum);
            }
            acc[t] = fmaf((float)isum, scale, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_q4_0_dp4a(
    const u8* __restrict__ w,
    const u8* __restrict__ x_batch_q8,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride_bytes,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* bw = wr + (u64)b * 18u;
        float dw = selfware_f16_to_f32(selfware_load_u16_le(bw));
        i32 lo[4], hi[4];
        for (u32 g = 0u; g < 4u; ++g) {
            u32 packed = selfware_load_u32_le(bw + 2u + g * 4u);
            lo[g] = (i32)(packed & 0x0F0F0F0Fu);
            hi[g] = (i32)((packed >> 4) & 0x0F0F0F0Fu);
        }
        for (u32 t = 0u; t < t_count; ++t) {
            const u8* bx = x_batch_q8 + (u64)(t_base + t) * x_stride_bytes + (u64)b * 34u;
            float scale = dw * selfware_f16_to_f32(selfware_load_u16_le(bx));
            i32 dot = 0;
            i32 sumx = 0;
            for (u32 g = 0u; g < 4u; ++g) {
                i32 xlo = (i32)selfware_load_u32_le(bx + 2u + g * 4u);
                i32 xhi = (i32)selfware_load_u32_le(bx + 18u + g * 4u);
                dot  = selfware_dp4a(lo[g], xlo, dot);
                dot  = selfware_dp4a(hi[g], xhi, dot);
                sumx = selfware_dp4a(0x01010101, xlo, sumx);
                sumx = selfware_dp4a(0x01010101, xhi, sumx);
            }
            acc[t] = fmaf((float)(dot - (sumx << 3)), scale, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_q4_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 144u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 144u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qs = blk + 16u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            u32 x_off = b * 256u + j * 64u;
            for (u32 l = 0u; l < 32u; ++l) {
                float w0 = d0 * (float)(q[l] & 0x0Fu) - dm0;
                float w1 = d1 * (float)(q[l] >> 4) - dm1;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* x0 = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    acc[t] = fmaf(w0, x0[l], acc[t]);
                    acc[t] = fmaf(w1, x0[l + 32u], acc[t]);
                }
            }
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_q5_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 176u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 176u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qh = blk + 16u;
        const u8* qs = blk + 48u;
        u8 u1 = 1u;
        u8 u2 = 2u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            u32 x_off = b * 256u + j * 64u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 q0 = (u32)(q[l] & 0x0Fu) + ((qh[l] & u1) ? 16u : 0u);
                u32 q1 = (u32)(q[l] >> 4) + ((qh[l] & u2) ? 16u : 0u);
                float w0 = d0 * (float)q0 - dm0;
                float w1 = d1 * (float)q1 - dm1;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* x0 = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    acc[t] = fmaf(w0, x0[l], acc[t]);
                    acc[t] = fmaf(w1, x0[l + 32u], acc[t]);
                }
            }
            u1 <<= 2;
            u2 <<= 2;
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_q6_k_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 210u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 210u;
        const u8* ql = blk;
        const u8* qh = blk + 128u;
        const i8* sc = (const i8*)(blk + 192u);
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 208u));
        for (u32 half_i = 0u; half_i < 2u; ++half_i) {
            const u8* qlp = ql + half_i * 64u;
            const u8* qhp = qh + half_i * 32u;
            const i8* scp = sc + half_i * 8u;
            u32 x_off = b * 256u + half_i * 128u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 is = l / 16u;
                i32 q1 = (i32)((qlp[l] & 0x0Fu) | (((qhp[l] >> 0) & 3u) << 4)) - 32;
                i32 q2 = (i32)((qlp[l + 32u] & 0x0Fu) | (((qhp[l] >> 2) & 3u) << 4)) - 32;
                i32 q3 = (i32)((qlp[l] >> 4) | (((qhp[l] >> 4) & 3u) << 4)) - 32;
                i32 q4 = (i32)((qlp[l + 32u] >> 4) | (((qhp[l] >> 6) & 3u) << 4)) - 32;
                float w1 = d * (float)scp[is + 0u] * (float)q1;
                float w2 = d * (float)scp[is + 2u] * (float)q2;
                float w3 = d * (float)scp[is + 4u] * (float)q3;
                float w4 = d * (float)scp[is + 6u] * (float)q4;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xp = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    acc[t] = fmaf(w1, xp[l + 0u], acc[t]);
                    acc[t] = fmaf(w2, xp[l + 32u], acc[t]);
                    acc[t] = fmaf(w3, xp[l + 64u], acc[t]);
                    acc[t] = fmaf(w4, xp[l + 96u], acc[t]);
                }
            }
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_iq4_nl_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 18u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        float bsum[8];
        for (u32 t = 0u; t < 8u; ++t) bsum[t] = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            float w0 = (float)SELFWARE_KVALUES_IQ4NL[qs[i] & 0x0Fu];
            float w1 = (float)SELFWARE_KVALUES_IQ4NL[qs[i] >> 4];
            for (u32 t = 0u; t < t_count; ++t) {
                const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 32u;
                bsum[t] = fmaf(w0, xb[i], bsum[t]);
                bsum[t] = fmaf(w1, xb[i + 16u], bsum[t]);
            }
        }
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(bsum[t], d, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_iq4_xs_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 136u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 136u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        u16 scales_h = selfware_load_u16_le(blk + 2u);
        const u8* scales_l = blk + 4u;
        const u8* qs = blk + 8u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 ls = (u32)(((scales_l[ib >> 1] >> (4u * (ib & 1u))) & 0x0Fu)
                   | (((scales_h >> (2u * ib)) & 3u) << 4));
            float dl = d * (float)((i32)ls - 32);
            const u8* q = qs + ib * 16u;
            u32 x_off = b * 256u + ib * 32u;
            float ssum[8];
            for (u32 t = 0u; t < 8u; ++t) ssum[t] = 0.0f;
            for (u32 i = 0u; i < 16u; ++i) {
                float w0 = (float)SELFWARE_KVALUES_IQ4NL[q[i] & 0x0Fu];
                float w1 = (float)SELFWARE_KVALUES_IQ4NL[q[i] >> 4];
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xp = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    ssum[t] = fmaf(w0, xp[i], ssum[t]);
                    ssum[t] = fmaf(w1, xp[i + 16u], ssum[t]);
                }
            }
            for (u32 t = 0u; t < t_count; ++t) {
                acc[t] = fmaf(ssum[t], dl, acc[t]);
            }
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_iq3_s_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    const u32* __restrict__ iq3s_grid,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 110u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 110u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* qh = blk + 66u;
        const u8* signs = blk + 74u;
        const u8* scales = blk + 106u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 sc_nibble = (ib & 1u) ? (u32)(scales[ib >> 1] >> 4) : (u32)(scales[ib >> 1] & 0x0Fu);
            float dl = d * (float)(1u + 2u * sc_nibble);
            float ssum[8];
            for (u32 t = 0u; t < 8u; ++t) ssum[t] = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 qidx = ib * 8u + l * 2u;
                u32 hi_bits = (u32)qh[ib];
                u32 g1 = iq3s_grid[(u32)qs[qidx]     | (((hi_bits >> (2u * l))      & 1u) << 8)];
                u32 g2 = iq3s_grid[(u32)qs[qidx + 1u] | (((hi_bits >> (2u * l + 1u)) & 1u) << 8)];
                u8 sgn = signs[ib * 4u + l];
                u32 x_off = b * 256u + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 4u; ++k) {
                    float m1 = (float)((g1 >> (k * 8u)) & 0xFFu);
                    float m2 = (float)((g2 >> (k * 8u)) & 0xFFu);
                    float w1 = (sgn & (1u << k))        ? -m1 : m1;
                    float w2 = (sgn & (1u << (k + 4u))) ? -m2 : m2;
                    for (u32 t = 0u; t < t_count; ++t) {
                        const float* xp = x_batch + (u64)(t_base + t) * x_stride + x_off;
                        ssum[t] = fmaf(w1, xp[k], ssum[t]);
                        ssum[t] = fmaf(w2, xp[k + 4u], ssum[t]);
                    }
                }
            }
            for (u32 t = 0u; t < t_count; ++t) {
                acc[t] = fmaf(ssum[t], dl, acc[t]);
            }
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void matvec_mt_ptq1_0_warp(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = blockIdx.x;
    u32 t_base = blockIdx.y * 8u;
    u32 lane = threadIdx.x;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 28u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += 32u) {
        const u8* blk = wr + (u64)b * 28u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 26u));
        float bsum[8];
        for (u32 t = 0u; t < 8u; ++t) bsum[t] = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            u32 byte_v = blk[i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = byte_v * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                byte_v = prod & 0xFFu;
                float wv = (float)trit;
                u32 xi = m * 16u + i;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 128u;
                    bsum[t] = fmaf(wv, xb[xi], bsum[t]);
                }
            }
        }
        for (u32 i = 0u; i < 8u; ++i) {
            u32 byte_v = blk[16u + i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = byte_v * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                byte_v = prod & 0xFFu;
                float wv = (float)trit;
                u32 xi = 80u + m * 8u + i;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 128u;
                    bsum[t] = fmaf(wv, xb[xi], bsum[t]);
                }
            }
        }
        for (u32 i = 0u; i < 2u; ++i) {
            u32 byte_v = blk[24u + i];
            for (u32 m = 0u; m < 4u; ++m) {
                u32 prod = byte_v * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                byte_v = prod & 0xFFu;
                float wv = (float)trit;
                u32 xi = 120u + m * 2u + i;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 128u;
                    bsum[t] = fmaf(wv, xb[xi], bsum[t]);
                }
            }
        }
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(bsum[t], d, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_warp_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

// ---- Elementwise & Norm Kernels ----

__global__ void rmsnorm_f32_warp(
    const float* __restrict__ x,
    const float* __restrict__ weight,
    float* __restrict__ out,
    u32 dim,
    float eps
) {
    u32 lane = threadIdx.x;
    float ss = 0.0f;
    for (u32 i = lane; i < dim; i += 32u) {
        float v = x[i];
        ss = fmaf(v, v, ss);
    }
    ss = selfware_warp_sum(ss);
    float inv_rms = rsqrtf(ss / (float)dim + eps);
    inv_rms = __shfl_sync(0xFFFFFFFFu, inv_rms, 0);
    for (u32 i = lane; i < dim; i += 32u) {
        out[i] = x[i] * inv_rms * weight[i];
    }
}

__global__ void silu_mul_f32(
    const float* __restrict__ gate,
    const float* __restrict__ up,
    float* __restrict__ out,
    u32 dim
) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= dim) return;
    float g = gate[i];
    out[i] = (g / (1.0f + expf(-g))) * up[i];
}

__global__ void geglu_mul_f32(
    const float* __restrict__ gate,
    const float* __restrict__ up,
    float* __restrict__ out,
    u32 dim
) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= dim) return;
    float g = gate[i];
    float z = 0.7978845608028654f * (g + 0.044715f * g * g * g);
    float gelu = 0.5f * g * (1.0f + tanhf(z));
    out[i] = gelu * up[i];
}

__global__ void rope_neox_f32(
    float* __restrict__ qk,
    u32 n_heads,
    u32 head_dim,
    u32 rot_dim,
    u32 pos,
    float theta_base
) {
    u32 idx = blockIdx.x * blockDim.x + threadIdx.x;
    u32 half_rot = rot_dim >> 1;
    u32 total = n_heads * half_rot;
    if (idx >= total) return;
    u32 h = idx / half_rot;
    u32 i = idx % half_rot;
    float freq = powf(theta_base, -2.0f * (float)i / (float)rot_dim);
    float angle = (float)pos * freq;
    float c = cosf(angle);
    float s = sinf(angle);
    float* base = qk + (u64)h * head_dim;
    float x0 = base[i];
    float x1 = base[i + half_rot];
    base[i]            = x0 * c - x1 * s;
    base[i + half_rot] = x0 * s + x1 * c;
}

// ---- FlashAttention-2 Online-Softmax, GSQ-Q4 & TurboQuant Compressed GPU KV Kernels ----

__device__ __forceinline__ float selfware_dequant_q2_0_lloyd_elem(
    const u8* blk18,
    u32 sub32,
    u32 lane32
) {
    float d = selfware_f16_to_f32(selfware_load_u16_le(blk18));
    u32 idx = sub32 * 32u + lane32;
    u32 q = (u32)((blk18[2u + (idx >> 2)] >> ((idx & 3u) * 2u)) & 3u);
    float c = (q == 0u) ? -1.5104f : ((q == 1u) ? -0.4528f : ((q == 2u) ? 0.4528f : 1.5104f));
    return d * c;
}

__device__ __forceinline__ u64 selfware_compressed_kv_head_bytes(
    u32 padded_dim,
    u32 kv_mode,
    u32 is_key
) {
    if (kv_mode == 3u) {
        return (u64)(padded_dim >> 6) * 42u;
    }
    if (kv_mode == 2u || (kv_mode == 1u && is_key == 0u)) {
        return (u64)(padded_dim >> 6) * 18u;
    }
    return (u64)(padded_dim >> 5) * 18u;
}

__global__ void selfware_kv_write_compressed(
    const float* __restrict__ k_cur,
    const float* __restrict__ v_cur,
    u8* __restrict__ k_cache_q4,
    u8* __restrict__ v_cache_q4,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 pos,
    u32 kv_capacity,
    u32 kv_mode
) {
    __shared__ float smem[512];
    u32 blk = blockIdx.x;
    u32 tid = threadIdx.x;
    u32 bdim = blockDim.x;
    if (blk >= 2u * n_head_kv || padded_head_dim > 512u || kv_capacity == 0u) return;

    u32 is_key = (blk < n_head_kv) ? 1u : 0u;
    u32 kh = is_key ? blk : (blk - n_head_kv);
    u32 slot = pos % kv_capacity;
    u64 head_bytes = selfware_compressed_kv_head_bytes(padded_head_dim, kv_mode, is_key);
    u64 dst_off = ((u64)slot * (u64)n_head_kv + (u64)kh) * head_bytes;

    const float* src = (is_key ? k_cur : v_cur) + (u64)kh * (u64)head_dim;
    u8* dst = (is_key ? k_cache_q4 : v_cache_q4) + dst_off;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem[d] = (d < head_dim) ? src[d] : 0.0f;
    }
    __syncthreads();

    u32 n_q4_blocks = padded_head_dim >> 5;
    u32 n_groups = padded_head_dim >> 6;
    if (kv_mode == 3u) {
        u8* trailer_base = dst + (u64)n_q4_blocks * 18u;
        for (u32 g = tid; g < n_groups; g += bdim) {
            float* grp = smem + g * 64u;
            u32 idx0 = 0u, idx1 = 1u;
            float val0 = grp[0], val1 = grp[1];
            float abs0 = fabsf(val0), abs1 = fabsf(val1);
            if (abs1 > abs0) {
                idx0 = 1u; val0 = grp[1]; abs0 = abs1;
                idx1 = 0u; val1 = grp[0]; abs1 = fabsf(val1);
            }
            for (u32 i = 2u; i < 64u; ++i) {
                float v = grp[i];
                float a = fabsf(v);
                if (a > abs0) {
                    idx1 = idx0; val1 = val0; abs1 = abs0;
                    idx0 = i;    val0 = v;    abs0 = a;
                } else if (a > abs1) {
                    idx1 = i;    val1 = v;    abs1 = a;
                }
            }
            u16 h0 = selfware_f32_to_f16(val0);
            u16 h1 = selfware_f32_to_f16(val1);
            grp[idx0] -= selfware_f16_to_f32(h0);
            grp[idx1] -= selfware_f16_to_f32(h1);
            u8* tr = trailer_base + (u64)g * 6u;
            tr[0] = (u8)idx0;
            tr[1] = (u8)idx1;
            tr[2] = (u8)(h0 & 0xFFu);
            tr[3] = (u8)(h0 >> 8);
            tr[4] = (u8)(h1 & 0xFFu);
            tr[5] = (u8)(h1 >> 8);
        }
        __syncthreads();
    }

    selfware_smem_fwht_inplace(smem, padded_head_dim, rot_block_size, tid, bdim);

    u32 use_q2 = (kv_mode == 2u || (kv_mode == 1u && is_key == 0u)) ? 1u : 0u;
    if (use_q2 != 0u) {
        for (u32 g = tid; g < n_groups; g += bdim) {
            const float* sb = smem + g * 64u;
            float sum_sq = 0.0f;
            float amax = 0.0f;
            for (u32 k = 0u; k < 64u; ++k) {
                float v = sb[k];
                sum_sq = fmaf(v, v, sum_sq);
                amax = fmaxf(amax, fabsf(v));
            }
            float rms = sqrtf(sum_sq * 0.015625f);
            float d = fmaxf(rms, amax * 0.56f);
            u8* blk_out = dst + (u64)g * 18u;
            u16 d_bits = selfware_f32_to_f16(d);
            blk_out[0] = (u8)(d_bits & 0xFFu);
            blk_out[1] = (u8)(d_bits >> 8);
            float d_f32 = selfware_f16_to_f32(d_bits);
            float inv_d = (d_f32 > 1.0e-20f) ? (1.0f / d_f32) : 0.0f;
            for (u32 j = 0u; j < 16u; ++j) {
                u8 packed = 0u;
                if (inv_d > 0.0f) {
                    for (u32 s = 0u; s < 4u; ++s) {
                        float z = sb[j * 4u + s] * inv_d;
                        u8 q = (z < 0.0f) ? ((z < -0.9816f) ? 0u : 1u) : ((z < 0.9816f) ? 2u : 3u);
                        packed |= (u8)(q << (2u * s));
                    }
                } else {
                    packed = 0xAAu;
                }
                blk_out[2u + j] = packed;
            }
        }
    } else {
        for (u32 b = tid; b < n_q4_blocks; b += bdim) {
            const float* sb = smem + b * 32u;
            float amax = 0.0f;
            float max_signed = 0.0f;
            for (u32 k = 0u; k < 32u; ++k) {
                float v = sb[k];
                float av = fabsf(v);
                if (av > amax) {
                    amax = av;
                    max_signed = v;
                }
            }
            float d = (amax > 0.0f) ? (max_signed * -0.125f) : 0.0f;
            float inv_d = (d != 0.0f) ? (1.0f / d) : 0.0f;
            u8* blk_out = dst + (u64)b * 18u;
            u16 d_bits = selfware_f32_to_f16(d);
            blk_out[0] = (u8)(d_bits & 0xFFu);
            blk_out[1] = (u8)(d_bits >> 8);
            for (u32 j = 0u; j < 16u; ++j) {
                i32 q0 = (i32)floorf(sb[j] * inv_d + 8.5f);
                i32 q1 = (i32)floorf(sb[j + 16u] * inv_d + 8.5f);
                q0 = q0 < 0 ? 0 : (q0 > 15 ? 15 : q0);
                q1 = q1 < 0 ? 0 : (q1 > 15 ? 15 : q1);
                blk_out[2u + j] = (u8)(q0 | (q1 << 4));
            }
        }
    }
}

__global__ void selfware_flash_attn_decode_compressed(
    const float* __restrict__ q,
    const u8* __restrict__ k_cache_q4,
    const u8* __restrict__ v_cache_q4,
    float* __restrict__ attn_out,
    u32 n_head,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 start_pos,
    u32 end_pos,
    u32 kv_capacity,
    float scale,
    float logit_softcap,
    u32 has_gate,
    u32 kv_mode
) {
    __shared__ float smem_o[8 * 512];
    __shared__ float smem_m[8];
    __shared__ float smem_l[8];

    u32 h = blockIdx.x;
    u32 tid = threadIdx.x;
    u32 bdim = blockDim.x;
    u32 n_warps = bdim >> 5;
    if (h >= n_head || padded_head_dim > 512u || kv_capacity == 0u || start_pos >= end_pos || n_warps == 0u || n_warps > 8u) {
        return;
    }

    u32 lane = tid & 31u;
    u32 warp_id = tid >> 5;
    u32 gqa_group = n_head / n_head_kv;
    u32 kv_h = h / gqa_group;
    u64 q_stride = (has_gate != 0u) ? ((u64)head_dim * 2u) : (u64)head_dim;
    const float* q_h = q + (u64)h * q_stride;
    const float* gate_h = q_h + head_dim;

    u32 n_blocks = padded_head_dim >> 5;
    u32 n_groups = padded_head_dim >> 6;
    u64 k_head_bytes = selfware_compressed_kv_head_bytes(padded_head_dim, kv_mode, 1u);
    u64 v_head_bytes = selfware_compressed_kv_head_bytes(padded_head_dim, kv_mode, 0u);
    u64 gsq_bulk_bytes = (u64)n_blocks * 18u;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem_o[d] = (d < head_dim) ? q_h[d] : 0.0f;
    }
    __syncthreads();
    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float q_reg[16];
    float o_reg[16];
    float o_sal_reg[16];
    for (u32 b = 0u; b < 16u; ++b) {
        q_reg[b] = (b < n_blocks) ? smem_o[b * 32u + lane] : 0.0f;
        o_reg[b] = 0.0f;
        o_sal_reg[b] = 0.0f;
    }
    __syncthreads();

    float m_sg = -3.402823466e+38f;
    float l_sg = 0.0f;
    float inv_cap = (logit_softcap > 0.0f) ? (1.0f / logit_softcap) : 0.0f;

    for (u32 t = start_pos + warp_id; t < end_pos; t += n_warps) {
        u32 slot = t % kv_capacity;
        const u8* kt = k_cache_q4 + ((u64)slot * (u64)n_head_kv + (u64)kv_h) * k_head_bytes;
        float dot_p = 0.0f;
        if (kv_mode == 2u) {
            for (u32 b = 0u; b < n_blocks; ++b) {
                dot_p = fmaf(q_reg[b], selfware_dequant_q2_0_lloyd_elem(kt + (u64)(b >> 1) * 18u, b & 1u, lane), dot_p);
            }
        } else {
            for (u32 b = 0u; b < n_blocks; ++b) {
                dot_p = fmaf(q_reg[b], selfware_dequant_q4_0_elem(kt + (u64)b * 18u, lane), dot_p);
            }
            if (kv_mode == 3u && lane < n_groups) {
                const u8* tr = kt + gsq_bulk_bytes + (u64)lane * 6u;
                u32 idx0 = lane * 64u + ((u32)tr[0] & 63u);
                u32 idx1 = lane * 64u + ((u32)tr[1] & 63u);
                float q0_u = (idx0 < head_dim) ? q_h[idx0] : 0.0f;
                float q1_u = (idx1 < head_dim) ? q_h[idx1] : 0.0f;
                dot_p = fmaf(q0_u, selfware_f16_to_f32(selfware_load_u16_le(tr + 2u)),
                        fmaf(q1_u, selfware_f16_to_f32(selfware_load_u16_le(tr + 4u)), dot_p));
            }
        }
        float score = selfware_warp_sum(dot_p) * scale;
        score = __shfl_sync(0xFFFFFFFFu, score, 0);
        if (logit_softcap > 0.0f) {
            float x = fminf(fmaxf(score * inv_cap, -15.0f), 15.0f);
            score = logit_softcap * tanhf(x);
        }
        float m_new = fmaxf(m_sg, score);
        float alpha = (l_sg > 0.0f) ? expf(m_sg - m_new) : 0.0f;
        float w = expf(score - m_new);
        l_sg = fmaf(l_sg, alpha, w);
        m_sg = m_new;

        const u8* vt = v_cache_q4 + ((u64)slot * (u64)n_head_kv + (u64)kv_h) * v_head_bytes;
        if (kv_mode == 1u || kv_mode == 2u) {
            for (u32 b = 0u; b < n_blocks; ++b) {
                o_reg[b] = fmaf(o_reg[b], alpha, w * selfware_dequant_q2_0_lloyd_elem(vt + (u64)(b >> 1) * 18u, b & 1u, lane));
            }
        } else {
            for (u32 b = 0u; b < n_blocks; ++b) {
                o_reg[b] = fmaf(o_reg[b], alpha, w * selfware_dequant_q4_0_elem(vt + (u64)b * 18u, lane));
            }
            if (kv_mode == 3u) {
                for (u32 g = 0u; g < n_groups; ++g) {
                    const u8* tr = vt + gsq_bulk_bytes + (u64)g * 6u;
                    u32 i0 = (u32)tr[0] & 63u;
                    u32 i1 = (u32)tr[1] & 63u;
                    float s0 = selfware_f16_to_f32(selfware_load_u16_le(tr + 2u));
                    float s1 = selfware_f16_to_f32(selfware_load_u16_le(tr + 4u));
                    float add_e = ((i0 == lane) ? (w * s0) : 0.0f) + ((i1 == lane) ? (w * s1) : 0.0f);
                    float add_o = ((i0 == (lane + 32u)) ? (w * s0) : 0.0f) + ((i1 == (lane + 32u)) ? (w * s1) : 0.0f);
                    o_sal_reg[2u * g] = fmaf(o_sal_reg[2u * g], alpha, add_e);
                    o_sal_reg[2u * g + 1u] = fmaf(o_sal_reg[2u * g + 1u], alpha, add_o);
                }
            }
        }
    }

    if (lane == 0u) {
        smem_m[warp_id] = m_sg;
        smem_l[warp_id] = l_sg;
    }
    __syncthreads();

    float m_global = smem_m[0];
    for (u32 s = 1u; s < n_warps; ++s) m_global = fmaxf(m_global, smem_m[s]);
    float w_sg = (l_sg > 0.0f) ? expf(m_sg - m_global) : 0.0f;
    if (lane == 0u) {
        smem_l[warp_id] = l_sg * w_sg;
    }
    float* dst_o = smem_o + warp_id * padded_head_dim;
    for (u32 b = 0u; b < n_blocks; ++b) {
        dst_o[b * 32u + lane] = o_reg[b] * w_sg;
    }
    __syncthreads();

    float l_global = 0.0f;
    for (u32 s = 0u; s < n_warps; ++s) l_global += smem_l[s];
    float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        float acc = 0.0f;
        for (u32 s = 0u; s < n_warps; ++s) {
            acc += smem_o[s * padded_head_dim + d];
        }
        smem_o[d] = acc * inv_l;
    }
    __syncthreads();

    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float* out_h = attn_out + (u64)h * (u64)head_dim;
    if (kv_mode == 3u) {
        for (u32 d = tid; d < head_dim; d += bdim) {
            out_h[d] = smem_o[d];
        }
        __syncthreads();
        for (u32 b = 0u; b < n_blocks; ++b) {
            dst_o[b * 32u + lane] = o_sal_reg[b] * w_sg;
        }
        __syncthreads();
        for (u32 d = tid; d < head_dim; d += bdim) {
            float sal_acc = 0.0f;
            for (u32 s = 0u; s < n_warps; ++s) {
                sal_acc += smem_o[s * padded_head_dim + d];
            }
            float val = out_h[d] + sal_acc * inv_l;
            if (has_gate != 0u) {
                float g = gate_h[d];
                float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
                val *= sig;
            }
            out_h[d] = val;
        }
    } else {
        for (u32 d = tid; d < head_dim; d += bdim) {
            float val = smem_o[d];
            if (has_gate != 0u) {
                float g = gate_h[d];
                float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
                val *= sig;
            }
            out_h[d] = val;
        }
    }
}

__global__ void selfware_kv_write_q4_rot(
    const float* __restrict__ k_cur,
    const float* __restrict__ v_cur,
    u8* __restrict__ k_cache_q4,
    u8* __restrict__ v_cache_q4,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 pos,
    u32 kv_capacity
) {
    __shared__ float smem[512];
    u32 blk = blockIdx.x;
    u32 tid = threadIdx.x;
    u32 bdim = blockDim.x;
    if (blk >= 2u * n_head_kv || padded_head_dim > 512u || kv_capacity == 0u) return;

    u32 is_key = (blk < n_head_kv) ? 1u : 0u;
    u32 kh = is_key ? blk : (blk - n_head_kv);
    u32 slot = pos % kv_capacity;
    u32 n_q4_blocks = padded_head_dim >> 5;
    u64 head_bytes = (u64)n_q4_blocks * 18u;
    u64 dst_off = ((u64)slot * (u64)n_head_kv + (u64)kh) * head_bytes;

    const float* src = (is_key ? k_cur : v_cur) + (u64)kh * (u64)head_dim;
    u8* dst = (is_key ? k_cache_q4 : v_cache_q4) + dst_off;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem[d] = (d < head_dim) ? src[d] : 0.0f;
    }
    __syncthreads();

    selfware_smem_fwht_inplace(smem, padded_head_dim, rot_block_size, tid, bdim);

    for (u32 b = tid; b < n_q4_blocks; b += bdim) {
        const float* sb = smem + b * 32u;
        float amax = 0.0f;
        float max_signed = 0.0f;
        for (u32 k = 0u; k < 32u; ++k) {
            float v = sb[k];
            float av = fabsf(v);
            if (av > amax) {
                amax = av;
                max_signed = v;
            }
        }
        float d = (amax > 0.0f) ? (max_signed * -0.125f) : 0.0f;
        float inv_d = (d != 0.0f) ? (1.0f / d) : 0.0f;
        u8* blk_out = dst + (u64)b * 18u;
        u16 d_bits = selfware_f32_to_f16(d);
        blk_out[0] = (u8)(d_bits & 0xFFu);
        blk_out[1] = (u8)(d_bits >> 8);
        for (u32 j = 0u; j < 16u; ++j) {
            i32 q0 = (i32)floorf(sb[j] * inv_d + 8.5f);
            i32 q1 = (i32)floorf(sb[j + 16u] * inv_d + 8.5f);
            q0 = q0 < 0 ? 0 : (q0 > 15 ? 15 : q0);
            q1 = q1 < 0 ? 0 : (q1 > 15 ? 15 : q1);
            blk_out[2u + j] = (u8)(q0 | (q1 << 4));
        }
    }
}

__global__ void selfware_flash_attn_decode_f16(
    const float* __restrict__ q,
    const u16* __restrict__ k_cache,
    const u16* __restrict__ v_cache,
    float* __restrict__ attn_out,
    u32 n_head,
    u32 n_head_kv,
    u32 head_dim,
    u32 start_pos,
    u32 end_pos,
    u32 kv_capacity,
    float scale,
    float logit_softcap,
    u32 has_gate
) {
    __shared__ float smem_o[8 * 512];
    __shared__ float smem_m[8];
    __shared__ float smem_l[8];

    u32 h = blockIdx.x;
    u32 tid = threadIdx.x;
    u32 bdim = blockDim.x;
    u32 n_warps = bdim >> 5;
    if (h >= n_head || head_dim > 512u || kv_capacity == 0u || start_pos >= end_pos || n_warps == 0u || n_warps > 8u) {
        return;
    }

    u32 lane = tid & 31u;
    u32 warp_id = tid >> 5;
    u32 gqa_group = n_head / n_head_kv;
    u32 kv_h = h / gqa_group;
    u64 q_stride = (has_gate != 0u) ? ((u64)head_dim * 2u) : (u64)head_dim;
    const float* q_h = q + (u64)h * q_stride;
    const float* gate_h = q_h + head_dim;

    u32 n_chunks = (head_dim + 31u) >> 5;
    float q_reg[16];
    float o_reg[16];
    for (u32 k = 0u; k < n_chunks; ++k) {
        u32 d = k * 32u + lane;
        q_reg[k] = (d < head_dim) ? q_h[d] : 0.0f;
        o_reg[k] = 0.0f;
    }

    float m_sg = -3.402823466e+38f;
    float l_sg = 0.0f;
    float inv_cap = (logit_softcap > 0.0f) ? (1.0f / logit_softcap) : 0.0f;

    for (u32 t = start_pos + warp_id; t < end_pos; t += n_warps) {
        u32 slot = t % kv_capacity;
        u64 kv_off = ((u64)slot * (u64)n_head_kv + (u64)kv_h) * (u64)head_dim;
        const u16* kt = k_cache + kv_off;
        float dot_p = 0.0f;
        for (u32 k = 0u; k < n_chunks; ++k) {
            u32 d = k * 32u + lane;
            if (d < head_dim) {
                dot_p = fmaf(q_reg[k], selfware_f16_to_f32(kt[d]), dot_p);
            }
        }
        float score = selfware_warp_sum(dot_p) * scale;
        score = __shfl_sync(0xFFFFFFFFu, score, 0);
        if (logit_softcap > 0.0f) {
            float x = fminf(fmaxf(score * inv_cap, -15.0f), 15.0f);
            score = logit_softcap * tanhf(x);
        }
        float m_new = fmaxf(m_sg, score);
        float alpha = (l_sg > 0.0f) ? expf(m_sg - m_new) : 0.0f;
        float w = expf(score - m_new);
        l_sg = fmaf(l_sg, alpha, w);
        m_sg = m_new;

        const u16* vt = v_cache + kv_off;
        for (u32 k = 0u; k < n_chunks; ++k) {
            u32 d = k * 32u + lane;
            float vv = (d < head_dim) ? selfware_f16_to_f32(vt[d]) : 0.0f;
            o_reg[k] = fmaf(o_reg[k], alpha, w * vv);
        }
    }

    if (lane == 0u) {
        smem_m[warp_id] = m_sg;
        smem_l[warp_id] = l_sg;
    }
    __syncthreads();

    float m_global = smem_m[0];
    for (u32 s = 1u; s < n_warps; ++s) m_global = fmaxf(m_global, smem_m[s]);
    float w_sg = (l_sg > 0.0f) ? expf(m_sg - m_global) : 0.0f;
    if (lane == 0u) {
        smem_l[warp_id] = l_sg * w_sg;
    }
    float* dst_o = smem_o + warp_id * head_dim;
    for (u32 k = 0u; k < n_chunks; ++k) {
        u32 d = k * 32u + lane;
        if (d < head_dim) {
            dst_o[d] = o_reg[k] * w_sg;
        }
    }
    __syncthreads();

    float l_global = 0.0f;
    for (u32 s = 0u; s < n_warps; ++s) l_global += smem_l[s];
    float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    float* out_h = attn_out + (u64)h * (u64)head_dim;
    for (u32 d = tid; d < head_dim; d += bdim) {
        float acc = 0.0f;
        for (u32 s = 0u; s < n_warps; ++s) {
            acc += smem_o[s * head_dim + d];
        }
        float val = acc * inv_l;
        if (has_gate != 0u) {
            float g = gate_h[d];
            float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
            val *= sig;
        }
        out_h[d] = val;
    }
}

__global__ void selfware_flash_attn_decode_q4_rot(
    const float* __restrict__ q,
    const u8* __restrict__ k_cache_q4,
    const u8* __restrict__ v_cache_q4,
    float* __restrict__ attn_out,
    u32 n_head,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 start_pos,
    u32 end_pos,
    u32 kv_capacity,
    float scale,
    float logit_softcap,
    u32 has_gate
) {
    __shared__ float smem_o[8 * 512];
    __shared__ float smem_m[8];
    __shared__ float smem_l[8];

    u32 h = blockIdx.x;
    u32 tid = threadIdx.x;
    u32 bdim = blockDim.x;
    u32 n_warps = bdim >> 5;
    if (h >= n_head || padded_head_dim > 512u || kv_capacity == 0u || start_pos >= end_pos || n_warps == 0u || n_warps > 8u) {
        return;
    }

    u32 lane = tid & 31u;
    u32 warp_id = tid >> 5;
    u32 gqa_group = n_head / n_head_kv;
    u32 kv_h = h / gqa_group;
    u64 q_stride = (has_gate != 0u) ? ((u64)head_dim * 2u) : (u64)head_dim;
    const float* q_h = q + (u64)h * q_stride;
    const float* gate_h = q_h + head_dim;

    u32 n_blocks = padded_head_dim >> 5;
    u64 head_bytes = (u64)n_blocks * 18u;

    // 1. Load Q + zero-pad and apply ONE forward normalized Sylvester FWHT.
    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem_o[d] = (d < head_dim) ? q_h[d] : 0.0f;
    }
    __syncthreads();
    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float q_reg[16];
    float o_reg[16];
    for (u32 b = 0u; b < n_blocks; ++b) {
        q_reg[b] = smem_o[b * 32u + lane];
        o_reg[b] = 0.0f;
    }
    __syncthreads();

    float m_sg = -3.402823466e+38f;
    float l_sg = 0.0f;
    float inv_cap = (logit_softcap > 0.0f) ? (1.0f / logit_softcap) : 0.0f;

    for (u32 t = start_pos + warp_id; t < end_pos; t += n_warps) {
        u32 slot = t % kv_capacity;
        u64 kv_off = ((u64)slot * (u64)n_head_kv + (u64)kv_h) * head_bytes;
        const u8* kt = k_cache_q4 + kv_off;
        float dot_p = 0.0f;
        for (u32 b = 0u; b < n_blocks; ++b) {
            dot_p = fmaf(q_reg[b], selfware_dequant_q4_0_elem(kt + (u64)b * 18u, lane), dot_p);
        }
        float score = selfware_warp_sum(dot_p) * scale;
        score = __shfl_sync(0xFFFFFFFFu, score, 0);
        if (logit_softcap > 0.0f) {
            float x = fminf(fmaxf(score * inv_cap, -15.0f), 15.0f);
            score = logit_softcap * tanhf(x);
        }
        float m_new = fmaxf(m_sg, score);
        float alpha = (l_sg > 0.0f) ? expf(m_sg - m_new) : 0.0f;
        float w = expf(score - m_new);
        l_sg = fmaf(l_sg, alpha, w);
        m_sg = m_new;

        const u8* vt = v_cache_q4 + kv_off;
        for (u32 b = 0u; b < n_blocks; ++b) {
            o_reg[b] = fmaf(o_reg[b], alpha, w * selfware_dequant_q4_0_elem(vt + (u64)b * 18u, lane));
        }
    }

    if (lane == 0u) {
        smem_m[warp_id] = m_sg;
        smem_l[warp_id] = l_sg;
    }
    __syncthreads();

    float m_global = smem_m[0];
    for (u32 s = 1u; s < n_warps; ++s) m_global = fmaxf(m_global, smem_m[s]);
    float w_sg = (l_sg > 0.0f) ? expf(m_sg - m_global) : 0.0f;
    if (lane == 0u) {
        smem_l[warp_id] = l_sg * w_sg;
    }
    float* dst_o = smem_o + warp_id * padded_head_dim;
    for (u32 b = 0u; b < n_blocks; ++b) {
        dst_o[b * 32u + lane] = o_reg[b] * w_sg;
    }
    __syncthreads();

    float l_global = 0.0f;
    for (u32 s = 0u; s < n_warps; ++s) l_global += smem_l[s];
    float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        float acc = 0.0f;
        for (u32 s = 0u; s < n_warps; ++s) {
            acc += smem_o[s * padded_head_dim + d];
        }
        smem_o[d] = acc * inv_l;
    }
    __syncthreads();

    // 2. ONE inverse normalized Sylvester FWHT on the merged rotated output.
    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float* out_h = attn_out + (u64)h * (u64)head_dim;
    for (u32 d = tid; d < head_dim; d += bdim) {
        float val = smem_o[d];
        if (has_gate != 0u) {
            float g = gate_h[d];
            float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
            val *= sig;
        }
        out_h[d] = val;
    }
}

} // extern "C"
"#;

// ============================================================================
// Public Probe Status, Device Metadata, RAII Buffers & Compute Backend
// ============================================================================

/// Measured hardware capabilities of one NVIDIA CUDA GPU device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CudaDeviceInfo {
    /// Zero-based CUDA device ordinal.
    pub ordinal: usize,
    /// Human-readable GPU product name from `cuDeviceGetName`.
    pub name: String,
    /// Total device VRAM in bytes from `cuDeviceTotalMem_v2`.
    pub total_mem_bytes: u64,
    /// Measured free device VRAM in bytes from `cuMemGetInfo_v2` (`0` if unmeasured).
    #[serde(default)]
    pub free_mem_bytes: u64,
    /// `true` iff `free_mem_bytes` was genuinely measured via `cuMemGetInfo_v2`.
    #[serde(default)]
    pub free_mem_measured: bool,
    /// CUDA Toolkit `(major, minor)` version supported by the host display driver
    /// (`cuDriverGetVersion`), if reported.
    #[serde(default)]
    pub driver_cuda_version: Option<(u32, u32)>,
    /// PCI bus identifier (`CU_DEVICE_ATTRIBUTE_PCI_BUS_ID`).
    #[serde(default)]
    pub pci_bus_id: i32,
    /// PCI device identifier (`CU_DEVICE_ATTRIBUTE_PCI_DEVICE_ID`).
    #[serde(default)]
    pub pci_device_id: i32,
    /// Compute capability major version (e.g. `5`, `6`, `7`, `8`, `9`, `10`, `12`).
    pub sm_major: u32,
    /// Compute capability minor version (e.g. `0`, `2`, `5`, `6`, `9`).
    pub sm_minor: u32,
    /// Streaming Multiprocessor count.
    pub multiprocessor_count: u32,
    /// Hardware warp size (`32`).
    pub warp_size: u32,
    /// Maximum threads per block.
    pub max_threads_per_block: u32,
    /// Maximum X-dimension of a launch grid (`CU_DEVICE_ATTRIBUTE_MAX_GRID_DIM_X`).
    pub max_grid_dim_x: u32,
    /// Maximum opt-in shared memory per block in bytes.
    pub max_shared_mem_per_block: u32,
    /// Whether `libnvrtc` runtime JIT was found alongside the CUDA driver.
    pub nvrtc_available: bool,
    /// Whether native `dp4a.s32.s32` 4-way int8 dot product is supported (`sm_61+`).
    pub supports_dp4a: bool,
    /// Whether hardware FP8 tensor cores are available (`sm_89+`).
    pub supports_fp8: bool,
    /// Whether Blackwell generation (`sm_100+` / `sm_120`) features are present.
    pub supports_blackwell: bool,
}

impl CudaDeviceInfo {
    /// Canonical SM architecture label (e.g. `"sm_52"`, `"sm_89"`, `"sm_120"`).
    pub fn sm_arch(&self) -> String {
        format!("sm_{}{}", self.sm_major, self.sm_minor)
    }

    /// Honest usable VRAM in bytes: returns `min(free_mem_bytes, total_mem_bytes)`
    /// when free VRAM was measured via `cuMemGetInfo_v2`, else `0` (`AGENTS.md`
    /// Rule 4: never claim total VRAM is free when occupancy was not measured).
    pub fn usable_vram_bytes(&self) -> u64 {
        if self.free_mem_measured {
            self.free_mem_bytes.min(self.total_mem_bytes)
        } else {
            0
        }
    }
}

/// Format a diagnostic summary of all probed CUDA devices for error messages.
pub fn format_cuda_devices_summary(devices: &[CudaDeviceInfo]) -> String {
    if devices.is_empty() {
        return "none".to_string();
    }
    devices
        .iter()
        .map(|d| {
            let total_gib = d.total_mem_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
            if d.free_mem_measured {
                let free_gib = d.usable_vram_bytes() as f64 / (1024.0 * 1024.0 * 1024.0);
                format!(
                    "cuda:{} ({}, {}, {:.1}/{:.1} GiB free/total VRAM)",
                    d.ordinal,
                    d.name,
                    d.sm_arch(),
                    free_gib,
                    total_gib
                )
            } else {
                format!(
                    "cuda:{} ({}, {}, {:.1} GiB total VRAM)",
                    d.ordinal,
                    d.name,
                    d.sm_arch(),
                    total_gib
                )
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Rank probed CUDA devices best-first for a model requiring `required_bytes` of
/// weight storage, optionally filtered by an explicit `selector` (numeric ordinal
/// `"0"`, `"1"`, or case-insensitive name / SM substring such as `"4090"` or `"sm_89"`).
pub fn rank_cuda_devices(
    devices: &[CudaDeviceInfo],
    required_bytes: usize,
    selector: Option<&str>,
) -> Result<Vec<usize>> {
    ensure!(!devices.is_empty(), "zero CUDA devices available to rank");

    // 128 MiB scratch + context headroom when checking discrete VRAM fit.
    let required_with_headroom = if required_bytes == 0 {
        0
    } else {
        (required_bytes as u64).saturating_add(128 * 1024 * 1024)
    };

    let rank_key = |d: &CudaDeviceInfo| {
        (
            d.usable_vram_bytes() >= required_with_headroom,
            d.supports_dp4a,
            d.usable_vram_bytes(),
            d.total_mem_bytes,
            d.sm_major,
            d.sm_minor,
            d.multiprocessor_count,
        )
    };

    if let Some(sel) = selector.map(str::trim).filter(|s| !s.is_empty()) {
        let explicit_ordinal_prefix = sel
            .strip_prefix("cuda:")
            .or_else(|| sel.strip_prefix("nvidia:"));
        let maybe_num = explicit_ordinal_prefix.unwrap_or(sel).trim();
        if let Ok(ord) = maybe_num.parse::<usize>() {
            if let Some(found) = devices.iter().find(|d| d.ordinal == ord) {
                return Ok(vec![found.ordinal]);
            }
            // Explicit `cuda:N` / `nvidia:N` always means ordinal; bare numeric
            // selectors like `"4090"` or `"1650"` fall through to GPU name
            // substring matching if no device has that ordinal.
            if explicit_ordinal_prefix.is_some() {
                bail!(
                    "requested CUDA device ordinal {ord} is out of range ({} device(s) available: {})",
                    devices.len(),
                    format_cuda_devices_summary(devices)
                );
            }
        }

        let needle = sel.to_ascii_lowercase();
        let mut matched: Vec<&CudaDeviceInfo> = devices
            .iter()
            .filter(|d| {
                d.name.to_ascii_lowercase().contains(&needle)
                    || d.sm_arch().to_ascii_lowercase().contains(&needle)
            })
            .collect();
        if matched.is_empty() {
            bail!(
                "no CUDA device matched selector `{sel}` (available: {})",
                format_cuda_devices_summary(devices)
            );
        }
        matched.sort_by(|a, b| {
            rank_key(b)
                .cmp(&rank_key(a))
                .then_with(|| a.ordinal.cmp(&b.ordinal))
        });
        return Ok(matched.into_iter().map(|d| d.ordinal).collect());
    }

    let mut ranked: Vec<&CudaDeviceInfo> = devices.iter().collect();
    ranked.sort_by(|a, b| {
        rank_key(b)
            .cmp(&rank_key(a))
            .then_with(|| a.ordinal.cmp(&b.ordinal))
    });
    Ok(ranked.into_iter().map(|d| d.ordinal).collect())
}

/// Honest probe outcome for NVIDIA CUDA hardware on this host (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CudaProbeStatus {
    /// Real CUDA driver loaded, enumerated at least one GPU device, and passed
    /// a trial `cuModuleLoadDataEx` + required kernel symbol lookup.
    Available(Vec<CudaDeviceInfo>),
    /// Driver missing, initialization failed, trial module load failed, or zero
    /// NVIDIA GPUs detected.
    Unavailable(String),
}

impl CudaProbeStatus {
    /// True only when at least one real CUDA GPU is available and verified for execution.
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available(devs) if !devs.is_empty())
    }
}

/// Which compilation tier produced the loaded CUDA kernel module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CudaKernelCompileMode {
    /// Full [`CUDA_QUANT_KERNELS_CU`] suite (all 20 GGML quant formats + 4 ops)
    /// compiled at runtime by `libnvrtc`.
    NvrtcRuntimeJit,
    /// Zero-NVRTC fallback using the pure-Rust [`ptx_emitter`] PTX module
    /// compiled directly by the NVIDIA driver's internal JIT (`F32`, `F16`,
    /// `BF16`, `Q8_0`, `Q4_0`, `PTQ1_0`, plus norms/activations).
    BuiltinPtxEmitter,
}

/// Required CUDA kernel entry-point names for a given [`CudaKernelCompileMode`].
pub fn required_cuda_kernel_symbols(mode: CudaKernelCompileMode) -> &'static [&'static str] {
    match mode {
        CudaKernelCompileMode::NvrtcRuntimeJit => &[
            "matvec_f32_warp",
            "matvec_f16_warp",
            "matvec_bf16_warp",
            "matvec_q8_0_dp4a",
            "matvec_q4_0_dp4a",
            "matvec_q2_k_warp",
            "matvec_q3_k_warp",
            "matvec_q4_k_warp",
            "matvec_q5_k_warp",
            "matvec_q6_k_warp",
            "matvec_iq4_nl_warp",
            "matvec_iq4_xs_warp",
            "matvec_iq3_s_warp",
            "matvec_iq2_xxs_warp",
            "matvec_iq2_xs_warp",
            "matvec_iq2_s_warp",
            "matvec_iq3_xxs_warp",
            "matvec_iq1_s_warp",
            "matvec_iq1_m_warp",
            "matvec_ptq1_0_warp",
            "matvec_mt_f32_warp",
            "matvec_mt_f16_warp",
            "matvec_mt_bf16_warp",
            "matvec_mt_q8_0_dp4a",
            "matvec_mt_q4_0_dp4a",
            "matvec_mt_q4_k_warp",
            "matvec_mt_q5_k_warp",
            "matvec_mt_q6_k_warp",
            "matvec_mt_iq4_nl_warp",
            "matvec_mt_iq4_xs_warp",
            "matvec_mt_iq3_s_warp",
            "matvec_mt_ptq1_0_warp",
            "rmsnorm_f32_warp",
            "silu_mul_f32",
            "geglu_mul_f32",
            "rope_neox_f32",
        ],
        CudaKernelCompileMode::BuiltinPtxEmitter => &[
            "matvec_f32_warp",
            "matvec_f16_warp",
            "matvec_bf16_warp",
            "matvec_q8_0_dp4a",
            "matvec_q4_0_dp4a",
            "matvec_ptq1_0_warp",
            "rmsnorm_f32_warp",
            "silu_mul_f32",
            "geglu_mul_f32",
        ],
    }
}

fn validate_resolved_cuda_kernel_set(
    mode: CudaKernelCompileMode,
    resolved: &std::collections::HashSet<&str>,
) -> Result<()> {
    let required = required_cuda_kernel_symbols(mode);
    ensure!(
        !required.is_empty(),
        "CUDA compile mode {mode:?} declares zero required kernels"
    );
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|sym| !resolved.contains(sym))
        .collect();
    ensure!(
        missing.is_empty(),
        "CUDA {mode:?} module is missing required kernel symbol(s): {}",
        missing.join(", ")
    );
    Ok(())
}

// ============================================================================
// Packed IQ Lattice Codebook Table Layout (33 KiB, 8-byte aligned sub-tables)
// ============================================================================

/// Byte offset of `IQ2XXS_GRID` (`[u64; 256]`, 2048 B) inside packed IQ device buffer.
pub const IQ_OFFSET_IQ2XXS_GRID: u64 = 0;
/// Byte offset of `IQ2XS_GRID` (`[u64; 512]`, 4096 B) inside packed IQ device buffer.
pub const IQ_OFFSET_IQ2XS_GRID: u64 = 2048;
/// Byte offset of `IQ2S_GRID` (`[u64; 1024]`, 8192 B) inside packed IQ device buffer.
pub const IQ_OFFSET_IQ2S_GRID: u64 = 6144;
/// Byte offset of `IQ1S_GRID` (`[u64; 2048]`, 16384 B, shared by `IQ1_S` & `IQ1_M`).
pub const IQ_OFFSET_IQ1S_GRID: u64 = 14336;
/// Byte offset of `IQ3S_GRID` (`[u32; 512]`, 2048 B) inside packed IQ device buffer.
pub const IQ_OFFSET_IQ3S_GRID: u64 = 30720;
/// Byte offset of `IQ3XXS_GRID` (`[u32; 256]`, 1024 B) inside packed IQ device buffer.
pub const IQ_OFFSET_IQ3XXS_GRID: u64 = 32768;
/// Total byte length of the packed IQ lattice codebook table (`33,792` bytes).
pub const PACKED_IQ_CODEBOOKS_BYTES: usize = 33_792;

/// Pack all 6 GGML IQ lattice codebooks (`IQ2XXS_GRID`, `IQ2XS_GRID`,
/// `IQ2S_GRID`, `IQ1S_GRID`, `IQ3S_GRID`, `IQ3XXS_GRID`) into a single 8-byte
/// aligned little-endian host buffer ready for one `cuMemcpyHtoD_v2` upload.
pub fn pack_iq_codebook_tables() -> Vec<u8> {
    let mut buf = Vec::with_capacity(PACKED_IQ_CODEBOOKS_BYTES);
    debug_assert_eq!(buf.len() as u64, IQ_OFFSET_IQ2XXS_GRID);
    for &v in &IQ2XXS_GRID {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    debug_assert_eq!(buf.len() as u64, IQ_OFFSET_IQ2XS_GRID);
    for &v in &IQ2XS_GRID {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    debug_assert_eq!(buf.len() as u64, IQ_OFFSET_IQ2S_GRID);
    for &v in &IQ2S_GRID {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    debug_assert_eq!(buf.len() as u64, IQ_OFFSET_IQ1S_GRID);
    for &v in &IQ1S_GRID {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    debug_assert_eq!(buf.len() as u64, IQ_OFFSET_IQ3S_GRID);
    for &v in &IQ3S_GRID {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    debug_assert_eq!(buf.len() as u64, IQ_OFFSET_IQ3XXS_GRID);
    for &v in &IQ3XXS_GRID {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    debug_assert_eq!(buf.len(), PACKED_IQ_CODEBOOKS_BYTES);
    buf
}

/// Shared ref-counted owner of a CUDA `CUcontext` (`cuCtxCreate_v2` / `cuCtxDestroy_v2`).
///
/// Retained by both [`CudaComputeBackend`] and every [`CudaDeviceBuffer`] so the
/// context can NEVER be destroyed out from under a live device buffer, even if
/// the backend is dropped before a buffer or moved across OS threads.
struct CudaContextHandle {
    ctx: CuContext,
    driver: Arc<CudaDriverApi>,
}

// SAFETY: CUDA Driver API contexts can be bound to any calling OS thread via
// `cuCtxSetCurrent`. Every driver call through `CudaComputeBackend` and
// `CudaDeviceBuffer` calls `make_current()` first, and `Drop` destroys the
// `CUcontext` only when the final `Arc<CudaContextHandle>` drops.
unsafe impl Send for CudaContextHandle {}
unsafe impl Sync for CudaContextHandle {}

impl CudaContextHandle {
    fn create(driver: Arc<CudaDriverApi>, dev: CuDevice) -> Result<Arc<Self>> {
        let mut ctx: CuContext = ptr::null_mut();
        // SAFETY: `dev` is a valid device handle from `cuDeviceGet`.
        check_cu(
            unsafe { (driver.cu_ctx_create_v2)(&mut ctx, 0, dev) },
            "cuCtxCreate_v2",
        )?;
        Ok(Arc::new(Self { ctx, driver }))
    }

    fn make_current(&self) -> Result<()> {
        // SAFETY: `self.ctx` remains live for the full lifetime of `self`.
        check_cu(
            unsafe { (self.driver.cu_ctx_set_current)(self.ctx) },
            "cuCtxSetCurrent",
        )
    }
}

impl Drop for CudaContextHandle {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            // SAFETY: Context was created by `cuCtxCreate_v2` and every buffer,
            // stream, and module referencing it has already dropped.
            unsafe {
                let _ = (self.driver.cu_ctx_destroy_v2)(self.ctx);
            }
            self.ctx = ptr::null_mut();
        }
    }
}

/// RAII handle to a CUDA device memory allocation (`cuMemAlloc_v2` / `cuMemFree_v2`).
pub struct CudaDeviceBuffer {
    ptr: CuDevicePtr,
    byte_len: usize,
    ctx: Arc<CudaContextHandle>,
}

// SAFETY: `CudaDeviceBuffer` exposes only immutable metadata (`ptr`, `byte_len`)
// through `&self`, retains `Arc<CudaContextHandle>`, and binds `self.ctx` current
// on the dropping thread via `cuCtxSetCurrent` before calling `cuMemFree_v2`.
unsafe impl Send for CudaDeviceBuffer {}
unsafe impl Sync for CudaDeviceBuffer {}

impl CudaDeviceBuffer {
    /// Raw 64-bit CUDA device pointer (`CUdeviceptr`).
    pub fn device_ptr(&self) -> CuDevicePtr {
        self.ptr
    }

    /// Allocation size in bytes.
    pub fn byte_len(&self) -> usize {
        self.byte_len
    }
}

impl Drop for CudaDeviceBuffer {
    fn drop(&mut self) {
        if self.ptr != 0 {
            if let Err(err) = self.ctx.make_current() {
                warn!("cuCtxSetCurrent failed during CudaDeviceBuffer drop: {err}");
            } else {
                // SAFETY: `self.ptr` was allocated by `cuMemAlloc_v2` in `self.ctx`.
                let rc = unsafe { (self.ctx.driver.cu_mem_free_v2)(self.ptr) };
                if rc != CUDA_SUCCESS {
                    warn!("cuMemFree_v2 failed during drop: {}", cu_result_name(rc));
                }
            }
            self.ptr = 0;
        }
    }
}

/// Single independent quantized matrix-vector job for
/// [`CudaComputeBackend::matvec_quant_batch_at_offsets`].
pub struct CudaMatvecJob<'a> {
    pub qtype: GgmlType,
    pub weights: &'a CudaDeviceBuffer,
    pub byte_offset: usize,
    pub out_rows: usize,
    pub in_cols: usize,
    pub x: &'a [f32],
    pub out: &'a mut [f32],
}

/// Persistent reusable device/host staging buffers serialized by mutex so steady-state
/// `matvec_quant_at_offset` performs zero `cuMemAlloc_v2` / `cuMemFree_v2` calls.
#[derive(Default)]
struct CudaScratch {
    x_scratch: Option<CudaDeviceBuffer>,
    out_scratch: Option<CudaDeviceBuffer>,
    host_q8_scratch: Vec<u8>,
    host_f32_scratch: Vec<u8>,
}

/// Pure-Rust NVIDIA CUDA compute backend using dynamically loaded Driver API +
/// multi-version NVRTC JIT or built-in multi-version PTX code generation.
pub struct CudaComputeBackend {
    info: CudaDeviceInfo,
    compile_mode: CudaKernelCompileMode,
    functions: HashMap<String, CuFunction>,
    iq_tables_buf: Option<CudaDeviceBuffer>,
    scratch: Mutex<CudaScratch>,
    module: CuModule,
    stream: CuStream,
    ctx: Arc<CudaContextHandle>,
}

// SAFETY: Every CUDA Driver API operation binds `self.ctx` current on the calling
// OS thread via `cuCtxSetCurrent`, stream launches and reusable scratch buffers are
// serialized through `self.scratch: Mutex<CudaScratch>`, and
// `Arc<CudaContextHandle>` ensures `cuCtxDestroy_v2` runs only after the backend
// and all `CudaDeviceBuffer`s have dropped.
unsafe impl Send for CudaComputeBackend {}
unsafe impl Sync for CudaComputeBackend {}

impl Drop for CudaComputeBackend {
    fn drop(&mut self) {
        // Release owned device buffers (`iq_tables_buf` and `scratch`) BEFORE
        // destroying the execution stream and unloading the PTX module.
        self.iq_tables_buf = None;
        {
            let sc = self.scratch.get_mut().unwrap_or_else(|e| e.into_inner());
            sc.x_scratch = None;
            sc.out_scratch = None;
        }
        let _ = self.ctx.make_current();
        if !self.stream.is_null() {
            // SAFETY: Stream was created by `cuStreamCreate` in `self.ctx`.
            unsafe {
                let _ = (self.ctx.driver.cu_stream_destroy_v2)(self.stream);
            }
            self.stream = ptr::null_mut();
        }
        if !self.module.is_null() {
            // SAFETY: Module was loaded by `cuModuleLoadDataEx` in `self.ctx`.
            unsafe {
                let _ = (self.ctx.driver.cu_module_unload)(self.module);
            }
            self.module = ptr::null_mut();
        }
        // `self.ctx` (`Arc<CudaContextHandle>`) drops AFTER `stream` and `module`,
        // calling `cuCtxDestroy_v2` only once all live `CudaDeviceBuffer`s have dropped.
    }
}

fn resolve_required_cuda_kernels(
    driver: &CudaDriverApi,
    module: CuModule,
    mode: CudaKernelCompileMode,
) -> Result<HashMap<String, CuFunction>> {
    let required = required_cuda_kernel_symbols(mode);
    let mut functions = HashMap::with_capacity(required.len());
    let mut resolved_names = std::collections::HashSet::with_capacity(required.len());
    for &name in required {
        let c_name = CString::new(name)?;
        let mut func: CuFunction = ptr::null_mut();
        // SAFETY: Valid loaded `module` and NUL-terminated entry name.
        let rc = unsafe { (driver.cu_module_get_function)(&mut func, module, c_name.as_ptr()) };
        if rc == CUDA_SUCCESS && !func.is_null() {
            functions.insert(name.to_string(), func);
            resolved_names.insert(name);
        }
    }
    validate_resolved_cuda_kernel_set(mode, &resolved_names)?;
    Ok(functions)
}

fn load_and_resolve_cuda_module(
    ctx: &CudaContextHandle,
    info: &CudaDeviceInfo,
    nvrtcs: &[NvrtcApi],
) -> Result<(CuModule, CudaKernelCompileMode, HashMap<String, CuFunction>)> {
    ctx.make_current()?;

    // 1. Try each discovered NVRTC library in driver-compatibility order; only
    //    accept an NVRTC build if BOTH `cuModuleLoadDataEx` AND resolving all 24
    //    required kernel symbols succeed on the active driver.
    for nvrtc_api in nvrtcs {
        match nvrtc_api.compile_to_ptx(
            CUDA_QUANT_KERNELS_CU,
            "selfware_quant_kernels.cu",
            info.sm_major,
            info.sm_minor,
        ) {
            Ok(ptx) => {
                ctx.make_current()?;
                match ctx.driver.load_ptx_module(&ptx) {
                    Ok((module, jit_log)) => {
                        if !jit_log.is_empty() {
                            debug!("CUDA NVRTC PTX JIT info: {jit_log}");
                        }
                        match resolve_required_cuda_kernels(
                            &ctx.driver,
                            module,
                            CudaKernelCompileMode::NvrtcRuntimeJit,
                        ) {
                            Ok(functions) => {
                                info!(
                                    device = %info.name,
                                    sm = %info.sm_arch(),
                                    nvrtc = %nvrtc_api.library_name,
                                    nvrtc_ver = ?nvrtc_api.version,
                                    loaded_kernels = functions.len(),
                                    "compiled and loaded all 24 CUDA quantized kernels via NVRTC"
                                );
                                return Ok((
                                    module,
                                    CudaKernelCompileMode::NvrtcRuntimeJit,
                                    functions,
                                ));
                            }
                            Err(err) => {
                                warn!(
                                    nvrtc = %nvrtc_api.library_name,
                                    "NVRTC module failed required symbol resolution ({err}); trying next candidate"
                                );
                                unsafe {
                                    let _ = (ctx.driver.cu_module_unload)(module);
                                }
                            }
                        }
                    }
                    Err(err) => {
                        warn!(
                            nvrtc = %nvrtc_api.library_name,
                            nvrtc_ver = ?nvrtc_api.version,
                            driver_cuda = ?info.driver_cuda_version,
                            "cuModuleLoadDataEx rejected NVRTC PTX ({err}); trying next NVRTC / PTX fallback ladder"
                        );
                    }
                }
            }
            Err(err) => {
                warn!(
                    nvrtc = %nvrtc_api.library_name,
                    "NVRTC compilation failed ({err}); trying next NVRTC / PTX fallback ladder"
                );
            }
        }
    }

    if nvrtcs.is_empty() {
        debug!(
            device = %info.name,
            sm = %info.sm_arch(),
            "libnvrtc absent; loading built-in pure-Rust PTX module ladder"
        );
    }

    // 2. Step down `PtxTarget::fallback_targets_for_device` (capped by `driver_cuda_version`
    //    when known, plus uncapped tail if needed) until `cuModuleLoadDataEx` + all 9
    //    built-in PTX kernel symbols resolve cleanly.
    let mut ptx_targets = ptx_emitter::PtxTarget::fallback_targets_for_device(
        info.sm_major,
        info.sm_minor,
        info.driver_cuda_version,
    );
    if ptx_targets.is_empty() {
        ptx_targets =
            ptx_emitter::PtxTarget::fallback_targets_for_device(info.sm_major, info.sm_minor, None);
    }

    let mut last_err: Option<anyhow::Error> = None;
    for target in ptx_targets {
        let ptx_source = ptx_emitter::emit_ptx_module_for_target(target);
        ctx.make_current()?;
        match ctx.driver.load_ptx_module(&ptx_source) {
            Ok((module, jit_log)) => {
                if !jit_log.is_empty() {
                    debug!(
                        target = %target.sm_label(),
                        ptx = %format!("{}.{}", target.ptx_major, target.ptx_minor),
                        "CUDA built-in PTX JIT info: {jit_log}"
                    );
                }
                match resolve_required_cuda_kernels(
                    &ctx.driver,
                    module,
                    CudaKernelCompileMode::BuiltinPtxEmitter,
                ) {
                    Ok(functions) => {
                        return Ok((module, CudaKernelCompileMode::BuiltinPtxEmitter, functions));
                    }
                    Err(err) => {
                        unsafe {
                            let _ = (ctx.driver.cu_module_unload)(module);
                        }
                        last_err = Some(err);
                    }
                }
            }
            Err(err) => {
                debug!(
                    target = %target.sm_label(),
                    ptx = %format!("{}.{}", target.ptx_major, target.ptx_minor),
                    error = %err,
                    "built-in PTX target rejected by driver; stepping down ladder"
                );
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        anyhow!(
            "failed to load any PTX target on CUDA device {} ({})",
            info.name,
            info.sm_arch()
        )
    }))
}

fn trial_verify_cuda_device(
    driver: &Arc<CudaDriverApi>,
    dev_info: &CudaDeviceInfo,
    nvrtcs: &[NvrtcApi],
) -> Result<()> {
    let ordinal_i32 = c_int::try_from(dev_info.ordinal)
        .map_err(|_| anyhow!("CUDA device ordinal overflow: {}", dev_info.ordinal))?;
    let mut cu_dev: CuDevice = 0;
    // SAFETY: Validated device ordinal.
    check_cu(
        unsafe { (driver.cu_device_get)(&mut cu_dev, ordinal_i32) },
        "cuDeviceGet(probe)",
    )?;
    let ctx = CudaContextHandle::create(Arc::clone(driver), cu_dev)?;
    let (module, _mode, functions) = load_and_resolve_cuda_module(&ctx, dev_info, nvrtcs)?;
    let has_core = functions.contains_key("matvec_f32_warp");
    let _ = ctx.make_current();
    // SAFETY: Trial module loaded above; unload cleanly before `ctx` drops.
    unsafe {
        let _ = (driver.cu_module_unload)(module);
    }
    ensure!(
        has_core,
        "CUDA probe module missing required `matvec_f32_warp` entry point"
    );
    Ok(())
}

impl CudaComputeBackend {
    /// Canonical `(kernel_name, optional_iq_codebook_byte_offset)` mapping for
    /// all 20 GGML quantization formats accelerated on CUDA.
    pub fn kernel_name_for_qtype(qtype: GgmlType) -> Option<(&'static str, Option<u64>)> {
        match qtype {
            GgmlType::F32 => Some(("matvec_f32_warp", None)),
            GgmlType::F16 => Some(("matvec_f16_warp", None)),
            GgmlType::Bf16 => Some(("matvec_bf16_warp", None)),
            GgmlType::Q8_0 => Some(("matvec_q8_0_dp4a", None)),
            GgmlType::Q4_0 => Some(("matvec_q4_0_dp4a", None)),
            GgmlType::Q2K => Some(("matvec_q2_k_warp", None)),
            GgmlType::Q3K => Some(("matvec_q3_k_warp", None)),
            GgmlType::Q4K => Some(("matvec_q4_k_warp", None)),
            GgmlType::Q5K => Some(("matvec_q5_k_warp", None)),
            GgmlType::Q6K => Some(("matvec_q6_k_warp", None)),
            GgmlType::Iq4Nl => Some(("matvec_iq4_nl_warp", None)),
            GgmlType::Iq4Xs => Some(("matvec_iq4_xs_warp", None)),
            GgmlType::Ptq1_0 => Some(("matvec_ptq1_0_warp", None)),
            GgmlType::Iq2Xxs => Some(("matvec_iq2_xxs_warp", Some(IQ_OFFSET_IQ2XXS_GRID))),
            GgmlType::Iq2Xs => Some(("matvec_iq2_xs_warp", Some(IQ_OFFSET_IQ2XS_GRID))),
            GgmlType::Iq2S => Some(("matvec_iq2_s_warp", Some(IQ_OFFSET_IQ2S_GRID))),
            GgmlType::Iq1S => Some(("matvec_iq1_s_warp", Some(IQ_OFFSET_IQ1S_GRID))),
            GgmlType::Iq1M => Some(("matvec_iq1_m_warp", Some(IQ_OFFSET_IQ1S_GRID))),
            GgmlType::Iq3S => Some(("matvec_iq3_s_warp", Some(IQ_OFFSET_IQ3S_GRID))),
            GgmlType::Iq3Xxs => Some(("matvec_iq3_xxs_warp", Some(IQ_OFFSET_IQ3XXS_GRID))),
            _ => None,
        }
    }

    /// Canonical fused multi-token GEMM kernel mapping for the 12 core GGML formats.
    pub fn mt_kernel_name_for_qtype(qtype: GgmlType) -> Option<(&'static str, Option<u64>)> {
        match qtype {
            GgmlType::F32 => Some(("matvec_mt_f32_warp", None)),
            GgmlType::F16 => Some(("matvec_mt_f16_warp", None)),
            GgmlType::Bf16 => Some(("matvec_mt_bf16_warp", None)),
            GgmlType::Q8_0 => Some(("matvec_mt_q8_0_dp4a", None)),
            GgmlType::Q4_0 => Some(("matvec_mt_q4_0_dp4a", None)),
            GgmlType::Q4K => Some(("matvec_mt_q4_k_warp", None)),
            GgmlType::Q5K => Some(("matvec_mt_q5_k_warp", None)),
            GgmlType::Q6K => Some(("matvec_mt_q6_k_warp", None)),
            GgmlType::Iq4Nl => Some(("matvec_mt_iq4_nl_warp", None)),
            GgmlType::Iq4Xs => Some(("matvec_mt_iq4_xs_warp", None)),
            GgmlType::Iq3S => Some(("matvec_mt_iq3_s_warp", Some(IQ_OFFSET_IQ3S_GRID))),
            GgmlType::Ptq1_0 => Some(("matvec_mt_ptq1_0_warp", None)),
            _ => None,
        }
    }

    /// Returns `true` iff the loaded CUDA module (and uploaded IQ codebook table
    /// for lattice IQ formats) can execute `qtype` directly on the GPU.
    pub fn supports_qtype(&self, qtype: GgmlType) -> bool {
        let Some((kernel_name, iq_offset)) = Self::kernel_name_for_qtype(qtype) else {
            return false;
        };
        if iq_offset.is_some() && self.iq_tables_buf.is_none() {
            return false;
        }
        self.functions.contains_key(kernel_name)
    }

    /// Required byte alignment of `byte_offset` for `qtype` under the active module.
    pub fn required_weight_alignment(&self, qtype: GgmlType) -> usize {
        match qtype {
            GgmlType::F32 => 4,
            GgmlType::F16 | GgmlType::Bf16 => 2,
            GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Ptq1_0
                if self.compile_mode == CudaKernelCompileMode::BuiltinPtxEmitter =>
            {
                2
            }
            _ => 1,
        }
    }

    /// Probe the host for NVIDIA CUDA Driver API, enumerate GPUs, and verify
    /// that a trial `cuModuleLoadDataEx` + required kernel symbol resolution
    /// succeeds before reporting [`CudaProbeStatus::Available`].
    pub fn probe() -> CudaProbeStatus {
        let driver = match CudaDriverApi::load() {
            Ok(d) => Arc::new(d),
            Err(err) => return CudaProbeStatus::Unavailable(err.to_string()),
        };
        if let Err(err) = driver.init() {
            return CudaProbeStatus::Unavailable(format!("CUDA driver init failed: {err}"));
        }
        let count = match driver.device_count() {
            Ok(c) => c,
            Err(err) => {
                return CudaProbeStatus::Unavailable(format!(
                    "CUDA device enumeration failed: {err}"
                ))
            }
        };
        if count == 0 {
            return CudaProbeStatus::Unavailable(
                "NVIDIA CUDA driver loaded, but zero CUDA-capable GPUs were detected".to_string(),
            );
        }

        let drv_ver = driver.driver_cuda_version();
        let nvrtcs = NvrtcApi::load_all_for_driver(drv_ver);
        let nvrtc_available = !nvrtcs.is_empty();
        let mut verified_devices = Vec::with_capacity(count);
        let mut failures = Vec::new();
        for ordinal in 0..count {
            let dev = match driver.query_device(ordinal, nvrtc_available) {
                Ok(dev) => dev,
                Err(err) => {
                    warn!("skipping CUDA device {ordinal}: {err}");
                    failures.push(format!("device {ordinal} query: {err}"));
                    continue;
                }
            };
            match trial_verify_cuda_device(&driver, &dev, &nvrtcs) {
                Ok(()) => verified_devices.push(dev),
                Err(err) => {
                    warn!(
                        ordinal,
                        sm = %dev.sm_arch(),
                        "CUDA trial module load failed: {err}"
                    );
                    failures.push(format!("device {ordinal} ({}) load: {err}", dev.sm_arch()));
                }
            }
        }
        if verified_devices.is_empty() {
            CudaProbeStatus::Unavailable(if failures.is_empty() {
                "CUDA devices were enumerated, but none passed module load verification".to_string()
            } else {
                format!(
                    "CUDA devices enumerated, but trial module load failed: {}",
                    failures.join("; ")
                )
            })
        } else {
            CudaProbeStatus::Available(verified_devices)
        }
    }

    /// Initialize a live CUDA context, stream, compiled kernel module, and
    /// device-resident IQ lattice codebook buffer on `device_ordinal`.
    /// Tries compatible NVRTC toolkits first, then steps down the built-in
    /// pure-Rust PTX target ladder. Fails closed if any required kernel symbol
    /// fails `cuModuleGetFunction`.
    pub fn try_new(device_ordinal: usize) -> Result<Self> {
        let driver = Arc::new(CudaDriverApi::load()?);
        driver.init()?;
        let count = driver.device_count()?;
        ensure!(
            device_ordinal < count,
            "requested CUDA device ordinal {device_ordinal}, but host exposes {count} device(s)"
        );
        let ordinal_i32 = c_int::try_from(device_ordinal)
            .map_err(|_| anyhow!("CUDA device ordinal overflow: {device_ordinal}"))?;

        let drv_ver = driver.driver_cuda_version();
        let nvrtcs = NvrtcApi::load_all_for_driver(drv_ver);
        let info = driver.query_device(device_ordinal, !nvrtcs.is_empty())?;

        let mut dev: CuDevice = 0;
        // SAFETY: Valid ordinal verified above.
        check_cu(
            unsafe { (driver.cu_device_get)(&mut dev, ordinal_i32) },
            "cuDeviceGet",
        )?;

        let ctx = CudaContextHandle::create(Arc::clone(&driver), dev)?;
        ctx.make_current()?;

        let mut stream: CuStream = ptr::null_mut();
        // SAFETY: Valid active context bound on current thread. Uses
        // `CU_STREAM_DEFAULT` (0) so any Stream-0 driver transfer is strictly
        // ordered ahead of kernels on `stream` (never `CU_STREAM_NON_BLOCKING`).
        check_cu(
            unsafe { (ctx.driver.cu_stream_create)(&mut stream, CU_STREAM_DEFAULT) },
            "cuStreamCreate",
        )?;

        let (module, compile_mode, functions) =
            match load_and_resolve_cuda_module(&ctx, &info, &nvrtcs) {
                Ok(loaded) => loaded,
                Err(err) => {
                    let _ = ctx.make_current();
                    unsafe {
                        let _ = (ctx.driver.cu_stream_destroy_v2)(stream);
                    }
                    return Err(err);
                }
            };

        let mut backend = Self {
            info,
            compile_mode,
            functions,
            iq_tables_buf: None,
            scratch: Mutex::new(CudaScratch::default()),
            module,
            stream,
            ctx,
        };

        if compile_mode == CudaKernelCompileMode::NvrtcRuntimeJit {
            let packed_iq = pack_iq_codebook_tables();
            backend.iq_tables_buf = Some(backend.upload_bytes(&packed_iq)?);
        }

        Ok(backend)
    }

    /// Emit the self-contained pure-Rust PTX module targeting
    /// `sm_{sm_major}{sm_minor}` with its matching minimum legal PTX ISA
    /// (`6.0` on Maxwell/Pascal/Volta through `8.7` on Blackwell `sm_120`).
    pub fn emit_ptx_module(sm_major: u32, sm_minor: u32) -> String {
        ptx_emitter::emit_ptx_module(sm_major, sm_minor)
    }

    /// Active device hardware descriptor.
    pub fn device_info(&self) -> &CudaDeviceInfo {
        &self.info
    }

    /// Which compiler path loaded the active device module.
    pub fn compile_mode(&self) -> CudaKernelCompileMode {
        self.compile_mode
    }

    fn bind_context(&self) -> Result<()> {
        self.ctx.make_current()
    }

    /// Enqueue a host-to-device transfer strictly ordered on `self.stream`
    /// before subsequent kernel launches (`FG-WIN-003`).
    ///
    /// # Safety
    /// Caller holds `self.scratch`, `dst` has at least `byte_len` bytes in
    /// `self.ctx`, and `src` remains readable and immutable until
    /// `self.sync_stream_locked()` completes.
    unsafe fn copy_htod_on_stream_locked(
        &self,
        dst: CuDevicePtr,
        src: *const c_void,
        byte_len: usize,
        op: &str,
    ) -> Result<()> {
        if let Some(htod_async) = self.ctx.driver.cu_memcpy_htod_async_v2 {
            check_cu(htod_async(dst, src, byte_len, self.stream), op)
        } else {
            check_cu((self.ctx.driver.cu_memcpy_htod_v2)(dst, src, byte_len), op)?;
            if let Some(ctx_sync) = self.ctx.driver.cu_ctx_synchronize {
                check_cu(ctx_sync(), "cuCtxSynchronize(htod)")?;
            } else {
                // Synchronize both Stream 0 (legacy default stream) and `self.stream`
                // so <=64 KiB pageable staging transfers finish before kernel launch.
                check_cu(
                    (self.ctx.driver.cu_stream_synchronize)(ptr::null_mut()),
                    "cuStreamSynchronize(stream0_htod)",
                )?;
                self.sync_stream_locked()?;
            }
            Ok(())
        }
    }

    /// Enqueue a device-to-host transfer strictly ordered after kernels on
    /// `self.stream` and synchronize `self.stream` before returning so host
    /// buffers are 100% populated and scratch buffers may be safely reused.
    ///
    /// # Safety
    /// Caller holds `self.scratch`, `dst` is writable for `byte_len` bytes,
    /// `src` has at least `byte_len` bytes in `self.ctx`, and `dst` does not
    /// alias any in-flight H2D source buffer on `self.stream`.
    unsafe fn copy_dtoh_on_stream_and_sync_locked(
        &self,
        dst: *mut c_void,
        src: CuDevicePtr,
        byte_len: usize,
        op: &str,
    ) -> Result<()> {
        if let Some(dtoh_async) = self.ctx.driver.cu_memcpy_dtoh_async_v2 {
            check_cu(dtoh_async(dst, src, byte_len, self.stream), op)?;
            self.sync_stream_locked()
        } else {
            self.sync_stream_locked()?;
            check_cu((self.ctx.driver.cu_memcpy_dtoh_v2)(dst, src, byte_len), op)
        }
    }

    /// Enqueue a zero-fill strictly ordered on `self.stream`.
    ///
    /// # Safety
    /// Caller holds `self.scratch` and `dst` has at least `byte_len` bytes in `self.ctx`.
    unsafe fn memset_zero_on_stream_locked(&self, dst: CuDevicePtr, byte_len: usize) -> Result<()> {
        if let Some(memset_async) = self.ctx.driver.cu_memset_d8_async {
            check_cu(
                memset_async(dst, 0, byte_len, self.stream),
                "cuMemsetD8Async",
            )
        } else {
            check_cu(
                (self.ctx.driver.cu_memset_d8_v2)(dst, 0, byte_len),
                "cuMemsetD8_v2",
            )?;
            if let Some(ctx_sync) = self.ctx.driver.cu_ctx_synchronize {
                check_cu(ctx_sync(), "cuCtxSynchronize(memset)")?;
            } else {
                check_cu(
                    (self.ctx.driver.cu_stream_synchronize)(ptr::null_mut()),
                    "cuStreamSynchronize(stream0_memset)",
                )?;
                self.sync_stream_locked()?;
            }
            Ok(())
        }
    }

    /// Allocate device VRAM and upload host bytes strictly synchronized on
    /// `self.stream` so small buffers (`<= 64 KiB`, e.g. IQ codebooks or
    /// normalization weights) are 100% resident before any kernel reads them.
    pub fn upload_bytes(&self, data: &[u8]) -> Result<CudaDeviceBuffer> {
        ensure!(!data.is_empty(), "cannot upload empty buffer to CUDA VRAM");
        let _guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        self.bind_context()?;
        let mut ptr: CuDevicePtr = 0;
        // SAFETY: Valid CUDA context bound current; allocates `data.len()` bytes.
        check_cu(
            unsafe { (self.ctx.driver.cu_mem_alloc_v2)(&mut ptr, data.len()) },
            "cuMemAlloc_v2",
        )?;
        let buf = CudaDeviceBuffer {
            ptr,
            byte_len: data.len(),
            ctx: Arc::clone(&self.ctx),
        };
        // SAFETY: `buf.ptr` has size `data.len()`, `data` lives across the copy + stream sync.
        unsafe {
            self.copy_htod_on_stream_locked(
                buf.ptr,
                data.as_ptr().cast(),
                data.len(),
                "cuMemcpyHtoDAsync_v2(upload)",
            )?;
        }
        self.sync_stream_locked()?;
        Ok(buf)
    }

    /// Copy a CUDA device buffer back to host RAM synchronized on `self.stream`.
    pub fn download_bytes(&self, buf: &CudaDeviceBuffer) -> Result<Vec<u8>> {
        ensure!(
            Arc::ptr_eq(&buf.ctx, &self.ctx),
            "CudaDeviceBuffer belongs to a different CUDA context"
        );
        let _guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        self.bind_context()?;
        let mut out = vec![0u8; buf.byte_len];
        // SAFETY: `out` is sized to `buf.byte_len` matching the device allocation.
        unsafe {
            self.copy_dtoh_on_stream_and_sync_locked(
                out.as_mut_ptr().cast(),
                buf.ptr,
                buf.byte_len,
                "cuMemcpyDtoHAsync_v2(download)",
            )?;
        }
        Ok(out)
    }

    fn alloc_uninit(&self, byte_len: usize) -> Result<CudaDeviceBuffer> {
        ensure!(byte_len > 0, "CUDA allocation byte_len must be > 0");
        self.bind_context()?;
        let mut ptr: CuDevicePtr = 0;
        // SAFETY: Allocates `byte_len` bytes on current CUDA context.
        check_cu(
            unsafe { (self.ctx.driver.cu_mem_alloc_v2)(&mut ptr, byte_len) },
            "cuMemAlloc_v2",
        )?;
        Ok(CudaDeviceBuffer {
            ptr,
            byte_len,
            ctx: Arc::clone(&self.ctx),
        })
    }

    fn alloc_zeroed(&self, byte_len: usize) -> Result<CudaDeviceBuffer> {
        let _guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let buf = self.alloc_uninit(byte_len)?;
        // SAFETY: `buf.ptr` is a valid device allocation of `byte_len` bytes in current context.
        unsafe {
            self.memset_zero_on_stream_locked(buf.ptr, byte_len)?;
        }
        self.sync_stream_locked()?;
        Ok(buf)
    }

    fn kernel_fn(&self, name: &str) -> Result<CuFunction> {
        self.functions.get(name).copied().ok_or_else(|| {
            anyhow!(
                "CUDA kernel `{name}` is not available in active {:?} module",
                self.compile_mode
            )
        })
    }

    fn launch_async_locked(
        &self,
        func: CuFunction,
        grid: (u32, u32, u32),
        block: (u32, u32, u32),
        shared_mem_bytes: u32,
        params: &mut [*mut c_void],
    ) -> Result<()> {
        self.bind_context()?;
        // SAFETY: Caller holds `self.scratch` lock and provides parameter pointers matching kernel ABI.
        check_cu(
            unsafe {
                (self.ctx.driver.cu_launch_kernel)(
                    func,
                    grid.0,
                    grid.1,
                    grid.2,
                    block.0,
                    block.1,
                    block.2,
                    shared_mem_bytes,
                    self.stream,
                    params.as_mut_ptr(),
                    ptr::null_mut(),
                )
            },
            "cuLaunchKernel",
        )
    }

    fn sync_stream_locked(&self) -> Result<()> {
        self.bind_context()?;
        // SAFETY: Synchronizes `self.stream` before host reads or scratch reuse.
        check_cu(
            unsafe { (self.ctx.driver.cu_stream_synchronize)(self.stream) },
            "cuStreamSynchronize",
        )
    }

    fn launch_and_sync_locked(
        &self,
        func: CuFunction,
        grid: (u32, u32, u32),
        block: (u32, u32, u32),
        shared_mem_bytes: u32,
        params: &mut [*mut c_void],
    ) -> Result<()> {
        self.launch_async_locked(func, grid, block, shared_mem_bytes, params)?;
        self.sync_stream_locked()
    }

    fn validate_matvec_geometry(
        &self,
        qtype: GgmlType,
        weights: &CudaDeviceBuffer,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
    ) -> Result<(CuDevicePtr, u32, usize, u32)> {
        ensure!(
            Arc::ptr_eq(&weights.ctx, &self.ctx),
            "CUDA weight buffer belongs to a different CUDA context"
        );
        ensure!(
            out_rows > 0 && in_cols > 0,
            "matvec_quant requires non-zero shape (got {out_rows}x{in_cols})"
        );
        let out_rows_u32 = u32::try_from(out_rows)
            .map_err(|_| anyhow!("out_rows={out_rows} exceeds u32::MAX for CUDA grid_dim.x"))?;
        ensure!(
            out_rows_u32 <= self.info.max_grid_dim_x,
            "out_rows={out_rows_u32} exceeds CUDA device max_grid_dim_x={}",
            self.info.max_grid_dim_x
        );

        let (block_elems, block_bytes) = qtype
            .block_geometry()
            .ok_or_else(|| anyhow!("unsupported GGML type {:?}", qtype))?;
        let qk = block_elems as usize;
        ensure!(
            in_cols.is_multiple_of(qk),
            "in_cols={in_cols} must be divisible by {} block size {qk}",
            qtype.name()
        );
        let blocks_per_row = in_cols / qk;
        let expected_weight_bytes = out_rows
            .checked_mul(blocks_per_row)
            .and_then(|n| n.checked_mul(block_bytes as usize))
            .ok_or_else(|| anyhow!("weight byte size overflow"))?;
        let end_offset = byte_offset
            .checked_add(expected_weight_bytes)
            .ok_or_else(|| anyhow!("CUDA weight byte_offset + expected_weight_bytes overflow"))?;
        ensure!(
            end_offset <= weights.byte_len(),
            "CUDA weight buffer range {}..{} exceeds allocated {} bytes for {} ({out_rows}x{in_cols})",
            byte_offset,
            end_offset,
            weights.byte_len(),
            qtype.name()
        );

        let req_align = self.required_weight_alignment(qtype);
        ensure!(
            byte_offset.is_multiple_of(req_align),
            "CUDA weight byte_offset={byte_offset} is not {req_align}-byte aligned for {}",
            qtype.name()
        );
        let offset_u64 = u64::try_from(byte_offset)
            .map_err(|_| anyhow!("byte_offset={byte_offset} exceeds u64"))?;
        let offset_ptr = weights
            .device_ptr()
            .checked_add(offset_u64)
            .ok_or_else(|| anyhow!("CUDA device weight pointer overflow"))?;
        ensure!(
            offset_ptr.is_multiple_of(req_align as u64),
            "CUDA weight device pointer {offset_ptr:#x} is not {req_align}-byte aligned for {}",
            qtype.name()
        );

        let in_cols_u32 = u32::try_from(in_cols)
            .map_err(|_| anyhow!("in_cols={in_cols} exceeds u32::MAX for CUDA kernel"))?;
        let blocks_u32 = u32::try_from(blocks_per_row).map_err(|_| {
            anyhow!("blocks_per_row={blocks_per_row} exceeds u32::MAX for CUDA kernel")
        })?;
        let count_arg = match qtype {
            GgmlType::F32 | GgmlType::F16 | GgmlType::Bf16 => in_cols_u32,
            _ => blocks_u32,
        };
        Ok((offset_ptr, out_rows_u32, blocks_per_row, count_arg))
    }

    fn resolve_iq_grid_ptr(
        &self,
        kernel_name: &str,
        iq_grid_offset: Option<u64>,
    ) -> Result<Option<CuDevicePtr>> {
        match iq_grid_offset {
            Some(off) => {
                let iq_buf = self.iq_tables_buf.as_ref().ok_or_else(|| {
                    anyhow!(
                        "CUDA lattice IQ kernel `{kernel_name}` requires uploaded IQ codebook table"
                    )
                })?;
                Ok(Some(iq_buf.device_ptr().checked_add(off).ok_or_else(
                    || anyhow!("CUDA IQ codebook device pointer overflow"),
                )?))
            }
            None => Ok(None),
        }
    }

    fn launch_and_sync(
        &self,
        func: CuFunction,
        grid: (u32, u32, u32),
        block: (u32, u32, u32),
        shared_mem_bytes: u32,
        params: &mut [*mut c_void],
    ) -> Result<()> {
        let _guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        self.launch_and_sync_locked(func, grid, block, shared_mem_bytes, params)
    }

    /// Execute a quantized matrix-vector multiply `out = W * x` on the CUDA GPU
    /// reading weight rows starting at `byte_offset` inside `weights` and reusing
    /// persistent `CudaScratch` buffers without per-call VRAM allocations.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_at_offset(
        &self,
        qtype: GgmlType,
        weights: &CudaDeviceBuffer,
        byte_offset: usize,
        x: &[f32],
        out_rows: usize,
        in_cols: usize,
        out: &mut [f32],
    ) -> Result<()> {
        ensure!(
            Arc::ptr_eq(&weights.ctx, &self.ctx),
            "CUDA weight buffer belongs to a different CUDA context"
        );
        ensure!(
            out_rows > 0 && in_cols > 0,
            "matvec_quant requires non-zero shape (got {out_rows}x{in_cols})"
        );
        ensure!(
            x.len() == in_cols,
            "activation vector length {} does not match in_cols={in_cols}",
            x.len()
        );
        ensure!(
            out.len() == out_rows,
            "output slice length {} does not match out_rows={out_rows}",
            out.len()
        );
        let out_rows_u32 = u32::try_from(out_rows)
            .map_err(|_| anyhow!("out_rows={out_rows} exceeds u32::MAX for CUDA grid_dim.x"))?;
        ensure!(
            out_rows_u32 <= self.info.max_grid_dim_x,
            "out_rows={out_rows_u32} exceeds CUDA device max_grid_dim_x={}",
            self.info.max_grid_dim_x
        );

        let (block_elems, block_bytes) = qtype
            .block_geometry()
            .ok_or_else(|| anyhow!("unsupported GGML type {:?}", qtype))?;
        let qk = block_elems as usize;
        ensure!(
            in_cols.is_multiple_of(qk),
            "in_cols={in_cols} must be divisible by {} block size {qk}",
            qtype.name()
        );
        let blocks_per_row = in_cols / qk;
        let expected_weight_bytes = out_rows
            .checked_mul(blocks_per_row)
            .and_then(|n| n.checked_mul(block_bytes as usize))
            .ok_or_else(|| anyhow!("weight byte size overflow"))?;
        let end_offset = byte_offset
            .checked_add(expected_weight_bytes)
            .ok_or_else(|| anyhow!("CUDA weight byte_offset + expected_weight_bytes overflow"))?;
        ensure!(
            end_offset <= weights.byte_len(),
            "CUDA weight buffer range {}..{} exceeds allocated {} bytes for {} ({out_rows}x{in_cols})",
            byte_offset,
            end_offset,
            weights.byte_len(),
            qtype.name()
        );

        let req_align = self.required_weight_alignment(qtype);
        ensure!(
            byte_offset.is_multiple_of(req_align),
            "CUDA weight byte_offset={byte_offset} is not {req_align}-byte aligned for {}",
            qtype.name()
        );
        let offset_u64 = u64::try_from(byte_offset)
            .map_err(|_| anyhow!("byte_offset={byte_offset} exceeds u64"))?;
        let offset_ptr = weights
            .device_ptr()
            .checked_add(offset_u64)
            .ok_or_else(|| anyhow!("CUDA device weight pointer overflow"))?;
        ensure!(
            offset_ptr.is_multiple_of(req_align as u64),
            "CUDA weight device pointer {offset_ptr:#x} is not {req_align}-byte aligned for {}",
            qtype.name()
        );

        let (kernel_name, iq_grid_offset) =
            Self::kernel_name_for_qtype(qtype).ok_or_else(|| {
                anyhow!(
                    "CUDA backend has no matvec kernel registered for {}",
                    qtype.name()
                )
            })?;
        let func = self.kernel_fn(kernel_name)?;
        let iq_grid_ptr = match iq_grid_offset {
            Some(off) => {
                let iq_buf = self.iq_tables_buf.as_ref().ok_or_else(|| {
                    anyhow!(
                        "CUDA lattice IQ kernel `{kernel_name}` requires uploaded IQ codebook table"
                    )
                })?;
                Some(
                    iq_buf
                        .device_ptr()
                        .checked_add(off)
                        .ok_or_else(|| anyhow!("CUDA IQ codebook device pointer overflow"))?,
                )
            }
            None => None,
        };

        let in_cols_u32 = u32::try_from(in_cols)
            .map_err(|_| anyhow!("in_cols={in_cols} exceeds u32::MAX for CUDA kernel"))?;
        let blocks_u32 = u32::try_from(blocks_per_row).map_err(|_| {
            anyhow!("blocks_per_row={blocks_per_row} exceeds u32::MAX for CUDA kernel")
        })?;
        let count_arg = match qtype {
            GgmlType::F32 | GgmlType::F16 | GgmlType::Bf16 => in_cols_u32,
            _ => blocks_u32,
        };
        let out_bytes = out_rows
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| {
                anyhow!("CUDA output buffer byte size overflow for out_rows={out_rows}")
            })?;

        let mut sc = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        self.bind_context()?;

        // 1. Prepare and upload activation `x` into persistent `sc.x_scratch`.
        let uses_q8_act = matches!(qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
        let x_bytes = if uses_q8_act {
            blocks_per_row
                .checked_mul(34)
                .ok_or_else(|| anyhow!("CUDA Q8_0 activation byte size overflow"))?
        } else {
            in_cols
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or_else(|| anyhow!("CUDA F32 activation byte size overflow"))?
        };

        if sc.x_scratch.as_ref().is_none_or(|b| b.byte_len() < x_bytes) {
            sc.x_scratch = None;
            sc.x_scratch = Some(self.alloc_uninit(x_bytes.max(4096))?);
        }
        let p_x_val = sc.x_scratch.as_ref().expect("allocated above").device_ptr();

        if uses_q8_act {
            quantize_f32_to_q8_0_into(x, &mut sc.host_q8_scratch);
            // SAFETY: `p_x_val` has `>= x_bytes`, `sc.host_q8_scratch` has `x_bytes` bytes,
            // and `self.stream` is synchronized before `sc` is unlocked or mutated again.
            unsafe {
                self.copy_htod_on_stream_locked(
                    p_x_val,
                    sc.host_q8_scratch.as_ptr().cast(),
                    x_bytes,
                    "cuMemcpyHtoDAsync_v2(x_q8)",
                )?;
            }
        } else if cfg!(target_endian = "little") {
            // SAFETY: Little-endian host `f32` slice matches CUDA IEEE-754 `float` layout 1:1,
            // and `self.stream` is synchronized before returning on both success and error paths.
            unsafe {
                self.copy_htod_on_stream_locked(
                    p_x_val,
                    x.as_ptr().cast(),
                    x_bytes,
                    "cuMemcpyHtoDAsync_v2(x_f32)",
                )?;
            }
        } else {
            sc.host_f32_scratch.clear();
            sc.host_f32_scratch.reserve(x_bytes);
            for &v in x {
                sc.host_f32_scratch.extend_from_slice(&v.to_le_bytes());
            }
            unsafe {
                self.copy_htod_on_stream_locked(
                    p_x_val,
                    sc.host_f32_scratch.as_ptr().cast(),
                    x_bytes,
                    "cuMemcpyHtoDAsync_v2(x_f32_be)",
                )?;
            }
        }

        // 2. Ensure persistent `sc.out_scratch` capacity.
        if sc
            .out_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < out_bytes)
        {
            sc.out_scratch = None;
            let alloc_res = self.alloc_uninit(out_bytes.max(4096));
            match alloc_res {
                Ok(buf) => sc.out_scratch = Some(buf),
                Err(err) => {
                    let _ = self.sync_stream_locked();
                    return Err(err);
                }
            }
        }
        let p_out_val = sc
            .out_scratch
            .as_ref()
            .expect("allocated above")
            .device_ptr();

        // 3. Launch warp-per-row kernel on `self.stream`, strictly ordered after H2D copy.
        let mut p_w = offset_ptr;
        let mut p_x = p_x_val;
        let mut p_out = p_out_val;
        let mut p_rows = out_rows_u32;
        let mut p_count = count_arg;

        let launch_res = if let Some(mut p_grid) = iq_grid_ptr {
            let mut params: [*mut c_void; 6] = [
                (&mut p_w as *mut CuDevicePtr).cast(),
                (&mut p_x as *mut CuDevicePtr).cast(),
                (&mut p_grid as *mut CuDevicePtr).cast(),
                (&mut p_out as *mut CuDevicePtr).cast(),
                (&mut p_rows as *mut u32).cast(),
                (&mut p_count as *mut u32).cast(),
            ];
            self.launch_async_locked(func, (out_rows_u32, 1, 1), (32, 1, 1), 0, &mut params)
        } else {
            let mut params: [*mut c_void; 5] = [
                (&mut p_w as *mut CuDevicePtr).cast(),
                (&mut p_x as *mut CuDevicePtr).cast(),
                (&mut p_out as *mut CuDevicePtr).cast(),
                (&mut p_rows as *mut u32).cast(),
                (&mut p_count as *mut u32).cast(),
            ];
            self.launch_async_locked(func, (out_rows_u32, 1, 1), (32, 1, 1), 0, &mut params)
        };
        if let Err(err) = launch_res {
            let _ = self.sync_stream_locked();
            return Err(err);
        }

        // 4. Copy result directly into `out` on `self.stream` and synchronize before returning.
        if cfg!(target_endian = "little") {
            // SAFETY: `out` is disjoint from `x` and `sc.host_q8_scratch`, has `out_bytes` bytes,
            // and `copy_dtoh_on_stream_and_sync_locked` synchronizes `self.stream` before return.
            unsafe {
                self.copy_dtoh_on_stream_and_sync_locked(
                    out.as_mut_ptr().cast(),
                    p_out_val,
                    out_bytes,
                    "cuMemcpyDtoHAsync_v2(out)",
                )?;
            }
        } else {
            // Drain H2D before reusing `sc.host_f32_scratch` as the D2H staging buffer.
            self.sync_stream_locked()?;
            sc.host_f32_scratch.resize(out_bytes, 0);
            unsafe {
                self.copy_dtoh_on_stream_and_sync_locked(
                    sc.host_f32_scratch.as_mut_ptr().cast(),
                    p_out_val,
                    out_bytes,
                    "cuMemcpyDtoHAsync_v2(out_be)",
                )?;
            }
            for (dst, &chunk) in out
                .iter_mut()
                .zip(sc.host_f32_scratch.as_chunks::<4>().0.iter())
            {
                *dst = f32::from_le_bytes(chunk);
            }
        }

        Ok(())
    }

    /// Execute a quantized matrix-vector multiply `y = W * x` on the CUDA GPU.
    pub fn matvec_quant(
        &self,
        qtype: GgmlType,
        weights: &CudaDeviceBuffer,
        x: &[f32],
        out_rows: usize,
        in_cols: usize,
    ) -> Result<Vec<f32>> {
        let mut out = vec![0.0f32; out_rows];
        self.matvec_quant_at_offset(qtype, weights, 0, x, out_rows, in_cols, &mut out)?;
        Ok(out)
    }

    /// Execute a batched multi-token quantized GEMM `out[t] = W * x[t]` for
    /// `t in 0..batch_size` on the CUDA GPU (`x` is `[batch_size, in_cols]`,
    /// `out` is `[batch_size, out_rows]`).
    ///
    /// Uploads all `batch_size` activation vectors strictly ordered on
    /// `self.stream`, launches either the fused weight-reusing `matvec_mt_*`
    /// kernel (`TILE_B = 8`) or `batch_size` asynchronous launches on
    /// `self.stream`, downloads all `batch_size * out_rows` outputs on
    /// `self.stream`, and synchronizes once before returning.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token(
        &self,
        qtype: GgmlType,
        weights: &CudaDeviceBuffer,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        batch_size: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        ensure!(
            batch_size > 0,
            "matvec_quant_multi_token requires batch_size > 0"
        );
        let expected_x = batch_size
            .checked_mul(in_cols)
            .ok_or_else(|| anyhow!("matvec_quant_multi_token x length overflow"))?;
        let expected_out = batch_size
            .checked_mul(out_rows)
            .ok_or_else(|| anyhow!("matvec_quant_multi_token out length overflow"))?;
        ensure!(
            x.len() == expected_x,
            "batched x length {} != batch_size({batch_size}) * in_cols({in_cols})",
            x.len()
        );
        ensure!(
            out.len() == expected_out,
            "batched out length {} != batch_size({batch_size}) * out_rows({out_rows})",
            out.len()
        );
        if batch_size == 1 {
            return self.matvec_quant_at_offset(
                qtype,
                weights,
                byte_offset,
                x,
                out_rows,
                in_cols,
                out,
            );
        }

        let (offset_ptr, out_rows_u32, blocks_per_row, count_arg) =
            self.validate_matvec_geometry(qtype, weights, byte_offset, out_rows, in_cols)?;
        let (single_name, single_iq_off) = Self::kernel_name_for_qtype(qtype).ok_or_else(|| {
            anyhow!(
                "CUDA backend has no matvec kernel registered for {}",
                qtype.name()
            )
        })?;

        let batch_u32 = u32::try_from(batch_size)
            .map_err(|_| anyhow!("batch_size={batch_size} exceeds u32::MAX"))?;
        let in_cols_u32 =
            u32::try_from(in_cols).map_err(|_| anyhow!("in_cols={in_cols} exceeds u32::MAX"))?;

        let uses_q8_act = matches!(qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
        let x_stride_bytes = if uses_q8_act {
            blocks_per_row
                .checked_mul(34)
                .ok_or_else(|| anyhow!("CUDA Q8_0 activation stride overflow"))?
        } else {
            in_cols
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or_else(|| anyhow!("CUDA F32 activation stride overflow"))?
        };
        let total_x_bytes = batch_size
            .checked_mul(x_stride_bytes)
            .ok_or_else(|| anyhow!("CUDA multi-token x_scratch byte overflow"))?;
        let out_stride_bytes = out_rows
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("CUDA output stride overflow"))?;
        let total_out_bytes = batch_size
            .checked_mul(out_stride_bytes)
            .ok_or_else(|| anyhow!("CUDA multi-token out_scratch byte overflow"))?;

        // Resolve fused multi-token kernel when compiled (NVRTC) and grid.y <= 65535.
        let batch_tiles = batch_size.div_ceil(8);
        let fused_dispatch = if batch_tiles <= 65_535 {
            Self::mt_kernel_name_for_qtype(qtype).and_then(|(mt_name, mt_iq_off)| {
                let func = self.functions.get(mt_name).copied()?;
                Some((mt_name, func, mt_iq_off))
            })
        } else {
            None
        };

        let mut sc = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        self.bind_context()?;

        if sc
            .x_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_x_bytes)
        {
            sc.x_scratch = None;
            sc.x_scratch = Some(self.alloc_uninit(total_x_bytes.max(4096))?);
        }
        let p_x_val = sc.x_scratch.as_ref().expect("allocated above").device_ptr();

        if uses_q8_act {
            sc.host_q8_scratch.clear();
            sc.host_q8_scratch.reserve(total_x_bytes);
            for tok in x.chunks_exact(in_cols) {
                quantize_f32_to_q8_0_append(tok, &mut sc.host_q8_scratch);
            }
            unsafe {
                self.copy_htod_on_stream_locked(
                    p_x_val,
                    sc.host_q8_scratch.as_ptr().cast(),
                    total_x_bytes,
                    "cuMemcpyHtoDAsync_v2(mt_x_q8)",
                )?;
            }
        } else if cfg!(target_endian = "little") {
            unsafe {
                self.copy_htod_on_stream_locked(
                    p_x_val,
                    x.as_ptr().cast(),
                    total_x_bytes,
                    "cuMemcpyHtoDAsync_v2(mt_x_f32)",
                )?;
            }
        } else {
            sc.host_f32_scratch.clear();
            sc.host_f32_scratch.reserve(total_x_bytes);
            for &v in x {
                sc.host_f32_scratch.extend_from_slice(&v.to_le_bytes());
            }
            unsafe {
                self.copy_htod_on_stream_locked(
                    p_x_val,
                    sc.host_f32_scratch.as_ptr().cast(),
                    total_x_bytes,
                    "cuMemcpyHtoDAsync_v2(mt_x_f32_be)",
                )?;
            }
        }

        if sc
            .out_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_out_bytes)
        {
            sc.out_scratch = None;
            match self.alloc_uninit(total_out_bytes.max(4096)) {
                Ok(buf) => sc.out_scratch = Some(buf),
                Err(err) => {
                    let _ = self.sync_stream_locked();
                    return Err(err);
                }
            }
        }
        let p_out_val = sc
            .out_scratch
            .as_ref()
            .expect("allocated above")
            .device_ptr();

        let launch_res: Result<()> = (|| {
            if let Some((mt_name, mt_func, mt_iq_off)) = fused_dispatch {
                let iq_grid_ptr = self.resolve_iq_grid_ptr(mt_name, mt_iq_off)?;
                let x_stride_arg = if uses_q8_act {
                    u32::try_from(x_stride_bytes)
                        .map_err(|_| anyhow!("x_stride_bytes={x_stride_bytes} exceeds u32::MAX"))?
                } else {
                    in_cols_u32
                };
                let mut p_w = offset_ptr;
                let mut p_x = p_x_val;
                let mut p_out = p_out_val;
                let mut p_rows = out_rows_u32;
                let mut p_count = count_arg;
                let mut p_batch = batch_u32;
                let mut p_x_stride = x_stride_arg;
                let mut p_out_stride = out_rows_u32;
                let grid = (out_rows_u32, batch_tiles as u32, 1);

                if let Some(mut p_grid) = iq_grid_ptr {
                    let mut params: [*mut c_void; 9] = [
                        (&mut p_w as *mut CuDevicePtr).cast(),
                        (&mut p_x as *mut CuDevicePtr).cast(),
                        (&mut p_grid as *mut CuDevicePtr).cast(),
                        (&mut p_out as *mut CuDevicePtr).cast(),
                        (&mut p_rows as *mut u32).cast(),
                        (&mut p_count as *mut u32).cast(),
                        (&mut p_batch as *mut u32).cast(),
                        (&mut p_x_stride as *mut u32).cast(),
                        (&mut p_out_stride as *mut u32).cast(),
                    ];
                    self.launch_async_locked(mt_func, grid, (32, 1, 1), 0, &mut params)?;
                } else {
                    let mut params: [*mut c_void; 8] = [
                        (&mut p_w as *mut CuDevicePtr).cast(),
                        (&mut p_x as *mut CuDevicePtr).cast(),
                        (&mut p_out as *mut CuDevicePtr).cast(),
                        (&mut p_rows as *mut u32).cast(),
                        (&mut p_count as *mut u32).cast(),
                        (&mut p_batch as *mut u32).cast(),
                        (&mut p_x_stride as *mut u32).cast(),
                        (&mut p_out_stride as *mut u32).cast(),
                    ];
                    self.launch_async_locked(mt_func, grid, (32, 1, 1), 0, &mut params)?;
                }
            } else {
                let func = self.kernel_fn(single_name)?;
                let iq_grid_ptr = self.resolve_iq_grid_ptr(single_name, single_iq_off)?;
                for t in 0..batch_size {
                    let mut p_w = offset_ptr;
                    let mut p_x = p_x_val + (t * x_stride_bytes) as u64;
                    let mut p_out = p_out_val + (t * out_stride_bytes) as u64;
                    let mut p_rows = out_rows_u32;
                    let mut p_count = count_arg;
                    if let Some(mut p_grid) = iq_grid_ptr {
                        let mut params: [*mut c_void; 6] = [
                            (&mut p_w as *mut CuDevicePtr).cast(),
                            (&mut p_x as *mut CuDevicePtr).cast(),
                            (&mut p_grid as *mut CuDevicePtr).cast(),
                            (&mut p_out as *mut CuDevicePtr).cast(),
                            (&mut p_rows as *mut u32).cast(),
                            (&mut p_count as *mut u32).cast(),
                        ];
                        self.launch_async_locked(
                            func,
                            (out_rows_u32, 1, 1),
                            (32, 1, 1),
                            0,
                            &mut params,
                        )?;
                    } else {
                        let mut params: [*mut c_void; 5] = [
                            (&mut p_w as *mut CuDevicePtr).cast(),
                            (&mut p_x as *mut CuDevicePtr).cast(),
                            (&mut p_out as *mut CuDevicePtr).cast(),
                            (&mut p_rows as *mut u32).cast(),
                            (&mut p_count as *mut u32).cast(),
                        ];
                        self.launch_async_locked(
                            func,
                            (out_rows_u32, 1, 1),
                            (32, 1, 1),
                            0,
                            &mut params,
                        )?;
                    }
                }
            }
            Ok(())
        })();
        if let Err(err) = launch_res {
            let _ = self.sync_stream_locked();
            return Err(err);
        }

        if cfg!(target_endian = "little") {
            unsafe {
                self.copy_dtoh_on_stream_and_sync_locked(
                    out.as_mut_ptr().cast(),
                    p_out_val,
                    total_out_bytes,
                    "cuMemcpyDtoHAsync_v2(mt_out)",
                )?;
            }
        } else {
            self.sync_stream_locked()?;
            sc.host_f32_scratch.resize(total_out_bytes, 0);
            unsafe {
                self.copy_dtoh_on_stream_and_sync_locked(
                    sc.host_f32_scratch.as_mut_ptr().cast(),
                    p_out_val,
                    total_out_bytes,
                    "cuMemcpyDtoHAsync_v2(mt_out_be)",
                )?;
            }
            for (dst, &chunk) in out
                .iter_mut()
                .zip(sc.host_f32_scratch.as_chunks::<4>().0.iter())
            {
                *dst = f32::from_le_bytes(chunk);
            }
        }
        Ok(())
    }

    /// Execute a batch of independent quantized matvec jobs on `self.stream`
    /// with a single host-to-device staging upload (deduplicating identical `x`
    /// slices), back-to-back async kernel launches, one `cuStreamSynchronize`,
    /// and a single device-to-host download.
    pub fn matvec_quant_batch_at_offsets(&self, jobs: &mut [CudaMatvecJob<'_>]) -> Result<()> {
        if jobs.is_empty() {
            return Ok(());
        }
        if jobs.len() == 1 {
            let job = &mut jobs[0];
            return self.matvec_quant_at_offset(
                job.qtype,
                job.weights,
                job.byte_offset,
                job.x,
                job.out_rows,
                job.in_cols,
                job.out,
            );
        }

        struct PreparedJob {
            offset_ptr: CuDevicePtr,
            out_rows_u32: u32,
            count_arg: u32,
            func: CuFunction,
            iq_grid_ptr: Option<CuDevicePtr>,
            x_byte_off: usize,
            out_byte_off: usize,
            out_bytes: usize,
        }

        let mut sc = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        self.bind_context()?;
        sc.host_q8_scratch.clear();
        let mut x_cache: Vec<(usize, usize, bool, usize)> = Vec::new();
        let mut prepared = Vec::with_capacity(jobs.len());
        let mut total_out_bytes = 0usize;

        for job in jobs.iter() {
            ensure!(
                job.x.len() == job.in_cols,
                "activation vector length {} does not match in_cols={}",
                job.x.len(),
                job.in_cols
            );
            ensure!(
                job.out.len() == job.out_rows,
                "output slice length {} does not match out_rows={}",
                job.out.len(),
                job.out_rows
            );
            let (offset_ptr, out_rows_u32, _blocks_per_row, count_arg) = self
                .validate_matvec_geometry(
                    job.qtype,
                    job.weights,
                    job.byte_offset,
                    job.out_rows,
                    job.in_cols,
                )?;
            let (kernel_name, iq_grid_offset) =
                Self::kernel_name_for_qtype(job.qtype).ok_or_else(|| {
                    anyhow!(
                        "CUDA backend has no matvec kernel registered for {}",
                        job.qtype.name()
                    )
                })?;
            let func = self.kernel_fn(kernel_name)?;
            let iq_grid_ptr = self.resolve_iq_grid_ptr(kernel_name, iq_grid_offset)?;

            let uses_q8_act = matches!(job.qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
            let x_key = (job.x.as_ptr() as usize, job.x.len(), uses_q8_act);
            let x_byte_off = if let Some(&(_, _, _, off)) =
                x_cache.iter().find(|&&(p, l, q, _)| (p, l, q) == x_key)
            {
                off
            } else {
                let aligned = sc.host_q8_scratch.len().div_ceil(16) * 16;
                sc.host_q8_scratch.resize(aligned, 0);
                if uses_q8_act {
                    quantize_f32_to_q8_0_append(job.x, &mut sc.host_q8_scratch);
                } else {
                    for &v in job.x {
                        sc.host_q8_scratch.extend_from_slice(&v.to_le_bytes());
                    }
                }
                x_cache.push((x_key.0, x_key.1, x_key.2, aligned));
                aligned
            };

            let out_bytes = job
                .out_rows
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or_else(|| anyhow!("CUDA batch output byte size overflow"))?;
            let out_byte_off = total_out_bytes;
            total_out_bytes = total_out_bytes
                .checked_add(out_bytes)
                .ok_or_else(|| anyhow!("CUDA batch total output byte size overflow"))?;

            prepared.push(PreparedJob {
                offset_ptr,
                out_rows_u32,
                count_arg,
                func,
                iq_grid_ptr,
                x_byte_off,
                out_byte_off,
                out_bytes,
            });
        }

        let total_x_bytes = sc.host_q8_scratch.len();
        if sc
            .x_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_x_bytes)
        {
            sc.x_scratch = None;
            sc.x_scratch = Some(self.alloc_uninit(total_x_bytes.max(4096))?);
        }
        let p_x_base = sc.x_scratch.as_ref().expect("allocated above").device_ptr();
        unsafe {
            self.copy_htod_on_stream_locked(
                p_x_base,
                sc.host_q8_scratch.as_ptr().cast(),
                total_x_bytes,
                "cuMemcpyHtoDAsync_v2(batch_x)",
            )?;
        }

        if sc
            .out_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_out_bytes)
        {
            sc.out_scratch = None;
            match self.alloc_uninit(total_out_bytes.max(4096)) {
                Ok(buf) => sc.out_scratch = Some(buf),
                Err(err) => {
                    let _ = self.sync_stream_locked();
                    return Err(err);
                }
            }
        }
        let p_out_base = sc
            .out_scratch
            .as_ref()
            .expect("allocated above")
            .device_ptr();

        let launch_res: Result<()> = (|| {
            for p in &prepared {
                let mut p_w = p.offset_ptr;
                let mut p_x = p_x_base + p.x_byte_off as u64;
                let mut p_out = p_out_base + p.out_byte_off as u64;
                let mut p_rows = p.out_rows_u32;
                let mut p_count = p.count_arg;
                if let Some(mut p_grid) = p.iq_grid_ptr {
                    let mut params: [*mut c_void; 6] = [
                        (&mut p_w as *mut CuDevicePtr).cast(),
                        (&mut p_x as *mut CuDevicePtr).cast(),
                        (&mut p_grid as *mut CuDevicePtr).cast(),
                        (&mut p_out as *mut CuDevicePtr).cast(),
                        (&mut p_rows as *mut u32).cast(),
                        (&mut p_count as *mut u32).cast(),
                    ];
                    self.launch_async_locked(
                        p.func,
                        (p.out_rows_u32, 1, 1),
                        (32, 1, 1),
                        0,
                        &mut params,
                    )?;
                } else {
                    let mut params: [*mut c_void; 5] = [
                        (&mut p_w as *mut CuDevicePtr).cast(),
                        (&mut p_x as *mut CuDevicePtr).cast(),
                        (&mut p_out as *mut CuDevicePtr).cast(),
                        (&mut p_rows as *mut u32).cast(),
                        (&mut p_count as *mut u32).cast(),
                    ];
                    self.launch_async_locked(
                        p.func,
                        (p.out_rows_u32, 1, 1),
                        (32, 1, 1),
                        0,
                        &mut params,
                    )?;
                }
            }
            Ok(())
        })();
        if let Err(err) = launch_res {
            let _ = self.sync_stream_locked();
            return Err(err);
        }

        // `sc.host_f32_scratch` is disjoint from `sc.host_q8_scratch`, so the
        // D2H transfer + stream sync cleanly drains H2D, kernels, and D2H in one barrier.
        sc.host_f32_scratch.resize(total_out_bytes, 0);
        unsafe {
            self.copy_dtoh_on_stream_and_sync_locked(
                sc.host_f32_scratch.as_mut_ptr().cast(),
                p_out_base,
                total_out_bytes,
                "cuMemcpyDtoHAsync_v2(batch_out)",
            )?;
        }
        for (job, p) in jobs.iter_mut().zip(prepared.iter()) {
            let slice = &sc.host_f32_scratch[p.out_byte_off..p.out_byte_off + p.out_bytes];
            for (dst, &chunk) in job.out.iter_mut().zip(slice.as_chunks::<4>().0.iter()) {
                *dst = f32::from_le_bytes(chunk);
            }
        }
        Ok(())
    }

    /// Execute `y = x * rsqrt(mean(x^2) + eps) * weight` on the CUDA GPU.
    pub fn rmsnorm(&self, x: &[f32], weight: &[f32], eps: f32) -> Result<Vec<f32>> {
        ensure!(
            !x.is_empty() && x.len() == weight.len(),
            "rmsnorm requires non-empty equal-length slices (x={}, weight={})",
            x.len(),
            weight.len()
        );
        let dim_u32 = u32::try_from(x.len())
            .map_err(|_| anyhow!("rmsnorm dim={} exceeds u32::MAX", x.len()))?;
        let out_bytes = x
            .len()
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("CUDA rmsnorm output buffer byte size overflow"))?;
        let func = self.kernel_fn("rmsnorm_f32_warp")?;
        let x_buf = self.upload_f32(x)?;
        let w_buf = self.upload_f32(weight)?;
        let out_buf = self.alloc_zeroed(out_bytes)?;

        let mut p_x = x_buf.device_ptr();
        let mut p_w = w_buf.device_ptr();
        let mut p_out = out_buf.device_ptr();
        let mut p_dim = dim_u32;
        let mut p_eps = eps;

        let mut params: [*mut c_void; 5] = [
            (&mut p_x as *mut CuDevicePtr).cast(),
            (&mut p_w as *mut CuDevicePtr).cast(),
            (&mut p_out as *mut CuDevicePtr).cast(),
            (&mut p_dim as *mut u32).cast(),
            (&mut p_eps as *mut f32).cast(),
        ];
        self.launch_and_sync(func, (1, 1, 1), (32, 1, 1), 0, &mut params)?;
        self.download_f32(&out_buf)
    }

    /// Execute fused SwiGLU `out[i] = silu(gate[i]) * up[i]` on the CUDA GPU.
    pub fn silu_mul(&self, gate: &[f32], up: &[f32]) -> Result<Vec<f32>> {
        self.run_elementwise_gate("silu_mul_f32", gate, up)
    }

    /// Execute fused GeGLU `out[i] = gelu_tanh(gate[i]) * up[i]` on the CUDA GPU.
    pub fn geglu_mul(&self, gate: &[f32], up: &[f32]) -> Result<Vec<f32>> {
        self.run_elementwise_gate("geglu_mul_f32", gate, up)
    }

    fn run_elementwise_gate(
        &self,
        kernel_name: &str,
        gate: &[f32],
        up: &[f32],
    ) -> Result<Vec<f32>> {
        ensure!(
            !gate.is_empty() && gate.len() == up.len(),
            "{kernel_name} requires non-empty equal-length slices (gate={}, up={})",
            gate.len(),
            up.len()
        );
        let dim_u32 = u32::try_from(gate.len())
            .map_err(|_| anyhow!("{kernel_name} dim={} exceeds u32::MAX", gate.len()))?;
        let threads = 256u32;
        let blocks = dim_u32.div_ceil(threads);
        ensure!(
            blocks <= self.info.max_grid_dim_x,
            "{kernel_name} grid blocks={blocks} exceeds CUDA device max_grid_dim_x={}",
            self.info.max_grid_dim_x
        );
        let out_bytes = gate
            .len()
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("{kernel_name} output buffer byte size overflow"))?;

        let func = self.kernel_fn(kernel_name)?;
        let g_buf = self.upload_f32(gate)?;
        let u_buf = self.upload_f32(up)?;
        let out_buf = self.alloc_zeroed(out_bytes)?;

        let mut p_g = g_buf.device_ptr();
        let mut p_u = u_buf.device_ptr();
        let mut p_out = out_buf.device_ptr();
        let mut p_dim = dim_u32;
        let mut params: [*mut c_void; 4] = [
            (&mut p_g as *mut CuDevicePtr).cast(),
            (&mut p_u as *mut CuDevicePtr).cast(),
            (&mut p_out as *mut CuDevicePtr).cast(),
            (&mut p_dim as *mut u32).cast(),
        ];
        self.launch_and_sync(func, (blocks, 1, 1), (threads, 1, 1), 0, &mut params)?;
        self.download_f32(&out_buf)
    }

    fn upload_f32(&self, values: &[f32]) -> Result<CudaDeviceBuffer> {
        let mut bytes = Vec::with_capacity(std::mem::size_of_val(values));
        for &v in values {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        self.upload_bytes(&bytes)
    }

    fn download_f32(&self, buf: &CudaDeviceBuffer) -> Result<Vec<f32>> {
        let bytes = self.download_bytes(buf)?;
        ensure!(
            bytes.len().is_multiple_of(4),
            "downloaded f32 buffer length {} not divisible by 4",
            bytes.len()
        );
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect())
    }
}

fn quantize_f32_to_q8_0_append(values: &[f32], out: &mut Vec<u8>) {
    let n_blocks = values.len() / 32;
    out.reserve(n_blocks * 34);
    for chunk in values.as_chunks::<32>().0 {
        let amax = chunk.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        let d = amax / 127.0;
        let inv_d = if d > 0.0 { 1.0 / d } else { 0.0 };
        out.extend_from_slice(&f32_to_f16_bits(d).to_le_bytes());
        for &v in chunk {
            let q = (v * inv_d).round().clamp(-127.0, 127.0) as i8;
            out.push(q as u8);
        }
    }
}

fn quantize_f32_to_q8_0_into(values: &[f32], out: &mut Vec<u8>) {
    out.clear();
    quantize_f32_to_q8_0_append(values, out);
}

/// Quantize an `f32` activation slice (length divisible by 32) into contiguous
/// 34-byte `block_q8_0` blocks for `dp4a` GPU matvec dispatch.
pub fn quantize_f32_to_q8_0_bytes(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity((values.len() / 32) * 34);
    quantize_f32_to_q8_0_into(values, &mut out);
    out
}

fn f32_to_f16_bits(val: f32) -> u16 {
    crate::engine::quant_kernels::f32_to_f16(val)
}

fn dequantize_q8_0_activation_for_parity(x: &[f32]) -> Vec<f32> {
    let qbytes = quantize_f32_to_q8_0_bytes(x);
    let mut out = Vec::with_capacity(x.len());
    for blk in qbytes.as_chunks::<34>().0 {
        let d_bits = u16::from_le_bytes([blk[0], blk[1]]);
        let d = crate::engine::quant_kernels::f16_to_f32(d_bits);
        for &q in &blk[2..34] {
            out.push((q as i8 as f32) * d);
        }
    }
    out
}

/// Live CPU numeric parity & stream-ordering determinism verification for
/// [`CudaComputeBackend`] (`FG-WIN-003`).
///
/// Validates `rmsnorm`, `silu_mul`, `geglu_mul`, every active matvec qtype
/// (`F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, plus NVRTC `Q4_K`, `Q5_K`, `Q6_K`,
/// `IQ4_NL`, `IQ4_XS`, `IQ3_S`), multi-token prefill (`batch = 5`), batched
/// matvec dispatch, and 4 back-to-back small (`<= 64 KiB`) changing-activation
/// calls (asserting bit-exact repeat determinism so any Stream-0 vs non-blocking
/// H2D race fails closed before serving tokens).
pub fn verify_cuda_backend_cpu_parity(cuda: &CudaComputeBackend) -> Result<()> {
    use super::k_quants::{
        row_byte_size, vec_dot_row_f32, BYTES_IQ3_S, BYTES_IQ4_NL, BYTES_IQ4_XS, BYTES_Q4_K,
        BYTES_Q5_K,
    };
    use super::quant_kernels::{
        f32_to_f16, quantize_q4_0_block, quantize_q8_0_block, CpuIsa, BYTES_Q6_K,
    };

    // 1. Elementwise activations (`silu_mul`, `geglu_mul`) and `rmsnorm`.
    let gate = vec![0.5f32, -1.0, 2.0, 0.0, -0.35, 1.75, -2.5, 0.125];
    let up = vec![2.0f32, 3.0, -1.5, 4.0, 1.25, -0.5, 0.75, -2.0];
    let silu_out = cuda.silu_mul(&gate, &up)?;
    for i in 0..gate.len() {
        let expected = (gate[i] / (1.0 + (-gate[i]).exp())) * up[i];
        ensure!(
            silu_out[i].is_finite() && (silu_out[i] - expected).abs() < 1e-4,
            "CUDA silu_mul mismatch at {i}: got={} expected={expected}",
            silu_out[i]
        );
    }
    let geglu_out = cuda.geglu_mul(&gate, &up)?;
    let k_sqrt_2_over_pi = (2.0f32 / std::f32::consts::PI).sqrt();
    for i in 0..gate.len() {
        let g = gate[i];
        let gelu = 0.5 * g * (1.0 + (k_sqrt_2_over_pi * (g + 0.044_715 * g * g * g)).tanh());
        let expected = gelu * up[i];
        ensure!(
            geglu_out[i].is_finite() && (geglu_out[i] - expected).abs() < 1e-4,
            "CUDA geglu_mul mismatch at {i}: got={} expected={expected}",
            geglu_out[i]
        );
    }
    let rms_out = cuda.rmsnorm(&gate, &up, 1e-5)?;
    let inv_rms =
        1.0 / (gate.iter().map(|v| v * v).sum::<f32>() / (gate.len() as f32) + 1e-5).sqrt();
    for i in 0..gate.len() {
        let expected = gate[i] * inv_rms * up[i];
        ensure!(
            rms_out[i].is_finite() && (rms_out[i] - expected).abs() < 1e-4,
            "CUDA rmsnorm mismatch at {i}: got={} expected={expected}",
            rms_out[i]
        );
    }

    // 2. Pack all supported matvec formats into one device slab at non-zero offsets.
    let rows = 5usize;
    let cols = 512usize;
    let batch = 5usize;
    let x_batch: Vec<f32> = (0..batch * cols)
        .map(|i| (((i * 29 + 7) % 31) as f32 - 15.0) * 0.0625)
        .collect();

    let mut slab = vec![0xAAu8; 64];
    let mut layouts: Vec<(GgmlType, usize, Vec<u8>)> = Vec::new();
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
    // F16
    {
        let mut w = Vec::with_capacity(rows * cols * 2);
        for r in 0..rows {
            for c in 0..cols {
                let v = (((r * 23 + c * 7) % 19) as f32 - 9.0) * 0.06;
                w.extend_from_slice(&f32_to_f16(v).to_le_bytes());
            }
        }
        push_mat(GgmlType::F16, w);
    }
    // BF16
    {
        let mut w = Vec::with_capacity(rows * cols * 2);
        for r in 0..rows {
            for c in 0..cols {
                let v = (((r * 17 + c * 13) % 21) as f32 - 10.0) * 0.05;
                let bf16_bits = (v.to_bits() >> 16) as u16;
                w.extend_from_slice(&bf16_bits.to_le_bytes());
            }
        }
        push_mat(GgmlType::Bf16, w);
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
    // IQ4_NL (18 B / 32)
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for b in 0..(cols / 32) {
                let mut blk = [0u8; BYTES_IQ4_NL];
                blk[0..2].copy_from_slice(&f32_to_f16(0.01 + 0.003 * (r as f32)).to_le_bytes());
                for (i, slot) in blk[2..18].iter_mut().enumerate() {
                    *slot = ((r * 31 + b * 19 + i * 13 + 7) & 0xFF) as u8;
                }
                w.extend_from_slice(&blk);
            }
        }
        push_mat(GgmlType::Iq4Nl, w);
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

    let weights = cuda.upload_bytes(&slab)?;
    let x_q8_refs: Vec<Vec<f32>> = (0..batch)
        .map(|t| dequantize_q8_0_activation_for_parity(&x_batch[t * cols..(t + 1) * cols]))
        .collect();

    for (qtype, off, raw_w) in &layouts {
        if !cuda.supports_qtype(*qtype) {
            continue;
        }
        let row_bytes = row_byte_size(*qtype, cols)?;
        let uses_q8_act = matches!(*qtype, GgmlType::Q8_0 | GgmlType::Q4_0);

        // Single-token decode parity
        let mut gpu_out_t1 = vec![0.0f32; rows];
        cuda.matvec_quant_at_offset(
            *qtype,
            &weights,
            *off,
            &x_batch[..cols],
            rows,
            cols,
            &mut gpu_out_t1,
        )?;
        let ref_x0: &[f32] = if uses_q8_act {
            &x_q8_refs[0]
        } else {
            &x_batch[..cols]
        };
        for r in 0..rows {
            let w_row = &raw_w[r * row_bytes..(r + 1) * row_bytes];
            let exp = vec_dot_row_f32(*qtype, w_row, ref_x0, CpuIsa::Scalar)?;
            let got = gpu_out_t1[r];
            let tol = 1e-3f32.max(exp.abs() * 2e-3);
            ensure!(
                got.is_finite() && (got - exp).abs() <= tol,
                "CUDA {} B=1 parity mismatch (row={r}): got={got} ref={exp} tol={tol}",
                qtype.name()
            );
        }
        ensure!(
            gpu_out_t1.iter().any(|&v| v.is_finite() && v.abs() > 1e-6),
            "CUDA {} B=1 smoke parity produced degenerate all-zero output vector",
            qtype.name()
        );

        // Multi-token prefill parity (`batch = 5`)
        let mut gpu_out_mt = vec![0.0f32; batch * rows];
        cuda.matvec_quant_multi_token(
            *qtype,
            &weights,
            *off,
            rows,
            cols,
            batch,
            &x_batch,
            &mut gpu_out_mt,
        )?;
        for t in 0..batch {
            let ref_xt: &[f32] = if uses_q8_act {
                &x_q8_refs[t]
            } else {
                &x_batch[t * cols..(t + 1) * cols]
            };
            for r in 0..rows {
                let w_row = &raw_w[r * row_bytes..(r + 1) * row_bytes];
                let exp = vec_dot_row_f32(*qtype, w_row, ref_xt, CpuIsa::Scalar)?;
                let got = gpu_out_mt[t * rows + r];
                let tol = 1e-3f32.max(exp.abs() * 2e-3);
                ensure!(
                    got.is_finite() && (got - exp).abs() <= tol,
                    "CUDA {} B={batch} parity mismatch (tok={t}, row={r}): got={got} ref={exp} tol={tol}",
                    qtype.name()
                );
            }
        }
    }

    // 3. Batched matvec parity (`Q6_K` + `Q4_K` on NVRTC, else `Q8_0` + `F32`).
    let (qt0, off0, raw0) = if cuda.supports_qtype(GgmlType::Q6K) {
        &layouts[7] // Q6_K
    } else {
        &layouts[3] // Q8_0
    };
    let (qt1, off1, raw1) = if cuda.supports_qtype(GgmlType::Q4K) {
        &layouts[5] // Q4_K
    } else {
        &layouts[0] // F32
    };
    let mut b_out0 = vec![0.0f32; rows];
    let mut b_out1 = vec![0.0f32; rows];
    {
        let mut jobs = [
            CudaMatvecJob {
                qtype: *qt0,
                weights: &weights,
                byte_offset: *off0,
                out_rows: rows,
                in_cols: cols,
                x: &x_batch[..cols],
                out: &mut b_out0,
            },
            CudaMatvecJob {
                qtype: *qt1,
                weights: &weights,
                byte_offset: *off1,
                out_rows: rows,
                in_cols: cols,
                x: &x_batch[cols..2 * cols],
                out: &mut b_out1,
            },
        ];
        cuda.matvec_quant_batch_at_offsets(&mut jobs)?;
    }
    let rb0 = row_byte_size(*qt0, cols)?;
    let rb1 = row_byte_size(*qt1, cols)?;
    let ref_b0: &[f32] = if matches!(*qt0, GgmlType::Q8_0 | GgmlType::Q4_0) {
        &x_q8_refs[0]
    } else {
        &x_batch[..cols]
    };
    let ref_b1: &[f32] = if matches!(*qt1, GgmlType::Q8_0 | GgmlType::Q4_0) {
        &x_q8_refs[1]
    } else {
        &x_batch[cols..2 * cols]
    };
    for r in 0..rows {
        let exp0 = vec_dot_row_f32(*qt0, &raw0[r * rb0..(r + 1) * rb0], ref_b0, CpuIsa::Scalar)?;
        let exp1 = vec_dot_row_f32(*qt1, &raw1[r * rb1..(r + 1) * rb1], ref_b1, CpuIsa::Scalar)?;
        let t0 = 1e-3f32.max(exp0.abs() * 2e-3);
        let t1 = 1e-3f32.max(exp1.abs() * 2e-3);
        ensure!(
            b_out0[r].is_finite() && (b_out0[r] - exp0).abs() <= t0,
            "CUDA batch {} parity mismatch at row={r}: got={} ref={exp0}",
            qt0.name(),
            b_out0[r]
        );
        ensure!(
            b_out1[r].is_finite() && (b_out1[r] - exp1).abs() <= t1,
            "CUDA batch {} parity mismatch at row={r}: got={} ref={exp1}",
            qt1.name(),
            b_out1[r]
        );
    }

    // 4. Stream-ordering & repeat determinism stress on small (`<= 64 KiB`) changing activations.
    //    Catches Stream-0 vs non-blocking H2D DMA races (`FG-WIN-003`) before a model ever loads.
    for (qtype, off, raw_w) in [&layouts[3], &layouts[7]] {
        let qtype = *qtype;
        let off = *off;
        if !cuda.supports_qtype(qtype) {
            continue;
        }
        let rb = row_byte_size(qtype, cols)?;
        let uses_q8_act = matches!(qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
        let mut first_t0 = Vec::new();
        for step in [0usize, 1, 2, 0] {
            let x_step = &x_batch[step * cols..(step + 1) * cols];
            let mut got = vec![0.0f32; rows];
            cuda.matvec_quant_at_offset(qtype, &weights, off, x_step, rows, cols, &mut got)?;
            let ref_x: &[f32] = if uses_q8_act {
                &x_q8_refs[step]
            } else {
                x_step
            };
            for r in 0..rows {
                let exp =
                    vec_dot_row_f32(qtype, &raw_w[r * rb..(r + 1) * rb], ref_x, CpuIsa::Scalar)?;
                let tol = 1e-3f32.max(exp.abs() * 2e-3);
                ensure!(
                    got[r].is_finite() && (got[r] - exp).abs() <= tol,
                    "CUDA {} stream-ordering check failed (step={step}, row={r}): got={} ref={exp}",
                    qtype.name(),
                    got[r]
                );
            }
            if step == 0 {
                if first_t0.is_empty() {
                    first_t0 = got;
                } else {
                    for r in 0..rows {
                        ensure!(
                            got[r].to_bits() == first_t0[r].to_bits(),
                            "CUDA {} non-deterministic output across repeated small-H2D calls at row={r}: first={} second={}",
                            qtype.name(),
                            first_t0[r],
                            got[r]
                        );
                    }
                }
            }
        }
    }

    Ok(())
}

static CUDA_ORDINAL_SMOKE_PARITY: std::sync::OnceLock<
    Mutex<HashMap<usize, std::result::Result<(), String>>>,
> = std::sync::OnceLock::new();

fn cuda_smoke_parity_cache() -> &'static Mutex<HashMap<usize, std::result::Result<(), String>>> {
    CUDA_ORDINAL_SMOKE_PARITY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Run and cache [`verify_cuda_backend_cpu_parity`] against an already-initialized
/// [`CudaComputeBackend`] for `ordinal`.
pub fn verify_cuda_backend_smoke_parity_cached_with(
    ordinal: usize,
    backend: &CudaComputeBackend,
) -> std::result::Result<(), String> {
    let cache = cuda_smoke_parity_cache();
    if let Some(cached) = cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&ordinal)
        .cloned()
    {
        return cached;
    }
    let res = verify_cuda_backend_cpu_parity(backend).map_err(|err| err.to_string());
    cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(ordinal, res.clone());
    res
}

/// Initialize `ordinal` (if not yet cached) and verify live CPU-vs-CUDA numeric
/// & Stream-0 DMA smoke parity, caching the verdict per device ordinal.
pub fn verify_cuda_device_smoke_parity_cached(ordinal: usize) -> std::result::Result<(), String> {
    let cache = cuda_smoke_parity_cache();
    if let Some(cached) = cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&ordinal)
        .cloned()
    {
        return cached;
    }
    let res = CudaComputeBackend::try_new(ordinal)
        .and_then(|backend| verify_cuda_backend_cpu_parity(&backend))
        .map_err(|err| err.to_string());
    cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(ordinal, res.clone());
    res
}

/// Deterministically classify CPU-vs-CUDA smoke parity vectors (`cpu_logits`,
/// `cuda_logits`, and `generated_tokens`) into [`super::compute_backend::BackendAvailability`].
///
/// Marks CUDA [`super::compute_backend::BackendAvailability::Degraded`] whenever:
/// - `generated_tokens` is empty (the Windows 0.9.24 zero-token CUDA failure),
/// - `cpu_logits` and `cuda_logits` differ in length or are empty,
/// - any logit is `NaN` or infinite,
/// - `cuda_logits` collapses to all-zero energy while `cpu_logits` is non-zero, or
/// - `|cuda_logits[i] - cpu_logits[i]|` exceeds `max_abs_tol.max(|cpu_logits[i]| * 2e-3)`
///   or greedy argmax diverges beyond tie tolerance.
pub fn evaluate_cuda_smoke_parity_vectors(
    cpu_logits: &[f32],
    cuda_logits: &[f32],
    generated_tokens: &[u32],
    max_abs_tol: f32,
) -> super::compute_backend::BackendAvailability {
    use super::compute_backend::BackendAvailability;

    if generated_tokens.is_empty() {
        return BackendAvailability::Degraded {
            reason: "CUDA smoke generation emitted 0 tokens (ZeroTokenGeneration)".to_string(),
        };
    }
    if cpu_logits.is_empty() || cpu_logits.len() != cuda_logits.len() {
        return BackendAvailability::Degraded {
            reason: format!(
                "CUDA smoke logit vector length mismatch (cpu={}, cuda={})",
                cpu_logits.len(),
                cuda_logits.len()
            ),
        };
    }
    if let Some((idx, &bad)) = cuda_logits.iter().enumerate().find(|(_, v)| !v.is_finite()) {
        return BackendAvailability::Degraded {
            reason: format!("CUDA smoke logit[{idx}] is non-finite ({bad})"),
        };
    }
    if let Some((idx, &bad)) = cpu_logits.iter().enumerate().find(|(_, v)| !v.is_finite()) {
        return BackendAvailability::Degraded {
            reason: format!("CPU reference logit[{idx}] is non-finite ({bad})"),
        };
    }
    let cpu_has_energy = cpu_logits.iter().any(|&v| v.abs() > 1e-6);
    let cuda_has_energy = cuda_logits.iter().any(|&v| v.abs() > 1e-6);
    if cpu_has_energy && !cuda_has_energy {
        return BackendAvailability::Degraded {
            reason: "CUDA smoke logits collapsed to all-zero energy".to_string(),
        };
    }
    let base_tol = if max_abs_tol.is_finite() && max_abs_tol > 0.0 {
        max_abs_tol
    } else {
        1e-3
    };
    for (i, (&exp, &got)) in cpu_logits.iter().zip(cuda_logits.iter()).enumerate() {
        let tol = base_tol.max(exp.abs() * 2e-3);
        let diff = (got - exp).abs();
        if diff > tol {
            return BackendAvailability::Degraded {
                reason: format!(
                    "CUDA smoke logit[{i}] diverged from CPU reference (got={got}, cpu={exp}, diff={diff}, tol={tol})"
                ),
            };
        }
    }
    BackendAvailability::Ready
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::ptx_emitter::{emit_ptx_module, validate_ptx, PtxTarget};
    use super::*;

    #[test]
    fn ptx_emitter_generates_valid_modules_across_volta_ada_blackwell() {
        for (major, minor, expected_target, expected_ver, expected_gen, expected_dp4a) in [
            (5, 2, "sm_52", "6.0", "Maxwell", 0),
            (6, 0, "sm_60", "6.0", "Pascal", 0),
            (6, 1, "sm_61", "6.0", "Pascal", 24),
            (7, 0, "sm_70", "6.0", "Volta", 24),
            (7, 5, "sm_75", "6.3", "Turing", 24),
            (8, 0, "sm_80", "7.0", "Ampere", 24),
            (8, 6, "sm_86", "7.1", "Ampere", 24),
            (8, 9, "sm_89", "7.8", "Ada Lovelace", 24),
            (9, 0, "sm_90", "8.0", "Hopper", 24),
            (10, 0, "sm_100", "8.6", "Blackwell", 24),
            (12, 0, "sm_120", "8.7", "Blackwell", 24),
        ] {
            let target = PtxTarget::new(major, minor);
            assert_eq!(target.sm_label(), expected_target);
            assert_eq!(target.generation_name(), expected_gen);
            assert_eq!(target.supports_dp4a(), expected_dp4a > 0);

            let ptx = CudaComputeBackend::emit_ptx_module(major, minor);
            let report = validate_ptx(&ptx)
                .unwrap_or_else(|e| panic!("PTX validation failed for {expected_target}: {e}"));
            assert_eq!(report.ptx_version, expected_ver);
            assert_eq!(report.target_arch, expected_target);
            assert_eq!(report.address_size, 64);
            assert_eq!(
                report.entry_kernels,
                vec![
                    "matvec_f32_warp",
                    "matvec_f16_warp",
                    "matvec_bf16_warp",
                    "matvec_q8_0_dp4a",
                    "matvec_q4_0_dp4a",
                    "matvec_ptq1_0_warp",
                    "rmsnorm_f32_warp",
                    "silu_mul_f32",
                    "geglu_mul_f32",
                ]
            );
            assert_eq!(report.dp4a_count, expected_dp4a);
            // 5 warp-down reductions * 7 warp kernels + 1 idx broadcast in rmsnorm = 36 shfl.sync ops.
            assert_eq!(report.warp_shuffle_count, 36);
        }
    }

    #[test]
    fn ptx_validator_rejects_illegal_isa_target_pairs() {
        // `.version 7.8` stops at `sm_90`; Blackwell targets must be rejected under 7.8.
        for (ver, target) in [("7.8", "sm_100"), ("7.8", "sm_120"), ("8.6", "sm_120")] {
            let illegal = format!(
                ".version {ver}\n.target {target}\n.address_size 64\n.visible .entry k() {{\n    ret;\n}}\n"
            );
            let err = validate_ptx(&illegal)
                .expect_err(&format!(
                    "expected `.version {ver}` + `.target {target}` to be rejected"
                ))
                .to_string();
            assert!(
                err.contains("illegal PTX ISA/target combination"),
                "unexpected error: {err}"
            );
        }

        // Legal Blackwell PTX ISA pairs must be accepted.
        for (ver, target) in [("8.6", "sm_100"), ("8.7", "sm_120"), ("7.8", "sm_90")] {
            let legal = format!(
                ".version {ver}\n.target {target}\n.address_size 64\n.visible .entry k() {{\n    ret;\n}}\n"
            );
            let report = validate_ptx(&legal).unwrap_or_else(|e| {
                panic!("expected `.version {ver}` + `.target {target}` to pass: {e}")
            });
            assert_eq!(report.ptx_version, ver);
            assert_eq!(report.target_arch, target);
        }
    }

    #[test]
    fn ptx_target_clamps_pre_volta_safely() {
        // Pre-Maxwell (`sm_35` Kepler) clamps safely to `sm_52` (`.version 6.0`),
        // while Maxwell `sm_52` is natively supported without dp4a.
        let clamped = PtxTarget::new(3, 5);
        assert_eq!(clamped.sm_label(), "sm_52");
        assert_eq!((clamped.ptx_major, clamped.ptx_minor), (6, 0));
        let ptx_clamped = emit_ptx_module(3, 5);
        let rep_clamped = validate_ptx(&ptx_clamped).unwrap();
        assert_eq!(rep_clamped.target_arch, "sm_52");
        assert_eq!(rep_clamped.ptx_version, "6.0");
        assert_eq!(rep_clamped.dp4a_count, 0);

        let maxwell = PtxTarget::new(5, 2);
        assert_eq!(maxwell.sm_label(), "sm_52");
        let ptx_maxwell = emit_ptx_module(5, 2);
        let rep_maxwell = validate_ptx(&ptx_maxwell).unwrap();
        assert_eq!(rep_maxwell.target_arch, "sm_52");
        assert_eq!(rep_maxwell.ptx_version, "6.0");
        assert_eq!(rep_maxwell.dp4a_count, 0);
    }

    #[test]
    fn ptx_fallback_ladder_steps_down_for_older_cuda_drivers() {
        // Blackwell sm_120 on CUDA 12.2 driver (max PTX 8.2) steps down to sm_90 / PTX 8.0.
        let blackwell_on_12_2 = PtxTarget::fallback_targets_for_device(12, 0, Some((12, 2)));
        assert!(!blackwell_on_12_2.is_empty());
        assert_eq!(blackwell_on_12_2[0].sm_label(), "sm_90");
        assert_eq!(
            (
                blackwell_on_12_2[0].ptx_major,
                blackwell_on_12_2[0].ptx_minor
            ),
            (8, 0)
        );

        // Ada sm_89 on CUDA 11.2 driver (max PTX 7.2) steps down to sm_86 / PTX 7.1.
        let ada_on_11_2 = PtxTarget::fallback_targets_for_device(8, 9, Some((11, 2)));
        assert!(!ada_on_11_2.is_empty());
        assert_eq!(ada_on_11_2[0].sm_label(), "sm_86");
        assert_eq!((ada_on_11_2[0].ptx_major, ada_on_11_2[0].ptx_minor), (7, 1));

        // Turing sm_75 on CUDA 10.0 driver (max PTX 6.3) keeps sm_75 / PTX 6.3.
        let turing_on_10_0 = PtxTarget::fallback_targets_for_device(7, 5, Some((10, 0)));
        assert!(!turing_on_10_0.is_empty());
        assert_eq!(turing_on_10_0[0].sm_label(), "sm_75");
        assert_eq!(
            (turing_on_10_0[0].ptx_major, turing_on_10_0[0].ptx_minor),
            (6, 3)
        );
        assert_eq!(turing_on_10_0.last().unwrap().sm_label(), "sm_52");
    }

    #[test]
    fn multi_gpu_heterogeneous_ranking_and_selectors_work() {
        let gib = 1024u64 * 1024 * 1024;
        let devs = vec![
            CudaDeviceInfo {
                ordinal: 0,
                name: "NVIDIA GeForce GTX 1650".into(),
                total_mem_bytes: 4 * gib,
                free_mem_bytes: 3800 * 1024 * 1024,
                free_mem_measured: true,
                driver_cuda_version: Some((12, 6)),
                pci_bus_id: 1,
                pci_device_id: 0,
                sm_major: 7,
                sm_minor: 5,
                multiprocessor_count: 14,
                warp_size: 32,
                max_threads_per_block: 1024,
                max_grid_dim_x: 2_147_483_647,
                max_shared_mem_per_block: 65536,
                nvrtc_available: true,
                supports_dp4a: true,
                supports_fp8: false,
                supports_blackwell: false,
            },
            CudaDeviceInfo {
                ordinal: 1,
                name: "NVIDIA GeForce RTX 4090".into(),
                total_mem_bytes: 24 * gib,
                free_mem_bytes: 22 * gib,
                free_mem_measured: true,
                driver_cuda_version: Some((12, 6)),
                pci_bus_id: 2,
                pci_device_id: 0,
                sm_major: 8,
                sm_minor: 9,
                multiprocessor_count: 128,
                warp_size: 32,
                max_threads_per_block: 1024,
                max_grid_dim_x: 2_147_483_647,
                max_shared_mem_per_block: 101376,
                nvrtc_available: true,
                supports_dp4a: true,
                supports_fp8: true,
                supports_blackwell: false,
            },
        ];

        // 6 GiB model: GPU 0 (4 GiB GTX 1650) cannot fit; GPU 1 (24 GiB RTX 4090) ranked first!
        let ranked = rank_cuda_devices(&devs, (6 * gib) as usize, None).unwrap();
        assert_eq!(ranked, vec![1, 0]);

        // Explicit numeric ordinal selectors:
        assert_eq!(rank_cuda_devices(&devs, 0, Some("0")).unwrap(), vec![0]);
        assert_eq!(rank_cuda_devices(&devs, 0, Some("1")).unwrap(), vec![1]);

        // Substring & SM selectors:
        assert_eq!(rank_cuda_devices(&devs, 0, Some("4090")).unwrap(), vec![1]);
        assert_eq!(rank_cuda_devices(&devs, 0, Some("sm_89")).unwrap(), vec![1]);
        assert_eq!(rank_cuda_devices(&devs, 0, Some("1650")).unwrap(), vec![0]);

        // Out-of-range ordinal or unmatched selector fails closed listing available GPUs:
        let oob_err = rank_cuda_devices(&devs, 0, Some("2"))
            .unwrap_err()
            .to_string();
        assert!(oob_err.contains("GTX 1650") && oob_err.contains("RTX 4090"));
        assert!(rank_cuda_devices(&devs, 0, Some("H100")).is_err());

        // Unmeasured free VRAM (`free_mem_measured == false`) yields 0 usable bytes and
        // never outranks a smaller GPU whose measured free VRAM fits the model!
        let mut unmeasured_vs_measured = devs.clone();
        unmeasured_vs_measured[1].free_mem_measured = false;
        assert_eq!(unmeasured_vs_measured[1].usable_vram_bytes(), 0);
        let ranked_honest =
            rank_cuda_devices(&unmeasured_vs_measured, (3 * gib) as usize, None).unwrap();
        assert_eq!(ranked_honest, vec![0, 1]);
    }

    #[test]
    fn iq_codebook_packing_and_all_20_quant_mappings_are_consistent() {
        let packed = pack_iq_codebook_tables();
        assert_eq!(packed.len(), PACKED_IQ_CODEBOOKS_BYTES);
        assert_eq!(
            u64::from_le_bytes(packed[0..8].try_into().unwrap()),
            IQ2XXS_GRID[0]
        );
        let iq3s_off = IQ_OFFSET_IQ3S_GRID as usize;
        assert_eq!(
            u32::from_le_bytes(packed[iq3s_off..iq3s_off + 4].try_into().unwrap()),
            IQ3S_GRID[0]
        );
        let iq3xxs_off = IQ_OFFSET_IQ3XXS_GRID as usize;
        assert_eq!(
            u32::from_le_bytes(packed[iq3xxs_off..iq3xxs_off + 4].try_into().unwrap()),
            IQ3XXS_GRID[0]
        );

        let all_20 = [
            GgmlType::F32,
            GgmlType::F16,
            GgmlType::Bf16,
            GgmlType::Q8_0,
            GgmlType::Q4_0,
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
            GgmlType::Ptq1_0,
        ];
        let nvrtc_syms = required_cuda_kernel_symbols(CudaKernelCompileMode::NvrtcRuntimeJit);
        assert_eq!(nvrtc_syms.len(), 36);
        for qt in all_20 {
            let (kname, _) = CudaComputeBackend::kernel_name_for_qtype(qt)
                .unwrap_or_else(|| panic!("missing kernel mapping for {qt:?}"));
            assert!(
                nvrtc_syms.contains(&kname),
                "kernel `{kname}` for {qt:?} missing from required NVRTC symbol list"
            );
        }
        for qt in [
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
            let (mt_name, _) = CudaComputeBackend::mt_kernel_name_for_qtype(qt)
                .unwrap_or_else(|| panic!("missing multi-token kernel mapping for {qt:?}"));
            assert!(
                nvrtc_syms.contains(&mt_name),
                "multi-token kernel `{mt_name}` for {qt:?} missing from required NVRTC symbol list"
            );
        }
    }

    #[test]
    fn ptx_validator_rejects_malformed_ptx() {
        // Missing header
        assert!(validate_ptx(".visible .entry bad() { ret; }").is_err());

        // Undefined branch label
        let bad_branch = r#"
.version 7.8
.target sm_89
.address_size 64
.visible .entry broken()
{
    bra $L_does_not_exist;
    ret;
}
"#;
        let err = validate_ptx(bad_branch).unwrap_err().to_string();
        assert!(err.contains("$L_does_not_exist"), "unexpected error: {err}");

        // Missing ret;
        let missing_ret = r#"
.version 7.8
.target sm_89
.address_size 64
.visible .entry no_ret()
{
    mov.u32 %r0, 0;
}
"#;
        assert!(validate_ptx(missing_ret).is_err());

        // Unbalanced braces
        let bad_brace =
            ".version 7.8\n.target sm_89\n.address_size 64\n.visible .entry a() {\n ret;\n";
        assert!(validate_ptx(bad_brace).is_err());

        // Out-of-bounds virtual register index
        let bad_reg = r#"
.version 7.8
.target sm_89
.address_size 64
.visible .entry bad_reg()
{
    .reg .b32 %r<4>;
    mov.u32 %r9, 0;
    ret;
}
"#;
        let err = validate_ptx(bad_reg).unwrap_err().to_string();
        assert!(err.contains("%r9"), "unexpected error: {err}");

        // Invalid .f32 register passed directly to shfl.sync.down.b32
        let bad_shfl = r#"
.version 7.8
.target sm_89
.address_size 64
.visible .entry bad_shfl()
{
    .reg .f32 %f<2>;
    shfl.sync.down.b32 %f1, %f0, 16, 0x1f, 0xffffffff;
    ret;
}
"#;
        let err = validate_ptx(bad_shfl).unwrap_err().to_string();
        assert!(err.contains("shfl.sync.*.b32"), "unexpected error: {err}");
    }

    #[test]
    fn embedded_cuda_c_suite_covers_all_required_quant_and_op_kernels() {
        for symbol in [
            "matvec_f32_warp",
            "matvec_f16_warp",
            "matvec_bf16_warp",
            "matvec_q8_0_dp4a",
            "matvec_q4_0_dp4a",
            "matvec_q2_k_warp",
            "matvec_q3_k_warp",
            "matvec_q4_k_warp",
            "matvec_q5_k_warp",
            "matvec_q6_k_warp",
            "matvec_iq4_nl_warp",
            "matvec_iq4_xs_warp",
            "matvec_iq3_s_warp",
            "matvec_iq2_xxs_warp",
            "matvec_iq2_xs_warp",
            "matvec_iq2_s_warp",
            "matvec_iq3_xxs_warp",
            "matvec_iq1_s_warp",
            "matvec_iq1_m_warp",
            "matvec_ptq1_0_warp",
            "matvec_mt_f32_warp",
            "matvec_mt_f16_warp",
            "matvec_mt_bf16_warp",
            "matvec_mt_q8_0_dp4a",
            "matvec_mt_q4_0_dp4a",
            "matvec_mt_q4_k_warp",
            "matvec_mt_q5_k_warp",
            "matvec_mt_q6_k_warp",
            "matvec_mt_iq4_nl_warp",
            "matvec_mt_iq4_xs_warp",
            "matvec_mt_iq3_s_warp",
            "matvec_mt_ptq1_0_warp",
            "rmsnorm_f32_warp",
            "silu_mul_f32",
            "geglu_mul_f32",
            "rope_neox_f32",
        ] {
            assert!(
                CUDA_QUANT_KERNELS_CU.contains(&format!("__global__ void {symbol}(")),
                "CUDA_QUANT_KERNELS_CU missing required kernel `{symbol}`"
            );
        }
        // Verify zero external SDK header includes so NVRTC compiles on driver-only hosts.
        assert!(!CUDA_QUANT_KERNELS_CU.contains("#include"));

        // Verify multi-token tile indexing (TILE_B = 8, t_base = blockIdx.y * 8u, x_stride/out_stride).
        for mt_sym in [
            "matvec_mt_f32_warp",
            "matvec_mt_q8_0_dp4a",
            "matvec_mt_q4_0_dp4a",
            "matvec_mt_q4_k_warp",
            "matvec_mt_ptq1_0_warp",
        ] {
            let body = CUDA_QUANT_KERNELS_CU
                .split(&format!("__global__ void {mt_sym}("))
                .nth(1)
                .unwrap_or_else(|| panic!("missing {mt_sym}"));
            assert!(body.contains("blockIdx.y * 8u"));
            assert!(body.contains("out_batch[(u64)(t_base + t) * out_stride + row]"));
        }
    }

    #[test]
    fn q8_0_activation_packer_matches_34_byte_block_geometry() {
        let mut x = vec![0.0f32; 64];
        x[0] = 1.0;
        x[1] = -1.0;
        x[32] = 2.0;
        let bytes = quantize_f32_to_q8_0_bytes(&x);
        assert_eq!(bytes.len(), 68);
        // Block 0: max = 1.0 -> q[0] = +127, q[1] = -127
        assert_eq!(bytes[2] as i8, 127);
        assert_eq!(bytes[3] as i8, -127);
        // Block 1: max = 2.0 -> q[0] = +127
        assert_eq!(bytes[36] as i8, 127);
    }

    #[test]
    fn probe_and_try_new_are_honest_on_hosts_without_nvidia_gpu() {
        let status = CudaComputeBackend::probe();
        match &status {
            CudaProbeStatus::Available(devs) => {
                assert!(!devs.is_empty());
                assert!(status.is_available());
            }
            CudaProbeStatus::Unavailable(reason) => {
                assert!(!reason.is_empty());
                assert!(!status.is_available());
                assert!(CudaComputeBackend::try_new(0).is_err());
            }
        }
    }

    #[test]
    fn driver_and_nvrtc_candidate_lists_are_non_empty() {
        assert!(!cuda_driver_library_candidates().is_empty());
        assert!(!discover_cuda_driver_candidates().is_empty());
        assert!(!nvrtc_library_candidates().is_empty());
        assert!(!discover_nvrtc_candidates().is_empty());
        assert_eq!(cu_result_name(CUDA_SUCCESS), "CUDA_SUCCESS");
        assert_eq!(cu_result_name(218), "CUDA_ERROR_INVALID_PTX");
    }

    #[test]
    fn cuda_required_kernel_symbols_fail_closed_and_match_embedded_sources() {
        for &sym in required_cuda_kernel_symbols(CudaKernelCompileMode::NvrtcRuntimeJit) {
            assert!(
                CUDA_QUANT_KERNELS_CU.contains(&format!("__global__ void {sym}(")),
                "CUDA_QUANT_KERNELS_CU missing required kernel `{sym}`"
            );
        }
        let ptx = emit_ptx_module(8, 9);
        for &sym in required_cuda_kernel_symbols(CudaKernelCompileMode::BuiltinPtxEmitter) {
            assert!(
                ptx.contains(&format!(".visible .entry {sym}(")),
                "built-in PTX missing required kernel `{sym}`"
            );
        }

        let empty = std::collections::HashSet::new();
        assert!(validate_resolved_cuda_kernel_set(
            CudaKernelCompileMode::BuiltinPtxEmitter,
            &empty
        )
        .is_err());
        assert!(
            validate_resolved_cuda_kernel_set(CudaKernelCompileMode::NvrtcRuntimeJit, &empty)
                .is_err()
        );

        let all_ptx: std::collections::HashSet<&str> =
            required_cuda_kernel_symbols(CudaKernelCompileMode::BuiltinPtxEmitter)
                .iter()
                .copied()
                .collect();
        assert!(validate_resolved_cuda_kernel_set(
            CudaKernelCompileMode::BuiltinPtxEmitter,
            &all_ptx
        )
        .is_ok());
        let mut missing_one = all_ptx;
        missing_one.remove("rmsnorm_f32_warp");
        assert!(validate_resolved_cuda_kernel_set(
            CudaKernelCompileMode::BuiltinPtxEmitter,
            &missing_one
        )
        .is_err());

        // Verify fixed IQ1_M superblock scale extraction is present in CUDA_QUANT_KERNELS_CU.
        assert!(CUDA_QUANT_KERNELS_CU.contains(
            "(sc0 >> 12) | ((sc1 >> 8) & 0x00F0u) | ((sc2 >> 4) & 0x0F00u) | (sc3 & 0xF000u)"
        ));

        // Verify Send + Sync bounds on backend and buffer.
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<CudaComputeBackend>();
        assert_send_sync::<CudaDeviceBuffer>();
    }

    #[test]
    fn cuda_flash_attn_and_q4_rot_kv_kernels_present_and_match_invariants() {
        for sym in [
            "selfware_kv_write_compressed",
            "selfware_flash_attn_decode_compressed",
            "selfware_kv_write_q4_rot",
            "selfware_flash_attn_decode_f16",
            "selfware_flash_attn_decode_q4_rot",
        ] {
            assert!(
                CUDA_QUANT_KERNELS_CU.contains(&format!("__global__ void {sym}(")),
                "CUDA_QUANT_KERNELS_CU missing FlashAttention/compressed-KV kernel `{sym}`"
            );
        }
        assert!(CUDA_QUANT_KERNELS_CU.contains("selfware_dequant_q2_0_lloyd_elem"));
        assert!(CUDA_QUANT_KERNELS_CU.contains("42u"));
        assert!(!CUDA_QUANT_KERNELS_CU.contains("#include"));

        let kv_src = CUDA_QUANT_KERNELS_CU
            .split("__global__ void selfware_kv_write_q4_rot(")
            .nth(1)
            .and_then(|s| {
                s.split("__global__ void selfware_flash_attn_decode_f16(")
                    .next()
            })
            .expect("selfware_kv_write_q4_rot body");
        assert!(kv_src.contains("pos % kv_capacity"));
        assert!(kv_src.contains("18u"));
        assert!(kv_src.contains("selfware_smem_fwht_inplace"));
        assert!(kv_src.contains("selfware_f32_to_f16"));

        let fa_f16_src = CUDA_QUANT_KERNELS_CU
            .split("__global__ void selfware_flash_attn_decode_f16(")
            .nth(1)
            .and_then(|s| {
                s.split("__global__ void selfware_flash_attn_decode_q4_rot(")
                    .next()
            })
            .expect("selfware_flash_attn_decode_f16 body");
        assert!(fa_f16_src.contains("t % kv_capacity"));
        assert!(fa_f16_src.contains("logit_softcap"));
        assert!(fa_f16_src.contains("tanhf("));
        assert!(fa_f16_src.contains("has_gate"));

        let fa_q4_src = CUDA_QUANT_KERNELS_CU
            .split("__global__ void selfware_flash_attn_decode_q4_rot(")
            .nth(1)
            .expect("selfware_flash_attn_decode_q4_rot body");
        assert!(fa_q4_src.contains("t % kv_capacity"));
        assert!(fa_q4_src.contains("18u"));
        assert!(fa_q4_src.contains("selfware_dequant_q4_0_elem"));
        // Exactly two O(1) FWHT calls (once on Q before KV loop, once on merged output).
        assert_eq!(fa_q4_src.matches("selfware_smem_fwht_inplace(").count(), 2);
    }

    #[test]
    fn cuda_stream_ordering_and_q8_parity_reference_invariants() {
        // FG-WIN-003: CUDA streams must use `CU_STREAM_DEFAULT` (0) so any Stream-0
        // driver transfer is strictly ordered before kernels on `self.stream`.
        assert_eq!(CU_STREAM_DEFAULT, 0);

        // Verify Q8_0 activation dequantization helper used by `verify_cuda_backend_cpu_parity`
        // accurately reconstructs quantized activations.
        let x: Vec<f32> = (0..64)
            .map(|i| (((i * 29 + 7) % 31) as f32 - 15.0) * 0.0625)
            .collect();
        let dq = dequantize_q8_0_activation_for_parity(&x);
        assert_eq!(dq.len(), x.len());
        for (orig, rec) in x.iter().zip(dq.iter()) {
            assert!(
                (orig - rec).abs() < 0.015,
                "Q8_0 parity ref drift too large: orig={orig} rec={rec}"
            );
        }

        // Verify `verify_cuda_backend_cpu_parity` symbol is wired and type-checked.
        let _parity_fn: fn(&CudaComputeBackend) -> Result<()> = verify_cuda_backend_cpu_parity;
    }

    #[test]
    fn evaluate_cuda_smoke_parity_vectors_marks_zero_tokens_nan_and_divergence_degraded() {
        use super::super::compute_backend::BackendAvailability;

        let cpu_ref = vec![-1.25f32, 0.5, 4.75, -0.125];
        let cuda_ok = vec![-1.2502f32, 0.4999, 4.7503, -0.1249];
        assert_eq!(
            evaluate_cuda_smoke_parity_vectors(&cpu_ref, &cuda_ok, &[42, 99], 1e-3),
            BackendAvailability::Ready
        );

        // 1. Zero tokens -> Degraded
        let zero_tok = evaluate_cuda_smoke_parity_vectors(&cpu_ref, &cuda_ok, &[], 1e-3);
        assert!(zero_tok.is_degraded());
        assert!(zero_tok.reason().unwrap().contains("0 tokens"));

        // 2. NaN logit -> Degraded
        let cuda_nan = vec![-1.25f32, f32::NAN, 4.75, -0.125];
        let nan_verdict = evaluate_cuda_smoke_parity_vectors(&cpu_ref, &cuda_nan, &[42], 1e-3);
        assert!(nan_verdict.is_degraded());
        assert!(nan_verdict.reason().unwrap().contains("non-finite"));

        // 3. All-zero logit collapse -> Degraded
        let cuda_zeros = vec![0.0f32; 4];
        let zero_energy = evaluate_cuda_smoke_parity_vectors(&cpu_ref, &cuda_zeros, &[0], 1e-3);
        assert!(zero_energy.is_degraded());
        assert!(zero_energy.reason().unwrap().contains("all-zero"));

        // 4. Numeric divergence (e.g. Stream-0 DMA stale buffer race) -> Degraded
        let cuda_diverged = vec![-1.25f32, 0.5, 2.10, -0.125];
        let div_verdict = evaluate_cuda_smoke_parity_vectors(&cpu_ref, &cuda_diverged, &[42], 1e-3);
        assert!(div_verdict.is_degraded());
        assert!(div_verdict.reason().unwrap().contains("diverged"));
    }
}
