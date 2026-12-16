//! GPU resource management

use crate::config::GpuConfig;
use crate::errors::{ResourceError, SelfwareError};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use tracing::{debug, info, warn};

/// GPU manager for monitoring and controlling GPU resources
pub struct GpuManager {
    config: GpuConfig,
    nvml: Option<nvml_wrapper::Nvml>,
    devices: Vec<GpuDevice>,
    throttled: AtomicU32,
}

/// GPU device information
#[derive(Debug, Clone)]
pub struct GpuDevice {
    pub index: u32,
    pub uuid: String,
    pub name: String,
    pub memory_total: u64,
    pub memory_allocated: Arc<AtomicU64>,
}

/// GPU usage statistics
#[derive(Debug, Clone, Default)]
pub struct GpuUsage {
    pub memory_used: u64,
    pub memory_total: u64,
    pub utilization: f32,
    pub temperature: u32,
    pub power_draw: f32,
}

impl GpuUsage {
    /// True only when NVML reported a positive GPU memory capacity (distinguishing
    /// real GPU measurements from an absent-NVML `GpuUsage::default()`).
    pub fn is_measured(&self) -> bool {
        self.memory_total > 0
    }
}

/// Quantization level for model compression
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum QuantizationLevel {
    None, // Full precision (FP16/FP32)
    FP8,  // 8-bit floating point
    Int8, // 8-bit integer
    Int4, // 4-bit integer
}

impl GpuManager {
    /// Create a new GPU manager
    pub async fn new(config: &GpuConfig) -> Result<Self, SelfwareError> {
        let nvml = nvml_wrapper::Nvml::init().ok();
        let mut devices = Vec::new();

        if let Some(ref nvml) = nvml {
            match nvml.device_count() {
                Ok(count) => {
                    for i in 0..count {
                        match nvml.device_by_index(i) {
                            Ok(device) => {
                                // Get device info with proper error handling
                                let uuid = match device.uuid() {
                                    Ok(u) => u,
                                    Err(e) => {
                                        warn!(index = i, error = %e, "Failed to get GPU UUID");
                                        format!("unknown-{}", i)
                                    }
                                };
                                let name = match device.name() {
                                    Ok(n) => n,
                                    Err(e) => {
                                        warn!(index = i, error = %e, "Failed to get GPU name");
                                        format!("Unknown GPU {}", i)
                                    }
                                };

                                // Try to get memory info - skip device if we can't
                                let memory_total = match device.memory_info() {
                                    Ok(mem) => mem.total,
                                    Err(e) => {
                                        warn!(index = i, error = %e, "Failed to get GPU memory info, skipping device");
                                        continue;
                                    }
                                };

                                devices.push(GpuDevice {
                                    index: i,
                                    uuid,
                                    name: name.clone(),
                                    memory_total,
                                    memory_allocated: Arc::new(AtomicU64::new(0)),
                                });

                                info!(
                                    index = i,
                                    name = %name,
                                    memory_gb = memory_total / 1_000_000_000,
                                    "GPU device found"
                                );
                            }
                            Err(e) => {
                                warn!(index = i, error = %e, "Failed to get GPU device info");
                            }
                        }
                    }
                }
                Err(e) => {
                    warn!(error = %e, "Failed to get GPU device count");
                }
            }
        } else {
            warn!("NVML not available, GPU monitoring disabled");
        }

        Ok(Self {
            config: config.clone(),
            nvml,
            devices,
            throttled: AtomicU32::new(100),
        })
    }

    /// Return `true` when NVML was initialized and GPU metrics are live.
    pub fn has_nvml(&self) -> bool {
        self.nvml.is_some()
    }

    /// Return `true` ONLY when the host has been positively classified as having
    /// no discrete/NVML GPU (e.g. unified-memory accelerator with a positive
    /// measured memory reading already covered by system RAM, or complete Linux
    /// PCI sysfs enumeration confirming zero `0x03xxxx` display/3D controllers).
    /// Returns `false` when discrete GPUs exist or when probing failed/could not
    /// confirm absence.
    pub fn is_discrete_gpu_confirmed_absent(&self) -> bool {
        if !self.devices.is_empty() {
            return false;
        }
        let nvml_device_count = match self.nvml.as_ref() {
            Some(nvml) => match nvml.device_count() {
                Ok(0) => Some(Ok(0)),
                Ok(n) => {
                    let _ = n;
                    return false;
                }
                Err(_) => return false,
            },
            None => None,
        };
        if let Ok(sim_raw) = std::env::var("SELFWARE_SIMULATE_HARDWARE_JSON") {
            let trimmed = sim_raw.trim();
            if !trimmed.is_empty() {
                return crate::engine::HardwareProfile::from_simulated_env_value(trimmed)
                    .map(|sim| simulated_profile_confirms_no_discrete_gpu(&sim))
                    .unwrap_or(false);
            }
        }
        let nvml_confirmed_zero = matches!(nvml_device_count, Some(Ok(0)));
        if std::path::Path::new("/dev/nvidia0").exists() {
            return false;
        }
        if !nvml_confirmed_zero && std::path::Path::new("/proc/driver/nvidia").exists() {
            return false;
        }
        let hw = crate::engine::probe_hardware();
        if hw.gpus.iter().any(|g| !g.unified_memory) {
            return false;
        }
        let all_measured_unified =
            non_linux_profile_confirms_no_discrete_gpu(&hw, nvml_device_count);
        #[cfg(target_os = "linux")]
        {
            let pci_dir = std::path::Path::new("/sys/bus/pci/devices");
            if all_measured_unified {
                linux_pci_sysfs_display_controller_count(pci_dir)
                    .is_some_and(|count| count <= hw.gpus.len())
            } else {
                linux_pci_sysfs_confirms_no_display_controller(pci_dir)
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            all_measured_unified
        }
    }

    /// Get current GPU usage
    pub async fn get_usage(&self) -> Result<GpuUsage, ResourceError> {
        let Some(ref nvml) = self.nvml else {
            return Ok(GpuUsage::default());
        };

        let mut total_usage = GpuUsage::default();

        for device in &self.devices {
            match nvml.device_by_index(device.index) {
                Ok(dev) => {
                    // Memory info
                    if let Ok(mem) = dev.memory_info() {
                        total_usage.memory_used += mem.used;
                        total_usage.memory_total += mem.total;
                    }

                    // Utilization
                    if let Ok(util) = dev.utilization_rates() {
                        total_usage.utilization = total_usage.utilization.max(util.gpu as f32);
                    }

                    // Temperature
                    if let Ok(temp) =
                        dev.temperature(nvml_wrapper::enum_wrappers::device::TemperatureSensor::Gpu)
                    {
                        total_usage.temperature = total_usage.temperature.max(temp);
                    }

                    // Power
                    if let Ok(power) = dev.power_usage() {
                        total_usage.power_draw += power as f32 / 1000.0;
                    }
                }
                Err(e) => {
                    debug!(index = device.index, error = %e, "Failed to get GPU stats");
                }
            }
        }

        Ok(total_usage)
    }

    /// Monitor GPU continuously
    pub async fn monitor(&self) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(
            self.config.monitor_interval_seconds,
        ));

        loop {
            interval.tick().await;

            if let Ok(usage) = self.get_usage().await {
                // Check temperature
                if usage.temperature > self.config.temperature_threshold {
                    warn!(temp = usage.temperature, "GPU temperature high");

                    if self.config.throttle_on_overheat {
                        self.throttle_compute(0.7).await;
                    }
                }

                // Check memory utilization
                let mem_util = if usage.memory_total > 0 {
                    usage.memory_used as f32 / usage.memory_total as f32
                } else {
                    0.0
                };

                if mem_util > self.config.memory_utilization_threshold {
                    warn!(utilization = mem_util, "GPU memory utilization high");
                }

                // Emit metrics
                // metrics::gauge!("gpu.memory.used_bytes", usage.memory_used as f64);
                // metrics::gauge!("gpu.utilization", usage.utilization as f64);
                // metrics::gauge!("gpu.temperature", usage.temperature as f64);
                // metrics::gauge!("gpu.power_draw", usage.power_draw as f64);
            }
        }
    }

    /// Throttle GPU compute
    pub async fn throttle_compute(&self, factor: f32) {
        let current = self.throttled.load(Ordering::Relaxed);
        let new = (current as f32 * factor) as u32;
        self.throttled.store(new, Ordering::Relaxed);

        warn!(throttle_factor = factor, "GPU compute throttled");

        // In a real implementation, this would adjust vLLM batch sizes,
        // reduce concurrent requests, etc.
    }

    /// Reduce batch size for inference
    pub async fn reduce_batch_size(&self) {
        warn!("Reducing GPU batch size");
        // This would communicate with the LLM engine to reduce batch size
    }

    /// Allocate GPU memory for a model
    pub async fn allocate_memory(
        &self,
        device_index: u32,
        bytes: u64,
    ) -> Result<(), ResourceError> {
        if let Some(device) = self.devices.get(device_index as usize) {
            let mut current = device.memory_allocated.load(Ordering::Acquire);
            loop {
                let available = device.memory_total.saturating_sub(current);
                let Some(new_total) = current.checked_add(bytes) else {
                    return Err(ResourceError::Gpu(format!(
                        "Cannot allocate {} bytes (overflow), only {} available",
                        bytes, available
                    )));
                };
                if new_total > device.memory_total {
                    return Err(ResourceError::Gpu(format!(
                        "Cannot allocate {} bytes, only {} available",
                        bytes, available
                    )));
                }
                match device.memory_allocated.compare_exchange_weak(
                    current,
                    new_total,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(observed) => current = observed,
                }
            }

            debug!(
                device = device_index,
                allocated_bytes = bytes,
                "GPU memory allocated"
            );

            Ok(())
        } else {
            Err(ResourceError::Gpu(format!(
                "Invalid device index: {}",
                device_index
            )))
        }
    }

    /// Free GPU memory
    pub async fn free_memory(&self, device_index: u32, bytes: u64) {
        if let Some(device) = self.devices.get(device_index as usize) {
            let mut current = device.memory_allocated.load(Ordering::Acquire);
            loop {
                let new_total = current.saturating_sub(bytes);
                match device.memory_allocated.compare_exchange_weak(
                    current,
                    new_total,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(observed) => current = observed,
                }
            }

            debug!(
                device = device_index,
                freed_bytes = bytes,
                "GPU memory freed"
            );
        }
    }

    /// Get list of GPU devices
    pub fn devices(&self) -> &[GpuDevice] {
        &self.devices
    }
}

/// Confirm discrete-GPU absence on non-Linux hosts from a probed
/// [`crate::engine::HardwareProfile`] and optional NVML `device_count()` outcome.
///
/// NVML only enumerates NVIDIA GPUs (`Ok(0)` still occurs on Windows or Intel
/// macOS hosts with AMD/Intel discrete GPUs), so non-Linux discrete-GPU absence
/// requires a non-empty GPU list where **every** enumerated controller is
/// unified-memory with a positive measured memory reading
/// (`g.unified_memory && g.vram_free_measured && g.vram_total_mb > 0`).
pub(crate) fn non_linux_profile_confirms_no_discrete_gpu(
    hw: &crate::engine::HardwareProfile,
    nvml_device_count: Option<Result<u32, ()>>,
) -> bool {
    if matches!(nvml_device_count, Some(Ok(n)) if n > 0)
        || matches!(nvml_device_count, Some(Err(())))
    {
        return false;
    }
    !hw.gpus.is_empty()
        && hw
            .gpus
            .iter()
            .all(|g| g.unified_memory && g.vram_free_measured && g.vram_total_mb > 0)
}

pub(crate) fn simulated_profile_confirms_no_discrete_gpu(
    hw: &crate::engine::HardwareProfile,
) -> bool {
    non_linux_profile_confirms_no_discrete_gpu(hw, None)
}

/// Inspect a Linux `/sys/bus/pci/devices`-layout directory and count PCI
/// display/3D controllers (base class `0x03`, i.e. `0x03xxxx`: VGA `0x0300xx`,
/// XGA `0x0301xx`, 3D controller `0x0302xx`, Display controller `0x0380xx`).
///
/// Fails closed (`None`) if `pci_devices_dir` is unreadable, empty, yields an
/// entry read error, or contains any PCI device whose `class` file cannot be
/// read or parsed as a valid 24-bit hex PCI class code.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn linux_pci_sysfs_display_controller_count(
    pci_devices_dir: &std::path::Path,
) -> Option<usize> {
    let entries = std::fs::read_dir(pci_devices_dir).ok()?;
    let mut saw_any_device = false;
    let mut display_controllers = 0usize;
    for entry_res in entries {
        let entry = entry_res.ok()?;
        saw_any_device = true;
        let raw_class = std::fs::read_to_string(entry.path().join("class")).ok()?;
        let trimmed = raw_class.trim();
        let hex = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed);
        if hex.is_empty() {
            return None;
        }
        let class_code = u32::from_str_radix(hex, 16).ok()?;
        if class_code > 0xff_ffff {
            return None;
        }
        if (class_code >> 16) == 0x03 {
            display_controllers += 1;
        }
    }
    if !saw_any_device {
        return None;
    }
    Some(display_controllers)
}

/// Return `true` iff `pci_devices_dir` was completely enumerated (non-empty,
/// every device entry's `class` readable and valid) and **zero** devices have
/// PCI display/3D controller base class `0x03` (`0x03xxxx`).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn linux_pci_sysfs_confirms_no_display_controller(
    pci_devices_dir: &std::path::Path,
) -> bool {
    linux_pci_sysfs_display_controller_count(pci_devices_dir) == Some(0)
}

#[cfg(test)]
#[path = "../../tests/unit/resource/gpu/gpu_test.rs"]
mod tests;

#[cfg(test)]
mod slice6_tests {
    use super::*;

    #[tokio::test]
    async fn gpu_allocate_memory_cas_rejects_overflow_and_concurrent_oversubscription() {
        let gm = Arc::new(GpuManager {
            config: GpuConfig::default(),
            nvml: None,
            devices: vec![GpuDevice {
                index: 0,
                uuid: "GPU-CAS-0".to_string(),
                name: "Test GPU".to_string(),
                memory_total: 1_000,
                memory_allocated: Arc::new(AtomicU64::new(0)),
            }],
            throttled: AtomicU32::new(100),
        });

        gm.allocate_memory(0, 600).await.unwrap();
        let wrap_err = gm
            .allocate_memory(0, u64::MAX)
            .await
            .expect_err("u64::MAX must reject overflow instead of wrapping below memory_total");
        assert!(matches!(wrap_err, ResourceError::Gpu(_)));
        assert_eq!(
            gm.devices()[0].memory_allocated.load(Ordering::Acquire),
            600
        );
        gm.free_memory(0, 600).await;

        let mut handles = Vec::new();
        for _ in 0..8 {
            let gm_clone = Arc::clone(&gm);
            handles.push(tokio::spawn(async move {
                gm_clone.allocate_memory(0, 400).await.is_ok()
            }));
        }
        let mut successes = 0usize;
        for h in handles {
            if h.await.unwrap() {
                successes += 1;
            }
        }
        assert_eq!(successes, 2, "at most 2 x 400B fit in 1_000B total VRAM");
        assert_eq!(
            gm.devices()[0].memory_allocated.load(Ordering::Acquire),
            800
        );
    }

    #[test]
    fn linux_pci_sysfs_class_helper_requires_complete_enumeration_and_zero_display_devices() {
        let tmp = tempfile::tempdir().unwrap();

        // Missing or empty directory fails closed (`false`).
        assert!(!linux_pci_sysfs_confirms_no_display_controller(
            &tmp.path().join("missing")
        ));
        let empty_dir = tmp.path().join("empty_pci");
        std::fs::create_dir(&empty_dir).unwrap();
        assert!(!linux_pci_sysfs_confirms_no_display_controller(&empty_dir));

        // NIC-only (`0x020000`) + NVMe (`0x010802`) -> `true`.
        let nic_only = tmp.path().join("nic_only");
        std::fs::create_dir_all(nic_only.join("0000:00:02.0")).unwrap();
        std::fs::write(nic_only.join("0000:00:02.0/class"), "0x020000\n").unwrap();
        std::fs::create_dir_all(nic_only.join("0001:00:00.0")).unwrap();
        std::fs::write(nic_only.join("0001:00:00.0/class"), "0x010802\n").unwrap();
        assert!(linux_pci_sysfs_confirms_no_display_controller(&nic_only));

        // Display/3D controllers (`0x030000`, `0x030200`, `0x038000`) with unmeasured VRAM -> `false`.
        for (idx, class_hex) in ["0x030000\n", "0x030200\n", "0x038000\n"]
            .into_iter()
            .enumerate()
        {
            let with_gpu = tmp.path().join(format!("with_gpu_{idx}"));
            std::fs::create_dir_all(with_gpu.join("0000:00:02.0")).unwrap();
            std::fs::write(with_gpu.join("0000:00:02.0/class"), "0x020000\n").unwrap();
            std::fs::create_dir_all(with_gpu.join("0000:01:00.0")).unwrap();
            std::fs::write(with_gpu.join("0000:01:00.0/class"), class_hex).unwrap();
            assert!(
                !linux_pci_sysfs_confirms_no_display_controller(&with_gpu),
                "PCI display class {class_hex:?} must not confirm discrete GPU absence"
            );
            assert_eq!(linux_pci_sysfs_display_controller_count(&with_gpu), Some(1));
        }

        // Unreadable / missing / malformed `class` on any entry fails closed (`false`).
        let missing_class = tmp.path().join("missing_class");
        std::fs::create_dir_all(missing_class.join("0000:00:02.0")).unwrap();
        std::fs::write(missing_class.join("0000:00:02.0/class"), "0x020000\n").unwrap();
        std::fs::create_dir_all(missing_class.join("0000:01:00.0")).unwrap();
        assert!(!linux_pci_sysfs_confirms_no_display_controller(
            &missing_class
        ));
        assert_eq!(
            linux_pci_sysfs_display_controller_count(&missing_class),
            None
        );

        let bad_class = tmp.path().join("bad_class");
        std::fs::create_dir_all(bad_class.join("0000:00:02.0")).unwrap();
        std::fs::write(bad_class.join("0000:00:02.0/class"), "not-hex\n").unwrap();
        assert!(!linux_pci_sysfs_confirms_no_display_controller(&bad_class));
    }

    #[test]
    fn simulated_profile_gpu_absence_rejects_empty_and_discrete_profiles() {
        let win_empty = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"AMD Ryzen","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        assert!(
            !simulated_profile_confirms_no_discrete_gpu(&win_empty),
            "empty GPU list (e.g. skipped AdapterRAM==0) must not confirm discrete GPU absence"
        );

        let discrete = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[{"vendor":"Amd","name":"RX 7900","vram_total_mb":0,"vram_free_mb":0,"vram_free_measured":false,"unified_memory":false}]}"#,
        )
        .unwrap();
        assert!(!simulated_profile_confirms_no_discrete_gpu(&discrete));

        let apple_uma = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,"gpus":[{"vendor":"Apple","name":"Apple M3","vram_total_mb":16384,"vram_free_mb":12288,"vram_free_measured":true,"unified_memory":true}]}"#,
        )
        .unwrap();
        assert!(simulated_profile_confirms_no_discrete_gpu(&apple_uma));
    }

    #[test]
    fn non_linux_gpu_absence_requires_measured_unified_memory_and_windows_cim_keeps_zero_adapter_ram(
    ) {
        // 1. Empty GPU list + NVML `device_count() == Ok(0)` on Windows / Intel macOS MUST NOT
        //    confirm discrete-GPU absence (NVML only sees NVIDIA devices).
        let win_empty = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"AMD Ryzen","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        assert!(!non_linux_profile_confirms_no_discrete_gpu(
            &win_empty,
            Some(Ok(0))
        ));
        assert!(!non_linux_profile_confirms_no_discrete_gpu(
            &win_empty, None
        ));

        // 2. Unified-memory GPU with measured positive VRAM confirms discrete-GPU absence
        //    when NVML reports `Ok(0)` or is absent, and rejects when NVML reports >0 or Err.
        let apple_measured = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,"gpus":[{"vendor":"Apple","name":"Apple M3","vram_total_mb":16384,"vram_free_mb":12288,"vram_free_measured":true,"unified_memory":true}]}"#,
        )
        .unwrap();
        assert!(non_linux_profile_confirms_no_discrete_gpu(
            &apple_measured,
            Some(Ok(0))
        ));
        assert!(non_linux_profile_confirms_no_discrete_gpu(
            &apple_measured,
            None
        ));
        assert!(!non_linux_profile_confirms_no_discrete_gpu(
            &apple_measured,
            Some(Ok(1))
        ));
        assert!(!non_linux_profile_confirms_no_discrete_gpu(
            &apple_measured,
            Some(Err(()))
        ));

        // 3. Unified-memory GPU with unmeasured VRAM (`vram_free_measured: false`) or
        //    zero total VRAM (`vram_total_mb: 0`) MUST return `false`.
        let uma_unmeasured = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":0,"ram_available_measured":false,"gpus":[{"vendor":"Apple","name":"Apple M3","vram_total_mb":16384,"vram_free_mb":0,"vram_free_measured":false,"unified_memory":true}]}"#,
        )
        .unwrap();
        assert!(!non_linux_profile_confirms_no_discrete_gpu(
            &uma_unmeasured,
            Some(Ok(0))
        ));
        assert!(!simulated_profile_confirms_no_discrete_gpu(&uma_unmeasured));

        let uma_zero_total = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":0,"ram_available_mb":0,"ram_available_measured":true,"gpus":[{"vendor":"Apple","name":"Apple M3","vram_total_mb":0,"vram_free_mb":0,"vram_free_measured":true,"unified_memory":true}]}"#,
        )
        .unwrap();
        assert!(!non_linux_profile_confirms_no_discrete_gpu(
            &uma_zero_total,
            Some(Ok(0))
        ));

        // 4. Windows CIM `Win32_VideoController` JSON with `AdapterRAM == 0` / `null` retains an
        //    unmeasured discrete `GpuDevice` (`vram_free_measured == false`), never dropping it.
        let cim_raw = br#"[{"Name":"AMD Radeon RX 7900 XTX","AdapterRAM":0},{"Name":"Intel(R) Arc(TM) A770","AdapterRAM":null},{"Name":"Microsoft Basic Render Driver","AdapterRAM":0}]"#;
        let parsed = crate::engine::hardware_probe::parse_windows_video_controllers_json(cim_raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "AMD Radeon RX 7900 XTX");
        assert_eq!(parsed[0].vram_total_mb, 0);
        assert_eq!(parsed[0].vram_free_mb, 0);
        assert!(!parsed[0].vram_free_measured);
        assert!(!parsed[0].unified_memory);
        assert_eq!(parsed[1].name, "Intel(R) Arc(TM) A770");
        assert!(!parsed[1].vram_free_measured);

        let mut win_with_unmeasured_dgpu = win_empty;
        win_with_unmeasured_dgpu.gpus = parsed;
        assert!(!non_linux_profile_confirms_no_discrete_gpu(
            &win_with_unmeasured_dgpu,
            Some(Ok(0))
        ));
    }
}
