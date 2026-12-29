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

use crate::cli::args::{MobileCommands, MobileRootsCommands};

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
  const doc = typeof document !== 'undefined' ? document : null;
  const vv = win.visualViewport || null;
  const width = vv ? Math.round(vv.width) : (win.innerWidth || 0);
  const height = vv ? Math.round(vv.height) : (win.innerHeight || 0);
  const vw = win.innerWidth || (doc && doc.documentElement ? doc.documentElement.clientWidth : 0) || width;
  const viewportClass = width < 390 ? 'compact' : (width >= 700 ? 'tablet' : 'flagship');
  const horizontalOverflow = Boolean(doc && doc.documentElement && vw > 0 && doc.documentElement.scrollWidth > vw);
  let phiOverlapPx = 0;
  if (doc && doc.querySelectorAll) {
    const mascots = doc.querySelectorAll('.phi-mascot-wrapper');
    const captions = doc.querySelectorAll('.narration-panel, #transcript, [data-phi-caption]');
    for (let i = 0; i < mascots.length; i++) {
      const mascot = mascots[i];
      if (!mascot || !mascot.getBoundingClientRect) continue;
      const r = mascot.getBoundingClientRect();
      if (!(r.width > 0 && r.height > 0)) continue;
      for (let j = 0; j < captions.length; j++) {
        const caption = captions[j];
        if (!caption || caption === mascot || (mascot.contains && mascot.contains(caption)) || !caption.getBoundingClientRect) continue;
        const c = caption.getBoundingClientRect();
        if (!(c.width > 0 && c.height > 0)) continue;
        const dx = Math.max(0, Math.min(r.right, c.right) - Math.max(r.left, c.left));
        const dy = Math.max(0, Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top));
        phiOverlapPx += Math.round(dx * dy);
      }
    }
  }
  return {
    userAgent: nav.userAgent || '',
    platform: nav.platform || '',
    hardwareConcurrency: nav.hardwareConcurrency || null,
    deviceMemoryGb: nav.deviceMemory || null,
    viewport: { width, height, dpr: win.devicePixelRatio || 1, viewportClass },
    horizontalOverflow,
    phiOverlapPx,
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

/// Tri-state boolean that serializes as JSON `true`, `false`, or `null` when unmeasured,
/// while implementing `Display` (`"true"` / `"false"` / `"unmeasured"`) for human summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MeasuredBool(pub Option<bool>);

impl MeasuredBool {
    pub const UNMEASURED: Self = Self(None);

    pub const fn measured(value: bool) -> Self {
        Self(Some(value))
    }

    #[cfg(test)]
    pub const fn as_option(self) -> Option<bool> {
        self.0
    }
}

impl std::fmt::Display for MeasuredBool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(true) => f.write_str("true"),
            Some(false) => f.write_str("false"),
            None => f.write_str("unmeasured"),
        }
    }
}

impl Serialize for MeasuredBool {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MeasuredBool {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        Option::<bool>::deserialize(deserializer).map(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SolanaMobileCapabilities {
    pub seed_vault_tee: String,
    pub mobile_wallet_adapter_2: String,
    pub seeker_genesis_token: String,
    pub solana_dapp_store: bool,
    pub solana_dapp_store_measured: bool,
    pub seed_vault_package: Option<String>,
}

impl SolanaMobileCapabilities {
    pub(crate) const fn solana_dapp_store_option(&self) -> Option<bool> {
        if self.solana_dapp_store_measured {
            Some(self.solana_dapp_store)
        } else {
            None
        }
    }
}

impl Serialize for SolanaMobileCapabilities {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let field_count = if self.seed_vault_package.is_some() {
            5
        } else {
            4
        };
        let mut st = serializer.serialize_struct("SolanaMobileCapabilities", field_count)?;
        st.serialize_field("seed_vault_tee", &self.seed_vault_tee)?;
        st.serialize_field("mobile_wallet_adapter_2", &self.mobile_wallet_adapter_2)?;
        st.serialize_field("seeker_genesis_token", &self.seeker_genesis_token)?;
        let dapp_store = self.solana_dapp_store_option();
        st.serialize_field("solana_dapp_store", &dapp_store)?;
        if let Some(ref pkg) = self.seed_vault_package {
            st.serialize_field("seed_vault_package", pkg)?;
        }
        st.end()
    }
}

impl<'de> Deserialize<'de> for SolanaMobileCapabilities {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            seed_vault_tee: String,
            mobile_wallet_adapter_2: String,
            seeker_genesis_token: String,
            solana_dapp_store: Option<bool>,
            #[serde(default)]
            seed_vault_package: Option<String>,
        }
        let w = Wire::deserialize(deserializer)?;
        Ok(Self {
            seed_vault_tee: w.seed_vault_tee,
            mobile_wallet_adapter_2: w.mobile_wallet_adapter_2,
            seeker_genesis_token: w.seeker_genesis_token,
            solana_dapp_store: w.solana_dapp_store.unwrap_or(false),
            solana_dapp_store_measured: w.solana_dapp_store.is_some(),
            seed_vault_package: w.seed_vault_package,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct WebCompanionCapabilities {
    pub browser_engine: String,
    pub webgpu: String,
    pub webaudio_pcm: Option<bool>,
    pub speech_synthesis: Option<bool>,
    pub webauthn_passkeys: Option<bool>,
    pub viewport_logical_px: (u32, u32),
    pub viewport_class: String,
    pub refresh_rate_hz: Option<u32>,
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
    #[serde(default)]
    pub airgap_verified: bool,
    #[serde(default)]
    pub hardware_biometric_enrolled: bool,
    pub measurement_source: String,
    pub probed_at_ms: u64,
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor_names: Option<Vec<String>>,
}

impl MobileDeviceProfile {
    pub(crate) fn interface_availability(&self, name: &str) -> &str {
        self.interfaces
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .unwrap_or("unmeasured")
    }

    /// Emit wire-compatible `DevicePeripheralInventory` JSON matching `crates/selfware-mobile`.
    pub(crate) fn to_peripheral_inventory_json(&self) -> Value {
        let iface_rows: Vec<Value> = ALL_PERIPHERAL_INTERFACES
            .iter()
            .map(|&name| {
                let avail = self.interface_availability(name);
                let perm = if avail == "unmeasured" {
                    "not_determined"
                } else if matches!(
                    name,
                    "haptics"
                        | "imu_motion"
                        | "environment_sensors"
                        | "system_telemetry"
                        | "audio_speaker"
                ) || avail == "hardware_absent"
                {
                    "not_applicable"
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

        let sensor_names: Vec<&str> = self
            .sensor_names
            .as_ref()
            .map(|measured| measured.iter().map(String::as_str).collect())
            .unwrap_or_default();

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
            "ble_state": if self.interface_availability("ble_gatt") != "hardware_absent" { "unmeasured" } else { "unsupported" },
            "nfc_state": if self.interface_availability("nfc_ndef") != "hardware_absent" { "unmeasured" } else { "unsupported" },
            "usb_host_supported": self.usb_host_supported,
            "attached_usb_count": Value::Null,
            "strongbox_or_secure_enclave": self.strongbox_or_secure_enclave,
            "hardware_biometric_enrolled": self.hardware_biometric_enrolled && self.verified_live,
            "cameras": self.cameras,
            "airgap_verified": self.airgap_verified
                && self.verified_live
                && self.measurement_source != "reference_spec_unprobed"
                && !self.measurement_source.starts_with("receipt_ingested"),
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
        ("audio_speaker".into(), "unmeasured".into()),
        ("haptics".into(), "unmeasured".into()),
        ("camera_optical".into(), "permission_required".into()),
        ("imu_motion".into(), "unmeasured".into()),
        (
            "environment_sensors".into(),
            if barometer {
                "unmeasured"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        ("ble_gatt".into(), "permission_required".into()),
        ("nfc_ndef".into(), "unmeasured".into()),
        ("usb_host".into(), "unmeasured".into()),
        ("biometric_hsm".into(), "unmeasured".into()),
        ("local_gnss".into(), "permission_required".into()),
        ("system_telemetry".into(), "unmeasured".into()),
    ]
}

fn ios_interfaces(barometer: bool) -> Vec<(String, String)> {
    vec![
        ("audio_mic".into(), "permission_required".into()),
        ("audio_speaker".into(), "unmeasured".into()),
        ("haptics".into(), "unmeasured".into()),
        ("camera_optical".into(), "permission_required".into()),
        ("imu_motion".into(), "unmeasured".into()),
        (
            "environment_sensors".into(),
            if barometer {
                "unmeasured"
            } else {
                "hardware_absent"
            }
            .into(),
        ),
        ("ble_gatt".into(), "permission_required".into()),
        ("nfc_ndef".into(), "unmeasured".into()),
        ("usb_host".into(), "hardware_absent".into()),
        ("biometric_hsm".into(), "unmeasured".into()),
        ("local_gnss".into(), "permission_required".into()),
        ("system_telemetry".into(), "unmeasured".into()),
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
        seed_vault_tee: "unmeasured".into(),
        mobile_wallet_adapter_2: "optional_wallet_app".into(),
        seeker_genesis_token: "unmeasured".into(),
        solana_dapp_store: false,
        solana_dapp_store_measured: false,
        seed_vault_package: None,
    };
    let ios_solana = || SolanaMobileCapabilities {
        seed_vault_tee: "unmeasured".into(),
        mobile_wallet_adapter_2: "deep_link_only".into(),
        seeker_genesis_token: "unmeasured".into(),
        solana_dapp_store: false,
        solana_dapp_store_measured: false,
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
                seed_vault_tee: "unmeasured".into(),
                mobile_wallet_adapter_2: "unmeasured".into(),
                seeker_genesis_token: "unmeasured".into(),
                solana_dapp_store: false,
                solana_dapp_store_measured: false,
                seed_vault_package: None,
            },
            web: WebCompanionCapabilities {
                browser_engine: "blink_chrome".into(),
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (400, 890),
                viewport_class: "flagship".into(),
                refresh_rate_hz: Some(120),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: vec![
                "Hardware Seed Vault TEE (`com.solanamobile.seedvaultimpl` v1.1+, `.contentprovider.WalletContentProvider`) signs Ed25519 transactions via `com.solanamobile.seedvault.wallet.v1.ACTION_SIGN_TRANSACTION` / `ACTION_SIGN_MESSAGE` without exposing private keys.".into(),
                "Supports zero-slack USB-C `adb reverse tcp:8787 tcp:8787` to host `selfware engine serve --prefix-cache`.".into(),
            ],
            sensor_names: None,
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (412, 915),
                viewport_class: "flagship".into(),
                refresh_rate_hz: Some(120),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
            sensor_names: None,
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (384, 832),
                viewport_class: "compact".into(),
                refresh_rate_hz: Some(120),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
            sensor_names: None,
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (412, 915),
                viewport_class: "flagship".into(),
                refresh_rate_hz: Some(120),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
            sensor_names: None,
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (412, 915),
                viewport_class: "flagship".into(),
                refresh_rate_hz: Some(120),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
            sensor_names: None,
        },
        MobileDeviceProfile {
            slug: "samsung_galaxy_tab_s10_plus".into(),
            display_name: "Samsung Galaxy Tab S10 Plus".into(),
            platform: "android".into(),
            os_version: "15.0".into(),
            browserstack_device_name: Some("Samsung Galaxy Tab S10 Plus".into()),
            browserstack_os_version: Some("15.0".into()),
            soc: "MediaTek Dimensity 9300+".into(),
            cpu_simd: armv9_simd(),
            gpu_backend: "vulkan_1_3".into(),
            ram_mib: 12288,
            ram_measured: false,
            recommended_model_tier: "tier2_builder_slq".into(),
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (800, 1280),
                viewport_class: "tablet".into(),
                refresh_rate_hz: Some(120),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: vec![
                "12.4-inch wide `tablet` display (800x1280dp): adaptive multi-column `VStack`/`Card`/`KanbanBoard` layout.".into(),
            ],
            sensor_names: None,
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (402, 874),
                viewport_class: "flagship".into(),
                refresh_rate_hz: Some(120),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
            sensor_names: None,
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (393, 852),
                viewport_class: "flagship".into(),
                refresh_rate_hz: Some(60),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
            sensor_names: None,
        },
        MobileDeviceProfile {
            slug: "iphone_14".into(),
            display_name: "iPhone 14".into(),
            platform: "ios".into(),
            os_version: "17".into(),
            browserstack_device_name: Some("iPhone 14".into()),
            browserstack_os_version: Some("17".into()),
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (390, 844),
                viewport_class: "flagship".into(),
                refresh_rate_hz: Some(60),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: Vec::new(),
            sensor_names: None,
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
                webgpu: "unmeasured".into(),
                webaudio_pcm: None,
                speech_synthesis: None,
                webauthn_passkeys: None,
                viewport_logical_px: (375, 667),
                viewport_class: "compact".into(),
                refresh_rate_hz: Some(60),
            },
            verified_live: false,
            airgap_verified: false,
            hardware_biometric_enrolled: false,
            measurement_source: "reference_spec_unprobed".into(),
            probed_at_ms: 0,
            notes: vec![
                "4 GB RAM + 375x667 compact viewport: requires `wrap_on_compact: true` on HStack and Tier 1 270M or paired LAN/USB builder offload.".into(),
            ],
            sensor_names: None,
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
        crate::tools::apply_offline_child_env(&mut cmd);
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
    pub substrate_installed: MeasuredBool,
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

fn parse_logical_viewport_px(wm_size_out: &str, wm_density_out: &str) -> Option<(u32, u32)> {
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
        return None;
    };
    let w_dp = ((u64::from(phys_w) * 160 + u64::from(dpi) / 2) / u64::from(dpi)) as u32;
    let h_dp = ((u64::from(phys_h) * 160 + u64::from(dpi) / 2) / u64::from(dpi)) as u32;
    (w_dp > 0 && h_dp > 0).then_some((w_dp, h_dp))
}

fn parse_android_vulkan_backend(features_stdout: &str) -> String {
    let mut has_vulkan_compute = false;
    let mut best_ver: Option<(u32, u32)> = None;
    for line in features_stdout.lines() {
        let Some(rest) = line.trim().strip_prefix("feature:") else {
            continue;
        };
        if let Some((name, ver_str)) = rest.split_once('=') {
            let name = name.trim();
            if name == "android.hardware.vulkan.version" {
                if let Ok(v) = ver_str.trim().parse::<u32>() {
                    let major = (v >> 22) & 0x7f;
                    let minor = (v >> 12) & 0x3ff;
                    best_ver = Some(match best_ver {
                        Some(cur) if cur >= (major, minor) => cur,
                        _ => (major, minor),
                    });
                }
            } else if name == "android.hardware.vulkan.compute" {
                has_vulkan_compute = true;
            }
        } else {
            let trimmed = rest.trim();
            if trimmed == "android.hardware.vulkan.compute"
                || trimmed == "android.hardware.vulkan.version"
            {
                has_vulkan_compute = true;
            }
        }
    }
    if let Some((major, minor)) = best_ver {
        format!("vulkan_{major}_{minor}")
    } else if has_vulkan_compute {
        "vulkan".to_string()
    } else {
        "unmeasured".to_string()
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
                    substrate_installed: MeasuredBool::UNMEASURED,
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
                substrate_installed: MeasuredBool::UNMEASURED,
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
            substrate_installed: MeasuredBool::UNMEASURED,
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
                substrate_installed: MeasuredBool::UNMEASURED,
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
    let gen_res = shell_prop(
        runner,
        &target_serial,
        &["getprop", "ro.solanamobile.genesis"],
    )
    .await;
    let feat_res = shell_prop(runner, &target_serial, &["pm", "list", "features"]).await;
    let all_pkg_res = shell_prop(runner, &target_serial, &["pm", "list", "packages"]).await;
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
    let vib_res = shell_prop(runner, &target_serial, &["dumpsys", "vibrator_manager"]).await;
    let bat_res = shell_prop(runner, &target_serial, &["dumpsys", "battery"]).await;

    let (Ok(mfg_out), Ok(feat_out)) = (mfg_res, feat_res) else {
        return AdbProbeOutcome {
            ok: false,
            verified_live: false,
            measurement_source: "adb_probe_incomplete".into(),
            serial: Some(target_serial),
            is_solana_seeker: false,
            substrate_installed: MeasuredBool::UNMEASURED,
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
            substrate_installed: MeasuredBool::UNMEASURED,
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
        .unwrap_or_else(|| "unmeasured".into());

    // Strip `=version` suffixes (e.g. `android.hardware.strongbox_keystore=300`,
    // `android.hardware.vulkan.version=4206592`) emitted by Android `pm list features`.
    let features: std::collections::HashSet<String> = feat_out
        .stdout
        .lines()
        .filter_map(|l| l.trim().strip_prefix("feature:"))
        .map(|s| s.split('=').next().unwrap_or(s).trim().to_string())
        .collect();

    let (all_packages_probed_ok, all_pkgs): (bool, std::collections::HashSet<String>) =
        match all_pkg_res.ok().filter(|r| r.success) {
            Some(r) => (
                true,
                r.stdout
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("package:"))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
            ),
            None => (false, std::collections::HashSet::new()),
        };

    let substrate_installed = match sub_res.ok().filter(|r| r.success) {
        Some(r) => {
            let found = r
                .stdout
                .lines()
                .filter_map(|l| l.trim().strip_prefix("package:"))
                .any(|p| p.trim() == "design.selfware.substrate")
                || all_pkgs.contains("design.selfware.substrate");
            MeasuredBool::measured(found)
        }
        None if all_packages_probed_ok && !all_pkgs.is_empty() => {
            MeasuredBool::measured(all_pkgs.contains("design.selfware.substrate"))
        }
        None => MeasuredBool::UNMEASURED,
    };

    let (packages_probed_ok, mut solana_pkgs): (bool, Vec<String>) =
        match pkg_res.ok().filter(|r| r.success) {
            Some(r) => {
                let mut pkgs: Vec<String> = r
                    .stdout
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("package:"))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                for p in &all_pkgs {
                    if p.starts_with("com.solanamobile") {
                        pkgs.push(p.clone());
                    }
                }
                (true, pkgs)
            }
            None if all_packages_probed_ok && !all_pkgs.is_empty() => (
                true,
                all_pkgs
                    .iter()
                    .filter(|p| p.starts_with("com.solanamobile"))
                    .cloned()
                    .collect(),
            ),
            None => (false, Vec::new()),
        };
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

    let mut cpu_simd: Vec<String> = Vec::new();
    if let Ok(cpu_out) = cpu_res {
        if cpu_out.success && !cpu_out.stdout.trim().is_empty() {
            let tokens: std::collections::HashSet<&str> = cpu_out
                .stdout
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|s| !s.is_empty())
                .collect();
            let has_tok = |want: &str| tokens.iter().any(|t| t.eq_ignore_ascii_case(want));
            if has_tok("asimd") || has_tok("neon") {
                cpu_simd.push("neon".into());
            }
            if has_tok("asimddp") || has_tok("dotprod") {
                cpu_simd.push("dotprod".into());
            }
            if has_tok("i8mm") {
                cpu_simd.push("i8mm".into());
            }
            if has_tok("asimdhp") || has_tok("fphp") {
                cpu_simd.push("fp16".into());
            }
        }
    }

    let has_seed_vault_pkg = packages_probed_ok
        && solana_pkgs
            .iter()
            .any(|p| p == "com.solanamobile.seedvaultimpl");
    let has_seed_vault = has_seed_vault_pkg || features.contains("com.solanamobile.seedvault");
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
    let has_mic = features.contains("android.hardware.microphone");
    let has_speaker = features.contains("android.hardware.audio.output");
    let gpu_backend = parse_android_vulkan_backend(&feat_out.stdout);
    let has_accel = features.contains("android.hardware.sensor.accelerometer");
    let has_gyro = features.contains("android.hardware.sensor.gyroscope");
    let has_compass = features.contains("android.hardware.sensor.compass");
    let has_fp = features.contains("android.hardware.fingerprint");
    let has_face = features.contains("android.hardware.biometrics.face");
    let has_iris = features.contains("android.hardware.biometrics.iris");
    let has_biometric = has_fp || has_face || has_iris;

    let has_haptics_measured = vib_res.ok().filter(|r| r.success).is_some_and(|r| {
        let low = r.stdout.to_ascii_lowercase();
        [
            "vibratorids",
            "vibrator_ids",
            "mhasvibrator=true",
            "defaultvibrator",
            "vibratorinfo",
        ]
        .iter()
        .any(|tok| low.contains(tok))
    });
    let has_telemetry_measured = bat_res.ok().filter(|r| r.success).is_some_and(|r| {
        r.stdout.lines().any(|line| {
            line.trim()
                .strip_prefix("level:")
                .is_some_and(|rest| rest.trim().parse::<u32>().is_ok())
        })
    });

    let mut measured_sensors = Vec::new();
    if has_accel {
        measured_sensors.push("accelerometer".to_string());
    }
    if has_gyro {
        measured_sensors.push("gyroscope".to_string());
    }
    if has_compass {
        measured_sensors.push("magnetometer".to_string());
    }
    if has_barometer {
        measured_sensors.push("barometer".to_string());
    }

    let parsed_vp = match (
        sz_res.ok().filter(|r| r.success),
        dn_res.ok().filter(|r| r.success),
    ) {
        (Some(sz), Some(dn)) => parse_logical_viewport_px(&sz.stdout, &dn.stdout),
        _ => None,
    };
    let (viewport_px, viewport_class) = match parsed_vp {
        Some((w, h)) if w > 0 && h > 0 => {
            let cls = if w < 390 {
                "compact"
            } else if w >= 700 {
                "tablet"
            } else {
                "flagship"
            };
            ((w, h), cls)
        }
        _ => ((0, 0), "unmeasured"),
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
        (
            "audio_speaker".into(),
            if has_speaker {
                "available"
            } else {
                "unmeasured"
            }
            .into(),
        ),
        (
            "haptics".into(),
            if has_haptics_measured {
                "available"
            } else {
                "unmeasured"
            }
            .into(),
        ),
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
            if has_strongbox && has_biometric {
                "available"
            } else if has_strongbox || has_biometric {
                "unmeasured"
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
        (
            "system_telemetry".into(),
            if has_telemetry_measured {
                "available"
            } else {
                "unmeasured"
            }
            .into(),
        ),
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

    let genesis_prop_present = gen_res.ok().filter(|r| r.success).is_some_and(|r| {
        let clean = r.stdout.trim().to_ascii_lowercase();
        !matches!(
            clean.as_str(),
            "" | "0" | "false" | "none" | "absent" | "null"
        )
    });
    let has_genesis_token = solana_pkgs.iter().any(|p| {
        matches!(
            p.as_str(),
            "com.solanamobile.genesis" | "com.solanamobile.genesistoken"
        )
    }) || features.contains("com.solanamobile.genesis")
        || features.contains("com.solanamobile.genesistoken")
        || genesis_prop_present;
    let has_mwa_wallet = packages_probed_ok
        && solana_pkgs.iter().any(|p| {
            matches!(
                p.as_str(),
                "com.solanamobile.wallet" | "com.solanamobile.mwa" | "com.solanamobile.fakewallet"
            )
        });
    let has_blink_browser = all_packages_probed_ok
        && (all_pkgs.contains("com.android.chrome")
            || all_pkgs.contains("com.google.android.webview"));
    // ADB shell runs no JS `navigator.gpu` probe; never infer WebGPU from Vulkan `pm list features`.
    let webgpu_state = "unmeasured";

    let profile = MobileDeviceProfile {
        slug,
        display_name,
        platform: "android".into(),
        os_version,
        browserstack_device_name: None,
        browserstack_os_version: None,
        soc,
        cpu_simd,
        gpu_backend,
        ram_mib,
        ram_measured,
        recommended_model_tier: rec_tier.into(),
        biometric_modality: if has_strongbox && has_biometric {
            "strongbox_biometric".into()
        } else if has_biometric {
            "biometric".into()
        } else {
            "none".into()
        },
        strongbox_or_secure_enclave: has_strongbox,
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
            } else if !packages_probed_ok {
                "unmeasured".into()
            } else {
                "hardware_absent".into()
            },
            mobile_wallet_adapter_2: if !packages_probed_ok {
                "unmeasured".into()
            } else if has_mwa_wallet {
                "available".into()
            } else {
                "optional_wallet_app".into()
            },
            seeker_genesis_token: if has_genesis_token {
                "available".into()
            } else {
                "unmeasured".into()
            },
            solana_dapp_store: packages_probed_ok
                && solana_pkgs
                    .iter()
                    .any(|p| p == "com.solanamobile.dappstore"),
            solana_dapp_store_measured: packages_probed_ok,
            seed_vault_package: if has_seed_vault_pkg {
                Some("com.solanamobile.seedvaultimpl".into())
            } else {
                None
            },
        },
        web: WebCompanionCapabilities {
            browser_engine: if has_blink_browser {
                "blink_chrome".into()
            } else {
                "unmeasured".into()
            },
            webgpu: webgpu_state.into(),
            webaudio_pcm: None,
            speech_synthesis: None,
            webauthn_passkeys: None,
            viewport_logical_px: viewport_px,
            viewport_class: viewport_class.into(),
            refresh_rate_hz: None,
        },
        verified_live: true,
        airgap_verified: false,
        hardware_biometric_enrolled: false,
        measurement_source: "adb_live_probe".into(),
        probed_at_ms: now_ms,
        notes: Vec::new(),
        sensor_names: Some(measured_sensors),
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
                "browserName": if p.platform == "ios" { "iphone" } else { "android" },
                "bstack:options": {
                    "projectName": project_name,
                    "buildName": "selfware-phi-mobile-web-matrix",
                    "sessionName": format!("{}_phi_companion_and_web_capabilities", p.slug),
                    "deviceName": p.browserstack_device_name,
                    "osVersion": p.browserstack_os_version,
                    "realMobile": "true",
                    "local": true,
                },
                "probe_script": MOBILE_WEB_CAPABILITY_PROBE_JS,
                "assertions": [
                    "capabilities.webassembly === true",
                    "capabilities.webaudio_pcm === true",
                    "capabilities.webauthn_passkeys === true",
                    "horizontalOverflow === false",
                    "phiOverlapPx === 0",
                ],
            })
        })
        .collect();

    let desktop_web_targets = vec![
        json!({
            "slug": "windows_11_desktop",
            "os": "Windows",
            "osVersion": "11",
            "browsers": ["chrome", "edge", "firefox"],
            "resolution": "1920x1080",
            "browserstack_supported": true,
            "runner": "browserstack_automate",
            "local": true,
        }),
        json!({
            "slug": "windows_10_desktop",
            "os": "Windows",
            "osVersion": "10",
            "browsers": ["chrome", "edge", "firefox"],
            "resolution": "1920x1080",
            "browserstack_supported": true,
            "runner": "browserstack_automate",
            "local": true,
        }),
        json!({
            "slug": "osx_sequoia_desktop",
            "os": "OS X",
            "osVersion": "Sequoia",
            "browsers": ["safari", "chrome"],
            "resolution": "1920x1080",
            "browserstack_supported": true,
            "runner": "browserstack_automate",
            "local": true,
        }),
        json!({
            "slug": "osx_sonoma_desktop",
            "os": "OS X",
            "osVersion": "Sonoma",
            "browsers": ["safari", "chrome"],
            "resolution": "1920x1080",
            "browserstack_supported": true,
            "runner": "browserstack_automate",
            "local": true,
        }),
        json!({
            "slug": "linux_local_container_chromium",
            "os": "Linux (local/container)",
            "osVersion": "local_or_container",
            "browsers": ["chromium"],
            "resolution": "1920x1080",
            "browserstack_supported": false,
            "runner": "local_or_container_playwright_chromium",
            "notes": "BrowserStack Automate catalog has 0 Linux rows; run honestly via local or container Playwright/Chromium.",
        }),
    ];

    let ios_safari_webdriver_rules = vec![
        "Use `get_element_attribute` (`name: \"value\"`) instead of `get_element_property` (HTTP 405 Method Not Allowed on Safari for iOS).",
        "Never rely on `\\n` in `send_keys` to submit forms on Safari for iOS; locate the submit button, call `scroll_to_element` if needed, and invoke `click_element`.",
        "Prefer `scroll_to_element` over `scroll_page(\"bottom\")`, or re-read resting `scrollY` with `scroll_page(0)` before measuring coordinates.",
    ];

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
        "desktop_web_targets": desktop_web_targets,
        "ios_safari_webdriver_rules": ios_safari_webdriver_rules,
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
    pub unprobed_catalog_count: usize,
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
        "Build declarative apps for SwiftUI (iOS) & Jetpack Compose (Android/Seeker) on pure-Rust `selfware-mobile` C-ABI. Honor capability provenance strictly: never assume a sensor, USB host, WebGPU, or Seed Vault unless `verified_live` is `true` AND the capability is measured `available`; wire fallbacks whenever a row is unprobed (`verified_live: false`), `unmeasured`, `hardware_absent`, or `permission_required`.".into(),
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
        "- **Seed Vault TEE (`com.solanamobile.seedvaultimpl` v1.1+)**: Assume ONLY when `verified_live: true` and `seed_vault_tee: available`; use `ACTION_AUTHORIZE_SEED_ACCESS`/`GET_PUBLIC_KEY`/`SIGN_TRANSACTION`/`SIGN_MESSAGE` (never raw seed export).".into(),
        "- **MWA 2.0 (`com.solanamobile.wallet`)**: Native when `verified_live: true` and `available`; optional on stock Android; `deep_link_only` on iOS (fallback: `biometric_challenge` / `webauthn_passkeys` / `qr_barcode`).".into(),
        "- **SGT (`com.solanamobile.rewards`, `dappstore`) & `usb_host`**: Soft-gate SGT perks; assume `usb_host` (`usb_enumerate`/`usb_transfer`) ONLY when `verified_live: true` and `usb_host: available` (`hardware_absent` on iOS; fallback: `ble_gatt` / `nfc_ndef`).".into(),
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
        let ram_label = if p.verified_live && p.ram_measured {
            format!("{} MiB (`{}`)", p.ram_mib, p.recommended_model_tier)
        } else {
            format!("unmeasured (`{}`)", p.recommended_model_tier)
        };
        let clamp_unprobed = |val: &str| -> String {
            if !p.verified_live && matches!(val, "available" | "supported") {
                "unmeasured".to_string()
            } else {
                val.to_string()
            }
        };
        let (w_px, h_px) = p.web.viewport_logical_px;
        let hz_label = match p.web.refresh_rate_hz {
            Some(hz) => format!("@{hz}Hz"),
            None => "@unmeasured".to_string(),
        };
        lines.push(format!(
            "| {} (`{}`) | {} | `{}` {}x{} {} | {} | `{}` | `{}` | `{}` | SeedVault=`{}`, MWA=`{}` | {} |",
            p.display_name,
            p.slug,
            p.os_version,
            p.web.viewport_class,
            w_px,
            h_px,
            hz_label,
            ram_label,
            if p.verified_live { p.gpu_backend.as_str() } else { "unmeasured" },
            clamp_unprobed(p.interface_availability("usb_host")),
            if p.verified_live { p.biometric_modality.as_str() } else { "unmeasured" },
            clamp_unprobed(&p.solana.seed_vault_tee),
            clamp_unprobed(&p.solana.mobile_wallet_adapter_2),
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

    let verified_live_count = selected.iter().filter(|p| p.verified_live).count();
    let unprobed_catalog_count = selected.len().saturating_sub(verified_live_count);

    Ok(RenderedMobilePrompt {
        fits,
        measured_tokens,
        max_tokens,
        shortfall_tokens,
        device_count: selected.len(),
        verified_live_count,
        unprobed_catalog_count,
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
    crate::boot::model::validate_safe_host_target_path(path).map_err(|e| {
        anyhow::anyhow!("refusing unsafe JSON input path '{}': {e}", path.display())
    })?;
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path);
    let file = file.map_err(|e| anyhow::anyhow!("failed to open '{}': {e}", path.display()))?;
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

/// Count active (non-revoked) paired Sovereign Device Mesh devices for `project_root`
/// without creating `.selfware/` directories on disk.
pub(crate) fn count_active_paired_mesh_devices(project_root: Option<&std::path::Path>) -> usize {
    let Some(root) = project_root.filter(|p| !p.as_os_str().is_empty()) else {
        return 0;
    };
    if let Some(live) =
        crate::evolve::server::device_mesh::DeviceMeshHub::active_or_persisted_for_workspace(root)
    {
        let _ = live.sync_live_trust_and_state_from_disk();
        return live
            .list_paired_devices()
            .into_iter()
            .filter(|d| !d.revoked)
            .count();
    }
    let vault_dir = root.join(".selfware").join("mesh_vault");
    if std::fs::symlink_metadata(&vault_dir).is_err() {
        return 0;
    }
    let hub = crate::evolve::server::device_mesh::DeviceMeshHub::new(root, "", "");
    if hub.check_identity_health().is_err() {
        return 0;
    }
    hub.list_paired_devices()
        .into_iter()
        .filter(|d| !d.revoked)
        .count()
}

/// Build JSON payload for `selfware mobile fleet --json` with explicit catalog vs live provenance counts.
pub(crate) fn build_mobile_fleet_json(
    selected: &[&MobileDeviceProfile],
    paired_live_device_count: usize,
) -> Value {
    let verified_live_count = selected.iter().filter(|p| p.verified_live).count();
    let unprobed_catalog_count = selected.len().saturating_sub(verified_live_count);
    let fleet_provenance = if selected.is_empty() {
        "empty"
    } else if verified_live_count == 0 {
        "reference_catalog_unprobed"
    } else if unprobed_catalog_count == 0 {
        "verified_live"
    } else {
        "mixed_catalog_and_live"
    };
    let mut map = serde_json::Map::new();
    for p in selected {
        map.insert(p.slug.clone(), p.to_peripheral_inventory_json());
    }
    json!({
        "ok": true,
        "device_count": selected.len(),
        "catalog_profile_count": selected.len(),
        "unprobed_catalog_count": unprobed_catalog_count,
        "verified_live_count": verified_live_count,
        "paired_live_device_count": paired_live_device_count,
        "fleet_provenance": fleet_provenance,
        "devices": map,
    })
}

/// Format human-readable table for `selfware mobile fleet` distinguishing unprobed catalog specs
/// from verified/paired live devices.
pub(crate) fn format_mobile_fleet_table(
    selected: &[&MobileDeviceProfile],
    paired_live_device_count: usize,
) -> String {
    let verified_live_count = selected.iter().filter(|p| p.verified_live).count();
    let unprobed_catalog_count = selected.len().saturating_sub(verified_live_count);
    let mut lines = Vec::with_capacity(selected.len() + 2);
    lines.push(format!(
        "Mobile device catalog: {} catalog profiles ({} unprobed, {} verified live; {} live devices paired)",
        selected.len(),
        unprobed_catalog_count,
        verified_live_count,
        paired_live_device_count
    ));
    lines.push(format!(
        "{:<26} {:<8} {:<16} {:<13} {:<16} {:<16} {:<12} {:<24}",
        "SLUG",
        "OS",
        "VIEWPORT",
        "RAM (MiB)",
        "USB_HOST",
        "SEED_VAULT",
        "PROVENANCE",
        "DISPLAY_NAME"
    ));
    for p in selected {
        let (w, h) = p.web.viewport_logical_px;
        let prov = if p.verified_live {
            "verified"
        } else {
            "unprobed"
        };
        let ram_cell = if p.verified_live && p.ram_measured {
            p.ram_mib.to_string()
        } else {
            format!("{} (spec)", p.ram_mib)
        };
        lines.push(format!(
            "{:<26} {:<8} {:<16} {:<13} {:<16} {:<16} {:<12} {:<24}",
            p.slug,
            p.platform,
            format!("{}({w}x{h})", p.web.viewport_class),
            ram_cell,
            p.interface_availability("usb_host"),
            p.solana.seed_vault_tee,
            prov,
            p.display_name
        ));
    }
    lines.join("\n")
}

/// Render inline `/mobile [probe|fleet|prompt [slug]|align]` output inside `selfware chat`.
pub async fn mobile_slash_text(arg: &str) -> String {
    let runner = SystemAdbRunner;
    let project_root = std::env::current_dir().ok();
    mobile_slash_text_with_runner(arg, project_root.as_deref(), &runner).await
}

/// Deterministic `/mobile` renderer parameterized over `project_root` and `AdbRunner`.
pub(crate) async fn mobile_slash_text_with_runner(
    arg: &str,
    project_root: Option<&std::path::Path>,
    runner: &dyn AdbRunner,
) -> String {
    let trimmed = arg.trim();
    let (sub, rest) = match trimmed.split_once(char::is_whitespace) {
        Some((s, r)) => (s.trim(), r.trim()),
        None => (trimmed, ""),
    };
    match sub {
        "" | "status" | "probe" => {
            let serial_opt = (!rest.is_empty()).then_some(rest);
            let live = probe_android_device_via_adb(serial_opt, runner).await;
            let fleet = default_mobile_fleet();
            let unprobed_catalog_count = fleet.iter().filter(|p| !p.verified_live).count();
            let probed_adb_count = usize::from(live.verified_live && live.profile.is_some());
            let paired_mesh_count = count_active_paired_mesh_devices(project_root);
            let live_total = probed_adb_count + paired_mesh_count;
            let mut out = String::new();
            if let Some(ref prof) = live.profile {
                out.push_str(&format!(
                    "/mobile: LIVE ADB device {} (serial={}, slug={}, seeker={})\n  OS: {} | SoC: {} | GPU: {} | RAM: {} | tier: {}\n  Solana SMS 2.0: seed_vault_tee={}, mwa2={}, pkgs={:?}\n",
                    prof.display_name,
                    live.serial.as_deref().unwrap_or("?"),
                    prof.slug,
                    live.is_solana_seeker,
                    prof.os_version,
                    prof.soc,
                    prof.gpu_backend,
                    if prof.ram_measured {
                        format!("{} MiB", prof.ram_mib)
                    } else {
                        "unmeasured".to_string()
                    },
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
            let live_summary = if live_total == 0 {
                "0 live devices paired (0 live ADB probed, 0 mesh paired)".to_string()
            } else {
                let noun = if live_total == 1 {
                    "live device"
                } else {
                    "live devices"
                };
                format!(
                    "{live_total} {noun} probed/paired ({probed_adb_count} live ADB probed, {paired_mesh_count} mesh paired)"
                )
            };
            out.push_str(&format!(
                "  Fleet catalog: {} catalog profiles (unprobed); {} (`mobile_capability_matrix` & `mobile_app_compat_audit` tools active in chat)\n  Subcommands: `/mobile probe [serial]` | `/mobile fleet` | `/mobile prompt [slug]` | `/mobile align` | `/mobile pair [endpoint]` | `/mobile roots`",
                unprobed_catalog_count,
                live_summary
            ));
            out
        }
        "fleet" | "matrix" => {
            let fleet = default_mobile_fleet();
            let verified_count = fleet.iter().filter(|p| p.verified_live).count();
            let unprobed_count = fleet.len().saturating_sub(verified_count);
            let paired_mesh_count = count_active_paired_mesh_devices(project_root);
            let mut lines = Vec::with_capacity(fleet.len() + 1);
            lines.push(format!(
                "Mobile capability catalog ({} catalog profiles (unprobed), {} verified live, {} live devices paired):",
                unprobed_count, verified_count, paired_mesh_count
            ));
            for p in &fleet {
                let (w, h) = p.web.viewport_logical_px;
                let prov = if p.verified_live {
                    "verified"
                } else {
                    "unprobed"
                };
                let ram_label = if p.verified_live && p.ram_measured {
                    format!("{:>5} MiB", p.ram_mib)
                } else {
                    format!("{:>5} MiB (spec)", p.ram_mib)
                };
                lines.push(format!(
                    "  - {:<24} {:<7} {:>4}x{:<4} {}  seed_vault={:<14} [{}] ({})",
                    p.slug,
                    p.platform,
                    w,
                    h,
                    ram_label,
                    p.solana.seed_vault_tee,
                    prov,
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
                    "Measured mobile capability prompt ({} tokens; {} catalog profiles unprobed, {} verified live):\n{}",
                    rendered.measured_tokens,
                    rendered.unprobed_catalog_count,
                    rendered.verified_live_count,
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
        "pair" => {
            let ep_opt = (!rest.is_empty()).then_some(rest);
            let bundle_res = match project_root {
                Some(root) => build_sovereign_mesh_pairing_bundle_for_project(root, ep_opt, false),
                None => build_sovereign_mesh_pairing_bundle(ep_opt, false),
            };
            match bundle_res {
                Ok(b) => format!(
                    "/mobile pair (Sovereign Zero-Cloud Mesh):\n  Endpoint   : {}\n  Fingerprint: {}\n  TOTP (30s) : {}\n  URI        : {}",
                    b["endpoint"].as_str().unwrap_or(""),
                    b["fingerprint_hex"].as_str().unwrap_or(""),
                    b["totp_code"].as_str().unwrap_or(""),
                    b["pairing_uri"].as_str().unwrap_or(""),
                ),
                Err(e) => format!("/mobile pair error: {e}"),
            }
        }
        "roots" | "trusted-roots" => match resolve_mesh_project_root(project_root)
            .and_then(|root| list_mesh_trusted_roots_for_project(&root))
        {
            Ok(info) => format!(
                "/mobile roots ({}):\n  Enrolled SPKI-SHA256 roots: {}\n  Enrolled P-256 roots      : {}\n  Revoked X.509 serials     : {}\n  Expected Apple App ID     : {}",
                info["store_path"].as_str().unwrap_or(".selfware/mesh_trusted_roots.json"),
                info["trusted_root_count"].as_u64().unwrap_or(0),
                info["trusted_p256_root_count"].as_u64().unwrap_or(0),
                info["revoked_serial_count"].as_u64().unwrap_or(0),
                info["expected_apple_app_id"].as_str().unwrap_or("<unconfigured>"),
            ),
            Err(e) => format!("/mobile roots error: {e}"),
        },
        _ => "Usage: `/mobile [probe [serial] | fleet | prompt [slug...] | align | pair [endpoint] | roots]`".to_string(),
    }
}

/// Whether `selfware mobile <SUBCOMMAND>` explicitly requests JSON output via subcommand flags.
pub(crate) fn mobile_command_wants_json(command: &MobileCommands) -> bool {
    match command {
        MobileCommands::Fleet { json, .. }
        | MobileCommands::ProbeAdb { json, .. }
        | MobileCommands::Tunnel { json, .. }
        | MobileCommands::Prompt { json, .. }
        | MobileCommands::CheckApp { json, .. }
        | MobileCommands::IngestBrowserstack { json, .. }
        | MobileCommands::Align { json, .. }
        | MobileCommands::Pair { json, .. } => *json,
        MobileCommands::BrowserstackPlan { .. } => true,
        MobileCommands::Roots { command } => match command {
            MobileRootsCommands::List { json, .. }
            | MobileRootsCommands::Enroll { json, .. }
            | MobileRootsCommands::RemoveRoot { json, .. }
            | MobileRootsCommands::RevokeSerial { json, .. }
            | MobileRootsCommands::UnrevokeSerial { json, .. } => *json,
        },
    }
}

/// Entrypoint for `selfware mobile <SUBCOMMAND>`.
#[allow(dead_code)]
pub(crate) async fn run_mobile_command(command: &MobileCommands) -> Result<()> {
    let mut emitted = false;
    run_mobile_command_with_options(command, crate::output::is_json_mode(), &mut emitted).await
}

/// Entrypoint for `selfware mobile <SUBCOMMAND>` honoring global `--json` / `--output-format json`.
pub(crate) async fn run_mobile_command_with_options(
    command: &MobileCommands,
    json_global: bool,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    let runner = SystemAdbRunner;
    match command {
        MobileCommands::Fleet { devices, json } => {
            let emit_json = *json || json_global;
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

            let project_root = std::env::current_dir().ok();
            let paired_live_device_count =
                count_active_paired_mesh_devices(project_root.as_deref());
            if emit_json {
                let payload = build_mobile_fleet_json(&selected, paired_live_device_count);
                println!("{}", serde_json::to_string_pretty(&payload)?);
                *json_stdout_emitted = true;
            } else {
                println!(
                    "{}",
                    format_mobile_fleet_table(&selected, paired_live_device_count)
                );
            }
            Ok(())
        }
        MobileCommands::ProbeAdb { serial, json } => {
            let emit_json = *json || json_global;
            let outcome = probe_android_device_via_adb(serial.as_deref(), &runner).await;
            if emit_json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
                *json_stdout_emitted = true;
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
                    if prof.cpu_simd.is_empty() {
                        "unmeasured".to_string()
                    } else {
                        prof.cpu_simd.join(",")
                    },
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
            let emit_json = *json || json_global;
            let res = setup_adb_native_tunnel(
                serial.as_deref(),
                *engine_port,
                *phi_port,
                *dry_run,
                &runner,
            )
            .await?;
            if emit_json {
                println!("{}", serde_json::to_string_pretty(&res)?);
                *json_stdout_emitted = true;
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
            *json_stdout_emitted = true;
            Ok(())
        }
        MobileCommands::Prompt {
            devices,
            max_tokens,
            include_live_adb,
            serial,
            json,
        } => {
            let emit_json = *json || json_global;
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
                if emit_json {
                    println!("{}", serde_json::to_string_pretty(&rendered)?);
                    *json_stdout_emitted = true;
                }
                bail!(
                    "mobile prompt exceeds --max-tokens budget: measured {} tokens > cap {} tokens (shortfall: {} tokens)",
                    rendered.measured_tokens,
                    rendered.max_tokens.unwrap_or(0),
                    rendered.shortfall_tokens
                );
            }
            if emit_json {
                println!("{}", serde_json::to_string_pretty(&rendered)?);
                *json_stdout_emitted = true;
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
            let emit_json = *json || json_global;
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
            if emit_json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                *json_stdout_emitted = true;
            } else {
                println!(
                    "Mobile App Compatibility Audit for '{}' — overall_ok={} (native={}, fallback={}, blocked={}, verified_live={}, unprobed_catalog={})",
                    report.app_id,
                    report.overall_ok,
                    report.supported_native_count,
                    report.compatible_via_fallback_count,
                    report.blocked_device_count,
                    report.verified_live_device_count,
                    report.unprobed_device_count
                );
                for ge in &report.global_errors {
                    eprintln!("  [GLOBAL BLOCK] {ge}");
                }
                for v in &report.device_verdicts {
                    println!(
                        "  - {:<24} [{:<23}] provenance={:<8} services={} fallbacks={} blockers={}",
                        v.slug,
                        v.status,
                        if v.verified_live {
                            "verified"
                        } else {
                            "unprobed"
                        },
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
            if *json || json_global {
                println!("{}", serde_json::to_string_pretty(&out)?);
                *json_stdout_emitted = true;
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
            let emit_json = *json || json_global;
            let bundle =
                build_native_alignment_bundle(*engine_port, *phi_port, model_path.as_deref())?;
            if emit_json {
                println!("{}", serde_json::to_string_pretty(&bundle)?);
                *json_stdout_emitted = true;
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
        MobileCommands::Pair { endpoint, qr, json } => {
            let emit_json = *json || json_global;
            let bundle = build_sovereign_mesh_pairing_bundle(endpoint.as_deref(), *qr)?;
            if emit_json {
                println!("{}", serde_json::to_string_pretty(&bundle)?);
                *json_stdout_emitted = true;
            } else {
                println!(
                    "# Sovereign Zero-Cloud Device Mesh Pairing (RFC 8032 Ed25519 + TOTP-SHA256)"
                );
                println!(
                    "  Endpoint           : {}",
                    bundle["endpoint"].as_str().unwrap_or("")
                );
                println!(
                    "  Desktop Public Key : {}",
                    bundle["desktop_public_key_hex"].as_str().unwrap_or("")
                );
                println!(
                    "  SHA-256 Fingerprint: {}",
                    bundle["fingerprint_hex"].as_str().unwrap_or("")
                );
                if let Some(tls_fp) = bundle["tls_cert_sha256_hex"].as_str() {
                    println!("  TLS Cert SHA-256   : {tls_fp}");
                }
                println!(
                    "  6-Digit TOTP Code  : {} (step={}s, expires_in={}s)",
                    bundle["totp_code"].as_str().unwrap_or(""),
                    bundle["totp_step_secs"].as_u64().unwrap_or(30),
                    bundle["totp_expires_in_secs"].as_u64().unwrap_or(30),
                );
                println!(
                    "  Pairing URI        : {}",
                    bundle["pairing_uri"].as_str().unwrap_or("")
                );
                if let Some(ascii_qr) = bundle["ascii_qr"].as_str() {
                    println!("\n{ascii_qr}");
                }
            }
            Ok(())
        }
        MobileCommands::Roots { command } => {
            run_mobile_roots_command(command, json_global, json_stdout_emitted)
        }
    }
}

fn resolve_mesh_project_root(explicit: Option<&std::path::Path>) -> Result<PathBuf> {
    match explicit {
        Some(p) => Ok(p.to_path_buf()),
        None => std::env::current_dir().map_err(|e| {
            anyhow::anyhow!("failed to resolve current workspace directory for mobile roots: {e}")
        }),
    }
}

fn open_hub_for_trusted_roots(
    project_root: &std::path::Path,
) -> Result<crate::evolve::server::device_mesh::DeviceMeshHub> {
    // Validate on-disk `.selfware/mesh_trusted_roots.json` (0600, O_NOFOLLOW, nlink == 1, valid schema) first.
    let _ =
        crate::evolve::server::device_mesh::read_persisted_trusted_roots_if_present(project_root)
            .map_err(|e| anyhow::anyhow!("trusted roots store validation failed: {e}"))?;
    let (upstream_ep, model_name) = resolve_best_effort_local_mesh_upstream();
    let hub = crate::evolve::server::device_mesh::DeviceMeshHub::new(
        project_root,
        upstream_ep,
        model_name,
    );
    hub.sync_live_trust_and_state_from_disk()
        .map_err(|e| anyhow::anyhow!("failed loading trusted roots/mesh state store: {e}"))?;
    Ok(hub)
}

fn sync_active_in_process_hub_if_registered(project_root: &std::path::Path) {
    if let Some(live) =
        crate::evolve::server::device_mesh::DeviceMeshHub::active_or_persisted_for_workspace(
            project_root,
        )
    {
        let _ = live.sync_live_trust_and_state_from_disk();
    }
}

fn format_trusted_roots_summary(
    project_root: &std::path::Path,
    store: &crate::evolve::server::device_mesh::PersistedMeshTrustedRoots,
    persisted: bool,
) -> Value {
    let store_path = project_root
        .join(".selfware")
        .join(crate::evolve::server::device_mesh::MESH_TRUSTED_ROOTS_FILENAME);
    json!({
        "ok": true,
        "persisted": persisted,
        "store_path": store_path.to_string_lossy(),
        "schema_version": store.schema_version,
        "trusted_root_count": store.trusted_roots_spki_sha256.len(),
        "trusted_p256_root_count": store.trusted_roots_p256_hex.len(),
        "trusted_cert_count": store.trusted_root_certs_der_hex.len(),
        "revoked_serial_count": store.revoked_attestation_serials.len(),
        "expected_apple_app_id": store.expected_apple_app_id,
        "trusted_roots_spki_sha256": store.trusted_roots_spki_sha256,
        "trusted_roots_p256_hex": store.trusted_roots_p256_hex,
        "revoked_attestation_serials": store.revoked_attestation_serials,
    })
}

/// List enrolled platform hardware attestation roots and revoked X.509 serials for `project_root`.
pub(crate) fn list_mesh_trusted_roots_for_project(project_root: &std::path::Path) -> Result<Value> {
    let existing =
        crate::evolve::server::device_mesh::read_persisted_trusted_roots_if_present(project_root)
            .map_err(|e| anyhow::anyhow!("trusted roots store validation failed: {e}"))?;
    let persisted = existing.is_some();
    let hub = open_hub_for_trusted_roots(project_root)?;
    let store = hub
        .export_trusted_roots_store()
        .map_err(|e| anyhow::anyhow!("failed exporting trusted roots store: {e}"))?;
    Ok(format_trusted_roots_summary(
        project_root,
        &store,
        persisted,
    ))
}

/// Enroll trusted platform hardware attestation root(s) and/or expected Apple App ID into
/// `<project_root>/.selfware/mesh_trusted_roots.json` (`0600`, `O_NOFOLLOW`, `nlink == 1`).
pub(crate) fn enroll_mesh_trusted_roots_for_project(
    project_root: &std::path::Path,
    label: Option<&str>,
    pem_or_json_payload: Option<&str>,
    spki_sha256: Option<&str>,
    p256_pubkey_hex: Option<&str>,
    apple_app_id: Option<&str>,
) -> Result<Value> {
    let clean_label = label.map(str::trim).filter(|s| !s.is_empty());
    if let Some(raw) = pem_or_json_payload {
        if raw.trim().is_empty() {
            bail!("--pem-or-json input is empty (0 trusted attestation roots enrolled)");
        }
    }
    let has_pem_or_json = pem_or_json_payload
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let clean_spki = spki_sha256.map(str::trim).filter(|s| !s.is_empty());
    let clean_p256 = p256_pubkey_hex.map(str::trim).filter(|s| !s.is_empty());
    let clean_app_id = apple_app_id.map(str::trim).filter(|s| !s.is_empty());

    if !has_pem_or_json && clean_spki.is_none() && clean_p256.is_none() && clean_app_id.is_none() {
        bail!(
            "enroll requires at least one of --pem-or-json, --spki-sha256, --p256-pubkey-hex, or --apple-app-id"
        );
    }
    if (clean_spki.is_some() || clean_p256.is_some()) && clean_label.is_none() {
        bail!("--label is required when enrolling via --spki-sha256 or --p256-pubkey-hex");
    }

    let parsed_pem_or_json_roots = if let Some(payload) =
        pem_or_json_payload.filter(|s| !s.trim().is_empty())
    {
        let parsed = crate::evolve::server::device_mesh::parse_trusted_roots_pem_or_json(
            payload,
            clean_label,
        )
        .map_err(|e| anyhow::anyhow!("failed onboarding PEM/JSON trusted roots: {e}"))?;
        let root_count = {
            let mut unique_labels = std::collections::BTreeSet::new();
            unique_labels.extend(parsed.trusted_roots_spki_sha256.keys().cloned());
            unique_labels.extend(parsed.trusted_roots_p256_hex.keys().cloned());
            unique_labels.extend(parsed.trusted_root_certs_der_hex.keys().cloned());
            unique_labels.len()
        };
        if root_count == 0 {
            bail!(
                "no trusted attestation roots were found in --pem-or-json input (0 roots enrolled; refusing to save mesh_trusted_roots.json)"
            );
        }
        root_count
    } else {
        0usize
    };

    let planned_roots = parsed_pem_or_json_roots
        + usize::from(clean_p256.is_some())
        + usize::from(clean_spki.is_some());
    if planned_roots == 0 {
        bail!(
            "no trusted attestation roots were enrolled (0 roots enrolled; pass at least one root via --pem-or-json, --spki-sha256, or --p256-pubkey-hex)"
        );
    }

    let hub = open_hub_for_trusted_roots(project_root)?;
    let mut enrolled_items = 0usize;

    if let Some(payload) = pem_or_json_payload.filter(|s| !s.trim().is_empty()) {
        let n = hub
            .load_trusted_roots_from_pem_or_json_with_label(payload, clean_label)
            .map_err(|e| anyhow::anyhow!("failed onboarding PEM/JSON trusted roots: {e}"))?;
        enrolled_items += n;
    }
    if let Some(p256_hex) = clean_p256 {
        let lbl = clean_label.expect("checked label present");
        let raw =
            hex::decode(p256_hex).map_err(|e| anyhow::anyhow!("invalid --p256-pubkey-hex: {e}"))?;
        hub.register_trusted_attestation_root_p256(lbl, &raw)
            .map_err(|e| anyhow::anyhow!("failed enrolling P-256 attestation root '{lbl}': {e}"))?;
        enrolled_items += 1;
    }
    if let Some(spki_hex) = clean_spki {
        let lbl = clean_label.expect("checked label present");
        hub.register_trusted_attestation_root_spki_sha256(lbl, spki_hex)
            .map_err(|e| {
                anyhow::anyhow!("failed enrolling SPKI SHA-256 attestation root '{lbl}': {e}")
            })?;
        enrolled_items += 1;
    }
    if let Some(app_id) = clean_app_id {
        hub.set_expected_apple_app_id(Some(app_id.to_string()))
            .map_err(|e| anyhow::anyhow!("failed setting expected Apple App ID: {e}"))?;
        enrolled_items += 1;
    }

    let _saved_path = hub
        .save_trusted_roots_to_disk()
        .map_err(|e| anyhow::anyhow!("failed persisting mesh_trusted_roots.json: {e}"))?;
    sync_active_in_process_hub_if_registered(project_root);
    let store = hub
        .export_trusted_roots_store()
        .map_err(|e| anyhow::anyhow!("failed exporting trusted roots store: {e}"))?;
    let mut summary = format_trusted_roots_summary(project_root, &store, true);
    summary["enrolled_roots"] = json!(planned_roots);
    summary["enrolled_items"] = json!(enrolled_items);
    Ok(summary)
}

/// Remove an enrolled trusted attestation root by `label` and persist `mesh_trusted_roots.json`.
pub(crate) fn remove_mesh_trusted_root_for_project(
    project_root: &std::path::Path,
    label: &str,
) -> Result<Value> {
    let store_existed = project_root
        .join(".selfware")
        .join(crate::evolve::server::device_mesh::MESH_TRUSTED_ROOTS_FILENAME)
        .exists();
    let hub = open_hub_for_trusted_roots(project_root)?;
    let removed = hub
        .remove_trusted_attestation_root(label)
        .map_err(|e| anyhow::anyhow!("failed removing trusted attestation root '{label}': {e}"))?;
    if removed {
        let _ = hub
            .save_trusted_roots_to_disk()
            .map_err(|e| anyhow::anyhow!("failed persisting mesh_trusted_roots.json: {e}"))?;
        sync_active_in_process_hub_if_registered(project_root);
    }
    let store = hub
        .export_trusted_roots_store()
        .map_err(|e| anyhow::anyhow!("failed exporting trusted roots store: {e}"))?;
    let mut summary = format_trusted_roots_summary(project_root, &store, removed || store_existed);
    summary["removed"] = json!(removed);
    summary["label"] = json!(label.trim());
    if !removed {
        summary["ok"] = json!(false);
        summary["error"] = json!(format!(
            "trusted attestation root '{}' was not enrolled",
            label.trim()
        ));
    }
    Ok(summary)
}

/// Add an X.509 certificate serial number (hex) to the persisted revocation blocklist in `mesh_trusted_roots.json`.
pub(crate) fn revoke_mesh_attestation_serial_for_project(
    project_root: &std::path::Path,
    serial_hex: &str,
) -> Result<Value> {
    let hub = open_hub_for_trusted_roots(project_root)?;
    let normalized = hub
        .revoke_attestation_serial(serial_hex)
        .map_err(|e| anyhow::anyhow!("failed revoking certificate serial '{serial_hex}': {e}"))?;
    let _ = hub
        .save_trusted_roots_to_disk()
        .map_err(|e| anyhow::anyhow!("failed persisting mesh_trusted_roots.json: {e}"))?;
    sync_active_in_process_hub_if_registered(project_root);
    let store = hub
        .export_trusted_roots_store()
        .map_err(|e| anyhow::anyhow!("failed exporting trusted roots store: {e}"))?;
    let mut summary = format_trusted_roots_summary(project_root, &store, true);
    summary["revoked_serial"] = json!(normalized);
    Ok(summary)
}

/// Remove an X.509 certificate serial number (hex) from the persisted revocation blocklist in `mesh_trusted_roots.json`.
pub(crate) fn unrevoke_mesh_attestation_serial_for_project(
    project_root: &std::path::Path,
    serial_hex: &str,
) -> Result<Value> {
    let store_existed = project_root
        .join(".selfware")
        .join(crate::evolve::server::device_mesh::MESH_TRUSTED_ROOTS_FILENAME)
        .exists();
    let hub = open_hub_for_trusted_roots(project_root)?;
    let removed = hub
        .unrevoke_attestation_serial(serial_hex)
        .map_err(|e| anyhow::anyhow!("failed unrevoking certificate serial '{serial_hex}': {e}"))?;
    if removed {
        let _ = hub
            .save_trusted_roots_to_disk()
            .map_err(|e| anyhow::anyhow!("failed persisting mesh_trusted_roots.json: {e}"))?;
        sync_active_in_process_hub_if_registered(project_root);
    }
    let store = hub
        .export_trusted_roots_store()
        .map_err(|e| anyhow::anyhow!("failed exporting trusted roots store: {e}"))?;
    let mut summary = format_trusted_roots_summary(project_root, &store, removed || store_existed);
    summary["unrevoked"] = json!(removed);
    if !removed {
        summary["ok"] = json!(false);
        summary["error"] = json!(format!(
            "X.509 serial '{serial_hex}' was not present in revoked_attestation_serials"
        ));
    }
    Ok(summary)
}

fn print_trusted_roots_human(summary: &Value) {
    println!(
        "# Sovereign Mesh Platform Attestation Trusted Roots ({})",
        summary["store_path"].as_str().unwrap_or("")
    );
    println!(
        "  Enrolled SPKI-SHA256 roots: {}",
        summary["trusted_root_count"].as_u64().unwrap_or(0)
    );
    if let Some(obj) = summary["trusted_roots_spki_sha256"].as_object() {
        for (lbl, pin) in obj {
            println!("    - {:<28} {}", lbl, pin.as_str().unwrap_or(""));
        }
    }
    println!(
        "  Revoked X.509 serials     : {}",
        summary["revoked_serial_count"].as_u64().unwrap_or(0)
    );
    if let Some(arr) = summary["revoked_attestation_serials"].as_array() {
        for s in arr {
            if let Some(ser) = s.as_str() {
                println!("    - {ser}");
            }
        }
    }
    if let Some(app_id) = summary["expected_apple_app_id"].as_str() {
        println!("  Expected Apple App ID     : {app_id}");
    }
}

fn run_mobile_roots_command(
    command: &MobileRootsCommands,
    json_global: bool,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    match command {
        MobileRootsCommands::List { project_root, json } => {
            let root = resolve_mesh_project_root(project_root.as_deref())?;
            let summary = list_mesh_trusted_roots_for_project(&root)?;
            if *json || json_global {
                println!("{}", serde_json::to_string_pretty(&summary)?);
                *json_stdout_emitted = true;
            } else {
                print_trusted_roots_human(&summary);
            }
            Ok(())
        }
        MobileRootsCommands::Enroll {
            label,
            pem_or_json,
            spki_sha256,
            p256_pubkey_hex,
            apple_app_id,
            project_root,
            json,
        } => {
            let root = resolve_mesh_project_root(project_root.as_deref())?;
            let payload_opt = match pem_or_json.as_deref() {
                Some(path_or_stdin) => Some(read_cli_json_input(path_or_stdin)?),
                None => None,
            };
            let summary = enroll_mesh_trusted_roots_for_project(
                &root,
                label.as_deref(),
                payload_opt.as_deref(),
                spki_sha256.as_deref(),
                p256_pubkey_hex.as_deref(),
                apple_app_id.as_deref(),
            )?;
            if *json || json_global {
                println!("{}", serde_json::to_string_pretty(&summary)?);
                *json_stdout_emitted = true;
            } else {
                print_trusted_roots_human(&summary);
            }
            Ok(())
        }
        MobileRootsCommands::RemoveRoot {
            label,
            project_root,
            json,
        } => {
            let root = resolve_mesh_project_root(project_root.as_deref())?;
            let summary = remove_mesh_trusted_root_for_project(&root, label)?;
            if *json || json_global {
                println!("{}", serde_json::to_string_pretty(&summary)?);
                *json_stdout_emitted = true;
            } else {
                print_trusted_roots_human(&summary);
            }
            if summary["removed"] != serde_json::json!(true) {
                bail!("trusted attestation root '{label}' was not enrolled");
            }
            Ok(())
        }
        MobileRootsCommands::RevokeSerial {
            serial_hex,
            project_root,
            json,
        } => {
            let root = resolve_mesh_project_root(project_root.as_deref())?;
            let summary = revoke_mesh_attestation_serial_for_project(&root, serial_hex)?;
            if *json || json_global {
                println!("{}", serde_json::to_string_pretty(&summary)?);
                *json_stdout_emitted = true;
            } else {
                print_trusted_roots_human(&summary);
            }
            Ok(())
        }
        MobileRootsCommands::UnrevokeSerial {
            serial_hex,
            project_root,
            json,
        } => {
            let root = resolve_mesh_project_root(project_root.as_deref())?;
            let summary = unrevoke_mesh_attestation_serial_for_project(&root, serial_hex)?;
            if *json || json_global {
                println!("{}", serde_json::to_string_pretty(&summary)?);
                *json_stdout_emitted = true;
            } else {
                print_trusted_roots_human(&summary);
            }
            if summary["unrevoked"] != serde_json::json!(true) {
                bail!("X.509 serial '{serial_hex}' was not present in revoked_attestation_serials");
            }
            Ok(())
        }
    }
}

/// Default local `self-evolve` / Sovereign Device Mesh pinned-HTTPS socket address when `--endpoint` is omitted (`M1`).
const DEFAULT_MESH_PAIR_TLS_SOCKET_ADDR: std::net::SocketAddr =
    std::net::SocketAddr::V4(std::net::SocketAddrV4::new(
        std::net::Ipv4Addr::LOCALHOST,
        crate::evolve::server::DEFAULT_MESH_TLS_PORT,
    ));

/// Default local `self-evolve` / Sovereign Device Mesh pinned-HTTPS endpoint when `--endpoint` is omitted (`M1`).
const DEFAULT_MESH_PAIR_TLS_ENDPOINT: &str = "https://127.0.0.1:8443";

#[cfg(test)]
fn shared_test_port_8443_semaphore() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SEM: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::OnceLock::new();
    SEM.get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(1)))
}

#[cfg(test)]
pub(crate) async fn acquire_test_port_8443_async() -> tokio::sync::OwnedSemaphorePermit {
    std::sync::Arc::clone(shared_test_port_8443_semaphore())
        .acquire_owned()
        .await
        .expect("port 8443 test semaphore never closed")
}

#[cfg(test)]
pub(crate) fn acquire_test_port_8443_blocking() -> tokio::sync::OwnedSemaphorePermit {
    let sem = shared_test_port_8443_semaphore();
    loop {
        if let Ok(permit) = std::sync::Arc::clone(sem).try_acquire_owned() {
            return permit;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn is_unverified_mesh_tls_addr_occupied(addr: std::net::SocketAddr) -> bool {
    static PROBE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = PROBE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(150)).is_ok() {
        return true;
    }
    match std::net::TcpListener::bind(addr) {
        Ok(probe_listener) => {
            drop(probe_listener);
            false
        }
        Err(err) => err.kind() == std::io::ErrorKind::AddrInUse,
    }
}

fn format_mesh_tls_addr_https_endpoint(addr: std::net::SocketAddr) -> String {
    let effective_ip = match addr.ip() {
        std::net::IpAddr::V4(v4) if v4.is_unspecified() => {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        }
        std::net::IpAddr::V6(v6) if v6.is_unspecified() => {
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        }
        other => other,
    };
    let port = addr.port();
    match effective_ip {
        std::net::IpAddr::V4(v4) => format!("https://{v4}:{port}"),
        std::net::IpAddr::V6(v6) => format!("https://[{v6}]:{port}"),
    }
}

fn validate_sovereign_mesh_endpoint(raw_endpoint: Option<&str>) -> Result<String> {
    let candidate = match raw_endpoint {
        Some(raw) => {
            if raw.bytes().any(|b| b <= 0x1F || b == 0x7F) {
                bail!("--endpoint must not contain ASCII control bytes");
            }
            let trimmed = raw.trim_matches(' ');
            if trimmed.is_empty() {
                DEFAULT_MESH_PAIR_TLS_ENDPOINT
            } else {
                trimmed
            }
        }
        None => DEFAULT_MESH_PAIR_TLS_ENDPOINT,
    };
    crate::evolve::server::device_mesh::validate_and_canonicalize_sovereign_mesh_endpoint(candidate)
        .map_err(|e| anyhow::anyhow!("invalid --endpoint '{candidate}': {e}"))
}

fn resolve_best_effort_local_mesh_upstream() -> (String, String) {
    const FALLBACK_ENDPOINT: &str = "http://127.0.0.1:8787/v1";
    const FALLBACK_MODEL: &str = "lfm3-1.7b-gsq-1gb";

    let Ok(cfg) = crate::config::Config::load(None) else {
        return (FALLBACK_ENDPOINT.to_string(), FALLBACK_MODEL.to_string());
    };
    let raw_ep = cfg.endpoint.trim();
    let clean_ep = if !raw_ep.is_empty()
        && matches!(
            crate::boot::endpoint_scout::classify_endpoint_privacy_tier(raw_ep),
            crate::boot::endpoint_scout::PrivacyTier::SovereignLoopback
                | crate::boot::endpoint_scout::PrivacyTier::PrivateLanCompute
        ) {
        let scrubbed =
            crate::config::redact_endpoint(&crate::api::usage::scrub_endpoint_url(raw_ep));
        if scrubbed.contains("REDACTED") || scrubbed.contains("<redacted>") {
            FALLBACK_ENDPOINT.to_string()
        } else {
            scrubbed
        }
    } else {
        FALLBACK_ENDPOINT.to_string()
    };

    let raw_model = cfg.model.trim();
    let clean_model = if raw_model.is_empty() {
        FALLBACK_MODEL.to_string()
    } else {
        crate::api::usage::redact_and_bound_preview(raw_model, 128)
    };
    (clean_ep, clean_model)
}

/// Build a Sovereign Device Mesh pairing bundle (`selfware mobile pair [--endpoint ...] [--qr] [--json]`)
/// backed by the workspace's persistent owner-only bootstrap identity (`.selfware/mesh_hub_identity.json`).
pub(crate) fn build_sovereign_mesh_pairing_bundle(
    endpoint: Option<&str>,
    include_qr: bool,
) -> Result<Value> {
    let project_root = std::env::current_dir().map_err(|e| {
        anyhow::anyhow!(
            "failed to resolve current workspace directory for mobile mesh pairing: {e}"
        )
    })?;
    build_sovereign_mesh_pairing_bundle_for_project(&project_root, endpoint, include_qr)
}

#[cfg(test)]
fn resolve_sovereign_mesh_pair_endpoint_with_default_addr(
    hub: &crate::evolve::server::device_mesh::DeviceMeshHub,
    raw_endpoint: Option<&str>,
    default_addr: std::net::SocketAddr,
) -> Result<String> {
    if let Some(raw) = raw_endpoint {
        if raw.bytes().any(|b| b <= 0x1F || b == 0x7F) || !raw.trim_matches(' ').is_empty() {
            return validate_sovereign_mesh_endpoint(Some(raw));
        }
    }
    let verified = hub
        .verify_active_tls_listener_record_if_present()
        .map_err(|e| {
            anyhow::anyhow!("failed inspecting active sovereign mesh TLS listener: {e}")
        })?;
    resolve_sovereign_mesh_pair_endpoint_with_verified_record(
        hub,
        None,
        verified.as_ref(),
        default_addr,
    )
}

fn resolve_sovereign_mesh_pair_endpoint_with_verified_record(
    hub: &crate::evolve::server::device_mesh::DeviceMeshHub,
    raw_endpoint: Option<&str>,
    verified_active_record: Option<
        &crate::evolve::server::device_mesh::ActiveMeshTlsListenerRecord,
    >,
    default_addr: std::net::SocketAddr,
) -> Result<String> {
    if let Some(raw) = raw_endpoint {
        if raw.bytes().any(|b| b <= 0x1F || b == 0x7F) || !raw.trim_matches(' ').is_empty() {
            return validate_sovereign_mesh_endpoint(Some(raw));
        }
    }
    if let Some(record) = verified_active_record {
        return validate_sovereign_mesh_endpoint(Some(&record.https_endpoint));
    }
    if let Some(in_proc_https) = hub.active_tls_endpoint() {
        return validate_sovereign_mesh_endpoint(Some(&in_proc_https));
    }
    #[cfg(test)]
    let raw_env_res = if crate::test_support::state_lock_held_by_other_caller() {
        Err(std::env::VarError::NotPresent)
    } else {
        std::env::var("SELFWARE_MESH_TLS_ADDR")
    };
    #[cfg(not(test))]
    let raw_env_res = std::env::var("SELFWARE_MESH_TLS_ADDR");
    if let Ok(raw_env) = raw_env_res {
        let trimmed = raw_env.trim();
        if !trimmed.is_empty() {
            let addr = trimmed.parse::<std::net::SocketAddr>().map_err(|e| {
                anyhow::anyhow!(
                    "invalid SELFWARE_MESH_TLS_ADDR '{trimmed}' (expected <ip>:<port>): {e}"
                )
            })?;
            if addr.port() == 0 {
                bail!(
                    "invalid SELFWARE_MESH_TLS_ADDR '{trimmed}': port :0 is not permitted in SELFWARE_MESH_TLS_ADDR (expected explicit non-zero port 1..=65535)"
                );
            }
            let env_https = format_mesh_tls_addr_https_endpoint(addr);
            return validate_sovereign_mesh_endpoint(Some(&env_https));
        }
    }
    if is_unverified_mesh_tls_addr_occupied(default_addr) {
        bail!(
            "default sovereign mesh TLS address {default_addr} is already occupied by another process (not a verified running EvolveServer for this workspace); start `selfware self-evolve` first so `selfware mobile pair` discovers its bound fallback HTTPS port automatically, or pass `--endpoint https://127.0.0.1:<port>` / `SELFWARE_MESH_TLS_ADDR=127.0.0.1:<port>`"
        );
    }
    let default_https = format_mesh_tls_addr_https_endpoint(default_addr);
    validate_sovereign_mesh_endpoint(Some(&default_https))
}

/// Build a Sovereign Device Mesh pairing bundle for an explicit `project_root`, loading or
/// creating `<project_root>/.selfware/mesh_hub_identity.json` and
/// `<project_root>/.selfware/mesh_lan_tls_identity.json` (`0600`, `O_NOFOLLOW`, `nlink == 1`)
/// so the QR/TOTP bundle matches a running `EvolveServer` on the same workspace.
pub(crate) fn build_sovereign_mesh_pairing_bundle_for_project(
    project_root: &std::path::Path,
    endpoint: Option<&str>,
    include_qr: bool,
) -> Result<Value> {
    if let Some(raw) = endpoint {
        if raw.bytes().any(|b| b <= 0x1F || b == 0x7F) || !raw.trim_matches(' ').is_empty() {
            let _ = validate_sovereign_mesh_endpoint(Some(raw))?;
        }
    }
    let (upstream_endpoint, configured_model) = resolve_best_effort_local_mesh_upstream();
    let hub = crate::evolve::server::device_mesh::DeviceMeshHub::load_or_create(
        project_root,
        upstream_endpoint,
        configured_model,
    )
    .map_err(|e| anyhow::anyhow!("failed loading sovereign mesh bootstrap identity: {e}"))?;
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64;
    build_sovereign_mesh_pairing_bundle_with_hub(&hub, endpoint, unix_ms, include_qr)
}

/// Deterministic helper building a Sovereign Device Mesh pairing bundle from an explicit `DeviceMeshHub` and clock.
///
/// Whenever `hub` is backed by a workspace `project_root`, persists owner-only `0600`
/// `<project_root>/.selfware/mesh_hub_identity.json` and
/// `<project_root>/.selfware/mesh_lan_tls_identity.json` before resolving the bootstrap pin so a
/// subsequently started `EvolveServer` adopts the exact same hub Ed25519 key and X.509 certificate.
pub(crate) fn build_sovereign_mesh_pairing_bundle_with_hub(
    hub: &crate::evolve::server::device_mesh::DeviceMeshHub,
    endpoint: Option<&str>,
    unix_ms: u64,
    include_qr: bool,
) -> Result<Value> {
    hub.check_identity_health()
        .map_err(|e| anyhow::anyhow!("sovereign mesh bootstrap identity invalid: {e}"))?;
    let explicit_clean = match endpoint {
        Some(raw)
            if raw.bytes().any(|b| b <= 0x1F || b == 0x7F) || !raw.trim_matches(' ').is_empty() =>
        {
            Some(validate_sovereign_mesh_endpoint(Some(raw))?)
        }
        _ => None,
    };
    let verified_active_record =
        hub.verify_active_tls_listener_record_if_present()
            .map_err(|e| {
                anyhow::anyhow!("failed inspecting active sovereign mesh TLS listener: {e}")
            })?;
    let clean_endpoint = match explicit_clean {
        Some(ep) => ep,
        None => resolve_sovereign_mesh_pair_endpoint_with_verified_record(
            hub,
            None,
            verified_active_record.as_ref(),
            DEFAULT_MESH_PAIR_TLS_SOCKET_ADDR,
        )?,
    };
    let project_root_backed = hub
        .persist_identity_if_backed_by_project_root()
        .map_err(|e| anyhow::anyhow!("failed persisting sovereign mesh bootstrap identity: {e}"))?;
    if project_root_backed {
        let extra_ips = crate::evolve::server::device_mesh::parse_endpoint_san_ips(&clean_endpoint);
        hub.load_or_create_pinned_lan_tls_identity_with_verified_record(
            &extra_ips,
            verified_active_record.as_ref(),
        )
        .map_err(|e| anyhow::anyhow!("failed loading sovereign mesh LAN TLS identity: {e}"))?;
    }
    let bootstrap = hub
        .try_bootstrap_for_endpoint_with_verified_record(
            &clean_endpoint,
            verified_active_record.as_ref(),
        )
        .map_err(|e| anyhow::anyhow!("failed resolving sovereign mesh TLS bootstrap pin: {e}"))?;
    let pairing_uri = bootstrap.pairing_uri();
    let totp_code = bootstrap.totp_code_at(unix_ms);
    let step_secs = bootstrap.totp_step_secs.max(1);
    let totp_expires_in_secs = step_secs - ((unix_ms / 1000) % step_secs);
    let ascii_qr = if include_qr {
        Some(render_iso18004_ascii_qr(pairing_uri.as_str())?)
    } else {
        None
    };
    Ok(json!({
        "ok": true,
        "version": bootstrap.version,
        "hub_id": bootstrap.hub_id,
        "endpoint": bootstrap.endpoint,
        "pairing_uri": pairing_uri.as_str(),
        "desktop_public_key_hex": bootstrap.desktop_public_key_hex,
        "fingerprint_hex": bootstrap.fingerprint_hex,
        "tls_cert_sha256_hex": bootstrap.tls_cert_sha256_hex,
        "tls_spki_sha256_hex": bootstrap.tls_spki_sha256_hex,
        "totp_code": totp_code,
        "totp_step_secs": bootstrap.totp_step_secs,
        "totp_expires_in_secs": totp_expires_in_secs,
        "cloud_bytes_sent": 0,
        "ascii_qr": ascii_qr,
    }))
}

fn qr_gf256_mul(mut a: u8, mut b: u8) -> u8 {
    let mut acc = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            acc ^= a;
        }
        let carry = (a & 0x80) != 0;
        a <<= 1;
        if carry {
            a ^= 0x1d;
        }
        b >>= 1;
    }
    acc
}

fn qr_rs_remainder(data: &[u8], ec_len: usize) -> Vec<u8> {
    let mut gen = vec![1u8];
    let mut root = 1u8;
    for _ in 0..ec_len {
        let mut next = vec![0u8; gen.len() + 1];
        for (i, &coef) in gen.iter().enumerate() {
            next[i] ^= coef;
            next[i + 1] ^= qr_gf256_mul(coef, root);
        }
        gen = next;
        root = qr_gf256_mul(root, 2);
    }

    let mut rem = vec![0u8; ec_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[ec_len - 1] = 0;
        for (slot, &g) in rem.iter_mut().zip(&gen[1..]) {
            *slot ^= qr_gf256_mul(g, factor);
        }
    }
    rem
}

/// Pure-Rust ISO/IEC 18004 Level-L Byte-mode compact terminal QR renderer (`▀`, `▄`, `█`, ` `).
pub(crate) fn render_iso18004_ascii_qr(payload: &str) -> Result<String> {
    let bytes = payload.as_bytes();
    let (version, size, align, blocks): (u32, usize, &[usize], &[(usize, usize, usize)]) =
        if bytes.len() <= 78 {
            (4, 33, &[6, 26], &[(1, 80, 20)])
        } else if bytes.len() <= 271 {
            (10, 57, &[6, 28, 50], &[(2, 68, 18), (2, 69, 18)])
        } else if bytes.len() <= 425 {
            (13, 69, &[6, 34, 62], &[(4, 107, 26)])
        } else {
            bail!(
                "QR payload length {} exceeds compact terminal QR capacity (425 bytes)",
                bytes.len()
            );
        };

    let total_data_cw: usize = blocks.iter().map(|(cnt, dcw, _)| cnt * dcw).sum();
    let mut bits = Vec::with_capacity(total_data_cw * 8);
    let push_bits = |out: &mut Vec<bool>, val: usize, width: usize| {
        for shift in (0..width).rev() {
            out.push(((val >> shift) & 1) == 1);
        }
    };
    // Byte mode indicator (0100) + character count (8 bits for v<=9, 16 bits for v>=10).
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, bytes.len(), if version <= 9 { 8 } else { 16 });
    for &b in bytes {
        push_bits(&mut bits, usize::from(b), 8);
    }
    let max_bits = total_data_cw * 8;
    let term_zeros = 4.min(max_bits.saturating_sub(bits.len()));
    bits.resize(bits.len() + term_zeros, false);
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }

    let mut data_cw = Vec::with_capacity(total_data_cw);
    for chunk in bits.as_chunks::<8>().0 {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        data_cw.push(byte);
    }
    for idx in data_cw.len()..total_data_cw {
        data_cw.push(if (idx - bits.len() / 8).is_multiple_of(2) {
            0xec
        } else {
            0x11
        });
    }

    let mut block_pairs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut offset = 0usize;
    let mut max_dcw = 0usize;
    let mut ec_len = 0usize;
    for &(count, dcw, ecw) in blocks {
        max_dcw = max_dcw.max(dcw);
        ec_len = ecw;
        for _ in 0..count {
            let slice = data_cw[offset..offset + dcw].to_vec();
            offset += dcw;
            let ec = qr_rs_remainder(&slice, ecw);
            block_pairs.push((slice, ec));
        }
    }

    let mut interleaved = Vec::with_capacity(total_data_cw + block_pairs.len() * ec_len);
    for col in 0..max_dcw {
        for (d, _) in &block_pairs {
            if col < d.len() {
                interleaved.push(d[col]);
            }
        }
    }
    for col in 0..ec_len {
        for (_, e) in &block_pairs {
            interleaved.push(e[col]);
        }
    }

    let mut grid: Vec<Vec<Option<bool>>> = vec![vec![None; size]; size];
    let mut is_func: Vec<Vec<bool>> = vec![vec![false; size]; size];
    macro_rules! set_func {
        ($r:expr, $c:expr, $dark:expr) => {{
            let (r_idx, c_idx) = ($r, $c);
            grid[r_idx][c_idx] = Some($dark);
            is_func[r_idx][c_idx] = true;
        }};
    }

    // 3 corner 7x7 finder patterns + 1-module white separators.
    for &(fr, fc) in &[(0usize, 0usize), (0, size - 7), (size - 7, 0)] {
        for dr in -1isize..=7 {
            for dc in -1isize..=7 {
                let nr = fr as isize + dr;
                let nc = fc as isize + dc;
                if nr >= 0 && nr < size as isize && nc >= 0 && nc < size as isize {
                    let dark = (0..=6).contains(&dr)
                        && (0..=6).contains(&dc)
                        && (dr == 0
                            || dr == 6
                            || dc == 0
                            || dc == 6
                            || ((2..=4).contains(&dr) && (2..=4).contains(&dc)));
                    set_func!(nr as usize, nc as usize, dark);
                }
            }
        }
    }

    // 5x5 alignment patterns skipping the 3 finder corners.
    for &ar in align {
        for &ac in align {
            let overlaps_finder =
                (ar <= 8 && (ac <= 8 || ac >= size - 9)) || (ar >= size - 9 && ac <= 8);
            if overlaps_finder {
                continue;
            }
            for dr in -2isize..=2 {
                for dc in -2isize..=2 {
                    let dark = dr.abs().max(dc.abs()) != 1;
                    set_func!(
                        (ar as isize + dr) as usize,
                        (ac as isize + dc) as usize,
                        dark
                    );
                }
            }
        }
    }

    // Timing lines (row 6 and col 6).
    for i in 8..(size - 8) {
        if !is_func[6][i] {
            set_func!(6, i, i.is_multiple_of(2));
        }
        if !is_func[i][6] {
            set_func!(i, 6, i.is_multiple_of(2));
        }
    }

    // Reserve format information + dark module.
    for i in 0..9 {
        if i != 6 && !is_func[8][i] {
            set_func!(8, i, false);
        }
        if i != 6 && !is_func[i][8] {
            set_func!(i, 8, false);
        }
    }
    for i in 0..8 {
        set_func!(8, size - 1 - i, false);
        if i < 7 {
            set_func!(size - 1 - i, 8, false);
        }
    }
    set_func!(size - 8, 8, true);

    // 18-bit BCH version information for v >= 7.
    if version >= 7 {
        let mut rem = version << 12;
        for i in (0..6).rev() {
            if (rem & (1 << (i + 12))) != 0 {
                rem ^= 0x1f25 << i;
            }
        }
        let vbits = (version << 12) | rem;
        for i in 0..18usize {
            let dark = ((vbits >> i) & 1) == 1;
            let a = i / 3;
            let b = size - 11 + (i % 3);
            set_func!(a, b, dark);
            set_func!(b, a, dark);
        }
    }

    // Zig-zag codeword placement with Mask 0 ((r + c) % 2 == 0).
    let mut bit_idx = 0usize;
    let total_stream_bits = interleaved.len() * 8;
    let mut upward = true;
    let mut col = size as isize - 1;
    while col >= 1 {
        if col == 6 {
            col -= 1;
        }
        let c_usize = col as usize;
        for step in 0..size {
            let r = if upward { size - 1 - step } else { step };
            for dc in [0usize, 1usize] {
                let cc = c_usize - dc;
                if !is_func[r][cc] {
                    let raw_bit = if bit_idx < total_stream_bits {
                        ((interleaved[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) == 1
                    } else {
                        false
                    };
                    bit_idx += 1;
                    let masked = if (r + cc).is_multiple_of(2) {
                        !raw_bit
                    } else {
                        raw_bit
                    };
                    grid[r][cc] = Some(masked);
                }
            }
        }
        upward = !upward;
        col -= 2;
    }

    // 15-bit BCH format info for Level L (0b01) + Mask 0 (0b000), XOR 0x5412.
    let fmt_data: u32 = 0b01_000;
    let mut fmt_rem = fmt_data << 10;
    for i in (0..5).rev() {
        if (fmt_rem & (1 << (i + 10))) != 0 {
            fmt_rem ^= 0x537 << i;
        }
    }
    let fbits = ((fmt_data << 10) | fmt_rem) ^ 0x5412;
    let fmt_bit = |idx: usize| ((fbits >> idx) & 1) == 1;
    for (i, cell) in grid[8].iter_mut().enumerate().take(6) {
        *cell = Some(fmt_bit(i));
    }
    grid[8][7] = Some(fmt_bit(6));
    grid[8][8] = Some(fmt_bit(7));
    grid[7][8] = Some(fmt_bit(8));
    for i in 9..15 {
        grid[14 - i][8] = Some(fmt_bit(i));
    }
    for i in 0..8 {
        grid[8][size - 1 - i] = Some(fmt_bit(i));
    }
    for i in 8..15 {
        grid[size - 15 + i][8] = Some(fmt_bit(i));
    }

    // Render with 2-module quiet zone using half-blocks (2 vertical modules per line).
    let quiet = 2isize;
    let span = size as isize + quiet * 2;
    let is_dark = |r: isize, c: isize| -> bool {
        if r < 0 || c < 0 || r >= size as isize || c >= size as isize {
            false
        } else {
            grid[r as usize][c as usize].unwrap_or(false)
        }
    };
    let mut out = String::new();
    let mut r = -quiet;
    while r < span - quiet {
        for c in -quiet..(size as isize + quiet) {
            let top = is_dark(r, c);
            let bot = is_dark(r + 1, c);
            let ch = match (top, bot) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            };
            out.push(ch);
        }
        r += 2;
        if r < span - quiet {
            out.push('\n');
        }
    }
    Ok(out)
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
                        ["getprop", "ro.solanamobile.genesis"] => "1\n",
                        ["pm", "list", "features"] => concat!(
                            "feature:android.hardware.microphone\n",
                            "feature:android.hardware.audio.output\n",
                            "feature:android.hardware.camera\n",
                            "feature:android.hardware.camera.front\n",
                            "feature:android.hardware.camera.flash\n",
                            "feature:android.hardware.sensor.accelerometer\n",
                            "feature:android.hardware.sensor.gyroscope\n",
                            "feature:android.hardware.sensor.compass\n",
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
                        ["pm", "list", "packages"] => concat!(
                            "package:com.android.chrome\n",
                            "package:com.google.android.webview\n",
                            "package:com.solanamobile.seedvaultimpl\n",
                            "package:com.solanamobile.wallet\n",
                            "package:com.solanamobile.genesis\n",
                            "package:com.solanamobile.dappstore\n",
                            "package:com.solanamobile.rewards\n",
                            "package:design.selfware.substrate\n",
                        ),
                        ["pm", "list", "packages", "com.solanamobile"] => concat!(
                            "package:com.solanamobile.seedvaultimpl\n",
                            "package:com.solanamobile.wallet\n",
                            "package:com.solanamobile.genesis\n",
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
                        ["dumpsys", "vibrator_manager"] => {
                            "VibratorManagerService:\n  vibratorIds: [0]\n"
                        }
                        ["dumpsys", "battery"] => "Current Battery Service state:\n  level: 88\n",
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
            assert_eq!(prof.web.webgpu, "unmeasured", "{}", prof.slug);
            assert_eq!(prof.web.webaudio_pcm, None, "{}", prof.slug);
            assert_eq!(prof.web.speech_synthesis, None, "{}", prof.slug);
            assert_eq!(prof.web.webauthn_passkeys, None, "{}", prof.slug);
            assert_eq!(prof.solana.seed_vault_tee, "unmeasured", "{}", prof.slug);
            assert_eq!(
                prof.solana.seeker_genesis_token, "unmeasured",
                "{}",
                prof.slug
            );
            assert!(!prof.solana.solana_dapp_store_measured, "{}", prof.slug);
            assert_eq!(
                prof.solana.solana_dapp_store_option(),
                None,
                "{}",
                prof.slug
            );
            assert_eq!(prof.solana.seed_vault_package, None, "{}", prof.slug);
            assert_eq!(
                prof.interface_availability("missing_unread_iface"),
                "unmeasured"
            );
            let inv = prof.to_peripheral_inventory_json();
            assert_eq!(inv["airgap_verified"], json!(false), "{}", prof.slug);
            assert_eq!(inv["ble_state"], json!("unmeasured"), "{}", prof.slug);
            assert_eq!(inv["nfc_state"], json!("unmeasured"), "{}", prof.slug);
            assert_eq!(inv["attached_usb_count"], Value::Null, "{}", prof.slug);
            assert_eq!(inv["ram_measured"], json!(false), "{}", prof.slug);
            assert_eq!(
                inv["solana_mobile"]["solana_dapp_store"],
                Value::Null,
                "{}",
                prof.slug
            );
            assert!(
                inv["solana_mobile"].get("seed_vault_package").is_none(),
                "{}",
                prof.slug
            );
            assert_eq!(
                inv["web_companion"]["webaudio_pcm"],
                Value::Null,
                "{}",
                prof.slug
            );
            assert_eq!(
                inv["web_companion"]["speech_synthesis"],
                Value::Null,
                "{}",
                prof.slug
            );
            assert_eq!(
                inv["web_companion"]["webauthn_passkeys"],
                Value::Null,
                "{}",
                prof.slug
            );
            assert_eq!(
                inv["interfaces"].as_array().map(|a| a.len()),
                Some(ALL_PERIPHERAL_INTERFACES.len())
            );
            if prof.platform == "ios" {
                assert!(!prof.usb_host_supported);
                assert_eq!(prof.interface_availability("usb_host"), "hardware_absent");
            } else {
                assert!(prof.usb_host_supported);
                assert_eq!(prof.interface_availability("usb_host"), "unmeasured");
            }
        }
        let seeker = fleet.iter().find(|p| p.slug == "solana_seeker").unwrap();
        assert_eq!(seeker.solana.seed_vault_tee, "unmeasured");
        assert_eq!(seeker.solana.seeker_genesis_token, "unmeasured");
        assert_eq!(seeker.solana.mobile_wallet_adapter_2, "unmeasured");
        assert_eq!(seeker.solana.seed_vault_package, None);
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
        assert_eq!(ok.substrate_installed.as_option(), Some(true));
        assert_eq!(ok.serial.as_deref(), Some("SEEKER2026CH2"));
        let prof = ok.profile.unwrap();
        assert_eq!(prof.slug, "solana_seeker");
        assert!(prof.ram_measured);
        assert_eq!(prof.gpu_backend, "vulkan_1_3");
        assert_eq!(prof.biometric_modality, "strongbox_biometric");
        assert_eq!(prof.web.browser_engine, "blink_chrome");
        assert_eq!(prof.web.webgpu, "unmeasured");
        assert_eq!(prof.web.webaudio_pcm, None);
        assert_eq!(prof.web.viewport_logical_px, (400, 890));
        assert_eq!(prof.solana.seed_vault_tee, "available");
        assert_eq!(
            prof.solana.seed_vault_package.as_deref(),
            Some("com.solanamobile.seedvaultimpl")
        );
        assert_eq!(prof.solana.solana_dapp_store_option(), Some(true));
        assert_eq!(prof.cpu_simd, vec!["neon", "dotprod", "fp16"]);
        let adb_inv = prof.to_peripheral_inventory_json();
        for row in adb_inv["interfaces"].as_array().unwrap() {
            assert_ne!(
                row["permission"],
                json!("granted"),
                "live ADB probe without dumpsys/appops permission read must not claim granted: {row}"
            );
        }
        assert_eq!(adb_inv["airgap_verified"], json!(false));
        assert_eq!(adb_inv["hardware_biometric_enrolled"], json!(false));
        assert!(prof.web.speech_synthesis.is_none());
        assert!(prof.web.webauthn_passkeys.is_none());
        assert!(prof.web.refresh_rate_hz.is_none());
        assert_eq!(adb_inv["ble_state"], json!("unmeasured"));
        assert_eq!(adb_inv["nfc_state"], json!("unmeasured"));
        assert_eq!(adb_inv["attached_usb_count"], Value::Null);
        assert_eq!(
            parse_android_vulkan_backend("feature:android.hardware.vulkan.version=4198400\n"),
            "vulkan_1_1"
        );
        assert_eq!(
            parse_android_vulkan_backend("feature:android.hardware.camera\n"),
            "unmeasured"
        );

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

    #[tokio::test]
    async fn adb_probe_leaves_unread_soc_simd_gpu_biometric_and_strongbox_unmeasured() {
        struct SparseAdbRunner {
            features: &'static str,
            packages_solana: &'static str,
            packages_ok: bool,
            cpuinfo_ok: bool,
            cpuinfo_stdout: &'static str,
            soc_stdout: &'static str,
        }

        #[async_trait]
        impl AdbRunner for SparseAdbRunner {
            async fn run_adb(&self, args: &[&str], _timeout: Duration) -> Result<AdbExecResult> {
                if args == ["devices", "-l"] {
                    return Ok(AdbExecResult {
                        success: true,
                        exit_code: Some(0),
                        stdout:
                            "List of devices attached\nSPARSE01\tdevice usb:1-2 model:Generic\n"
                                .into(),
                        stderr: String::new(),
                    });
                }
                let tail = if args.len() > 3 { &args[3..] } else { &[] };
                if tail == ["cat", "/proc/cpuinfo"] {
                    return Ok(AdbExecResult {
                        success: self.cpuinfo_ok,
                        exit_code: Some(if self.cpuinfo_ok { 0 } else { 1 }),
                        stdout: self.cpuinfo_stdout.into(),
                        stderr: String::new(),
                    });
                }
                if matches!(
                    tail,
                    ["pm", "list", "packages"]
                        | ["pm", "list", "packages", "com.solanamobile"]
                        | ["pm", "list", "packages", "design.selfware.substrate"]
                ) && !self.packages_ok
                {
                    return Ok(AdbExecResult {
                        success: false,
                        exit_code: Some(1),
                        stdout: String::new(),
                        stderr: "Can't find service: package\n".into(),
                    });
                }
                let stdout = match tail {
                    ["getprop", "ro.product.manufacturer"] => "GenericCorp\n",
                    ["getprop", "ro.product.model"] => "DevBoard\n",
                    ["getprop", "ro.build.version.release"] => "15\n",
                    ["getprop", "ro.build.version.sdk"] => "35\n",
                    ["getprop", "ro.soc.model"] => self.soc_stdout,
                    ["pm", "list", "features"] => self.features,
                    ["pm", "list", "packages", "com.solanamobile"] => self.packages_solana,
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

        // 1. Empty SoC, failed cpuinfo, no Vulkan, no Chrome/WebView package, no fingerprint, Seed Vault without StrongBox.
        let sparse = probe_android_device_via_adb(
            None,
            &SparseAdbRunner {
                features: "feature:android.hardware.camera\nfeature:android.hardware.nfc\n",
                packages_solana: "package:com.solanamobile.seedvaultimpl\n",
                packages_ok: true,
                cpuinfo_ok: false,
                cpuinfo_stdout: "",
                soc_stdout: "   \n",
            },
        )
        .await;
        assert!(sparse.ok && sparse.verified_live);
        assert_eq!(sparse.substrate_installed.as_option(), Some(false));
        let prof = sparse.profile.expect("live profile");
        assert_eq!(prof.soc, "unmeasured");
        assert!(
            prof.cpu_simd.is_empty(),
            "failed cpuinfo must leave cpu_simd empty"
        );
        assert_eq!(prof.gpu_backend, "unmeasured");
        assert_eq!(prof.web.browser_engine, "unmeasured");
        assert_eq!(prof.web.webgpu, "unmeasured");
        assert_eq!(prof.web.webaudio_pcm, None);
        assert_eq!(prof.biometric_modality, "none");
        assert!(
            !prof.strongbox_or_secure_enclave,
            "Seed Vault without StrongBox must not claim strongbox_or_secure_enclave"
        );
        assert_eq!(prof.solana.seed_vault_tee, "available");
        assert_eq!(
            prof.solana.seed_vault_package.as_deref(),
            Some("com.solanamobile.seedvaultimpl")
        );
        assert_eq!(
            prof.interface_availability("biometric_hsm"),
            "hardware_absent"
        );
        assert_eq!(prof.web.viewport_logical_px, (0, 0));
        assert_eq!(prof.web.viewport_class, "unmeasured");
        assert_eq!(prof.interface_availability("audio_speaker"), "unmeasured");
        assert_eq!(prof.interface_availability("haptics"), "unmeasured");
        assert_eq!(
            prof.interface_availability("system_telemetry"),
            "unmeasured"
        );
        let has_mic = prof.interface_availability("audio_mic") != "hardware_absent";
        assert!(!has_mic);
        assert_eq!(prof.solana.seeker_genesis_token, "unmeasured");
        assert_eq!(prof.solana.mobile_wallet_adapter_2, "optional_wallet_app");
        let inv = prof.to_peripheral_inventory_json();
        assert_eq!(inv["strongbox_or_secure_enclave"], json!(false));
        assert_eq!(inv["biometric_modality"], json!("none"));
        assert_eq!(inv["web_companion"]["webaudio_pcm"], Value::Null);
        assert_eq!(inv["web_companion"]["webgpu"], json!("unmeasured"));
        assert_eq!(inv["web_companion"]["browser_engine"], json!("unmeasured"));
        let nfc_row = inv["interfaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["interface"] == "nfc_ndef")
            .expect("nfc_ndef row");
        assert_eq!(nfc_row["availability"], json!("available"));
        assert_eq!(nfc_row["permission"], json!("not_determined"));
        let sensor_names = inv["sensor_names"].as_array().expect("sensor_names array");
        assert!(sensor_names.is_empty());
        for unmeasured_iface in ["audio_speaker", "haptics", "system_telemetry"] {
            let row = inv["interfaces"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["interface"] == unmeasured_iface)
                .expect("unmeasured interface row");
            assert_eq!(row["availability"], json!("unmeasured"));
            assert_eq!(
                row["permission"],
                json!("not_determined"),
                "unmeasured interface '{unmeasured_iface}' must report permission not_determined"
            );
        }

        // 2. Biometric sensor without StrongBox reports "biometric" (never "tee_biometric"),
        // leaves biometric_hsm availability "unmeasured" (no HSM read), and permission "not_determined".
        let bio_no_sb = probe_android_device_via_adb(
            None,
            &SparseAdbRunner {
                features: "feature:android.hardware.biometrics.face\n",
                packages_solana: "",
                packages_ok: true,
                cpuinfo_ok: true,
                cpuinfo_stdout: "Features : fp asimd aes\n",
                soc_stdout: "\n",
            },
        )
        .await
        .profile
        .expect("bio_no_sb profile");
        assert_eq!(bio_no_sb.soc, "unmeasured");
        assert_eq!(bio_no_sb.cpu_simd, vec!["neon"]);
        assert_eq!(bio_no_sb.biometric_modality, "biometric");
        assert!(!bio_no_sb.strongbox_or_secure_enclave);
        assert_eq!(
            bio_no_sb.interface_availability("biometric_hsm"),
            "unmeasured"
        );
        let bio_inv = bio_no_sb.to_peripheral_inventory_json();
        let bio_row = bio_inv["interfaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["interface"] == "biometric_hsm")
            .expect("biometric_hsm row");
        assert_eq!(bio_row["availability"], json!("unmeasured"));
        assert_eq!(bio_row["permission"], json!("not_determined"));

        // 3. StrongBox without any biometric feature reports biometric_modality == "none"
        // while strongbox_or_secure_enclave == true and biometric_hsm == "unmeasured" (no biometric sensor read).
        let sb_no_bio = probe_android_device_via_adb(
            None,
            &SparseAdbRunner {
                features: "feature:android.hardware.strongbox_keystore=300\n",
                packages_solana: "",
                packages_ok: true,
                cpuinfo_ok: false,
                cpuinfo_stdout: "",
                soc_stdout: "",
            },
        )
        .await
        .profile
        .expect("sb_no_bio profile");
        assert_eq!(sb_no_bio.biometric_modality, "none");
        assert!(sb_no_bio.strongbox_or_secure_enclave);
        assert_eq!(
            sb_no_bio.interface_availability("biometric_hsm"),
            "unmeasured"
        );

        // 4. Feature-only `com.solanamobile.seedvault` or failed `pm list packages` must NOT
        // fabricate `seed_vault_package`, `substrate_installed: false`, `solana_dapp_store: false`,
        // or `mobile_wallet_adapter_2: "optional_wallet_app"`.
        let pkg_failed = probe_android_device_via_adb(
            None,
            &SparseAdbRunner {
                features: "feature:com.solanamobile.seedvault\n",
                packages_solana: "",
                packages_ok: false,
                cpuinfo_ok: false,
                cpuinfo_stdout: "",
                soc_stdout: "",
            },
        )
        .await;
        assert!(pkg_failed.ok && pkg_failed.verified_live);
        assert_eq!(pkg_failed.substrate_installed.as_option(), None);
        let pkg_failed_json = serde_json::to_value(&pkg_failed).unwrap();
        assert_eq!(pkg_failed_json["substrate_installed"], Value::Null);
        let pf_prof = pkg_failed.profile.expect("pkg_failed profile");
        assert_eq!(pf_prof.solana.seed_vault_tee, "available");
        assert_eq!(pf_prof.solana.seed_vault_package, None);
        assert_eq!(pf_prof.solana.mobile_wallet_adapter_2, "unmeasured");
        assert_eq!(pf_prof.solana.solana_dapp_store_option(), None);
        let pf_inv = pf_prof.to_peripheral_inventory_json();
        assert_eq!(pf_inv["solana_mobile"]["solana_dapp_store"], Value::Null);
        assert_eq!(
            pf_inv["solana_mobile"]["mobile_wallet_adapter_2"],
            json!("unmeasured")
        );
        assert!(pf_inv["solana_mobile"].get("seed_vault_package").is_none());
    }

    #[test]
    fn browserstack_plan_and_measured_prompt_enforce_caps() {
        let fleet = default_mobile_fleet();
        for cat_dev in &fleet {
            let cat_inv = cat_dev.to_peripheral_inventory_json();
            assert_eq!(
                cat_inv["sensor_names"],
                json!([]),
                "unprobed catalog profile '{}' must not synthesize sensor_names",
                cat_dev.slug
            );
        }
        let iphone_14 = fleet.iter().find(|p| p.slug == "iphone_14").unwrap();
        assert_eq!(iphone_14.os_version, "17");
        assert_eq!(iphone_14.browserstack_os_version.as_deref(), Some("17"));
        let iphone_se = fleet.iter().find(|p| p.slug == "iphone_se_2022").unwrap();
        assert_eq!(iphone_se.os_version, "17");
        assert_eq!(iphone_se.browserstack_os_version.as_deref(), Some("17"));
        let tab_s10 = fleet
            .iter()
            .find(|p| p.slug == "samsung_galaxy_tab_s10_plus")
            .unwrap();
        assert_eq!(tab_s10.web.viewport_class, "tablet");
        assert_eq!(tab_s10.web.viewport_logical_px, (800, 1280));
        assert!(fleet.iter().all(|p| p.slug != "samsung_galaxy_z_fold_6"));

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
        let mobile_web = plan["automate_mobile_web_targets"].as_array().unwrap();
        assert_eq!(mobile_web.len(), 9);
        for target in mobile_web {
            let slug = target["slug"].as_str().unwrap();
            let dev = fleet.iter().find(|p| p.slug == slug).unwrap();
            let expected_browser = if dev.platform == "ios" {
                "iphone"
            } else {
                "android"
            };
            assert_eq!(target["browserName"], json!(expected_browser));
            assert_eq!(target["bstack:options"]["realMobile"], json!("true"));
            assert!(target.get("browserVersion").is_none());
            assert!(target["bstack:options"].get("browserVersion").is_none());
            let script = target["probe_script"].as_str().unwrap();
            assert!(script.contains("horizontalOverflow"));
            assert!(script.contains("phiOverlapPx"));
            assert!(script.contains("doc.querySelectorAll('.phi-mascot-wrapper')"));
            assert!(script.contains(
                "doc.querySelectorAll('.narration-panel, #transcript, [data-phi-caption]')"
            ));
            assert!(script.contains("mascot.contains(caption)"));
            assert!(!script.contains("doc.querySelector("));
        }
        let desktop_web = plan["desktop_web_targets"].as_array().unwrap();
        assert!(desktop_web.iter().any(|t| t["os"] == "Windows"));
        assert!(desktop_web.iter().any(|t| t["os"] == "OS X"));
        let linux_target = desktop_web
            .iter()
            .find(|t| t["os"] == "Linux (local/container)")
            .expect("Linux local/container target present");
        assert_eq!(linux_target["browserstack_supported"], json!(false));
        assert_eq!(
            linux_target["runner"],
            json!("local_or_container_playwright_chromium")
        );
        let safari_rules = plan["ios_safari_webdriver_rules"].as_array().unwrap();
        assert_eq!(safari_rules.len(), 3);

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

    #[cfg(unix)]
    #[test]
    fn read_cli_json_input_rejects_file_and_dir_symlinks_into_private_discovery_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let priv_claude = tmp.path().join("priv").join(".claude");
        let priv_git = tmp.path().join("priv").join(".git");
        std::fs::create_dir_all(&priv_claude).unwrap();
        std::fs::create_dir_all(&priv_git).unwrap();
        let secret_claude = priv_claude.join("bs_secret.json");
        let secret_git = priv_git.join("config.json");
        std::fs::write(&secret_claude, r#"[{"slug":"iphone_16_pro"}]"#).unwrap();
        std::fs::write(&secret_git, r#"[{"slug":"iphone_16_pro"}]"#).unwrap();

        let links_dir = tmp.path().join("links");
        std::fs::create_dir_all(&links_dir).unwrap();
        let file_link = links_dir.join("safe_receipts.json");
        std::os::unix::fs::symlink(&secret_claude, &file_link).unwrap();
        let dir_link = links_dir.join("git_link");
        std::os::unix::fs::symlink(&priv_git, &dir_link).unwrap();

        assert!(
            read_cli_json_input(&file_link.to_string_lossy()).is_err(),
            "file symlink into .claude must be rejected"
        );
        assert!(
            read_cli_json_input(&dir_link.join("config.json").to_string_lossy()).is_err(),
            "directory symlink into .git must be rejected"
        );

        let clean = tmp.path().join("clean.json");
        std::fs::write(&clean, r#"{"ok":true}"#).unwrap();
        assert_eq!(
            read_cli_json_input(&clean.to_string_lossy()).unwrap(),
            r#"{"ok":true}"#
        );
    }

    #[test]
    fn sovereign_mesh_pairing_bundle_generates_uri_totp_ascii_qr_and_rejects_cloud_endpoints() {
        let tmp = tempfile::tempdir().unwrap();
        let seed = [0x31u8; 32];
        let secret = *b"12345678901234567890123456789012";
        let hub = crate::evolve::server::device_mesh::DeviceMeshHub::with_keys(
            tmp.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            seed,
            secret,
        );

        // RFC 6238 reference clock 1_234_567_890_000 ms -> TOTP-SHA256 = "819424"
        let bundle = build_sovereign_mesh_pairing_bundle_with_hub(
            &hub,
            Some("https://192.168.1.42:8443/"),
            1_234_567_890_000,
            true,
        )
        .expect("pairing bundle");

        assert_eq!(bundle["ok"], json!(true));
        assert_eq!(bundle["cloud_bytes_sent"], json!(0));
        assert_eq!(bundle["endpoint"], json!("https://192.168.1.42:8443"));
        assert_eq!(bundle["totp_code"], json!("819424"));
        assert_eq!(bundle["fingerprint_hex"].as_str().map(str::len), Some(64));
        assert_eq!(
            bundle["tls_cert_sha256_hex"].as_str().map(str::len),
            Some(64)
        );
        assert_eq!(
            bundle["tls_spki_sha256_hex"].as_str().map(str::len),
            Some(64)
        );
        let uri = bundle["pairing_uri"].as_str().expect("pairing_uri");
        assert!(
            uri.starts_with("selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=")
        );
        assert!(uri.contains(&format!(
            "&fp={}",
            bundle["fingerprint_hex"].as_str().unwrap()
        )));
        assert!(uri.contains(&format!(
            "&tls_fp={}",
            bundle["tls_cert_sha256_hex"].as_str().unwrap()
        )));

        let qr = bundle["ascii_qr"].as_str().expect("ascii_qr present");
        assert!(qr.contains('█'));
        assert!(qr.lines().count() >= 25);

        // Reject cleartext http:// on non-loopback LAN hosts fail-closed.
        assert!(build_sovereign_mesh_pairing_bundle_with_hub(
            &hub,
            Some("http://192.168.1.42:7777/"),
            1_234_567_890_000,
            false,
        )
        .is_err());

        // Reject public cloud and IMDS endpoints fail-closed.
        assert!(build_sovereign_mesh_pairing_bundle_with_hub(
            &hub,
            Some("https://api.openai.com/v1"),
            1_234_567_890_000,
            false,
        )
        .is_err());
        assert!(build_sovereign_mesh_pairing_bundle_with_hub(
            &hub,
            Some("http://169.254.169.254:80"),
            1_234_567_890_000,
            false,
        )
        .is_err());
    }

    #[test]
    fn mobile_roots_cli_helpers_enroll_list_remove_and_persist_serial_revocations_owner_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root_sk = [0x61u8; 32];
        let root_pk =
            crate::evolve::server::device_mesh::p256_public_key_uncompressed(&root_sk).unwrap();
        let root_pk_hex = hex::encode(root_pk);
        let root_spki =
            crate::evolve::server::device_mesh::p256_spki_der_from_uncompressed(&root_pk);
        let expected_spki_sha = crate::evolve::server::device_mesh::sha256_hex(&root_spki);

        // 1. Initial list on clean project_root reports 0 roots and persisted=false without creating files.
        let initial = list_mesh_trusted_roots_for_project(tmp.path()).unwrap();
        assert_eq!(initial["ok"], json!(true));
        assert_eq!(initial["persisted"], json!(false));
        assert_eq!(initial["trusted_root_count"], json!(0));
        assert_eq!(initial["revoked_serial_count"], json!(0));
        assert!(!tmp.path().join(".selfware").exists());

        // 1b. Zero-root enrollment attempts (`{}`, empty root maps, serial-only JSON without roots,
        //     whitespace `--pem-or-json`, or `--apple-app-id` alone with 0 roots) MUST fail closed
        //     and NEVER create or save `.selfware/mesh_trusted_roots.json`.
        for zero_root_payload in [
            "   ",
            "{}",
            "{\"trusted_roots_spki_sha256\":{}}",
            "{\"roots\":[],\"revoked_attestation_serials\":[\"00deadbeef\"]}",
        ] {
            let err = enroll_mesh_trusted_roots_for_project(
                tmp.path(),
                None,
                Some(zero_root_payload),
                None,
                None,
                None,
            )
            .expect_err("0-root enroll payload must fail closed");
            assert!(
                err.to_string().contains("0")
                    || err.to_string().contains("no recognized roots")
                    || err.to_string().contains("no trusted attestation roots"),
                "unexpected 0-root error for {zero_root_payload:?}: {err:#}"
            );
            assert!(
                !tmp.path().join(".selfware").exists(),
                "0-root enroll must not create .selfware/ or mesh_trusted_roots.json"
            );
        }
        let app_id_only_err = enroll_mesh_trusted_roots_for_project(
            tmp.path(),
            None,
            None,
            None,
            None,
            Some("TEAM123456.design.selfware.substrate"),
        )
        .expect_err("enroll with 0 roots and only --apple-app-id must fail closed");
        assert!(
            app_id_only_err.to_string().contains("0 roots enrolled"),
            "{app_id_only_err:#}"
        );
        assert!(!tmp.path().join(".selfware").exists());

        // 2. Enroll raw P-256 root (segregated from X.509 SPKI anchors) + explicit SPKI-SHA256
        //    enterprise MDM pin + expected Apple App ID.
        let mdm_pin = "1111111111111111111111111111111111111111111111111111111111111111";
        let enrolled = enroll_mesh_trusted_roots_for_project(
            tmp.path(),
            Some("apple_se_root_v1"),
            None,
            None,
            Some(&root_pk_hex),
            Some("TEAM123456.design.selfware.substrate"),
        )
        .unwrap();
        assert_eq!(enrolled["persisted"], json!(true));
        // Raw P-256 transcript roots MUST stay segregated from X.509 SPKI trust anchors so a
        // software P-256 root can never verify an X.509 attestation chain.
        assert_eq!(enrolled["trusted_root_count"], json!(0));
        assert_eq!(enrolled["trusted_p256_root_count"], json!(1));
        assert_eq!(
            enrolled["trusted_roots_p256_hex"]["apple_se_root_v1"],
            json!(root_pk_hex)
        );
        assert!(enrolled["trusted_roots_spki_sha256"]["apple_se_root_v1"].is_null());
        assert_eq!(
            enrolled["expected_apple_app_id"],
            json!("TEAM123456.design.selfware.substrate")
        );

        // Also enroll explicit SPKI-SHA256 X.509 anchors via CLI + JSON manifest payload.
        let enrolled_spki = enroll_mesh_trusted_roots_for_project(
            tmp.path(),
            Some("apple_x509_spki_v1"),
            None,
            Some(&expected_spki_sha),
            None,
            None,
        )
        .unwrap();
        assert_eq!(enrolled_spki["trusted_root_count"], json!(1));
        assert_eq!(
            enrolled_spki["trusted_roots_spki_sha256"]["apple_x509_spki_v1"],
            json!(expected_spki_sha)
        );

        let json_manifest = format!(
            "{{\"roots\":[{{\"label\":\"enterprise_mdm_rsa\",\"spki_sha256\":\"{mdm_pin}\"}}],\"revoked_attestation_serials\":[\"00deadbeef\"]}}"
        );
        let enrolled2 = enroll_mesh_trusted_roots_for_project(
            tmp.path(),
            None,
            Some(&json_manifest),
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(enrolled2["trusted_root_count"], json!(2));
        assert_eq!(enrolled2["trusted_p256_root_count"], json!(1));
        assert_eq!(enrolled2["revoked_serial_count"], json!(1));

        // 3. Revoke an additional serial and verify normalization + owner-only 0600 permissions on disk.
        let rev = revoke_mesh_attestation_serial_for_project(tmp.path(), "0x00CAFE01").unwrap();
        assert_eq!(rev["revoked_serial"], json!("cafe01"));
        assert_eq!(rev["revoked_serial_count"], json!(2));

        let store_file = tmp
            .path()
            .join(".selfware")
            .join(crate::evolve::server::device_mesh::MESH_TRUSTED_ROOTS_FILENAME);
        assert!(store_file.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let mode = std::fs::symlink_metadata(&store_file).unwrap().mode() & 0o777;
            assert_eq!(mode, 0o600, "mesh_trusted_roots.json must be 0600");
        }

        // 4. Verify a fresh `DeviceMeshHub::new(tmp.path(), ...)` automatically loads both roots & both revoked serials!
        let hub = crate::evolve::server::device_mesh::DeviceMeshHub::new(
            tmp.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        );
        let hub_roots = hub.list_trusted_attestation_roots_spki_sha256();
        assert_eq!(hub_roots.len(), 2);
        assert!(
            !hub_roots.contains_key("apple_se_root_v1"),
            "raw P-256 root must never be mirrored into X.509 SPKI anchors on reload"
        );
        assert_eq!(
            hub_roots.get("apple_x509_spki_v1").map(String::as_str),
            Some(expected_spki_sha.as_str())
        );
        assert_eq!(
            hub_roots.get("enterprise_mdm_rsa").map(String::as_str),
            Some(mdm_pin)
        );
        let hub_serials = hub.list_revoked_attestation_serials();
        assert!(hub_serials.contains("deadbeef"));
        assert!(hub_serials.contains("cafe01"));
        assert_eq!(
            hub.expected_apple_app_id().as_deref(),
            Some("TEAM123456.design.selfware.substrate")
        );

        // 5. Remove root & unrevoke serial persist cleanly.
        let rem = remove_mesh_trusted_root_for_project(tmp.path(), "enterprise_mdm_rsa").unwrap();
        assert_eq!(rem["removed"], json!(true));
        assert_eq!(rem["trusted_root_count"], json!(1));

        let unrev = unrevoke_mesh_attestation_serial_for_project(tmp.path(), "deadbeef").unwrap();
        assert_eq!(unrev["unrevoked"], json!(true));
        assert_eq!(unrev["revoked_serial_count"], json!(1));
    }

    #[test]
    fn m2_tampered_lan_tls_identity_fails_closed_without_emitting_unpinned_qr() {
        let _port_guard = acquire_test_port_8443_blocking();
        let tmp = tempfile::tempdir().unwrap();

        // 1. Clean workspace with `--endpoint` omitted defaults to `https://127.0.0.1:8443` (never plain http://)
        //    and always embeds a 64-hex `tls_cert_sha256_hex` (`&tls_fp=`).
        let clean_bundle = build_sovereign_mesh_pairing_bundle_for_project(tmp.path(), None, false)
            .expect("clean pairing bundle");
        assert_eq!(clean_bundle["endpoint"], json!("https://127.0.0.1:8443"));
        let tls_fp = clean_bundle["tls_cert_sha256_hex"]
            .as_str()
            .expect("tls_cert_sha256_hex must be non-null string");
        assert_eq!(tls_fp.len(), 64);
        let uri = clean_bundle["pairing_uri"].as_str().expect("pairing_uri");
        assert!(
            uri.starts_with("selfware://mesh/pair?v=1&ep=https%3A%2F%2F127.0.0.1%3A8443&pk="),
            "default pairing_uri must target https://127.0.0.1:8443, got: {uri}"
        );
        assert!(uri.contains(&format!("&tls_fp={tls_fp}")));

        let tls_file = tmp
            .path()
            .join(".selfware")
            .join(crate::evolve::server::device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME);
        assert!(tls_file.exists());
        let original_bytes = std::fs::read(&tls_file).expect("read original tls json");

        // 2a. Tamper with `cert_sha256_hex` inside `.selfware/mesh_lan_tls_identity.json` -> MUST return Err!
        let mut tampered_json: Value =
            serde_json::from_slice(&original_bytes).expect("parse original tls json");
        tampered_json["cert_sha256_hex"] = json!("0".repeat(64));
        std::fs::write(
            &tls_file,
            serde_json::to_vec_pretty(&tampered_json).expect("serialize tampered"),
        )
        .expect("write tampered tls json");

        let hub = crate::evolve::server::device_mesh::DeviceMeshHub::load_or_create(
            tmp.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        )
        .expect("load hub identity");
        assert!(
            hub.try_bootstrap_for_endpoint("https://127.0.0.1:8443")
                .is_err(),
            "try_bootstrap_for_endpoint must fail closed on tampered mesh_lan_tls_identity.json"
        );
        assert!(
            build_sovereign_mesh_pairing_bundle_with_hub(&hub, None, 1_234_567_890_000, true)
                .is_err(),
            "build_sovereign_mesh_pairing_bundle_with_hub must fail closed rather than emitting unpinned QR"
        );
        assert!(
            build_sovereign_mesh_pairing_bundle_for_project(tmp.path(), None, true).is_err(),
            "build_sovereign_mesh_pairing_bundle_for_project must fail closed on tampered mesh_lan_tls_identity.json"
        );

        // 2b. Corrupt JSON syntax in `.selfware/mesh_lan_tls_identity.json` -> MUST return Err!
        std::fs::write(&tls_file, b"{corrupt-lan-tls-json").expect("write corrupt JSON");
        assert!(
            hub.try_bootstrap_for_endpoint("https://127.0.0.1:8443")
                .is_err(),
            "corrupt JSON in mesh_lan_tls_identity.json must fail closed"
        );
        assert!(
            build_sovereign_mesh_pairing_bundle_for_project(tmp.path(), None, false).is_err(),
            "corrupt JSON in mesh_lan_tls_identity.json must fail closed in CLI builder"
        );

        // 2c. Restore valid content but weaken permissions (`0644`) on Unix -> MUST return Err!
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&tls_file, &original_bytes).expect("restore valid tls json");
            std::fs::set_permissions(&tls_file, std::fs::Permissions::from_mode(0o644))
                .expect("chmod 0644");
            assert!(
                hub.try_bootstrap_for_endpoint("https://127.0.0.1:8443")
                    .is_err(),
                "world-readable 0644 mesh_lan_tls_identity.json must fail closed"
            );
            assert!(
                build_sovereign_mesh_pairing_bundle_for_project(tmp.path(), None, false).is_err(),
                "world-readable 0644 mesh_lan_tls_identity.json must fail closed in CLI builder"
            );
        }
    }

    #[test]
    fn direct_build_sovereign_mesh_pairing_bundle_with_hub_persists_hub_and_lan_tls_identities_before_bootstrap(
    ) {
        let _port_guard = acquire_test_port_8443_blocking();
        // 1. Lazy unpersisted `DeviceMeshHub::new(tmp.path(), ...)` on a completely clean directory.
        let tmp_lazy = tempfile::tempdir().expect("tmp_lazy");
        let hub_lazy = crate::evolve::server::device_mesh::DeviceMeshHub::new(
            tmp_lazy.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        );
        assert!(
            !tmp_lazy.path().join(".selfware").exists(),
            "DeviceMeshHub::new must not create .selfware before pairing or serving"
        );

        let lazy_bundle =
            build_sovereign_mesh_pairing_bundle_with_hub(&hub_lazy, None, 1_766_000_000_000, true)
                .expect("direct build_sovereign_mesh_pairing_bundle_with_hub on lazy hub");
        let lazy_hub_file = tmp_lazy
            .path()
            .join(".selfware")
            .join("mesh_hub_identity.json");
        let lazy_tls_file = tmp_lazy
            .path()
            .join(".selfware")
            .join(crate::evolve::server::device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME);
        assert!(
            lazy_hub_file.exists(),
            "direct build_sovereign_mesh_pairing_bundle_with_hub must persist mesh_hub_identity.json"
        );
        assert!(
            lazy_tls_file.exists(),
            "direct build_sovereign_mesh_pairing_bundle_with_hub must persist mesh_lan_tls_identity.json"
        );
        let disk_tls_lazy: Value =
            serde_json::from_slice(&std::fs::read(&lazy_tls_file).unwrap()).unwrap();
        assert_eq!(
            lazy_bundle["tls_cert_sha256_hex"].as_str(),
            disk_tls_lazy["cert_sha256_hex"].as_str(),
            "returned QR tls_cert_sha256_hex must match persisted mesh_lan_tls_identity.json 1:1"
        );

        // Reloading via `DeviceMeshHub::load_or_create` adopts the exact same hub_id, Ed25519 key, and TLS cert.
        let reloaded_lazy = crate::evolve::server::device_mesh::DeviceMeshHub::load_or_create(
            tmp_lazy.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        )
        .expect("reload persisted lazy hub");
        assert_eq!(
            json!(reloaded_lazy.hub_id()),
            lazy_bundle["hub_id"],
            "reloaded hub_id must match persisted direct with_hub bundle"
        );
        assert_eq!(
            json!(reloaded_lazy.desktop_public_key_hex()),
            lazy_bundle["desktop_public_key_hex"],
            "reloaded Ed25519 key must match persisted direct with_hub bundle"
        );
        assert_eq!(
            Some(
                reloaded_lazy
                    .load_or_create_pinned_lan_tls_identity(&[])
                    .expect("reload TLS identity")
                    .cert_sha256_hex
                    .as_str()
            ),
            lazy_bundle["tls_cert_sha256_hex"].as_str()
        );

        // 2. Explicit-key `DeviceMeshHub::with_keys(tmp.path(), ...)` on a completely clean directory
        //     ALSO persists both `mesh_hub_identity.json` and `mesh_lan_tls_identity.json` (`0600`, `nlink == 1`).
        let tmp_keys = tempfile::tempdir().expect("tmp_keys");
        let hub_keys = crate::evolve::server::device_mesh::DeviceMeshHub::with_keys(
            tmp_keys.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            [0x44u8; 32],
            [0x55u8; 32],
        );
        assert!(!tmp_keys.path().join(".selfware").exists());
        let keys_bundle = build_sovereign_mesh_pairing_bundle_with_hub(
            &hub_keys,
            Some("https://192.168.1.42:8443"),
            1_766_000_000_000,
            false,
        )
        .expect("direct build_sovereign_mesh_pairing_bundle_with_hub on with_keys hub");
        let keys_hub_file = tmp_keys
            .path()
            .join(".selfware")
            .join("mesh_hub_identity.json");
        let keys_tls_file = tmp_keys
            .path()
            .join(".selfware")
            .join(crate::evolve::server::device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME);
        assert!(keys_hub_file.exists() && keys_tls_file.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            for f in [
                &lazy_hub_file,
                &lazy_tls_file,
                &keys_hub_file,
                &keys_tls_file,
            ] {
                let meta = std::fs::symlink_metadata(f).expect("stat persisted identity");
                assert_eq!(meta.mode() & 0o777, 0o600);
                assert_eq!(meta.nlink(), 1);
            }
        }
        let disk_tls_keys: Value =
            serde_json::from_slice(&std::fs::read(&keys_tls_file).unwrap()).unwrap();
        assert_eq!(
            keys_bundle["tls_cert_sha256_hex"].as_str(),
            disk_tls_keys["cert_sha256_hex"].as_str()
        );
        assert!(
            disk_tls_keys["san_ips"]
                .as_array()
                .expect("san_ips array")
                .iter()
                .any(|v| v.as_str() == Some("192.168.1.42")),
            "persisted LAN TLS identity must include endpoint SAN IP 192.168.1.42"
        );
    }

    #[test]
    fn sovereign_mesh_endpoint_accepts_loopback_http_rejects_non_loopback_http_and_pins_lan_https()
    {
        // (a) Strict loopback `http://` endpoints remain accepted.
        for loopback_http in [
            "http://127.0.0.1:7777",
            "http://[::1]:7777",
            "http://localhost:7777",
        ] {
            let clean = validate_sovereign_mesh_endpoint(Some(loopback_http))
                .unwrap_or_else(|e| panic!("loopback '{loopback_http}' must remain accepted: {e}"));
            assert_eq!(clean, loopback_http);
        }

        // (b) Non-loopback cleartext `http://` mesh hosts (RFC1918, Tailscale CGNAT, ULA, `.local`)
        //     must fail closed requiring `https://`.
        for non_loopback_http in [
            "http://192.168.1.42:8443",
            "http://10.0.0.5:8443",
            "http://100.64.0.2:8443",
            "http://[fd00::1]:8443",
            "http://mybox.local:8443",
        ] {
            let err = validate_sovereign_mesh_endpoint(Some(non_loopback_http))
                .expect_err("non-loopback cleartext http:// must fail closed");
            let msg = err.to_string();
            assert!(
                msg.contains("https://") && msg.contains("tls_fp"),
                "expected actionable https:// + tls_fp error for '{non_loopback_http}', got: {msg}"
            );
        }

        // (c) `https://192.168.1.42:8443` succeeds and embeds `&tls_fp=<64-hex>`.
        let tmp = tempfile::tempdir().unwrap();
        let bundle = build_sovereign_mesh_pairing_bundle_for_project(
            tmp.path(),
            Some("https://192.168.1.42:8443"),
            false,
        )
        .expect("LAN https://192.168.1.42:8443 bundle must succeed");
        assert_eq!(bundle["endpoint"], json!("https://192.168.1.42:8443"));
        let tls_fp = bundle["tls_cert_sha256_hex"]
            .as_str()
            .expect("tls_cert_sha256_hex");
        assert_eq!(tls_fp.len(), 64);
        assert!(tls_fp.chars().all(|c| c.is_ascii_hexdigit()));
        let uri = bundle["pairing_uri"].as_str().expect("pairing_uri");
        assert!(
            uri.contains(&format!("&tls_fp={tls_fp}")),
            "LAN HTTPS pairing_uri must embed &tls_fp={tls_fp}, got: {uri}"
        );
    }

    #[test]
    fn resolve_sovereign_mesh_pair_endpoint_fails_closed_when_default_port_occupied_by_foreign_listener(
    ) {
        static TEST_PORT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _port_guard = TEST_PORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _exec_guard = crate::test_support::ExecGuard::hold();

        let tmp = tempfile::tempdir().unwrap();
        let hub = crate::evolve::server::device_mesh::DeviceMeshHub::load_or_create(
            tmp.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        )
        .expect("load_or_create hub");

        // Bind in the non-ephemeral user range (< 32768) so parallel test threads'
        // outgoing client sockets (`49152..65535` on macOS/Windows, `32768..60999` on Linux)
        // never auto-allocate the port immediately after `drop(foreign_listener)`.
        let foreign_listener = (19443u16..29443u16)
            .find_map(|port| std::net::TcpListener::bind(("127.0.0.1", port)).ok())
            .expect("bind non-ephemeral loopback port for occupied-port test");
        let foreign_addr = foreign_listener.local_addr().expect("foreign local_addr");
        let err = resolve_sovereign_mesh_pair_endpoint_with_default_addr(&hub, None, foreign_addr)
            .expect_err("occupied unverified default mesh TLS port must fail closed");
        let msg = err.to_string();
        assert!(
            msg.contains(&foreign_addr.to_string())
                && msg.contains("self-evolve")
                && msg.contains("--endpoint"),
            "expected actionable occupied-port error message, got: {msg}"
        );

        let _ = foreign_listener.set_nonblocking(true);
        while let Ok((mut stream, _)) = foreign_listener.accept() {
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(25)));
            let _ = std::io::Read::read(&mut stream, &mut [0u8; 16]);
            drop(stream);
        }
        drop(foreign_listener);
        for _ in 0..50 {
            if let Ok(rebind_check) = std::net::TcpListener::bind(foreign_addr) {
                drop(rebind_check);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let free_resolved =
            resolve_sovereign_mesh_pair_endpoint_with_default_addr(&hub, None, foreign_addr)
                .expect("released default port must resolve cleanly");
        assert_eq!(free_resolved, format!("https://{foreign_addr}"));
    }

    #[test]
    fn sovereign_mesh_endpoint_rejects_whatwg_backslash_control_bytes_paths_and_zero_port_env() {
        for bad in [
            r"https://127.0.0.1:8443\@evil.example",
            r"http://127.0.0.1:8443\evil.example",
            r"https://evil.example\@127.0.0.1:8443",
            "https://127.0.0.1:8443\x00",
            "https://127.0.0.1:8443\r\n",
            "\thttps://127.0.0.1:8443",
            "https://127.0.0.1:8443\x7f",
            "https://127.0.0.1:8443/extra/path",
            "https://127.0.0.1:8443//",
            "https://127.0.0.1:0",
        ] {
            assert!(
                validate_sovereign_mesh_endpoint(Some(bad)).is_err(),
                "validate_sovereign_mesh_endpoint must reject {bad:?}"
            );
        }

        assert_eq!(
            validate_sovereign_mesh_endpoint(Some("https://[::1]:8443/")).unwrap(),
            "https://[::1]:8443"
        );

        let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_MESH_TLS_ADDR"]);
        std::env::set_var("SELFWARE_MESH_TLS_ADDR", "127.0.0.1:0");
        let tmp = tempfile::tempdir().unwrap();
        let err = build_sovereign_mesh_pairing_bundle_for_project(tmp.path(), None, false)
            .expect_err("SELFWARE_MESH_TLS_ADDR specifying port :0 must fail closed");
        assert!(
            err.to_string().contains("SELFWARE_MESH_TLS_ADDR") && err.to_string().contains(":0"),
            "expected explicit port :0 error, got: {err:#}"
        );
    }

    #[tokio::test]
    async fn mobile_slash_and_fleet_distinguish_unprobed_catalog_from_live_adb_and_paired_mesh_devices(
    ) {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        let tmp = tempfile::tempdir().unwrap();

        // 1. Unprobed catalog + 0 live ADB devices + 0 paired mesh devices:
        //    MUST report catalog profiles as unprobed and 0 live devices paired, NEVER "devices ready".
        let status_unprobed = mobile_slash_text_with_runner(
            "",
            Some(tmp.path()),
            &MockAdbRunner {
                mode: MockMode::Unauthorized,
            },
        )
        .await;
        assert!(
            !status_unprobed
                .to_ascii_lowercase()
                .contains("devices ready"),
            "unprobed static catalog must never claim 'devices ready':\n{status_unprobed}"
        );
        assert!(
            status_unprobed.contains("10 catalog profiles (unprobed)"),
            "expected explicit unprobed catalog count:\n{status_unprobed}"
        );
        assert!(
            status_unprobed.contains("0 live devices paired (0 live ADB probed, 0 mesh paired)"),
            "expected 0 live devices paired summary:\n{status_unprobed}"
        );
        assert!(
            !tmp.path().join(".selfware").exists(),
            "inspecting /mobile status must not create .selfware on disk"
        );

        // Sibling `/mobile fleet` and `/mobile prompt` summaries must also label unprobed catalog honestly.
        let slash_fleet = mobile_slash_text_with_runner(
            "fleet",
            Some(tmp.path()),
            &MockAdbRunner {
                mode: MockMode::Unauthorized,
            },
        )
        .await;
        assert!(!slash_fleet.to_ascii_lowercase().contains("devices ready"));
        assert!(
            slash_fleet
                .contains("10 catalog profiles (unprobed), 0 verified live, 0 live devices paired"),
            "expected honest /mobile fleet header:\n{slash_fleet}"
        );
        assert!(slash_fleet.contains("[unprobed]"));
        assert!(slash_fleet.contains("(spec)"));

        let slash_prompt = mobile_slash_text_with_runner(
            "prompt solana_seeker",
            Some(tmp.path()),
            &MockAdbRunner {
                mode: MockMode::Unauthorized,
            },
        )
        .await;
        assert!(
            slash_prompt.contains("1 catalog profiles unprobed, 0 verified live"),
            "expected honest /mobile prompt provenance header:\n{slash_prompt}"
        );

        // Sibling CLI `selfware mobile fleet` JSON and human table outputs.
        let fleet = default_mobile_fleet();
        let selected: Vec<&MobileDeviceProfile> = fleet.iter().collect();
        let fleet_json = build_mobile_fleet_json(&selected, 0);
        assert_eq!(fleet_json["device_count"], json!(10));
        assert_eq!(fleet_json["catalog_profile_count"], json!(10));
        assert_eq!(fleet_json["unprobed_catalog_count"], json!(10));
        assert_eq!(fleet_json["verified_live_count"], json!(0));
        assert_eq!(fleet_json["paired_live_device_count"], json!(0));
        assert_eq!(
            fleet_json["fleet_provenance"],
            json!("reference_catalog_unprobed")
        );

        let fleet_table = format_mobile_fleet_table(&selected, 0);
        assert!(!fleet_table.to_ascii_lowercase().contains("devices ready"));
        assert!(fleet_table.contains(
            "Mobile device catalog: 10 catalog profiles (10 unprobed, 0 verified live; 0 live devices paired)"
        ));
        assert!(fleet_table.contains("8192 (spec)"));

        // 2. Live ADB Solana Seeker probed (0 mesh paired):
        //    Catalog profiles remain "10 catalog profiles (unprobed)" while 1 live ADB device is reported separately.
        let status_live_adb = mobile_slash_text_with_runner(
            "probe",
            Some(tmp.path()),
            &MockAdbRunner {
                mode: MockMode::SolanaSeekerReady,
            },
        )
        .await;
        assert!(!status_live_adb
            .to_ascii_lowercase()
            .contains("devices ready"));
        assert!(status_live_adb.contains("10 catalog profiles (unprobed)"));
        assert!(
            status_live_adb
                .contains("1 live device probed/paired (1 live ADB probed, 0 mesh paired)"),
            "expected 1 live ADB probed device alongside 10 unprobed catalog profiles:\n{status_live_adb}"
        );

        // 3. Pair 1 genuine Ed25519 mesh device into `tmp.path()` and verify both 0-ADB and 1-ADB combinations.
        let hub_seed = [0x31u8; 32];
        let secret = *b"12345678901234567890123456789012";
        let hub = std::sync::Arc::new(
            crate::evolve::server::device_mesh::DeviceMeshHub::with_keys(
                tmp.path(),
                "http://127.0.0.1:8787/v1",
                "lfm3-1.7b-gsq-1gb",
                hub_seed,
                secret,
            ),
        );
        hub.persist_identity_if_backed_by_project_root().unwrap();
        let dev_seed = [0x42u8; 32];
        let dev_pk = crate::evolve::server::device_mesh::ed25519_public_key(&dev_seed);
        let dev_pk_hex = hex::encode(dev_pk);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let totp = crate::evolve::server::device_mesh::totp_6digit(&secret, now_ms, 30);
        let transcript = crate::evolve::server::device_mesh::build_pair_transcript(
            "seeker-paired-01",
            &dev_pk_hex,
            &totp,
            now_ms,
        );
        let hmac_hex = hex::encode(crate::evolve::server::device_mesh::hmac_sha256(
            &secret,
            transcript.as_bytes(),
        ));
        let dev_sig_hex = hex::encode(crate::evolve::server::device_mesh::ed25519_sign(
            &dev_seed,
            transcript.as_bytes(),
        ));
        let pair_payload = json!({
            "device_id": "seeker-paired-01",
            "device_name": "Solana Seeker Live",
            "platform": "android",
            "device_public_key_hex": dev_pk_hex,
            "totp_code": totp,
            "timestamp_ms": now_ms,
            "hmac_hex": hmac_hex,
            "device_signature_hex": dev_sig_hex,
        });
        let app =
            crate::evolve::server::device_mesh::standalone_router(std::sync::Arc::clone(&hub));
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/mesh/pair")
                    .header("content-type", "application/json")
                    .body(Body::from(pair_payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        drop(hub);

        assert_eq!(count_active_paired_mesh_devices(Some(tmp.path())), 1);

        let status_mesh_only = mobile_slash_text_with_runner(
            "status",
            Some(tmp.path()),
            &MockAdbRunner {
                mode: MockMode::Unauthorized,
            },
        )
        .await;
        assert!(!status_mesh_only
            .to_ascii_lowercase()
            .contains("devices ready"));
        assert!(status_mesh_only.contains("10 catalog profiles (unprobed)"));
        assert!(
            status_mesh_only
                .contains("1 live device probed/paired (0 live ADB probed, 1 mesh paired)"),
            "expected 1 persisted mesh paired device:\n{status_mesh_only}"
        );

        let status_both = mobile_slash_text_with_runner(
            "status",
            Some(tmp.path()),
            &MockAdbRunner {
                mode: MockMode::SolanaSeekerReady,
            },
        )
        .await;
        assert!(status_both.contains("10 catalog profiles (unprobed)"));
        assert!(
            status_both
                .contains("2 live devices probed/paired (1 live ADB probed, 1 mesh paired)"),
            "expected 2 live devices (1 ADB + 1 mesh) alongside 10 unprobed catalog profiles:\n{status_both}"
        );
    }
}
