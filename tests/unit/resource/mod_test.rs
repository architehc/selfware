use super::*;

// ---- ResourceManager construction/wiring tests ----
//
// Prior to this fix, nothing in the codebase ever constructed a
// ResourceManager or ticked its monitor loop outside these tests
// themselves, so GPU/memory/disk threshold protection never actually ran.

#[tokio::test]
async fn test_resource_manager_new_succeeds_without_gpu_present() {
    // Nvml::init() gracefully returns None when no GPU/driver is
    // present -- construction must not fail on a GPU-less machine (e.g.
    // this CI/test environment).
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await;
    assert!(
        manager.is_ok(),
        "ResourceManager::new should succeed without a GPU present: {:?}",
        manager.err()
    );
}

#[tokio::test]
async fn test_resource_manager_update_usage_reports_real_memory() {
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await.unwrap();
    manager.update_usage().await;
    let usage = manager.get_usage().await;
    assert!(
        usage.memory_total_bytes > 0,
        "expected real system memory stats after update_usage, got {:?}",
        usage
    );
}

#[tokio::test]
async fn test_resource_manager_pressure_computation_does_not_panic() {
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await.unwrap();
    manager.update_usage().await;
    // Whatever this machine's actual usage is, this must return some
    // valid pressure variant without panicking (e.g. divide-by-zero on
    // a machine with gpu_memory_total_bytes == 0 is guarded already).
    let _pressure = manager.get_resource_pressure().await;
}

#[tokio::test]
async fn test_resource_manager_shared_pressure_handle_starts_at_none() {
    // R2-10: Shared pressure handle starts at `Unknown` (`!is_measured()`) until
    // `monitor_loop` records a real probe, never false calm `None`.
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await.unwrap();
    let handle = manager.shared_pressure();
    assert_eq!(*handle.read().unwrap(), ResourcePressure::Unknown);
}

// ---- monitor_loop shutdown tests ----

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_monitor_loop_exits_when_sender_dropped_without_sending() {
    // The normal process-exit path drops the shutdown handle WITHOUT
    // ever sending `true`. Previously the loop only checked the *value*,
    // so `changed()` re-resolved instantly forever and the monitor
    // busy-spun full System::new_all() /proc scans (~12s per command
    // exit) until tokio coop forced a yield. The loop must instead treat
    // sender-drop as shutdown and return promptly.
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await.unwrap();
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    drop(shutdown_tx); // drop WITHOUT sending true — the exact exit path

    tokio::time::timeout(Duration::from_secs(2), manager.monitor_loop(shutdown_rx))
        .await
        .expect("monitor_loop must exit promptly when the shutdown sender is dropped");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_monitor_loop_exits_on_explicit_shutdown_signal() {
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await.unwrap();
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    shutdown_tx.send(true).unwrap();

    tokio::time::timeout(Duration::from_secs(2), manager.monitor_loop(shutdown_rx))
        .await
        .expect("monitor_loop must exit promptly on an explicit shutdown signal");
}

// ---- ResourcePressure tests ----

#[test]
fn test_resource_pressure_is_critical_only_for_critical() {
    assert!(ResourcePressure::Critical.is_critical());
    assert!(!ResourcePressure::High.is_critical());
    assert!(!ResourcePressure::Medium.is_critical());
    assert!(!ResourcePressure::Low.is_critical());
    assert!(!ResourcePressure::None.is_critical());
}

#[test]
fn test_resource_pressure_requires_action() {
    assert!(ResourcePressure::Critical.requires_action());
    assert!(ResourcePressure::High.requires_action());
    assert!(ResourcePressure::Medium.requires_action());
    assert!(!ResourcePressure::Low.requires_action());
    assert!(!ResourcePressure::None.requires_action());
}

#[test]
fn test_resource_pressure_equality() {
    assert_eq!(ResourcePressure::None, ResourcePressure::None);
    assert_eq!(ResourcePressure::Critical, ResourcePressure::Critical);
    assert_ne!(ResourcePressure::Low, ResourcePressure::High);
}

#[test]
fn test_resource_pressure_clone() {
    let p = ResourcePressure::High;
    let p2 = p;
    assert_eq!(p, p2);
}

// ---- ResourceUsage tests ----

#[test]
fn test_resource_usage_default() {
    let usage = ResourceUsage::default();
    assert_eq!(usage.cpu_percent, 0.0);
    assert_eq!(usage.memory_used_bytes, 0);
    assert_eq!(usage.memory_total_bytes, 0);
    assert_eq!(usage.gpu_memory_used_bytes, 0);
    assert_eq!(usage.gpu_memory_total_bytes, 0);
    assert_eq!(usage.gpu_utilization, 0.0);
    assert_eq!(usage.gpu_temperature, 0);
    assert_eq!(usage.disk_used_bytes, 0);
    assert_eq!(usage.disk_total_bytes, 0);
}

#[test]
fn test_resource_usage_clone() {
    let usage = ResourceUsage {
        cpu_percent: 55.0,
        memory_used_bytes: 8_000_000_000,
        memory_total_bytes: 16_000_000_000,
        gpu_memory_used_bytes: 4_000_000_000,
        gpu_memory_total_bytes: 24_000_000_000,
        gpu_absent: false,
        gpu_utilization: 80.0,
        gpu_temperature: 72,
        disk_used_bytes: 500_000_000_000,
        disk_total_bytes: 1_000_000_000_000,
    };
    let cloned = usage.clone();
    assert_eq!(cloned.cpu_percent, 55.0);
    assert_eq!(cloned.memory_used_bytes, 8_000_000_000);
    assert_eq!(cloned.gpu_temperature, 72);
}

// ---- ResourceRequest tests ----

#[test]
fn test_resource_request_creation() {
    let req = ResourceRequest {
        gpu_memory_bytes: 10_000_000_000,
        system_memory_bytes: 4_000_000_000,
        disk_bytes: 1_000_000_000,
        duration_estimate: Duration::from_secs(300),
    };
    assert_eq!(req.gpu_memory_bytes, 10_000_000_000);
    assert_eq!(req.system_memory_bytes, 4_000_000_000);
    assert_eq!(req.disk_bytes, 1_000_000_000);
    assert_eq!(req.duration_estimate, Duration::from_secs(300));
}

#[test]
fn test_resource_request_clone() {
    let req = ResourceRequest {
        gpu_memory_bytes: 5_000_000_000,
        system_memory_bytes: 2_000_000_000,
        disk_bytes: 500_000_000,
        duration_estimate: Duration::from_secs(60),
    };
    let cloned = req.clone();
    assert_eq!(cloned.gpu_memory_bytes, req.gpu_memory_bytes);
    assert_eq!(cloned.duration_estimate, req.duration_estimate);
}

// ---- ResourceReservation tests ----

#[test]
fn test_resource_reservation_creation_and_release() {
    let req = ResourceRequest {
        gpu_memory_bytes: 1_000_000,
        system_memory_bytes: 500_000,
        disk_bytes: 100_000,
        duration_estimate: Duration::from_secs(10),
    };
    let reservation = ResourceReservation {
        request: req,
        reserved_at: std::time::Instant::now(),
    };
    assert_eq!(reservation.request.gpu_memory_bytes, 1_000_000);
    // release consumes self; just verify it doesn't panic
    reservation.release();
}

#[test]
fn test_resource_reservation_tracks_time() {
    let before = std::time::Instant::now();
    let req = ResourceRequest {
        gpu_memory_bytes: 0,
        system_memory_bytes: 0,
        disk_bytes: 0,
        duration_estimate: Duration::from_secs(0),
    };
    let reservation = ResourceReservation {
        request: req,
        reserved_at: std::time::Instant::now(),
    };
    let after = std::time::Instant::now();
    assert!(reservation.reserved_at >= before);
    assert!(reservation.reserved_at <= after);
}

#[test]
fn test_resource_reservation_clone() {
    let req = ResourceRequest {
        gpu_memory_bytes: 42,
        system_memory_bytes: 99,
        disk_bytes: 7,
        duration_estimate: Duration::from_millis(500),
    };
    let reservation = ResourceReservation {
        request: req,
        reserved_at: std::time::Instant::now(),
    };
    let cloned = reservation.clone();
    assert_eq!(
        cloned.request.gpu_memory_bytes,
        reservation.request.gpu_memory_bytes
    );
}

#[tokio::test]
async fn test_global_resource_pressure_shares_handle_with_manager() {
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await.unwrap();
    assert!(Arc::ptr_eq(
        &manager.shared_pressure(),
        &global_resource_pressure()
    ));
}

#[tokio::test]
async fn test_unmeasured_usage_reports_unknown_pressure_not_idle_none() {
    let config = ResourcesConfig::default();
    let manager = ResourceManager::new(&config).await.unwrap();
    // Before `update_usage()` runs, all subsystem totals in `ResourceUsage::default()` are 0.
    // Pressure must be `Unknown` rather than `None` (idle).
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::Unknown
    );
    assert!(!ResourcePressure::Unknown.is_measured());
    assert!(!ResourcePressure::Unknown.is_critical());
    assert!(!ResourcePressure::Unknown.requires_action());
    assert!(ResourcePressure::None.is_measured());

    // After `update_usage()` measures host RAM/disk, pressure is measured whenever
    // host GPU VRAM is measured or discrete GPUs are confirmed absent; on CI VMs
    // exposing an unmeasured PCI `0x03xxxx` virtual display adapter (e.g. Azure
    // Hyper-V VGA without NVML), calm host RAM/disk must stay `Unknown` (`R2-CI-1`).
    manager.update_usage().await;
    let live_usage = manager.get_usage().await;
    assert!(
        live_usage.memory_total_bytes > 0 && live_usage.disk_total_bytes > 0,
        "expected live host RAM and disk totals after update_usage(), got {live_usage:?}"
    );
    let measured_pressure = manager.get_resource_pressure().await;
    if live_usage.gpu_memory_total_bytes > 0 || live_usage.gpu_absent {
        assert!(
            measured_pressure.is_measured(),
            "expected measured pressure when host RAM/disk and GPU status are known, got {measured_pressure:?}"
        );
    } else {
        assert!(
            measured_pressure == ResourcePressure::Unknown || measured_pressure.requires_action(),
            "expected Unknown (or active warning/high/critical) when unmeasured PCI display adapter is present, got {measured_pressure:?}"
        );
    }

    // Partial unmeasured RAM (memory_total_bytes == 0) with calm measured disk must report Unknown, not None.
    manager
        .set_usage_for_test(ResourceUsage {
            memory_total_bytes: 0,
            memory_used_bytes: 0,
            disk_total_bytes: 100_000_000_000,
            disk_used_bytes: 10_000_000_000,
            ..ResourceUsage::default()
        })
        .await;
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::Unknown
    );

    // Partial unmeasured disk (disk_total_bytes == 0) with calm measured RAM must report Unknown, not None.
    manager
        .set_usage_for_test(ResourceUsage {
            memory_total_bytes: 16_000_000_000,
            memory_used_bytes: 2_000_000_000,
            disk_total_bytes: 0,
            disk_used_bytes: 0,
            ..ResourceUsage::default()
        })
        .await;
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::Unknown
    );

    // Unmeasured GPU (`gpu_memory_total_bytes == 0, gpu_absent == false`) must report Unknown, not idle None.
    manager
        .set_usage_for_test(ResourceUsage {
            memory_total_bytes: 16_000_000_000,
            memory_used_bytes: 2_000_000_000,
            disk_total_bytes: 100_000_000_000,
            disk_used_bytes: 10_000_000_000,
            gpu_memory_total_bytes: 0,
            gpu_absent: false,
            ..ResourceUsage::default()
        })
        .await;
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::Unknown
    );

    // Positively absent discrete GPU (`gpu_memory_total_bytes == 0, gpu_absent == true`) with calm measured RAM+disk reports None.
    manager
        .set_usage_for_test(ResourceUsage {
            memory_total_bytes: 16_000_000_000,
            memory_used_bytes: 2_000_000_000,
            disk_total_bytes: 100_000_000_000,
            disk_used_bytes: 10_000_000_000,
            gpu_memory_total_bytes: 0,
            gpu_absent: true,
            ..ResourceUsage::default()
        })
        .await;
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::None
    );

    // Omitted `gpu_absent` in JSON defaults to `false` (unmeasured, never silently absent).
    let deserialized: ResourceUsage = serde_json::from_str(
        r#"{"memory_total_bytes":16000000000,"disk_total_bytes":100000000000}"#,
    )
    .unwrap();
    assert!(!deserialized.gpu_absent);

    // Elevated measured pressure on one subsystem still surfaces High/Critical even if the other is unmeasured.
    manager
        .set_usage_for_test(ResourceUsage {
            memory_total_bytes: 0,
            disk_total_bytes: 100_000_000_000,
            disk_used_bytes: 99_000_000_000,
            ..ResourceUsage::default()
        })
        .await;
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::High
    );
}

#[tokio::test]
async fn test_pci_display_controller_with_unmeasured_vram_keeps_pressure_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let nic_dir = tmp.path().join("nic_pci");
    std::fs::create_dir_all(nic_dir.join("0000:00:02.0")).unwrap();
    std::fs::write(nic_dir.join("0000:00:02.0/class"), "0x020000\n").unwrap();
    assert!(super::gpu::linux_pci_sysfs_confirms_no_display_controller(
        &nic_dir
    ));

    let gpu_dir = tmp.path().join("gpu_pci");
    std::fs::create_dir_all(gpu_dir.join("0000:00:02.0")).unwrap();
    std::fs::write(gpu_dir.join("0000:00:02.0/class"), "0x020000\n").unwrap();
    std::fs::create_dir_all(gpu_dir.join("0000:01:00.0")).unwrap();
    std::fs::write(gpu_dir.join("0000:01:00.0/class"), "0x030000\n").unwrap();
    let gpu_absent = super::gpu::linux_pci_sysfs_confirms_no_display_controller(&gpu_dir);
    assert!(!gpu_absent);

    let manager = ResourceManager::new(&ResourcesConfig::default())
        .await
        .unwrap();
    manager
        .set_usage_for_test(ResourceUsage {
            memory_total_bytes: 16_000_000_000,
            memory_used_bytes: 2_000_000_000,
            disk_total_bytes: 100_000_000_000,
            disk_used_bytes: 10_000_000_000,
            gpu_memory_total_bytes: 0,
            gpu_absent,
            ..ResourceUsage::default()
        })
        .await;
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::Unknown
    );
}

#[tokio::test]
async fn test_non_linux_nvml_zero_and_windows_zero_adapter_ram_keep_pressure_unknown() {
    let win_empty = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"windows","arch":"x86_64","cpu_brand":"AMD Ryzen","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    assert!(!super::gpu::non_linux_profile_confirms_no_discrete_gpu(
        &win_empty,
        Some(Ok(0))
    ));

    let cim_gpus = crate::engine::hardware_probe::parse_windows_video_controllers_json(
        br#"{"Name":"AMD Radeon RX 7800 XT","AdapterRAM":0}"#,
    );
    assert_eq!(cim_gpus.len(), 1);
    assert_eq!(cim_gpus[0].vram_total_mb, 0);
    assert!(!cim_gpus[0].vram_free_measured);
    assert!(!cim_gpus[0].unified_memory);

    let mut win_unmeasured = win_empty;
    win_unmeasured.gpus = cim_gpus;
    let gpu_absent =
        super::gpu::non_linux_profile_confirms_no_discrete_gpu(&win_unmeasured, Some(Ok(0)));
    assert!(!gpu_absent);

    let manager = ResourceManager::new(&ResourcesConfig::default())
        .await
        .unwrap();
    manager
        .set_usage_for_test(ResourceUsage {
            memory_total_bytes: 32_000_000_000,
            memory_used_bytes: 4_000_000_000,
            disk_total_bytes: 200_000_000_000,
            disk_used_bytes: 20_000_000_000,
            gpu_memory_total_bytes: 0,
            gpu_absent,
            ..ResourceUsage::default()
        })
        .await;
    assert_eq!(
        manager.get_resource_pressure().await,
        ResourcePressure::Unknown
    );
}
