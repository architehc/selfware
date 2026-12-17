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

/// GPU hardware vendor discovered by [`probe_hardware`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GpuVendor {
    /// Apple Silicon / iOS unified Metal GPU.
    Apple,
    /// NVIDIA GPU.
    Nvidia,
    /// AMD GPU.
    Amd,
    /// Intel GPU.
    Intel,
    /// Qualcomm Adreno mobile GPU.
    Qualcomm,
    /// ARM Mali / Immortalis mobile GPU.
    Arm,
    /// Unrecognized vendor.
    #[default]
    Unknown,
}

/// Measured GPU device descriptor discovered by [`probe_hardware`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuDevice {
    /// Hardware vendor.
    #[serde(default)]
    pub vendor: GpuVendor,
    /// Device marketing or driver string.
    #[serde(default)]
    pub name: String,
    /// Total addressable GPU memory in MiB (`0` if unmeasured).
    #[serde(default)]
    pub vram_total_mb: u64,
    /// Measured free GPU memory in MiB (`0` when `vram_free_measured == false`).
    #[serde(default)]
    pub vram_free_mb: u64,
    /// True ONLY when free GPU memory was read from `iogpu.wired_limit_mb` + free RAM, Jetsam, or driver telemetry.
    #[serde(default)]
    pub vram_free_measured: bool,
    /// True for unified-memory architectures (Apple Silicon, mobile SoCs).
    #[serde(default)]
    pub unified_memory: bool,
    /// Optional architecture slug.
    #[serde(default)]
    pub arch_tag: Option<String>,
    /// True when verified Apple Metal compute device + pipelines are available.
    #[serde(default)]
    pub supports_metal: bool,
    /// True when verified hardware Vulkan compute device is available.
    #[serde(default)]
    pub supports_vulkan: bool,
}

/// Lean hardware memory, GPU & CPU profile queried by the pure-Rust GGUF engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    /// Total physical RAM in MiB (`0` when unmeasured).
    #[serde(default)]
    pub ram_total_mb: u64,
    /// Available RAM headroom in MiB (`0` when `ram_available_measured == false`).
    #[serde(default)]
    pub ram_available_mb: u64,
    /// Whether `ram_available_mb` was measured directly from the OS (`true` on iOS Jetsam / `/proc/meminfo` / `HOST_VM_INFO64`).
    #[serde(default)]
    pub ram_available_measured: bool,
    /// Logical CPU core count.
    #[serde(default)]
    pub cpu_cores: usize,
    /// Active mobile thermal level.
    #[serde(default)]
    pub thermal_level: MobileThermalLevel,
    /// Whether `thermal_level` was read from an actual OS thermal sensor bridge.
    #[serde(default)]
    pub thermal_measured: bool,
    /// Whether OS low-power / battery-saver mode was read from an OS power bridge.
    #[serde(default)]
    pub low_power_measured: bool,
    /// Discovered hardware GPUs (Metal / Vulkan compute devices).
    #[serde(default)]
    pub gpus: Vec<GpuDevice>,
    /// Measured Apple Metal wired limit or iOS Jetsam cap in MiB (`None` when unread).
    #[serde(default)]
    pub metal_working_set_mb: Option<u64>,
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

/// Probe host RAM, GPU, and CPU capabilities without `sysinfo` or desktop dependencies.
pub fn probe_hardware() -> HardwareProfile {
    let cpu_cores = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    let ram_total_mb = detect_total_ram_mb().unwrap_or(0);

    let (ram_available_mb, ram_available_measured) =
        if let Some(ios_avail) = ios_available_memory_mb() {
            (ios_avail, true)
        } else if let Some(avail) = detect_available_ram_mb() {
            (avail, true)
        } else {
            (0, false)
        };

    let mut gpus = Vec::new();
    let mut metal_working_set_mb = None;
    if super::gpu_metal::MetalComputeBackend::is_available() {
        probe_apple_silicon(
            &mut gpus,
            &mut metal_working_set_mb,
            std::env::consts::ARCH,
            ram_total_mb,
            ram_available_mb,
            ram_available_measured,
        );
    }

    if let super::gpu_vulkan::VulkanProbeStatus::Available(devs) =
        super::gpu_vulkan::VulkanComputeBackend::probe()
    {
        for vk_dev in devs {
            if !vk_dev.supports_selfware_compute(false) {
                continue;
            }
            let vk_vram_mb = vk_dev.device_local_memory_bytes / (1024 * 1024);
            let vendor = match vk_dev.vendor_id {
                0x10DE => GpuVendor::Nvidia,
                0x1002 => GpuVendor::Amd,
                0x8086 => GpuVendor::Intel,
                0x106B => GpuVendor::Apple,
                0x5143 => GpuVendor::Qualcomm,
                0x13B5 => GpuVendor::Arm,
                _ => GpuVendor::Unknown,
            };
            if let Some(existing) = gpus.iter_mut().find(|g| g.vendor == vendor) {
                existing.supports_vulkan = true;
                if existing.vram_total_mb == 0 && vk_vram_mb > 0 {
                    existing.vram_total_mb = vk_vram_mb;
                }
            } else {
                gpus.push(GpuDevice {
                    vendor,
                    name: vk_dev.name,
                    vram_total_mb: vk_vram_mb,
                    vram_free_mb: 0,
                    vram_free_measured: false,
                    unified_memory: vk_dev.device_type == 1 && vk_dev.unified_memory,
                    arch_tag: None,
                    supports_metal: false,
                    supports_vulkan: true,
                });
            }
        }
    }

    HardwareProfile {
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
        cpu_cores,
        thermal_level: MobileThermalLevel::Nominal,
        thermal_measured: false,
        low_power_measured: false,
        gpus,
        metal_working_set_mb,
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn query_macos_iogpu_wired_limit_mb() -> Option<u64> {
    let sysctl_override = (|| -> Option<u64> {
        let mut raw = [0u8; 8];
        let mut size = raw.len();
        // SAFETY: NUL-terminated static sysctl name and valid 8-byte output buffer + length pointer.
        let rc = unsafe {
            libc::sysctlbyname(
                c"iogpu.wired_limit_mb".as_ptr(),
                raw.as_mut_ptr().cast::<libc::c_void>(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return None;
        }
        let val = match size {
            4 => u64::from(u32::from_ne_bytes([raw[0], raw[1], raw[2], raw[3]])),
            8 => u64::from_ne_bytes(raw),
            _ => return None,
        };
        (val > 0).then_some(val)
    })();
    let metal_ws = super::gpu_metal::MetalComputeBackend::probe_recommended_working_set_mb();
    match (sysctl_override, metal_ws) {
        (Some(s), Some(m)) => Some(s.min(m)),
        (Some(s), None) | (None, Some(s)) => Some(s),
        (None, None) => None,
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn query_macos_iogpu_wired_limit_mb() -> Option<u64> {
    None
}

fn probe_apple_silicon_with_limits(
    os: &str,
    arch: &str,
    gpus: &mut Vec<GpuDevice>,
    metal_working_set_mb: &mut Option<u64>,
    cpu_brand: &str,
    ram_total_mb: u64,
    ram_available_mb: u64,
    ram_available_measured: bool,
    macos_wired_limit_mb: Option<u64>,
    ios_jetsam_limit_mb: Option<u64>,
) {
    if os == "macos" && arch == "aarch64" {
        let wired_limit = macos_wired_limit_mb.filter(|&m| m > 0).map(|m| {
            if ram_total_mb > 0 {
                m.min(ram_total_mb)
            } else {
                m
            }
        });
        *metal_working_set_mb = wired_limit;
        let (free_mb, free_measured) = match wired_limit {
            Some(limit_mb) if ram_available_measured => (limit_mb.min(ram_available_mb), true),
            _ => (0, false),
        };
        let tag = cpu_brand.to_ascii_lowercase().replace(' ', "-");
        gpus.push(GpuDevice {
            vendor: GpuVendor::Apple,
            name: format!("{cpu_brand} (Apple Metal)"),
            vram_total_mb: ram_total_mb,
            vram_free_mb: free_mb,
            vram_free_measured: free_measured,
            unified_memory: true,
            arch_tag: Some(tag),
            supports_metal: true,
            supports_vulkan: false,
        });
    } else if os == "ios" && arch == "aarch64" {
        let jetsam_limit = ios_jetsam_limit_mb.filter(|&m| m > 0).map(|m| {
            if ram_total_mb > 0 {
                m.min(ram_total_mb)
            } else {
                m
            }
        });
        *metal_working_set_mb = jetsam_limit;
        let (free_mb, free_measured) = match jetsam_limit {
            Some(limit_mb) if ram_available_measured => (limit_mb.min(ram_available_mb), true),
            _ => (0, false),
        };
        let tag = cpu_brand.to_ascii_lowercase().replace(' ', "-");
        gpus.push(GpuDevice {
            vendor: GpuVendor::Apple,
            name: format!("{cpu_brand} (Apple Metal iOS)"),
            vram_total_mb: ram_total_mb,
            vram_free_mb: free_mb,
            vram_free_measured: free_measured,
            unified_memory: true,
            arch_tag: Some(tag),
            supports_metal: true,
            supports_vulkan: false,
        });
    }
}

fn probe_apple_silicon(
    gpus: &mut Vec<GpuDevice>,
    metal_working_set_mb: &mut Option<u64>,
    cpu_brand: &str,
    ram_total_mb: u64,
    ram_available_mb: u64,
    ram_available_measured: bool,
) {
    let macos_wired = if std::env::consts::OS == "macos" && std::env::consts::ARCH == "aarch64" {
        query_macos_iogpu_wired_limit_mb()
    } else {
        None
    };
    let ios_jetsam = if std::env::consts::OS == "ios" && std::env::consts::ARCH == "aarch64" {
        ios_available_memory_mb()
    } else {
        None
    };
    probe_apple_silicon_with_limits(
        std::env::consts::OS,
        std::env::consts::ARCH,
        gpus,
        metal_working_set_mb,
        cpu_brand,
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
        macos_wired,
        ios_jetsam,
    );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_apple_silicon_and_ios_missing_wired_or_jetsam_keep_vram_free_unmeasured() {
        let mut gpus = Vec::new();
        let mut working_set = Some(123);
        probe_apple_silicon_with_limits(
            "macos",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple M2",
            16_384,
            10_000,
            true,
            None,
            None,
        );
        assert_eq!(working_set, None);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);

        gpus.clear();
        probe_apple_silicon_with_limits(
            "macos",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple M2",
            16_384,
            10_000,
            false,
            Some(12_288),
            None,
        );
        assert_eq!(working_set, Some(12_288));
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);

        gpus.clear();
        probe_apple_silicon_with_limits(
            "ios",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple A17 Pro",
            8_192,
            4_000,
            true,
            None,
            None,
        );
        assert_eq!(working_set, None);
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);

        gpus.clear();
        probe_apple_silicon_with_limits(
            "ios",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple A17 Pro",
            8_192,
            5_000,
            true,
            None,
            Some(3_400),
        );
        assert_eq!(working_set, Some(3_400));
        assert_eq!(gpus[0].vram_free_mb, 3_400);
        assert!(gpus[0].vram_free_measured);
    }
}
