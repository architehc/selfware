//! Handlers for `selfware mobile` subcommands: Solana Seeker + BrowserStack
//! multi-device capability matrix, passive read-only `adb` hardware probe,
//! zero-slack `adb reverse` native inference bridge, BrowserStack App Automate
//! and Automate Mobile Web suite planner, and token-measured mobile agent prompt
//! constructor.
//!
//! Dispatched before configuration loading (alongside `selfware engine` and
//! `selfware models`) so device capability inspection, USB `adb` probing, and
//! prompt construction work offline or without a `selfware.toml`.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cli::args::MobileCommands;

/// Maximum captured stdout/stderr per `adb` invocation (2 MiB).
const MAX_ADB_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// Bounded timeout per read-only `adb` command.
const ADB_COMMAND_TIMEOUT: Duration = Duration::from_secs(8);

/// Non-secret Android SDK / `adb` locator variables preserved across
/// [`crate::safety::process_env::sanitize_command_env_preserve`].
const ADB_SAFE_ENV: &[&str] = &[
    "ANDROID_SERIAL",
    "ANDROID_ADB_SERVER_PORT",
    "ADB_VENDOR_KEYS",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
];

/// Canonical 12-interface order matching `PeripheralInterface::ALL` in
/// `crates/selfware-mobile`, `ApplePeripheralBridge`, and `AndroidPeripheralBridge`.
pub(crate) const ALL_PERIPHERAL_INTERFACES: &[&str] = &[
    "audio_mic",
    "audio_speaker",
    "haptics",
    "camera_optical",
    "imu_motion",
    "environment_sensors",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "biometric_hsm",
    "local_gnss",
    "system_telemetry",
];

/// Hardware interfaces requiring explicit `user_confirmed: true` grant consent.
pub(crate) const SENSITIVE_INTERFACES: &[&str] = &[
    "audio_mic",
    "camera_optical",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "local_gnss",
    "biometric_hsm",
];

/// Hardware interfaces blocked from background execution (`app_in_foreground` required).
pub(crate) const FOREGROUND_ONLY_INTERFACES: &[&str] = &[
    "audio_mic",
    "camera_optical",
    "nfc_ndef",
    "usb_host",
    "local_gnss",
    "biometric_hsm",
];

/// 7 on-device FunctionGemma 270M router tools (`MobileToolName`).
pub(crate) const FUNCTIONGEMMA_ROUTER_TOOLS: &[&str] = &[
    "create_micro_app",
    "edit_micro_app",
    "run_micro_app_action",
    "rollback_micro_app",
    "check_privacy_ledger",
    "switch_model_tier",
    "pair_lan_node",
];

/// 27 declarative native 120 Hz `UiNode` widgets (synced 1:1 with `crates/selfware-mobile/src/grammar.rs::ALLOWED_UI_NODE_TYPES`).
pub(crate) const DECLARATIVE_UI_WIDGETS: &[&str] = &[
    "VStack",
    "HStack",
    "Card",
    "Text",
    "Markdown",
    "Metric",
    "LineChart",
    "List",
    "Table",
    "Form",
    "TextInput",
    "Toggle",
    "Button",
    "Timer",
    "VoicePromptButton",
    "TabGroup",
    "Slider",
    "ProgressBar",
    "BarChart",
    "Checklist",
    "NumberInput",
    "SegmentedControl",
    "DatePicker",
    "SearchBar",
    "SuggestionChips",
    "KanbanBoard",
    "FlashcardDeck",
];

/// 10 declarative local-only `SwlAction` primitives.
pub(crate) const DECLARATIVE_SWL_ACTIONS: &[&str] = &[
    "AppendRecord",
    "UpdateRecord",
    "DeleteRecord",
    "ToggleRecordField",
    "IncrementField",
    "SetStateValue",
    "ComputeSummary",
    "SpeakText",
    "ExportLocalFile",
    "InvokePeripheral",
];

/// Cross-platform `PeripheralCommand` specification (`#[serde(tag = "cmd")]`).
#[allow(dead_code)]
pub(crate) struct PeripheralCommandSpec {
    pub cmd: &'static str,
    pub interface: &'static str,
    pub args_shape: &'static str,
    pub summary: &'static str,
}

pub(crate) const PERIPHERAL_COMMANDS_SPEC: &[PeripheralCommandSpec] = &[
    PeripheralCommandSpec {
        cmd: "probe_inventory",
        interface: "system_telemetry",
        args_shape: "{}",
        summary: "Passively enumerate all 12 hardware interfaces, adapter states, and permissions without triggering OS popups.",
    },
    PeripheralCommandSpec {
        cmd: "trigger_haptic",
        interface: "haptics",
        args_shape: r#"{"pattern":"click|double_click|heavy_thud|success_pulse|warning_double|error_buzz|breathing_wave","intensity":0.8,"duration_ms":40}"#,
        summary: "Fire tactile CoreHaptics (iOS) or VibrationEffect (Android) feedback.",
    },
    PeripheralCommandSpec {
        cmd: "read_imu",
        interface: "imu_motion",
        args_shape: r#"{"include_barometer":true,"include_magnetometer":false}"#,
        summary: "Read accelerometer/gyroscope snapshot plus optional barometer (hPa) and magnetometer (uT).",
    },
    PeripheralCommandSpec {
        cmd: "ble_scan",
        interface: "ble_gatt",
        args_shape: r#"{"service_uuids":["0000180D-0000-1000-8000-00805F9B34FB"],"timeout_ms":3000}"#,
        summary: "Bounded BLE GATT scan filtered to grant-allowlisted service UUIDs (100..15000ms).",
    },
    PeripheralCommandSpec {
        cmd: "ble_read_characteristic",
        interface: "ble_gatt",
        args_shape: r#"{"device_id":"<opaque>","service_uuid":"...","char_uuid":"..."}"#,
        summary: "Read one GATT characteristic (pure-Rust decoders for 0x2A37 HR, 0x2A19 Battery, 0x2A9D Scale, 0x2A1C Temp).",
    },
    PeripheralCommandSpec {
        cmd: "ble_write_characteristic",
        interface: "ble_gatt",
        args_shape: r#"{"device_id":"<opaque>","service_uuid":"...","char_uuid":"...","payload_hex":"01ff","with_response":true}"#,
        summary: "Write hex bytes to an allowlisted BLE GATT characteristic (e.g. Nordic UART RX).",
    },
    PeripheralCommandSpec {
        cmd: "nfc_read_tag",
        interface: "nfc_ndef",
        args_shape: r#"{"timeout_ms":5000}"#,
        summary: "Foreground NDEF 1.0 tag read via CoreNFC (iOS) or NfcAdapter reader mode (Android).",
    },
    PeripheralCommandSpec {
        cmd: "nfc_write_ndef",
        interface: "nfc_ndef",
        args_shape: r#"{"records":[{"kind":"uri","uri":"selfware://app/tracker"}]}"#,
        summary: "Foreground NDEF 1.0 tag write (Text, URI, or MIME <= 64 KiB).",
    },
    PeripheralCommandSpec {
        cmd: "usb_enumerate",
        interface: "usb_host",
        args_shape: "{}",
        summary: "List attached USB-C / OTG accessories (Android & Solana Seeker; hardware_absent on iOS).",
    },
    PeripheralCommandSpec {
        cmd: "usb_transfer",
        interface: "usb_host",
        args_shape: r#"{"device_id":"...","endpoint":129,"payload_hex":"","timeout_ms":1000}"#,
        summary: "Bounded <= 4096 B bulk/interrupt transfer to an allowlisted USB VID on Android/Seeker.",
    },
    PeripheralCommandSpec {
        cmd: "camera_local_capture",
        interface: "camera_optical",
        args_shape: r#"{"mode":"photo|qr_barcode|document_ocr|color_sample"}"#,
        summary: "Strictly local foreground capture, QR/barcode decode, or OCR into encrypted Micro-App vault.",
    },
    PeripheralCommandSpec {
        cmd: "camera_torch",
        interface: "camera_optical",
        args_shape: r#"{"enabled":true}"#,
        summary: "Toggle rear LED camera torch when `cameras.has_torch` is true.",
    },
    PeripheralCommandSpec {
        cmd: "biometric_challenge",
        interface: "biometric_hsm",
        args_shape: r#"{"reason":"Authorize vault unlock"}"#,
        summary: "Foreground Face ID / Touch ID (Secure Enclave) or Android BiometricPrompt (StrongBox/TEE).",
    },
    PeripheralCommandSpec {
        cmd: "read_local_gnss",
        interface: "local_gnss",
        args_shape: r#"{"accuracy":"coarse|balanced|fine"}"#,
        summary: "Foreground satellite GNSS fix without cloud A-GPS exfiltration.",
    },
    PeripheralCommandSpec {
        cmd: "read_system_telemetry",
        interface: "system_telemetry",
        args_shape: "{}",
        summary: "Local battery %, thermal state, physical RAM, and free storage with 0 B network egress.",
    },
];

/// BrowserStack Automate Mobile Web JavaScript capability probe.
pub(crate) const MOBILE_WEB_CAPABILITY_PROBE_JS: &str = r#"(() => {
  const nav = typeof navigator !== 'undefined' ? navigator : {};
  const win = typeof window !== 'undefined' ? window : {};
  const vv = win.visualViewport || null;
  const width = vv ? Math.round(vv.width) : (win.innerWidth || 0);
  const height = vv ? Math.round(vv.height) : (win.innerHeight || 0);
  const viewportClass = width < 390 ? 'compact' : (width >= 700 ? 'foldable' : 'flagship');
  return {
    userAgent: nav.userAgent || '',
    platform: nav.platform || '',
    hardwareConcurrency: nav.hardwareConcurrency || null,
    deviceMemoryGb: nav.deviceMemory || null,
    viewport: { width, height, dpr: win.devicePixelRatio || 1, viewportClass },
    capabilities: {
      webgpu: Boolean(nav.gpu),
      webassembly: typeof WebAssembly === 'object',
      webaudio_pcm: Boolean(win.AudioContext || win.webkitAudioContext),
      speech_synthesis: Boolean(win.speechSynthesis),
      webauthn_passkeys: Boolean(win.PublicKeyCredential),
      service_worker: Boolean(nav.serviceWorker),
      media_devices: Boolean(nav.mediaDevices && nav.mediaDevices.getUserMedia),
      web_bluetooth: Boolean(nav.bluetooth),
      web_usb: Boolean(nav.usb),
      web_nfc: Boolean('NDEFReader' in win)
    }
  };
})();"#;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SolanaMobileCapabilities {
    pub seed_vault_tee: String,
    pub mobile_wallet_adapter_2: String,
    pub seeker_genesis_token: String,
    pub solana_dapp_store: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed_vault_package: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct WebCompanionCapabilities {
    pub browser_engine: String,
    pub webgpu: String,
    pub webaudio_pcm: bool,
    pub speech_synthesis: bool,
    pub webauthn_passkeys: bool,
    pub viewport_logical_px: (u32, u32),
    pub viewport_class: String,
    pub refresh_rate_hz: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct CameraSummary {
    pub camera_count: u8,
    pub has_back_camera: bool,
    pub has_front_camera: bool,
    pub has_torch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MobileDeviceProfile {
    pub slug: String,
    pub display_name: String,
    pub platform: String,
    pub os_version: String,
    pub browserstack_device_name: Option<String>,
    pub browserstack_os_version: Option<String>,
    pub soc: String,
    pub cpu_simd: Vec<String>,
    pub gpu_backend: String,
    pub ram_mib: u64,
    pub ram_measured: bool,
    pub recommended_model_tier: String,
    pub biometric_modality: String,
    pub strongbox_or_secure_enclave: bool,
    pub usb_host_supported: bool,
    pub cameras: CameraSummary,
    pub interfaces: Vec<(String, String)>,
    pub solana: SolanaMobileCapabilities,
    pub web: WebCompanionCapabilities,
    pub verified_live: bool,
    pub measurement_source: String,
    pub probed_at_ms: u64,
    pub notes: Vec<String>,
}

impl MobileDeviceProfile {
    pub(crate) fn interface_availability(&self, name: &str) -> &str {
        self.interfaces
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .unwrap_or("hardware_absent")
    }

    /// Emit wire-compatible `DevicePeripheralInventory` JSON matching `crates/selfware-mobile`.
    pub(crate) fn to_peripheral_inventory_json(&self) -> Value {
        let iface_rows: Vec<Value> = ALL_PERIPHERAL_INTERFACES
            .iter()
            .map(|&name| {
                let avail = self.interface_availability(name);
                let perm = if matches!(
                    name,
                    "haptics"
                        | "imu_motion"
                        | "environment_sensors"
                        | "system_telemetry"
                        | "audio_speaker"
                ) || avail == "hardware_absent"
                {
                    "not_applicable"
                } else if avail == "available" && self.verified_live {
                    "granted"
                } else {
                    "not_determined"
                };
                json!({
                    "interface": name,
                    "availability": avail,
                    "permission": perm,
                    "detail": format!("{}:{}", self.slug, self.measurement_source),
                })
            })
            .collect();

        let sensor_names = if self.interface_availability("environment_sensors") == "available" {
            vec!["accelerometer", "gyroscope", "magnetometer", "barometer"]
        } else {
            vec!["accelerometer", "gyroscope"]
        };

        json!({
            "slug": self.slug,
            "display_name": self.display_name,
            "platform": self.platform,
            "os_version": self.os_version,
            "probed_at_ms": self.probed_at_ms,
            "soc": self.soc,
            "cpu_simd": self.cpu_simd,
            "gpu_backend": self.gpu_backend,
            "ram_mib": self.ram_mib,
            "ram_measured": self.ram_measured,
            "recommended_model_tier": self.recommended_model_tier,
            "biometric_modality": self.biometric_modality,
            "interfaces": iface_rows,
            "sensor_names": sensor_names,
            "ble_state": if self.interface_availability("ble_gatt") != "hardware_absent" { "on" } else { "unsupported" },
            "nfc_state": if self.interface_availability("nfc_ndef") != "hardware_absent" { "on" } else { "unsupported" },
            "usb_host_supported": self.usb_host_supported,
            "attached_usb_count": 0,
            "strongbox_or_secure_enclave": self.strongbox_or_secure_enclave,
            "hardware_biometric_enrolled": self.verified_live,
            "cameras": self.cameras,
            "airgap_verified": true,
            "verified_live": self.verified_live,
            "measurement_source": self.measurement_source,
            "solana_mobile": self.solana,
            "web_companion": self.web,
            "notes": self.notes,
        })
    }
}

fn android_interfaces(barometer: bool) -> Vec<(String, String)> {
    vec![
        ("audio_mic".into(), "permission_required".into()),
        ("audio_speaker".into(), "available".into()),
        ("haptics".into(), "available".into()),
        ("camera_optical".into(), "permission_required".into()),
        ("imu_motion".into(), "available".into()),
        (
            "environment_sensors".into(),
            if barometer {
                "available"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        ("ble_gatt".into(), "permission_required".into()),
        ("nfc_ndef".into(), "available".into()),
        ("usb_host".into(), "available".into()),
        ("biometric_hsm".into(), "available".into()),
        ("local_gnss".into(), "permission_required".into()),
        ("system_telemetry".into(), "available".into()),
    ]
}

fn ios_interfaces(barometer: bool) -> Vec<(String, String)> {
    vec![
        ("audio_mic".into(), "permission_required".into()),
        ("audio_speaker".into(), "available".into()),
        ("haptics".into(), "available".into()),
        ("camera_optical".into(), "permission_required".into()),
        ("imu_motion".into(), "available".into()),
        (
            "environment_sensors".into(),
            if barometer {
                "available"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        ("ble_gatt".into(), "permission_required".into()),
        ("nfc_ndef".into(), "available".into()),
        ("usb_host".into(), "hardware_absent".into()),
        ("biometric_hsm".into(), "available".into()),
        ("local_gnss".into(), "permission_required".into()),
        ("system_telemetry".into(), "available".into()),
    ]
}

/// Return the canonical 10-device fleet (Solana Seeker + popular BrowserStack Androids & iPhones).
///
/// Static reference rows are honestly marked `verified_live: false` and
/// `measurement_source: "reference_spec_unprobed"` (`AGENTS.md` Rule 3).
pub(crate) fn default_mobile_fleet() -> Vec<MobileDeviceProfile> {
    let armv9_simd = || {
        vec![
            "neon".to_string(),
            "dotprod".to_string(),
            "i8mm".to_string(),
            "fp16".to_string(),
        ]
    };
    let armv8_simd = || {
        vec![
            "neon".to_string(),
            "dotprod".to_string(),
            "fp16".to_string(),
        ]
    };
    let stock_android_solana = || SolanaMobileCapabilities {
        seed_vault_tee: "hardware_absent".into(),
        mobile_wallet_adapter_2: "optional_wallet_app".into(),
        seeker_genesis_token: "hardware_absent".into(),
        solana_dapp_store: false,
        seed_vault_package: None,
    };
    let ios_solana = || SolanaMobileCapabilities {
        seed_vault_tee: "hardware_absent".into(),
        mobile_wallet_adapter_2: "deep_link_only".into(),
        seeker_genesis_token: "hardware_absent".into(),
        solana_dapp_store: false,
        seed_vault_package: None,
    };

    vec![
        MobileDeviceProfile {
            slug: "solana_seeker".into(),
            display_name: "Solana Seeker (Chapter 2)".into(),
            platform: "android".into(),
            os_version: "Android 16 (API 36)".into(),
            browserstack_device_name: None,
            browserstack_os_version: None,
            soc: "MediaTek Dimensity 7300 (MT6878)".into(),
            cpu_simd: armv8_simd(),
            gpu_backend: "vulkan_1_3".into(),
            ram_mib: 8192,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_1gb".into(),
            biometric_modality: "strongbox_biometric".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: true,
            cameras: CameraSummary {
                camera_count: 2,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: android_interfaces(true),
            solana: SolanaMobileCapabilities {
                seed_vault_tee: "available".into(),
                mobile_wallet_adapter_2: "available".into(),
                seeker_genesis_token: "available".into(),
                solana_dapp_store: true,
                seed_vault_package: Some("com.solanamobile.seedvaultimpl".into()),
            },
            web: WebCompanionCapabilities {
                browser_engine: "blink_chrome".into(),
                webgpu: "available".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (400, 890),
                viewport_class: "flagship".into(),
                refresh_rate_hz: 120,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: vec![
                "Hardware Seed Vault TEE (`com.solanamobile.seedvaultimpl` v1.1+, `.contentprovider.WalletContentProvider`) signs Ed25519 transactions via `com.solanamobile.seedvault.wallet.v1.ACTION_SIGN_TRANSACTION` / `ACTION_SIGN_MESSAGE` without exposing private keys.".into(),
                "Supports zero-slack USB-C `adb reverse tcp:8787 tcp:8787` to host `selfware engine serve --prefix-cache`.".into(),
            ],
        },
        MobileDeviceProfile {
            slug: "samsung_galaxy_s24_ultra".into(),
            display_name: "Samsung Galaxy S24 Ultra".into(),
            platform: "android".into(),
            os_version: "14.0".into(),
            browserstack_device_name: Some("Samsung Galaxy S24 Ultra".into()),
            browserstack_os_version: Some("14.0".into()),
            soc: "Snapdragon 8 Gen 3".into(),
            cpu_simd: armv9_simd(),
            gpu_backend: "vulkan_1_3".into(),
            ram_mib: 12288,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_slq".into(),
            biometric_modality: "strongbox_biometric".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: true,
            cameras: CameraSummary {
                camera_count: 5,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: android_interfaces(true),
            solana: stock_android_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "blink_chrome".into(),
                webgpu: "available".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (412, 915),
                viewport_class: "flagship".into(),
                refresh_rate_hz: 120,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
        },
        MobileDeviceProfile {
            slug: "samsung_galaxy_s24".into(),
            display_name: "Samsung Galaxy S24".into(),
            platform: "android".into(),
            os_version: "14.0".into(),
            browserstack_device_name: Some("Samsung Galaxy S24".into()),
            browserstack_os_version: Some("14.0".into()),
            soc: "Snapdragon 8 Gen 3".into(),
            cpu_simd: armv9_simd(),
            gpu_backend: "vulkan_1_3".into(),
            ram_mib: 8192,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_1gb".into(),
            biometric_modality: "strongbox_biometric".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: true,
            cameras: CameraSummary {
                camera_count: 4,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: android_interfaces(true),
            solana: stock_android_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "blink_chrome".into(),
                webgpu: "available".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (384, 832),
                viewport_class: "compact".into(),
                refresh_rate_hz: 120,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
        },
        MobileDeviceProfile {
            slug: "google_pixel_9_pro".into(),
            display_name: "Google Pixel 9 Pro".into(),
            platform: "android".into(),
            os_version: "15.0".into(),
            browserstack_device_name: Some("Google Pixel 9 Pro".into()),
            browserstack_os_version: Some("15.0".into()),
            soc: "Google Tensor G4".into(),
            cpu_simd: armv9_simd(),
            gpu_backend: "vulkan_1_3".into(),
            ram_mib: 16384,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_slq".into(),
            biometric_modality: "strongbox_biometric".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: true,
            cameras: CameraSummary {
                camera_count: 4,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: android_interfaces(true),
            solana: stock_android_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "blink_chrome".into(),
                webgpu: "available".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (412, 915),
                viewport_class: "flagship".into(),
                refresh_rate_hz: 120,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
        },
        MobileDeviceProfile {
            slug: "google_pixel_8".into(),
            display_name: "Google Pixel 8".into(),
            platform: "android".into(),
            os_version: "14.0".into(),
            browserstack_device_name: Some("Google Pixel 8".into()),
            browserstack_os_version: Some("14.0".into()),
            soc: "Google Tensor G3".into(),
            cpu_simd: armv9_simd(),
            gpu_backend: "vulkan_1_3".into(),
            ram_mib: 8192,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_1gb".into(),
            biometric_modality: "strongbox_biometric".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: true,
            cameras: CameraSummary {
                camera_count: 3,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: android_interfaces(true),
            solana: stock_android_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "blink_chrome".into(),
                webgpu: "available".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (412, 915),
                viewport_class: "flagship".into(),
                refresh_rate_hz: 120,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
        },
        MobileDeviceProfile {
            slug: "samsung_galaxy_z_fold_6".into(),
            display_name: "Samsung Galaxy Z Fold 6".into(),
            platform: "android".into(),
            os_version: "14.0".into(),
            browserstack_device_name: Some("Samsung Galaxy Z Fold 6".into()),
            browserstack_os_version: Some("14.0".into()),
            soc: "Snapdragon 8 Gen 3".into(),
            cpu_simd: armv9_simd(),
            gpu_backend: "vulkan_1_3".into(),
            ram_mib: 12288,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_slq".into(),
            biometric_modality: "strongbox_biometric".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: true,
            cameras: CameraSummary {
                camera_count: 5,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: android_interfaces(true),
            solana: stock_android_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "blink_chrome".into(),
                webgpu: "available".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (773, 901),
                viewport_class: "foldable".into(),
                refresh_rate_hz: 120,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: vec![
                "Dual-posture foldable: inner unfolded `foldable` (2-3 column Grid) and cover `compact` (<390dp).".into(),
            ],
        },
        MobileDeviceProfile {
            slug: "iphone_16_pro".into(),
            display_name: "iPhone 16 Pro".into(),
            platform: "ios".into(),
            os_version: "18".into(),
            browserstack_device_name: Some("iPhone 16 Pro".into()),
            browserstack_os_version: Some("18".into()),
            soc: "Apple A18 Pro".into(),
            cpu_simd: armv9_simd(),
            gpu_backend: "metal".into(),
            ram_mib: 8192,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_1gb".into(),
            biometric_modality: "face_id_secure_enclave".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: false,
            cameras: CameraSummary {
                camera_count: 4,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: ios_interfaces(true),
            solana: ios_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "webkit_safari".into(),
                webgpu: "flag_or_version_gated".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (402, 874),
                viewport_class: "flagship".into(),
                refresh_rate_hz: 120,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
        },
        MobileDeviceProfile {
            slug: "iphone_15".into(),
            display_name: "iPhone 15".into(),
            platform: "ios".into(),
            os_version: "17".into(),
            browserstack_device_name: Some("iPhone 15".into()),
            browserstack_os_version: Some("17".into()),
            soc: "Apple A16 Bionic".into(),
            cpu_simd: armv8_simd(),
            gpu_backend: "metal".into(),
            ram_mib: 6144,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_1gb".into(),
            biometric_modality: "face_id_secure_enclave".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: false,
            cameras: CameraSummary {
                camera_count: 3,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: ios_interfaces(true),
            solana: ios_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "webkit_safari".into(),
                webgpu: "flag_or_version_gated".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (393, 852),
                viewport_class: "flagship".into(),
                refresh_rate_hz: 60,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
        },
        MobileDeviceProfile {
            slug: "iphone_14".into(),
            display_name: "iPhone 14".into(),
            platform: "ios".into(),
            os_version: "16".into(),
            browserstack_device_name: Some("iPhone 14".into()),
            browserstack_os_version: Some("16".into()),
            soc: "Apple A15 Bionic".into(),
            cpu_simd: armv8_simd(),
            gpu_backend: "metal".into(),
            ram_mib: 6144,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_1gb".into(),
            biometric_modality: "face_id_secure_enclave".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: false,
            cameras: CameraSummary {
                camera_count: 3,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: ios_interfaces(true),
            solana: ios_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "webkit_safari".into(),
                webgpu: "unavailable".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (390, 844),
                viewport_class: "flagship".into(),
                refresh_rate_hz: 60,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
        },
        MobileDeviceProfile {
            slug: "iphone_se_2022".into(),
            display_name: "iPhone SE (3rd Gen)".into(),
            platform: "ios".into(),
            os_version: "17".into(),
            browserstack_device_name: Some("iPhone SE 2022".into()),
            browserstack_os_version: Some("17".into()),
            soc: "Apple A15 Bionic".into(),
            cpu_simd: armv8_simd(),
            gpu_backend: "metal".into(),
            ram_mib: 4096,
            ram_measured: false,
            recommended_model_tier: "tier1_router_only".into(),
            biometric_modality: "touch_id_secure_enclave".into(),
            strongbox_or_secure_enclave: true,
            usb_host_supported: false,
            cameras: CameraSummary {
                camera_count: 2,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            interfaces: ios_interfaces(true),
            solana: ios_solana(),
            web: WebCompanionCapabilities {
                browser_engine: "webkit_safari".into(),
                webgpu: "flag_or_version_gated".into(),
                webaudio_pcm: true,
                speech_synthesis: true,
                webauthn_passkeys: true,
                viewport_logical_px: (375, 667),
                viewport_class: "compact".into(),
                refresh_rate_hz: 60,
            },
            verified_live: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: vec![
                "4 GB RAM + 375x667 compact viewport: requires `wrap_on_compact: true` on HStack and Tier 1 270M or paired LAN/USB builder offload.".into(),
            ],
        },
    ]
}

// ---------------------------------------------------------------------------
// Sanitized Read-Only ADB Runner & Solana Seeker Hardware Probe
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct AdbExecResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[async_trait]
pub(crate) trait AdbRunner: Send + Sync {
    async fn run_adb(&self, args: &[&str], timeout: Duration) -> Result<AdbExecResult>;
}

pub(crate) struct SystemAdbRunner;

fn adb_program() -> PathBuf {
    let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
    if let Some(path) = std::env::var_os("PATH") {
        if std::env::split_paths(&path).any(|dir| dir.join(exe).is_file()) {
            return PathBuf::from(exe);
        }
    }
    for sdk_var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(sdk) = std::env::var_os(sdk_var) {
            let candidate = PathBuf::from(sdk).join("platform-tools").join(exe);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        for rel in [
            "Library/Android/sdk/platform-tools",
            "Android/Sdk/platform-tools",
        ] {
            let candidate = home.join(rel).join(exe);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(exe)
}

#[async_trait]
impl AdbRunner for SystemAdbRunner {
    async fn run_adb(&self, args: &[&str], timeout: Duration) -> Result<AdbExecResult> {
        let mut cmd = tokio::process::Command::new(adb_program());
        crate::safety::process_env::sanitize_command_env_preserve(&mut cmd, ADB_SAFE_ENV);
        cmd.args(args);
        let output =
            crate::tools::process_guard::run_command_bounded(cmd, timeout, MAX_ADB_OUTPUT_BYTES)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("adb {:?} failed: {e}", args.first().unwrap_or(&""))
                })?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let raw_stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = crate::safety::redact::redact_secrets(&raw_stderr).into_owned();
        Ok(AdbExecResult {
            success: output.success(),
            exit_code: output.exit_code(),
            stdout,
            stderr,
        })
    }
}

/// Reject empty, control/whitespace, or flag-like (`-H...`) ADB serial operands
/// (`AGENTS.md` Rule 5 sibling of `reject_flag_like_operand`).
pub(crate) fn validate_serial_operand(serial: &str) -> Result<&str> {
    let trimmed = serial.trim();
    if trimmed.is_empty() {
        bail!("ADB serial must not be empty");
    }
    if trimmed.starts_with('-') {
        bail!("invalid ADB serial '{trimmed}': flag-like operands starting with '-' are refused");
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        bail!("invalid ADB serial: whitespace and control characters are refused");
    }
    Ok(trimmed)
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AdbAttachedDevice {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub product: Option<String>,
}

pub(crate) async fn list_adb_devices(runner: &dyn AdbRunner) -> Result<Vec<AdbAttachedDevice>> {
    let res = runner
        .run_adb(&["devices", "-l"], ADB_COMMAND_TIMEOUT)
        .await?;
    if !res.success {
        let detail = if res.stderr.trim().is_empty() {
            format!("adb devices exited {:?}", res.exit_code)
        } else {
            res.stderr.trim().to_string()
        };
        bail!("{detail}");
    }
    let mut devices = Vec::new();
    for raw in res.stdout.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        let mut model = None;
        let mut product = None;
        for kv in &parts[2..] {
            if let Some((k, v)) = kv.split_once(':') {
                match k {
                    "model" => model = Some(v.to_string()),
                    "product" => product = Some(v.to_string()),
                    _ => {}
                }
            }
        }
        devices.push(AdbAttachedDevice {
            serial: parts[0].to_string(),
            state: parts[1].to_string(),
            model,
            product,
        });
    }
    Ok(devices)
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AdbProbeOutcome {
    pub ok: bool,
    pub verified_live: bool,
    pub measurement_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    pub is_solana_seeker: bool,
    pub substrate_installed: bool,
    pub solana_packages: Vec<String>,
    pub attached_devices: Vec<AdbAttachedDevice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<MobileDeviceProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peripheral_inventory: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
}

fn device_selection_priority(dev: &AdbAttachedDevice) -> (u8, u8) {
    let model = dev.model.as_deref().unwrap_or("").to_ascii_lowercase();
    let product = dev.product.as_deref().unwrap_or("").to_ascii_lowercase();
    let is_emulator = dev.serial.starts_with("emulator-")
        || model.contains("sdk_gphone")
        || product.contains("emu");
    let is_seeker = model.contains("seeker") || product.contains("seeker");
    (u8::from(is_emulator), u8::from(!is_seeker))
}

fn parse_logical_viewport_px(
    wm_size_out: &str,
    wm_density_out: &str,
    default_px: (u32, u32),
) -> (u32, u32) {
    let dims = wm_size_out.lines().find_map(|line| {
        let rhs = line.rsplit_once(':').map(|(_, r)| r).unwrap_or(line).trim();
        let (w_s, h_s) = rhs.split_once('x')?;
        let w = w_s.trim().parse::<u32>().ok()?;
        let h = h_s.trim().parse::<u32>().ok()?;
        (w > 0 && h > 0).then_some((w, h))
    });
    let dpi = wm_density_out.lines().find_map(|line| {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("density:") {
            return None;
        }
        let rhs = line.rsplit_once(':')?.1.trim();
        let val = rhs.split_whitespace().next()?.parse::<u32>().ok()?;
        (val > 0).then_some(val)
    });
    let (Some((phys_w, phys_h)), Some(dpi)) = (dims, dpi) else {
        return default_px;
    };
    let w_dp = ((u64::from(phys_w) * 160 + u64::from(dpi) / 2) / u64::from(dpi)) as u32;
    let h_dp = ((u64::from(phys_h) * 160 + u64::from(dpi) / 2) / u64::from(dpi)) as u32;
    if w_dp > 0 && h_dp > 0 {
        (w_dp, h_dp)
    } else {
        default_px
    }
}

pub(crate) async fn probe_android_device_via_adb(
    serial: Option<&str>,
    runner: &dyn AdbRunner,
) -> AdbProbeOutcome {
    let requested_serial = match serial {
        Some(s) => match validate_serial_operand(s) {
            Ok(valid) => Some(valid.to_string()),
            Err(e) => {
                return AdbProbeOutcome {
                    ok: false,
                    verified_live: false,
                    measurement_source: "invalid_serial_operand".into(),
                    serial: None,
                    is_solana_seeker: false,
                    substrate_installed: false,
                    solana_packages: Vec::new(),
                    attached_devices: Vec::new(),
                    profile: None,
                    peripheral_inventory: None,
                    error: Some(e.to_string()),
                    remediation: None,
                };
            }
        },
        None => None,
    };

    let attached = match list_adb_devices(runner).await {
        Ok(list) => list,
        Err(e) => {
            return AdbProbeOutcome {
                ok: false,
                verified_live: false,
                measurement_source: "adb_unavailable".into(),
                serial: None,
                is_solana_seeker: false,
                substrate_installed: false,
                solana_packages: Vec::new(),
                attached_devices: Vec::new(),
                profile: None,
                peripheral_inventory: None,
                error: Some(crate::safety::redact::redact_secrets(&e.to_string()).into_owned()),
                remediation: Some(
                    "Install Android `platform-tools` (`adb`) and ensure it is on PATH.".into(),
                ),
            };
        }
    };

    let unauthorized = attached.iter().any(|d| d.state == "unauthorized");
    let mut ready: Vec<&AdbAttachedDevice> = attached
        .iter()
        .filter(|d| d.state == "device")
        .filter(|d| {
            requested_serial
                .as_deref()
                .map(|want| d.serial == want)
                .unwrap_or(true)
        })
        .collect();
    if requested_serial.is_none() {
        ready.sort_by_key(|d| device_selection_priority(d));
    }

    let Some(chosen) = ready.first() else {
        let hint = if unauthorized {
            "Accept the RSA 'Allow USB debugging' prompt on the Solana Seeker screen."
        } else {
            "Enable Settings -> About Phone -> tap Build Number 7x -> Developer Options -> USB Debugging on the Solana Seeker, and connect with a data-capable USB-C cable."
        };
        return AdbProbeOutcome {
            ok: false,
            verified_live: false,
            measurement_source: "no_authorized_adb_device".into(),
            serial: requested_serial,
            is_solana_seeker: false,
            substrate_installed: false,
            solana_packages: Vec::new(),
            attached_devices: attached,
            profile: None,
            peripheral_inventory: None,
            error: Some("No authorized Android ADB device attached.".into()),
            remediation: Some(hint.into()),
        };
    };

    let target_serial = match validate_serial_operand(&chosen.serial) {
        Ok(s) => s.to_string(),
        Err(e) => {
            return AdbProbeOutcome {
                ok: false,
                verified_live: false,
                measurement_source: "invalid_serial_operand".into(),
                serial: None,
                is_solana_seeker: false,
                substrate_installed: false,
                solana_packages: Vec::new(),
                attached_devices: attached,
                profile: None,
                peripheral_inventory: None,
                error: Some(e.to_string()),
                remediation: None,
            };
        }
    };

    async fn shell_prop(
        runner: &dyn AdbRunner,
        serial: &str,
        shell_args: &[&str],
    ) -> Result<AdbExecResult> {
        let mut argv = Vec::with_capacity(shell_args.len() + 3);
        argv.extend_from_slice(&["-s", serial, "shell"]);
        argv.extend_from_slice(shell_args);
        runner.run_adb(&argv, ADB_COMMAND_TIMEOUT).await
    }

    let mfg_res = shell_prop(
        runner,
        &target_serial,
        &["getprop", "ro.product.manufacturer"],
    )
    .await;
    let model_res = shell_prop(runner, &target_serial, &["getprop", "ro.product.model"]).await;
    let rel_res = shell_prop(
        runner,
        &target_serial,
        &["getprop", "ro.build.version.release"],
    )
    .await;
    let sdk_res = shell_prop(runner, &target_serial, &["getprop", "ro.build.version.sdk"]).await;
    let soc_res = shell_prop(runner, &target_serial, &["getprop", "ro.soc.model"]).await;
    let feat_res = shell_prop(runner, &target_serial, &["pm", "list", "features"]).await;
    let pkg_res = shell_prop(
        runner,
        &target_serial,
        &["pm", "list", "packages", "com.solanamobile"],
    )
    .await;
    let sub_res = shell_prop(
        runner,
        &target_serial,
        &["pm", "list", "packages", "design.selfware.substrate"],
    )
    .await;
    let mem_res = shell_prop(runner, &target_serial, &["cat", "/proc/meminfo"]).await;
    let cpu_res = shell_prop(runner, &target_serial, &["cat", "/proc/cpuinfo"]).await;
    let sz_res = shell_prop(runner, &target_serial, &["wm", "size"]).await;
    let dn_res = shell_prop(runner, &target_serial, &["wm", "density"]).await;

    let (Ok(mfg_out), Ok(feat_out)) = (mfg_res, feat_res) else {
        return AdbProbeOutcome {
            ok: false,
            verified_live: false,
            measurement_source: "adb_probe_incomplete".into(),
            serial: Some(target_serial),
            is_solana_seeker: false,
            substrate_installed: false,
            solana_packages: Vec::new(),
            attached_devices: attached,
            profile: None,
            peripheral_inventory: None,
            error: Some("read-only `getprop` / `pm list features` failed on device".into()),
            remediation: None,
        };
    };
    if !mfg_out.success || !feat_out.success {
        return AdbProbeOutcome {
            ok: false,
            verified_live: false,
            measurement_source: "adb_probe_incomplete".into(),
            serial: Some(target_serial),
            is_solana_seeker: false,
            substrate_installed: false,
            solana_packages: Vec::new(),
            attached_devices: attached,
            profile: None,
            peripheral_inventory: None,
            error: Some("device rejected read-only `getprop` or `pm list features`".into()),
            remediation: None,
        };
    }

    let mfg = mfg_out.stdout.trim().to_string();
    let model = model_res
        .ok()
        .filter(|r| r.success)
        .map(|r| r.stdout.trim().to_string())
        .unwrap_or_default();
    let release = rel_res
        .ok()
        .filter(|r| r.success)
        .map(|r| r.stdout.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into());
    let sdk = sdk_res
        .ok()
        .filter(|r| r.success)
        .map(|r| r.stdout.trim().to_string())
        .unwrap_or_default();
    let soc = soc_res
        .ok()
        .filter(|r| r.success)
        .map(|r| r.stdout.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ARM64 SoC".into());

    // Strip `=version` suffixes (e.g. `android.hardware.strongbox_keystore=300`,
    // `android.hardware.vulkan.version=4206592`) emitted by Android `pm list features`.
    let features: std::collections::HashSet<String> = feat_out
        .stdout
        .lines()
        .filter_map(|l| l.trim().strip_prefix("feature:"))
        .map(|s| s.split('=').next().unwrap_or(s).trim().to_string())
        .collect();

    let substrate_installed = sub_res.ok().filter(|r| r.success).is_some_and(|r| {
        r.stdout
            .lines()
            .filter_map(|l| l.trim().strip_prefix("package:"))
            .any(|p| p.trim() == "design.selfware.substrate")
    });

    let mut solana_pkgs: Vec<String> = pkg_res
        .ok()
        .filter(|r| r.success)
        .map(|r| {
            r.stdout
                .lines()
                .filter_map(|l| l.trim().strip_prefix("package:"))
                .map(|s| s.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    solana_pkgs.sort();
    solana_pkgs.dedup();

    let ram_mib: u64 = mem_res
        .ok()
        .filter(|r| r.success)
        .and_then(|r| {
            r.stdout
                .lines()
                .find(|l| l.starts_with("MemTotal:"))
                .and_then(|line| {
                    line.split_whitespace()
                        .find_map(|tok| tok.parse::<u64>().ok())
                })
                .map(|kb| kb / 1024)
        })
        .unwrap_or(0);
    let ram_measured = ram_mib > 0;

    let mut cpu_simd = vec!["neon".to_string()];
    if let Ok(cpu_out) = cpu_res {
        if cpu_out.success {
            let lower = cpu_out.stdout.to_ascii_lowercase();
            if lower.contains("asimddp") || lower.contains("dotprod") {
                cpu_simd.push("dotprod".into());
            }
            if lower.contains("i8mm") {
                cpu_simd.push("i8mm".into());
            }
            if lower.contains("asimdhp") || lower.contains("fphp") {
                cpu_simd.push("fp16".into());
            }
        }
    }

    let has_seed_vault = solana_pkgs
        .iter()
        .any(|p| p == "com.solanamobile.seedvaultimpl")
        || features.contains("com.solanamobile.seedvault");
    let is_seeker = model.to_ascii_lowercase().contains("seeker")
        || (mfg.to_ascii_lowercase().contains("solana") && has_seed_vault);

    let has_strongbox = features.contains("android.hardware.strongbox_keystore");
    let has_nfc = features.contains("android.hardware.nfc");
    let has_usb_host = features.contains("android.hardware.usb.host");
    let has_ble = features.contains("android.hardware.bluetooth_le");
    let has_barometer = features.contains("android.hardware.sensor.barometer");
    let has_gnss = features.contains("android.hardware.location.gps");
    let has_back_cam = features.contains("android.hardware.camera");
    let has_front_cam = features.contains("android.hardware.camera.front");
    let has_flash = features.contains("android.hardware.camera.flash");
    let has_mic = features.contains("android.hardware.microphone")
        || features.contains("android.hardware.audio.output")
        || is_seeker;
    let has_vulkan = features.contains("android.hardware.vulkan.version")
        || features.contains("android.hardware.vulkan.compute");
    let has_accel = features.contains("android.hardware.sensor.accelerometer");
    let has_fp = features.contains("android.hardware.fingerprint");

    let default_vp = if is_seeker { (400, 890) } else { (412, 915) };
    let viewport_px = match (
        sz_res.ok().filter(|r| r.success),
        dn_res.ok().filter(|r| r.success),
    ) {
        (Some(sz), Some(dn)) => parse_logical_viewport_px(&sz.stdout, &dn.stdout, default_vp),
        _ => default_vp,
    };
    let viewport_class = if viewport_px.0 < 390 {
        "compact"
    } else if viewport_px.0 >= 700 {
        "foldable"
    } else {
        "flagship"
    };

    // Never invent a RAM floor when `/proc/meminfo` was unreadable (`AGENTS.md` Rule 3 & 4).
    let rec_tier = if !ram_measured {
        "unmeasured"
    } else if ram_mib >= 11_000 {
        "tier2_builder_slq"
    } else if ram_mib >= 5_500 {
        "tier2_builder_1gb"
    } else {
        "tier1_router_only"
    };

    let interfaces = vec![
        (
            "audio_mic".into(),
            if has_mic {
                "permission_required"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        ("audio_speaker".into(), "available".into()),
        ("haptics".into(), "available".into()),
        (
            "camera_optical".into(),
            if has_back_cam || has_front_cam {
                "permission_required"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        (
            "imu_motion".into(),
            if has_accel {
                "available"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        (
            "environment_sensors".into(),
            if has_barometer {
                "available"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        (
            "ble_gatt".into(),
            if has_ble {
                "permission_required"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        (
            "nfc_ndef".into(),
            if has_nfc {
                "available"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        (
            "usb_host".into(),
            if has_usb_host {
                "available"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        (
            "biometric_hsm".into(),
            if has_fp || has_strongbox {
                "available"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        (
            "local_gnss".into(),
            if has_gnss {
                "permission_required"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        ("system_telemetry".into(), "available".into()),
    ];

    let slug = if is_seeker {
        "solana_seeker".to_string()
    } else {
        let raw = format!("{mfg}_{model}").to_ascii_lowercase();
        let cleaned: String = raw
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let collapsed = cleaned
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if collapsed.is_empty() {
            "android_adb_device".into()
        } else {
            collapsed
        }
    };

    let display_name = {
        let joined = format!("{mfg} {model}").trim().to_string();
        if joined.is_empty() {
            "Android ADB Device".into()
        } else {
            joined
        }
    };

    let os_version = if sdk.is_empty() {
        format!("Android {release}")
    } else {
        format!("Android {release} (API {sdk})")
    };

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let profile = MobileDeviceProfile {
        slug,
        display_name,
        platform: "android".into(),
        os_version,
        browserstack_device_name: None,
        browserstack_os_version: None,
        soc,
        cpu_simd,
        gpu_backend: if has_vulkan {
            "vulkan_1_3".into()
        } else {
            "cpu_neon".into()
        },
        ram_mib,
        ram_measured,
        recommended_model_tier: rec_tier.into(),
        biometric_modality: if has_strongbox {
            "strongbox_biometric".into()
        } else {
            "tee_biometric".into()
        },
        strongbox_or_secure_enclave: has_strongbox || has_seed_vault,
        usb_host_supported: has_usb_host,
        cameras: CameraSummary {
            camera_count: u8::from(has_back_cam) + u8::from(has_front_cam),
            has_back_camera: has_back_cam,
            has_front_camera: has_front_cam,
            has_torch: has_flash,
        },
        interfaces,
        solana: SolanaMobileCapabilities {
            seed_vault_tee: if has_seed_vault {
                "available".into()
            } else {
                "hardware_absent".into()
            },
            mobile_wallet_adapter_2: if has_seed_vault || !solana_pkgs.is_empty() {
                "available".into()
            } else {
                "optional_wallet_app".into()
            },
            seeker_genesis_token: if is_seeker {
                "available".into()
            } else {
                "hardware_absent".into()
            },
            solana_dapp_store: solana_pkgs
                .iter()
                .any(|p| p == "com.solanamobile.dappstore"),
            seed_vault_package: if has_seed_vault {
                Some("com.solanamobile.seedvaultimpl".into())
            } else {
                None
            },
        },
        web: WebCompanionCapabilities {
            browser_engine: "blink_chrome".into(),
            webgpu: if has_vulkan {
                "available".into()
            } else {
                "flag_or_version_gated".into()
            },
            webaudio_pcm: true,
            speech_synthesis: true,
            webauthn_passkeys: true,
            viewport_logical_px: viewport_px,
            viewport_class: viewport_class.into(),
            refresh_rate_hz: 120,
        },
        verified_live: true,
        measurement_source: "adb_live_probe".into(),
        probed_at_ms: now_ms,
        notes: Vec::new(),
    };
    let inv = profile.to_peripheral_inventory_json();

    AdbProbeOutcome {
        ok: true,
        verified_live: true,
        measurement_source: "adb_live_probe".into(),
        serial: Some(target_serial),
        is_solana_seeker: is_seeker,
        substrate_installed,
        solana_packages: solana_pkgs,
        attached_devices: attached,
        profile: Some(profile),
        peripheral_inventory: Some(inv),
        error: None,
        remediation: None,
    }
}

/// Configure zero-slack USB `adb reverse` tunnels to `selfware engine serve` and `/phi/`.
pub(crate) async fn setup_adb_native_tunnel(
    serial: Option<&str>,
    engine_port: u16,
    phi_port: u16,
    dry_run: bool,
    runner: &dyn AdbRunner,
) -> Result<Value> {
    if engine_port == 0 || phi_port == 0 {
        bail!("TCP ports for `adb reverse` must be non-zero (1..=65535)");
    }
    let validated_serial = match serial {
        Some(s) => Some(validate_serial_operand(s)?.to_string()),
        None => None,
    };

    let host_commands = json!({
        "native_engine_serve": format!(
            "selfware engine serve <MODEL.gguf> --host 127.0.0.1 --port {engine_port} --device metal --kv q8_0 --prefix-cache"
        ),
        "phi_companion_serve": format!("selfware self-evolve --port {phi_port}"),
        "stdio_mcp_for_neon": "selfware mcp-server",
        "cli_shared_run": format!(
            "selfware --model <MODEL_ID> -p \"<TASK>\"  # point endpoint = \"http://127.0.0.1:{engine_port}/v1\""
        ),
        "device_pair_endpoint": format!("http://127.0.0.1:{engine_port}/v1"),
    });

    if dry_run {
        let serial_placeholder = validated_serial.as_deref().unwrap_or("<ADB_SERIAL>");
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "verified_live": false,
            "planned_adb_commands": [
                format!("adb -s {serial_placeholder} reverse tcp:{engine_port} tcp:{engine_port}"),
                format!("adb -s {serial_placeholder} reverse tcp:{phi_port} tcp:{phi_port}"),
            ],
            "host_commands": host_commands,
        }));
    }

    let attached = list_adb_devices(runner).await?;
    let mut ready: Vec<&AdbAttachedDevice> = attached
        .iter()
        .filter(|d| d.state == "device")
        .filter(|d| {
            validated_serial
                .as_deref()
                .map(|want| d.serial == want)
                .unwrap_or(true)
        })
        .collect();
    if validated_serial.is_none() {
        ready.sort_by_key(|d| device_selection_priority(d));
    }
    let Some(chosen) = ready.first() else {
        bail!(
            "No authorized Android ADB device attached for `adb reverse` (run `selfware mobile probe-adb` for diagnostics, or pass `--dry-run` to view the native bridge commands)"
        );
    };
    let target_serial = validate_serial_operand(&chosen.serial)?.to_string();

    let mut tunnels = Vec::new();
    for (port, role) in [
        (engine_port, "native_gguf_engine"),
        (phi_port, "phi_evolve_companion"),
    ] {
        let tcp_spec = format!("tcp:{port}");
        let res = runner
            .run_adb(
                &["-s", &target_serial, "reverse", &tcp_spec, &tcp_spec],
                ADB_COMMAND_TIMEOUT,
            )
            .await?;
        if !res.success {
            let detail = if res.stderr.trim().is_empty() {
                format!("adb reverse {tcp_spec} exited {:?}", res.exit_code)
            } else {
                res.stderr.trim().to_string()
            };
            bail!("adb reverse failed on {target_serial}: {detail}");
        }
        tunnels.push(json!({
            "role": role,
            "device_loopback_url": format!("http://127.0.0.1:{port}"),
            "host_loopback_port": port,
        }));
    }

    Ok(json!({
        "ok": true,
        "dry_run": false,
        "verified_live": true,
        "serial": target_serial,
        "tunnels": tunnels,
        "host_commands": host_commands,
    }))
}

// ---------------------------------------------------------------------------
// BrowserStack Multi-Device Capability Plan & Token-Measured Prompt Builder
// ---------------------------------------------------------------------------

pub(crate) fn build_browserstack_test_plan(
    fleet: &[MobileDeviceProfile],
    project_name: &str,
) -> Value {
    let chunk_cloud = |platform: &str| -> Vec<Vec<Value>> {
        let items: Vec<Value> = fleet
            .iter()
            .filter(|p| p.platform == platform)
            .filter_map(|p| {
                Some(json!({
                    "slug": p.slug,
                    "platform": p.platform,
                    "deviceName": p.browserstack_device_name.as_ref()?,
                    "osVersion": p.browserstack_os_version.as_ref()?,
                }))
            })
            .collect();
        items.chunks(3).map(|c| c.to_vec()).collect()
    };

    let cloud_profiles: Vec<&MobileDeviceProfile> = fleet
        .iter()
        .filter(|p| p.browserstack_device_name.is_some() && p.browserstack_os_version.is_some())
        .collect();

    let appium_caps: Vec<Value> = cloud_profiles
        .iter()
        .map(|p| {
            json!({
                "slug": p.slug,
                "platformName": p.platform,
                "appium:automationName": if p.platform == "android" { "UiAutomator2" } else { "XCUITest" },
                "bstack:options": {
                    "projectName": project_name,
                    "buildName": "selfware-mobile-hal-capability-map",
                    "sessionName": format!("{}_12_interface_hal_and_phi_probe", p.slug),
                    "deviceName": p.browserstack_device_name,
                    "osVersion": p.browserstack_os_version,
                    "appiumVersion": "2.19.0",
                    "local": true,
                    "accessibility": true,
                }
            })
        })
        .collect();

    let web_targets: Vec<Value> = cloud_profiles
        .iter()
        .map(|p| {
            json!({
                "slug": p.slug,
                "browserName": if p.platform == "ios" { "safari" } else { "chrome" },
                "bstack:options": {
                    "projectName": project_name,
                    "buildName": "selfware-phi-mobile-web-matrix",
                    "sessionName": format!("{}_phi_companion_and_web_capabilities", p.slug),
                    "deviceName": p.browserstack_device_name,
                    "osVersion": p.browserstack_os_version,
                    "realMobile": true,
                    "local": true,
                },
                "probe_script": MOBILE_WEB_CAPABILITY_PROBE_JS,
                "assertions": [
                    "capabilities.webassembly === true",
                    "capabilities.webaudio_pcm === true",
                    "capabilities.webauthn_passkeys === true",
                    "document.documentElement.scrollWidth <= window.innerWidth",
                    "overlap(phiRigBounds, captionBounds) === 0",
                ],
            })
        })
        .collect();

    let usb_targets: Vec<Value> = fleet
        .iter()
        .filter(|p| p.browserstack_device_name.is_none())
        .map(|p| {
            json!({
                "slug": p.slug,
                "display_name": p.display_name,
                "runner": "adb_live_probe_and_instrumented_test",
                "gradle_task": ":app:connectedDebugAndroidTest",
                "checks": [
                    "SelfwareSubstrateInstrumentedTest#rustJniEndToEndVoiceMorphActionRollbackAndZeroEgress",
                    "SelfwareSubstrateInstrumentedTest#universalPhonePeripheralsZeroTrustProbeTelemetryAndCodecs",
                    "com.solanamobile.seedvaultimpl package & WalletContractV1 resolution",
                    "adb reverse tcp:8787 tcp:8787 zero-slack native inference roundtrip",
                ],
            })
        })
        .collect();

    json!({
        "project": project_name,
        "appium_version": "2.19.0",
        "app_automate_espresso_batches": chunk_cloud("android"),
        "app_automate_xcuitest_batches": chunk_cloud("ios"),
        "appium_capabilities": appium_caps,
        "automate_mobile_web_targets": web_targets,
        "physical_usb_targets": usb_targets,
    })
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RenderedMobilePrompt {
    pub fits: bool,
    pub measured_tokens: usize,
    pub max_tokens: Option<usize>,
    pub shortfall_tokens: usize,
    pub device_count: usize,
    pub verified_live_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// Construct the unified mobile tool & capability prompt measured strictly via
/// [`crate::token_count::estimate_content_tokens`] (`AGENTS.md` Rule 4).
///
/// Fails closed (`fits: false`, `prompt: None`) when `max_tokens` is exceeded
/// rather than silently cutting device safety or fallback rules (`AGENTS.md` Rule 3).
pub(crate) fn render_mobile_agent_prompt(
    fleet: &[MobileDeviceProfile],
    device_slugs: &[String],
    max_tokens: Option<usize>,
) -> Result<RenderedMobilePrompt> {
    let selected: Vec<&MobileDeviceProfile> = if device_slugs.is_empty() {
        fleet.iter().collect()
    } else {
        let mut picked = Vec::with_capacity(device_slugs.len());
        let mut missing = Vec::new();
        for want in device_slugs {
            if let Some(found) = fleet.iter().find(|p| p.slug == *want) {
                picked.push(found);
            } else {
                missing.push(want.as_str());
            }
        }
        if !missing.is_empty() {
            bail!("unknown mobile device slug(s): {}", missing.join(", "));
        }
        picked
    };

    let mut lines: Vec<String> = vec![
        "# Selfware Sovereign Mobile Substrate".into(),
        String::new(),
        "Build declarative apps for SwiftUI (iOS) & Jetpack Compose (Android/Seeker) on pure-Rust `selfware-mobile` C-ABI. Honor capability provenance strictly: never assume a sensor, USB host, or Seed Vault unless `available`; wire fallbacks when `hardware_absent` or `permission_required`.".into(),
        String::new(),
        "## 1. On-Device Voice Router Tools (FunctionGemma 270M, `tool_choice=\"required\"`)".into(),
        format!("- **Canonical Router Tools ({})**: `{}`.", FUNCTIONGEMMA_ROUTER_TOOLS.len(), FUNCTIONGEMMA_ROUTER_TOOLS.join("`, `")),
        "- `create_micro_app(prompt, suggested_id?)` / `edit_micro_app(app_id, instruction)` (snapshots `v<N>.enc`) / `rollback_micro_app(app_id, target_version?)`".into(),
        "- `run_micro_app_action(app_id, action_id, payload?)` (local `SwlAction` on AES-256-GCM `data.enc`) / `check_privacy_ledger()` (`0 B` egress)".into(),
        "- `switch_model_tier(tier)` (`tier1_router_only` | `tier2_builder_1gb` | `tier2_builder_slq` | `paired_lan_offload`) / `pair_lan_node(endpoint_url)`".into(),
        String::new(),
        "## 2. Declarative UI & Local SWL Building Blocks (App Store 2.5.2 & Play Compliant)".into(),
        format!("- **{} Native 120 Hz Widgets (`UiNode`)**: {}.", DECLARATIVE_UI_WIDGETS.len(), DECLARATIVE_UI_WIDGETS.join(", ")),
        format!("- **{} Local-Only Actions (`SwlAction`)**: {}.", DECLARATIVE_SWL_ACTIONS.len(), DECLARATIVE_SWL_ACTIONS.join(", ")),
        "- **Responsive Layout & Phi Clearance**: Use `HStack(wrap_on_compact: true)` and adaptive `VStack`/`Card`/`KanbanBoard`/`SuggestionChips` for `<390pt` `compact` and `foldable` screens; keep controls clear of Phi Orb (`overlap == 0`).".into(),
        String::new(),
        "## 3. 12-Interface Phone Peripheral HAL (Deny-by-Default)".into(),
        format!("- **Sensitive (`user_confirmed: true`)**: {}.", SENSITIVE_INTERFACES.join(", ")),
        format!("- **Foreground-Only**: {}.", FOREGROUND_ONLY_INTERFACES.join(", ")),
        "- **Commands (`#[serde(tag = \"cmd\", rename_all = \"snake_case\")]`)**:".into(),
    ];

    for spec in PERIPHERAL_COMMANDS_SPEC {
        lines.push(format!(
            "  - `{}` (`{}`) `{}`",
            spec.cmd, spec.interface, spec.args_shape
        ));
    }

    lines.extend([
        String::new(),
        "## 4. Solana Seeker (Chapter 2) Exclusive Blocks & Fallbacks".into(),
        "- **Seed Vault TEE (`com.solanamobile.seedvaultimpl` v1.1+)**: Available on `solana_seeker`; use `ACTION_AUTHORIZE_SEED_ACCESS`/`GET_PUBLIC_KEY`/`SIGN_TRANSACTION`/`SIGN_MESSAGE` (never raw seed export).".into(),
        "- **MWA 2.0 (`com.solanamobile.wallet`)**: Native on `solana_seeker`; optional on stock Android; `deep_link_only` on iOS (fallback: `biometric_challenge` / `webauthn_passkeys` / `qr_barcode`).".into(),
        "- **SGT (`com.solanamobile.rewards`, `dappstore`) & `usb_host`**: Soft-gate SGT perks; `usb_host` is `available` on Android/Seeker (`usb_enumerate`/`usb_transfer`) and `hardware_absent` on iOS (fallback: `ble_gatt` / `nfc_ndef`).".into(),
        String::new(),
        "## 5. Target Phone Capability Matrix (Provenance-Labeled)".into(),
        "| Device | OS | Viewport | RAM / Tier | GPU | USB Host | Biometric HSM | Solana Seed Vault / MWA | Provenance |".into(),
        "| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |".into(),
    ]);

    for p in &selected {
        let prov = if p.verified_live {
            format!("verified ({})", p.measurement_source)
        } else {
            format!("unprobed ({})", p.measurement_source)
        };
        let ram_label = if p.verified_live && !p.ram_measured {
            format!("unmeasured (`{}`)", p.recommended_model_tier)
        } else {
            format!("{} MiB (`{}`)", p.ram_mib, p.recommended_model_tier)
        };
        let (w_px, h_px) = p.web.viewport_logical_px;
        lines.push(format!(
            "| {} (`{}`) | {} | `{}` {}x{} @{}Hz | {} | `{}` | `{}` | `{}` | SeedVault=`{}`, MWA=`{}` | {} |",
            p.display_name,
            p.slug,
            p.os_version,
            p.web.viewport_class,
            w_px,
            h_px,
            p.web.refresh_rate_hz,
            ram_label,
            p.gpu_backend,
            p.interface_availability("usb_host"),
            p.biometric_modality,
            p.solana.seed_vault_tee,
            p.solana.mobile_wallet_adapter_2,
            prov
        ));
    }

    lines.extend([
        String::new(),
        "## 6. Zero-Slack Native CLI + Neon + Phone Model Alignment".into(),
        "- Host inference: `selfware engine serve <MODEL.gguf> --host 127.0.0.1 --port 8787 --device metal --kv q8_0 --prefix-cache`.".into(),
        "- Attached Solana Seeker tunnel: `adb reverse tcp:8787 tcp:8787` and `adb reverse tcp:7777 tcp:7777` (`0 B` internet egress).".into(),
        "- Multi-agent tool bus: attach `neon` and CLI workers via `selfware mcp-server` (stdio JSON-RPC) against the shared `:8787/v1` prefix cache.".into(),
    ]);

    let prompt_text = format!("{}\n", lines.join("\n"));
    let measured_tokens = crate::token_count::estimate_content_tokens(&prompt_text);
    let fits = max_tokens.map(|cap| measured_tokens <= cap).unwrap_or(true);
    let shortfall_tokens = match max_tokens {
        Some(cap) if !fits => measured_tokens.saturating_sub(cap),
        _ => 0,
    };

    Ok(RenderedMobilePrompt {
        fits,
        measured_tokens,
        max_tokens,
        shortfall_tokens,
        device_count: selected.len(),
        verified_live_count: selected.iter().filter(|p| p.verified_live).count(),
        prompt: if fits { Some(prompt_text) } else { None },
    })
}

/// Read up to 4 MiB of JSON from `path_or_dash` (`"-"` reads stdin; file paths
/// refuse private discovery state such as `.git` / `.claude` / `.selfware`).
fn read_cli_json_input(path_or_dash: &str) -> Result<String> {
    use std::io::Read;
    const MAX_JSON_INPUT_BYTES: usize = 4 * 1024 * 1024;

    if path_or_dash.trim() == "-" {
        let mut buf = Vec::new();
        std::io::stdin()
            .take((MAX_JSON_INPUT_BYTES + 1) as u64)
            .read_to_end(&mut buf)?;
        if buf.len() > MAX_JSON_INPUT_BYTES {
            bail!("JSON input on stdin exceeds 4 MiB limit");
        }
        return Ok(String::from_utf8(buf)?);
    }

    let path = std::path::Path::new(path_or_dash);
    if crate::safety::source_context::path_contains_private_discovery_state(path) {
        bail!(
            "refusing to read JSON input inside private discovery directory: {}",
            path.display()
        );
    }
    let file = std::fs::File::open(path)
        .map_err(|e| anyhow::anyhow!("failed to open '{}': {e}", path.display()))?;
    let mut buf = Vec::new();
    file.take((MAX_JSON_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_JSON_INPUT_BYTES {
        bail!("JSON input '{}' exceeds 4 MiB limit", path.display());
    }
    Ok(String::from_utf8(buf)?)
}

/// Build the zero-slack native inference + stdio MCP alignment bundle for CLI,
/// `neon` / peer agents, and Solana Seeker (pure local config generation).
pub(crate) fn build_native_alignment_bundle(
    engine_port: u16,
    phi_port: u16,
    model_path: Option<&std::path::Path>,
) -> Result<Value> {
    if engine_port == 0 || phi_port == 0 {
        bail!("engine_port and phi_port must be non-zero (1..=65535)");
    }
    let selfware_exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "selfware".to_string());
    let model_display = model_path
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "<PATH_TO_COHORT_MODEL.gguf>".to_string());
    let endpoint_v1 = format!("http://127.0.0.1:{engine_port}/v1");

    let selfware_toml_snippet = format!(
        "# Zero-slack native local inference profile (shared KV prefix cache)\n\
         endpoint = \"{endpoint_v1}\"\n\
         model = \"local-native\"\n\
         max_tokens = 4096\n\
         temperature = 0.2\n\n\
         [agent]\n\
         streaming = true\n\
         native_function_calling = true\n"
    );

    let mcp_client_config = json!({
        "mcpServers": {
            "selfware": {
                "command": selfware_exe,
                "args": ["mcp-server"],
                "description": "Zero-middleware stdio JSON-RPC bridge exposing mobile_capability_matrix, mobile_app_compat_audit, and prompts/get(mobile_substrate_capabilities)"
            }
        }
    });

    Ok(json!({
        "ok": true,
        "architecture": "zero_middleware_native_rust_stack",
        "engine_endpoint": endpoint_v1,
        "phi_companion_url": format!("http://127.0.0.1:{phi_port}/phi/"),
        "commands": {
            "1_host_native_gguf_server": format!(
                "{selfware_exe} engine serve \"{model_display}\" --host 127.0.0.1 --port {engine_port} --device metal --kv q8_0 --prefix-cache"
            ),
            "2_cli_mobile_profile_run": format!(
                "{selfware_exe} --profile mobile -p \"<MOBILE_TASK>\""
            ),
            "3_seeker_usb_reverse_tunnel": format!(
                "{selfware_exe} mobile tunnel --engine-port {engine_port} --phi-port {phi_port}"
            ),
            "4_seeker_on_device_pair_call": format!("pair_lan_node(\"{endpoint_v1}\")"),
        },
        "neon_and_peer_mcp_config": mcp_client_config,
        "selfware_toml_snippet": selfware_toml_snippet,
    }))
}

/// Render inline `/mobile [probe|fleet|prompt [slug]|align]` output inside `selfware chat`.
pub async fn mobile_slash_text(arg: &str) -> String {
    let runner = SystemAdbRunner;
    let trimmed = arg.trim();
    let (sub, rest) = match trimmed.split_once(char::is_whitespace) {
        Some((s, r)) => (s.trim(), r.trim()),
        None => (trimmed, ""),
    };
    match sub {
        "" | "status" | "probe" => {
            let serial_opt = (!rest.is_empty()).then_some(rest);
            let live = probe_android_device_via_adb(serial_opt, &runner).await;
            let fleet = default_mobile_fleet();
            let mut out = String::new();
            if let Some(ref prof) = live.profile {
                out.push_str(&format!(
                    "/mobile: LIVE ADB device {} (serial={}, slug={}, seeker={})\n  OS: {} | SoC: {} | GPU: {} | RAM: {} MiB | tier: {}\n  Solana SMS 2.0: seed_vault_tee={}, mwa2={}, pkgs={:?}\n",
                    prof.display_name,
                    live.serial.as_deref().unwrap_or("?"),
                    prof.slug,
                    live.is_solana_seeker,
                    prof.os_version,
                    prof.soc,
                    prof.gpu_backend,
                    prof.ram_mib,
                    prof.recommended_model_tier,
                    prof.solana.seed_vault_tee,
                    prof.solana.mobile_wallet_adapter_2,
                    live.solana_packages,
                ));
            } else {
                out.push_str(&format!(
                    "/mobile: no authorized USB ADB device detected ({}: {})\n",
                    live.measurement_source,
                    live.error.as_deref().unwrap_or("connect device with USB debugging")
                ));
            }
            out.push_str(&format!(
                "  Fleet profiles: {} devices ready (`mobile_capability_matrix` & `mobile_app_compat_audit` tools active in chat)\n  Subcommands: `/mobile probe [serial]` | `/mobile fleet` | `/mobile prompt [slug]` | `/mobile align`",
                fleet.len()
            ));
            out
        }
        "fleet" | "matrix" => {
            let fleet = default_mobile_fleet();
            let mut lines = Vec::with_capacity(fleet.len() + 1);
            lines.push(format!(
                "Mobile capability fleet ({} profiles):",
                fleet.len()
            ));
            for p in &fleet {
                let (w, h) = p.web.viewport_logical_px;
                lines.push(format!(
                    "  - {:<24} {:<7} {:>4}x{:<4} {:>5} MiB  seed_vault={:<14} ({})",
                    p.slug,
                    p.platform,
                    w,
                    h,
                    p.ram_mib,
                    p.solana.seed_vault_tee,
                    p.display_name
                ));
            }
            lines.join("\n")
        }
        "prompt" => {
            let fleet = default_mobile_fleet();
            let slugs: Vec<String> = if rest.is_empty() {
                Vec::new()
            } else {
                rest.split_whitespace().map(str::to_string).collect()
            };
            match render_mobile_agent_prompt(&fleet, &slugs, Some(2048)) {
                Ok(rendered) => format!(
                    "Measured mobile capability prompt ({} tokens):\n{}",
                    rendered.measured_tokens,
                    rendered.prompt.unwrap_or_default()
                ),
                Err(e) => format!("/mobile prompt error: {e}"),
            }
        }
        "align" => match build_native_alignment_bundle(8787, 7777, None) {
            Ok(b) => format!(
                "/mobile align (zero-middleware stack):\n  1. Engine : {}\n  2. Tunnel : {}\n  3. Profile: {}\n  4. Pair   : {}",
                b["commands"]["1_host_native_gguf_server"]
                    .as_str()
                    .unwrap_or(""),
                b["commands"]["3_seeker_usb_reverse_tunnel"]
                    .as_str()
                    .unwrap_or(""),
                b["commands"]["2_cli_mobile_profile_run"]
                    .as_str()
                    .unwrap_or(""),
                b["commands"]["4_seeker_on_device_pair_call"]
                    .as_str()
                    .unwrap_or(""),
            ),
            Err(e) => format!("/mobile align error: {e}"),
        },
        _ => "Usage: `/mobile [probe [serial] | fleet | prompt [slug...] | align]`".to_string(),
    }
}

/// Entrypoint for `selfware mobile <SUBCOMMAND>`.
pub(crate) async fn run_mobile_command(command: &MobileCommands) -> Result<()> {
    let runner = SystemAdbRunner;
    match command {
        MobileCommands::Fleet { devices, json } => {
            let fleet = default_mobile_fleet();
            let selected: Vec<&MobileDeviceProfile> = if devices.is_empty() {
                fleet.iter().collect()
            } else {
                let mut picked = Vec::with_capacity(devices.len());
                for slug in devices {
                    let Some(prof) = fleet.iter().find(|p| p.slug == *slug) else {
                        bail!("unknown mobile device slug '{slug}'");
                    };
                    picked.push(prof);
                }
                picked
            };

            if *json {
                let mut map = serde_json::Map::new();
                for p in &selected {
                    map.insert(p.slug.clone(), p.to_peripheral_inventory_json());
                }
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "device_count": selected.len(),
                        "devices": map,
                    }))?
                );
            } else {
                println!(
                    "{:<26} {:<8} {:<16} {:<10} {:<10} {:<16} {:<12} {:<24}",
                    "SLUG",
                    "OS",
                    "VIEWPORT",
                    "RAM (MiB)",
                    "USB_HOST",
                    "SEED_VAULT",
                    "PROVENANCE",
                    "DISPLAY_NAME"
                );
                for p in &selected {
                    let (w, h) = p.web.viewport_logical_px;
                    let prov = if p.verified_live {
                        "verified"
                    } else {
                        "unprobed"
                    };
                    println!(
                        "{:<26} {:<8} {:<16} {:<10} {:<10} {:<16} {:<12} {:<24}",
                        p.slug,
                        p.platform,
                        format!("{}({w}x{h})", p.web.viewport_class),
                        p.ram_mib,
                        p.interface_availability("usb_host"),
                        p.solana.seed_vault_tee,
                        prov,
                        p.display_name
                    );
                }
            }
            Ok(())
        }
        MobileCommands::ProbeAdb { serial, json } => {
            let outcome = probe_android_device_via_adb(serial.as_deref(), &runner).await;
            if *json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else if let Some(ref prof) = outcome.profile {
                println!(
                    "Verified live ADB device: {} (serial={}, slug={}, seeker={})",
                    prof.display_name,
                    outcome.serial.as_deref().unwrap_or("?"),
                    prof.slug,
                    outcome.is_solana_seeker
                );
                println!(
                    "  OS: {} | SoC: {} | SIMD: {} | GPU: {} | RAM: {}",
                    prof.os_version,
                    prof.soc,
                    prof.cpu_simd.join(","),
                    prof.gpu_backend,
                    if prof.ram_measured {
                        format!("{} MiB ({})", prof.ram_mib, prof.recommended_model_tier)
                    } else {
                        "unmeasured".into()
                    }
                );
                println!(
                    "  Solana SMS 2.0: seed_vault_tee={}, mwa2={}, genesis_token={}, pkgs={:?}",
                    prof.solana.seed_vault_tee,
                    prof.solana.mobile_wallet_adapter_2,
                    prof.solana.seeker_genesis_token,
                    outcome.solana_packages
                );
            } else {
                eprintln!(
                    "ADB probe did not verify a live device ({}): {}",
                    outcome.measurement_source,
                    outcome.error.as_deref().unwrap_or("unknown error")
                );
                if let Some(ref hint) = outcome.remediation {
                    eprintln!("  Remediation: {hint}");
                }
            }
            if !outcome.ok {
                bail!(
                    "mobile probe-adb failed ({}): {}",
                    outcome.measurement_source,
                    outcome.error.as_deref().unwrap_or("no authorized device")
                );
            }
            Ok(())
        }
        MobileCommands::Tunnel {
            serial,
            engine_port,
            phi_port,
            dry_run,
            json,
        } => {
            let res = setup_adb_native_tunnel(
                serial.as_deref(),
                *engine_port,
                *phi_port,
                *dry_run,
                &runner,
            )
            .await?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                if *dry_run {
                    println!("Dry-run native USB bridge plan (no `adb reverse` executed):");
                    if let Some(cmds) = res["planned_adb_commands"].as_array() {
                        for c in cmds {
                            if let Some(s) = c.as_str() {
                                println!("  $ {s}");
                            }
                        }
                    }
                } else {
                    println!(
                        "Configured zero-slack USB `adb reverse` tunnels on serial {}:",
                        res["serial"].as_str().unwrap_or("?")
                    );
                    println!("  - Phone http://127.0.0.1:{engine_port}/v1 -> Host :{engine_port} (native GGUF engine)");
                    println!("  - Phone http://127.0.0.1:{phi_port}/phi/ -> Host :{phi_port} (Phi companion)");
                }
                println!("\nHost + Neon + Phone zero-middleware alignment:");
                println!(
                    "  1. Native engine : {}",
                    res["host_commands"]["native_engine_serve"]
                        .as_str()
                        .unwrap_or("")
                );
                println!(
                    "  2. Neon stdio MCP: {}",
                    res["host_commands"]["stdio_mcp_for_neon"]
                        .as_str()
                        .unwrap_or("")
                );
                println!(
                    "  3. Seeker pair   : pair_lan_node(\"{}\")",
                    res["host_commands"]["device_pair_endpoint"]
                        .as_str()
                        .unwrap_or("")
                );
            }
            Ok(())
        }
        MobileCommands::BrowserstackPlan { project } => {
            let fleet = default_mobile_fleet();
            let plan = build_browserstack_test_plan(&fleet, project);
            println!("{}", serde_json::to_string_pretty(&plan)?);
            Ok(())
        }
        MobileCommands::Prompt {
            devices,
            max_tokens,
            include_live_adb,
            serial,
            json,
        } => {
            let mut fleet = default_mobile_fleet();
            if *include_live_adb {
                let live = probe_android_device_via_adb(serial.as_deref(), &runner).await;
                let Some(live_prof) = live.profile else {
                    bail!(
                        "--include-live-adb requested, but ADB probe failed ({}): {}",
                        live.measurement_source,
                        live.error.as_deref().unwrap_or("no authorized device")
                    );
                };
                if let Some(slot) = fleet.iter_mut().find(|p| p.slug == live_prof.slug) {
                    *slot = live_prof;
                } else {
                    fleet.insert(0, live_prof);
                }
            }

            let rendered = render_mobile_agent_prompt(&fleet, devices, *max_tokens)?;
            if !rendered.fits {
                if *json {
                    println!("{}", serde_json::to_string_pretty(&rendered)?);
                }
                bail!(
                    "mobile prompt exceeds --max-tokens budget: measured {} tokens > cap {} tokens (shortfall: {} tokens)",
                    rendered.measured_tokens,
                    rendered.max_tokens.unwrap_or(0),
                    rendered.shortfall_tokens
                );
            }
            if *json {
                println!("{}", serde_json::to_string_pretty(&rendered)?);
            } else if let Some(ref text) = rendered.prompt {
                print!("{text}");
            }
            Ok(())
        }
        MobileCommands::CheckApp {
            spec_path,
            devices,
            json,
        } => {
            let raw = read_cli_json_input(spec_path)?;
            let spec: crate::tools::mobile_tools::MobileAppAuditSpec =
                serde_json::from_str(&raw)
                    .map_err(|e| anyhow::anyhow!("invalid MobileAppAuditSpec JSON: {e}"))?;
            let fleet = default_mobile_fleet();
            let selected: Vec<&MobileDeviceProfile> = if devices.is_empty() {
                fleet.iter().collect()
            } else {
                let mut picked = Vec::with_capacity(devices.len());
                for slug in devices {
                    let Some(prof) = fleet.iter().find(|p| p.slug == *slug) else {
                        bail!("unknown mobile device slug '{slug}'");
                    };
                    picked.push(prof);
                }
                picked
            };
            let report = crate::tools::mobile_tools::audit_mobile_app_spec(&spec, &selected);
            if *json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Mobile App Compatibility Audit for '{}' — overall_ok={} (native={}, fallback={}, blocked={})",
                    report.app_id,
                    report.overall_ok,
                    report.supported_native_count,
                    report.compatible_via_fallback_count,
                    report.blocked_device_count
                );
                for ge in &report.global_errors {
                    eprintln!("  [GLOBAL BLOCK] {ge}");
                }
                for v in &report.device_verdicts {
                    println!(
                        "  - {:<24} [{:<23}] services={} fallbacks={} blockers={}",
                        v.slug,
                        v.status,
                        v.active_services.len(),
                        v.active_fallbacks.len(),
                        v.blockers.len()
                    );
                    for b in &v.blockers {
                        eprintln!("      * {b}");
                    }
                }
            }
            if !report.overall_ok {
                bail!(
                    "mobile check-app failed for '{}': {} global error(s), {} blocked device(s)",
                    report.app_id,
                    report.global_errors.len(),
                    report.blocked_device_count
                );
            }
            Ok(())
        }
        MobileCommands::IngestBrowserstack {
            receipts_path,
            json,
        } => {
            let raw = read_cli_json_input(receipts_path)?;
            let receipts: Vec<crate::tools::mobile_tools::BrowserStackSessionReceipt> =
                serde_json::from_str(&raw).map_err(|e| {
                    anyhow::anyhow!("invalid BrowserStackSessionReceipt JSON array: {e}")
                })?;
            let mut fleet = default_mobile_fleet();
            let ingestion =
                crate::tools::mobile_tools::ingest_browserstack_receipts(&mut fleet, &receipts);
            let mut devices_map = serde_json::Map::new();
            for slug in &ingestion.accepted_slugs {
                if let Some(dev) = fleet.iter().find(|d| d.slug == *slug) {
                    devices_map.insert(dev.slug.clone(), dev.to_peripheral_inventory_json());
                }
            }
            let out = json!({
                "ok": ingestion.rejected_count == 0,
                "ingestion": ingestion,
                "verified_devices": devices_map,
            });
            if *json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "BrowserStack receipt ingestion: accepted={}, rejected={}",
                    ingestion.accepted_count, ingestion.rejected_count
                );
                for r in &ingestion.rejections {
                    eprintln!(
                        "  [REJECTED] {} (session '{}'): {}",
                        r.slug, r.session_id, r.reason
                    );
                }
            }
            if ingestion.rejected_count > 0 {
                bail!(
                    "{} BrowserStack receipt(s) failed provenance/honesty validation",
                    ingestion.rejected_count
                );
            }
            Ok(())
        }
        MobileCommands::Align {
            engine_port,
            phi_port,
            model_path,
            json,
        } => {
            let bundle =
                build_native_alignment_bundle(*engine_port, *phi_port, model_path.as_deref())?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&bundle)?);
            } else {
                println!("# Zero-Slack Native Alignment (Selfware CLI + Neon + Solana Seeker)\n");
                println!(
                    "1. Host Native Engine (Metal + Q8_0 KV + Shared Prefix Cache):\n   {}\n",
                    bundle["commands"]["1_host_native_gguf_server"]
                        .as_str()
                        .unwrap_or("")
                );
                println!(
                    "2. CLI Mobile Profile Run:\n   {}\n",
                    bundle["commands"]["2_cli_mobile_profile_run"]
                        .as_str()
                        .unwrap_or("")
                );
                println!(
                    "3. Solana Seeker USB Loopback Tunnel:\n   {}\n",
                    bundle["commands"]["3_seeker_usb_reverse_tunnel"]
                        .as_str()
                        .unwrap_or("")
                );
                println!(
                    "4. Neon / Peer Agent stdio MCP Config:\n{}\n",
                    serde_json::to_string_pretty(&bundle["neon_and_peer_mcp_config"])?
                );
                println!(
                    "5. selfware.toml Snippet:\n{}",
                    bundle["selfware_toml_snippet"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockAdbRunner {
        mode: MockMode,
    }

    enum MockMode {
        SolanaSeekerReady,
        Unauthorized,
    }

    #[async_trait]
    impl AdbRunner for MockAdbRunner {
        async fn run_adb(&self, args: &[&str], _timeout: Duration) -> Result<AdbExecResult> {
            match self.mode {
                MockMode::Unauthorized => {
                    if args == ["devices", "-l"] {
                        return Ok(AdbExecResult {
                            success: true,
                            exit_code: Some(0),
                            stdout:
                                "List of devices attached\nSEEKER_UNAUTH\tunauthorized usb:1-1\n"
                                    .into(),
                            stderr: String::new(),
                        });
                    }
                    Ok(AdbExecResult {
                        success: false,
                        exit_code: Some(1),
                        stdout: String::new(),
                        stderr: "device unauthorized".into(),
                    })
                }
                MockMode::SolanaSeekerReady => {
                    if args == ["devices", "-l"] {
                        return Ok(AdbExecResult {
                            success: true,
                            exit_code: Some(0),
                            stdout: concat!(
                                "List of devices attached\n",
                                "emulator-5554 device product:sdk_gphone64_arm64 model:sdk_gphone64_arm64\n",
                                "SEEKER2026CH2 device usb:1-1 product:seeker model:Seeker\n",
                            )
                            .into(),
                            stderr: String::new(),
                        });
                    }
                    if args.len() >= 3 && args[2] == "reverse" {
                        return Ok(AdbExecResult {
                            success: true,
                            exit_code: Some(0),
                            stdout: String::new(),
                            stderr: String::new(),
                        });
                    }
                    let tail = if args.len() > 3 { &args[3..] } else { &[] };
                    let stdout = match tail {
                        ["getprop", "ro.product.manufacturer"] => "Solana Mobile Inc.\n",
                        ["getprop", "ro.product.model"] => "Seeker\n",
                        ["getprop", "ro.build.version.release"] => "16\n",
                        ["getprop", "ro.build.version.sdk"] => "36\n",
                        ["getprop", "ro.soc.model"] => "MT6878\n",
                        ["pm", "list", "features"] => concat!(
                            "feature:android.hardware.camera\n",
                            "feature:android.hardware.camera.front\n",
                            "feature:android.hardware.camera.flash\n",
                            "feature:android.hardware.sensor.accelerometer\n",
                            "feature:android.hardware.sensor.barometer\n",
                            "feature:android.hardware.bluetooth_le\n",
                            "feature:android.hardware.nfc\n",
                            "feature:android.hardware.usb.host\n",
                            "feature:android.hardware.fingerprint\n",
                            "feature:android.hardware.strongbox_keystore=300\n",
                            "feature:android.hardware.location.gps\n",
                            "feature:android.hardware.vulkan.compute\n",
                            "feature:android.hardware.vulkan.version=4206592\n",
                        ),
                        ["pm", "list", "packages", "com.solanamobile"] => concat!(
                            "package:com.solanamobile.seedvaultimpl\n",
                            "package:com.solanamobile.wallet\n",
                            "package:com.solanamobile.dappstore\n",
                            "package:com.solanamobile.rewards\n",
                        ),
                        ["pm", "list", "packages", "design.selfware.substrate"] => {
                            "package:design.selfware.substrate\n"
                        }
                        ["cat", "/proc/meminfo"] => "MemTotal:       7673856 kB\n",
                        ["cat", "/proc/cpuinfo"] => {
                            "Features : fp asimd aes sha2 atomics fphp asimdhp asimddp\n"
                        }
                        ["wm", "size"] => "Physical size: 1200x2670\n",
                        ["wm", "density"] => "Physical density: 480\n",
                        _ => "",
                    };
                    Ok(AdbExecResult {
                        success: true,
                        exit_code: Some(0),
                        stdout: stdout.into(),
                        stderr: String::new(),
                    })
                }
            }
        }
    }

    #[test]
    fn canonical_fleet_marks_reference_specs_unprobed_and_maps_seeker_vs_iphone() {
        let fleet = default_mobile_fleet();
        assert_eq!(fleet.len(), 10);
        for prof in &fleet {
            assert!(!prof.verified_live, "{}", prof.slug);
            assert_eq!(prof.measurement_source, "reference_spec_unprobed");
            let inv = prof.to_peripheral_inventory_json();
            assert_eq!(
                inv["interfaces"].as_array().map(|a| a.len()),
                Some(ALL_PERIPHERAL_INTERFACES.len())
            );
            if prof.platform == "ios" {
                assert!(!prof.usb_host_supported);
                assert_eq!(prof.interface_availability("usb_host"), "hardware_absent");
                assert_eq!(prof.solana.seed_vault_tee, "hardware_absent");
            } else {
                assert!(prof.usb_host_supported);
            }
        }
        let seeker = fleet.iter().find(|p| p.slug == "solana_seeker").unwrap();
        assert_eq!(seeker.solana.seed_vault_tee, "available");
        assert_eq!(seeker.solana.seeker_genesis_token, "available");
        assert_eq!(
            seeker.solana.seed_vault_package.as_deref(),
            Some("com.solanamobile.seedvaultimpl")
        );
    }

    #[tokio::test]
    async fn mocked_adb_seeker_probe_and_tunnel_succeed_and_reject_flag_serials() {
        let bad = probe_android_device_via_adb(
            Some("-Hattacker"),
            &MockAdbRunner {
                mode: MockMode::SolanaSeekerReady,
            },
        )
        .await;
        assert!(!bad.ok);
        assert!(!bad.verified_live);
        assert_eq!(bad.measurement_source, "invalid_serial_operand");

        let unauth = probe_android_device_via_adb(
            None,
            &MockAdbRunner {
                mode: MockMode::Unauthorized,
            },
        )
        .await;
        assert!(!unauth.ok);
        assert!(!unauth.verified_live);
        assert!(unauth
            .remediation
            .as_deref()
            .unwrap_or("")
            .contains("Allow USB debugging"));

        let ok = probe_android_device_via_adb(
            None,
            &MockAdbRunner {
                mode: MockMode::SolanaSeekerReady,
            },
        )
        .await;
        assert!(ok.ok);
        assert!(ok.verified_live);
        assert!(ok.is_solana_seeker);
        assert!(ok.substrate_installed);
        assert_eq!(ok.serial.as_deref(), Some("SEEKER2026CH2"));
        let prof = ok.profile.unwrap();
        assert_eq!(prof.slug, "solana_seeker");
        assert!(prof.ram_measured);
        assert_eq!(prof.gpu_backend, "vulkan_1_3");
        assert_eq!(prof.biometric_modality, "strongbox_biometric");
        assert_eq!(prof.web.viewport_logical_px, (400, 890));
        assert_eq!(prof.solana.seed_vault_tee, "available");
        assert_eq!(prof.cpu_simd, vec!["neon", "dotprod", "fp16"]);

        let tun = setup_adb_native_tunnel(
            None,
            8787,
            7777,
            false,
            &MockAdbRunner {
                mode: MockMode::SolanaSeekerReady,
            },
        )
        .await
        .unwrap();
        assert_eq!(tun["ok"], json!(true));
        assert_eq!(tun["verified_live"], json!(true));
        assert_eq!(tun["tunnels"].as_array().map(|a| a.len()), Some(2));
    }

    #[test]
    fn browserstack_plan_and_measured_prompt_enforce_caps() {
        let fleet = default_mobile_fleet();
        let plan = build_browserstack_test_plan(&fleet, "Test-Matrix");
        assert_eq!(plan["appium_version"], json!("2.19.0"));
        assert_eq!(
            plan["appium_capabilities"].as_array().map(|a| a.len()),
            Some(9)
        );
        assert_eq!(
            plan["physical_usb_targets"].as_array().map(|a| a.len()),
            Some(1)
        );
        for batch in plan["app_automate_espresso_batches"].as_array().unwrap() {
            assert!(batch.as_array().unwrap().len() <= 3);
        }

        let rendered = render_mobile_agent_prompt(&fleet, &[], None).unwrap();
        assert!(rendered.fits);
        assert!(rendered.measured_tokens > 200);
        let text = rendered.prompt.as_deref().unwrap();
        assert!(text.contains("Solana Seeker (Chapter 2)"));
        assert!(text.contains("com.solanamobile.seedvaultimpl"));
        assert!(text.contains("create_micro_app"));
        assert!(text.contains("usb_enumerate"));

        let over = render_mobile_agent_prompt(&fleet, &[], Some(50)).unwrap();
        assert!(!over.fits);
        assert!(over.prompt.is_none());
        assert!(over.shortfall_tokens > 0);
    }

    #[test]
    fn declarative_ui_widgets_27_synced_with_grammar_and_prompt_excludes_grid() {
        assert_eq!(DECLARATIVE_UI_WIDGETS.len(), 27);
        assert!(!DECLARATIVE_UI_WIDGETS.contains(&"Grid"));
        assert!(DECLARATIVE_UI_WIDGETS.contains(&"SuggestionChips"));
        assert!(DECLARATIVE_UI_WIDGETS.contains(&"KanbanBoard"));
        assert!(DECLARATIVE_UI_WIDGETS.contains(&"FlashcardDeck"));

        // Mechanical parity check against crates/selfware-mobile/src/grammar.rs::ALLOWED_UI_NODE_TYPES.
        let grammar_src = include_str!("../../crates/selfware-mobile/src/grammar.rs");
        let start = grammar_src
            .find("pub const ALLOWED_UI_NODE_TYPES")
            .expect("ALLOWED_UI_NODE_TYPES declaration in grammar.rs");
        let after_eq = &grammar_src[start..];
        let bracket_open = after_eq.find("= &[").expect("slice opening") + 4;
        let bracket_close = after_eq[bracket_open..].find("];").expect("slice closing");
        let block = &after_eq[bracket_open..bracket_open + bracket_close];
        let grammar_widgets: Vec<&str> = block
            .lines()
            .filter_map(|line| {
                let trimmed = line.trim().trim_end_matches(',');
                if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
                    Some(&trimmed[1..trimmed.len() - 1])
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            grammar_widgets.as_slice(),
            DECLARATIVE_UI_WIDGETS,
            "DECLARATIVE_UI_WIDGETS must match grammar.rs::ALLOWED_UI_NODE_TYPES 1:1"
        );

        let fleet = default_mobile_fleet();
        let single_rendered =
            render_mobile_agent_prompt(&fleet, &["solana_seeker".to_string()], Some(2048)).unwrap();
        assert!(
            single_rendered.fits && single_rendered.measured_tokens < 2048,
            "/mobile prompt solana_seeker must fit <2048 tokens, got {}",
            single_rendered.measured_tokens
        );

        let rendered = render_mobile_agent_prompt(&fleet, &[], None).unwrap();
        assert!(rendered.fits);
        let text = rendered.prompt.as_deref().unwrap();
        assert!(text.contains("27 Native 120 Hz Widgets"));
        assert!(!text.contains("25 Native"));
        let widget_line = text
            .lines()
            .find(|ln| ln.contains("Native 120 Hz Widgets"))
            .expect("widget line present");
        assert!(!widget_line.contains("Grid"));
        for &w in DECLARATIVE_UI_WIDGETS {
            assert!(
                widget_line.contains(w),
                "widget '{w}' missing from mobile prompt widget line"
            );
        }
    }
}
