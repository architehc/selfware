//! Lean mobile-native hardware capability probe (zero `sysinfo` / `crate::boot` deps).
//!
//! Supplies [`MobileThermalLevel`], [`HardwareProfile`], [`ios_available_memory_mb`],
//! [`probe_hardware`], and [`mobile_recommended_context_and_kv`] required by the
//! unmodified pure-Rust `native_gemma3`, `native_lfm3`, `quant_kernels`, and
//! `k_quants` modules.

use serde::{Deserialize, Serialize};

use super::kv_cache::KvPrecision;
use crate::privacy::find_pinned_model;

/// Cross-platform mobile thermal pressure classification mapping Apple
/// `NSProcessInfoThermalState` and Android `PowerManager.THERMAL_STATUS_*`
/// into four uniform tiers for context-window and P-core throttling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MobileThermalLevel {
    /// Normal operating temperature.
    #[default]
    Nominal,
    /// Slightly elevated temperature; full burst remains safe.
    Fair,
    /// Elevated thermal pressure; halve context cap and throttle P-core workers.
    Serious,
    /// Critical thermal pressure; restrict to minimal context and 1 worker thread.
    Critical,
}

/// Lean hardware memory & CPU profile queried by the pure-Rust GGUF engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    /// Total physical RAM in MiB.
    #[serde(default)]
    pub ram_total_mb: u64,
    /// Available RAM headroom in MiB (iOS Jetsam / host estimate).
    #[serde(default)]
    pub ram_available_mb: u64,
    /// Whether `ram_available_mb` was measured directly from the OS (`true` on iOS Jetsam).
    #[serde(default)]
    pub ram_available_measured: bool,
    /// Logical CPU core count.
    #[serde(default)]
    pub cpu_cores: usize,
    /// Active mobile thermal level.
    #[serde(default)]
    pub thermal_level: MobileThermalLevel,
}

impl HardwareProfile {
    /// Deserialize a [`HardwareProfile`] from JSON (used by shared `kv_cache` tests).
    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }
}

/// Query live iOS Jetsam per-process available memory headroom in MiB via
/// Apple's `<os/proc.h>` `os_proc_available_memory()` (iOS 13+).
///
/// Returns `None` on non-iOS targets or if the runtime reports `0` bytes.
pub fn ios_available_memory_mb() -> Option<u64> {
    #[cfg(target_os = "ios")]
    {
        extern "C" {
            fn os_proc_available_memory() -> usize;
        }
        // SAFETY: `os_proc_available_memory()` is a thread-safe libSystem C query
        // available on iOS 13+ returning remaining bytes before Jetsam termination.
        let bytes = unsafe { os_proc_available_memory() };
        if bytes == 0 {
            None
        } else {
            Some((bytes as u64) / (1024 * 1024))
        }
    }
    #[cfg(not(target_os = "ios"))]
    {
        None
    }
}

/// Probe host RAM and CPU capabilities without `sysinfo` or desktop dependencies.
pub fn probe_hardware() -> HardwareProfile {
    let cpu_cores = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4);
    let ram_total_mb = detect_total_ram_mb().unwrap_or(8_192);

    if let Some(ios_avail) = ios_available_memory_mb() {
        return HardwareProfile {
            ram_total_mb,
            ram_available_mb: ios_avail,
            ram_available_measured: true,
            cpu_cores,
            thermal_level: MobileThermalLevel::Nominal,
        };
    }

    let measured_avail = detect_available_ram_mb();
    let ram_available_mb = measured_avail.unwrap_or(0);
    let ram_available_measured = measured_avail.is_some();

    HardwareProfile {
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
        cpu_cores,
        thermal_level: MobileThermalLevel::Nominal,
    }
}

/// Recommend a safe mobile `(context_length, KvPrecision)` pair given measured
/// available memory in MiB, target `model_id`, and live [`MobileThermalLevel`].
pub fn mobile_recommended_context_and_kv(
    available_ram_mb: u64,
    model_id: &str,
    thermal: MobileThermalLevel,
) -> (usize, KvPrecision) {
    let spec_weight_mb = find_pinned_model(model_id)
        .map(|s| s.size_bytes.div_ceil(1024 * 1024))
        .unwrap_or(0);

    let mut base_ctx = if available_ram_mb <= 2_048 {
        4_096
    } else if available_ram_mb <= 4_096 {
        8_192
    } else if available_ram_mb <= 8_192 {
        16_384
    } else {
        32_768
    };

    if spec_weight_mb > 0 && spec_weight_mb >= available_ram_mb {
        base_ctx = base_ctx.min(4_096);
    }

    let ctx = match thermal {
        MobileThermalLevel::Nominal | MobileThermalLevel::Fair => base_ctx,
        MobileThermalLevel::Serious | MobileThermalLevel::Critical => (base_ctx / 2).max(2_048),
    };

    let kv = if available_ram_mb <= 16_384
        || matches!(
            thermal,
            MobileThermalLevel::Serious | MobileThermalLevel::Critical
        ) {
        KvPrecision::RotatedQ4_0
    } else {
        let headroom_mb = available_ram_mb.saturating_sub(spec_weight_mb);
        if available_ram_mb >= 24_576 && headroom_mb >= 8_192 {
            KvPrecision::F16
        } else if headroom_mb >= 2_048 {
            KvPrecision::Q8_0
        } else {
            KvPrecision::RotatedQ4_0
        }
    };

    (ctx, kv)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn detect_total_ram_mb() -> Option<u64> {
    let mut mem_bytes: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    let mut mib = [libc::CTL_HW, libc::HW_MEMSIZE];
    // SAFETY: `mib` has 2 valid `c_int` entries and `mem_bytes` matches `size`.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut mem_bytes as *mut u64).cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && mem_bytes > 0 {
        Some(mem_bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
fn detect_total_ram_mb() -> Option<u64> {
    // SAFETY: `sysconf` is thread-safe for `_SC_PHYS_PAGES` and `_SC_PAGESIZE`.
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if pages > 0 && page_size > 0 {
        let bytes = (pages as u64).saturating_mul(page_size as u64);
        Some(bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct WinMemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[cfg(target_os = "windows")]
fn query_windows_memory_mb() -> Option<(u64, u64)> {
    extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut WinMemoryStatusEx) -> i32;
    }
    let mut stat = WinMemoryStatusEx {
        dw_length: std::mem::size_of::<WinMemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    // SAFETY: `stat.dw_length` is initialized to the exact struct size expected by kernel32.
    let ok = unsafe { GlobalMemoryStatusEx(&mut stat) };
    if ok != 0 && stat.ull_total_phys > 0 {
        Some((
            stat.ull_total_phys / (1024 * 1024),
            stat.ull_avail_phys / (1024 * 1024),
        ))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn detect_total_ram_mb() -> Option<u64> {
    query_windows_memory_mb().map(|(total, _)| total)
}

#[cfg(not(any(unix, target_os = "windows")))]
fn detect_total_ram_mb() -> Option<u64> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn detect_available_ram_mb() -> Option<u64> {
    let content = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn detect_available_ram_mb() -> Option<u64> {
    extern "C" {
        static mach_task_self_: libc::mach_port_t;
        fn mach_host_self() -> libc::mach_port_t;
        fn mach_port_deallocate(
            task: libc::mach_port_t,
            name: libc::mach_port_t,
        ) -> libc::kern_return_t;
    }
    // SAFETY: Queries Mach `HOST_VM_INFO64` via libSystem and releases the `mach_host_self()` port right.
    unsafe {
        let host = mach_host_self();
        let mut stats: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let kr = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            (&mut stats as *mut libc::vm_statistics64).cast::<libc::integer_t>(),
            &mut count,
        );
        let _ = mach_port_deallocate(mach_task_self_, host);
        if kr != libc::KERN_SUCCESS {
            return None;
        }
        #[allow(deprecated)]
        let page_bytes = (libc::vm_page_size as u64).max(4096);
        let reclaimable_pages =
            u64::from(stats.free_count).saturating_add(u64::from(stats.inactive_count));
        Some(reclaimable_pages.saturating_mul(page_bytes) / (1024 * 1024))
    }
}

#[cfg(target_os = "windows")]
fn detect_available_ram_mb() -> Option<u64> {
    query_windows_memory_mb().map(|(_, avail)| avail)
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "windows"
)))]
fn detect_available_ram_mb() -> Option<u64> {
    None
}
