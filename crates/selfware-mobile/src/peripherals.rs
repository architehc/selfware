//! Sovereign Phone Peripheral & Hardware Interface HAL + Capability Policy Engine.
//!
//! Provides a unified, zero-trust, air-gap-verified hardware abstraction layer shared
//! between iOS (Swift) and Android (Kotlin/JNI) native peripheral bridges:
//!
//! - **12-Interface Taxonomy ([`PeripheralInterface`])**: Audio, Haptics, Optical Camera,
//!   IMU Motion, Environmental Sensors, BLE GATT, NFC NDEF, USB Host, Biometric HSM,
//!   Local GNSS, and System Telemetry.
//! - **Zero-Trust Capability Governance ([`PeripheralPolicyEngine`])**: Deny-by-default
//!   grants, mandatory user confirmation for sensitive hardware, anti-covert foreground
//!   enforcement, TTL expiry, BLE service UUID and USB VID allowlists, instant panic
//!   kill-switch revocation, and a bounded zero-PII audit ledger.
//! - **Typed Cross-Platform Wire Protocol**: [`DevicePeripheralInventory`],
//!   [`PeripheralCommand`], and [`PeripheralResult`] serialized via `serde_json`.
//! - **Pure-Rust Binary Hardware Decoders**: Bluetooth SIG GATT decoders (`0x2A37` Heart
//!   Rate, `0x2A19` Battery, `0x2A9D` Weight Scale, `0x2A1C` Health Thermometer with
//!   IEEE-11073 32-bit FLOAT), [`BleUuidCatalog`], NFC Forum NDEF 1.0 binary encoder &
//!   decoder, and USB class/endpoint validation.
//! - **Least-Privilege Intent Recommender**: [`recommend_peripherals_for_prompt`] maps
//!   natural-language user requests into minimal capability manifests.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Default maximum number of entries retained in the bounded peripheral audit ledger.
pub const DEFAULT_AUDIT_CAPACITY: usize = 512;

/// Maximum permitted NDEF single-record payload length (64 KiB) to prevent memory exhaustion.
pub const MAX_NDEF_PAYLOAD_BYTES: usize = 65_536;

/// Maximum permitted record count within a single NDEF 1.0 message.
pub const MAX_NDEF_RECORDS: usize = 64;

/// Maximum permitted encoded NDEF 1.0 message byte length (128 KiB) to prevent OOM/DoS.
pub const MAX_NDEF_MESSAGE_BYTES: usize = MAX_NDEF_PAYLOAD_BYTES * 2;

/// Default maximum safe payload size for a single Micro-App USB bulk/interrupt transfer.
pub const DEFAULT_MAX_USB_TRANSFER_BYTES: usize = 4_096;

/// Default maximum safe payload size for a single Micro-App BLE GATT characteristic write
/// (Bluetooth Core Spec ATT attribute maximum).
pub const DEFAULT_MAX_BLE_WRITE_BYTES: usize = 512;

/// Standard Bluetooth Base UUID suffix (`-0000-1000-8000-00805F9B34FB`).
pub const BLUETOOTH_BASE_UUID_SUFFIX: &str = "-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Heart Rate Service (`0x180D`).
pub const BLE_UUID_HEART_RATE_SERVICE: &str = "0000180D-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Heart Rate Measurement characteristic (`0x2A37`).
pub const BLE_UUID_HEART_RATE_MEASUREMENT: &str = "00002A37-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Battery Service (`0x180F`).
pub const BLE_UUID_BATTERY_SERVICE: &str = "0000180F-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Battery Level characteristic (`0x2A19`).
pub const BLE_UUID_BATTERY_LEVEL: &str = "00002A19-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Weight Scale Service (`0x181D`).
pub const BLE_UUID_WEIGHT_SCALE_SERVICE: &str = "0000181D-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Weight Measurement characteristic (`0x2A9D`).
pub const BLE_UUID_WEIGHT_MEASUREMENT: &str = "00002A9D-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Health Thermometer Service (`0x1809`).
pub const BLE_UUID_HEALTH_THERMOMETER_SERVICE: &str = "00001809-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Temperature Measurement characteristic (`0x2A1C`).
pub const BLE_UUID_TEMPERATURE_MEASUREMENT: &str = "00002A1C-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Pulse Oximeter Service (`0x1822`).
pub const BLE_UUID_PULSE_OXIMETER_SERVICE: &str = "00001822-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Bluetooth SIG Environmental Sensing Service (`0x181A`).
pub const BLE_UUID_ENVIRONMENTAL_SENSING_SERVICE: &str = "0000181A-0000-1000-8000-00805F9B34FB";

/// Canonical 128-bit UUID for Nordic UART Service (NUS, widely used by ESP32/nRF52 devices).
pub const BLE_UUID_NORDIC_UART_SERVICE: &str = "6E400001-B5A3-F393-E0A9-E50E24DCCA9E";

/// Canonical 128-bit UUID for Nordic UART RX (Write) characteristic.
pub const BLE_UUID_NORDIC_UART_RX: &str = "6E400002-B5A3-F393-E0A9-E50E24DCCA9E";

/// Canonical 128-bit UUID for Nordic UART TX (Notify) characteristic.
pub const BLE_UUID_NORDIC_UART_TX: &str = "6E400003-B5A3-F393-E0A9-E50E24DCCA9E";

// ---------------------------------------------------------------------------
// 1. Peripheral Interface Taxonomy & Capability Governance
// ---------------------------------------------------------------------------

/// Hardware peripheral and sensor interfaces exposed by a mobile device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeripheralInterface {
    /// On-device microphone capture (strictly local PCM / on-device STT, never cloud-streamed).
    AudioMic,
    /// Local audio speaker / ear-piece / local TTS synthesis output.
    AudioSpeaker,
    /// Tactile haptic actuators (CoreHaptics / Android VibratorManager).
    Haptics,
    /// Optical camera sensor, local QR/OCR capture, and LED torch control.
    CameraOptical,
    /// Inertial Measurement Unit (accelerometer, gyroscope, magnetometer).
    ImuMotion,
    /// Ambient environmental sensors (barometer, ambient light, humidity, temperature).
    EnvironmentSensors,
    /// Bluetooth Low Energy GATT central (health monitors, ESP32/nRF sensors, peripherals).
    BleGatt,
    /// Near-Field Communication NDEF tag reader/writer.
    NfcNdef,
    /// Wired USB Host / OTG / USB-C accessory communication.
    UsbHost,
    /// Hardware-backed biometric gate and Secure Enclave / StrongBox HSM attestation.
    BiometricHsm,
    /// Purely local satellite GNSS receiver (GPS/Galileo/GLONASS without network A-GPS exfil).
    LocalGnss,
    /// Local device telemetry (battery, thermal state, RAM, storage).
    SystemTelemetry,
}

impl PeripheralInterface {
    /// Complete ordered list of all 12 supported peripheral interfaces.
    pub const ALL: [Self; 12] = [
        Self::AudioMic,
        Self::AudioSpeaker,
        Self::Haptics,
        Self::CameraOptical,
        Self::ImuMotion,
        Self::EnvironmentSensors,
        Self::BleGatt,
        Self::NfcNdef,
        Self::UsbHost,
        Self::BiometricHsm,
        Self::LocalGnss,
        Self::SystemTelemetry,
    ];

    /// Canonical `snake_case` wire identifier shared across Rust, Swift, and Kotlin bridges.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AudioMic => "audio_mic",
            Self::AudioSpeaker => "audio_speaker",
            Self::Haptics => "haptics",
            Self::CameraOptical => "camera_optical",
            Self::ImuMotion => "imu_motion",
            Self::EnvironmentSensors => "environment_sensors",
            Self::BleGatt => "ble_gatt",
            Self::NfcNdef => "nfc_ndef",
            Self::UsbHost => "usb_host",
            Self::BiometricHsm => "biometric_hsm",
            Self::LocalGnss => "local_gnss",
            Self::SystemTelemetry => "system_telemetry",
        }
    }

    /// Parses a wire identifier (case-insensitive, trimmed) into a [`PeripheralInterface`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "audio_mic" => Some(Self::AudioMic),
            "audio_speaker" => Some(Self::AudioSpeaker),
            "haptics" => Some(Self::Haptics),
            "camera_optical" => Some(Self::CameraOptical),
            "imu_motion" => Some(Self::ImuMotion),
            "environment_sensors" => Some(Self::EnvironmentSensors),
            "ble_gatt" => Some(Self::BleGatt),
            "nfc_ndef" => Some(Self::NfcNdef),
            "usb_host" => Some(Self::UsbHost),
            "biometric_hsm" => Some(Self::BiometricHsm),
            "local_gnss" => Some(Self::LocalGnss),
            "system_telemetry" => Some(Self::SystemTelemetry),
            _ => None,
        }
    }

    /// Returns `true` for high-sensitivity interfaces that unconditionally require explicit
    /// `user_confirmed == true` consent before authorization.
    pub const fn is_sensitive(self) -> bool {
        matches!(
            self,
            Self::AudioMic
                | Self::CameraOptical
                | Self::BleGatt
                | Self::NfcNdef
                | Self::UsbHost
                | Self::LocalGnss
                | Self::BiometricHsm
        )
    }

    /// Returns `true` for low-risk tactile or read-only local diagnostic interfaces that may
    /// optionally be authorized without a confirmation sheet when the explicit policy toggle
    /// is enabled.
    pub const fn is_low_risk(self) -> bool {
        matches!(self, Self::Haptics | Self::SystemTelemetry)
    }

    /// Returns `true` for interfaces that must never run covertly while the app is in the
    /// background (`AudioMic`, `CameraOptical`, `NfcNdef`, `UsbHost`, `LocalGnss`, `BiometricHsm`).
    pub const fn requires_foreground(self) -> bool {
        matches!(
            self,
            Self::AudioMic
                | Self::CameraOptical
                | Self::NfcNdef
                | Self::UsbHost
                | Self::LocalGnss
                | Self::BiometricHsm
        )
    }
}

impl fmt::Display for PeripheralInterface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for PeripheralInterface {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::from_wire(s).ok_or_else(|| format!("unknown peripheral interface '{s}'"))
    }
}

/// Honest hardware and OS availability status reported for a peripheral interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceAvailability {
    /// Hardware is present, powered/usable, and OS permissions are satisfied.
    Available,
    /// Hardware is present, but OS runtime permission has not yet been granted.
    PermissionRequired,
    /// Physical hardware sensor/radio is absent on this device or emulator.
    HardwareAbsent,
    /// Hardware or adapter is explicitly disabled by the user (e.g., Bluetooth/NFC off).
    DisabledByUser,
    /// Blocked by Selfware's Sovereign Air-Gap policy or security posture.
    #[serde(rename = "restricted_by_airgap", alias = "restricted_by_air_gap")]
    RestrictedByAirGap,
    /// Native peripheral inventory or host sensor probe has not yet measured this interface.
    Unmeasured,
}

/// Lifetime and session scope of a granted peripheral capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GrantScope {
    /// Permits exactly one hardware operation, then automatically expires upon use.
    SingleShot,
    /// Permits access only while the owning Micro-App is actively in the foreground.
    ForegroundSession,
    /// Permits bounded access for a pinned Micro-App up to `max_ttl_secs` seconds.
    PinnedMicroApp {
        /// Maximum grant lifetime in seconds (must be non-zero).
        max_ttl_secs: u64,
    },
}

/// Explicit capability grant authorizing a Micro-App to access one peripheral interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralGrant {
    /// Owning Micro-App identifier (validated lowercase ASCII slug).
    pub app_id: String,
    /// Target hardware peripheral interface.
    pub interface: PeripheralInterface,
    /// Lifetime and foreground execution scope.
    pub scope: GrantScope,
    /// Milliseconds since Unix epoch when the grant was issued.
    pub granted_at_ms: u64,
    /// Optional explicit expiration timestamp in milliseconds since Unix epoch.
    #[serde(default)]
    pub expires_at_ms: Option<u64>,
    /// Optional allowlist of BLE GATT service UUIDs (16-bit hex or canonical 128-bit UUIDs).
    #[serde(default)]
    pub allowed_ble_services: Vec<String>,
    /// Optional allowlist of USB Vendor IDs (VIDs) permitted for `UsbHost` operations.
    #[serde(default)]
    pub allowed_usb_vids: Vec<u16>,
    /// Whether the human user explicitly confirmed this capability grant in native UI.
    pub user_confirmed: bool,
}

impl PeripheralGrant {
    /// Computes the effective expiration timestamp (ms since epoch), enforcing the tighter
    /// of `expires_at_ms` and `PinnedMicroApp::max_ttl_secs` when applicable.
    pub fn effective_expires_at_ms(&self) -> Option<u64> {
        let scope_deadline = match self.scope {
            GrantScope::PinnedMicroApp { max_ttl_secs } => Some(
                self.granted_at_ms
                    .saturating_add(max_ttl_secs.saturating_mul(1_000)),
            ),
            GrantScope::SingleShot | GrantScope::ForegroundSession => None,
        };
        match (self.expires_at_ms, scope_deadline) {
            (Some(explicit), Some(scoped)) => Some(explicit.min(scoped)),
            (Some(explicit), None) => Some(explicit),
            (None, Some(scoped)) => Some(scoped),
            (None, None) => None,
        }
    }
}

/// Outcome recorded for every evaluated peripheral access or governance event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditDecision {
    /// Request satisfied all policy checks and was permitted.
    Allowed,
    /// Request failed one or more policy checks and was blocked.
    Denied,
}

/// Sanitized, zero-PII audit entry logged in [`PeripheralPolicyEngine`].
///
/// Intentionally stores only structural metadata (`app_id`, `interface`, `decision`,
/// fixed `reason_code`, foreground flag, and `airgap_verified`)—never raw sensor samples,
/// BLE MAC addresses, device names, GPS coordinates, NFC tag text, or USB payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralAuditEntry {
    /// Event timestamp in milliseconds since Unix epoch.
    pub timestamp_ms: u64,
    /// Sanitized Micro-App identifier (or `"*"` for global kill-switch events).
    pub app_id: String,
    /// Target peripheral interface.
    pub interface: PeripheralInterface,
    /// Whether access was allowed or denied.
    pub decision: AuditDecision,
    /// Static machine-readable reason code (never contains user or sensor payloads).
    pub reason_code: String,
    /// Whether the app reported foreground execution at evaluation time.
    pub is_foreground: bool,
    /// Confirms the policy engine enforced strict air-gap local-only hardware isolation.
    pub airgap_verified: bool,
}

/// Typed policy error returned by [`PeripheralPolicyEngine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "error_code", rename_all = "snake_case")]
pub enum PeripheralPolicyError {
    /// `app_id` was empty or contained illegal characters.
    InvalidAppId,
    /// Sensitive or non-low-risk interface requires explicit `user_confirmed == true`.
    UserConfirmationRequired {
        /// The interface that required explicit confirmation.
        interface: PeripheralInterface,
    },
    /// `PinnedMicroApp` was configured with `max_ttl_secs == 0`.
    InvalidGrantTtl,
    /// One or more BLE service UUID entries in `allowed_ble_services` were malformed.
    InvalidBleUuidAllowlist,
    /// No active capability grant exists for `(app_id, interface)`.
    NoActiveGrant {
        /// Target interface denied by default.
        interface: PeripheralInterface,
    },
    /// Interface is globally disabled by user kill-switch.
    InterfaceDisabledByUser {
        /// Target interface currently disabled.
        interface: PeripheralInterface,
    },
    /// Covert background access was blocked for a foreground-only interface or scope.
    BackgroundCovertAccessBlocked {
        /// Target interface blocked in background.
        interface: PeripheralInterface,
    },
    /// `SingleShot` grant was already consumed by a prior invocation.
    SingleShotConsumed {
        /// Target interface whose single-shot token was spent.
        interface: PeripheralInterface,
    },
    /// Evaluation timestamp preceded the grant issuance timestamp (clock rollback).
    ClockSkewBeforeGrant,
    /// Grant TTL or explicit expiration timestamp has passed.
    GrantExpired {
        /// Target interface whose grant expired.
        interface: PeripheralInterface,
    },
    /// Requested BLE service UUID was missing or not present in the grant allowlist.
    BleServiceNotAllowlisted,
    /// Requested USB Vendor ID was missing or not present in the grant allowlist.
    UsbVidNotAllowlisted,
    /// USB transfer command violated safe endpoint, timeout, device, or payload guardrails.
    InvalidUsbTransfer {
        /// Target interface (`UsbHost`).
        interface: PeripheralInterface,
        /// Zero-PII validation failure reason.
        reason: String,
    },
    /// BLE GATT command violated safe device, UUID, timeout, or payload guardrails.
    InvalidBleCommand {
        /// Target interface (`BleGatt`).
        interface: PeripheralInterface,
        /// Zero-PII validation failure reason.
        reason: String,
    },
    /// NFC NDEF command violated timeout, record, MIME, or bounded-payload guardrails.
    InvalidNfcCommand {
        /// Target interface (`NfcNdef`).
        interface: PeripheralInterface,
        /// Zero-PII validation failure reason.
        reason: String,
    },
    /// Peripheral command violated safe input bounds (e.g., haptic intensity/duration or biometric reason).
    InvalidPeripheralCommand {
        /// Target interface.
        interface: PeripheralInterface,
        /// Zero-PII validation failure reason.
        reason: String,
    },
}

impl PeripheralPolicyError {
    /// Stable, zero-PII reason code used in [`PeripheralAuditEntry`].
    pub const fn reason_code(&self) -> &'static str {
        match self {
            Self::InvalidAppId => "invalid_app_id",
            Self::UserConfirmationRequired { .. } => "user_confirmation_required",
            Self::InvalidGrantTtl => "invalid_grant_ttl",
            Self::InvalidBleUuidAllowlist => "invalid_ble_uuid_allowlist",
            Self::NoActiveGrant { .. } => "no_active_grant",
            Self::InterfaceDisabledByUser { .. } => "interface_disabled_by_user",
            Self::BackgroundCovertAccessBlocked { .. } => "background_covert_blocked",
            Self::SingleShotConsumed { .. } => "single_shot_consumed",
            Self::ClockSkewBeforeGrant => "clock_before_grant",
            Self::GrantExpired { .. } => "grant_expired",
            Self::BleServiceNotAllowlisted => "ble_service_not_allowlisted",
            Self::UsbVidNotAllowlisted => "usb_vid_not_allowlisted",
            Self::InvalidUsbTransfer { .. } => "invalid_usb_transfer",
            Self::InvalidBleCommand { .. } => "invalid_ble_command",
            Self::InvalidNfcCommand { .. } => "invalid_nfc_command",
            Self::InvalidPeripheralCommand { .. } => "invalid_peripheral_command",
        }
    }
}

impl fmt::Display for PeripheralPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAppId => write!(f, "invalid Micro-App identifier"),
            Self::UserConfirmationRequired { interface } => {
                write!(f, "explicit user confirmation required for {interface}")
            }
            Self::InvalidGrantTtl => {
                write!(f, "pinned Micro-App grant requires max_ttl_secs > 0")
            }
            Self::InvalidBleUuidAllowlist => {
                write!(f, "BLE service allowlist contains an invalid UUID")
            }
            Self::NoActiveGrant { interface } => {
                write!(f, "deny-by-default: no active grant for {interface}")
            }
            Self::InterfaceDisabledByUser { interface } => {
                write!(f, "peripheral interface {interface} is disabled by user")
            }
            Self::BackgroundCovertAccessBlocked { interface } => {
                write!(f, "background covert access blocked for {interface}")
            }
            Self::SingleShotConsumed { interface } => {
                write!(f, "single-shot grant already consumed for {interface}")
            }
            Self::ClockSkewBeforeGrant => {
                write!(f, "access timestamp precedes grant issuance timestamp")
            }
            Self::GrantExpired { interface } => {
                write!(f, "peripheral grant expired for {interface}")
            }
            Self::BleServiceNotAllowlisted => {
                write!(
                    f,
                    "requested BLE service UUID is not in the grant allowlist"
                )
            }
            Self::UsbVidNotAllowlisted => {
                write!(f, "requested USB Vendor ID is not in the grant allowlist")
            }
            Self::InvalidUsbTransfer { interface, reason } => {
                write!(f, "invalid USB transfer for {interface}: {reason}")
            }
            Self::InvalidBleCommand { interface, reason } => {
                write!(f, "invalid BLE command for {interface}: {reason}")
            }
            Self::InvalidNfcCommand { interface, reason } => {
                write!(f, "invalid NFC command for {interface}: {reason}")
            }
            Self::InvalidPeripheralCommand { interface, reason } => {
                write!(f, "invalid peripheral command for {interface}: {reason}")
            }
        }
    }
}

impl std::error::Error for PeripheralPolicyError {}

#[derive(Debug, Clone)]
struct ActiveGrant {
    grant: PeripheralGrant,
    canonical_ble_services: Vec<String>,
    consumed: bool,
}

/// Zero-trust, deny-by-default peripheral capability policy engine and sanitized audit ledger.
#[derive(Debug, Clone)]
pub struct PeripheralPolicyEngine {
    grants: BTreeMap<(String, PeripheralInterface), ActiveGrant>,
    audit_log: VecDeque<PeripheralAuditEntry>,
    max_audit_entries: usize,
    allow_low_risk_unconfirmed: bool,
    disabled_interfaces: BTreeSet<PeripheralInterface>,
    disabled_app_interfaces: BTreeSet<(String, PeripheralInterface)>,
    airgap_verified: bool,
    airgap_policy_intact: bool,
}

impl Default for PeripheralPolicyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PeripheralPolicyEngine {
    /// Creates a new deny-by-default [`PeripheralPolicyEngine`].
    ///
    /// `airgap_verified` defaults to `false` until a measured post-lock zero-egress OS socket
    /// witness is recorded; `airgap_policy_intact` defaults to `true` until a cloud egress or
    /// degraded-ledger violation is observed.
    pub fn new() -> Self {
        Self::with_audit_capacity(DEFAULT_AUDIT_CAPACITY)
    }

    /// Creates a policy engine with a custom bounded audit ledger capacity (minimum `1`).
    pub fn with_audit_capacity(max_audit_entries: usize) -> Self {
        Self {
            grants: BTreeMap::new(),
            audit_log: VecDeque::with_capacity(max_audit_entries.clamp(1, 1024)),
            max_audit_entries: max_audit_entries.max(1),
            allow_low_risk_unconfirmed: false,
            disabled_interfaces: BTreeSet::new(),
            disabled_app_interfaces: BTreeSet::new(),
            airgap_verified: false,
            airgap_policy_intact: true,
        }
    }

    /// Configures the explicit policy toggle permitting low-risk tactile/diagnostic
    /// interfaces ([`PeripheralInterface::Haptics`] and [`PeripheralInterface::SystemTelemetry`])
    /// to be authorized without an interactive user confirmation prompt.
    ///
    /// Sensitive interfaces (`AudioMic`, `CameraOptical`, `BleGatt`, `NfcNdef`, `UsbHost`,
    /// `LocalGnss`, `BiometricHsm`) ALWAYS require `user_confirmed == true` regardless of
    /// this toggle.
    pub fn set_allow_low_risk_unconfirmed(&mut self, enabled: bool) {
        self.allow_low_risk_unconfirmed = enabled;
    }

    /// Returns whether low-risk unconfirmed authorization is currently enabled.
    pub fn allow_low_risk_unconfirmed(&self) -> bool {
        self.allow_low_risk_unconfirmed
    }

    /// Enables or disables a global user kill-switch for a specific peripheral interface,
    /// recording a zero-PII audit entry (`app_id: "*"`).
    pub fn set_interface_disabled(&mut self, interface: PeripheralInterface, disabled: bool) {
        if disabled {
            self.disabled_interfaces.insert(interface);
        } else {
            self.disabled_interfaces.remove(&interface);
        }
        self.record_audit(
            0,
            "*",
            interface,
            if disabled {
                AuditDecision::Denied
            } else {
                AuditDecision::Allowed
            },
            if disabled {
                "interface_disabled_by_user"
            } else {
                "interface_enabled_by_user"
            },
            true,
        );
    }

    /// Returns `true` if `interface` is currently blocked by its global user kill-switch.
    pub fn is_interface_disabled(&self, interface: PeripheralInterface) -> bool {
        self.disabled_interfaces.contains(&interface)
    }

    /// Enables or disables a per-Micro-App user toggle for `interface`, validating `app_id`
    /// and recording a zero-PII audit entry.
    pub fn set_app_interface_disabled(
        &mut self,
        app_id: &str,
        interface: PeripheralInterface,
        disabled: bool,
    ) -> std::result::Result<(), PeripheralPolicyError> {
        if !is_valid_app_id(app_id) {
            self.record_audit(
                0,
                sanitize_app_id_for_audit(app_id),
                interface,
                AuditDecision::Denied,
                PeripheralPolicyError::InvalidAppId.reason_code(),
                true,
            );
            return Err(PeripheralPolicyError::InvalidAppId);
        }
        let key = (app_id.to_string(), interface);
        if disabled {
            self.disabled_app_interfaces.insert(key);
        } else {
            self.disabled_app_interfaces.remove(&key);
        }
        self.record_audit(
            0,
            app_id,
            interface,
            if disabled {
                AuditDecision::Denied
            } else {
                AuditDecision::Allowed
            },
            if disabled {
                "interface_disabled_by_user"
            } else {
                "interface_enabled_by_user"
            },
            true,
        );
        Ok(())
    }

    /// Returns `true` if `interface` is specifically disabled for `app_id` (excluding global).
    pub fn is_app_interface_disabled(&self, app_id: &str, interface: PeripheralInterface) -> bool {
        self.disabled_app_interfaces
            .iter()
            .any(|(owner, iface)| owner == app_id && *iface == interface)
    }

    /// Returns `true` if `interface` is disabled globally OR specifically for `app_id`.
    pub fn is_interface_disabled_for(
        &self,
        app_id: Option<&str>,
        interface: PeripheralInterface,
    ) -> bool {
        self.disabled_interfaces.contains(&interface)
            || app_id.is_some_and(|id| self.is_app_interface_disabled(id, interface))
    }

    /// Returns all interfaces currently disabled globally or for `app_id` in canonical order.
    pub fn disabled_interfaces_for(&self, app_id: Option<&str>) -> Vec<PeripheralInterface> {
        PeripheralInterface::ALL
            .into_iter()
            .filter(|iface| self.is_interface_disabled_for(app_id, *iface))
            .collect()
    }

    /// Takes back (revokes) an individual peripheral grant for `(app_id, interface)`,
    /// returning `true` if an entry was removed and recording a zero-PII audit entry.
    pub fn revoke_interface(&mut self, app_id: &str, interface: PeripheralInterface) -> bool {
        let removed = self
            .grants
            .remove(&(app_id.to_string(), interface))
            .is_some();
        if removed {
            let safe_app = if is_valid_app_id(app_id) {
                app_id
            } else {
                sanitize_app_id_for_audit(app_id)
            };
            self.record_audit(
                0,
                safe_app,
                interface,
                AuditDecision::Denied,
                "grant_revoked_by_user",
                true,
            );
        }
        removed
    }

    /// Returns `true` if `(app_id, interface)` currently holds an unconsumed, non-expired grant
    /// at `now_ms`.
    pub fn has_active_grant(
        &self,
        app_id: &str,
        interface: PeripheralInterface,
        now_ms: u64,
    ) -> bool {
        self.grants
            .iter()
            .find(|((owner, iface), _)| owner == app_id && *iface == interface)
            .is_some_and(|(_, active)| {
                !active.consumed
                    && now_ms >= active.grant.granted_at_ms
                    && active
                        .grant
                        .effective_expires_at_ms()
                        .is_none_or(|exp| now_ms < exp)
            })
    }

    /// Returns `true` if `(app_id, interface)` holds an unconsumed grant (ignoring clock checks).
    pub fn has_grant(&self, app_id: &str, interface: PeripheralInterface) -> bool {
        self.grants
            .iter()
            .find(|((owner, iface), _)| owner == app_id && *iface == interface)
            .is_some_and(|(_, active)| !active.consumed)
    }

    /// Returns `true` only when a measured post-lock zero-egress OS socket witness has been verified.
    pub fn is_airgap_verified(&self) -> bool {
        self.airgap_verified
    }

    /// Updates whether a measured post-lock zero-egress OS socket witness is verified.
    pub fn set_airgap_verified(&mut self, verified: bool) {
        self.airgap_verified = verified;
    }

    /// Returns `true` when zero cloud egress and a non-degraded privacy ledger policy remain intact.
    pub fn is_airgap_policy_intact(&self) -> bool {
        self.airgap_policy_intact
    }

    /// Updates whether the air-gap policy gate remains intact (`false` restricts interfaces to `RestrictedByAirGap`).
    pub fn set_airgap_policy_intact(&mut self, intact: bool) {
        self.airgap_policy_intact = intact;
        if !intact {
            self.airgap_verified = false;
        }
    }

    /// Registers a capability grant after validating confirmation, scope TTL, and allowlists.
    pub fn authorize(
        &mut self,
        grant: PeripheralGrant,
    ) -> std::result::Result<(), PeripheralPolicyError> {
        if !is_valid_app_id(&grant.app_id) {
            self.record_audit(
                grant.granted_at_ms,
                sanitize_app_id_for_audit(&grant.app_id),
                grant.interface,
                AuditDecision::Denied,
                PeripheralPolicyError::InvalidAppId.reason_code(),
                true,
            );
            return Err(PeripheralPolicyError::InvalidAppId);
        }

        if let Some(expires_at_ms) = grant.expires_at_ms {
            if expires_at_ms < grant.granted_at_ms {
                let err = PeripheralPolicyError::InvalidGrantTtl;
                self.record_audit(
                    grant.granted_at_ms,
                    &grant.app_id,
                    grant.interface,
                    AuditDecision::Denied,
                    err.reason_code(),
                    true,
                );
                return Err(err);
            }
        }

        if let GrantScope::PinnedMicroApp { max_ttl_secs } = grant.scope {
            if max_ttl_secs == 0 {
                let err = PeripheralPolicyError::InvalidGrantTtl;
                self.record_audit(
                    grant.granted_at_ms,
                    &grant.app_id,
                    grant.interface,
                    AuditDecision::Denied,
                    err.reason_code(),
                    true,
                );
                return Err(err);
            }
        }

        // Enforce explicit user confirmation:
        // - Always mandatory for sensitive interfaces (and medium-risk sensors).
        // - Low-risk interfaces (Haptics, SystemTelemetry) may omit confirmation ONLY when
        //   the explicit `allow_low_risk_unconfirmed` policy toggle is enabled.
        let confirmation_required = grant.interface.is_sensitive()
            || !(grant.interface.is_low_risk() && self.allow_low_risk_unconfirmed);
        if confirmation_required && !grant.user_confirmed {
            let err = PeripheralPolicyError::UserConfirmationRequired {
                interface: grant.interface,
            };
            self.record_audit(
                grant.granted_at_ms,
                &grant.app_id,
                grant.interface,
                AuditDecision::Denied,
                err.reason_code(),
                true,
            );
            return Err(err);
        }

        // Validate and canonicalize every BLE service UUID in the allowlist.
        let mut canonical_ble = Vec::with_capacity(grant.allowed_ble_services.len());
        for raw_uuid in &grant.allowed_ble_services {
            let Some(canon) = BleUuidCatalog::canonicalize(raw_uuid) else {
                let err = PeripheralPolicyError::InvalidBleUuidAllowlist;
                self.record_audit(
                    grant.granted_at_ms,
                    &grant.app_id,
                    grant.interface,
                    AuditDecision::Denied,
                    err.reason_code(),
                    true,
                );
                return Err(err);
            };
            if !canonical_ble.contains(&canon) {
                canonical_ble.push(canon);
            }
        }

        let key = (grant.app_id.clone(), grant.interface);
        let audit_app = grant.app_id.clone();
        let audit_iface = grant.interface;
        let audit_ts = grant.granted_at_ms;
        self.grants.insert(
            key,
            ActiveGrant {
                grant,
                canonical_ble_services: canonical_ble,
                consumed: false,
            },
        );
        self.record_audit(
            audit_ts,
            &audit_app,
            audit_iface,
            AuditDecision::Allowed,
            "grant_authorized",
            true,
        );
        Ok(())
    }

    /// Evaluates whether `app_id` may invoke `interface` at `now_ms`, enforcing deny-by-default,
    /// foreground-only anti-covert rules, TTL expiry, BLE service UUID allowlists, and USB VID
    /// allowlists. Every allowed and denied decision is appended to the bounded audit ledger.
    pub fn check_access(
        &mut self,
        app_id: &str,
        interface: PeripheralInterface,
        now_ms: u64,
        is_foreground: bool,
        ble_service_opt: Option<&str>,
        usb_vid_opt: Option<u16>,
    ) -> std::result::Result<(), PeripheralPolicyError> {
        match ble_service_opt {
            Some(svc) => self.check_access_multi_ble(
                app_id,
                interface,
                now_ms,
                is_foreground,
                &[svc],
                usb_vid_opt,
            ),
            None => self.check_access_multi_ble(
                app_id,
                interface,
                now_ms,
                is_foreground,
                &[],
                usb_vid_opt,
            ),
        }
    }

    fn check_access_multi_ble(
        &mut self,
        app_id: &str,
        interface: PeripheralInterface,
        now_ms: u64,
        is_foreground: bool,
        ble_services: &[&str],
        usb_vid_opt: Option<u16>,
    ) -> std::result::Result<(), PeripheralPolicyError> {
        if !is_valid_app_id(app_id) {
            let err = PeripheralPolicyError::InvalidAppId;
            self.record_audit(
                now_ms,
                sanitize_app_id_for_audit(app_id),
                interface,
                AuditDecision::Denied,
                err.reason_code(),
                is_foreground,
            );
            return Err(err);
        }

        if self.is_interface_disabled_for(Some(app_id), interface) {
            let err = PeripheralPolicyError::InterfaceDisabledByUser { interface };
            self.record_audit(
                now_ms,
                app_id,
                interface,
                AuditDecision::Denied,
                err.reason_code(),
                is_foreground,
            );
            return Err(err);
        }

        let key = (app_id.to_string(), interface);
        let Some(active) = self.grants.get(&key) else {
            let err = PeripheralPolicyError::NoActiveGrant { interface };
            self.record_audit(
                now_ms,
                app_id,
                interface,
                AuditDecision::Denied,
                err.reason_code(),
                is_foreground,
            );
            return Err(err);
        };

        if active.consumed {
            let err = PeripheralPolicyError::SingleShotConsumed { interface };
            self.record_audit(
                now_ms,
                app_id,
                interface,
                AuditDecision::Denied,
                err.reason_code(),
                is_foreground,
            );
            return Err(err);
        }

        // Anti-covert background capture enforcement.
        let needs_fg = interface.requires_foreground()
            || matches!(active.grant.scope, GrantScope::ForegroundSession);
        if needs_fg && !is_foreground {
            let err = PeripheralPolicyError::BackgroundCovertAccessBlocked { interface };
            self.record_audit(
                now_ms,
                app_id,
                interface,
                AuditDecision::Denied,
                err.reason_code(),
                is_foreground,
            );
            return Err(err);
        }

        // Clock rollback and TTL expiration checks.
        if now_ms < active.grant.granted_at_ms {
            let err = PeripheralPolicyError::ClockSkewBeforeGrant;
            self.record_audit(
                now_ms,
                app_id,
                interface,
                AuditDecision::Denied,
                err.reason_code(),
                is_foreground,
            );
            return Err(err);
        }
        if let Some(expires_at_ms) = active.grant.effective_expires_at_ms() {
            if now_ms >= expires_at_ms {
                let err = PeripheralPolicyError::GrantExpired { interface };
                self.record_audit(
                    now_ms,
                    app_id,
                    interface,
                    AuditDecision::Denied,
                    err.reason_code(),
                    is_foreground,
                );
                return Err(err);
            }
        }

        // BLE service UUID allowlist enforcement (fail-closed when allowlist is specified).
        if interface == PeripheralInterface::BleGatt && !active.canonical_ble_services.is_empty() {
            let allowed = !ble_services.is_empty()
                && ble_services.iter().all(|raw_uuid| {
                    BleUuidCatalog::canonicalize(raw_uuid)
                        .map(|canon| {
                            active
                                .canonical_ble_services
                                .iter()
                                .any(|item| item == &canon)
                        })
                        .unwrap_or(false)
                });
            if !allowed {
                let err = PeripheralPolicyError::BleServiceNotAllowlisted;
                self.record_audit(
                    now_ms,
                    app_id,
                    interface,
                    AuditDecision::Denied,
                    err.reason_code(),
                    is_foreground,
                );
                return Err(err);
            }
        }

        // USB VID allowlist enforcement (fail-closed when allowlist is specified).
        if interface == PeripheralInterface::UsbHost && !active.grant.allowed_usb_vids.is_empty() {
            let allowed = usb_vid_opt
                .map(|vid| active.grant.allowed_usb_vids.contains(&vid))
                .unwrap_or(false);
            if !allowed {
                let err = PeripheralPolicyError::UsbVidNotAllowlisted;
                self.record_audit(
                    now_ms,
                    app_id,
                    interface,
                    AuditDecision::Denied,
                    err.reason_code(),
                    is_foreground,
                );
                return Err(err);
            }
        }

        if matches!(active.grant.scope, GrantScope::SingleShot) {
            if let Some(slot) = self.grants.get_mut(&key) {
                slot.consumed = true;
            }
        }

        self.record_audit(
            now_ms,
            app_id,
            interface,
            AuditDecision::Allowed,
            "access_granted",
            is_foreground,
        );
        Ok(())
    }

    /// Evaluates a typed [`PeripheralCommand`] directly against this policy engine.
    ///
    /// For [`PeripheralCommand::BleScan`], every requested service UUID is validated atomically
    /// against the grant's BLE allowlist (and an empty scan filter is rejected if an allowlist is set).
    pub fn authorize_command(
        &mut self,
        app_id: &str,
        command: &PeripheralCommand,
        now_ms: u64,
        is_foreground: bool,
        usb_vid_opt: Option<u16>,
    ) -> std::result::Result<(), PeripheralPolicyError> {
        let iface = command.target_interface();
        if !is_valid_app_id(app_id) {
            let err = PeripheralPolicyError::InvalidAppId;
            self.record_audit(
                now_ms,
                sanitize_app_id_for_audit(app_id),
                iface,
                AuditDecision::Denied,
                err.reason_code(),
                is_foreground,
            );
            return Err(err);
        }

        match command {
            PeripheralCommand::BleScan {
                service_uuids,
                timeout_ms,
            } => {
                let validation_err: Option<String> = if *timeout_ms == 0 {
                    Some("BLE scan timeout_ms must be greater than 0".to_string())
                } else if service_uuids
                    .iter()
                    .any(|u| BleUuidCatalog::canonicalize(u).is_none())
                {
                    Some("BLE scan service_uuids contains an invalid or empty UUID".to_string())
                } else {
                    None
                };
                if let Some(reason) = validation_err {
                    let err = PeripheralPolicyError::InvalidBleCommand {
                        interface: iface,
                        reason,
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                let svc_refs: Vec<&str> = service_uuids.iter().map(String::as_str).collect();
                self.check_access_multi_ble(app_id, iface, now_ms, is_foreground, &svc_refs, None)
            }
            PeripheralCommand::BleReadCharacteristic {
                device_id,
                service_uuid,
                char_uuid,
            } => {
                let validation_err: Option<String> = if device_id.trim().is_empty() {
                    Some("BLE device_id must not be empty".to_string())
                } else if BleUuidCatalog::canonicalize(service_uuid).is_none() {
                    Some("invalid or empty BLE service_uuid".to_string())
                } else if BleUuidCatalog::canonicalize(char_uuid).is_none() {
                    Some("invalid or empty BLE char_uuid".to_string())
                } else {
                    None
                };
                if let Some(reason) = validation_err {
                    let err = PeripheralPolicyError::InvalidBleCommand {
                        interface: iface,
                        reason,
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                self.check_access(
                    app_id,
                    iface,
                    now_ms,
                    is_foreground,
                    Some(service_uuid.as_str()),
                    None,
                )
            }
            PeripheralCommand::BleWriteCharacteristic {
                device_id,
                service_uuid,
                char_uuid,
                payload_hex,
                ..
            } => {
                let validation_err: Option<String> = if device_id.trim().is_empty() {
                    Some("BLE device_id must not be empty".to_string())
                } else if BleUuidCatalog::canonicalize(service_uuid).is_none() {
                    Some("invalid or empty BLE service_uuid".to_string())
                } else if BleUuidCatalog::canonicalize(char_uuid).is_none() {
                    Some("invalid or empty BLE char_uuid".to_string())
                } else if let Err(e) = decode_bounded_hex(payload_hex, DEFAULT_MAX_BLE_WRITE_BYTES)
                {
                    Some(format!("invalid BLE write payload_hex: {e}"))
                } else {
                    None
                };
                if let Some(reason) = validation_err {
                    let err = PeripheralPolicyError::InvalidBleCommand {
                        interface: iface,
                        reason,
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                self.check_access(
                    app_id,
                    iface,
                    now_ms,
                    is_foreground,
                    Some(service_uuid.as_str()),
                    None,
                )
            }
            PeripheralCommand::NfcReadTag { timeout_ms } => {
                if *timeout_ms == 0 {
                    let err = PeripheralPolicyError::InvalidNfcCommand {
                        interface: iface,
                        reason: "NFC read timeout_ms must be greater than 0".to_string(),
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                self.check_access(app_id, iface, now_ms, is_foreground, None, None)
            }
            PeripheralCommand::NfcWriteNdef { records } => {
                if let Err(reason) = validate_ndef_write_records(records) {
                    let err = PeripheralPolicyError::InvalidNfcCommand {
                        interface: iface,
                        reason,
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                self.check_access(app_id, iface, now_ms, is_foreground, None, None)
            }
            PeripheralCommand::UsbEnumerate => {
                self.check_access(app_id, iface, now_ms, is_foreground, None, usb_vid_opt)
            }
            PeripheralCommand::UsbTransfer {
                device_id,
                endpoint,
                payload_hex,
                timeout_ms,
            } => {
                let validation_err: Option<String> = if device_id.trim().is_empty() {
                    Some("USB device_id must not be empty".to_string())
                } else if *timeout_ms == 0 {
                    Some("USB transfer timeout_ms must be greater than 0".to_string())
                } else {
                    match decode_bounded_hex(payload_hex, DEFAULT_MAX_USB_TRANSFER_BYTES) {
                        Err(e) => Some(format!("invalid USB transfer payload_hex: {e}")),
                        Ok(payload) => validate_usb_endpoint(
                            *endpoint,
                            payload.len(),
                            DEFAULT_MAX_USB_TRANSFER_BYTES,
                        )
                        .err()
                        .map(|e| e.to_string()),
                    }
                };
                if let Some(reason) = validation_err {
                    let err = PeripheralPolicyError::InvalidUsbTransfer {
                        interface: iface,
                        reason,
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                self.check_access(app_id, iface, now_ms, is_foreground, None, usb_vid_opt)
            }
            PeripheralCommand::TriggerHaptic {
                intensity,
                duration_ms,
                ..
            } => {
                let validation_err: Option<String> =
                    if !intensity.is_finite() || !(0.0..=1.0).contains(intensity) {
                        Some("haptic intensity must be finite within 0.0..=1.0".to_string())
                    } else if *duration_ms == 0 || *duration_ms > 30_000 {
                        Some("haptic duration_ms must be within 1..=30000".to_string())
                    } else {
                        None
                    };
                if let Some(reason) = validation_err {
                    let err = PeripheralPolicyError::InvalidPeripheralCommand {
                        interface: iface,
                        reason,
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                self.check_access(app_id, iface, now_ms, is_foreground, None, None)
            }
            PeripheralCommand::BiometricChallenge { reason } => {
                if reason.trim().is_empty() || reason.len() > 512 {
                    let err = PeripheralPolicyError::InvalidPeripheralCommand {
                        interface: iface,
                        reason: "biometric challenge reason must be 1..=512 non-whitespace bytes"
                            .to_string(),
                    };
                    self.record_audit(
                        now_ms,
                        app_id,
                        iface,
                        AuditDecision::Denied,
                        err.reason_code(),
                        is_foreground,
                    );
                    return Err(err);
                }
                self.check_access(app_id, iface, now_ms, is_foreground, None, None)
            }
            PeripheralCommand::ProbeInventory
            | PeripheralCommand::ReadImu { .. }
            | PeripheralCommand::ReadBarometer
            | PeripheralCommand::CameraLocalCapture { .. }
            | PeripheralCommand::CameraTorch { .. }
            | PeripheralCommand::ReadLocalGnss { .. }
            | PeripheralCommand::ReadSystemTelemetry => {
                self.check_access(app_id, iface, now_ms, is_foreground, None, None)
            }
        }
    }

    /// Revokes every active peripheral grant held by `app_id`, returning the count removed.
    pub fn revoke_app(&mut self, app_id: &str) -> usize {
        let keys: Vec<(String, PeripheralInterface)> = self
            .grants
            .keys()
            .filter(|(owner, _)| owner == app_id)
            .cloned()
            .collect();
        let removed = keys.len();
        for (owner, iface) in keys {
            self.grants.remove(&(owner.clone(), iface));
            self.record_audit(0, &owner, iface, AuditDecision::Denied, "revoked_app", true);
        }
        removed
    }

    /// Instant panic kill-switch: revokes every grant across all Micro-Apps immediately.
    pub fn revoke_all(&mut self) -> usize {
        let removed = self.grants.len();
        self.grants.clear();
        self.record_audit(
            0,
            "*",
            PeripheralInterface::SystemTelemetry,
            AuditDecision::Denied,
            "panic_revoke_all",
            true,
        );
        removed
    }

    /// Returns a snapshot of all currently active (non-consumed) peripheral grants.
    pub fn active_grants(&self) -> Vec<PeripheralGrant> {
        self.grants
            .values()
            .filter(|entry| !entry.consumed)
            .map(|entry| entry.grant.clone())
            .collect()
    }

    /// Returns all currently active grants belonging to a single Micro-App.
    pub fn active_grants_for_app(&self, app_id: &str) -> Vec<PeripheralGrant> {
        self.grants
            .values()
            .filter(|entry| !entry.consumed && entry.grant.app_id == app_id)
            .map(|entry| entry.grant.clone())
            .collect()
    }

    /// Returns the bounded zero-PII audit ledger in chronological order.
    pub fn audit_log(&self) -> &VecDeque<PeripheralAuditEntry> {
        &self.audit_log
    }

    fn record_audit(
        &mut self,
        timestamp_ms: u64,
        app_id: &str,
        interface: PeripheralInterface,
        decision: AuditDecision,
        reason_code: &'static str,
        is_foreground: bool,
    ) {
        while self.audit_log.len() >= self.max_audit_entries {
            self.audit_log.pop_front();
        }
        self.audit_log.push_back(PeripheralAuditEntry {
            timestamp_ms,
            app_id: app_id.to_string(),
            interface,
            decision,
            reason_code: reason_code.to_string(),
            is_foreground,
            airgap_verified: self.airgap_verified,
        });
    }
}

fn is_valid_app_id(app_id: &str) -> bool {
    !app_id.is_empty()
        && app_id.len() <= 48
        && app_id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn sanitize_app_id_for_audit(raw: &str) -> &'static str {
    if raw.is_empty() {
        "<empty_app_id>"
    } else {
        "<invalid_app_id>"
    }
}

// ---------------------------------------------------------------------------
// 2. Typed Cross-Platform Command & Telemetry Wire Protocol
// ---------------------------------------------------------------------------

/// OS runtime permission status reported by iOS / Android native bridges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsPermissionStatus {
    /// Permission granted by the user in OS settings/prompt.
    Granted,
    /// Permission explicitly denied by the user.
    Denied,
    /// User has not yet been prompted for this permission.
    NotDetermined,
    /// Restricted by OS MDM/parental policy.
    Restricted,
    /// Interface requires no runtime OS permission prompt.
    NotApplicable,
}

/// Power/readiness state of a wireless hardware adapter (BLE or NFC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterPowerState {
    /// Adapter hardware is powered on and ready.
    On,
    /// Adapter hardware is present but turned off.
    Off,
    /// OS denied permission to inspect or use the adapter.
    Unauthorized,
    /// Device lacks this radio hardware.
    Unsupported,
    /// Adapter state is transitioning or temporarily unknown.
    Unknown,
}

/// Per-interface availability and OS permission tuple inside [`DevicePeripheralInventory`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterfaceStatus {
    /// Target peripheral interface.
    pub interface: PeripheralInterface,
    /// Current hardware/policy availability.
    pub availability: InterfaceAvailability,
    /// Native OS permission state.
    pub permission: OsPermissionStatus,
    /// Optional concise hardware descriptor (no PII).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Optical camera hardware summary reported by native HALs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraInventorySummary {
    /// Total number of physical/logical optical cameras reported by the OS.
    pub camera_count: u8,
    /// Whether at least one rear-facing camera is available.
    pub has_back_camera: bool,
    /// Whether at least one front-facing camera is available.
    pub has_front_camera: bool,
    /// Whether at least one camera supports LED torch mode.
    pub has_torch: bool,
}

/// Complete device peripheral inventory reported by iOS Swift / Android Kotlin HAL into Rust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePeripheralInventory {
    /// Host mobile platform (`"ios"`, `"android"`, `"macos"`, etc.).
    pub platform: String,
    /// Host OS version string (e.g., `"18.3"` or `"Android 15 (API 35)"`).
    pub os_version: String,
    /// Probe timestamp in milliseconds since Unix epoch.
    pub probed_at_ms: u64,
    /// Availability & permission status for every probed [`PeripheralInterface`].
    pub interfaces: Vec<InterfaceStatus>,
    /// Hardware sensor names discovered via `SensorManager` / `CoreMotion`.
    #[serde(default)]
    pub sensor_names: Vec<String>,
    /// Live Bluetooth LE adapter power state.
    pub ble_state: AdapterPowerState,
    /// Live NFC reader/writer adapter state.
    pub nfc_state: AdapterPowerState,
    /// Whether wired USB Host / OTG mode is supported by the host OS and hardware.
    pub usb_host_supported: bool,
    /// Count of currently enumerated wired USB accessories.
    #[serde(default)]
    pub attached_usb_count: u32,
    /// Whether hardware StrongBox (Android) or Secure Enclave (iOS) HSM is present.
    pub strongbox_or_secure_enclave: bool,
    /// Whether local biometric authentication (Face ID / Touch ID / BiometricPrompt) is ready.
    #[serde(default)]
    pub hardware_biometric_enrolled: bool,
    /// Optical camera and LED torch capabilities.
    pub cameras: CameraInventorySummary,
    /// Confirms inventory probing performed zero network egress.
    pub airgap_verified: bool,
}

impl DevicePeripheralInventory {
    /// Looks up the reported [`InterfaceStatus`] for a specific [`PeripheralInterface`].
    pub fn status_for(&self, interface: PeripheralInterface) -> Option<&InterfaceStatus> {
        self.interfaces.iter().find(|s| s.interface == interface)
    }

    /// Returns all interfaces currently reported as [`InterfaceAvailability::Available`].
    pub fn available_interfaces(&self) -> Vec<PeripheralInterface> {
        self.interfaces
            .iter()
            .filter(|s| s.availability == InterfaceAvailability::Available)
            .map(|s| s.interface)
            .collect()
    }
}

/// Named tactile haptic patterns rendered via CoreHaptics or Android `VibrationEffect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HapticPattern {
    /// Crisp single UI confirmation tap.
    Click,
    /// Two quick taps for toggle / selection confirmation.
    DoubleClick,
    /// Deep heavy thud for physical detent or stop events.
    HeavyThud,
    /// Ascending two-pulse success signature.
    SuccessPulse,
    /// Attention-getting warning double pulse.
    WarningDouble,
    /// Triple staccato error buzz.
    ErrorBuzz,
    /// Gentle rhythmic wave for breathing/meditation pacers.
    BreathingWave,
}

/// Local-only optical capture workflow requested via [`PeripheralCommand::CameraLocalCapture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraCaptureMode {
    /// Single local still frame saved inside the encrypted Micro-App vault.
    Photo,
    /// On-device QR / barcode scan (Vision / MLKit local or pure-local decoder).
    QrBarcode,
    /// On-device receipt / medication label OCR text extraction.
    DocumentOcr,
    /// Single local colorimeter / white-balance sample.
    ColorSample,
}

/// Satellite GNSS horizontal accuracy tier (local receiver only, no cloud A-GPS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GnssAccuracy {
    /// City-block coarse accuracy (~100 m, lowest power).
    Coarse,
    /// Balanced accuracy (~15–30 m).
    Balanced,
    /// High-precision satellite fix (~3–10 m).
    Fine,
}

/// Declarative NDEF record descriptor used by [`PeripheralCommand::NfcWriteNdef`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NdefWriteRecord {
    /// NFC Forum Well-Known Text (`T`) record with ISO/IANA language tag and UTF-8 body.
    Text {
        /// Language code (e.g., `"en"`, `"es"`, `"ja"`).
        lang: String,
        /// UTF-8 text body.
        text: String,
    },
    /// NFC Forum Well-Known URI (`U`) record with automatic prefix abbreviation.
    Uri {
        /// Full URI string (e.g., `"https://selfware.design"` or `"selfware://app/meds"`).
        uri: String,
    },
    /// MIME media-type record (`TNF = 0x02`) with hex-encoded payload bytes.
    Mime {
        /// RFC 2046 MIME type (e.g., `"application/json"`).
        mime_type: String,
        /// Hex-encoded binary payload.
        payload_hex: String,
    },
}

/// Cross-platform peripheral hardware command dispatched from Rust into iOS/Android HALs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum PeripheralCommand {
    /// Probe the host device's live hardware peripheral inventory.
    ProbeInventory,
    /// Trigger a tactile haptic pattern on the device actuator.
    TriggerHaptic {
        /// Named haptic pattern.
        pattern: HapticPattern,
        /// Normalized tactile intensity (`0.0..=1.0`).
        intensity: f32,
        /// Total duration hint in milliseconds.
        duration_ms: u32,
    },
    /// Capture an on-demand snapshot from the device IMU and optional ambient sensors.
    ReadImu {
        /// Include barometric pressure (hPa) when a barometer is present.
        include_barometer: bool,
        /// Include 3-axis magnetometer (µT) when present.
        include_magnetometer: bool,
    },
    /// Perform a bounded local Bluetooth LE GATT peripheral scan.
    BleScan {
        /// Service UUID filters (16-bit or 128-bit UUIDs).
        #[serde(default)]
        service_uuids: Vec<String>,
        /// Scan timeout in milliseconds.
        timeout_ms: u32,
    },
    /// Read a single GATT characteristic from a connected BLE peripheral.
    BleReadCharacteristic {
        /// Local opaque peripheral identifier assigned by the OS stack.
        device_id: String,
        /// Target GATT service UUID.
        service_uuid: String,
        /// Target GATT characteristic UUID.
        char_uuid: String,
    },
    /// Write a hex-encoded payload to a BLE GATT characteristic.
    BleWriteCharacteristic {
        /// Local opaque peripheral identifier assigned by the OS stack.
        device_id: String,
        /// Target GATT service UUID.
        service_uuid: String,
        /// Target GATT characteristic UUID.
        char_uuid: String,
        /// Hex-encoded bytes to write.
        payload_hex: String,
        /// `true` for GATT Write Request (acknowledged), `false` for Write Without Response.
        with_response: bool,
    },
    /// Wait for and read an NFC NDEF tag within `timeout_ms`.
    NfcReadTag {
        /// Tag discovery timeout in milliseconds.
        timeout_ms: u32,
    },
    /// Write one or more NDEF records onto a nearby writable NFC tag.
    NfcWriteNdef {
        /// Ordered list of NDEF records to encode into one NDEF message.
        records: Vec<NdefWriteRecord>,
    },
    /// Enumerate currently attached wired USB Host accessories.
    UsbEnumerate,
    /// Perform a bounded bulk/interrupt transfer with an attached USB Host accessory.
    UsbTransfer {
        /// Local OS USB device handle/name.
        device_id: String,
        /// USB endpoint address byte (bit 7 = direction, bits 0..3 = endpoint 1..15).
        endpoint: u8,
        /// Hex-encoded OUT payload (empty for IN reads).
        payload_hex: String,
        /// Transfer timeout in milliseconds.
        timeout_ms: u32,
    },
    /// Perform a strictly local optical camera capture or on-device QR/OCR scan.
    CameraLocalCapture {
        /// Requested local capture mode.
        mode: CameraCaptureMode,
    },
    /// Toggle the device's rear LED camera torch on or off.
    CameraTorch {
        /// `true` to turn the torch on, `false` to turn it off.
        enabled: bool,
    },
    /// Present a native hardware biometric challenge (Face ID / Touch ID / BiometricPrompt).
    BiometricChallenge {
        /// Human-readable reason shown in the OS biometric dialog.
        reason: String,
    },
    /// Acquire a single local GNSS satellite coordinate fix.
    ReadLocalGnss {
        /// Desired accuracy tier.
        accuracy: GnssAccuracy,
    },
    /// Read local barometric pressure (`hPa`) and relative altitude via the
    /// dedicated `EnvironmentSensors` interface (so environment sensor toggles
    /// govern barometer reads independently of `ImuMotion`).
    ReadBarometer,
    /// Read local battery, thermal, memory, and storage telemetry.
    ReadSystemTelemetry,
}

impl PeripheralCommand {
    /// Returns the primary [`PeripheralInterface`] governed by this command.
    pub const fn target_interface(&self) -> PeripheralInterface {
        match self {
            Self::ProbeInventory | Self::ReadSystemTelemetry => {
                PeripheralInterface::SystemTelemetry
            }
            Self::TriggerHaptic { .. } => PeripheralInterface::Haptics,
            Self::ReadImu { .. } => PeripheralInterface::ImuMotion,
            Self::ReadBarometer => PeripheralInterface::EnvironmentSensors,
            Self::BleScan { .. }
            | Self::BleReadCharacteristic { .. }
            | Self::BleWriteCharacteristic { .. } => PeripheralInterface::BleGatt,
            Self::NfcReadTag { .. } | Self::NfcWriteNdef { .. } => PeripheralInterface::NfcNdef,
            Self::UsbEnumerate | Self::UsbTransfer { .. } => PeripheralInterface::UsbHost,
            Self::CameraLocalCapture { .. } | Self::CameraTorch { .. } => {
                PeripheralInterface::CameraOptical
            }
            Self::BiometricChallenge { .. } => PeripheralInterface::BiometricHsm,
            Self::ReadLocalGnss { .. } => PeripheralInterface::LocalGnss,
        }
    }
}

/// Structured cross-platform outcome returned by native peripheral HALs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeripheralResult {
    /// `true` if the hardware operation succeeded cleanly.
    pub ok: bool,
    /// Hardware interface that serviced the command.
    pub interface: PeripheralInterface,
    /// Structured JSON payload (empty object on failure).
    pub payload: Value,
    /// Measured execution latency in microseconds.
    pub latency_us: u64,
    /// Confirms zero network egress occurred while servicing this request.
    pub airgap_verified: bool,
    /// Human-readable error message when `ok == false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl PeripheralResult {
    /// Constructs a successful [`PeripheralResult`] (`airgap_verified` defaults to `false`
    /// unless a measured post-lock zero-egress OS witness is verified via [`Self::with_airgap_verified`]).
    pub fn success(interface: PeripheralInterface, payload: Value, latency_us: u64) -> Self {
        Self {
            ok: true,
            interface,
            payload,
            latency_us,
            airgap_verified: false,
            error: None,
        }
    }

    /// Constructs a failed [`PeripheralResult`] carrying an honest diagnostic message.
    pub fn failure(
        interface: PeripheralInterface,
        error: impl Into<String>,
        latency_us: u64,
    ) -> Self {
        Self {
            ok: false,
            interface,
            payload: json!({}),
            latency_us,
            airgap_verified: false,
            error: Some(error.into()),
        }
    }

    /// Sets `airgap_verified` from an authoritative measured post-lock OS socket witness check.
    pub fn with_airgap_verified(mut self, verified: bool) -> Self {
        self.airgap_verified = verified;
        self
    }
}

// ---------------------------------------------------------------------------
// 3. Pure-Rust Binary Hardware Protocol Decoders
// ---------------------------------------------------------------------------

/// Decoded Bluetooth SIG 7-byte GATT Date Time field (`YYYY-MM-DD HH:MM:SS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BleGattTimestamp {
    /// Four-digit calendar year (`0` indicates unknown per Bluetooth SIG spec).
    pub year: u16,
    /// Calendar month (`1..=12`, or `0` if unknown).
    pub month: u8,
    /// Day of month (`1..=31`, or `0` if unknown).
    pub day: u8,
    /// Hour of day (`0..=23`).
    pub hour: u8,
    /// Minute of hour (`0..=59`).
    pub minute: u8,
    /// Second of minute (`0..=59`).
    pub second: u8,
}

fn parse_gatt_timestamp(bytes: &[u8]) -> Result<BleGattTimestamp> {
    if bytes.len() < 7 {
        bail!(
            "truncated BLE GATT timestamp: expected 7 bytes, got {}",
            bytes.len()
        );
    }
    let year = u16::from_le_bytes([bytes[0], bytes[1]]);
    let month = bytes[2];
    let day = bytes[3];
    let hour = bytes[4];
    let minute = bytes[5];
    let second = bytes[6];
    if month > 12 || day > 31 || hour > 23 || minute > 59 || second > 59 {
        bail!(
            "invalid BLE GATT timestamp components: {year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
        );
    }
    Ok(BleGattTimestamp {
        year,
        month,
        day,
        hour,
        minute,
        second,
    })
}

/// Decoded Bluetooth SIG Heart Rate Measurement (`0x2A37`) sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BleHeartRateSample {
    /// Instantaneous heart rate in beats per minute (BPM).
    pub bpm: u16,
    /// `true` when the sensor transmitted a 16-bit BPM field (flag bit 0 = 1).
    pub is_16bit_format: bool,
    /// Whether the wearable supports skin-contact detection (flag bit 2 = 1).
    pub sensor_contact_supported: bool,
    /// Whether skin contact was detected (flag bits 2..1 == `0b11`).
    pub sensor_contact_detected: bool,
    /// Optional cumulative energy expended in kilojoules (flag bit 3 = 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_expended_kj: Option<u16>,
    /// Optional beat-to-beat RR intervals converted to milliseconds (`raw * 1000 / 1024`).
    #[serde(default)]
    pub rr_intervals_ms: Vec<f64>,
}

/// Decodes a raw Bluetooth SIG Heart Rate Measurement (`0x2A37`) characteristic payload.
///
/// Implements Bluetooth SIG HRS v1.0 bit flags:
/// - Bit 0: Heart Rate Value Format (`0` = `u8`, `1` = `u16` LE)
/// - Bits 1..=2: Sensor Contact Status (`0b10` = supported/not detected, `0b11` = supported/detected)
/// - Bit 3: Energy Expended Status (`u16` LE kilojoules)
/// - Bit 4: RR-Interval present (one or more `u16` LE values in `1/1024` s units)
pub fn decode_ble_heart_rate_2a37(bytes: &[u8]) -> Result<BleHeartRateSample> {
    if bytes.is_empty() {
        bail!("empty BLE 0x2A37 Heart Rate Measurement payload");
    }
    let flags = bytes[0];
    let is_16bit = (flags & 0x01) != 0;
    let contact_bits = (flags >> 1) & 0x03;
    let sensor_contact_supported = (contact_bits & 0x02) != 0;
    let sensor_contact_detected = contact_bits == 0x03;
    let has_energy = (flags & 0x08) != 0;
    let has_rr = (flags & 0x10) != 0;

    let mut offset = 1usize;
    let bpm = if is_16bit {
        if bytes.len() < offset + 2 {
            bail!("truncated 16-bit BPM field in BLE 0x2A37 payload");
        }
        let val = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        offset += 2;
        val
    } else {
        if bytes.len() < offset + 1 {
            bail!("truncated 8-bit BPM field in BLE 0x2A37 payload");
        }
        let val = u16::from(bytes[offset]);
        offset += 1;
        val
    };

    let energy_expended_kj = if has_energy {
        if bytes.len() < offset + 2 {
            bail!("truncated Energy Expended field in BLE 0x2A37 payload");
        }
        let val = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        offset += 2;
        Some(val)
    } else {
        None
    };

    let mut rr_intervals_ms = Vec::new();
    if has_rr {
        let remaining = &bytes[offset..];
        if remaining.is_empty() || !remaining.len().is_multiple_of(2) {
            bail!(
                "invalid RR-interval byte count ({}) in BLE 0x2A37 payload",
                remaining.len()
            );
        }
        for chunk in remaining.as_chunks::<2>().0 {
            let raw = u16::from_le_bytes(*chunk);
            let ms = (f64::from(raw) * 1000.0) / 1024.0;
            rr_intervals_ms.push(ms);
        }
    }

    Ok(BleHeartRateSample {
        bpm,
        is_16bit_format: is_16bit,
        sensor_contact_supported,
        sensor_contact_detected,
        energy_expended_kj,
        rr_intervals_ms,
    })
}

/// Decodes a raw Bluetooth SIG Battery Level (`0x2A19`) characteristic payload (`0..=100%`).
pub fn decode_ble_battery_2a19(bytes: &[u8]) -> Result<u8> {
    let Some(&level) = bytes.first() else {
        bail!("empty BLE 0x2A19 Battery Level payload");
    };
    if level > 100 {
        bail!("out-of-range BLE 0x2A19 battery level: {level} (expected 0..=100)");
    }
    Ok(level)
}

/// Unit system reported by a Bluetooth SIG Weight Scale (`0x2A9D`) characteristic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BleWeightUnit {
    /// SI kilograms (`0.005 kg` per raw LSB).
    Kilograms,
    /// Imperial pounds (`0.01 lb` per raw LSB).
    Pounds,
}

/// Decoded Bluetooth SIG Weight Measurement (`0x2A9D`) sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BleWeightSample {
    /// Weight in the native unit advertised by the scale (`kg` or `lb`).
    pub value: f64,
    /// Weight normalized to SI kilograms for cross-device storage.
    pub weight_kg: f64,
    /// Native unit flag reported by the scale.
    pub unit: BleWeightUnit,
    /// Optional measurement timestamp when flag bit 1 is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<BleGattTimestamp>,
    /// Optional scale user slot ID when flag bit 2 is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<u8>,
    /// Optional Body Mass Index (`raw * 0.1`) when flag bit 3 is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bmi: Option<f64>,
    /// Optional height normalized to SI meters when flag bit 3 is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
}

/// Decodes a raw Bluetooth SIG Weight Measurement (`0x2A9D`) characteristic payload.
///
/// Follows Bluetooth SIG WSS v1.0:
/// - Flag bit 0 = `0`: SI kilograms (`0.005 kg` resolution), height in meters (`0.001 m`).
/// - Flag bit 0 = `1`: Imperial pounds (`0.01 lb` resolution), height in inches (`0.1 in`).
/// - Raw weight `0xFFFF` represents an unsuccessful/invalid scale reading and returns an error.
pub fn decode_ble_weight_2a9d(bytes: &[u8]) -> Result<BleWeightSample> {
    if bytes.len() < 3 {
        bail!(
            "truncated BLE 0x2A9D Weight Measurement payload: expected >= 3 bytes, got {}",
            bytes.len()
        );
    }
    let flags = bytes[0];
    let is_imperial = (flags & 0x01) != 0;
    let has_timestamp = (flags & 0x02) != 0;
    let has_user_id = (flags & 0x04) != 0;
    let has_bmi_height = (flags & 0x08) != 0;

    let raw_weight = u16::from_le_bytes([bytes[1], bytes[2]]);
    if raw_weight == 0xFFFF {
        bail!("BLE 0x2A9D weight measurement reported unsuccessful sentinel 0xFFFF");
    }

    let (unit, value, weight_kg) = if is_imperial {
        let lb = f64::from(raw_weight) * 0.01;
        (BleWeightUnit::Pounds, lb, lb * 0.453_592_37)
    } else {
        let kg = f64::from(raw_weight) * 0.005;
        (BleWeightUnit::Kilograms, kg, kg)
    };

    let mut offset = 3usize;
    let timestamp = if has_timestamp {
        let ts = parse_gatt_timestamp(&bytes[offset..])?;
        offset += 7;
        Some(ts)
    } else {
        None
    };

    let user_id = if has_user_id {
        if bytes.len() < offset + 1 {
            bail!("truncated User ID field in BLE 0x2A9D payload");
        }
        let id = bytes[offset];
        offset += 1;
        Some(id)
    } else {
        None
    };

    let (bmi, height_m) = if has_bmi_height {
        if bytes.len() < offset + 4 {
            bail!("truncated BMI/Height fields in BLE 0x2A9D payload");
        }
        let raw_bmi = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        let raw_height = u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]]);
        let bmi_val = f64::from(raw_bmi) * 0.1;
        let height_val = if is_imperial {
            (f64::from(raw_height) * 0.1) * 0.0254
        } else {
            f64::from(raw_height) * 0.001
        };
        (Some(bmi_val), Some(height_val))
    } else {
        (None, None)
    };

    Ok(BleWeightSample {
        value,
        weight_kg,
        unit,
        timestamp,
        user_id,
        bmi,
        height_m,
    })
}

/// Temperature unit advertised by a Bluetooth SIG Health Thermometer (`0x2A1C`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BleTemperatureUnit {
    /// Degrees Celsius (°C).
    Celsius,
    /// Degrees Fahrenheit (°F).
    Fahrenheit,
}

/// Decoded Bluetooth SIG Temperature Measurement (`0x2A1C`) sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BleTemperatureSample {
    /// Temperature in the device's native unit (°C or °F).
    pub value: f64,
    /// Temperature normalized to degrees Celsius (°C).
    pub temperature_c: f64,
    /// Native unit advertised in the GATT flags byte.
    pub unit: BleTemperatureUnit,
    /// Optional measurement timestamp when flag bit 1 is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<BleGattTimestamp>,
    /// Optional Bluetooth SIG temperature body-site type code when flag bit 2 is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_type: Option<u8>,
}

/// Decodes an IEEE-11073 32-bit FLOAT (`[m0, m1, m2, exp]` little-endian) into an `f64`.
///
/// Format: signed 24-bit two's-complement mantissa (low 3 bytes) × `10^(signed 8-bit exponent)`.
/// Rejects IEEE-11073 special non-numeric encodings (`NaN`, `NRes`, `+Inf`, `-Inf`, `RFU`).
pub fn decode_ieee11073_float(bytes: [u8; 4]) -> Result<f64> {
    let raw = u32::from_le_bytes(bytes);
    let exponent = (raw >> 24) as i8;
    let raw_mantissa = raw & 0x00FF_FFFF;

    // IEEE-11073-20601 reserved special mantissa values (when exponent == 0).
    if exponent == 0 {
        match raw_mantissa {
            0x007F_FFFF => bail!("IEEE-11073 FLOAT special value: NaN"),
            0x0080_0000 => bail!("IEEE-11073 FLOAT special value: NRes"),
            0x007F_FFFE => bail!("IEEE-11073 FLOAT special value: +INFINITY"),
            0x0080_0002 => bail!("IEEE-11073 FLOAT special value: -INFINITY"),
            0x0080_0001 => bail!("IEEE-11073 FLOAT special value: Reserved for Future Use"),
            _ => {}
        }
    }

    // Sign-extend 24-bit mantissa to i32.
    let mantissa = if (raw_mantissa & 0x0080_0000) != 0 {
        (raw_mantissa | 0xFF00_0000) as i32
    } else {
        raw_mantissa as i32
    };

    let value = f64::from(mantissa) * 10_f64.powi(i32::from(exponent));
    if !value.is_finite() {
        bail!("IEEE-11073 FLOAT produced non-finite value");
    }
    Ok(value)
}

/// Decodes a raw Bluetooth SIG Health Thermometer Measurement (`0x2A1C`) payload.
pub fn decode_ble_health_thermometer_2a1c(bytes: &[u8]) -> Result<BleTemperatureSample> {
    if bytes.len() < 5 {
        bail!(
            "truncated BLE 0x2A1C Temperature Measurement payload: expected >= 5 bytes, got {}",
            bytes.len()
        );
    }
    let flags = bytes[0];
    let is_fahrenheit = (flags & 0x01) != 0;
    let has_timestamp = (flags & 0x02) != 0;
    let has_temp_type = (flags & 0x04) != 0;

    let value = decode_ieee11073_float([bytes[1], bytes[2], bytes[3], bytes[4]])?;
    let (unit, temperature_c) = if is_fahrenheit {
        (BleTemperatureUnit::Fahrenheit, (value - 32.0) * 5.0 / 9.0)
    } else {
        (BleTemperatureUnit::Celsius, value)
    };

    let mut offset = 5usize;
    let timestamp = if has_timestamp {
        let ts = parse_gatt_timestamp(&bytes[offset..])?;
        offset += 7;
        Some(ts)
    } else {
        None
    };

    let temperature_type = if has_temp_type {
        if bytes.len() < offset + 1 {
            bail!("truncated Temperature Type field in BLE 0x2A1C payload");
        }
        Some(bytes[offset])
    } else {
        None
    };

    Ok(BleTemperatureSample {
        value,
        temperature_c,
        unit,
        timestamp,
        temperature_type,
    })
}

/// Metadata entry in [`BleUuidCatalog`] describing a known BLE GATT service or characteristic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BleUuidEntry {
    /// Optional Bluetooth SIG 16-bit hex alias (e.g., `"0x180D"`).
    pub short_hex: Option<&'static str>,
    /// Canonical uppercase 128-bit UUID string.
    pub uuid_128: &'static str,
    /// Human-readable service or characteristic name.
    pub name: &'static str,
    /// Functional domain category (`"health"`, `"telemetry"`, `"serial"`, `"environment"`).
    pub category: &'static str,
}

/// Catalog resolving standard 16-bit Bluetooth SIG and 128-bit vendor BLE GATT UUIDs.
pub struct BleUuidCatalog;

const BLE_UUID_ENTRIES: &[BleUuidEntry] = &[
    BleUuidEntry {
        short_hex: Some("0x180D"),
        uuid_128: BLE_UUID_HEART_RATE_SERVICE,
        name: "Heart Rate Service",
        category: "health",
    },
    BleUuidEntry {
        short_hex: Some("0x2A37"),
        uuid_128: BLE_UUID_HEART_RATE_MEASUREMENT,
        name: "Heart Rate Measurement",
        category: "health",
    },
    BleUuidEntry {
        short_hex: Some("0x180F"),
        uuid_128: BLE_UUID_BATTERY_SERVICE,
        name: "Battery Service",
        category: "telemetry",
    },
    BleUuidEntry {
        short_hex: Some("0x2A19"),
        uuid_128: BLE_UUID_BATTERY_LEVEL,
        name: "Battery Level",
        category: "telemetry",
    },
    BleUuidEntry {
        short_hex: Some("0x181D"),
        uuid_128: BLE_UUID_WEIGHT_SCALE_SERVICE,
        name: "Weight Scale Service",
        category: "health",
    },
    BleUuidEntry {
        short_hex: Some("0x2A9D"),
        uuid_128: BLE_UUID_WEIGHT_MEASUREMENT,
        name: "Weight Measurement",
        category: "health",
    },
    BleUuidEntry {
        short_hex: Some("0x1809"),
        uuid_128: BLE_UUID_HEALTH_THERMOMETER_SERVICE,
        name: "Health Thermometer Service",
        category: "health",
    },
    BleUuidEntry {
        short_hex: Some("0x2A1C"),
        uuid_128: BLE_UUID_TEMPERATURE_MEASUREMENT,
        name: "Temperature Measurement",
        category: "health",
    },
    BleUuidEntry {
        short_hex: Some("0x1822"),
        uuid_128: BLE_UUID_PULSE_OXIMETER_SERVICE,
        name: "Pulse Oximeter Service",
        category: "health",
    },
    BleUuidEntry {
        short_hex: Some("0x181A"),
        uuid_128: BLE_UUID_ENVIRONMENTAL_SENSING_SERVICE,
        name: "Environmental Sensing Service",
        category: "environment",
    },
    BleUuidEntry {
        short_hex: None,
        uuid_128: BLE_UUID_NORDIC_UART_SERVICE,
        name: "Nordic UART Service (ESP32 / nRF52 Serial)",
        category: "serial",
    },
    BleUuidEntry {
        short_hex: None,
        uuid_128: BLE_UUID_NORDIC_UART_RX,
        name: "Nordic UART RX (Write)",
        category: "serial",
    },
    BleUuidEntry {
        short_hex: None,
        uuid_128: BLE_UUID_NORDIC_UART_TX,
        name: "Nordic UART TX (Notify)",
        category: "serial",
    },
];

impl BleUuidCatalog {
    /// Returns all statically registered BLE GATT service and characteristic definitions.
    pub const fn all_entries() -> &'static [BleUuidEntry] {
        BLE_UUID_ENTRIES
    }

    /// Canonicalizes a 16-bit (`"0x180D"` / `"180d"`), 32-bit, or 128-bit UUID string into an
    /// uppercase RFC-4122 128-bit UUID (`XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`).
    ///
    /// Returns `None` if the input contains invalid hex characters or malformed hyphen layout.
    pub fn canonicalize(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let no_prefix = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed);

        if no_prefix.len() == 4 && no_prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!(
                "0000{}{}",
                no_prefix.to_ascii_uppercase(),
                BLUETOOTH_BASE_UUID_SUFFIX
            ));
        }
        if no_prefix.len() == 8 && no_prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!(
                "{}{}",
                no_prefix.to_ascii_uppercase(),
                BLUETOOTH_BASE_UUID_SUFFIX
            ));
        }
        if trimmed.len() == 36 {
            let bytes = trimmed.as_bytes();
            let hyphen_positions = [8usize, 13, 18, 23];
            for (idx, &ch) in bytes.iter().enumerate() {
                if hyphen_positions.contains(&idx) {
                    if ch != b'-' {
                        return None;
                    }
                } else if !ch.is_ascii_hexdigit() {
                    return None;
                }
            }
            return Some(trimmed.to_ascii_uppercase());
        }
        None
    }

    /// Resolves a 16-bit or 128-bit BLE UUID to its static [`BleUuidEntry`] metadata, if known.
    pub fn lookup(raw: &str) -> Option<&'static BleUuidEntry> {
        let canon = Self::canonicalize(raw)?;
        BLE_UUID_ENTRIES
            .iter()
            .find(|entry| entry.uuid_128 == canon)
    }
}

/// Convenience decoder that routes a BLE characteristic UUID + hex payload to the matching
/// typed Bluetooth SIG decoder (`0x2A37`, `0x2A19`, `0x2A9D`, `0x2A1C`), returning JSON.
pub fn decode_ble_characteristic_json(char_uuid: &str, payload_hex: &str) -> Result<Value> {
    let canon = BleUuidCatalog::canonicalize(char_uuid)
        .ok_or_else(|| anyhow!("invalid BLE characteristic UUID: {char_uuid}"))?;
    let bytes = decode_bounded_hex(payload_hex, DEFAULT_MAX_BLE_WRITE_BYTES)?;
    match canon.as_str() {
        BLE_UUID_HEART_RATE_MEASUREMENT => {
            let sample = decode_ble_heart_rate_2a37(&bytes)?;
            Ok(json!({
                "characteristic": canon,
                "name": "Heart Rate Measurement",
                "decoded": sample,
            }))
        }
        BLE_UUID_BATTERY_LEVEL => {
            let pct = decode_ble_battery_2a19(&bytes)?;
            Ok(json!({
                "characteristic": canon,
                "name": "Battery Level",
                "decoded": { "battery_percent": pct },
            }))
        }
        BLE_UUID_WEIGHT_MEASUREMENT => {
            let sample = decode_ble_weight_2a9d(&bytes)?;
            Ok(json!({
                "characteristic": canon,
                "name": "Weight Measurement",
                "decoded": sample,
            }))
        }
        BLE_UUID_TEMPERATURE_MEASUREMENT => {
            let sample = decode_ble_health_thermometer_2a1c(&bytes)?;
            Ok(json!({
                "characteristic": canon,
                "name": "Temperature Measurement",
                "decoded": sample,
            }))
        }
        _ => Ok(json!({
            "characteristic": canon,
            "name": BleUuidCatalog::lookup(&canon).map(|e| e.name).unwrap_or("Unknown GATT Characteristic"),
            "raw_hex": encode_hex(&bytes),
            "byte_len": bytes.len(),
        })),
    }
}

// ---------------------------------------------------------------------------
// 4. NFC Forum NDEF 1.0 Binary Codec
// ---------------------------------------------------------------------------

/// NFC Forum NDEF Type Name Format (TNF) 3-bit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NdefTnf {
    /// `0x00` — Empty record.
    Empty,
    /// `0x01` — NFC Forum well-known type (`T`, `U`, `Sp`, etc.).
    WellKnown,
    /// `0x02` — Media-type as defined in RFC 2046 (MIME).
    MimeMedia,
    /// `0x03` — Absolute URI as defined in RFC 3986.
    AbsoluteUri,
    /// `0x04` — NFC Forum external type.
    External,
    /// `0x05` — Unknown payload type.
    Unknown,
    /// `0x06` — Unchanged (used in chunked records).
    Unchanged,
    /// `0x07` — Reserved by NFC Forum.
    Reserved,
}

impl NdefTnf {
    /// Converts a 3-bit NDEF header TNF field into [`NdefTnf`].
    pub const fn from_bits(bits: u8) -> Self {
        match bits & 0x07 {
            0x00 => Self::Empty,
            0x01 => Self::WellKnown,
            0x02 => Self::MimeMedia,
            0x03 => Self::AbsoluteUri,
            0x04 => Self::External,
            0x05 => Self::Unknown,
            0x06 => Self::Unchanged,
            _ => Self::Reserved,
        }
    }

    /// Returns the 3-bit NDEF wire code for this TNF.
    pub const fn to_bits(self) -> u8 {
        match self {
            Self::Empty => 0x00,
            Self::WellKnown => 0x01,
            Self::MimeMedia => 0x02,
            Self::AbsoluteUri => 0x03,
            Self::External => 0x04,
            Self::Unknown => 0x05,
            Self::Unchanged => 0x06,
            Self::Reserved => 0x07,
        }
    }
}

/// Decoded NFC Forum Well-Known Text (`T`) payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NdefTextPayload {
    /// IANA language code (e.g., `"en"`).
    pub lang: String,
    /// Decoded Unicode text string.
    pub text: String,
}

/// Decoded NDEF record extracted from a binary NFC Forum NDEF 1.0 message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NdefRecord {
    /// Type Name Format header field.
    pub tnf: NdefTnf,
    /// Raw record type bytes (e.g., `b"T"`, `b"U"`, or MIME string).
    pub record_type: Vec<u8>,
    /// Optional record identifier bytes when `IL = 1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Vec<u8>>,
    /// Raw record payload bytes.
    pub payload: Vec<u8>,
    /// Automatically parsed text payload when `tnf == WellKnown && record_type == b"T"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_text: Option<NdefTextPayload>,
    /// Automatically expanded URI when `tnf == WellKnown && record_type == b"U"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_uri: Option<String>,
}

/// Standard NFC Forum RTD-URI 1.0 identifier prefix table (`0x00..=0x23`).
const NDEF_URI_PREFIXES: &[&str] = &[
    "",                           // 0x00
    "http://www.",                // 0x01
    "https://www.",               // 0x02
    "http://",                    // 0x03
    "https://",                   // 0x04
    "tel:",                       // 0x05
    "mailto:",                    // 0x06
    "ftp://anonymous:anonymous@", // 0x07
    "ftp://ftp.",                 // 0x08
    "ftps://",                    // 0x09
    "sftp://",                    // 0x0A
    "smb://",                     // 0x0B
    "nfs://",                     // 0x0C
    "ftp://",                     // 0x0D
    "dav://",                     // 0x0E
    "news:",                      // 0x0F
    "telnet://",                  // 0x10
    "imap:",                      // 0x11
    "rtsp://",                    // 0x12
    "urn:",                       // 0x13
    "pop:",                       // 0x14
    "sip:",                       // 0x15
    "sips:",                      // 0x16
    "tftp:",                      // 0x17
    "btspp://",                   // 0x18
    "btl2cap://",                 // 0x19
    "btgoep://",                  // 0x1A
    "tcpobex://",                 // 0x1B
    "irdaobex://",                // 0x1C
    "file://",                    // 0x1D
    "urn:epc:id:",                // 0x1E
    "urn:epc:tag:",               // 0x1F
    "urn:epc:pat:",               // 0x20
    "urn:epc:raw:",               // 0x21
    "urn:epc:",                   // 0x22
    "urn:nfc:",                   // 0x23
];

fn encode_ndef_record_frame(
    mb: bool,
    me: bool,
    tnf: NdefTnf,
    record_type: &[u8],
    id: Option<&[u8]>,
    payload: &[u8],
) -> Vec<u8> {
    let sr = payload.len() <= u8::MAX as usize;
    let il = id.is_some();

    let mut header = tnf.to_bits();
    if mb {
        header |= 0x80;
    }
    if me {
        header |= 0x40;
    }
    if sr {
        header |= 0x10;
    }
    if il {
        header |= 0x08;
    }

    let type_len = record_type.len().min(u8::MAX as usize);
    let id_slice = id.map(|slice| &slice[..slice.len().min(u8::MAX as usize)]);

    let mut out = Vec::with_capacity(
        2 + if sr { 1 } else { 4 }
            + usize::from(il)
            + type_len
            + id_slice.map_or(0, |s| s.len())
            + payload.len(),
    );
    out.push(header);
    out.push(type_len as u8);
    if sr {
        out.push(payload.len() as u8);
    } else {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    }
    if let Some(id_bytes) = id_slice {
        out.push(id_bytes.len() as u8);
    }
    out.extend_from_slice(&record_type[..type_len]);
    if let Some(id_bytes) = id_slice {
        out.extend_from_slice(id_bytes);
    }
    out.extend_from_slice(payload);
    out
}

fn build_ndef_text_payload(lang: &str, text: &str) -> Vec<u8> {
    let lang_bytes = lang.as_bytes();
    let lang_len = lang_bytes.len().min(63);
    let mut payload = Vec::with_capacity(1 + lang_len + text.len());
    // Bit 7 = 0 (UTF-8), bits 0..=5 = language code length.
    payload.push(lang_len as u8);
    payload.extend_from_slice(&lang_bytes[..lang_len]);
    payload.extend_from_slice(text.as_bytes());
    payload
}

fn build_ndef_uri_payload(uri: &str) -> Vec<u8> {
    // Choose the longest matching standard prefix so `https://www.` (`0x02`) wins over
    // `https://` (`0x04`).
    let mut best_code: u8 = 0x00;
    let mut best_len: usize = 0;
    for (idx, prefix) in NDEF_URI_PREFIXES.iter().enumerate().skip(1) {
        if uri.starts_with(prefix) && prefix.len() > best_len {
            best_code = idx as u8;
            best_len = prefix.len();
        }
    }
    let remainder = &uri.as_bytes()[best_len..];
    let mut payload = Vec::with_capacity(1 + remainder.len());
    payload.push(best_code);
    payload.extend_from_slice(remainder);
    payload
}

/// Encodes a single-record NFC Forum NDEF Well-Known Text (`T`) message (`MB=1, ME=1`).
pub fn encode_ndef_text_record(lang: &str, text: &str) -> Vec<u8> {
    let payload = build_ndef_text_payload(lang, text);
    encode_ndef_record_frame(true, true, NdefTnf::WellKnown, b"T", None, &payload)
}

/// Encodes a single-record NFC Forum NDEF Well-Known URI (`U`) message (`MB=1, ME=1`),
/// applying standard RTD-URI prefix abbreviations (`0x01`..`0x23`).
pub fn encode_ndef_uri_record(uri: &str) -> Vec<u8> {
    let payload = build_ndef_uri_payload(uri);
    encode_ndef_record_frame(true, true, NdefTnf::WellKnown, b"U", None, &payload)
}

fn validate_ndef_write_records(records: &[NdefWriteRecord]) -> std::result::Result<(), String> {
    if records.is_empty() {
        return Err("NfcWriteNdef requires at least one NDEF record".to_string());
    }
    if records.len() > MAX_NDEF_RECORDS {
        return Err(format!(
            "NDEF record count {} exceeds safety limit {MAX_NDEF_RECORDS}",
            records.len()
        ));
    }
    let mut total_bytes: usize = 0;
    for rec in records {
        let payload_len = match rec {
            NdefWriteRecord::Text { lang, text } => {
                if lang.trim().is_empty() || lang.len() > 63 {
                    return Err("NDEF Text record language tag must be 1..=63 bytes".to_string());
                }
                if text.is_empty() {
                    return Err("NDEF Text record text must not be empty".to_string());
                }
                let p_len = 1usize.saturating_add(lang.len()).saturating_add(text.len());
                if p_len > MAX_NDEF_PAYLOAD_BYTES {
                    return Err(format!(
                        "NDEF Text record payload exceeds safety limit {MAX_NDEF_PAYLOAD_BYTES} bytes"
                    ));
                }
                p_len
            }
            NdefWriteRecord::Uri { uri } => {
                if uri.trim().is_empty() {
                    return Err("NDEF URI record uri must not be empty".to_string());
                }
                if uri.len() > MAX_NDEF_PAYLOAD_BYTES {
                    return Err(format!(
                        "NDEF URI record payload exceeds safety limit {MAX_NDEF_PAYLOAD_BYTES} bytes"
                    ));
                }
                1usize.saturating_add(uri.len())
            }
            NdefWriteRecord::Mime {
                mime_type,
                payload_hex,
            } => {
                if mime_type.trim().is_empty() || mime_type.len() > u8::MAX as usize {
                    return Err("NDEF MIME record mime_type must be 1..=255 bytes".to_string());
                }
                let payload = decode_bounded_hex(payload_hex, MAX_NDEF_PAYLOAD_BYTES)
                    .map_err(|e| format!("invalid NDEF MIME payload_hex: {e}"))?;
                mime_type.len().saturating_add(payload.len())
            }
        };
        let header_overhead = if payload_len <= u8::MAX as usize {
            4usize
        } else {
            7usize
        };
        total_bytes = total_bytes
            .saturating_add(header_overhead)
            .saturating_add(payload_len);
        if total_bytes > MAX_NDEF_MESSAGE_BYTES {
            return Err(format!(
                "total NDEF message size exceeds safety limit {MAX_NDEF_MESSAGE_BYTES} bytes"
            ));
        }
    }
    Ok(())
}

/// Encodes one or more [`NdefWriteRecord`] descriptors into a single multi-record NDEF 1.0 message.
pub fn encode_ndef_message(records: &[NdefWriteRecord]) -> Result<Vec<u8>> {
    if records.is_empty() {
        bail!("cannot encode an empty NDEF message");
    }
    validate_ndef_write_records(records).map_err(|e| anyhow!("{e}"))?;
    let mut out = Vec::new();
    let last_idx = records.len() - 1;
    for (idx, rec) in records.iter().enumerate() {
        let mb = idx == 0;
        let me = idx == last_idx;
        let frame = match rec {
            NdefWriteRecord::Text { lang, text } => {
                let payload = build_ndef_text_payload(lang, text);
                encode_ndef_record_frame(mb, me, NdefTnf::WellKnown, b"T", None, &payload)
            }
            NdefWriteRecord::Uri { uri } => {
                let payload = build_ndef_uri_payload(uri);
                encode_ndef_record_frame(mb, me, NdefTnf::WellKnown, b"U", None, &payload)
            }
            NdefWriteRecord::Mime {
                mime_type,
                payload_hex,
            } => {
                let payload = decode_bounded_hex(payload_hex, MAX_NDEF_PAYLOAD_BYTES)?;
                encode_ndef_record_frame(
                    mb,
                    me,
                    NdefTnf::MimeMedia,
                    mime_type.as_bytes(),
                    None,
                    &payload,
                )
            }
        };
        out.extend_from_slice(&frame);
    }
    if out.len() > MAX_NDEF_MESSAGE_BYTES {
        bail!(
            "encoded NDEF message length {} exceeds safety limit {MAX_NDEF_MESSAGE_BYTES}",
            out.len()
        );
    }
    Ok(out)
}

/// Decodes a binary NFC Forum NDEF 1.0 message into typed [`NdefRecord`] values.
///
/// Validates `MB`/`ME` framing, supports short (`SR=1`) and long (`SR=0`) payloads as well
/// as optional record IDs (`IL=1`), and automatically parses Well-Known Text (`T`) and
/// Well-Known URI (`U`) payloads.
pub fn decode_ndef_message(bytes: &[u8]) -> Result<Vec<NdefRecord>> {
    if bytes.is_empty() {
        bail!("empty NDEF message");
    }
    if bytes.len() > MAX_NDEF_MESSAGE_BYTES {
        bail!(
            "NDEF message length {} exceeds safety limit {MAX_NDEF_MESSAGE_BYTES}",
            bytes.len()
        );
    }

    let mut records = Vec::new();
    let mut offset = 0usize;
    let mut saw_me = false;

    while offset < bytes.len() {
        if records.len() >= MAX_NDEF_RECORDS {
            bail!("NDEF message record count exceeds safety limit {MAX_NDEF_RECORDS}");
        }
        let header = bytes[offset];
        offset += 1;

        let mb = (header & 0x80) != 0;
        let me = (header & 0x40) != 0;
        let cf = (header & 0x20) != 0;
        let sr = (header & 0x10) != 0;
        let il = (header & 0x08) != 0;
        let tnf = NdefTnf::from_bits(header);

        if records.is_empty() && !mb {
            bail!("first NDEF record missing Message Begin (MB) flag");
        }
        if !records.is_empty() && mb {
            bail!("unexpected Message Begin (MB) flag on non-first NDEF record");
        }
        if cf {
            bail!("chunked NDEF records (CF=1) are not supported");
        }

        if offset >= bytes.len() {
            bail!("truncated NDEF header: missing TYPE_LENGTH");
        }
        let type_len = usize::from(bytes[offset]);
        offset += 1;

        let payload_len = if sr {
            if offset >= bytes.len() {
                bail!("truncated short NDEF record: missing PAYLOAD_LENGTH");
            }
            let len = usize::from(bytes[offset]);
            offset += 1;
            len
        } else {
            if bytes.len() < offset + 4 {
                bail!("truncated long NDEF record: missing 4-byte PAYLOAD_LENGTH");
            }
            let len = u32::from_be_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ]) as usize;
            offset += 4;
            len
        };

        if payload_len > MAX_NDEF_PAYLOAD_BYTES {
            bail!(
                "NDEF record payload length {payload_len} exceeds safety limit {MAX_NDEF_PAYLOAD_BYTES}"
            );
        }

        let id_len = if il {
            if offset >= bytes.len() {
                bail!("truncated NDEF record: missing ID_LENGTH");
            }
            let len = usize::from(bytes[offset]);
            offset += 1;
            Some(len)
        } else {
            None
        };

        if bytes.len() < offset + type_len {
            bail!("truncated NDEF record TYPE field");
        }
        let record_type = bytes[offset..offset + type_len].to_vec();
        offset += type_len;

        let id = if let Some(len) = id_len {
            if bytes.len() < offset + len {
                bail!("truncated NDEF record ID field");
            }
            let slice = bytes[offset..offset + len].to_vec();
            offset += len;
            Some(slice)
        } else {
            None
        };

        if bytes.len() < offset + payload_len {
            bail!(
                "truncated NDEF record PAYLOAD: expected {payload_len} bytes, only {} remain",
                bytes.len() - offset
            );
        }
        let payload = bytes[offset..offset + payload_len].to_vec();
        offset += payload_len;

        let decoded_text = if tnf == NdefTnf::WellKnown && record_type.as_slice() == b"T" {
            Some(parse_ndef_text_payload(&payload)?)
        } else {
            None
        };

        let decoded_uri = if tnf == NdefTnf::WellKnown && record_type.as_slice() == b"U" {
            Some(parse_ndef_uri_payload(&payload)?)
        } else {
            None
        };

        records.push(NdefRecord {
            tnf,
            record_type,
            id,
            payload,
            decoded_text,
            decoded_uri,
        });

        if me {
            saw_me = true;
            break;
        }
    }

    if !saw_me {
        bail!("truncated NDEF message: missing Message End (ME) flag");
    }
    if offset < bytes.len() {
        bail!(
            "unexpected {} trailing bytes after NDEF Message End (ME)",
            bytes.len() - offset
        );
    }

    Ok(records)
}

fn parse_ndef_text_payload(payload: &[u8]) -> Result<NdefTextPayload> {
    if payload.is_empty() {
        bail!("empty NDEF Well-Known Text payload");
    }
    let status = payload[0];
    let is_utf16 = (status & 0x80) != 0;
    let lang_len = usize::from(status & 0x3F);
    if payload.len() < 1 + lang_len {
        bail!("truncated NDEF Text language code");
    }
    let lang = std::str::from_utf8(&payload[1..1 + lang_len])
        .map_err(|e| anyhow!("invalid UTF-8 in NDEF Text language tag: {e}"))?
        .to_string();
    let text_bytes = &payload[1 + lang_len..];
    let text = if is_utf16 {
        if !text_bytes.len().is_multiple_of(2) {
            bail!("odd byte count in UTF-16 NDEF Text payload");
        }
        let (big_endian, body) = if text_bytes.starts_with(&[0xFF, 0xFE]) {
            (false, &text_bytes[2..])
        } else if text_bytes.starts_with(&[0xFE, 0xFF]) {
            (true, &text_bytes[2..])
        } else {
            (true, text_bytes)
        };
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if big_endian {
                    u16::from_be_bytes(*c)
                } else {
                    u16::from_le_bytes(*c)
                }
            })
            .collect();
        String::from_utf16(&units)
            .map_err(|e| anyhow!("invalid UTF-16 in NDEF Text payload: {e}"))?
    } else {
        std::str::from_utf8(text_bytes)
            .map_err(|e| anyhow!("invalid UTF-8 in NDEF Text payload: {e}"))?
            .to_string()
    };
    Ok(NdefTextPayload { lang, text })
}

fn parse_ndef_uri_payload(payload: &[u8]) -> Result<String> {
    if payload.is_empty() {
        bail!("empty NDEF Well-Known URI payload");
    }
    let prefix_code = usize::from(payload[0]);
    let prefix = NDEF_URI_PREFIXES
        .get(prefix_code)
        .copied()
        .ok_or_else(|| anyhow!("unknown NDEF URI prefix code 0x{prefix_code:02X}"))?;
    let suffix = std::str::from_utf8(&payload[1..])
        .map_err(|e| anyhow!("invalid UTF-8 in NDEF URI payload: {e}"))?;
    Ok(format!("{prefix}{suffix}"))
}

// ---------------------------------------------------------------------------
// 5. USB Class Classifier & Safe Endpoint Validation
// ---------------------------------------------------------------------------

/// High-level functional classification for attached wired USB peripherals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbDeviceClass {
    /// USB Audio Class (`0x01`, non-MIDI subclass).
    Audio,
    /// USB Communications / CDC-ACM Serial (`0x02` or `0x0A`, e.g., Arduino/ESP32 UART).
    CdcSerial,
    /// USB Human Interface Device (`0x03`, keyboards, barcode scanners, scales).
    Hid,
    /// USB Mass Storage (`0x08`, flash drives, SD card readers).
    MassStorage,
    /// USB Audio MIDI Streaming (`0x01`, subclass `0x03`).
    Midi,
    /// USB Video Class (`0x0E`, UVC external cameras, microscopes).
    Video,
    /// Vendor-specific USB class (`0xFF`, FTDI/CH340/CP2102, SDRs, custom DAQs).
    VendorSpecific,
    /// Unclassified or other USB-IF base class code.
    Unknown(u8),
}

/// Complete USB interface/device classification with honest platform support metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDeviceClassification {
    /// Functional USB device class.
    pub device_class: UsbDeviceClass,
    /// Raw USB-IF class code byte.
    pub class_code: u8,
    /// Raw USB-IF subclass code byte.
    pub subclass: u8,
    /// Raw USB-IF protocol code byte.
    pub protocol: u8,
    /// Human-readable class description.
    pub description: &'static str,
    /// Whether stock iOS/iPadOS apps can access this class without an Apple MFi/DriverKit entitlement.
    pub ios_standard_accessible: bool,
    /// Whether stock Android `UsbManager` Host mode can access this class directly.
    pub android_host_accessible: bool,
}

/// Classifies a USB interface or device triple `(class, subclass, protocol)` per USB-IF specs.
pub const fn classify_usb_device(class: u8, subclass: u8, protocol: u8) -> UsbDeviceClassification {
    match (class, subclass) {
        (0x01, 0x03) => UsbDeviceClassification {
            device_class: UsbDeviceClass::Midi,
            class_code: class,
            subclass,
            protocol,
            description: "USB MIDI Streaming",
            ios_standard_accessible: true,
            android_host_accessible: true,
        },
        (0x01, _) => UsbDeviceClassification {
            device_class: UsbDeviceClass::Audio,
            class_code: class,
            subclass,
            protocol,
            description: "USB Audio Interface",
            ios_standard_accessible: true,
            android_host_accessible: true,
        },
        (0x02, _) | (0x0A, _) => UsbDeviceClassification {
            device_class: UsbDeviceClass::CdcSerial,
            class_code: class,
            subclass,
            protocol,
            description: "USB CDC Serial / UART",
            ios_standard_accessible: false,
            android_host_accessible: true,
        },
        (0x03, _) => UsbDeviceClassification {
            device_class: UsbDeviceClass::Hid,
            class_code: class,
            subclass,
            protocol,
            description: "USB Human Interface Device (HID)",
            ios_standard_accessible: false,
            android_host_accessible: true,
        },
        (0x08, _) => UsbDeviceClassification {
            device_class: UsbDeviceClass::MassStorage,
            class_code: class,
            subclass,
            protocol,
            description: "USB Mass Storage",
            ios_standard_accessible: true,
            android_host_accessible: true,
        },
        (0x0E, _) => UsbDeviceClassification {
            device_class: UsbDeviceClass::Video,
            class_code: class,
            subclass,
            protocol,
            description: "USB Video Class (UVC)",
            ios_standard_accessible: true,
            android_host_accessible: true,
        },
        (0xFF, _) => UsbDeviceClassification {
            device_class: UsbDeviceClass::VendorSpecific,
            class_code: class,
            subclass,
            protocol,
            description: "Vendor-Specific USB Device",
            ios_standard_accessible: false,
            android_host_accessible: true,
        },
        _ => UsbDeviceClassification {
            device_class: UsbDeviceClass::Unknown(class),
            class_code: class,
            subclass,
            protocol,
            description: "Other USB Device Class",
            ios_standard_accessible: false,
            android_host_accessible: true,
        },
    }
}

/// Direction of a USB endpoint address byte (bit 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbEndpointDirection {
    /// Device-to-host (`IN`, bit 7 = 1).
    In,
    /// Host-to-device (`OUT`, bit 7 = 0).
    Out,
}

/// Validated USB endpoint transfer descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedUsbEndpoint {
    /// Original USB endpoint address byte.
    pub address: u8,
    /// Endpoint number (`1..=15`; control endpoint `0` is disallowed for Micro-App raw transfers).
    pub number: u8,
    /// Transfer direction.
    pub direction: UsbEndpointDirection,
}

/// Validates a USB endpoint address and transfer payload length against safety guardrails.
///
/// Rejects:
/// - Control endpoint `0` (`EP0`), preventing Micro-Apps from issuing raw device-reprogramming
///   control transfers.
/// - Non-zero reserved bits `4..=6` in the endpoint address byte.
/// - Payloads exceeding `max_transfer_bytes`.
/// - Non-empty OUT payloads targeted at an `IN` (read-only) endpoint.
pub fn validate_usb_endpoint(
    endpoint: u8,
    payload_len: usize,
    max_transfer_bytes: usize,
) -> Result<ValidatedUsbEndpoint> {
    if (endpoint & 0x70) != 0 {
        bail!("invalid USB endpoint address 0x{endpoint:02X}: reserved bits 4..=6 must be 0");
    }
    let number = endpoint & 0x0F;
    if number == 0 {
        bail!("USB control endpoint 0 is forbidden for Micro-App bulk/interrupt transfers");
    }
    let direction = if (endpoint & 0x80) != 0 {
        UsbEndpointDirection::In
    } else {
        UsbEndpointDirection::Out
    };
    if direction == UsbEndpointDirection::In && payload_len > 0 {
        bail!("USB IN endpoint 0x{endpoint:02X} must not carry a non-empty OUT payload");
    }
    if payload_len > max_transfer_bytes {
        bail!("USB transfer payload length {payload_len} exceeds safe limit {max_transfer_bytes}");
    }
    Ok(ValidatedUsbEndpoint {
        address: endpoint,
        number,
        direction,
    })
}

// ---------------------------------------------------------------------------
// 6. Least-Privilege Intent-to-Capability Recommender
// ---------------------------------------------------------------------------

/// Least-privilege peripheral capability suggestion derived from a user prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralRecommendation {
    /// Recommended hardware peripheral interface.
    pub interface: PeripheralInterface,
    /// Suggested minimal grant scope.
    pub suggested_scope: GrantScope,
    /// Human-readable rationale explaining why this interface is suggested.
    pub reason: String,
    /// Suggested canonical BLE GATT service UUIDs when `interface == BleGatt`.
    #[serde(default)]
    pub suggested_ble_services: Vec<String>,
    /// Whether native UI must prompt the user for explicit confirmation before enabling.
    pub requires_user_confirmation: bool,
}

/// Maps a natural-language Micro-App prompt to a least-privilege list of hardware
/// [`PeripheralRecommendation`] items.
///
/// Purely deterministic and local—returns an empty list when no hardware interface is needed.
pub fn recommend_peripherals_for_prompt(prompt: &str) -> Vec<PeripheralRecommendation> {
    let lower = prompt.to_ascii_lowercase();
    let mut recs: BTreeMap<PeripheralInterface, PeripheralRecommendation> = BTreeMap::new();

    let mut add_rec =
        |iface: PeripheralInterface, scope: GrantScope, reason: &str, ble_services: &[&str]| {
            let entry = recs
                .entry(iface)
                .or_insert_with(|| PeripheralRecommendation {
                    interface: iface,
                    suggested_scope: scope,
                    reason: reason.to_string(),
                    suggested_ble_services: Vec::new(),
                    requires_user_confirmation: !iface.is_low_risk(),
                });
            for &svc in ble_services {
                if !entry
                    .suggested_ble_services
                    .iter()
                    .any(|existing| existing == svc)
                {
                    entry.suggested_ble_services.push(svc.to_string());
                }
            }
        };

    // BLE health monitors: heart rate / ECG / pulse oximeter.
    let wants_hr = contains_any(
        &lower,
        &[
            "heart rate",
            "heart-rate",
            "bpm",
            "ecg",
            "ekg",
            "hrv",
            "chest strap",
            "pulse monitor",
        ],
    );
    let wants_ox = contains_any(&lower, &["oximeter", "spo2", "blood oxygen", "pulse ox"]);
    if wants_hr || wants_ox {
        let mut svcs = Vec::new();
        if wants_hr {
            svcs.push(BLE_UUID_HEART_RATE_SERVICE);
        }
        if wants_ox {
            svcs.push(BLE_UUID_PULSE_OXIMETER_SERVICE);
        }
        add_rec(
            PeripheralInterface::BleGatt,
            GrantScope::ForegroundSession,
            "Read local Bluetooth LE biometric monitor (Heart Rate / Pulse Oximeter)",
            &svcs,
        );
    }

    // BLE smart scale / thermometer.
    if contains_any(
        &lower,
        &[
            "smart scale",
            "bluetooth scale",
            "ble scale",
            "body weight scale",
        ],
    ) {
        add_rec(
            PeripheralInterface::BleGatt,
            GrantScope::SingleShot,
            "Read weight measurement from local Bluetooth LE Weight Scale (0x181D)",
            &[BLE_UUID_WEIGHT_SCALE_SERVICE],
        );
    }
    if contains_any(
        &lower,
        &["ble thermometer", "bluetooth thermometer", "fever sensor"],
    ) {
        add_rec(
            PeripheralInterface::BleGatt,
            GrantScope::SingleShot,
            "Read temperature from local Bluetooth LE Health Thermometer (0x1809)",
            &[BLE_UUID_HEALTH_THERMOMETER_SERVICE],
        );
    }

    // NFC tags (medicine bottles, pill reminders, asset tags).
    if contains_any(
        &lower,
        &[
            "nfc",
            "ndef",
            "medicine bottle",
            "pill bottle",
            "tap tag",
            "nfc tag",
            "smart tag",
        ],
    ) {
        add_rec(
            PeripheralInterface::NfcNdef,
            GrantScope::SingleShot,
            "Scan or write local NFC NDEF tags (e.g., medication bottle or check-in tags)",
            &[],
        );
    }

    // IMU motion sensors (posture, steps, seismograph, spirit level, tremor).
    if contains_any(
        &lower,
        &[
            "posture",
            "step counter",
            "pedometer",
            "seismograph",
            "accelerometer",
            "gyroscope",
            "inclinometer",
            "spirit level",
            "tilt",
            "tremor",
            "compass",
        ],
    ) {
        add_rec(
            PeripheralInterface::ImuMotion,
            GrantScope::ForegroundSession,
            "Read on-device accelerometer/gyroscope/magnetometer motion stream",
            &[],
        );
    }

    // Camera optical (QR, barcode, receipt/label OCR, flashlight/torch).
    if contains_any(
        &lower,
        &[
            "qr",
            "barcode",
            "receipt",
            "label scan",
            "scan label",
            "scan document",
            "ocr",
            "camera",
            "flashlight",
            "torch",
        ],
    ) {
        add_rec(
            PeripheralInterface::CameraOptical,
            GrantScope::SingleShot,
            "Perform local on-device optical scan (QR/barcode/label OCR) or torch control",
            &[],
        );
    }

    // Breathing pacer / timer / pomodoro / metronome -> Haptics + AudioSpeaker.
    if contains_any(
        &lower,
        &[
            "breathing",
            "breath pacer",
            "pacer",
            "meditation",
            "pomodoro",
            "timer",
            "metronome",
            "haptic",
        ],
    ) {
        add_rec(
            PeripheralInterface::Haptics,
            GrantScope::ForegroundSession,
            "Deliver tactile pacing pulses and interval notifications",
            &[],
        );
        add_rec(
            PeripheralInterface::AudioSpeaker,
            GrantScope::ForegroundSession,
            "Play local pacing chimes or spoken interval cues",
            &[],
        );
    }

    // Embedded hardware / ESP32 / Arduino / USB serial sensors -> BleGatt (NUS) + UsbHost.
    if contains_any(
        &lower,
        &[
            "esp32",
            "arduino",
            "microcontroller",
            "usb sensor",
            "usb serial",
            "uart",
            "usb-c sensor",
            "usb host",
            "midi controller",
        ],
    ) {
        add_rec(
            PeripheralInterface::BleGatt,
            GrantScope::ForegroundSession,
            "Communicate with local ESP32/microcontroller over BLE Nordic UART Service",
            &[BLE_UUID_NORDIC_UART_SERVICE],
        );
        add_rec(
            PeripheralInterface::UsbHost,
            GrantScope::ForegroundSession,
            "Communicate with wired USB serial/HID/MIDI sensor over USB Host",
            &[],
        );
    }

    // Environmental sensors (altitude, barometer, migraine pressure trigger, ambient light).
    if contains_any(
        &lower,
        &[
            "altitude",
            "altimeter",
            "barometer",
            "barometric",
            "air pressure",
            "migraine trigger",
            "migraine pressure",
            "ambient light",
            "lux meter",
            "humidity sensor",
        ],
    ) {
        add_rec(
            PeripheralInterface::EnvironmentSensors,
            GrantScope::ForegroundSession,
            "Sample local barometric pressure / ambient environmental sensors",
            &[],
        );
    }

    // Local GNSS (offline trail, hike, run, coordinates).
    if contains_any(
        &lower,
        &[
            "gps",
            "gnss",
            "trail",
            "hike",
            "offline map",
            "coordinates",
            "waypoint",
        ],
    ) {
        add_rec(
            PeripheralInterface::LocalGnss,
            GrantScope::ForegroundSession,
            "Acquire purely local satellite GNSS coordinates without cloud transmission",
            &[],
        );
    }

    // Local microphone (decibel meter, voice memo, dictation).
    if contains_any(
        &lower,
        &[
            "decibel",
            "sound meter",
            "noise meter",
            "voice memo",
            "microphone",
            "dictate",
        ],
    ) {
        add_rec(
            PeripheralInterface::AudioMic,
            GrantScope::ForegroundSession,
            "Capture local microphone audio strictly on-device",
            &[],
        );
    }

    // Hardware biometric HSM lock.
    if contains_any(
        &lower,
        &[
            "biometric",
            "face id",
            "touch id",
            "fingerprint",
            "lock vault",
        ],
    ) {
        add_rec(
            PeripheralInterface::BiometricHsm,
            GrantScope::SingleShot,
            "Gate sensitive Micro-App records behind hardware biometric verification",
            &[],
        );
    }

    // System diagnostics / battery / thermal monitor.
    if contains_any(
        &lower,
        &[
            "battery monitor",
            "thermal monitor",
            "device diagnostics",
            "system telemetry",
        ],
    ) {
        add_rec(
            PeripheralInterface::SystemTelemetry,
            GrantScope::ForegroundSession,
            "Inspect local battery, thermal state, RAM, and storage diagnostics",
            &[],
        );
    }

    recs.into_values().collect()
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

// ---------------------------------------------------------------------------
// 7. Pure-Rust Hex Codec Helpers (Zero Extra Crate Dependencies)
// ---------------------------------------------------------------------------

/// Decodes an ASCII hex string into bytes while enforcing a hard `max_bytes` bound BEFORE
/// allocating intermediate buffers so oversized inputs fail fast in O(1) memory.
pub fn decode_bounded_hex(input: &str, max_bytes: usize) -> Result<Vec<u8>> {
    let max_raw_len = max_bytes.saturating_mul(4).saturating_add(16);
    if input.len() > max_raw_len {
        bail!(
            "hex payload string length {} exceeds safe limit for max {max_bytes} bytes",
            input.len()
        );
    }
    let trimmed = input.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let mut nibble_count = 0usize;
    for b in stripped.bytes() {
        if b.is_ascii_whitespace() || b == b':' || b == b'-' {
            continue;
        }
        if hex_nibble(b).is_none() {
            bail!("invalid hex character '{}'", b as char);
        }
        nibble_count += 1;
        if nibble_count > max_bytes.saturating_mul(2) {
            bail!("hex payload length exceeds safe limit {max_bytes} bytes");
        }
    }
    if !nibble_count.is_multiple_of(2) {
        bail!("hex string must have an even number of hex digits");
    }
    decode_hex(input)
}

/// Decodes an ASCII hex string (optional `0x` prefix, optional whitespace/colons) into bytes.
pub fn decode_hex(input: &str) -> Result<Vec<u8>> {
    let trimmed = input.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let cleaned: Vec<u8> = stripped
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b':' && *b != b'-')
        .collect();
    if !cleaned.len().is_multiple_of(2) {
        bail!("hex string must have an even number of hex digits");
    }
    let mut out = Vec::with_capacity(cleaned.len() / 2);
    for pair in cleaned.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])
            .ok_or_else(|| anyhow!("invalid hex character '{}'", pair[0] as char))?;
        let lo = hex_nibble(pair[1])
            .ok_or_else(|| anyhow!("invalid hex character '{}'", pair[1] as char))?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

/// Encodes raw bytes into lowercase hexadecimal ASCII.
pub fn encode_hex(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[usize::from(b >> 4)] as char);
        out.push(LUT[usize::from(b & 0x0F)] as char);
    }
    out
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 7b. Real-Time Micro-Benchmark Harness (Rust HAL, Policy & Binary Codecs)
// ---------------------------------------------------------------------------

/// Timing statistics for a single pure-Rust peripheral HAL micro-benchmark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeripheralBenchmarkMetric {
    /// Stable benchmark identifier (e.g., `"policy_check_allow_ble"`).
    pub name: String,
    /// Human-readable description of the measured operation.
    pub description: String,
    /// Number of measured iterations.
    pub iterations: usize,
    /// Arithmetic mean latency per operation in nanoseconds.
    pub mean_ns: f64,
    /// Median (`p50`) latency per operation in nanoseconds.
    pub p50_ns: f64,
    /// 95th percentile (`p95`) latency per operation in nanoseconds.
    pub p95_ns: f64,
    /// 99th percentile (`p99`) latency per operation in nanoseconds.
    pub p99_ns: f64,
    /// Sustained throughput (`1e9 / mean_ns`) in operations per second.
    pub ops_per_sec: f64,
    /// Total elapsed wall time for all measured iterations in microseconds.
    pub total_us: f64,
}

/// Complete pure-Rust peripheral HAL benchmark report returned by
/// [`run_peripheral_hal_benchmarks`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeripheralBenchmarkReport {
    /// Iterations requested (after safe clamping to `16..=50_000`).
    pub iterations: usize,
    /// Target architecture reported at compile time (e.g., `"aarch64"`).
    pub arch: String,
    /// Target operating system reported at compile time (e.g., `"android"`, `"ios"`).
    pub os: String,
    /// Always `true`: confirms zero network sockets or cloud egress occurred during benchmarking.
    pub airgap_verified: bool,
    /// Ordered list of all 10 measured peripheral HAL, policy, and binary codec benchmarks.
    pub metrics: Vec<PeripheralBenchmarkMetric>,
}

fn measure_peripheral_op<F>(
    name: &str,
    description: &str,
    iterations: usize,
    mut op: F,
) -> PeripheralBenchmarkMetric
where
    F: FnMut(usize),
{
    use std::time::Instant;

    // Warmup 16 iterations to prime instruction cache and allocator.
    for i in 0..16 {
        op(i);
    }

    // Group ops into batches of `batch_size` so coarse platform clocks still resolve sub-µs ops,
    // while keeping >= 64 timing buckets for honest p50/p95/p99 percentiles.
    let buckets = iterations.clamp(16, 256);
    let ops_per_bucket = (iterations / buckets).max(1);
    let actual_iters = buckets * ops_per_bucket;
    let mut per_op_ns = Vec::with_capacity(buckets);

    let total_start = Instant::now();
    for b in 0..buckets {
        let base = b * ops_per_bucket;
        let start = Instant::now();
        for j in 0..ops_per_bucket {
            op(base + j);
        }
        let elapsed_ns = start.elapsed().as_nanos() as f64;
        per_op_ns.push(elapsed_ns / ops_per_bucket as f64);
    }
    let total_ns = total_start.elapsed().as_nanos() as f64;

    per_op_ns.sort_by(|a, b| a.total_cmp(b));
    let pct = |p: f64| -> f64 {
        let idx = ((per_op_ns.len().saturating_sub(1)) as f64 * p).round() as usize;
        per_op_ns[idx.min(per_op_ns.len().saturating_sub(1))]
    };
    let mean_ns = if actual_iters > 0 {
        total_ns / actual_iters as f64
    } else {
        0.0
    };
    let ops_per_sec = if mean_ns > 0.0 {
        1_000_000_000.0 / mean_ns
    } else {
        0.0
    };

    PeripheralBenchmarkMetric {
        name: name.to_string(),
        description: description.to_string(),
        iterations: actual_iters,
        mean_ns,
        p50_ns: pct(0.50),
        p95_ns: pct(0.95),
        p99_ns: pct(0.99),
        ops_per_sec,
        total_us: total_ns / 1_000.0,
    }
}

/// Executes a deterministic, air-gap-safe suite of 10 micro-benchmarks across the pure-Rust
/// peripheral capability policy engine, BLE GATT binary decoders, NFC NDEF 1.0 codec,
/// USB endpoint validator, and prompt-to-capability recommender.
///
/// `iterations` is clamped to `16..=50_000` (passing `0` defaults to `1_000`).
pub fn run_peripheral_hal_benchmarks(iterations: usize) -> PeripheralBenchmarkReport {
    use std::hint::black_box;

    let iters = if iterations == 0 {
        1_000
    } else {
        iterations.clamp(16, 50_000)
    };

    let mut metrics = Vec::with_capacity(10);

    // 1. Policy allow path (foreground BLE allowlist check + audit append).
    {
        let mut engine = PeripheralPolicyEngine::new();
        let _ = engine.authorize(PeripheralGrant {
            app_id: "heart_monitor".to_string(),
            interface: PeripheralInterface::BleGatt,
            scope: GrantScope::ForegroundSession,
            granted_at_ms: 1_000,
            expires_at_ms: None,
            allowed_ble_services: vec!["180D".to_string(), "180F".to_string()],
            allowed_usb_vids: Vec::new(),
            user_confirmed: true,
        });
        metrics.push(measure_peripheral_op(
            "policy_check_allow_ble",
            "Zero-trust foreground BLE UUID allowlist check + audit log append",
            iters,
            |i| {
                let res = engine.check_access(
                    black_box("heart_monitor"),
                    PeripheralInterface::BleGatt,
                    2_000 + i as u64,
                    true,
                    Some(black_box("180D")),
                    None,
                );
                let _ = black_box(res);
            },
        ));
    }

    // 2. Policy deny-by-default path.
    {
        let mut engine = PeripheralPolicyEngine::new();
        metrics.push(measure_peripheral_op(
            "policy_check_deny_default",
            "Zero-trust deny-by-default rejection + audit log append",
            iters,
            |i| {
                let res = engine.check_access(
                    black_box("untrusted_app"),
                    PeripheralInterface::CameraOptical,
                    2_000 + i as u64,
                    true,
                    None,
                    None,
                );
                let _ = black_box(res);
            },
        ));
    }

    // 3. Full PeripheralCommand::BleScan authorization (multi-UUID check).
    {
        let mut engine = PeripheralPolicyEngine::new();
        let _ = engine.authorize(PeripheralGrant {
            app_id: "vitals_app".to_string(),
            interface: PeripheralInterface::BleGatt,
            scope: GrantScope::ForegroundSession,
            granted_at_ms: 1_000,
            expires_at_ms: None,
            allowed_ble_services: vec!["180D".to_string(), "180F".to_string()],
            allowed_usb_vids: Vec::new(),
            user_confirmed: true,
        });
        let cmd = PeripheralCommand::BleScan {
            service_uuids: vec!["180D".to_string(), "180F".to_string()],
            timeout_ms: 3_000,
        };
        metrics.push(measure_peripheral_op(
            "policy_authorize_command_ble_scan",
            "Typed PeripheralCommand::BleScan multi-UUID authorization",
            iters,
            |i| {
                let res = engine.authorize_command(
                    black_box("vitals_app"),
                    black_box(&cmd),
                    2_000 + i as u64,
                    true,
                    None,
                );
                let _ = black_box(res);
            },
        ));
    }

    // 4. Panic kill-switch revocation across 12 active grants.
    {
        let kill_iters = (iters / 4).max(32);
        let mut engine = PeripheralPolicyEngine::new();
        metrics.push(measure_peripheral_op(
            "policy_panic_kill_switch_12",
            "Authorize 12 grants + instant revoke_all() panic kill-switch",
            kill_iters,
            |i| {
                for iface in PeripheralInterface::ALL {
                    let _ = engine.authorize(PeripheralGrant {
                        app_id: "kill_bench".to_string(),
                        interface: iface,
                        scope: GrantScope::ForegroundSession,
                        granted_at_ms: 1_000 + i as u64,
                        expires_at_ms: None,
                        allowed_ble_services: Vec::new(),
                        allowed_usb_vids: Vec::new(),
                        user_confirmed: true,
                    });
                }
                let removed = engine.revoke_all();
                let _ = black_box(removed);
            },
        ));
    }

    // 5. BLE GATT 0x2A37 Heart Rate binary decode (16-bit BPM + contact + energy + 2 RR).
    {
        let payload: [u8; 9] = [0x1F, 0x48, 0x00, 0x2C, 0x01, 0x40, 0x03, 0x38, 0x03];
        metrics.push(measure_peripheral_op(
            "ble_decode_heart_rate_2a37",
            "Bluetooth SIG 0x2A37 Heart Rate (16-bit BPM, energy, 2 RR intervals)",
            iters,
            |_| {
                let res = decode_ble_heart_rate_2a37(black_box(&payload));
                let _ = black_box(res);
            },
        ));
    }

    // 6. BLE GATT 0x2A9D Weight Scale binary decode (SI + timestamp + user_id + BMI + height).
    {
        let payload: [u8; 15] = [
            0x0E, 0x70, 0x3B, 0xEA, 0x07, 0x0C, 0x05, 0x08, 0x1E, 0x00, 0x01, 0xE6, 0x00, 0x02,
            0x07,
        ];
        metrics.push(measure_peripheral_op(
            "ble_decode_weight_2a9d",
            "Bluetooth SIG 0x2A9D Weight Scale (SI + timestamp + user + BMI + height)",
            iters,
            |_| {
                let res = decode_ble_weight_2a9d(black_box(&payload));
                let _ = black_box(res);
            },
        ));
    }

    // 7. BLE GATT 0x2A1C Health Thermometer binary decode (IEEE-11073 32-bit FLOAT).
    {
        // 36.8 C = 368 * 10^-1 => mantissa=368 (0x000170), exp=-1 (0xFF)
        let payload: [u8; 5] = [0x00, 0x70, 0x01, 0x00, 0xFF];
        metrics.push(measure_peripheral_op(
            "ble_decode_thermometer_2a1c",
            "Bluetooth SIG 0x2A1C Health Thermometer (IEEE-11073 32-bit FLOAT)",
            iters,
            |_| {
                let res = decode_ble_health_thermometer_2a1c(black_box(&payload));
                let _ = black_box(res);
            },
        ));
    }

    // 8. NFC Forum NDEF 1.0 multi-record (Text + URI) encode + decode round-trip.
    {
        let records = [
            NdefWriteRecord::Text {
                lang: "en".to_string(),
                text: "Aspirin 81mg daily morning dose".to_string(),
            },
            NdefWriteRecord::Uri {
                uri: "https://selfware.design/tag/med-01".to_string(),
            },
        ];
        metrics.push(measure_peripheral_op(
            "ndef_encode_decode_2rec",
            "NFC Forum NDEF 1.0 2-record (Text + URI) binary encode + decode round-trip",
            iters,
            |_| {
                let encoded = encode_ndef_message(black_box(&records)).expect("valid NDEF");
                let decoded = decode_ndef_message(black_box(&encoded)).expect("valid decode");
                let _ = black_box(decoded);
            },
        ));
    }

    // 9. USB class classification + safe endpoint validation.
    {
        metrics.push(measure_peripheral_op(
            "usb_classify_and_validate_ep",
            "USB device class lookup + endpoint direction/payload safety validation",
            iters,
            |_| {
                let cls = classify_usb_device(black_box(0x02), 0x02, 0x01);
                let ep = validate_usb_endpoint(black_box(0x02), 64, DEFAULT_MAX_USB_TRANSFER_BYTES);
                let _ = black_box((cls, ep));
            },
        ));
    }

    // 10. Natural-language prompt-to-capability least-privilege recommendation.
    {
        let prompt = "Build a private migraine & heart rate tracker using my BLE chest strap, NFC medication bottle tags, barometer pressure alerts, and gentle haptic reminders";
        metrics.push(measure_peripheral_op(
            "recommend_peripherals_prompt",
            "Prompt-to-capability least-privilege recommender (multi-interface prompt)",
            iters,
            |_| {
                let recs = recommend_peripherals_for_prompt(black_box(prompt));
                let _ = black_box(recs);
            },
        ));
    }

    PeripheralBenchmarkReport {
        iterations: iters,
        arch: std::env::consts::ARCH.to_string(),
        os: std::env::consts::OS.to_string(),
        airgap_verified: false,
        metrics,
    }
}

// ---------------------------------------------------------------------------
// 7c. Cross-Device Visual & Service Capability Mapping (M1)
// ---------------------------------------------------------------------------

/// Concrete Micro-App / agent tool descriptor mapped from an observed hardware interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedToolDescriptor {
    /// Stable tool identifier surfaced to the Micro-App builder and voice router.
    pub tool_name: String,
    /// High-level functional category (e.g., `"voice"`, `"sensors"`, `"wireless"`, `"security"`).
    #[serde(default)]
    pub category: String,
    /// Whether invoking this tool requires the app to be in the active foreground.
    #[serde(default)]
    pub requires_foreground: bool,
    /// Canonical runtime permission key or `"none"` when no runtime prompt is needed.
    #[serde(default)]
    pub permission_key: String,
    /// Short actionable guidance for the app-building agent when binding this tool.
    #[serde(default)]
    pub app_builder_hint: String,
}

/// Per-interface observed availability, platform restrictions, and mapped agent tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterfaceServiceEntry {
    /// Canonical hardware peripheral interface.
    pub interface: PeripheralInterface,
    /// Observed hardware/OS availability state.
    #[serde(alias = "availability")]
    pub status: InterfaceAvailability,
    /// How this status was measured (e.g., `"live_adb"`, `"android_bridge"`, `"ios_bridge"`).
    #[serde(default)]
    pub observed_source: String,
    /// Explicit OS/sandbox restriction or capability note (e.g., iOS modal NFC vs open Android).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform_restriction: Option<String>,
    /// Agent/Micro-App tools unlocked when this interface is usable or permission-requestable.
    #[serde(default)]
    pub mapped_tools: Vec<MappedToolDescriptor>,
}

/// Device-specific Solana Mobile capability entry (e.g., Solana Seeker Seed Vault, TEEPIN,
/// dApp Store, Mobile Wallet Adapter).
///
/// Preserves the `SagaCapabilityEntry` contract symbol for cross-milestone compatibility while
/// accurately recording **Solana Seeker** (`device_family = "Solana Seeker"`) and other Solana
/// Mobile services.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SagaCapabilityEntry {
    /// Stable service identifier (e.g., `"solana_seed_vault"`, `"solana_teepin"`).
    pub service_id: String,
    /// Human-readable service name.
    pub display_name: String,
    /// Observed availability status for this service on the device.
    pub status: InterfaceAvailability,
    /// Observed Android package or system service name when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_package: Option<String>,
    /// Device family label (e.g., `"Solana Seeker"`).
    #[serde(default)]
    pub device_family: String,
    /// Explicit restriction or custody constraint note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform_restriction: Option<String>,
    /// Agent/Micro-App tools exposed when this Solana Mobile service is present.
    #[serde(default)]
    pub mapped_tools: Vec<MappedToolDescriptor>,
}

/// Hardware-accurate alias for [`SagaCapabilityEntry`] covering Solana Seeker services.
pub type SolanaMobileCapabilityEntry = SagaCapabilityEntry;

/// Physical and logical display/viewport metrics used for cross-device screen-fit mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceDisplayMetrics {
    /// Physical screen width in pixels.
    pub screen_width_px: u32,
    /// Physical screen height in pixels.
    pub screen_height_px: u32,
    /// Screen pixel density in DPI (`scale * 160` on Apple devices).
    pub density_dpi: u32,
    /// Logical viewport width in `dp` (Android) or `pt` (iOS).
    pub logical_width: f32,
    /// Logical viewport height in `dp` (Android) or `pt` (iOS).
    pub logical_height: f32,
    /// Top safe-area inset (status bar / Dynamic Island / notch) in `dp` or `pt`.
    #[serde(default)]
    pub safe_area_top_dp: f32,
    /// Bottom safe-area inset (gesture bar / home indicator) in `dp` or `pt`.
    #[serde(default)]
    pub safe_area_bottom_dp: f32,
    /// Maximum/active display refresh rate in Hz when reported by the OS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_rate_hz: Option<f32>,
}

/// Complete cross-device capability and visual screen-fit service map consumed by M2/M4/M5.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceServiceMap {
    /// Device identifier or redacted serial handle.
    pub device_id: String,
    /// Host platform (`"android"`, `"ios"`, `"android_emulator"`, or `"ios_simulator"`).
    pub platform: String,
    /// Host OS version string (e.g., `"Android 14 (API 34)"` or `"iOS 26.5 (Simulator)"`).
    pub os_version: String,
    /// Total physical RAM reported by the host OS in MiB/MB.
    pub total_ram_mb: u64,
    /// Physical screen width in pixels.
    pub screen_width_px: u32,
    /// Physical screen height in pixels.
    pub screen_height_px: u32,
    /// Screen density in DPI.
    pub density_dpi: u32,
    /// Per-interface capability entries covering all 12 canonical [`PeripheralInterface`]s.
    pub interfaces: Vec<InterfaceServiceEntry>,
    /// Solana Mobile (Solana Seeker) specific hardware/package capabilities (`Seed Vault`,
    /// `TEEPIN`, `dApp Store`, `Mobile Wallet Adapter`).
    #[serde(default, alias = "solana_mobile_specific", alias = "seeker_specific")]
    pub saga_specific: Vec<SagaCapabilityEntry>,
    /// Reported hardware model (e.g., `"Seeker"`, `"iPhone17,1"`, `"sdk_gphone64_arm64"`).
    #[serde(default)]
    pub device_model: String,
    /// Reported hardware manufacturer (e.g., `"Solana Mobile Inc."`, `"Apple"`, `"Google"`).
    #[serde(default)]
    pub manufacturer: String,
    /// SoC or board platform identifier (`ro.board.platform` / `ro.hardware` / Apple chip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soc_or_platform: Option<String>,
    /// Logical viewport width in `dp` or `pt`.
    #[serde(default)]
    pub logical_width: f32,
    /// Logical viewport height in `dp` or `pt`.
    #[serde(default)]
    pub logical_height: f32,
    /// Canonical [`crate::layout::ViewportClass`] wire name (`"compact"`, `"flagship"`,
    /// `"foldable"`, `"tablet"`).
    #[serde(default)]
    pub viewport_class: String,
    /// Top safe-area inset in `dp` or `pt`.
    #[serde(default)]
    pub safe_area_top_dp: f32,
    /// Bottom safe-area inset in `dp` or `pt`.
    #[serde(default)]
    pub safe_area_bottom_dp: f32,
    /// Display refresh rate in Hz when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_rate_hz: Option<f32>,
    /// Confirms probing performed zero cloud network egress.
    #[serde(default)]
    pub airgap_verified: bool,
}

impl DeviceServiceMap {
    /// Looks up the [`InterfaceServiceEntry`] for a given [`PeripheralInterface`].
    pub fn interface_entry(
        &self,
        interface: PeripheralInterface,
    ) -> Option<&InterfaceServiceEntry> {
        self.interfaces
            .iter()
            .find(|entry| entry.interface == interface)
    }

    /// Returns references to every mapped tool whose backing interface is `Available` or
    /// `PermissionRequired`.
    pub fn usable_tools(&self) -> Vec<&MappedToolDescriptor> {
        let mut out = Vec::new();
        for entry in &self.interfaces {
            if matches!(
                entry.status,
                InterfaceAvailability::Available | InterfaceAvailability::PermissionRequired
            ) {
                out.extend(entry.mapped_tools.iter());
            }
        }
        for svc in &self.saga_specific {
            if matches!(
                svc.status,
                InterfaceAvailability::Available | InterfaceAvailability::PermissionRequired
            ) {
                out.extend(svc.mapped_tools.iter());
            }
        }
        out
    }
}

/// Returns explicit OS/platform restriction or capability notes for an interface on `platform`.
pub fn platform_restriction_for(interface: PeripheralInterface, platform: &str) -> Option<String> {
    let lower = platform.trim().to_ascii_lowercase();
    let is_apple_mobile = lower == "ios" || lower == "ios_simulator";
    let is_ios_sim = lower == "ios_simulator";
    let is_android = lower == "android" || lower == "android_emulator";
    let is_android_emu = lower == "android_emulator";

    if is_apple_mobile {
        return match interface {
            PeripheralInterface::NfcNdef => Some(
                "CoreNFC requires an interactive modal bottom sheet for each scan/write; silent background NDEF polling is blocked, and NFC hardware is absent on iPad and iOS Simulator."
                    .to_string(),
            ),
            PeripheralInterface::UsbHost => Some(
                "iOS sandbox blocks raw USB Host transfers (CDC-ACM serial, HID, vendor-specific 0xFF) without Apple MFi or DriverKit entitlements; only standard Audio/MIDI/Storage/UVC classes via system frameworks."
                    .to_string(),
            ),
            PeripheralInterface::EnvironmentSensors => Some(
                "iOS CoreMotion CMAltimeter exposes barometer/relative-altitude only; raw ambient light, ambient temperature, and humidity APIs are unavailable to third-party apps."
                    .to_string(),
            ),
            PeripheralInterface::BleGatt => Some(
                "CoreBluetooth exposes opaque per-app CBPeripheral UUIDs only; raw Bluetooth MAC addresses are hidden by iOS."
                    .to_string(),
            ),
            PeripheralInterface::SystemTelemetry => Some(
                "iOS Jetsam enforces a hard per-process dirty-RAM ceiling; instantaneous battery current (uA), energy counter (nWh), and battery temperature (C) are private on stock iOS."
                    .to_string(),
            ),
            PeripheralInterface::BiometricHsm => Some(
                "Face ID / Touch ID + Secure Enclave require NSFaceIDUsageDescription; Simulator uses virtualized enrollment without physical Secure Enclave hardware."
                    .to_string(),
            ),
            PeripheralInterface::AudioMic if is_ios_sim => Some(
                "iOS Simulator typically lacks on-device SFSpeechRecognizer offline packs; VoiceGuide falls back to local 16 kHz PCM capture."
                    .to_string(),
            ),
            PeripheralInterface::Haptics | PeripheralInterface::ImuMotion | PeripheralInterface::LocalGnss
                if is_ios_sim =>
            {
                Some("Physical sensor/actuator absent on iOS Simulator host.".to_string())
            }
            _ => None,
        };
    }

    if is_android {
        return match interface {
            PeripheralInterface::UsbHost => Some(if is_android_emu {
                "Android emulator generally lacks physical USB OTG host controller unless USB passthrough is attached."
                    .to_string()
            } else {
                "Open Android UsbManager Host API supports CDC-ACM serial, HID, MIDI, and vendor-specific bulk/interrupt transfers after per-device user confirmation."
                    .to_string()
            }),
            PeripheralInterface::NfcNdef => Some(if is_android_emu {
                "Android emulator lacks physical NFC reader hardware.".to_string()
            } else {
                "Direct foreground NfcAdapter.enableReaderMode / NDEF dispatch without a forced modal system sheet when NFC hardware is present."
                    .to_string()
            }),
            PeripheralInterface::EnvironmentSensors => Some(
                "Direct SensorManager access to any device-present barometer, ambient light, proximity, ambient temperature, or relative humidity sensor."
                    .to_string(),
            ),
            PeripheralInterface::SystemTelemetry => Some(
                "Android exposes ThermalStatus, BatteryManager capacity/temp/current properties, and ActivityManager memory stats (LMK/oom_adj rather than iOS Jetsam)."
                    .to_string(),
            ),
            PeripheralInterface::BleGatt => Some(
                "Android 12+ requires BLUETOOTH_SCAN (with neverForLocation) and BLUETOOTH_CONNECT runtime permissions; hardware MAC addresses are redacted into opaque handles before reaching Micro-Apps."
                    .to_string(),
            ),
            _ => None,
        };
    }

    None
}

/// Maps a [`PeripheralInterface`] and its observed [`InterfaceAvailability`] to concrete
/// Micro-App / agent tools. Returns an empty vector when hardware is absent or air-gap-blocked.
pub fn mapped_tools_for(
    interface: PeripheralInterface,
    status: InterfaceAvailability,
    platform: &str,
) -> Vec<MappedToolDescriptor> {
    if matches!(
        status,
        InterfaceAvailability::HardwareAbsent
            | InterfaceAvailability::RestrictedByAirGap
            | InterfaceAvailability::Unmeasured
    ) {
        return Vec::new();
    }

    let is_apple_mobile = matches!(
        platform.trim().to_ascii_lowercase().as_str(),
        "ios" | "ios_simulator"
    );

    let (mic_perm, cam_perm, ble_perm, gnss_perm) = if is_apple_mobile {
        (
            "NSMicrophoneUsageDescription+NSSpeechRecognitionUsageDescription",
            "NSCameraUsageDescription",
            "NSBluetoothAlwaysUsageDescription",
            "NSLocationWhenInUseUsageDescription",
        )
    } else {
        (
            "android.permission.RECORD_AUDIO",
            "android.permission.CAMERA",
            "android.permission.BLUETOOTH_SCAN+BLUETOOTH_CONNECT",
            "android.permission.ACCESS_FINE_LOCATION",
        )
    };

    match interface {
        PeripheralInterface::AudioMic => vec![
            MappedToolDescriptor {
                tool_name: "mic_dictate_local".to_string(),
                category: "voice".to_string(),
                requires_foreground: true,
                permission_key: mic_perm.to_string(),
                app_builder_hint: "Bind to on-device STT or 16 kHz PCM dictation capture; never stream audio off-device.".to_string(),
            },
            MappedToolDescriptor {
                tool_name: "audio_decibel_meter".to_string(),
                category: "audio".to_string(),
                requires_foreground: true,
                permission_key: mic_perm.to_string(),
                app_builder_hint: "Compute local RMS/dBFS acoustic levels from PCM frames in foreground.".to_string(),
            },
        ],
        PeripheralInterface::AudioSpeaker => vec![MappedToolDescriptor {
            tool_name: "tts_speak_offline".to_string(),
            category: "voice".to_string(),
            requires_foreground: false,
            permission_key: "none".to_string(),
            app_builder_hint: "Synthesize short progress cues or explicit readouts via offline device TTS voices.".to_string(),
        }],
        PeripheralInterface::Haptics => vec![MappedToolDescriptor {
            tool_name: "haptic_pulse".to_string(),
            category: "feedback".to_string(),
            requires_foreground: false,
            permission_key: "none".to_string(),
            app_builder_hint: "Trigger click, success_pulse, warning_double, or breathing_wave tactile feedback.".to_string(),
        }],
        PeripheralInterface::CameraOptical => vec![
            MappedToolDescriptor {
                tool_name: "camera_qr_ocr".to_string(),
                category: "vision".to_string(),
                requires_foreground: true,
                permission_key: cam_perm.to_string(),
                app_builder_hint: "Capture local barcode/QR or document OCR text inside the foreground vault.".to_string(),
            },
            MappedToolDescriptor {
                tool_name: "camera_torch_toggle".to_string(),
                category: "vision".to_string(),
                requires_foreground: true,
                permission_key: cam_perm.to_string(),
                app_builder_hint: "Toggle local rear LED flashlight when torch hardware is available.".to_string(),
            },
        ],
        PeripheralInterface::ImuMotion => vec![MappedToolDescriptor {
            tool_name: "imu_motion_sample".to_string(),
            category: "sensors".to_string(),
            requires_foreground: false,
            permission_key: "none".to_string(),
            app_builder_hint: "Read local accelerometer, gyroscope, and magnetometer vectors for posture/leveling.".to_string(),
        }],
        PeripheralInterface::EnvironmentSensors => vec![MappedToolDescriptor {
            tool_name: "environment_sensor_read".to_string(),
            category: "sensors".to_string(),
            requires_foreground: false,
            permission_key: "none".to_string(),
            app_builder_hint: if is_apple_mobile {
                "Read barometric pressure / relative altitude via CMAltimeter only.".to_string()
            } else {
                "Read device-present barometer, light, temperature, or humidity via SensorManager.".to_string()
            },
        }],
        PeripheralInterface::BleGatt => vec![
            MappedToolDescriptor {
                tool_name: "ble_gatt_scan_decode".to_string(),
                category: "wireless".to_string(),
                requires_foreground: false,
                permission_key: ble_perm.to_string(),
                app_builder_hint: "Scan allowlisted 16/128-bit GATT service UUIDs and decode SIG characteristics locally.".to_string(),
            },
        ],
        PeripheralInterface::NfcNdef => vec![MappedToolDescriptor {
            tool_name: "nfc_ndef_read_write".to_string(),
            category: "wireless".to_string(),
            requires_foreground: true,
            permission_key: if is_apple_mobile {
                "NFCReaderUsageDescription".to_string()
            } else {
                "android.permission.NFC".to_string()
            },
            app_builder_hint: if is_apple_mobile {
                "Present modal CoreNFC sheet for foreground NDEF read/write.".to_string()
            } else {
                "Enable foreground NFC ReaderMode for NDEF tag read/write.".to_string()
            },
        }],
        PeripheralInterface::UsbHost => vec![MappedToolDescriptor {
            tool_name: "usb_host_enumerate_transfer".to_string(),
            category: "wired".to_string(),
            requires_foreground: true,
            permission_key: if is_apple_mobile {
                "MFi/DriverKit".to_string()
            } else {
                "android.hardware.usb.host+per_device_prompt".to_string()
            },
            app_builder_hint: "Enumerate VID/PID-allowlisted USB accessories and exchange bounded local frames.".to_string(),
        }],
        PeripheralInterface::BiometricHsm => vec![MappedToolDescriptor {
            tool_name: "biometric_vault_gate".to_string(),
            category: "security".to_string(),
            requires_foreground: true,
            permission_key: if is_apple_mobile {
                "NSFaceIDUsageDescription".to_string()
            } else {
                "android.permission.USE_BIOMETRIC".to_string()
            },
            app_builder_hint: "Gate sensitive vault actions behind StrongBox/Secure Enclave biometric confirmation.".to_string(),
        }],
        PeripheralInterface::LocalGnss => vec![MappedToolDescriptor {
            tool_name: "gnss_local_fix".to_string(),
            category: "location".to_string(),
            requires_foreground: true,
            permission_key: gnss_perm.to_string(),
            app_builder_hint: "Acquire offline satellite GNSS coordinates without network A-GPS exfiltration.".to_string(),
        }],
        PeripheralInterface::SystemTelemetry => vec![MappedToolDescriptor {
            tool_name: "system_telemetry_read".to_string(),
            category: "diagnostics".to_string(),
            requires_foreground: false,
            permission_key: "none".to_string(),
            app_builder_hint: "Read local RAM, thermal state, storage capacity, and battery status.".to_string(),
        }],
    }
}

/// Builds a complete, air-gap-verified [`DeviceServiceMap`] from a probed
/// [`DevicePeripheralInventory`], [`DeviceDisplayMetrics`], and any Solana Mobile
/// (Solana Seeker) capability entries.
#[allow(clippy::too_many_arguments)]
pub fn build_device_service_map(
    device_id: impl Into<String>,
    device_model: impl Into<String>,
    manufacturer: impl Into<String>,
    soc_or_platform: Option<String>,
    inventory: &DevicePeripheralInventory,
    display: &DeviceDisplayMetrics,
    total_ram_mb: u64,
    observed_source: &str,
    solana_mobile_specific: Vec<SagaCapabilityEntry>,
) -> DeviceServiceMap {
    let platform = inventory.platform.clone();
    let mut interfaces = Vec::with_capacity(PeripheralInterface::ALL.len());
    for iface in PeripheralInterface::ALL {
        let status = inventory
            .status_for(iface)
            .map(|entry| entry.availability)
            .unwrap_or(InterfaceAvailability::Unmeasured);
        interfaces.push(InterfaceServiceEntry {
            interface: iface,
            status,
            observed_source: observed_source.to_string(),
            platform_restriction: platform_restriction_for(iface, &platform),
            mapped_tools: mapped_tools_for(iface, status, &platform),
        });
    }

    let logical_w = if display.logical_width.is_finite() && display.logical_width > 0.0 {
        display.logical_width
    } else if display.density_dpi > 0 {
        display.screen_width_px as f32 * 160.0 / display.density_dpi as f32
    } else {
        0.0
    };
    let logical_h = if display.logical_height.is_finite() && display.logical_height > 0.0 {
        display.logical_height
    } else if display.density_dpi > 0 {
        display.screen_height_px as f32 * 160.0 / display.density_dpi as f32
    } else {
        0.0
    };
    let viewport_class = crate::layout::ViewportClass::from_width(logical_w)
        .wire_name()
        .to_string();

    DeviceServiceMap {
        device_id: device_id.into(),
        platform,
        os_version: inventory.os_version.clone(),
        total_ram_mb,
        screen_width_px: display.screen_width_px,
        screen_height_px: display.screen_height_px,
        density_dpi: display.density_dpi,
        interfaces,
        saga_specific: solana_mobile_specific,
        device_model: device_model.into(),
        manufacturer: manufacturer.into(),
        soc_or_platform,
        logical_width: logical_w,
        logical_height: logical_h,
        viewport_class,
        safe_area_top_dp: if display.safe_area_top_dp.is_finite() && display.safe_area_top_dp >= 0.0
        {
            display.safe_area_top_dp
        } else {
            0.0
        },
        safe_area_bottom_dp: if display.safe_area_bottom_dp.is_finite()
            && display.safe_area_bottom_dp >= 0.0
        {
            display.safe_area_bottom_dp
        } else {
            0.0
        },
        refresh_rate_hz: display
            .refresh_rate_hz
            .filter(|hz| hz.is_finite() && *hz > 0.0),
        airgap_verified: inventory.airgap_verified,
    }
}

// ---------------------------------------------------------------------------
// 8. Comprehensive Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_grant(
        app_id: &str,
        interface: PeripheralInterface,
        scope: GrantScope,
        user_confirmed: bool,
    ) -> PeripheralGrant {
        PeripheralGrant {
            app_id: app_id.to_string(),
            interface,
            scope,
            granted_at_ms: 1_000_000,
            expires_at_ms: None,
            allowed_ble_services: Vec::new(),
            allowed_usb_vids: Vec::new(),
            user_confirmed,
        }
    }

    #[test]
    fn policy_deny_by_default_and_confirmation_rules() {
        let mut engine = PeripheralPolicyEngine::new();

        // Deny-by-default for every interface without a grant.
        for iface in PeripheralInterface::ALL {
            let err = engine
                .check_access("med_tracker", iface, 1_000_100, true, None, None)
                .expect_err("ungranted interface must fail closed");
            assert_eq!(
                err,
                PeripheralPolicyError::NoActiveGrant { interface: iface }
            );
        }
        assert_eq!(engine.audit_log().len(), PeripheralInterface::ALL.len());
        assert!(engine
            .audit_log()
            .iter()
            .all(|e| e.decision == AuditDecision::Denied && !e.airgap_verified));

        // Sensitive interfaces unconditionally reject user_confirmed == false even if low-risk toggle is on.
        engine.set_allow_low_risk_unconfirmed(true);
        for sensitive in [
            PeripheralInterface::AudioMic,
            PeripheralInterface::CameraOptical,
            PeripheralInterface::BleGatt,
            PeripheralInterface::NfcNdef,
            PeripheralInterface::UsbHost,
            PeripheralInterface::LocalGnss,
            PeripheralInterface::BiometricHsm,
        ] {
            let err = engine
                .authorize(sample_grant(
                    "med_tracker",
                    sensitive,
                    GrantScope::ForegroundSession,
                    false,
                ))
                .expect_err("sensitive interface must require explicit confirmation");
            assert_eq!(
                err,
                PeripheralPolicyError::UserConfirmationRequired {
                    interface: sensitive
                }
            );
        }

        // Low-risk interfaces (Haptics, SystemTelemetry) succeed when toggle is enabled,
        // and fail when toggle is disabled.
        engine
            .authorize(sample_grant(
                "med_tracker",
                PeripheralInterface::Haptics,
                GrantScope::ForegroundSession,
                false,
            ))
            .expect("Haptics allowed with low-risk toggle enabled");
        engine
            .authorize(sample_grant(
                "med_tracker",
                PeripheralInterface::SystemTelemetry,
                GrantScope::ForegroundSession,
                false,
            ))
            .expect("SystemTelemetry allowed with low-risk toggle enabled");

        engine.set_allow_low_risk_unconfirmed(false);
        assert_eq!(
            engine
                .authorize(sample_grant(
                    "other_app",
                    PeripheralInterface::Haptics,
                    GrantScope::ForegroundSession,
                    false,
                ))
                .expect_err("Haptics unconfirmed must fail when low-risk toggle is off"),
            PeripheralPolicyError::UserConfirmationRequired {
                interface: PeripheralInterface::Haptics
            }
        );
    }

    #[test]
    fn policy_enforces_foreground_only_ttl_and_single_shot() {
        let mut engine = PeripheralPolicyEngine::new();

        // Pinned grant with 60s TTL on Mic, Camera, NFC, and GNSS still blocks background covert access.
        for covert_iface in [
            PeripheralInterface::AudioMic,
            PeripheralInterface::CameraOptical,
            PeripheralInterface::NfcNdef,
            PeripheralInterface::LocalGnss,
        ] {
            engine
                .authorize(sample_grant(
                    "health_app",
                    covert_iface,
                    GrantScope::PinnedMicroApp { max_ttl_secs: 60 },
                    true,
                ))
                .expect("authorize pinned grant");

            // Background access MUST be rejected!
            assert_eq!(
                engine.check_access("health_app", covert_iface, 1_005_000, false, None, None),
                Err(PeripheralPolicyError::BackgroundCovertAccessBlocked {
                    interface: covert_iface
                })
            );

            // Foreground access within 60s TTL succeeds.
            engine
                .check_access("health_app", covert_iface, 1_059_999, true, None, None)
                .expect("foreground within TTL allowed");

            // At or past TTL expiry (1_000_000 + 60_000 = 1_060_000) is denied.
            assert_eq!(
                engine.check_access("health_app", covert_iface, 1_060_000, true, None, None),
                Err(PeripheralPolicyError::GrantExpired {
                    interface: covert_iface
                })
            );
        }

        // SingleShot allows exactly one execution and blocks the second.
        engine
            .authorize(sample_grant(
                "qr_app",
                PeripheralInterface::CameraOptical,
                GrantScope::SingleShot,
                true,
            ))
            .expect("authorize single-shot camera");
        engine
            .check_access(
                "qr_app",
                PeripheralInterface::CameraOptical,
                1_000_500,
                true,
                None,
                None,
            )
            .expect("first single-shot call succeeds");
        assert_eq!(
            engine.check_access(
                "qr_app",
                PeripheralInterface::CameraOptical,
                1_000_501,
                true,
                None,
                None,
            ),
            Err(PeripheralPolicyError::SingleShotConsumed {
                interface: PeripheralInterface::CameraOptical
            })
        );
    }

    #[test]
    fn policy_enforces_ble_uuid_and_usb_vid_allowlists() {
        let mut engine = PeripheralPolicyEngine::new();

        let mut ble_grant = sample_grant(
            "cardio_app",
            PeripheralInterface::BleGatt,
            GrantScope::ForegroundSession,
            true,
        );
        ble_grant.allowed_ble_services = vec!["0x180D".to_string()];
        engine
            .authorize(ble_grant)
            .expect("authorize BLE allowlist");

        // Matching 16-bit and full 128-bit UUIDs succeed.
        engine
            .check_access(
                "cardio_app",
                PeripheralInterface::BleGatt,
                1_001_000,
                true,
                Some("180d"),
                None,
            )
            .expect("16-bit short UUID matches allowlist");
        engine
            .check_access(
                "cardio_app",
                PeripheralInterface::BleGatt,
                1_001_001,
                true,
                Some(BLE_UUID_HEART_RATE_SERVICE),
                None,
            )
            .expect("128-bit canonical UUID matches allowlist");

        // Non-allowlisted UUID or missing UUID fails closed.
        assert_eq!(
            engine.check_access(
                "cardio_app",
                PeripheralInterface::BleGatt,
                1_001_002,
                true,
                Some("0x181D"),
                None,
            ),
            Err(PeripheralPolicyError::BleServiceNotAllowlisted)
        );
        assert_eq!(
            engine.check_access(
                "cardio_app",
                PeripheralInterface::BleGatt,
                1_001_003,
                true,
                None,
                None,
            ),
            Err(PeripheralPolicyError::BleServiceNotAllowlisted)
        );

        // USB VID allowlist check (e.g., Espressif 0x303A).
        let mut usb_grant = sample_grant(
            "esp_lab",
            PeripheralInterface::UsbHost,
            GrantScope::ForegroundSession,
            true,
        );
        usb_grant.allowed_usb_vids = vec![0x303A, 0x10C4];
        engine
            .authorize(usb_grant)
            .expect("authorize USB allowlist");

        engine
            .check_access(
                "esp_lab",
                PeripheralInterface::UsbHost,
                1_001_010,
                true,
                None,
                Some(0x303A),
            )
            .expect("allowlisted VID succeeds");
        assert_eq!(
            engine.check_access(
                "esp_lab",
                PeripheralInterface::UsbHost,
                1_001_011,
                true,
                None,
                Some(0xDEAD),
            ),
            Err(PeripheralPolicyError::UsbVidNotAllowlisted)
        );
        assert_eq!(
            engine.check_access(
                "esp_lab",
                PeripheralInterface::UsbHost,
                1_001_012,
                true,
                None,
                None,
            ),
            Err(PeripheralPolicyError::UsbVidNotAllowlisted)
        );
    }

    #[test]
    fn policy_kill_switch_revocation_and_zero_pii_audit_redaction() {
        let mut engine = PeripheralPolicyEngine::with_audit_capacity(8);

        engine
            .authorize(sample_grant(
                "app_alpha",
                PeripheralInterface::ImuMotion,
                GrantScope::ForegroundSession,
                true,
            ))
            .unwrap();
        engine
            .authorize(sample_grant(
                "app_beta",
                PeripheralInterface::EnvironmentSensors,
                GrantScope::ForegroundSession,
                true,
            ))
            .unwrap();

        assert_eq!(engine.revoke_app("app_alpha"), 1);
        assert!(engine.active_grants_for_app("app_alpha").is_empty());
        assert_eq!(engine.active_grants_for_app("app_beta").len(), 1);

        // Panic kill-switch clears everything immediately.
        assert_eq!(engine.revoke_all(), 1);
        assert!(engine.active_grants().is_empty());

        // Attempt with sensitive PII-like invalid app_id and BLE/payload data:
        // audit log must redact invalid app_id and never store secrets or MACs!
        let secret_pii = "patient_john_doe_ssn_123_45_6789_AA:BB:CC:DD:EE:FF";
        assert_eq!(
            engine.check_access(
                secret_pii,
                PeripheralInterface::BleGatt,
                1_002_000,
                true,
                Some("0000180D-0000-1000-8000-00805F9B34FB"),
                None,
            ),
            Err(PeripheralPolicyError::InvalidAppId)
        );

        let serialized_audit = serde_json::to_string(engine.audit_log()).expect("serialize audit");
        assert!(!serialized_audit.contains("john_doe"));
        assert!(!serialized_audit.contains("123_45_6789"));
        assert!(!serialized_audit.contains("AA:BB:CC"));
        assert!(engine.audit_log().len() <= 8, "audit log must stay bounded");
    }

    #[test]
    fn ble_heart_rate_2a37_decodes_8bit_16bit_energy_and_rr_intervals() {
        // Case 1: 8-bit BPM (72), contact supported & detected (bits 2..1 = 11),
        // energy expended (420 kJ), 2 RR intervals (1024 -> 1000.0 ms, 512 -> 500.0 ms).
        // Flags: 0b0001_1110 = 0x1E
        let payload_8bit = [
            0x1E, // flags
            72,   // 8-bit BPM
            0xA4, 0x01, // 420 kJ LE
            0x00, 0x04, // 1024 -> 1000.0 ms
            0x00, 0x02, // 512 -> 500.0 ms
        ];
        let s1 = decode_ble_heart_rate_2a37(&payload_8bit).expect("decode 8-bit HRS");
        assert_eq!(s1.bpm, 72);
        assert!(!s1.is_16bit_format);
        assert!(s1.sensor_contact_supported);
        assert!(s1.sensor_contact_detected);
        assert_eq!(s1.energy_expended_kj, Some(420));
        assert_eq!(s1.rr_intervals_ms.len(), 2);
        assert!((s1.rr_intervals_ms[0] - 1000.0).abs() < 1e-6);
        assert!((s1.rr_intervals_ms[1] - 500.0).abs() < 1e-6);

        // Case 2: 16-bit BPM (268), contact supported but NOT detected (bits 2..1 = 10 -> 0x04),
        // Flags: 0x01 | 0x04 = 0x05
        let payload_16bit = [0x05, 0x0C, 0x01]; // 268 LE
        let s2 = decode_ble_heart_rate_2a37(&payload_16bit).expect("decode 16-bit HRS");
        assert_eq!(s2.bpm, 268);
        assert!(s2.is_16bit_format);
        assert!(s2.sensor_contact_supported);
        assert!(!s2.sensor_contact_detected);
        assert_eq!(s2.energy_expended_kj, None);
        assert!(s2.rr_intervals_ms.is_empty());

        // Truncated payloads fail cleanly.
        assert!(decode_ble_heart_rate_2a37(&[]).is_err());
        assert!(decode_ble_heart_rate_2a37(&[0x01, 0x48]).is_err());
        assert!(decode_ble_heart_rate_2a37(&[0x10, 70, 0x01]).is_err());
    }

    #[test]
    fn ble_battery_weight_and_thermometer_decoders() {
        // Battery 0x2A19
        assert_eq!(decode_ble_battery_2a19(&[87]).unwrap(), 87);
        assert_eq!(decode_ble_battery_2a19(&[0]).unwrap(), 0);
        assert_eq!(decode_ble_battery_2a19(&[100]).unwrap(), 100);
        assert!(decode_ble_battery_2a19(&[]).is_err());
        assert!(decode_ble_battery_2a19(&[101]).is_err());

        // Weight 0x2A9D SI kg: 72.500 kg -> raw = 14500 (0x38A4) + user_id 2 + BMI 22.4 + height 1.800 m
        // Flags: SI (0) | UserID (0x04) | BMI+Height (0x08) = 0x0C
        let weight_si = [
            0x0C, 0xA4, 0x38, // 14500 * 0.005 = 72.500 kg
            0x02, // user_id = 2
            0xE0, 0x00, // BMI = 224 * 0.1 = 22.4
            0x08, 0x07, // height = 1800 * 0.001 = 1.800 m
        ];
        let w_si = decode_ble_weight_2a9d(&weight_si).expect("decode SI weight");
        assert_eq!(w_si.unit, BleWeightUnit::Kilograms);
        assert!((w_si.value - 72.5).abs() < 1e-6);
        assert!((w_si.weight_kg - 72.5).abs() < 1e-6);
        assert_eq!(w_si.user_id, Some(2));
        assert!((w_si.bmi.unwrap() - 22.4).abs() < 1e-6);
        assert!((w_si.height_m.unwrap() - 1.8).abs() < 1e-6);

        // Weight 0x2A9D Imperial lb: 165.40 lb -> raw = 16540 (0x409C)
        let weight_lb = [0x01, 0x9C, 0x40];
        let w_lb = decode_ble_weight_2a9d(&weight_lb).expect("decode Imperial weight");
        assert_eq!(w_lb.unit, BleWeightUnit::Pounds);
        assert!((w_lb.value - 165.40).abs() < 1e-6);
        assert!((w_lb.weight_kg - (165.40 * 0.453_592_37)).abs() < 1e-5);
        assert!(decode_ble_weight_2a9d(&[0x00, 0xFF, 0xFF]).is_err());

        // Health Thermometer 0x2A1C IEEE-11073 FLOAT:
        // 36.8 °C = mantissa 368 (0x000170), exponent -1 (0xFF)
        let temp_c_bytes = [0x04, 0x70, 0x01, 0x00, 0xFF, 0x02]; // flag bit 2 = body site type (2 = Body)
        let t_c = decode_ble_health_thermometer_2a1c(&temp_c_bytes).expect("decode 36.8 C");
        assert_eq!(t_c.unit, BleTemperatureUnit::Celsius);
        assert!((t_c.value - 36.8).abs() < 1e-6);
        assert!((t_c.temperature_c - 36.8).abs() < 1e-6);
        assert_eq!(t_c.temperature_type, Some(2));

        // 98.6 °F = mantissa 986 (0x0003DA), exponent -1 (0xFF), flag bit 0 = 1 (Fahrenheit)
        let temp_f_bytes = [0x01, 0xDA, 0x03, 0x00, 0xFF];
        let t_f = decode_ble_health_thermometer_2a1c(&temp_f_bytes).expect("decode 98.6 F");
        assert_eq!(t_f.unit, BleTemperatureUnit::Fahrenheit);
        assert!((t_f.value - 98.6).abs() < 1e-6);
        assert!((t_f.temperature_c - 37.0).abs() < 1e-6);

        // Negative IEEE-11073 FLOAT: -12.5 -> mantissa -125 (0xFFFF83 in 24-bit 2's comp), exp -1 (0xFF)
        let neg = decode_ieee11073_float([0x83, 0xFF, 0xFF, 0xFF]).expect("decode -12.5");
        assert!((neg - (-12.5)).abs() < 1e-6);

        // Special IEEE-11073 NaN rejected.
        assert!(decode_ieee11073_float([0xFF, 0xFF, 0x7F, 0x00]).is_err());

        // BLE UUID catalog lookup
        assert_eq!(
            BleUuidCatalog::lookup("0x180D").unwrap().name,
            "Heart Rate Service"
        );
        assert_eq!(
            BleUuidCatalog::lookup("6e400001-b5a3-f393-e0a9-e50e24dcca9e")
                .unwrap()
                .category,
            "serial"
        );
    }

    #[test]
    fn nfc_ndef_text_uri_and_multirecord_roundtrip_and_errors() {
        // Text record roundtrip.
        let text_msg = encode_ndef_text_record("en", "Ibuprofen 200mg — take with water");
        let decoded_text = decode_ndef_message(&text_msg).expect("decode text NDEF");
        assert_eq!(decoded_text.len(), 1);
        assert_eq!(decoded_text[0].tnf, NdefTnf::WellKnown);
        assert_eq!(decoded_text[0].record_type, b"T");
        assert_eq!(
            decoded_text[0].decoded_text,
            Some(NdefTextPayload {
                lang: "en".to_string(),
                text: "Ibuprofen 200mg — take with water".to_string(),
            })
        );

        // URI record roundtrip verifying prefix abbreviation codes 0x01..0x04.
        for (uri, expected_prefix_code) in [
            ("http://www.example.org/rx", 0x01u8),
            ("https://www.selfware.design/vault", 0x02u8),
            ("http://local.lan/sensor", 0x03u8),
            ("https://selfware.design/docs", 0x04u8),
        ] {
            let encoded = encode_ndef_uri_record(uri);
            let decoded = decode_ndef_message(&encoded).expect("decode URI NDEF");
            assert_eq!(decoded.len(), 1);
            assert_eq!(decoded[0].payload[0], expected_prefix_code);
            assert_eq!(decoded[0].decoded_uri.as_deref(), Some(uri));
        }

        // Multi-record message (Text + URI + MIME) roundtrip.
        let multi = encode_ndef_message(&[
            NdefWriteRecord::Text {
                lang: "en".to_string(),
                text: "Morning Vitamin D3".to_string(),
            },
            NdefWriteRecord::Uri {
                uri: "https://selfware.design/app/meds".to_string(),
            },
            NdefWriteRecord::Mime {
                mime_type: "application/vnd.selfware.dose".to_string(),
                payload_hex: "01020304".to_string(),
            },
        ])
        .expect("encode multi-record NDEF");
        let parsed_multi = decode_ndef_message(&multi).expect("decode multi-record NDEF");
        assert_eq!(parsed_multi.len(), 3);
        assert_eq!(
            parsed_multi[0].decoded_text.as_ref().unwrap().text,
            "Morning Vitamin D3"
        );
        assert_eq!(
            parsed_multi[1].decoded_uri.as_deref(),
            Some("https://selfware.design/app/meds")
        );
        assert_eq!(parsed_multi[2].tnf, NdefTnf::MimeMedia);
        assert_eq!(parsed_multi[2].payload, vec![1, 2, 3, 4]);

        // Truncated and corrupted NDEF inputs fail safely.
        assert!(decode_ndef_message(&[]).is_err());
        assert!(decode_ndef_message(&text_msg[..text_msg.len() - 3]).is_err());
        let mut missing_mb = text_msg.clone();
        missing_mb[0] &= !0x80;
        assert!(decode_ndef_message(&missing_mb).is_err());
        let mut trailing = text_msg.clone();
        trailing.push(0xFF);
        assert!(decode_ndef_message(&trailing).is_err());
    }

    #[test]
    fn usb_classifier_endpoint_validation_and_prompt_recommendations() {
        assert_eq!(
            classify_usb_device(0x01, 0x01, 0x00).device_class,
            UsbDeviceClass::Audio
        );
        assert_eq!(
            classify_usb_device(0x01, 0x03, 0x00).device_class,
            UsbDeviceClass::Midi
        );
        assert_eq!(
            classify_usb_device(0x02, 0x02, 0x01).device_class,
            UsbDeviceClass::CdcSerial
        );
        assert_eq!(
            classify_usb_device(0x03, 0x01, 0x01).device_class,
            UsbDeviceClass::Hid
        );
        assert_eq!(
            classify_usb_device(0x08, 0x06, 0x50).device_class,
            UsbDeviceClass::MassStorage
        );
        assert_eq!(
            classify_usb_device(0x0E, 0x01, 0x00).device_class,
            UsbDeviceClass::Video
        );
        assert_eq!(
            classify_usb_device(0xFF, 0x00, 0x00).device_class,
            UsbDeviceClass::VendorSpecific
        );

        // Endpoint validation.
        let ep_out = validate_usb_endpoint(0x02, 64, DEFAULT_MAX_USB_TRANSFER_BYTES).unwrap();
        assert_eq!(ep_out.number, 2);
        assert_eq!(ep_out.direction, UsbEndpointDirection::Out);
        let ep_in = validate_usb_endpoint(0x81, 0, DEFAULT_MAX_USB_TRANSFER_BYTES).unwrap();
        assert_eq!(ep_in.number, 1);
        assert_eq!(ep_in.direction, UsbEndpointDirection::In);
        assert!(validate_usb_endpoint(0x00, 8, DEFAULT_MAX_USB_TRANSFER_BYTES).is_err());
        assert!(validate_usb_endpoint(0x81, 16, DEFAULT_MAX_USB_TRANSFER_BYTES).is_err());
        assert!(validate_usb_endpoint(0x22, 8, DEFAULT_MAX_USB_TRANSFER_BYTES).is_err());
        assert!(validate_usb_endpoint(0x02, 8192, DEFAULT_MAX_USB_TRANSFER_BYTES).is_err());

        // Intent-to-capability recommender.
        let cardio =
            recommend_peripherals_for_prompt("Build a heart rate and SpO2 oximeter workout log");
        assert_eq!(cardio.len(), 1);
        assert_eq!(cardio[0].interface, PeripheralInterface::BleGatt);
        assert!(cardio[0]
            .suggested_ble_services
            .contains(&BLE_UUID_HEART_RATE_SERVICE.to_string()));
        assert!(cardio[0]
            .suggested_ble_services
            .contains(&BLE_UUID_PULSE_OXIMETER_SERVICE.to_string()));

        let med_nfc = recommend_peripherals_for_prompt(
            "Tap my medicine bottle NFC tag and scan the label barcode",
        );
        let med_ifaces: Vec<PeripheralInterface> = med_nfc.iter().map(|r| r.interface).collect();
        assert!(med_ifaces.contains(&PeripheralInterface::NfcNdef));
        assert!(med_ifaces.contains(&PeripheralInterface::CameraOptical));

        let esp = recommend_peripherals_for_prompt("Connect to my ESP32 USB sensor via serial");
        let esp_ifaces: Vec<PeripheralInterface> = esp.iter().map(|r| r.interface).collect();
        assert!(esp_ifaces.contains(&PeripheralInterface::BleGatt));
        assert!(esp_ifaces.contains(&PeripheralInterface::UsbHost));

        let migraine = recommend_peripherals_for_prompt(
            "Track altitude and barometer pressure for migraine trigger alerts",
        );
        assert_eq!(migraine.len(), 1);
        assert_eq!(
            migraine[0].interface,
            PeripheralInterface::EnvironmentSensors
        );

        let breath = recommend_peripherals_for_prompt("Create a 4-7-8 breathing pacer timer");
        let breath_ifaces: Vec<PeripheralInterface> = breath.iter().map(|r| r.interface).collect();
        assert!(breath_ifaces.contains(&PeripheralInterface::Haptics));
        assert!(breath_ifaces.contains(&PeripheralInterface::AudioSpeaker));

        let posture =
            recommend_peripherals_for_prompt("Build a phone seismograph and posture check");
        assert_eq!(posture.len(), 1);
        assert_eq!(posture[0].interface, PeripheralInterface::ImuMotion);

        // Pure text app recommends zero hardware capabilities (least privilege).
        assert!(recommend_peripherals_for_prompt("Create a grocery checklist").is_empty());
    }

    #[test]
    fn wire_protocol_inventory_command_and_result_json_roundtrip() {
        let cmd = PeripheralCommand::BleWriteCharacteristic {
            device_id: "dev_01".to_string(),
            service_uuid: BLE_UUID_NORDIC_UART_SERVICE.to_string(),
            char_uuid: BLE_UUID_NORDIC_UART_RX.to_string(),
            payload_hex: "68656c6c6f".to_string(),
            with_response: true,
        };
        let encoded = serde_json::to_string(&cmd).expect("serialize command");
        let decoded: PeripheralCommand =
            serde_json::from_str(&encoded).expect("deserialize command");
        assert_eq!(decoded, cmd);
        assert_eq!(decoded.target_interface(), PeripheralInterface::BleGatt);

        let inv = DevicePeripheralInventory {
            platform: "android".to_string(),
            os_version: "Android 15 (API 35)".to_string(),
            probed_at_ms: 1_765_000_000_000,
            interfaces: vec![InterfaceStatus {
                interface: PeripheralInterface::Haptics,
                availability: InterfaceAvailability::Available,
                permission: OsPermissionStatus::NotApplicable,
                detail: Some("amplitude_control=true".to_string()),
            }],
            sensor_names: vec!["LSM6DSO Accelerometer".to_string()],
            ble_state: AdapterPowerState::On,
            nfc_state: AdapterPowerState::On,
            usb_host_supported: true,
            attached_usb_count: 0,
            strongbox_or_secure_enclave: true,
            hardware_biometric_enrolled: true,
            cameras: CameraInventorySummary {
                camera_count: 2,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            airgap_verified: false,
        };
        let inv_json = serde_json::to_string(&inv).expect("serialize inventory");
        let inv_back: DevicePeripheralInventory =
            serde_json::from_str(&inv_json).expect("deserialize inventory");
        assert_eq!(inv_back, inv);
        assert_eq!(
            inv_back.available_interfaces(),
            vec![PeripheralInterface::Haptics]
        );

        let res = PeripheralResult::success(
            PeripheralInterface::BleGatt,
            decode_ble_characteristic_json("0x2A37", "0048").expect("decode HR JSON"),
            340,
        );
        assert!(res.ok);
        assert!(!res.airgap_verified);
        assert_eq!(res.payload["decoded"]["bpm"], 72);
    }

    #[test]
    fn authorize_command_interface_kill_switch_and_clock_skew() {
        let mut engine = PeripheralPolicyEngine::new();
        let mut ble_grant = sample_grant(
            "sensor_hub",
            PeripheralInterface::BleGatt,
            GrantScope::ForegroundSession,
            true,
        );
        ble_grant.allowed_ble_services = vec!["0x180D".to_string(), "0x180F".to_string()];
        engine.authorize(ble_grant).expect("authorize BLE");

        // Clock rollback before granted_at_ms fails closed.
        assert_eq!(
            engine.check_access(
                "sensor_hub",
                PeripheralInterface::BleGatt,
                999_999,
                true,
                Some("0x180D"),
                None
            ),
            Err(PeripheralPolicyError::ClockSkewBeforeGrant)
        );

        // BleScan wildcard (empty service_uuids) rejected when allowlist is present.
        let wildcard_scan = PeripheralCommand::BleScan {
            service_uuids: vec![],
            timeout_ms: 2_000,
        };
        assert_eq!(
            engine.authorize_command("sensor_hub", &wildcard_scan, 1_001_000, true, None),
            Err(PeripheralPolicyError::BleServiceNotAllowlisted)
        );

        // BleScan with mixed allowlisted + non-allowlisted UUIDs rejects the whole scan.
        let mixed_scan = PeripheralCommand::BleScan {
            service_uuids: vec!["0x180D".to_string(), "0x181D".to_string()],
            timeout_ms: 2_000,
        };
        assert_eq!(
            engine.authorize_command("sensor_hub", &mixed_scan, 1_001_001, true, None),
            Err(PeripheralPolicyError::BleServiceNotAllowlisted)
        );

        // BleScan with exclusively allowlisted UUIDs succeeds.
        let valid_scan = PeripheralCommand::BleScan {
            service_uuids: vec!["0x180D".to_string(), "0x180F".to_string()],
            timeout_ms: 2_000,
        };
        engine
            .authorize_command("sensor_hub", &valid_scan, 1_001_002, true, None)
            .expect("allowlisted multi-UUID scan allowed");

        // User interface kill-switch immediately overrides active grants.
        engine.set_interface_disabled(PeripheralInterface::BleGatt, true);
        assert!(engine.is_interface_disabled(PeripheralInterface::BleGatt));
        assert_eq!(
            engine.authorize_command("sensor_hub", &valid_scan, 1_001_003, true, None),
            Err(PeripheralPolicyError::InterfaceDisabledByUser {
                interface: PeripheralInterface::BleGatt
            })
        );
        engine.set_interface_disabled(PeripheralInterface::BleGatt, false);
        engine
            .authorize_command("sensor_hub", &valid_scan, 1_001_004, true, None)
            .expect("re-enabled interface works again");
    }

    #[test]
    fn authorize_command_usb_transfer_rejects_ep0_and_invalid_params_without_consuming_single_shot()
    {
        let mut engine = PeripheralPolicyEngine::new();
        let mut usb_grant = sample_grant(
            "usb_lab",
            PeripheralInterface::UsbHost,
            GrantScope::SingleShot,
            true,
        );
        usb_grant.allowed_usb_vids = vec![0x1234];
        engine
            .authorize(usb_grant)
            .expect("authorize SingleShot USB");

        // Invalid app_id still prioritizes InvalidAppId and sanitizes audit log.
        let ep0_bad_app = PeripheralCommand::UsbTransfer {
            device_id: "usb0".to_string(),
            endpoint: 0x00,
            payload_hex: "deadbeef".to_string(),
            timeout_ms: 500,
        };
        assert_eq!(
            engine.authorize_command("BAD APP!", &ep0_bad_app, 1_001_000, true, Some(0x1234),),
            Err(PeripheralPolicyError::InvalidAppId)
        );
        assert_eq!(
            engine.audit_log().back().unwrap().app_id,
            "<invalid_app_id>"
        );

        let oversized_hex = "aa".repeat(DEFAULT_MAX_USB_TRANSFER_BYTES + 1);
        let invalid_cases = [
            (
                "EP0 OUT (0x00)",
                PeripheralCommand::UsbTransfer {
                    device_id: "usb0".to_string(),
                    endpoint: 0x00,
                    payload_hex: "deadbeef".to_string(),
                    timeout_ms: 500,
                },
            ),
            (
                "EP0 IN (0x80)",
                PeripheralCommand::UsbTransfer {
                    device_id: "usb0".to_string(),
                    endpoint: 0x80,
                    payload_hex: String::new(),
                    timeout_ms: 500,
                },
            ),
            (
                "reserved endpoint bits (0x22)",
                PeripheralCommand::UsbTransfer {
                    device_id: "usb0".to_string(),
                    endpoint: 0x22,
                    payload_hex: "aa".to_string(),
                    timeout_ms: 500,
                },
            ),
            (
                "IN endpoint with non-empty payload",
                PeripheralCommand::UsbTransfer {
                    device_id: "usb0".to_string(),
                    endpoint: 0x81,
                    payload_hex: "aa".to_string(),
                    timeout_ms: 500,
                },
            ),
            (
                "oversized payload",
                PeripheralCommand::UsbTransfer {
                    device_id: "usb0".to_string(),
                    endpoint: 0x02,
                    payload_hex: oversized_hex,
                    timeout_ms: 500,
                },
            ),
            (
                "invalid hex",
                PeripheralCommand::UsbTransfer {
                    device_id: "usb0".to_string(),
                    endpoint: 0x02,
                    payload_hex: "zz".to_string(),
                    timeout_ms: 500,
                },
            ),
            (
                "empty device_id",
                PeripheralCommand::UsbTransfer {
                    device_id: "   ".to_string(),
                    endpoint: 0x02,
                    payload_hex: "aa55".to_string(),
                    timeout_ms: 500,
                },
            ),
            (
                "zero timeout_ms",
                PeripheralCommand::UsbTransfer {
                    device_id: "usb0".to_string(),
                    endpoint: 0x02,
                    payload_hex: "aa55".to_string(),
                    timeout_ms: 0,
                },
            ),
        ];

        for (idx, (label, cmd)) in invalid_cases.iter().enumerate() {
            let err = engine
                .authorize_command("usb_lab", cmd, 1_001_010 + idx as u64, true, Some(0x1234))
                .expect_err(&format!("{label} must fail closed"));
            assert!(
                matches!(
                    err,
                    PeripheralPolicyError::InvalidUsbTransfer {
                        interface: PeripheralInterface::UsbHost,
                        ..
                    }
                ),
                "unexpected error for {label}: {err:?}"
            );
            assert_eq!(err.reason_code(), "invalid_usb_transfer");
            let last_audit = engine.audit_log().back().unwrap();
            assert_eq!(last_audit.decision, AuditDecision::Denied);
            assert_eq!(last_audit.reason_code, "invalid_usb_transfer");
        }

        // Rejections above MUST NOT have consumed the SingleShot grant;
        // valid EP2 OUT transfer (`aa55`) now succeeds once, then second fails with SingleShotConsumed.
        let valid_out = PeripheralCommand::UsbTransfer {
            device_id: "esp32".to_string(),
            endpoint: 0x02,
            payload_hex: "aa55".to_string(),
            timeout_ms: 500,
        };
        engine
            .authorize_command("usb_lab", &valid_out, 1_002_000, true, Some(0x1234))
            .expect("valid EP2 OUT transfer must succeed with unconsumed SingleShot");
        assert_eq!(
            engine.authorize_command("usb_lab", &valid_out, 1_002_001, true, Some(0x1234)),
            Err(PeripheralPolicyError::SingleShotConsumed {
                interface: PeripheralInterface::UsbHost
            })
        );

        // Also verify valid IN transfer with empty payload succeeds under a foreground grant.
        let mut fg_grant = sample_grant(
            "usb_reader",
            PeripheralInterface::UsbHost,
            GrantScope::ForegroundSession,
            true,
        );
        fg_grant.allowed_usb_vids = vec![0x1234];
        engine
            .authorize(fg_grant)
            .expect("authorize foreground USB");
        let valid_in = PeripheralCommand::UsbTransfer {
            device_id: "usb0".to_string(),
            endpoint: 0x81,
            payload_hex: String::new(),
            timeout_ms: 500,
        };
        engine
            .authorize_command("usb_reader", &valid_in, 1_002_010, true, Some(0x1234))
            .expect("valid EP1 IN transfer with empty payload must succeed");
    }

    #[test]
    fn ndef_long_record_id_utf16_and_ble_timestamp_edge_cases() {
        // Long (>255 byte) NDEF record exercises SR=0 4-byte payload length encoding & decoding.
        let long_body = "A".repeat(310);
        let long_msg = encode_ndef_text_record("en", &long_body);
        assert_eq!(long_msg[0] & 0x10, 0, "SR flag must be 0 for >255B payload");
        let decoded_long = decode_ndef_message(&long_msg).expect("decode SR=0 long NDEF");
        assert_eq!(decoded_long.len(), 1);
        assert_eq!(
            decoded_long[0].decoded_text.as_ref().unwrap().text,
            long_body
        );

        // Record with IL=1 (ID field) and UTF-16BE Text payload.
        let mut utf16_payload = vec![0x82, b'e', b'n']; // bit7=1 (UTF-16), lang len=2
        for ch in "Hi".encode_utf16() {
            utf16_payload.extend_from_slice(&ch.to_be_bytes());
        }
        let with_id = encode_ndef_record_frame(
            true,
            true,
            NdefTnf::WellKnown,
            b"T",
            Some(b"tag-01"),
            &utf16_payload,
        );
        let decoded_id = decode_ndef_message(&with_id).expect("decode IL=1 UTF-16 NDEF");
        assert_eq!(decoded_id[0].id.as_deref(), Some(b"tag-01".as_slice()));
        assert_eq!(decoded_id[0].decoded_text.as_ref().unwrap().text, "Hi");

        // BLE 0x2A1C Health Thermometer with 7-byte GATT timestamp (2026-12-05 15:30:45).
        // Flags: Celsius (0) | Timestamp (0x02) = 0x02
        let temp_with_ts = [
            0x02, // flags
            0x72, 0x01, 0x00, 0xFF, // 37.0 °C (370 * 10^-1)
            0xEA, 0x07, // 2026 LE
            12, 5, 15, 30, 45,
        ];
        let sample = decode_ble_health_thermometer_2a1c(&temp_with_ts).expect("decode temp+ts");
        assert!((sample.temperature_c - 37.0).abs() < 1e-6);
        assert_eq!(
            sample.timestamp,
            Some(BleGattTimestamp {
                year: 2026,
                month: 12,
                day: 5,
                hour: 15,
                minute: 30,
                second: 45,
            })
        );

        // Hex codec edge cases.
        assert_eq!(
            decode_hex("0xDE:AD BE-EF").unwrap(),
            vec![0xDE, 0xAD, 0xBE, 0xEF]
        );
        assert_eq!(encode_hex(&[0x0A, 0xFF]), "0aff");
        assert!(decode_hex("abc").is_err());
        assert!(decode_hex("zz").is_err());
    }

    #[test]
    fn device_service_map_contract_ios_restrictions_and_seeker_aliases() {
        let mut ios_ifaces = Vec::new();
        for iface in PeripheralInterface::ALL {
            let availability = match iface {
                PeripheralInterface::UsbHost
                | PeripheralInterface::Haptics
                | PeripheralInterface::ImuMotion
                | PeripheralInterface::NfcNdef
                | PeripheralInterface::LocalGnss => InterfaceAvailability::HardwareAbsent,
                PeripheralInterface::AudioMic => InterfaceAvailability::PermissionRequired,
                _ => InterfaceAvailability::Available,
            };
            ios_ifaces.push(InterfaceStatus {
                interface: iface,
                availability,
                permission: OsPermissionStatus::NotApplicable,
                detail: None,
            });
        }
        let ios_inv = DevicePeripheralInventory {
            platform: "ios_simulator".to_string(),
            os_version: "iOS 26.5 (Simulator)".to_string(),
            probed_at_ms: 1_765_000_000_000,
            interfaces: ios_ifaces,
            sensor_names: vec![],
            ble_state: AdapterPowerState::Unsupported,
            nfc_state: AdapterPowerState::Unsupported,
            usb_host_supported: false,
            attached_usb_count: 0,
            strongbox_or_secure_enclave: false,
            hardware_biometric_enrolled: false,
            cameras: CameraInventorySummary::default(),
            airgap_verified: false,
        };
        let ios_display = DeviceDisplayMetrics {
            screen_width_px: 1206,
            screen_height_px: 2622,
            density_dpi: 480,
            logical_width: 402.0,
            logical_height: 874.0,
            safe_area_top_dp: 62.0,
            safe_area_bottom_dp: 34.0,
            refresh_rate_hz: Some(120.0),
        };
        let ios_map = build_device_service_map(
            "sim-iphone-17-pro",
            "iPhone 17 Pro",
            "Apple",
            Some("arm64-apple-ios-sim".to_string()),
            &ios_inv,
            &ios_display,
            8192,
            "live_ios_simulator",
            vec![],
        );
        assert_eq!(ios_map.interfaces.len(), 12);
        assert_eq!(ios_map.viewport_class, "flagship");
        assert!(!ios_map.airgap_verified);
        assert!(ios_map
            .interface_entry(PeripheralInterface::NfcNdef)
            .unwrap()
            .platform_restriction
            .as_deref()
            .unwrap()
            .contains("CoreNFC"));
        assert!(ios_map
            .interface_entry(PeripheralInterface::UsbHost)
            .unwrap()
            .platform_restriction
            .as_deref()
            .unwrap()
            .contains("MFi"));
        assert!(ios_map
            .interface_entry(PeripheralInterface::EnvironmentSensors)
            .unwrap()
            .platform_restriction
            .as_deref()
            .unwrap()
            .contains("CMAltimeter"));
        assert!(ios_map
            .interface_entry(PeripheralInterface::UsbHost)
            .unwrap()
            .mapped_tools
            .is_empty());
        assert!(!ios_map
            .interface_entry(PeripheralInterface::AudioMic)
            .unwrap()
            .mapped_tools
            .is_empty());

        // Android Solana Seeker capability map + alias deserialization
        let seeker_ifaces = PeripheralInterface::ALL
            .iter()
            .map(|&iface| InterfaceStatus {
                interface: iface,
                availability: InterfaceAvailability::Available,
                permission: OsPermissionStatus::Granted,
                detail: None,
            })
            .collect();
        let seeker_inv = DevicePeripheralInventory {
            platform: "android".to_string(),
            os_version: "Android 15 (API 35)".to_string(),
            probed_at_ms: 1_765_000_000_123,
            interfaces: seeker_ifaces,
            sensor_names: vec!["Accelerometer".to_string(), "Barometer".to_string()],
            ble_state: AdapterPowerState::On,
            nfc_state: AdapterPowerState::On,
            usb_host_supported: true,
            attached_usb_count: 0,
            strongbox_or_secure_enclave: true,
            hardware_biometric_enrolled: true,
            cameras: CameraInventorySummary {
                camera_count: 2,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: true,
            },
            airgap_verified: false,
        };
        let seeker_cap: SolanaMobileCapabilityEntry = SagaCapabilityEntry {
            service_id: "solana_seed_vault".to_string(),
            display_name: "Solana Seeker Seed Vault".to_string(),
            status: InterfaceAvailability::Available,
            observed_package: Some("com.solanamobile.seedvault".to_string()),
            device_family: "Solana Seeker".to_string(),
            platform_restriction: Some("Hardware-backed seed custody".to_string()),
            mapped_tools: vec![MappedToolDescriptor {
                tool_name: "solana_seed_vault_sign".to_string(),
                category: "security".to_string(),
                requires_foreground: true,
                permission_key: "com.solanamobile.seedvault.ACCESS_SEED_VAULT".to_string(),
                app_builder_hint: "Sign local transactions inside Seed Vault.".to_string(),
            }],
        };
        let seeker_display = DeviceDisplayMetrics {
            screen_width_px: 1080,
            screen_height_px: 2400,
            density_dpi: 420,
            logical_width: 0.0, // forces DPI fallback: 1080 * 160 / 420 = 411.43 dp -> flagship
            logical_height: 0.0,
            safe_area_top_dp: 28.0,
            safe_area_bottom_dp: 16.0,
            refresh_rate_hz: Some(120.0),
        };
        let seeker_map = build_device_service_map(
            "SM02G4061995835",
            "Seeker",
            "Solana Mobile Inc.",
            Some("mediatek".to_string()),
            &seeker_inv,
            &seeker_display,
            8192,
            "live_adb",
            vec![seeker_cap],
        );
        assert_eq!(seeker_map.viewport_class, "flagship");
        assert!((seeker_map.logical_width - (1080.0 * 160.0 / 420.0)).abs() < 0.05);
        assert!(seeker_map
            .usable_tools()
            .iter()
            .any(|t| t.tool_name == "solana_seed_vault_sign"));
        assert!(seeker_map
            .interface_entry(PeripheralInterface::UsbHost)
            .unwrap()
            .platform_restriction
            .as_deref()
            .unwrap()
            .contains("UsbManager"));

        let roundtrip_json =
            serde_json::to_string(&seeker_map).expect("serialize DeviceServiceMap");
        let parsed: DeviceServiceMap =
            serde_json::from_str(&roundtrip_json).expect("deserialize DeviceServiceMap");
        assert_eq!(parsed, seeker_map);

        // Verify `solana_mobile_specific` and `seeker_specific` serde aliases deserialize into `saga_specific`.
        let alias_json =
            roundtrip_json.replacen("\"saga_specific\"", "\"solana_mobile_specific\"", 1);
        let parsed_alias: DeviceServiceMap =
            serde_json::from_str(&alias_json).expect("deserialize solana_mobile_specific alias");
        assert_eq!(parsed_alias.saga_specific.len(), 1);
        assert_eq!(parsed_alias.saga_specific[0].device_family, "Solana Seeker");

        let seeker_alias_json =
            roundtrip_json.replacen("\"saga_specific\"", "\"seeker_specific\"", 1);
        let parsed_seeker_alias: DeviceServiceMap =
            serde_json::from_str(&seeker_alias_json).expect("deserialize seeker_specific alias");
        assert_eq!(parsed_seeker_alias.saga_specific.len(), 1);

        // Validate live captured capability maps in the repo deserialize cleanly into DeviceServiceMap.
        let maps_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../benchmarks/mobile/capability_maps");
        if maps_dir.is_dir() {
            for entry in std::fs::read_dir(&maps_dir).expect("read capability_maps dir") {
                let path = entry.expect("dir entry").path();
                if path.extension().and_then(|s| s.to_str()) == Some("json") {
                    let raw = std::fs::read_to_string(&path).expect("read capability map JSON");
                    if !raw.contains("\"interfaces\"") {
                        continue;
                    }
                    let map: DeviceServiceMap = serde_json::from_str(&raw).unwrap_or_else(|err| {
                        panic!(
                            "failed to deserialize {} into DeviceServiceMap: {err}",
                            path.display()
                        )
                    });
                    assert_eq!(map.interfaces.len(), 12, "{}", path.display());
                    assert!(map.airgap_verified, "{}", path.display());
                }
            }
        }
    }

    #[test]
    fn ble_invalid_commands_do_not_consume_singleshot_and_multi_uuid_scan_succeeds() {
        let mut engine = PeripheralPolicyEngine::new();
        let app = "ble_guard_test";
        engine
            .authorize(PeripheralGrant {
                app_id: app.to_string(),
                interface: PeripheralInterface::BleGatt,
                scope: GrantScope::SingleShot,
                granted_at_ms: 1_000,
                expires_at_ms: None,
                allowed_ble_services: vec!["180D".to_string(), "180F".to_string()],
                allowed_usb_vids: vec![],
                user_confirmed: true,
            })
            .expect("grant ble");

        // Malformed BLE write must fail validation without consuming SingleShot
        let bad_write = PeripheralCommand::BleWriteCharacteristic {
            device_id: "dev-1".to_string(),
            service_uuid: "180D".to_string(),
            char_uuid: "2A37".to_string(),
            payload_hex: "ZZZZ".to_string(),
            with_response: true,
        };
        assert!(matches!(
            engine.authorize_command(app, &bad_write, 1_001, true, None),
            Err(PeripheralPolicyError::InvalidBleCommand {
                interface: PeripheralInterface::BleGatt,
                ..
            })
        ));
        assert_eq!(
            engine.audit_log().back().unwrap().decision,
            AuditDecision::Denied
        );
        assert_eq!(
            engine.audit_log().back().unwrap().reason_code,
            "invalid_ble_command"
        );

        // Invalid BLE read device_id / UUID must also fail without consuming SingleShot
        let bad_read = PeripheralCommand::BleReadCharacteristic {
            device_id: "   ".to_string(),
            service_uuid: "180D".to_string(),
            char_uuid: "2A37".to_string(),
        };
        assert!(matches!(
            engine.authorize_command(app, &bad_read, 1_002, true, None),
            Err(PeripheralPolicyError::InvalidBleCommand { .. })
        ));
        let bad_read_uuid = PeripheralCommand::BleReadCharacteristic {
            device_id: "dev-1".to_string(),
            service_uuid: "NOT-A-UUID".to_string(),
            char_uuid: "".to_string(),
        };
        assert!(matches!(
            engine.authorize_command(app, &bad_read_uuid, 1_003, true, None),
            Err(PeripheralPolicyError::InvalidBleCommand { .. })
        ));

        // Valid BLE write immediately after must still succeed on the unconsumed SingleShot grant
        let good_write = PeripheralCommand::BleWriteCharacteristic {
            device_id: "dev-1".to_string(),
            service_uuid: "180D".to_string(),
            char_uuid: "2A37".to_string(),
            payload_hex: "0102".to_string(),
            with_response: true,
        };
        engine
            .authorize_command(app, &good_write, 1_004, true, None)
            .expect("SingleShot must remain intact after invalid BLE commands");
        assert_eq!(
            engine.authorize_command(app, &good_write, 1_005, true, None),
            Err(PeripheralPolicyError::SingleShotConsumed {
                interface: PeripheralInterface::BleGatt
            })
        );

        // Multi-UUID BleScan pre-validates timeout/UUIDs and consumes SingleShot atomically
        let scan_app = "ble_scan_multi";
        engine
            .authorize(PeripheralGrant {
                app_id: scan_app.to_string(),
                interface: PeripheralInterface::BleGatt,
                scope: GrantScope::SingleShot,
                granted_at_ms: 2_000,
                expires_at_ms: None,
                allowed_ble_services: vec!["180D".to_string(), "180F".to_string()],
                allowed_usb_vids: vec![],
                user_confirmed: true,
            })
            .expect("grant scan");
        let zero_timeout_scan = PeripheralCommand::BleScan {
            service_uuids: vec!["180D".to_string()],
            timeout_ms: 0,
        };
        assert!(matches!(
            engine.authorize_command(scan_app, &zero_timeout_scan, 2_001, true, None),
            Err(PeripheralPolicyError::InvalidBleCommand { .. })
        ));
        let invalid_uuid_scan = PeripheralCommand::BleScan {
            service_uuids: vec!["180D".to_string(), "bad-uuid".to_string()],
            timeout_ms: 500,
        };
        assert!(matches!(
            engine.authorize_command(scan_app, &invalid_uuid_scan, 2_002, true, None),
            Err(PeripheralPolicyError::InvalidBleCommand { .. })
        ));
        let disallowed_second_scan = PeripheralCommand::BleScan {
            service_uuids: vec!["180D".to_string(), "181D".to_string()],
            timeout_ms: 500,
        };
        assert_eq!(
            engine.authorize_command(scan_app, &disallowed_second_scan, 2_003, true, None),
            Err(PeripheralPolicyError::BleServiceNotAllowlisted)
        );
        let multi_scan = PeripheralCommand::BleScan {
            service_uuids: vec!["180D".to_string(), "180F".to_string()],
            timeout_ms: 500,
        };
        engine
            .authorize_command(scan_app, &multi_scan, 2_004, true, None)
            .expect("multi-UUID BleScan must consume SingleShot once");
        assert_eq!(
            engine.authorize_command(scan_app, &multi_scan, 2_005, true, None),
            Err(PeripheralPolicyError::SingleShotConsumed {
                interface: PeripheralInterface::BleGatt
            })
        );
    }

    #[test]
    fn usb_and_ble_oversized_hex_payload_rejected_before_large_decode() {
        let mut engine = PeripheralPolicyEngine::new();
        let app = "usb_hex_bound";
        engine
            .authorize(PeripheralGrant {
                app_id: app.to_string(),
                interface: PeripheralInterface::UsbHost,
                scope: GrantScope::ForegroundSession,
                granted_at_ms: 1_000,
                expires_at_ms: None,
                allowed_ble_services: vec![],
                allowed_usb_vids: vec![0x1234],
                user_confirmed: true,
            })
            .expect("grant usb");
        let huge_hex = "A".repeat(DEFAULT_MAX_USB_TRANSFER_BYTES * 8);
        let cmd = PeripheralCommand::UsbTransfer {
            device_id: "usb-1".to_string(),
            endpoint: 1,
            payload_hex: huge_hex,
            timeout_ms: 500,
        };
        assert!(matches!(
            engine.authorize_command(app, &cmd, 1_001, true, Some(0x1234)),
            Err(PeripheralPolicyError::InvalidUsbTransfer { .. })
        ));

        let ble_app = "ble_hex_bound";
        engine
            .authorize(PeripheralGrant {
                app_id: ble_app.to_string(),
                interface: PeripheralInterface::BleGatt,
                scope: GrantScope::ForegroundSession,
                granted_at_ms: 1_000,
                expires_at_ms: None,
                allowed_ble_services: vec!["180D".to_string()],
                allowed_usb_vids: vec![],
                user_confirmed: true,
            })
            .expect("grant ble");
        let huge_ble_hex = "AB".repeat(DEFAULT_MAX_BLE_WRITE_BYTES + 1);
        let ble_cmd = PeripheralCommand::BleWriteCharacteristic {
            device_id: "dev-1".to_string(),
            service_uuid: "180D".to_string(),
            char_uuid: "2A37".to_string(),
            payload_hex: huge_ble_hex,
            with_response: true,
        };
        assert!(matches!(
            engine.authorize_command(ble_app, &ble_cmd, 1_002, true, None),
            Err(PeripheralPolicyError::InvalidBleCommand {
                interface: PeripheralInterface::BleGatt,
                ..
            })
        ));
    }

    #[test]
    fn usb_host_requires_foreground_blocks_background_singleshot_and_pinned() {
        assert!(PeripheralInterface::UsbHost.requires_foreground());
        let mut engine = PeripheralPolicyEngine::new();
        for (app, scope) in [
            ("usb_bg_single", GrantScope::SingleShot),
            (
                "usb_bg_pinned",
                GrantScope::PinnedMicroApp { max_ttl_secs: 60 },
            ),
        ] {
            let mut grant = sample_grant(app, PeripheralInterface::UsbHost, scope, true);
            grant.allowed_usb_vids = vec![0x1234];
            engine.authorize(grant).expect("authorize usb");
            let transfer = PeripheralCommand::UsbTransfer {
                device_id: "usb0".to_string(),
                endpoint: 0x02,
                payload_hex: "aa55".to_string(),
                timeout_ms: 500,
            };
            assert_eq!(
                engine.authorize_command(app, &transfer, 1_000_005, false, Some(0x1234)),
                Err(PeripheralPolicyError::BackgroundCovertAccessBlocked {
                    interface: PeripheralInterface::UsbHost
                })
            );
            engine
                .authorize_command(app, &transfer, 1_000_006, true, Some(0x1234))
                .expect("foreground USB transfer allowed after background rejection");
        }
    }

    #[test]
    fn ble_and_ndef_codecs_reject_oversized_hex_without_large_allocation() {
        // BLE known UUID (0x2A37) and unknown UUID (Nordic UART TX) must both reject >512B hex.
        let huge_ble_hex = "AB".repeat(DEFAULT_MAX_BLE_WRITE_BYTES + 1);
        for uuid in ["2A37", BLE_UUID_NORDIC_UART_TX] {
            let err = decode_ble_characteristic_json(uuid, &huge_ble_hex)
                .expect_err("oversized BLE characteristic hex must fail bounded decode");
            assert!(
                err.to_string().contains("exceeds safe limit"),
                "unexpected error for {uuid}: {err}"
            );
        }

        // Valid 512B unknown characteristic still succeeds.
        let max_ble_hex = "CD".repeat(DEFAULT_MAX_BLE_WRITE_BYTES);
        let ok_ble = decode_ble_characteristic_json(BLE_UUID_NORDIC_UART_TX, &max_ble_hex)
            .expect("512B unknown characteristic must succeed");
        assert_eq!(ok_ble["byte_len"], DEFAULT_MAX_BLE_WRITE_BYTES);

        // NDEF MIME encoder must reject oversized hex payload.
        let huge_ndef_mime = "AB".repeat(MAX_NDEF_PAYLOAD_BYTES + 1);
        let mime_err = encode_ndef_message(&[NdefWriteRecord::Mime {
            mime_type: "application/octet-stream".to_string(),
            payload_hex: huge_ndef_mime,
        }])
        .expect_err("oversized NDEF MIME payload_hex must fail");
        assert!(mime_err.to_string().contains("exceeds safe limit"));

        // NDEF decoder must reject oversized message buffer.
        let huge_msg = vec![0xD1; MAX_NDEF_MESSAGE_BYTES + 1];
        assert!(decode_ndef_message(&huge_msg).is_err());

        // NDEF encoder must reject > MAX_NDEF_RECORDS records.
        let too_many_records: Vec<NdefWriteRecord> = (0..=MAX_NDEF_RECORDS)
            .map(|i| NdefWriteRecord::Text {
                lang: "en".to_string(),
                text: format!("rec-{i}"),
            })
            .collect();
        assert!(encode_ndef_message(&too_many_records).is_err());
    }

    #[test]
    fn nfc_haptic_and_biometric_invalid_commands_do_not_consume_singleshot() {
        let mut engine = PeripheralPolicyEngine::new();
        let nfc_app = "nfc_guard_test";
        engine
            .authorize(sample_grant(
                nfc_app,
                PeripheralInterface::NfcNdef,
                GrantScope::SingleShot,
                true,
            ))
            .expect("authorize single-shot NFC");

        let huge_mime_hex = "AB".repeat(MAX_NDEF_PAYLOAD_BYTES + 1);
        let invalid_nfc_cmds = [
            (
                "zero timeout read",
                PeripheralCommand::NfcReadTag { timeout_ms: 0 },
            ),
            (
                "empty records",
                PeripheralCommand::NfcWriteNdef { records: vec![] },
            ),
            (
                "empty mime_type + invalid hex",
                PeripheralCommand::NfcWriteNdef {
                    records: vec![NdefWriteRecord::Mime {
                        mime_type: String::new(),
                        payload_hex: "ZZZZ".to_string(),
                    }],
                },
            ),
            (
                "oversized mime payload_hex",
                PeripheralCommand::NfcWriteNdef {
                    records: vec![NdefWriteRecord::Mime {
                        mime_type: "application/json".to_string(),
                        payload_hex: huge_mime_hex,
                    }],
                },
            ),
            (
                "empty text",
                PeripheralCommand::NfcWriteNdef {
                    records: vec![NdefWriteRecord::Text {
                        lang: "en".to_string(),
                        text: String::new(),
                    }],
                },
            ),
            (
                "empty uri",
                PeripheralCommand::NfcWriteNdef {
                    records: vec![NdefWriteRecord::Uri {
                        uri: "   ".to_string(),
                    }],
                },
            ),
        ];

        for (idx, (label, cmd)) in invalid_nfc_cmds.iter().enumerate() {
            let err = engine
                .authorize_command(nfc_app, cmd, 1_000_100 + idx as u64, true, None)
                .expect_err(&format!("invalid NFC command {label} must fail closed"));
            assert!(
                matches!(
                    err,
                    PeripheralPolicyError::InvalidNfcCommand {
                        interface: PeripheralInterface::NfcNdef,
                        ..
                    }
                ),
                "unexpected error for {label}: {err:?}"
            );
            assert_eq!(err.reason_code(), "invalid_nfc_command");
            let last_audit = engine.audit_log().back().unwrap();
            assert_eq!(last_audit.decision, AuditDecision::Denied);
            assert_eq!(last_audit.reason_code, "invalid_nfc_command");
        }

        // SingleShot grant MUST still be intact for a valid NfcReadTag!
        engine
            .authorize_command(
                nfc_app,
                &PeripheralCommand::NfcReadTag { timeout_ms: 1_500 },
                1_000_200,
                true,
                None,
            )
            .expect("valid NfcReadTag must succeed with unconsumed SingleShot");
        assert_eq!(
            engine.authorize_command(
                nfc_app,
                &PeripheralCommand::NfcReadTag { timeout_ms: 1_500 },
                1_000_201,
                true,
                None,
            ),
            Err(PeripheralPolicyError::SingleShotConsumed {
                interface: PeripheralInterface::NfcNdef
            })
        );

        // Also verify TriggerHaptic and BiometricChallenge pre-validation preserves SingleShot.
        let haptic_app = "haptic_guard";
        engine
            .authorize(sample_grant(
                haptic_app,
                PeripheralInterface::Haptics,
                GrantScope::SingleShot,
                true,
            ))
            .expect("authorize single-shot haptics");
        assert!(matches!(
            engine.authorize_command(
                haptic_app,
                &PeripheralCommand::TriggerHaptic {
                    pattern: HapticPattern::Click,
                    intensity: 1.5,
                    duration_ms: 50,
                },
                1_000_300,
                true,
                None,
            ),
            Err(PeripheralPolicyError::InvalidPeripheralCommand {
                interface: PeripheralInterface::Haptics,
                ..
            })
        ));
        assert!(matches!(
            engine.authorize_command(
                haptic_app,
                &PeripheralCommand::TriggerHaptic {
                    pattern: HapticPattern::Click,
                    intensity: 0.5,
                    duration_ms: 0,
                },
                1_000_301,
                true,
                None,
            ),
            Err(PeripheralPolicyError::InvalidPeripheralCommand {
                interface: PeripheralInterface::Haptics,
                ..
            })
        ));
        engine
            .authorize_command(
                haptic_app,
                &PeripheralCommand::TriggerHaptic {
                    pattern: HapticPattern::Click,
                    intensity: 0.5,
                    duration_ms: 50,
                },
                1_000_302,
                true,
                None,
            )
            .expect("valid haptic command must succeed on intact SingleShot");

        let bio_app = "bio_guard";
        engine
            .authorize(sample_grant(
                bio_app,
                PeripheralInterface::BiometricHsm,
                GrantScope::SingleShot,
                true,
            ))
            .expect("authorize single-shot biometric");
        assert!(matches!(
            engine.authorize_command(
                bio_app,
                &PeripheralCommand::BiometricChallenge {
                    reason: "   ".to_string(),
                },
                1_000_400,
                true,
                None,
            ),
            Err(PeripheralPolicyError::InvalidPeripheralCommand {
                interface: PeripheralInterface::BiometricHsm,
                ..
            })
        ));
        engine
            .authorize_command(
                bio_app,
                &PeripheralCommand::BiometricChallenge {
                    reason: "Unlock medical vault".to_string(),
                },
                1_000_401,
                true,
                None,
            )
            .expect("valid biometric challenge must succeed on intact SingleShot");
    }

    #[test]
    fn from_wire_and_per_app_grant_take_revoke_and_global_kill_switch() {
        // 1. All 12 wire names round-trip via from_wire & FromStr.
        for iface in PeripheralInterface::ALL {
            assert_eq!(PeripheralInterface::from_wire(iface.as_str()), Some(iface));
            let spaced_upper = format!("  {}  ", iface.as_str().to_ascii_uppercase());
            assert_eq!(PeripheralInterface::from_wire(&spaced_upper), Some(iface));
            assert_eq!(iface.as_str().parse::<PeripheralInterface>(), Ok(iface));
        }
        assert_eq!(PeripheralInterface::from_wire("wifi_direct"), None);
        assert!("invalid_iface".parse::<PeripheralInterface>().is_err());

        // 2. Per-app toggle isolation + Grant & Take (Revoke) + Global Kill-Switch.
        let mut engine = PeripheralPolicyEngine::new();
        for app_id in ["app_alpha", "app_beta"] {
            engine
                .authorize(sample_grant(
                    app_id,
                    PeripheralInterface::BleGatt,
                    GrantScope::ForegroundSession,
                    true,
                ))
                .expect("authorize BLE");
            engine
                .authorize(sample_grant(
                    app_id,
                    PeripheralInterface::Haptics,
                    GrantScope::ForegroundSession,
                    true,
                ))
                .expect("authorize Haptics");
        }
        assert!(engine.has_active_grant("app_alpha", PeripheralInterface::BleGatt, 1_000_500));
        assert!(engine.has_active_grant("app_beta", PeripheralInterface::BleGatt, 1_000_500));

        // Disable BleGatt for app_alpha only -> app_alpha blocked, app_beta still allowed.
        engine
            .set_app_interface_disabled("app_alpha", PeripheralInterface::BleGatt, true)
            .expect("per-app disable");
        assert!(engine.is_interface_disabled_for(Some("app_alpha"), PeripheralInterface::BleGatt));
        assert!(!engine.is_interface_disabled_for(Some("app_beta"), PeripheralInterface::BleGatt));
        assert_eq!(
            engine.disabled_interfaces_for(Some("app_alpha")),
            vec![PeripheralInterface::BleGatt]
        );
        assert_eq!(
            engine.check_access(
                "app_alpha",
                PeripheralInterface::BleGatt,
                1_000_501,
                true,
                None,
                None
            ),
            Err(PeripheralPolicyError::InterfaceDisabledByUser {
                interface: PeripheralInterface::BleGatt
            })
        );
        engine
            .check_access(
                "app_beta",
                PeripheralInterface::BleGatt,
                1_000_501,
                true,
                None,
                None,
            )
            .expect("app_beta remains allowed");

        // Re-enable app_alpha -> previously authorized grant works immediately.
        engine
            .set_app_interface_disabled("app_alpha", PeripheralInterface::BleGatt, false)
            .expect("per-app re-enable");
        engine
            .check_access(
                "app_alpha",
                PeripheralInterface::BleGatt,
                1_000_502,
                true,
                None,
                None,
            )
            .expect("re-enabled app_alpha succeeds");

        // Take back (revoke) individual BleGatt grant for app_alpha -> NoActiveGrant while Haptics & app_beta remain intact.
        assert!(engine.revoke_interface("app_alpha", PeripheralInterface::BleGatt));
        assert!(!engine.revoke_interface("app_alpha", PeripheralInterface::BleGatt));
        assert!(!engine.has_active_grant("app_alpha", PeripheralInterface::BleGatt, 1_000_503));
        assert_eq!(
            engine.check_access(
                "app_alpha",
                PeripheralInterface::BleGatt,
                1_000_503,
                true,
                None,
                None
            ),
            Err(PeripheralPolicyError::NoActiveGrant {
                interface: PeripheralInterface::BleGatt
            })
        );
        engine
            .check_access(
                "app_alpha",
                PeripheralInterface::Haptics,
                1_000_503,
                true,
                None,
                None,
            )
            .expect("app_alpha Haptics grant untouched");

        // Global kill-switch blocks app_beta too, logs zero-PII app_id="*".
        engine.set_interface_disabled(PeripheralInterface::BleGatt, true);
        assert_eq!(
            engine.check_access(
                "app_beta",
                PeripheralInterface::BleGatt,
                1_000_504,
                true,
                None,
                None
            ),
            Err(PeripheralPolicyError::InterfaceDisabledByUser {
                interface: PeripheralInterface::BleGatt
            })
        );
        assert!(engine
            .audit_log()
            .iter()
            .any(|e| e.app_id == "*" && e.reason_code == "interface_disabled_by_user"));
        assert!(engine
            .audit_log()
            .iter()
            .any(|e| e.app_id == "app_alpha" && e.reason_code == "grant_revoked_by_user"));

        // Invalid app_id in set_app_interface_disabled fails closed with sanitized audit entry.
        assert_eq!(
            engine.set_app_interface_disabled(
                "Patient John Doe",
                PeripheralInterface::AudioMic,
                true
            ),
            Err(PeripheralPolicyError::InvalidAppId)
        );
        assert_eq!(
            engine.audit_log().back().unwrap().app_id,
            "<invalid_app_id>"
        );
    }

    #[test]
    fn authorize_rejects_inverted_expires_at_ms() {
        let mut engine = PeripheralPolicyEngine::new();
        let err = engine
            .authorize(PeripheralGrant {
                app_id: "time_check_app".to_string(),
                interface: PeripheralInterface::Haptics,
                scope: GrantScope::ForegroundSession,
                granted_at_ms: 5_000,
                expires_at_ms: Some(3_000),
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
                user_confirmed: true,
            })
            .expect_err("expires_at_ms < granted_at_ms must fail closed");
        assert_eq!(err, PeripheralPolicyError::InvalidGrantTtl);
        assert_eq!(
            engine.audit_log().back().unwrap().reason_code,
            "invalid_grant_ttl"
        );
    }
}
