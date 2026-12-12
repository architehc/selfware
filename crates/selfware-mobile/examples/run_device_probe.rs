//! Standalone CLI runner for `selfware-device-probe-v2` on desktop/server/CI hosts.
//!
//! Emits a SHA-256-sealed `VerifiedDeviceProbeReport` JSON receipt (`0 B` cloud egress)
//! measuring 4-format CPU SIMD parity (`Q4_0`, `Q8_0`, `IQ4_XS`, `MXFP4`), ARMv9 SME2,
//! Metal/Vulkan/OpenCL GPU compute, 6-mode 512-token KV cache compression, 1 GB model
//! residency, 12-interface peripheral HAL, 10 scaffolds + 24 Frontier app blueprints,
//! and FIPS 203/204 PQ cryptography.

use selfware_mobile::device_probe::{
    run_verified_device_probe, verify_probe_digest, HostSensorProbeInput,
};

fn main() {
    let input = HostSensorProbeInput {
        device_model: Some(
            std::env::var("SELFWARE_PROBE_DEVICE_MODEL")
                .unwrap_or_else(|_| format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)),
        ),
        os_version: Some(std::env::consts::OS.to_string()),
        platform: Some(std::env::consts::OS.to_string()),
        viewport_class: Some("desktop".to_string()),
        has_nfc: Some(false),
        has_barometer: Some(false),
        has_ble: Some(true),
        has_camera: Some(true),
        has_gnss: Some(false),
        has_haptics: Some(false),
        has_uwb: Some(false),
        hsm_posture: Some(if cfg!(target_os = "macos") {
            "se".to_string()
        } else {
            "sw".to_string()
        }),
        ..Default::default()
    };
    let report =
        run_verified_device_probe(Some(&input), None, 0).expect("run_verified_device_probe failed");
    assert!(
        verify_probe_digest(&report),
        "probe_sha256 digest self-verification failed"
    );
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
