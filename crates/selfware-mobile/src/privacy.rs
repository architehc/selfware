//! Sovereign Air-Gap Privacy Engine for `selfware-mobile`.
//!
//! Enforces strict zero-cloud egress by default (`PrivacyMode::SovereignDeviceOnly`),
//! tracks every blocked outbound attempt in [`PrivacyLedger`], verifies pinned SHA-256
//! HuggingFace model weights, and mirrors Selfware's SSRF / host-spoofing hardening
//! when optional private LAN pairing is explicitly enabled.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tracing::warn;

/// Network egress policy for the mobile runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    /// Strict air-gap default: zero cloud inference, zero remote Micro-App fetches,
    /// `cloud_bytes_sent` is strictly `0`. Only explicit user-initiated downloads of
    /// pinned SHA-256 HuggingFace model artifacts are permitted.
    #[default]
    #[serde(alias = "SovereignDeviceOnly")]
    SovereignDeviceOnly,
    /// Optional user-enabled mode allowing inference and pairing against verified
    /// RFC1918 / loopback / Tailscale `.ts.net` private LAN compute nodes only.
    /// Public cloud hosts and spoofed URLs remain strictly blocked.
    #[serde(alias = "AllowPrivateLanPairing")]
    AllowPrivateLanPairing,
}

impl PrivacyMode {
    /// Convert a C-ABI numeric discriminant into a [`PrivacyMode`].
    pub const fn from_ffi_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::SovereignDeviceOnly),
            1 => Some(Self::AllowPrivateLanPairing),
            _ => None,
        }
    }

    /// Convert this mode into its C-ABI numeric discriminant.
    pub const fn to_ffi_code(self) -> u8 {
        match self {
            Self::SovereignDeviceOnly => 0,
            Self::AllowPrivateLanPairing => 1,
        }
    }
}

/// Purpose of a requested outbound network operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressPurpose {
    /// Model inference request to an HTTP endpoint.
    Inference,
    /// Attempt to fetch a remote Micro-App bundle or UI definition (always forbidden).
    MicroAppFetch,
    /// Explicit user-initiated download of a pinned SHA-256 GGUF model from HuggingFace.
    VerifiedModelDownload,
    /// Pairing handshake or health probe against a user's private LAN Selfware node.
    LanPairing,
}

/// Physical control and privacy classification of an endpoint URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointPrivacyTier {
    /// On-device loopback (`127.0.0.1`, `[::1]`, exact `localhost`).
    SovereignLoopback,
    /// Private LAN / Tailscale compute (RFC1918, CGNAT `100.64.0.0/10`, IPv6 ULA
    /// `fc00::/7`, `.local`, `.lan`, `.ts.net`).
    PrivateLanCompute,
    /// Official HuggingFace Hub (`huggingface.co`).
    HuggingFaceHub,
    /// Public cloud, untrusted host, tunnel, or malformed/spoofed URL.
    ExternalCloud,
}

/// Pinned mobile model artifact metadata verified by exact HTTPS URL and SHA-256 digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedModelArtifact {
    /// Canonical Selfware model identifier.
    pub model_id: &'static str,
    /// Quantization format (e.g., `UD-Q6_K_XL`, `IQ4_XS_RCO`).
    pub quant_format: &'static str,
    /// Exact pinned HTTPS download URL on `huggingface.co`.
    pub url: &'static str,
    /// Expected lowercase hex SHA-256 digest of the GGUF artifact.
    pub sha256: &'static str,
    /// Expected exact size in bytes.
    pub size_bytes: u64,
    /// Default KV-cache precision on mobile (`RotatedQ4_0`).
    pub kv_precision: &'static str,
}

/// Exact pinned HuggingFace model artifacts approved for explicit user download.
///
/// Digests and URLs mirror Selfware's verified boot model catalog (`src/boot/model.rs`).
pub const PINNED_MOBILE_MODELS: &[PinnedModelArtifact] = &[
    PinnedModelArtifact {
        model_id: "functiongemma-270m-it",
        quant_format: "UD-Q6_K_XL",
        url: "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
        sha256: "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        size_bytes: 286_162_144,
        kv_precision: "Q8_0",
    },
    PinnedModelArtifact {
        model_id: "boot-assistant",
        quant_format: "UD-Q6_K_XL",
        url: "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
        sha256: "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        size_bytes: 286_162_144,
        kv_precision: "Q8_0",
    },
    PinnedModelArtifact {
        model_id: "lfm3-1.7b-gsq-1gb",
        quant_format: "IQ4_XS_RCO",
        url: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        sha256: "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        size_bytes: 999_984_736,
        kv_precision: "RotatedQ4_0",
    },
    PinnedModelArtifact {
        model_id: "lfm3-1.7b-gsq-slq",
        quant_format: "Q6_K_SLQ",
        url: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        sha256: "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        size_bytes: 1_587_721_664,
        kv_precision: "RotatedQ4_0",
    },
    PinnedModelArtifact {
        model_id: "ternary-bonsai-2.5-27b-ptq1",
        quant_format: "PTQ1_0",
        url: "https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF/resolve/main/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        sha256: "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
        size_bytes: 5_993_834_848,
        kv_precision: "RotatedQ4_0",
    },
    PinnedModelArtifact {
        model_id: "inkling-2-mini-gsq-rco-q2k-xl",
        quant_format: "Q2_K_XL",
        url: "https://huggingface.co/ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF/resolve/main/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
        sha256: "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0",
        size_bytes: 9_792_516_224,
        kv_precision: "RotatedQ4_0",
    },
];

/// Canonical 12-interface order matching `ALL_PERIPHERAL_INTERFACES` in `src/cli/mobile_cmd.rs`.
pub const ALL_PERIPHERAL_INTERFACES: &[&str] = &[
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
pub const SENSITIVE_INTERFACES: &[&str] = &[
    "audio_mic",
    "camera_optical",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "local_gnss",
    "biometric_hsm",
];

/// Hardware interfaces blocked from background execution (`app_in_foreground` required).
pub const FOREGROUND_ONLY_INTERFACES: &[&str] = &[
    "audio_mic",
    "camera_optical",
    "nfc_ndef",
    "local_gnss",
    "biometric_hsm",
];

/// Return `true` when `model_id` (or short slug) identifies a desktop-only model
/// (`ternary-bonsai-2.5-27b-ptq1` or `inkling-2-mini-gsq-rco-q2k-xl`) that must
/// never be loaded directly onto mobile phone RAM.
pub fn is_desktop_only_model(model_id: &str) -> bool {
    matches!(
        model_id.trim().to_ascii_lowercase().as_str(),
        "ternary-bonsai-2.5-27b-ptq1" | "bonsai" | "inkling-2-mini-gsq-rco-q2k-xl" | "inkling"
    )
}

/// Look up a pinned mobile model artifact by `model_id` (or canonical short slug).
pub fn find_pinned_model(model_id: &str) -> Option<&'static PinnedModelArtifact> {
    let trimmed = model_id.trim();
    if let Some(exact) = PINNED_MOBILE_MODELS.iter().find(|m| m.model_id == trimmed) {
        return Some(exact);
    }
    let alias = match trimmed.to_ascii_lowercase().as_str() {
        "gemma" | "boot-assistant" | "functiongemma-270m-it" => "functiongemma-270m-it",
        "lfm3" | "lfm3-1.7b-gsq-1gb" => "lfm3-1.7b-gsq-1gb",
        "slq" | "lfm3-1.7b-gsq-slq" => "lfm3-1.7b-gsq-slq",
        "bonsai" | "ternary-bonsai-2.5-27b-ptq1" => "ternary-bonsai-2.5-27b-ptq1",
        "inkling" | "inkling-2-mini-gsq-rco-q2k-xl" => "inkling-2-mini-gsq-rco-q2k-xl",
        _ => return None,
    };
    PINNED_MOBILE_MODELS.iter().find(|m| m.model_id == alias)
}

/// Look up a pinned mobile model artifact by exact download URL.
pub fn find_pinned_model_by_url(url: &str) -> Option<&'static PinnedModelArtifact> {
    PINNED_MOBILE_MODELS.iter().find(|m| m.url == url)
}

/// Verification record for an on-device model shown in the Privacy Ledger UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedModelBadge {
    /// Canonical model identifier (e.g., `functiongemma-270m-it`, `lfm3-1.7b-gsq-1gb`).
    pub model_id: String,
    /// Quantization format (e.g., `UD-Q6_K_XL`, `IQ4_XS_RCO`).
    pub quant_format: String,
    /// Whether the local GGUF artifact passed cryptographic SHA-256 verification.
    pub sha256_verified: bool,
    /// Verified artifact size in bytes.
    pub size_bytes: u64,
    /// Active KV-cache precision (e.g., `RotatedQ4_0`).
    pub kv_precision: String,
}

/// Typed errors returned by the Sovereign Air-Gap Privacy Engine.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PrivacyError {
    /// Outbound URL was syntactically invalid, used a disallowed scheme, or contained
    /// unsafe authority components (userinfo, percent-encoding, backslashes).
    #[error("air-gap blocked malformed or unsafe endpoint URL: {reason}")]
    MalformedOrUnsafeEndpoint {
        /// Human-readable reason the URL failed strict authority validation.
        reason: String,
    },
    /// Air-Gap Hard Lock (`SovereignDeviceOnly`) rejected an outbound inference,
    /// LAN pairing, or remote Micro-App fetch request.
    #[error("air-gap hard lock blocked {purpose:?} egress in SovereignDeviceOnly mode")]
    AirGapBlocked {
        /// The blocked egress purpose.
        purpose: EgressPurpose,
    },
    /// Remote Micro-App fetching is unconditionally forbidden (App Store 2.5.2 compliance).
    #[error("remote Micro-App fetch is permanently forbidden under all privacy modes")]
    MicroAppFetchForbidden,
    /// Model download URL was not an exact pinned HTTPS SHA-256 HuggingFace artifact.
    #[error("model download blocked: URL is not an exact pinned SHA-256 HuggingFace artifact")]
    UnpinnedModelDownload,
    /// Private LAN pairing mode rejected a public cloud or spoofed endpoint.
    #[error("private LAN pairing blocked non-LAN endpoint classified as {tier:?}")]
    PublicHostBlocked {
        /// The rejected classification tier.
        tier: EndpointPrivacyTier,
    },
    /// Attempted to record LAN egress while strictly air-gapped.
    #[error("cannot record LAN egress bytes while in SovereignDeviceOnly mode")]
    LanEgressDisabled,
    /// Model verification failed because the model ID is not in the pinned catalog.
    #[error("unknown pinned model id: {model_id}")]
    UnknownPinnedModel {
        /// Unrecognized model identifier.
        model_id: String,
    },
    /// Model verification failed due to byte size or SHA-256 mismatch.
    #[error("SHA-256 verification failed for {model_id}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// Model identifier whose digest failed verification.
        model_id: String,
        /// Expected pinned SHA-256 digest.
        expected: String,
        /// Observed SHA-256 digest.
        actual: String,
    },
    /// Model verification failed to read the local artifact file.
    #[error("failed to read model artifact for {model_id}: {reason}")]
    ArtifactReadError {
        /// Model identifier being verified.
        model_id: String,
        /// Underlying I/O error description.
        reason: String,
    },
    /// Peripheral interface name is not in [`ALL_PERIPHERAL_INTERFACES`].
    #[error("unknown mobile peripheral interface '{interface_name}'")]
    UnknownPeripheralInterface {
        /// Unrecognized peripheral interface name.
        interface_name: String,
    },
    /// Foreground-only peripheral interface was requested while app is backgrounded.
    #[error("foreground-only peripheral '{interface_name}' blocked while app is backgrounded")]
    ForegroundOnlyBlocked {
        /// Blocked foreground-only peripheral interface name.
        interface_name: String,
    },
    /// Sensitive peripheral interface requires explicit `user_confirmed: true` consent.
    #[error(
        "sensitive peripheral '{interface_name}' requires explicit user_confirmed: true consent"
    )]
    SensitiveConsentRequired {
        /// Sensitive peripheral interface name requiring explicit confirmation.
        interface_name: String,
    },
    /// Foreground consent request omitted a user-facing reason.
    #[error("foreground consent request requires a non-empty reason")]
    InvalidConsentReason,
    /// Redirect or DNS-rebinding attempt was blocked by socket outcome inspection.
    #[error("network socket outcome blocked ({kind}): {detail}")]
    SocketPolicyViolation {
        /// Violation class (`redirect_blocked`, `dns_rebind_blocked`, `unexpected_cloud_egress`).
        kind: &'static str,
        /// Diagnostic detail.
        detail: String,
    },
    /// Air-Gap Hard Lock refused to start a transfer or timed out awaiting transfer quiescence.
    #[error("air-gap policy controller blocked transfer or quiescence timed out: {reason}")]
    AirGapQuiescenceFailed {
        /// Diagnostic detail.
        reason: String,
    },
}

/// Measurement posture of OS-level network sockets (`URLSession` / `NWPathMonitor` / `OkHttp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsSocketMeasurementState {
    /// OS-level network sockets have not yet reported telemetry to the Rust core.
    #[default]
    Unmeasured,
    /// OS socket layer reported `0` outbound and inbound bytes across all sockets.
    MeasuredZero,
    /// OS socket layer reported authorized private-LAN or pinned-model bytes only (`0` cloud bytes).
    MeasuredLanOrPinnedOnly,
    /// OS socket layer observed unexpected external cloud bytes or socket policy violation.
    MeasuredCloudNonZero,
}

/// Real network socket telemetry outcome reported by iOS (`URLSession`) or Android (`OkHttp`)
/// into [`PrivacyLedger::record_socket_outcome`] via `sw_mobile_record_network_outcome`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkSocketOutcome {
    /// Target HTTP(S) endpoint URL for the socket operation (if applicable).
    #[serde(default, alias = "url", alias = "endpoint")]
    pub endpoint_url: Option<String>,
    /// Declared [`EgressPurpose`] of the socket operation.
    #[serde(default)]
    pub purpose: Option<EgressPurpose>,
    /// Actual bytes transmitted over the OS socket.
    #[serde(default, alias = "bytes_sent", alias = "sent_bytes")]
    pub tx_bytes: u64,
    /// Actual bytes received over the OS socket.
    #[serde(default, alias = "bytes_received", alias = "received_bytes")]
    pub rx_bytes: u64,
    /// Observed HTTP response status code (if an HTTP response arrived).
    #[serde(default, alias = "status_code")]
    pub http_status: Option<u16>,
    /// Resolved peer IP literal observed at socket connect time (checked for DNS rebinding).
    #[serde(default, alias = "peer_ip")]
    pub resolved_ip: Option<String>,
    /// `true` when the platform HTTP client blocked an HTTP `3xx` redirect.
    #[serde(default, alias = "redirect_blocked")]
    pub blocked_redirect: bool,
    /// `true` when the platform DNS/socket hook blocked a DNS-rebinding resolution.
    #[serde(default, alias = "dns_rebind_blocked")]
    pub blocked_dns_rebind: bool,
    /// Optional authoritative report from the platform socket monitor confirming zero OS socket bytes.
    #[serde(default, alias = "zero_egress_measured")]
    pub os_socket_measured_zero: Option<bool>,
    /// Optional count of currently in-flight OS socket transfers.
    #[serde(default, alias = "in_flight_transfers")]
    pub active_transfers: Option<u64>,
    /// When `Some(true)`, engages the Air-Gap Hard Lock, closes any verified download window,
    /// and transitions to `SovereignDeviceOnly`.
    #[serde(default, alias = "engage_air_gap_hard_lock", alias = "lock_air_gap")]
    pub air_gap_hard_lock_transition: Option<bool>,
    /// When `Some(true)`, explicitly unlocks the one-shot verified HuggingFace download window;
    /// when `Some(false)`, closes it immediately.
    #[serde(default)]
    pub unlock_verified_download_window: Option<bool>,
}

const fn default_quiescent_true() -> bool {
    true
}

/// Auditable privacy state exposed to SwiftUI / Jetpack Compose and the C-ABI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyLedger {
    /// Active privacy mode (`SovereignDeviceOnly` by default).
    pub privacy_mode: PrivacyMode,
    /// Total cloud bytes transmitted across core + reported OS sockets (ALWAYS `0` in `SovereignDeviceOnly`).
    pub cloud_bytes_sent: u64,
    /// Cloud bytes transmitted directly by the pure-Rust core (`0` — Rust core never opens cloud sockets).
    #[serde(default)]
    pub core_only_cloud_bytes_sent: u64,
    /// Total cloud bytes received across reported OS sockets.
    #[serde(default)]
    pub cloud_bytes_received: u64,
    /// Total bytes transmitted to user-paired private LAN nodes.
    pub lan_bytes_sent: u64,
    /// Total bytes received from user-paired private LAN nodes.
    #[serde(default)]
    pub lan_bytes_received: u64,
    /// Total bytes received from explicit user-unlocked pinned SHA-256 model downloads.
    #[serde(default)]
    pub pinned_download_bytes_received: u64,
    /// Enforces on-device speech recognition / TTS only (`true` by default).
    pub on_device_voice_only: bool,
    /// Cryptographically verified on-device models registered on this device.
    pub verified_models: Vec<VerifiedModelBadge>,
    /// Cumulative count of outbound network requests blocked by the Air-Gap Hard Lock.
    pub egress_blocks: u64,
    /// Cumulative count of HTTP `3xx` redirects blocked by the platform socket layer.
    #[serde(default)]
    pub redirect_blocks: u64,
    /// Cumulative count of DNS-rebinding attempts blocked by the platform socket layer.
    #[serde(default)]
    pub dns_rebind_blocks: u64,
    /// Explicit user-unlocked window permitting pinned SHA-256 HuggingFace model downloads
    /// while in `SovereignDeviceOnly` (`false` by default; reset to `false` on Air-Gap lock).
    #[serde(default)]
    pub verified_download_window_unlocked: bool,
    /// Count of currently active OS socket transfers reported to this ledger.
    #[serde(default)]
    pub active_socket_transfers: u64,
    /// `true` when zero network transfers are currently in flight.
    #[serde(default = "default_quiescent_true")]
    pub air_gap_quiescent: bool,
    /// Honest measurement posture of OS-level sockets (`Unmeasured` until platform reports).
    #[serde(default)]
    pub os_socket_measurement_state: OsSocketMeasurementState,
    /// `true` ONLY when `os_socket_measurement_state == MeasuredZero` AND zero cloud/LAN bytes
    /// were transmitted or received (`AGENTS.md` Rule 3).
    #[serde(default)]
    pub whole_app_zero_egress_verified: bool,
    /// Peripheral interfaces granted explicit foreground consent in this session.
    #[serde(default)]
    pub granted_interfaces: Vec<String>,
    /// Cumulative count of peripheral consent requests blocked by foreground/sensitive gates.
    #[serde(default)]
    pub consent_blocks: u64,
}

impl Default for PrivacyLedger {
    fn default() -> Self {
        Self::new(PrivacyMode::SovereignDeviceOnly)
    }
}

impl PrivacyLedger {
    /// Construct a new [`PrivacyLedger`] with zero cloud/LAN telemetry and
    /// `on_device_voice_only = true`.
    ///
    /// Note (`AGENTS.md` Rule 3): `os_socket_measurement_state` starts as
    /// [`OsSocketMeasurementState::Unmeasured`] and `whole_app_zero_egress_verified`
    /// starts `false` until the platform socket layer reports [`OsSocketMeasurementState::MeasuredZero`].
    pub fn new(privacy_mode: PrivacyMode) -> Self {
        Self {
            privacy_mode,
            cloud_bytes_sent: 0,
            core_only_cloud_bytes_sent: 0,
            cloud_bytes_received: 0,
            lan_bytes_sent: 0,
            lan_bytes_received: 0,
            pinned_download_bytes_received: 0,
            on_device_voice_only: true,
            verified_models: Vec::new(),
            egress_blocks: 0,
            redirect_blocks: 0,
            dns_rebind_blocks: 0,
            verified_download_window_unlocked: false,
            active_socket_transfers: 0,
            air_gap_quiescent: true,
            os_socket_measurement_state: OsSocketMeasurementState::Unmeasured,
            whole_app_zero_egress_verified: false,
            granted_interfaces: Vec::new(),
            consent_blocks: 0,
        }
    }

    fn recompute_zero_egress_posture(&mut self) {
        self.air_gap_quiescent = self.active_socket_transfers == 0;
        if self.cloud_bytes_sent > 0 || self.cloud_bytes_received > 0 {
            self.os_socket_measurement_state = OsSocketMeasurementState::MeasuredCloudNonZero;
        } else if (self.lan_bytes_sent > 0
            || self.lan_bytes_received > 0
            || self.pinned_download_bytes_received > 0)
            && self.os_socket_measurement_state == OsSocketMeasurementState::MeasuredZero
        {
            self.os_socket_measurement_state = OsSocketMeasurementState::MeasuredLanOrPinnedOnly;
        }
        self.whole_app_zero_egress_verified = self.os_socket_measurement_state
            == OsSocketMeasurementState::MeasuredZero
            && self.cloud_bytes_sent == 0
            && self.core_only_cloud_bytes_sent == 0
            && self.cloud_bytes_received == 0
            && self.lan_bytes_sent == 0
            && self.lan_bytes_received == 0
            && self.pinned_download_bytes_received == 0;
    }

    /// Returns `true` when operating in strict `SovereignDeviceOnly` mode with zero cloud egress.
    pub fn is_airgapped(&self) -> bool {
        self.privacy_mode == PrivacyMode::SovereignDeviceOnly
            && self.cloud_bytes_sent == 0
            && self.core_only_cloud_bytes_sent == 0
    }

    /// Update the active [`PrivacyMode`]. Transitioning into `SovereignDeviceOnly`
    /// automatically closes any open `verified_download_window_unlocked`.
    pub fn set_privacy_mode(&mut self, mode: PrivacyMode) {
        self.privacy_mode = mode;
        if mode == PrivacyMode::SovereignDeviceOnly {
            self.verified_download_window_unlocked = false;
        }
        self.recompute_zero_egress_posture();
    }

    /// Explicitly unlock the verified pinned-model download window for user-initiated
    /// SHA-256-pinned HuggingFace GGUF downloads.
    pub fn unlock_verified_download_window(&mut self) {
        self.verified_download_window_unlocked = true;
    }

    /// Close the verified pinned-model download window immediately.
    pub fn close_verified_download_window(&mut self) {
        self.verified_download_window_unlocked = false;
    }

    /// Engage the Air-Gap Hard Lock: switch to `SovereignDeviceOnly` and reset
    /// `verified_download_window_unlocked = false`.
    pub fn lock_air_gap(&mut self) {
        self.privacy_mode = PrivacyMode::SovereignDeviceOnly;
        self.verified_download_window_unlocked = false;
        self.recompute_zero_egress_posture();
    }

    /// Register or update a [`VerifiedModelBadge`] in the ledger.
    pub fn register_verified_model(&mut self, badge: VerifiedModelBadge) {
        if let Some(existing) = self
            .verified_models
            .iter_mut()
            .find(|m| m.model_id == badge.model_id)
        {
            *existing = badge;
        } else {
            self.verified_models.push(badge);
        }
    }

    /// Record bytes transmitted to an authorized private LAN node.
    ///
    /// Fails closed in `SovereignDeviceOnly` mode and increments `egress_blocks`.
    pub fn record_lan_egress(&mut self, bytes: u64) -> Result<(), PrivacyError> {
        if self.privacy_mode != PrivacyMode::AllowPrivateLanPairing {
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            return Err(PrivacyError::LanEgressDisabled);
        }
        self.lan_bytes_sent = self.lan_bytes_sent.saturating_add(bytes);
        self.recompute_zero_egress_posture();
        Ok(())
    }

    /// Record an authoritative OS network socket outcome into the ledger, enforcing
    /// redirect/DNS-rebinding blocks, Air-Gap Hard Lock transitions, and honest
    /// `os_socket_measurement_state` / `whole_app_zero_egress_verified` accounting.
    pub fn record_socket_outcome(
        &mut self,
        outcome: &NetworkSocketOutcome,
    ) -> Result<(), PrivacyError> {
        if let Some(unlock) = outcome.unlock_verified_download_window {
            self.verified_download_window_unlocked = unlock;
        }
        if outcome.air_gap_hard_lock_transition == Some(true) {
            self.lock_air_gap();
        }
        if let Some(active) = outcome.active_transfers {
            self.active_socket_transfers = active;
            self.air_gap_quiescent = active == 0;
        }

        if outcome.blocked_redirect {
            self.redirect_blocks = self.redirect_blocks.saturating_add(1);
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            self.recompute_zero_egress_posture();
            return Err(PrivacyError::SocketPolicyViolation {
                kind: "redirect_blocked",
                detail: "HTTP 3xx redirect blocked by sovereign mobile socket policy".to_string(),
            });
        }

        if outcome.blocked_dns_rebind {
            self.dns_rebind_blocks = self.dns_rebind_blocks.saturating_add(1);
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            self.recompute_zero_egress_posture();
            return Err(PrivacyError::SocketPolicyViolation {
                kind: "dns_rebind_blocked",
                detail: "DNS rebinding blocked by sovereign mobile socket policy".to_string(),
            });
        }

        // If a resolved peer IP was reported for a LAN operation, verify it is strictly
        // loopback / RFC1918 / Tailscale CGNAT / IPv6 ULA (never IMDS or public internet).
        if let Some(ref ip_raw) = outcome.resolved_ip {
            let trimmed_ip = ip_raw.trim();
            if !trimmed_ip.is_empty() {
                let ip = IpAddr::from_str(trimmed_ip).map_err(|_| {
                    self.dns_rebind_blocks = self.dns_rebind_blocks.saturating_add(1);
                    self.egress_blocks = self.egress_blocks.saturating_add(1);
                    PrivacyError::SocketPolicyViolation {
                        kind: "dns_rebind_blocked",
                        detail: format!("malformed resolved socket IP '{trimmed_ip}'"),
                    }
                })?;
                let is_lan_purpose = matches!(
                    outcome.purpose,
                    Some(EgressPurpose::LanPairing | EgressPurpose::Inference)
                );
                if is_lan_purpose && !is_allowed_private_or_loopback_ip(ip) {
                    self.dns_rebind_blocks = self.dns_rebind_blocks.saturating_add(1);
                    self.egress_blocks = self.egress_blocks.saturating_add(1);
                    self.recompute_zero_egress_posture();
                    return Err(PrivacyError::SocketPolicyViolation {
                        kind: "dns_rebind_blocked",
                        detail: format!(
                            "hostname resolved to non-LAN / IMDS IP '{ip}' during LAN operation"
                        ),
                    });
                }
            }
        }

        let classified_tier = outcome
            .endpoint_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(classify_endpoint_privacy_tier);

        if outcome.tx_bytes > 0 || outcome.rx_bytes > 0 {
            match (outcome.purpose, classified_tier) {
                (
                    Some(EgressPurpose::VerifiedModelDownload),
                    Some(EndpointPrivacyTier::HuggingFaceHub),
                ) => {
                    self.pinned_download_bytes_received = self
                        .pinned_download_bytes_received
                        .saturating_add(outcome.rx_bytes);
                    if self.os_socket_measurement_state
                        != OsSocketMeasurementState::MeasuredCloudNonZero
                    {
                        self.os_socket_measurement_state =
                            OsSocketMeasurementState::MeasuredLanOrPinnedOnly;
                    }
                }
                (
                    _,
                    Some(
                        EndpointPrivacyTier::SovereignLoopback
                        | EndpointPrivacyTier::PrivateLanCompute,
                    ),
                )
                | (Some(EgressPurpose::LanPairing), None) => {
                    if self.privacy_mode != PrivacyMode::AllowPrivateLanPairing {
                        self.egress_blocks = self.egress_blocks.saturating_add(1);
                        self.recompute_zero_egress_posture();
                        return Err(PrivacyError::LanEgressDisabled);
                    }
                    self.lan_bytes_sent = self.lan_bytes_sent.saturating_add(outcome.tx_bytes);
                    self.lan_bytes_received =
                        self.lan_bytes_received.saturating_add(outcome.rx_bytes);
                    if self.os_socket_measurement_state
                        != OsSocketMeasurementState::MeasuredCloudNonZero
                    {
                        self.os_socket_measurement_state =
                            OsSocketMeasurementState::MeasuredLanOrPinnedOnly;
                    }
                }
                _ => {
                    // Honest telemetry (`AGENTS.md` Rule 3): record observed external cloud bytes
                    // immediately and mark `MeasuredCloudNonZero` before returning an error.
                    self.cloud_bytes_sent = self.cloud_bytes_sent.saturating_add(outcome.tx_bytes);
                    self.cloud_bytes_received =
                        self.cloud_bytes_received.saturating_add(outcome.rx_bytes);
                    self.egress_blocks = self.egress_blocks.saturating_add(1);
                    self.os_socket_measurement_state =
                        OsSocketMeasurementState::MeasuredCloudNonZero;
                    self.recompute_zero_egress_posture();
                    return Err(PrivacyError::SocketPolicyViolation {
                        kind: "unexpected_cloud_egress",
                        detail: "OS socket layer reported external/unclassified network bytes"
                            .to_string(),
                    });
                }
            }
        } else if outcome.os_socket_measured_zero == Some(true)
            && self.cloud_bytes_sent == 0
            && self.cloud_bytes_received == 0
        {
            if self.lan_bytes_sent == 0
                && self.lan_bytes_received == 0
                && self.pinned_download_bytes_received == 0
            {
                self.os_socket_measurement_state = OsSocketMeasurementState::MeasuredZero;
            } else {
                self.os_socket_measurement_state =
                    OsSocketMeasurementState::MeasuredLanOrPinnedOnly;
            }
        }

        self.recompute_zero_egress_posture();
        Ok(())
    }

    /// Authorize or block an outbound network request against the Sovereign Air-Gap policy.
    ///
    /// Every denied request increments `self.egress_blocks` before returning a typed
    /// [`PrivacyError`].
    pub fn authorize_network_egress(
        &mut self,
        endpoint_url: &str,
        purpose: EgressPurpose,
    ) -> Result<(), PrivacyError> {
        let trimmed = endpoint_url.trim();
        let parsed = match parse_strict_http_url(trimmed) {
            Ok(p) => p,
            Err(reason) => {
                self.egress_blocks = self.egress_blocks.saturating_add(1);
                warn!(purpose = ?purpose, reason = %reason, "air-gap blocked malformed endpoint");
                return Err(PrivacyError::MalformedOrUnsafeEndpoint { reason });
            }
        };
        if let Some(reason) = check_ssrf_metadata_url(trimmed) {
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            warn!(purpose = ?purpose, reason = %reason, "air-gap blocked SSRF/metadata endpoint");
            return Err(PrivacyError::MalformedOrUnsafeEndpoint { reason });
        }

        // Remote Micro-App fetching is unconditionally forbidden under every mode
        // (App Store Guideline 2.5.2 & zero remote-bundle execution policy).
        if purpose == EgressPurpose::MicroAppFetch {
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            warn!("air-gap blocked forbidden MicroAppFetch egress");
            return Err(PrivacyError::MicroAppFetchForbidden);
        }

        // P0 #4: Enforce `SovereignDeviceOnly` Air-Gap Hard Lock BEFORE `VerifiedModelDownload`!
        // In `SovereignDeviceOnly`, every outbound request — including `VerifiedModelDownload` —
        // is rejected unless the user has explicitly opened `verified_download_window_unlocked`.
        if self.privacy_mode == PrivacyMode::SovereignDeviceOnly
            && (purpose != EgressPurpose::VerifiedModelDownload
                || !self.verified_download_window_unlocked)
        {
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            warn!(
                purpose = ?purpose,
                download_window_unlocked = self.verified_download_window_unlocked,
                "air-gap hard lock blocked outbound egress in SovereignDeviceOnly mode"
            );
            return Err(PrivacyError::AirGapBlocked { purpose });
        }

        if purpose == EgressPurpose::VerifiedModelDownload {
            if parsed.scheme == "https"
                && parsed.port.is_none()
                && parsed.tier == EndpointPrivacyTier::HuggingFaceHub
                && parsed.normalized_host == "huggingface.co"
                && !trimmed.contains('?')
                && !trimmed.contains('#')
                && !trimmed.contains("..")
                && find_pinned_model_by_url(trimmed).is_some()
            {
                return Ok(());
            }
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            warn!("air-gap blocked unpinned or non-HTTPS model download");
            return Err(PrivacyError::UnpinnedModelDownload);
        }

        match parsed.tier {
            EndpointPrivacyTier::SovereignLoopback | EndpointPrivacyTier::PrivateLanCompute => {
                Ok(())
            }
            other => {
                self.egress_blocks = self.egress_blocks.saturating_add(1);
                warn!(purpose = ?purpose, tier = ?other, "private LAN pairing blocked non-LAN host");
                Err(PrivacyError::PublicHostBlocked { tier: other })
            }
        }
    }

    /// Evaluate and record an explicit foreground peripheral consent request.
    ///
    /// Fails closed (incrementing `consent_blocks`) when:
    /// - `interface_name` is not in [`ALL_PERIPHERAL_INTERFACES`]
    /// - `reason` is empty
    /// - `interface_name` is in [`FOREGROUND_ONLY_INTERFACES`] while `!app_in_foreground`
    /// - `interface_name` is in [`SENSITIVE_INTERFACES`] and `user_confirmed != Some(true)`
    ///
    /// Returns `Ok(true)` when granted, or `Ok(false)` when a non-sensitive interface was
    /// explicitly declined (`user_confirmed == Some(false)`).
    pub fn request_foreground_consent(
        &mut self,
        interface_name: &str,
        reason: &str,
        app_in_foreground: bool,
        user_confirmed: Option<bool>,
    ) -> Result<bool, PrivacyError> {
        let iface = interface_name.trim();
        let Some(&canonical) = ALL_PERIPHERAL_INTERFACES.iter().find(|&&i| i == iface) else {
            self.consent_blocks = self.consent_blocks.saturating_add(1);
            return Err(PrivacyError::UnknownPeripheralInterface {
                interface_name: iface.to_string(),
            });
        };
        if reason.trim().is_empty() {
            self.consent_blocks = self.consent_blocks.saturating_add(1);
            return Err(PrivacyError::InvalidConsentReason);
        }
        if FOREGROUND_ONLY_INTERFACES.contains(&canonical) && !app_in_foreground {
            self.consent_blocks = self.consent_blocks.saturating_add(1);
            return Err(PrivacyError::ForegroundOnlyBlocked {
                interface_name: canonical.to_string(),
            });
        }
        if SENSITIVE_INTERFACES.contains(&canonical) && user_confirmed != Some(true) {
            self.consent_blocks = self.consent_blocks.saturating_add(1);
            return Err(PrivacyError::SensitiveConsentRequired {
                interface_name: canonical.to_string(),
            });
        }
        if user_confirmed == Some(false) {
            return Ok(false);
        }
        if !self.granted_interfaces.iter().any(|g| g == canonical) {
            self.granted_interfaces.push(canonical.to_string());
        }
        Ok(true)
    }
}

/// Cryptographically verify in-memory model bytes against a pinned SHA-256 artifact.
pub fn verify_model_artifact_bytes(
    model_id: &str,
    bytes: &[u8],
) -> Result<VerifiedModelBadge, PrivacyError> {
    let spec = find_pinned_model(model_id).ok_or_else(|| PrivacyError::UnknownPinnedModel {
        model_id: model_id.to_string(),
    })?;
    let actual = hex::encode(Sha256::digest(bytes));
    if actual != spec.sha256 || bytes.len() as u64 != spec.size_bytes {
        return Err(PrivacyError::ChecksumMismatch {
            model_id: model_id.to_string(),
            expected: spec.sha256.to_string(),
            actual,
        });
    }
    Ok(VerifiedModelBadge {
        model_id: spec.model_id.to_string(),
        quant_format: spec.quant_format.to_string(),
        sha256_verified: true,
        size_bytes: spec.size_bytes,
        kv_precision: spec.kv_precision.to_string(),
    })
}

/// Lock-free + condvar-coordinated Air-Gap Hard Lock policy controller that tracks
/// active transfers, broadcasts immediate transfer cancellation on hard-lock transitions,
/// and awaits full network quiescence (`active_transfers == 0`).
#[derive(Clone)]
pub struct AirGapPolicyController {
    inner: Arc<AirGapPolicyInner>,
}

struct AirGapPolicyInner {
    hard_locked: AtomicBool,
    cancel_epoch: AtomicU64,
    active_transfers: AtomicUsize,
    quiesce_mu: Mutex<()>,
    quiesce_cv: Condvar,
}

impl std::fmt::Debug for AirGapPolicyController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AirGapPolicyController")
            .field("hard_locked", &self.is_hard_locked())
            .field("cancel_epoch", &self.cancel_epoch())
            .field("active_transfers", &self.active_transfers())
            .finish()
    }
}

impl Default for AirGapPolicyController {
    fn default() -> Self {
        Self::new(PrivacyMode::SovereignDeviceOnly)
    }
}

impl AirGapPolicyController {
    /// Construct a new [`AirGapPolicyController`] initialized from `initial_mode`.
    pub fn new(initial_mode: PrivacyMode) -> Self {
        Self {
            inner: Arc::new(AirGapPolicyInner {
                hard_locked: AtomicBool::new(initial_mode == PrivacyMode::SovereignDeviceOnly),
                cancel_epoch: AtomicU64::new(0),
                active_transfers: AtomicUsize::new(0),
                quiesce_mu: Mutex::new(()),
                quiesce_cv: Condvar::new(),
            }),
        }
    }

    /// Returns `true` when the Air-Gap Hard Lock is engaged.
    pub fn is_hard_locked(&self) -> bool {
        self.inner.hard_locked.load(Ordering::Acquire)
    }

    /// Monotonic cancellation epoch incremented every time [`Self::engage_hard_lock`] runs.
    pub fn cancel_epoch(&self) -> u64 {
        self.inner.cancel_epoch.load(Ordering::Acquire)
    }

    /// Count of currently active network transfers tracked by this controller.
    pub fn active_transfers(&self) -> usize {
        self.inner.active_transfers.load(Ordering::Acquire)
    }

    /// Returns `true` when zero network transfers are currently active.
    pub fn is_quiescent(&self) -> bool {
        self.active_transfers() == 0
    }

    /// Permit authorized LAN or pinned-download transfers (`hard_locked = false`).
    pub fn allow_authorized_transfers(&self) {
        self.inner.hard_locked.store(false, Ordering::Release);
    }

    /// Engage the Air-Gap Hard Lock immediately, incrementing `cancel_epoch` so all
    /// in-flight [`ScopedAirGapTransferGuard`] holders see `is_cancelled() == true`.
    pub fn engage_hard_lock(&self) -> u64 {
        self.inner.hard_locked.store(true, Ordering::Release);
        self.inner.cancel_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Engage the Air-Gap Hard Lock and block up to `timeout` until `active_transfers == 0`.
    pub fn engage_hard_lock_and_await_quiescence(
        &self,
        timeout: Duration,
    ) -> Result<u64, PrivacyError> {
        let epoch = self.engage_hard_lock();
        if self.active_transfers() == 0 {
            return Ok(epoch);
        }
        let deadline = Instant::now() + timeout;
        let mut guard = self
            .inner
            .quiesce_mu
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        while self.active_transfers() > 0 {
            let now = Instant::now();
            if now >= deadline {
                return Err(PrivacyError::AirGapQuiescenceFailed {
                    reason: format!(
                        "{} transfer(s) remained active after {:?} hard-lock drain window",
                        self.active_transfers(),
                        timeout
                    ),
                });
            }
            let wait_for = deadline.saturating_duration_since(now);
            let (next_guard, _) = self
                .inner
                .quiesce_cv
                .wait_timeout(guard, wait_for)
                .unwrap_or_else(|p| p.into_inner());
            guard = next_guard;
        }
        Ok(epoch)
    }

    /// Begin a tracked network transfer, failing closed if the Air-Gap Hard Lock is engaged.
    pub fn begin_transfer(&self) -> Result<ScopedAirGapTransferGuard, PrivacyError> {
        let start_epoch = self.cancel_epoch();
        if self.is_hard_locked() {
            return Err(PrivacyError::AirGapQuiescenceFailed {
                reason: "cannot start network transfer while Air-Gap Hard Lock is engaged"
                    .to_string(),
            });
        }
        self.inner.active_transfers.fetch_add(1, Ordering::AcqRel);
        // Double-check after incrementing so a racing `engage_hard_lock()` never misses us.
        if self.is_hard_locked() || self.cancel_epoch() != start_epoch {
            let prev = self.inner.active_transfers.fetch_sub(1, Ordering::AcqRel);
            if prev == 1 {
                let _g = self
                    .inner
                    .quiesce_mu
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                self.inner.quiesce_cv.notify_all();
            }
            return Err(PrivacyError::AirGapQuiescenceFailed {
                reason: "Air-Gap Hard Lock engaged concurrently during transfer startup"
                    .to_string(),
            });
        }
        Ok(ScopedAirGapTransferGuard {
            inner: Arc::clone(&self.inner),
            start_epoch,
        })
    }
}

/// RAII transfer guard returned by [`AirGapPolicyController::begin_transfer`].
pub struct ScopedAirGapTransferGuard {
    inner: Arc<AirGapPolicyInner>,
    start_epoch: u64,
}

impl ScopedAirGapTransferGuard {
    /// Returns `true` if the Air-Gap Hard Lock was engaged after this transfer started.
    pub fn is_cancelled(&self) -> bool {
        self.inner.hard_locked.load(Ordering::Acquire)
            || self.inner.cancel_epoch.load(Ordering::Acquire) != self.start_epoch
    }
}

impl Drop for ScopedAirGapTransferGuard {
    fn drop(&mut self) {
        let prev = self.inner.active_transfers.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            let _g = self
                .inner
                .quiesce_mu
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            self.inner.quiesce_cv.notify_all();
        }
    }
}

/// Fail-closed metric wrapper used by [`StrictPrivacySnapshot`] (`P1 #7`).
///
/// Missing, unmeasured, or corrupted privacy/security fields resolve strictly to
/// [`StrictPrivacyMetric::UnknownBlocked`] — **never** `0 B`!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "status", content = "value")]
pub enum StrictPrivacyMetric<T> {
    /// Verified measured value from an authoritative runtime or OS-socket source.
    Measured(T),
    /// Field was missing, unmeasured, or invalid — fail-closed (`UNKNOWN / BLOCKED`, never `0 B`).
    UnknownBlocked,
}

impl<T> StrictPrivacyMetric<T> {
    /// Returns `true` when this metric holds an authoritative [`Self::Measured`] value.
    pub const fn is_measured(&self) -> bool {
        matches!(self, Self::Measured(_))
    }
}

/// Fail-closed audit snapshot of privacy & egress posture (`P1 #7`, `AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrictPrivacySnapshot {
    /// Active privacy mode (`UnknownBlocked` if missing or unrecognized).
    pub privacy_mode: StrictPrivacyMetric<PrivacyMode>,
    /// Rust-core cloud egress bytes (`UnknownBlocked` if missing).
    pub core_only_cloud_bytes_sent: StrictPrivacyMetric<u64>,
    /// Whole-app OS-socket cloud egress bytes (`UnknownBlocked` when OS sockets are `Unmeasured` or field is missing).
    pub os_socket_cloud_bytes_sent: StrictPrivacyMetric<u64>,
    /// Private LAN egress bytes (`UnknownBlocked` if missing).
    pub lan_bytes_sent: StrictPrivacyMetric<u64>,
    /// Blocked egress attempt count (`UnknownBlocked` if missing).
    pub egress_blocks: StrictPrivacyMetric<u64>,
    /// On-device-only voice guarantee (`UnknownBlocked` if missing).
    pub on_device_voice_only: StrictPrivacyMetric<bool>,
    /// Whole-app zero-egress verification flag (`true` ONLY when OS sockets are `MeasuredZero`).
    pub whole_app_zero_egress_verified: StrictPrivacyMetric<bool>,
    /// `true` whenever ANY required privacy/security field is `UnknownBlocked` or cloud egress > 0.
    pub blocked_by_unknown_or_violation: bool,
    /// Honest human-readable badge (`"0 B (OS-Verified)"`, `"0 B Core / OS Unmeasured (Blocked)"`, or `"UNKNOWN (BLOCKED)"`).
    pub egress_display_badge: String,
}

impl StrictPrivacySnapshot {
    /// Construct an honest [`StrictPrivacySnapshot`] from a live [`PrivacyLedger`].
    pub fn from_ledger(ledger: &PrivacyLedger) -> Self {
        let os_cloud = match ledger.os_socket_measurement_state {
            OsSocketMeasurementState::Unmeasured => StrictPrivacyMetric::UnknownBlocked,
            OsSocketMeasurementState::MeasuredZero
            | OsSocketMeasurementState::MeasuredLanOrPinnedOnly
            | OsSocketMeasurementState::MeasuredCloudNonZero => {
                StrictPrivacyMetric::Measured(ledger.cloud_bytes_sent)
            }
        };
        let blocked = !os_cloud.is_measured()
            || ledger.cloud_bytes_sent > 0
            || ledger.core_only_cloud_bytes_sent > 0
            || !ledger.on_device_voice_only;
        let badge = if ledger.cloud_bytes_sent > 0 || ledger.core_only_cloud_bytes_sent > 0 {
            format!("VIOLATION ({} B cloud)", ledger.cloud_bytes_sent)
        } else if ledger.whole_app_zero_egress_verified {
            "0 B (OS-Verified)".to_string()
        } else if matches!(
            ledger.os_socket_measurement_state,
            OsSocketMeasurementState::MeasuredLanOrPinnedOnly
        ) {
            format!("0 B Cloud / {} B LAN", ledger.lan_bytes_sent)
        } else {
            "UNKNOWN (BLOCKED — OS Sockets Unmeasured)".to_string()
        };
        Self {
            privacy_mode: StrictPrivacyMetric::Measured(ledger.privacy_mode),
            core_only_cloud_bytes_sent: StrictPrivacyMetric::Measured(
                ledger.core_only_cloud_bytes_sent,
            ),
            os_socket_cloud_bytes_sent: os_cloud,
            lan_bytes_sent: StrictPrivacyMetric::Measured(ledger.lan_bytes_sent),
            egress_blocks: StrictPrivacyMetric::Measured(ledger.egress_blocks),
            on_device_voice_only: StrictPrivacyMetric::Measured(ledger.on_device_voice_only),
            whole_app_zero_egress_verified: StrictPrivacyMetric::Measured(
                ledger.whole_app_zero_egress_verified,
            ),
            blocked_by_unknown_or_violation: blocked,
            egress_display_badge: badge,
        }
    }

    /// Parse a JSON privacy ledger payload strictly fail-closed: any omitted, null, or
    /// malformed field resolves to [`StrictPrivacyMetric::UnknownBlocked`] (NEVER `0 B`!).
    pub fn from_json_strict(raw: &Value) -> Self {
        let root = raw.get("ledger").unwrap_or(raw);
        let privacy_mode = root
            .get("privacy_mode")
            .and_then(|v| serde_json::from_value::<PrivacyMode>(v.clone()).ok())
            .map(StrictPrivacyMetric::Measured)
            .unwrap_or(StrictPrivacyMetric::UnknownBlocked);
        let core_only = root
            .get("core_only_cloud_bytes_sent")
            .and_then(Value::as_u64)
            .map(StrictPrivacyMetric::Measured)
            .unwrap_or(StrictPrivacyMetric::UnknownBlocked);
        let os_state = root
            .get("os_socket_measurement_state")
            .and_then(|v| serde_json::from_value::<OsSocketMeasurementState>(v.clone()).ok());
        let os_cloud = match (
            os_state,
            root.get("cloud_bytes_sent").and_then(Value::as_u64),
        ) {
            (
                Some(
                    OsSocketMeasurementState::MeasuredZero
                    | OsSocketMeasurementState::MeasuredLanOrPinnedOnly
                    | OsSocketMeasurementState::MeasuredCloudNonZero,
                ),
                Some(bytes),
            ) => StrictPrivacyMetric::Measured(bytes),
            _ => StrictPrivacyMetric::UnknownBlocked,
        };
        let lan_bytes = root
            .get("lan_bytes_sent")
            .and_then(Value::as_u64)
            .map(StrictPrivacyMetric::Measured)
            .unwrap_or(StrictPrivacyMetric::UnknownBlocked);
        let egress_blocks = root
            .get("egress_blocks")
            .and_then(Value::as_u64)
            .map(StrictPrivacyMetric::Measured)
            .unwrap_or(StrictPrivacyMetric::UnknownBlocked);
        let voice_only = root
            .get("on_device_voice_only")
            .and_then(Value::as_bool)
            .map(StrictPrivacyMetric::Measured)
            .unwrap_or(StrictPrivacyMetric::UnknownBlocked);
        let whole_app_zero = match (
            os_state,
            root.get("whole_app_zero_egress_verified")
                .and_then(Value::as_bool),
        ) {
            (Some(OsSocketMeasurementState::MeasuredZero), Some(true)) => {
                StrictPrivacyMetric::Measured(true)
            }
            (Some(_), Some(false)) => StrictPrivacyMetric::Measured(false),
            _ => StrictPrivacyMetric::UnknownBlocked,
        };

        let any_unknown = !privacy_mode.is_measured()
            || !core_only.is_measured()
            || !os_cloud.is_measured()
            || !lan_bytes.is_measured()
            || !egress_blocks.is_measured()
            || !voice_only.is_measured()
            || !whole_app_zero.is_measured();
        let cloud_violation = matches!(core_only, StrictPrivacyMetric::Measured(b) if b > 0)
            || matches!(os_cloud, StrictPrivacyMetric::Measured(b) if b > 0)
            || matches!(voice_only, StrictPrivacyMetric::Measured(false));
        let blocked = any_unknown || cloud_violation;
        let badge = if cloud_violation {
            "VIOLATION (BLOCKED)".to_string()
        } else if any_unknown {
            "UNKNOWN (BLOCKED)".to_string()
        } else if matches!(whole_app_zero, StrictPrivacyMetric::Measured(true)) {
            "0 B (OS-Verified)".to_string()
        } else if let StrictPrivacyMetric::Measured(lan) = lan_bytes {
            format!("0 B Cloud / {lan} B LAN")
        } else {
            "UNKNOWN (BLOCKED)".to_string()
        };

        Self {
            privacy_mode,
            core_only_cloud_bytes_sent: core_only,
            os_socket_cloud_bytes_sent: os_cloud,
            lan_bytes_sent: lan_bytes,
            egress_blocks,
            on_device_voice_only: voice_only,
            whole_app_zero_egress_verified: whole_app_zero,
            blocked_by_unknown_or_violation: blocked,
            egress_display_badge: badge,
        }
    }
}

/// Open a local GGUF model file once with `O_CLOEXEC | O_NOFOLLOW`, verify that the
/// opened descriptor is a regular non-symlink file matching the pinned byte size and
/// exact `SHA-256` digest, rewind the descriptor to offset `0`, and return
/// `(VerifiedModelBadge, File)` so the neural loader maps **the exact same open `File`
/// descriptor** without reopening the filesystem path (`P1 #6` zero-TOCTOU guarantee).
pub fn open_and_verify_pinned_model_fd(
    model_id: &str,
    path: &Path,
) -> Result<(VerifiedModelBadge, File), PrivacyError> {
    let spec = find_pinned_model(model_id).ok_or_else(|| PrivacyError::UnknownPinnedModel {
        model_id: model_id.to_string(),
    })?;

    let sym_meta = fs::symlink_metadata(path).map_err(|e| PrivacyError::ArtifactReadError {
        model_id: model_id.to_string(),
        reason: e.to_string(),
    })?;
    if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
        return Err(PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: "refusing to load symlinked or non-regular model artifact".to_string(),
        });
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: e.to_string(),
        })?;

    let meta = file
        .metadata()
        .map_err(|e| PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: e.to_string(),
        })?;
    if !meta.file_type().is_file() {
        return Err(PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: "refusing to load non-regular model artifact".to_string(),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if sym_meta.dev() != meta.dev() || sym_meta.ino() != meta.ino() {
            return Err(PrivacyError::ArtifactReadError {
                model_id: model_id.to_string(),
                reason: "detected concurrent inode swap during model open (TOCTOU blocked)"
                    .to_string(),
            });
        }
    }
    if meta.len() != spec.size_bytes {
        return Err(PrivacyError::ChecksumMismatch {
            model_id: model_id.to_string(),
            expected: format!("{} ({} bytes)", spec.sha256, spec.size_bytes),
            actual: format!("size mismatch ({} bytes)", meta.len()),
        });
    }

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total_bytes: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| PrivacyError::ArtifactReadError {
                model_id: model_id.to_string(),
                reason: e.to_string(),
            })?;
        if n == 0 {
            break;
        }
        total_bytes = total_bytes.saturating_add(n as u64);
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != spec.sha256 || total_bytes != spec.size_bytes {
        return Err(PrivacyError::ChecksumMismatch {
            model_id: model_id.to_string(),
            expected: spec.sha256.to_string(),
            actual,
        });
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: format!("failed rewinding verified model fd: {e}"),
        })?;
    let badge = VerifiedModelBadge {
        model_id: spec.model_id.to_string(),
        quant_format: spec.quant_format.to_string(),
        sha256_verified: true,
        size_bytes: spec.size_bytes,
        kv_precision: spec.kv_precision.to_string(),
    };
    Ok((badge, file))
}

/// Stream-verify a local GGUF model file against a pinned SHA-256 artifact without
/// loading the entire file into RAM.
///
/// Delegates directly to [`open_and_verify_pinned_model_fd`] (`O_CLOEXEC | O_NOFOLLOW`).
pub fn verify_model_file(model_id: &str, path: &Path) -> Result<VerifiedModelBadge, PrivacyError> {
    open_and_verify_pinned_model_fd(model_id, path).map(|(badge, _file)| badge)
}

/// Classify an endpoint URL by physical control and privacy tier, failing closed
/// to [`EndpointPrivacyTier::ExternalCloud`] on any malformed or spoofed URL.
pub fn classify_endpoint_privacy_tier(endpoint_url: &str) -> EndpointPrivacyTier {
    match parse_strict_http_url(endpoint_url.trim()) {
        Ok(parsed) => parsed.tier,
        Err(_) => EndpointPrivacyTier::ExternalCloud,
    }
}

#[derive(Debug, Clone)]
struct ParsedEndpoint {
    scheme: String,
    normalized_host: String,
    port: Option<u16>,
    tier: EndpointPrivacyTier,
}

fn is_imds_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_link_local() || ip == Ipv4Addr::new(100, 100, 100, 200)
}

fn is_imds_ipv6(ip: Ipv6Addr) -> bool {
    if ip == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254) {
        return true;
    }
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_imds_ipv4(mapped);
    }
    if let Some(compat) = ip.to_ipv4() {
        if !ip.is_loopback() && !ip.is_unspecified() {
            return is_imds_ipv4(compat);
        }
    }
    false
}

fn is_private_or_cgnat_ipv4(ip: Ipv4Addr) -> bool {
    if is_imds_ipv4(ip) {
        return false;
    }
    let [a, b, _, _] = ip.octets();
    a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 100 && (64..=127).contains(&b))
}

fn is_allowed_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_unspecified()
                && !v4.is_broadcast()
                && !v4.is_multicast()
                && !is_imds_ipv4(v4)
                && (v4.is_loopback() || is_private_or_cgnat_ipv4(v4))
        }
        IpAddr::V6(v6) => {
            if v6.is_unspecified() || v6.is_multicast() || is_imds_ipv6(v6) {
                return false;
            }
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return !is_imds_ipv4(mapped)
                    && (mapped.is_loopback() || is_private_or_cgnat_ipv4(mapped));
            }
            let seg0 = v6.segments()[0];
            if (seg0 & 0xffc0) == 0xfe80 || v6.segments()[..6] == [0, 0, 0, 0, 0, 0] {
                return false;
            }
            (seg0 & 0xfe00) == 0xfc00
        }
    }
}

fn domain_matches_registrable(host: &str, registrable: &str) -> bool {
    host == registrable
        || (host.len() > registrable.len()
            && host.ends_with(registrable)
            && host.as_bytes()[host.len() - registrable.len() - 1] == b'.')
}

fn domain_has_suffix_label(host: &str, suffix_with_dot: &str) -> bool {
    host.len() > suffix_with_dot.len() && host.ends_with(suffix_with_dot)
}

fn is_non_canonical_numeric_ip_label(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if label.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some(rest) = label.strip_prefix("0x") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit());
    }
    false
}

fn parse_strict_port(port_str: &str) -> Result<u16, String> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid port syntax".to_string());
    }
    let port = port_str
        .parse::<u16>()
        .map_err(|_| "port out of range".to_string())?;
    if port == 0 {
        return Err("port 0 is not allowed".to_string());
    }
    Ok(port)
}

fn parse_strict_http_url(raw: &str) -> Result<ParsedEndpoint, String> {
    if raw.is_empty() {
        return Err("empty URL".to_string());
    }
    if raw
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("URL contains whitespace, control characters, or backslashes".to_string());
    }

    let Some((scheme_raw, remainder)) = raw.split_once("://") else {
        return Err("missing scheme separator".to_string());
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!("unsupported URL scheme '{scheme}'"));
    }

    let authority_end = remainder.find(['/', '?', '#']).unwrap_or(remainder.len());
    let authority = &remainder[..authority_end];
    if authority.is_empty() {
        return Err("empty URL authority".to_string());
    }
    if authority.contains('@') {
        return Err("embedded URL credentials/userinfo are forbidden".to_string());
    }
    if authority.contains('%') {
        return Err("percent-encoding in URL authority is forbidden".to_string());
    }

    // Bracketed IPv6 literal.
    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ip_str, rest)) = after_open.split_once(']') else {
            return Err("unclosed IPv6 literal bracket".to_string());
        };
        let port = if rest.is_empty() {
            None
        } else if let Some(port_str) = rest.strip_prefix(':') {
            Some(parse_strict_port(port_str)?)
        } else {
            return Err("unexpected trailing characters after IPv6 literal".to_string());
        };
        let ip = Ipv6Addr::from_str(ip_str).map_err(|_| "invalid IPv6 literal".to_string())?;
        let tier = if is_imds_ipv6(ip) {
            EndpointPrivacyTier::ExternalCloud
        } else if ip.is_loopback() {
            EndpointPrivacyTier::SovereignLoopback
        } else if let Some(v4) = ip.to_ipv4_mapped() {
            if is_imds_ipv4(v4) {
                EndpointPrivacyTier::ExternalCloud
            } else if v4.is_loopback() {
                EndpointPrivacyTier::SovereignLoopback
            } else if is_private_or_cgnat_ipv4(v4) {
                EndpointPrivacyTier::PrivateLanCompute
            } else {
                EndpointPrivacyTier::ExternalCloud
            }
        } else if let Some(v4) = ip
            .to_ipv4()
            .filter(|_| !ip.is_loopback() && !ip.is_unspecified())
        {
            if is_imds_ipv4(v4) {
                EndpointPrivacyTier::ExternalCloud
            } else if v4.is_loopback() {
                EndpointPrivacyTier::SovereignLoopback
            } else if is_private_or_cgnat_ipv4(v4) {
                EndpointPrivacyTier::PrivateLanCompute
            } else {
                EndpointPrivacyTier::ExternalCloud
            }
        } else if (ip.segments()[0] & 0xfe00) == 0xfc00 {
            EndpointPrivacyTier::PrivateLanCompute
        } else {
            EndpointPrivacyTier::ExternalCloud
        };
        return Ok(ParsedEndpoint {
            scheme,
            normalized_host: format!("[{ip}]"),
            port,
            tier,
        });
    }

    if authority.contains('[') || authority.contains(']') {
        return Err("unexpected bracket in non-IPv6 authority".to_string());
    }

    let (host_raw, port) = if let Some((h, p)) = authority.split_once(':') {
        if p.contains(':') {
            return Err("unbracketed IPv6 or multiple colons in authority".to_string());
        }
        (h, Some(parse_strict_port(p)?))
    } else {
        (authority, None)
    };

    if host_raw.is_empty() {
        return Err("empty host".to_string());
    }

    // Strict canonical IPv4 literal check (rejects octal/hex/shortened IPv4).
    if let Ok(ipv4) = Ipv4Addr::from_str(host_raw) {
        let tier = if is_imds_ipv4(ipv4) {
            EndpointPrivacyTier::ExternalCloud
        } else if ipv4.is_loopback() {
            EndpointPrivacyTier::SovereignLoopback
        } else if is_private_or_cgnat_ipv4(ipv4) {
            EndpointPrivacyTier::PrivateLanCompute
        } else {
            EndpointPrivacyTier::ExternalCloud
        };
        return Ok(ParsedEndpoint {
            scheme,
            normalized_host: ipv4.to_string(),
            port,
            tier,
        });
    }

    // Validate DNS hostname strictly.
    let lowered = host_raw.to_ascii_lowercase();
    let host = lowered.strip_suffix('.').unwrap_or(&lowered);
    if host.is_empty() || host.len() > 253 {
        return Err("invalid DNS host length".to_string());
    }

    let labels: Vec<&str> = host.split('.').collect();
    for label in &labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("invalid DNS label in host".to_string());
        }
    }

    // Reject non-canonical numeric/octal/hex IP obfuscations (e.g. `0x7f000001`,
    // `2130706433`, `0177.0.0.1`, `127.1`).
    if labels.iter().all(|l| is_non_canonical_numeric_ip_label(l)) {
        return Err("non-canonical numeric IP literal is forbidden".to_string());
    }

    let tier = if host == "localhost" {
        EndpointPrivacyTier::SovereignLoopback
    } else if domain_has_suffix_label(host, ".local")
        || domain_has_suffix_label(host, ".lan")
        || domain_has_suffix_label(host, ".ts.net")
    {
        EndpointPrivacyTier::PrivateLanCompute
    } else if domain_matches_registrable(host, "huggingface.co") {
        EndpointPrivacyTier::HuggingFaceHub
    } else {
        EndpointPrivacyTier::ExternalCloud
    };

    Ok(ParsedEndpoint {
        scheme,
        normalized_host: host.to_string(),
        port,
        tier,
    })
}

fn parse_inet_aton_part(part: &str) -> Option<(u64, bool)> {
    if part.is_empty() {
        return None;
    }
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return u64::from_str_radix(hex, 16).ok().map(|v| (v, true));
    }
    if part.len() > 1 && part.starts_with('0') && part.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return u64::from_str_radix(&part[1..], 8).ok().map(|v| (v, true));
    }
    if part.bytes().all(|b| b.is_ascii_digit()) {
        return part.parse::<u64>().ok().map(|v| (v, false));
    }
    None
}

fn parse_inet_aton_ipv4(host: &str) -> Option<(Ipv4Addr, bool)> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut vals = Vec::with_capacity(parts.len());
    let mut nonstandard = parts.len() != 4;
    for part in &parts {
        let (v, part_nonstd) = parse_inet_aton_part(part)?;
        vals.push(v);
        nonstandard |= part_nonstd;
    }
    let addr = match vals.len() {
        1 => {
            if vals[0] > 0xFFFF_FFFF {
                return None;
            }
            vals[0] as u32
        }
        2 => {
            if vals[0] > 0xFF || vals[1] > 0x00FF_FFFF {
                return None;
            }
            ((vals[0] << 24) | vals[1]) as u32
        }
        3 => {
            if vals[0] > 0xFF || vals[1] > 0xFF || vals[2] > 0xFFFF {
                return None;
            }
            ((vals[0] << 24) | (vals[1] << 16) | vals[2]) as u32
        }
        4 => {
            if vals.iter().any(|&v| v > 0xFF) {
                return None;
            }
            ((vals[0] << 24) | (vals[1] << 16) | (vals[2] << 8) | vals[3]) as u32
        }
        _ => return None,
    };
    Some((Ipv4Addr::from(addr), nonstandard))
}

fn is_ssrf_blocked_ipv4(ip: Ipv4Addr, nonstandard: bool) -> bool {
    is_imds_ipv4(ip) || (nonstandard && ip.is_loopback())
}

fn is_ssrf_blocked_ipv6_str(raw: &str) -> bool {
    let ip_str = raw.split('%').next().unwrap_or(raw).trim();
    let Ok(ip6) = Ipv6Addr::from_str(ip_str) else {
        return false;
    };
    is_imds_ipv6(ip6)
}

fn contains_cloud_metadata_host(lower: &str) -> bool {
    lower.contains("metadata.google.internal")
        || lower.contains("metadata.goog")
        || lower.contains("169.254.169.254")
        || lower.contains("100.100.100.200")
        || lower.contains("fd00:ec2::254")
}

fn token_targets_ssrf_metadata(token: &str) -> bool {
    let trimmed = token
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';'));
    if trimmed.is_empty() {
        return false;
    }
    let has_scheme = trimmed.contains("://");
    let after_scheme = if let Some((_, rest)) = trimmed.split_once("://") {
        rest
    } else {
        trimmed
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if has_scheme && authority.contains('@') {
        return true;
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);

    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            if is_ssrf_blocked_ipv6_str(&rest[..end]) {
                return true;
            }
        }
    } else {
        let host = host_port.split(':').next().unwrap_or(host_port);
        let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
        if host_lower == "metadata.google.internal"
            || host_lower.ends_with(".metadata.google.internal")
            || host_lower == "metadata.goog"
        {
            return true;
        }
        if let Some((ip, nonstandard)) = parse_inet_aton_ipv4(host) {
            if is_ssrf_blocked_ipv4(ip, nonstandard) {
                return true;
            }
        }
        if is_ssrf_blocked_ipv6_str(host_port) {
            return true;
        }
    }
    false
}

fn is_imds_bare_token(token: &str) -> bool {
    let trimmed = token
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';'));
    if trimmed.is_empty() {
        return false;
    }
    let after_scheme = if let Some((_, rest)) = trimmed.split_once("://") {
        rest
    } else {
        trimmed
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return is_ssrf_blocked_ipv6_str(&rest[..end]);
        }
    } else {
        let host = host_port.split(':').next().unwrap_or(host_port);
        if let Some((ip, nonstandard)) = parse_inet_aton_ipv4(host) {
            if is_ssrf_blocked_ipv4(ip, nonstandard) {
                return true;
            }
        }
        if is_ssrf_blocked_ipv6_str(host_port) {
            return true;
        }
    }
    false
}

fn push_query_and_kv_candidates<'a>(s: &'a str, candidates: &mut Vec<&'a str>) {
    for seg in s.split(['&', ';']) {
        let seg = seg.trim();
        if seg.is_empty() {
            continue;
        }
        candidates.push(seg);
        if let Some((_, rhs)) = seg.split_once('=') {
            let rhs = rhs.trim();
            if !rhs.is_empty() {
                candidates.push(rhs);
            }
        }
    }
}

fn token_hits_ssrf_text(tok: &str) -> bool {
    if tok.is_empty() {
        return false;
    }
    let mut candidates = vec![tok];
    if let Some((_, query_and_frag)) = tok.split_once('?') {
        let query = query_and_frag.split('#').next().unwrap_or(query_and_frag);
        push_query_and_kv_candidates(query, &mut candidates);
    }
    if let Some((_, frag)) = tok.split_once('#') {
        push_query_and_kv_candidates(frag, &mut candidates);
    }
    push_query_and_kv_candidates(tok, &mut candidates);
    for cand in candidates {
        let cand = if cand.starts_with('[') && cand.contains("://") {
            cand.trim_matches(|c| matches!(c, '[' | ']'))
        } else {
            cand
        };
        if (cand.contains("://") || cand.starts_with('[')) && token_targets_ssrf_metadata(cand) {
            return true;
        }
        if is_imds_bare_token(cand) {
            return true;
        }
    }
    false
}

fn check_ssrf_metadata_in_text(text: &str) -> Option<String> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let split_hit = lower
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '(' | ')' | '<' | '>' | '"' | '\'' | '`' | ',' | ';' | '{' | '}' | '|'
                )
        })
        .any(token_hits_ssrf_text);
    if contains_cloud_metadata_host(&lower) || split_hit {
        return Some(
            "Blocked cloud metadata / SSRF or embedded-userinfo endpoint (`169.254.169.254` / `metadata.google.internal` / `[fd00:ec2::254]` / `100.100.100.200` / userinfo)".to_string(),
        );
    }
    None
}

/// Check whether a URL or endpoint string targets a cloud IMDS endpoint, uses
/// non-standard numeric IP obfuscation (`0x7f000001`, `0177.0.0.1`, `2130706433`),
/// or embeds `user:pass@` URL credentials.
pub fn check_ssrf_metadata_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if contains_cloud_metadata_host(&lower)
        || token_targets_ssrf_metadata(&lower)
        || lower
            .split(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '(' | ')' | '<' | '>' | '"' | '\'' | '`' | ',' | ';' | '{' | '}' | '|'
                    )
            })
            .any(token_hits_ssrf_text)
    {
        return Some(
            "Blocked cloud metadata / SSRF or embedded-userinfo endpoint (`169.254.169.254` / `metadata.google.internal` / `[fd00:ec2::254]` / `100.100.100.200` / userinfo)".to_string(),
        );
    }
    None
}

/// Recursively scan a [`serde_json::Value`] tree (including nested JSON-encoded strings,
/// array items, and object keys/values) for cloud IMDS SSRF endpoints or URL userinfo.
pub fn scan_json_value_for_ssrf_metadata(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::String(s) => {
            if let Some(reason) = check_ssrf_metadata_in_text(s) {
                return Some(reason);
            }
            let trimmed = s.trim_start();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(s) {
                    if let Some(reason) = scan_json_value_for_ssrf_metadata(&parsed) {
                        return Some(reason);
                    }
                }
            }
            None
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                if let Some(reason) = scan_json_value_for_ssrf_metadata(item) {
                    return Some(reason);
                }
            }
            None
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if let Some(reason) = check_ssrf_metadata_in_text(k) {
                    return Some(reason);
                }
                if let Some(reason) = scan_json_value_for_ssrf_metadata(v) {
                    return Some(reason);
                }
            }
            None
        }
        _ => None,
    }
}

fn contains_token_prefixed(haystack: &str, prefix: &str, min_suffix_len: usize) -> bool {
    for (idx, _) in haystack.match_indices(prefix) {
        let left_ok = idx == 0
            || !haystack[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if !left_ok {
            continue;
        }
        let rest = &haystack[idx + prefix.len()..];
        let suffix_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            .count();
        if suffix_len >= min_suffix_len {
            return true;
        }
    }
    false
}

/// Return `true` when `text` contains disallowed raw secrets/keys (`swpq1`, PEM
/// `-----BEGIN`, `sk_live_`, `sk-`, `ghp_`, `AKIA`, `Bearer `, `device_key_32`)
/// or fabricated raw `selfware.toml` keys/sections (`allowed_paths =`, `endpoint =`,
/// `api_key =`, `[safety]`, `[agent]`, `[models.]`).
pub fn contains_disallowed_secret_or_config_export(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("swpq1")
        || lower.contains("-----begin")
        || lower.contains("sk_live_")
        || lower.contains("ghp_")
        || lower.contains("device_key_32")
        || lower.contains("allowed_paths =")
        || lower.contains("allowed_paths=")
        || lower.contains("endpoint =")
        || lower.contains("endpoint=")
        || lower.contains("api_key =")
        || lower.contains("api_key=")
        || lower.contains("[safety]")
        || lower.contains("[agent]")
        || lower.contains("[models.")
    {
        return true;
    }
    if contains_token_prefixed(&lower, "sk-", 4)
        || contains_token_prefixed(text, "AKIA", 4)
        || contains_token_prefixed(&lower, "bearer ", 5)
    {
        return true;
    }
    false
}

// ============================================================================
// Outbound Share-Sheet Privacy, EXIF/GPS, Tracker & Secret Airlock
// ============================================================================

const fn default_airlock_true() -> bool {
    true
}

/// Machine-readable finding categories emitted by [`airlock_sanitize_outbound_share`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AirlockFindingCode {
    /// Raw API key, bearer token, PEM private key, `swpq1` key, or `.env` secret detected.
    SecretOrKeyDetected,
    /// BIP-39 / recovery mnemonic seed phrase detected.
    SeedPhraseDetected,
    /// Raw `selfware.toml` safety/credential configuration snippet detected.
    ConfigLeakDetected,
    /// Inline PII token (email address, phone number, or SSN) scrubbed.
    PiiScrubbed,
    /// Social-graph or ad tracking query parameters (`igsh`, `utm_*`, `fbclid`, `s`, `t`, etc.) stripped.
    UrlTrackersStripped,
    /// EXIF, XMP, GPS coordinate, or camera-serial metadata stripped from text or media bytes.
    ExifOrGpsStripped,
    /// Corrupt, truncated, or unsupported binary attachment container could not be safely EXIF-stripped (`fail-closed`).
    CorruptOrUnsupportedAttachmentContainer,
}

/// Structured airlock finding summarizing scrubbed or blocked items in an outbound share payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AirlockFinding {
    /// Machine-readable category code.
    pub code: AirlockFindingCode,
    /// Number of occurrences scrubbed or blocked under this category.
    pub count: usize,
    /// Human-readable summary suitable for a 120 Hz mobile airlock confirmation sheet.
    pub summary: String,
}

/// Outbound share-sheet payload inspected and sanitized by [`airlock_sanitize_outbound_share`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AirlockShareRequest {
    /// Outbound caption, clipboard text, URL, or OCR/metadata string to scrub.
    #[serde(default)]
    pub text: String,
    /// Strip EXIF/XMP/camera-serial tags, inline GPS coordinates, and binary JPEG/PNG metadata segments.
    #[serde(default = "default_airlock_true")]
    pub strip_exif: bool,
    /// Strip social-graph and ad tracking query parameters (`?igsh=`, `?s=`, `?t=`, `utm_*`, `fbclid`, etc.).
    #[serde(default = "default_airlock_true")]
    pub strip_url_trackers: bool,
    /// Scrub inline PII tokens (email addresses, formatted phone numbers, and SSNs).
    #[serde(default = "default_airlock_true")]
    pub scrub_pii: bool,
    /// Block outbound sharing (`blocked = true` + `warning_double` haptic) when secrets, keys, or seed phrases are found.
    #[serde(default = "default_airlock_true")]
    pub block_on_secrets: bool,
    /// Optional raw JPEG or PNG file bytes (e.g. WhatsApp "Document-mode" photo share) for lossless EXIF/XMP stripping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_bytes: Option<Vec<u8>>,
}

impl Default for AirlockShareRequest {
    fn default() -> Self {
        Self {
            text: String::new(),
            strip_exif: true,
            strip_url_trackers: true,
            scrub_pii: true,
            block_on_secrets: true,
            attachment_bytes: None,
        }
    }
}

impl AirlockShareRequest {
    /// Construct an [`AirlockShareRequest`] for `text` with EXIF, URL tracker, PII, and secret gates all enabled.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// Deterministic sanitization and zero-trust block verdict returned by [`airlock_sanitize_outbound_share`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AirlockShareReport {
    /// Sanitized text safe for user review or local share-sheet handoff.
    pub sanitized_text: String,
    /// `true` when outbound sharing must halt due to detected secrets, private keys, config leaks, or seed phrases.
    pub blocked: bool,
    /// `true` when any text or binary attachment bytes were scrubbed or modified.
    pub modified: bool,
    /// Count of API keys, bearer tokens, PEM blocks, `.env` secrets, seed phrases, and config leaks redacted.
    pub secrets_redacted: usize,
    /// Count of inline PII tokens (emails, phone numbers, SSNs) redacted.
    pub pii_redacted: usize,
    /// Count of URL tracking query parameters removed.
    pub url_trackers_stripped: usize,
    /// Count of EXIF/XMP/GPS/camera-serial tags or binary JPEG/PNG metadata segments removed.
    pub exif_tags_stripped: usize,
    /// Measured count of remaining unstripped EXIF/GPS metadata tags across text and attachment bytes.
    pub gps_tags_remaining: usize,
    /// Ordered findings explaining every action taken by the airlock.
    pub findings: Vec<AirlockFinding>,
    /// Losslessly stripped JPEG/PNG attachment bytes when `attachment_bytes` was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sanitized_attachment_bytes: Option<Vec<u8>>,
    /// Tactile `warning_double` haptic trigger emitted whenever secrets or raw GPS/EXIF leaks are intercepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haptic_trigger: Option<crate::seeker_preflight::HapticTriggerSpec>,
}

/// Canonical FunctionGemma / MCP JSON tool schema for [`airlock_sanitize_outbound_share`].
pub fn airlock_sanitize_outbound_share_tool_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": "airlock_sanitize_outbound_share",
            "description": "Local outbound share-sheet privacy airlock. Strips GPS/camera-serial EXIF metadata (including Document-mode JPEG/PNG segments), removes ?igsh=/utm_*/fbclid/?s=/?t= URL trackers, scrubs PII, and hard-blocks API keys, PEM secrets, swpq1 keys, and BIP-39 seed phrases with a warning_double haptic trigger.",
            "parameters": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "strip_exif": { "type": "boolean", "default": true },
                    "strip_url_trackers": { "type": "boolean", "default": true },
                    "scrub_pii": { "type": "boolean", "default": true },
                    "block_on_secrets": { "type": "boolean", "default": true }
                },
                "required": ["text"]
            }
        }
    })
}

/// Convenience wrapper running [`airlock_sanitize_outbound_share`] on `text` with all airlock protections enabled.
pub fn airlock_sanitize_outbound_share_text(text: &str) -> AirlockShareReport {
    airlock_sanitize_outbound_share(&AirlockShareRequest::from_text(text))
}

/// Inspect and scrub an outbound share-sheet payload offline (`0 B` network egress) before handing
/// text, URLs, or media attachments to external messaging/social apps.
pub fn airlock_sanitize_outbound_share(req: &AirlockShareRequest) -> AirlockShareReport {
    let mut working = req.text.clone();
    let mut secrets_count = 0usize;
    let mut seed_count = 0usize;
    let mut config_count = 0usize;
    let mut pii_count = 0usize;
    let mut trackers_count = 0usize;
    let mut exif_count = 0usize;

    // 1. PEM private keys / certificate blocks (`-----BEGIN ...-----`).
    let (after_pem, pem_hits) = scrub_pem_blocks(&working);
    working = after_pem;
    secrets_count += pem_hits;

    // 2. URL userinfo credentials & social-graph / ad tracking query parameters.
    let (after_urls, url_secret_hits, url_tracker_hits) =
        scrub_urls_and_trackers(&working, req.strip_url_trackers);
    working = after_urls;
    secrets_count += url_secret_hits;
    trackers_count += url_tracker_hits;

    // 3. EXIF / XMP / GPS / camera-serial tags in text & binary JPEG/PNG attachments.
    let raw_text_gps_hits = count_exif_or_gps_markers(&working);
    let raw_attachment_gps_hits = req
        .attachment_bytes
        .as_deref()
        .map_or(0, count_attachment_exif_or_gps_markers);
    let raw_gps_tag_hits = raw_text_gps_hits + raw_attachment_gps_hits;
    if req.strip_exif {
        let (after_exif, text_exif_hits) = scrub_exif_and_gps_text(&working);
        working = after_exif;
        exif_count += text_exif_hits;
    }

    let mut attachment_strip_failed = false;
    let sanitized_attachment_bytes = match req.attachment_bytes.as_deref() {
        Some(bytes) if req.strip_exif && !bytes.is_empty() => {
            if let Some((clean_jpeg, stripped)) = strip_jpeg_exif_and_metadata(bytes) {
                exif_count += stripped;
                Some(clean_jpeg)
            } else if let Some((clean_png, stripped)) = strip_png_exif_and_text_chunks(bytes) {
                exif_count += stripped;
                Some(clean_png)
            } else {
                attachment_strip_failed = true;
                None
            }
        }
        Some(bytes) => Some(bytes.to_vec()),
        None => None,
    };

    // 4. Secrets, API tokens, `.env` assignments, `selfware.toml` config leaks, and BIP-39 seeds.
    let (after_secrets, sec_hits, sd_hits, cfg_hits) = scrub_secrets_seeds_and_configs(&working);
    working = after_secrets;
    secrets_count += sec_hits;
    seed_count += sd_hits;
    config_count += cfg_hits;

    // 5. Inline PII (emails, SSNs, formatted phone numbers).
    if req.scrub_pii {
        let (after_pii, p_hits) = scrub_pii_tokens(&working);
        working = after_pii;
        pii_count += p_hits;
    }

    let total_secrets = secrets_count + seed_count + config_count;
    let blocked = (req.block_on_secrets && total_secrets > 0) || attachment_strip_failed;
    let attachment_modified = req
        .attachment_bytes
        .as_ref()
        .zip(sanitized_attachment_bytes.as_ref())
        .is_some_and(|(orig, clean)| orig != clean);
    let modified = working != req.text || attachment_modified;
    let remaining_text_gps_hits = count_exif_or_gps_markers(&working);
    let remaining_attachment_gps_hits = sanitized_attachment_bytes
        .as_deref()
        .map_or(0, count_attachment_exif_or_gps_markers);
    let gps_tags_remaining = if attachment_strip_failed {
        raw_gps_tag_hits
            .max(remaining_text_gps_hits)
            .max(if raw_gps_tag_hits > 0 {
                raw_gps_tag_hits
            } else {
                0
            })
    } else {
        remaining_text_gps_hits + remaining_attachment_gps_hits
    };

    let mut findings = Vec::new();
    if attachment_strip_failed {
        findings.push(AirlockFinding {
            code: AirlockFindingCode::CorruptOrUnsupportedAttachmentContainer,
            count: 1,
            summary: "Blocked corrupt_or_unsupported_attachment_container: binary attachment could not be safely EXIF/metadata-stripped".to_string(),
        });
    }
    if secrets_count > 0 {
        findings.push(AirlockFinding {
            code: AirlockFindingCode::SecretOrKeyDetected,
            count: secrets_count,
            summary: format!("Redacted {secrets_count} secret/API key token(s)"),
        });
    }
    if seed_count > 0 {
        findings.push(AirlockFinding {
            code: AirlockFindingCode::SeedPhraseDetected,
            count: seed_count,
            summary: format!("Blocked {seed_count} recovery seed/mnemonic phrase(s)"),
        });
    }
    if config_count > 0 {
        findings.push(AirlockFinding {
            code: AirlockFindingCode::ConfigLeakDetected,
            count: config_count,
            summary: format!("Redacted {config_count} raw selfware.toml configuration line(s)"),
        });
    }
    if exif_count > 0 {
        findings.push(AirlockFinding {
            code: AirlockFindingCode::ExifOrGpsStripped,
            count: exif_count,
            summary: format!("Stripped {exif_count} EXIF/GPS/camera-serial metadata item(s)"),
        });
    }
    if trackers_count > 0 {
        findings.push(AirlockFinding {
            code: AirlockFindingCode::UrlTrackersStripped,
            count: trackers_count,
            summary: format!("Stripped {trackers_count} URL tracking query parameter(s)"),
        });
    }
    if pii_count > 0 {
        findings.push(AirlockFinding {
            code: AirlockFindingCode::PiiScrubbed,
            count: pii_count,
            summary: format!("Scrubbed {pii_count} inline PII token(s)"),
        });
    }

    let haptic_trigger = if blocked || total_secrets > 0 {
        Some(crate::seeker_preflight::HapticTriggerSpec::warning_double())
    } else {
        None
    };

    AirlockShareReport {
        sanitized_text: working,
        blocked,
        modified,
        secrets_redacted: total_secrets,
        pii_redacted: pii_count,
        url_trackers_stripped: trackers_count,
        exif_tags_stripped: exif_count,
        gps_tags_remaining,
        findings,
        sanitized_attachment_bytes,
        haptic_trigger,
    }
}

fn find_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    let nlen = needle_lower.len();
    if nlen == 0 || nlen > haystack.len() {
        return None;
    }
    let hbytes = haystack.as_bytes();
    let nbytes = needle_lower.as_bytes();
    (0..=hbytes.len() - nlen).find(|&i| hbytes[i..i + nlen].eq_ignore_ascii_case(nbytes))
}

fn scrub_pem_blocks(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut count = 0usize;

    while let Some(rel_begin) = find_ascii_case_insensitive(&text[cursor..], "-----begin ") {
        let abs_begin = cursor + rel_begin;
        out.push_str(&text[cursor..abs_begin]);
        out.push_str("[REDACTED_SECRET]");
        count += 1;

        let after_begin = abs_begin + "-----begin ".len();
        if let Some(rel_end) = find_ascii_case_insensitive(&text[after_begin..], "-----end ") {
            let abs_end = after_begin + rel_end + "-----end ".len();
            if let Some(rel_dashes) = text[abs_end..].find("-----") {
                cursor = abs_end + rel_dashes + 5;
                continue;
            }
        }
        // Unclosed PEM header: redact through end of line.
        cursor = text[after_begin..]
            .find('\n')
            .map(|nl| after_begin + nl)
            .unwrap_or(text.len());
    }
    out.push_str(&text[cursor..]);
    (out, count)
}

fn is_tracking_query_param(key_lower: &str) -> bool {
    key_lower.starts_with("utm_")
        || matches!(
            key_lower,
            "igsh"
                | "igshid"
                | "fbclid"
                | "gclid"
                | "dclid"
                | "msclkid"
                | "twclid"
                | "ttclid"
                | "yclid"
                | "mc_cid"
                | "mc_eid"
                | "si"
                | "spm"
                | "ref_src"
                | "ref_url"
                | "_hsenc"
                | "_hsmi"
                | "mkt_tok"
                | "s"
                | "t"
        )
}

fn sanitize_single_url(raw_url: &str, strip_trackers: bool) -> (String, usize, usize) {
    let Some(scheme_sep) = raw_url.find("://") else {
        return (raw_url.to_string(), 0, 0);
    };
    let scheme_prefix = &raw_url[..scheme_sep + 3];
    let after_scheme = &raw_url[scheme_sep + 3..];

    let (before_frag, frag_opt) = match after_scheme.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (after_scheme, None),
    };
    let (authority_and_path, query_opt) = match before_frag.split_once('?') {
        Some((ap, q)) => (ap, Some(q)),
        None => (before_frag, None),
    };

    let mut secret_hits = 0usize;
    let auth_end = authority_and_path
        .find('/')
        .unwrap_or(authority_and_path.len());
    let authority = &authority_and_path[..auth_end];
    let path_part = &authority_and_path[auth_end..];
    let clean_authority = if let Some((_, host_port)) = authority.rsplit_once('@') {
        secret_hits += 1;
        host_port
    } else {
        authority
    };

    let mut tracker_hits = 0usize;
    let mut kept_params: Vec<&str> = Vec::new();
    if let Some(query) = query_opt {
        for part in query.split('&') {
            if part.is_empty() {
                continue;
            }
            let key = part.split('=').next().unwrap_or(part).trim();
            let key_lower = key.to_ascii_lowercase();
            if strip_trackers && is_tracking_query_param(&key_lower) {
                tracker_hits += 1;
            } else {
                kept_params.push(part);
            }
        }
    }

    let mut rebuilt =
        String::with_capacity(scheme_prefix.len() + clean_authority.len() + path_part.len() + 32);
    rebuilt.push_str(scheme_prefix);
    rebuilt.push_str(clean_authority);
    rebuilt.push_str(path_part);
    if query_opt.is_some() && !kept_params.is_empty() {
        rebuilt.push('?');
        rebuilt.push_str(&kept_params.join("&"));
    }
    if let Some(frag) = frag_opt {
        rebuilt.push('#');
        rebuilt.push_str(frag);
    }
    (rebuilt, secret_hits, tracker_hits)
}

fn scrub_urls_and_trackers(text: &str, strip_trackers: bool) -> (String, usize, usize) {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut secret_hits = 0usize;
    let mut tracker_hits = 0usize;
    let bytes = text.as_bytes();

    while cursor < bytes.len() {
        let next_http = find_ascii_case_insensitive(&text[cursor..], "http://");
        let next_https = find_ascii_case_insensitive(&text[cursor..], "https://");
        let rel = match (next_http, next_https) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some(rel_start) = rel else {
            out.push_str(&text[cursor..]);
            break;
        };
        let start = cursor + rel_start;
        out.push_str(&text[cursor..start]);

        let mut end = start;
        while end < text.len() {
            let ch = text[end..].chars().next().unwrap_or(' ');
            if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`') {
                break;
            }
            end += ch.len_utf8();
        }
        let mut trimmed_end = end;
        while trimmed_end > start {
            let last_ch = text[start..trimmed_end].chars().next_back().unwrap_or(' ');
            if matches!(last_ch, '.' | ',' | ';' | '!' | ']')
                || (last_ch == ')' && !text[start..trimmed_end].contains('('))
            {
                trimmed_end -= last_ch.len_utf8();
            } else {
                break;
            }
        }

        let (clean_url, s_hits, t_hits) =
            sanitize_single_url(&text[start..trimmed_end], strip_trackers);
        secret_hits += s_hits;
        tracker_hits += t_hits;
        out.push_str(&clean_url);
        out.push_str(&text[trimmed_end..end]);
        cursor = end;
    }

    (out, secret_hits, tracker_hits)
}

const EXIF_METADATA_KEYS_LOWER: &[&str] = &[
    "gpslatitude",
    "gpslongitude",
    "gpsaltitude",
    "gpsposition",
    "gpscoordinates",
    "gpsdatestamp",
    "gpstimestamp",
    "gpsimgdirection",
    "exif.gpsinfo",
    "exif:gpslatitude",
    "exif:gpslongitude",
    "cameraserialnumber",
    "bodyserialnumber",
    "internalserialnumber",
    "lensserialnumber",
    "makernote",
    "imageuniqueid",
    "cameraownername",
];

fn count_exif_or_gps_markers(text: &str) -> usize {
    let lower = text.to_ascii_lowercase();
    let mut hits = 0usize;
    for key in EXIF_METADATA_KEYS_LOWER {
        hits += lower.matches(key).count();
    }
    let mut from = 0usize;
    while let Some((_, end)) = find_labeled_gps_span(text, from) {
        hits += 1;
        from = end;
    }
    hits
}

fn count_attachment_exif_or_gps_markers(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    let lossy = String::from_utf8_lossy(bytes);
    let mut hits = count_exif_or_gps_markers(&lossy);
    if hits == 0 {
        for sig in [&b"Exif\0\0"[..], &b"http://ns.adobe.com/xap/1.0/"[..]] {
            hits += bytes.windows(sig.len()).filter(|w| *w == sig).count();
        }
    }
    hits
}

fn parse_signed_decimal_prefix(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == int_start || i - int_start > 3 || i >= bytes.len() || bytes[i] != b'.' {
        return None;
    }
    i += 1;
    let frac_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i - frac_start >= 3 {
        Some(i)
    } else {
        None
    }
}

fn find_labeled_gps_span(text: &str, from: usize) -> Option<(usize, usize)> {
    for label in ["gps:", "gps=", "coords:", "coordinates:", "location:"] {
        if let Some(rel) = find_ascii_case_insensitive(&text[from..], label) {
            let start = from + rel;
            let mut cur = start + label.len();
            while cur < text.len() && text.as_bytes()[cur] == b' ' {
                cur += 1;
            }
            if let Some(lat_len) = parse_signed_decimal_prefix(&text[cur..]) {
                cur += lat_len;
                while cur < text.len() && matches!(text.as_bytes()[cur], b',' | b' ') {
                    cur += 1;
                }
                if let Some(lon_len) = parse_signed_decimal_prefix(&text[cur..]) {
                    return Some((start, cur + lon_len));
                }
            }
        }
    }
    None
}

fn scrub_exif_and_gps_text(text: &str) -> (String, usize) {
    let mut working = text.to_string();
    let mut hits = 0usize;

    // 1. Scrub EXIF / GPS / camera-serial key:value or key=value pairs.
    for key in EXIF_METADATA_KEYS_LOWER {
        let mut search_from = 0usize;
        while let Some(rel) = find_ascii_case_insensitive(&working[search_from..], key) {
            let start = search_from + rel;
            let after_key = start + key.len();
            let rest = &working[after_key..];
            let ws = rest
                .bytes()
                .take_while(|&b| b == b' ' || b == b'\t')
                .count();
            let after_ws = after_key + ws;
            if after_ws < working.len() && matches!(working.as_bytes()[after_ws], b':' | b'=') {
                let val_start = after_ws + 1;
                let tail = &working[val_start..];
                let mut end_rel = tail.find(['\n', '\r', ';', '|', ',']).unwrap_or(tail.len());
                if let Some(http_rel) = find_ascii_case_insensitive(tail, "http://") {
                    end_rel = end_rel.min(http_rel);
                }
                if let Some(https_rel) = find_ascii_case_insensitive(tail, "https://") {
                    end_rel = end_rel.min(https_rel);
                }
                let trimmed_rel = tail[..end_rel].trim_end_matches([' ', '\t']).len();
                let end = val_start + trimmed_rel;
                working.replace_range(start..end, "[STRIPPED_EXIF]");
                hits += 1;
                search_from = start + "[STRIPPED_EXIF]".len();
            } else {
                search_from = after_key;
            }
        }
    }

    // 2. Scrub inline labeled decimal GPS coordinates (`GPS: 37.7749, -122.4194`).
    let mut from = 0usize;
    while let Some((start, end)) = find_labeled_gps_span(&working, from) {
        working.replace_range(start..end, "[STRIPPED_GPS]");
        hits += 1;
        from = start + "[STRIPPED_GPS]".len();
    }

    (working, hits)
}

fn strip_jpeg_exif_and_metadata(bytes: &[u8]) -> Option<(Vec<u8>, usize)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&bytes[..2]);
    let mut pos = 2usize;
    let mut stripped = 0usize;
    let mut saw_eoi = false;

    while pos < bytes.len() {
        if bytes[pos] != 0xFF {
            return None;
        }
        let marker_start = pos;
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            return None;
        }
        let marker = bytes[pos];
        pos += 1;

        if marker == 0x00 || marker == 0xD8 {
            return None;
        }
        if marker == 0xD9 {
            out.extend_from_slice(&bytes[marker_start..pos]);
            saw_eoi = true;
            break;
        }
        // Standalone markers without a 2-byte length header (`TEM` 0x01, `RST0..RST7` 0xD0..=0xD7).
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            out.extend_from_slice(&bytes[marker_start..pos]);
            continue;
        }

        let len_end = pos.checked_add(2)?;
        if len_end > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 {
            return None;
        }
        let seg_end = pos.checked_add(seg_len)?;
        if seg_end > bytes.len() {
            return None;
        }

        if marker == 0xDA {
            // SOS (Start of Scan): copy the validated SOS header, then scan the entropy-coded
            // byte stream (copying `0xFF 0x00` stuffed bytes and `0xFF 0xD0..=0xD7` restart
            // markers) until the next non-stuffed marker, and continue the outer marker loop
            // so post-scan `APP1`/`APP13`/`COM` segments are stripped and `EOI` is verified.
            out.extend_from_slice(&bytes[marker_start..seg_end]);
            pos = seg_end;
            let mut entropy_chunk_start = pos;
            let mut found_post_scan_marker = false;
            while pos < bytes.len() {
                if bytes[pos] != 0xFF {
                    pos += 1;
                    continue;
                }
                if entropy_chunk_start < pos {
                    out.extend_from_slice(&bytes[entropy_chunk_start..pos]);
                }
                let ff_start = pos;
                while pos < bytes.len() && bytes[pos] == 0xFF {
                    pos += 1;
                }
                if pos >= bytes.len() {
                    return None;
                }
                let next_byte = bytes[pos];
                if next_byte == 0x00 || (0xD0..=0xD7).contains(&next_byte) {
                    pos += 1;
                    out.extend_from_slice(&bytes[ff_start..pos]);
                    entropy_chunk_start = pos;
                } else {
                    pos = ff_start;
                    found_post_scan_marker = true;
                    break;
                }
            }
            if !found_post_scan_marker {
                return None;
            }
            continue;
        }

        // Strip APP1 (0xE1: Exif / XMP), APP13 (0xED: IPTC), and COM (0xFE: comments).
        if matches!(marker, 0xE1 | 0xED | 0xFE) {
            stripped += 1;
        } else {
            out.extend_from_slice(&bytes[marker_start..seg_end]);
        }
        pos = seg_end;
    }

    if !saw_eoi || pos != bytes.len() {
        return None;
    }

    Some((out, stripped))
}

fn strip_png_exif_and_text_chunks(bytes: &[u8]) -> Option<(Vec<u8>, usize)> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 8 || &bytes[..8] != PNG_SIG {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(PNG_SIG);
    let mut pos = 8usize;
    let mut stripped = 0usize;
    let mut saw_ihdr = false;
    let mut saw_iend = false;

    while pos < bytes.len() {
        let header_end = pos.checked_add(12)?;
        if header_end > bytes.len() {
            return None;
        }
        let data_len =
            u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                as usize;
        let chunk_total = 12usize.checked_add(data_len)?;
        let chunk_end = pos.checked_add(chunk_total)?;
        if chunk_end > bytes.len() {
            return None;
        }
        let chunk_type = &bytes[pos + 4..pos + 8];
        if !saw_ihdr {
            if chunk_type != b"IHDR" {
                return None;
            }
            saw_ihdr = true;
        }
        if chunk_type == b"IEND" && data_len != 0 {
            return None;
        }
        if matches!(chunk_type, b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") {
            stripped += 1;
        } else {
            out.extend_from_slice(&bytes[pos..chunk_end]);
        }
        pos = chunk_end;
        if chunk_type == b"IEND" {
            saw_iend = true;
            break;
        }
    }

    if !saw_ihdr || !saw_iend || pos != bytes.len() {
        return None;
    }

    Some((out, stripped))
}

fn strip_seed_token_wrappers(token: &str) -> &str {
    token.trim_matches(|c: char| {
        c.is_ascii_punctuation() || matches!(c, '“' | '”' | '‘' | '’' | '«' | '»')
    })
}

fn looks_like_seed_phrase_words<S: AsRef<str>>(words: &[S]) -> bool {
    (12..=24).contains(&words.len())
        && words.iter().all(|raw| {
            let w = strip_seed_token_wrappers(raw.as_ref());
            (3..=8).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphabetic())
        })
}

fn is_env_secret_key_name(key: &str) -> bool {
    let trimmed = key.trim().trim_start_matches("export ").trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    let upper = trimmed.to_ascii_uppercase();
    upper.ends_with("API_KEY")
        || upper.ends_with("SECRET_KEY")
        || upper.ends_with("_SECRET")
        || upper == "SECRET"
        || upper.ends_with("ACCESS_TOKEN")
        || upper.ends_with("AUTH_TOKEN")
        || upper.ends_with("_TOKEN")
        || upper.ends_with("PRIVATE_KEY")
        || upper.ends_with("PASSWORD")
        || upper.ends_with("PASSWD")
        || upper == "DEVICE_KEY_32"
}

const SECRET_TOKEN_PREFIXES: &[(&str, bool, usize)] = &[
    // (prefix, case_insensitive, min_suffix_len)
    ("swpq1", true, 4),
    ("sk_live_", true, 4),
    ("sk_test_", true, 4),
    ("sk-ant-", true, 4),
    ("sk-proj-", true, 4),
    ("sk-", true, 4),
    ("ghp_", true, 4),
    ("gho_", true, 4),
    ("ghu_", true, 4),
    ("ghs_", true, 4),
    ("ghr_", true, 4),
    ("github_pat_", true, 4),
    ("glpat-", true, 4),
    ("xoxb-", true, 4),
    ("xoxp-", true, 4),
    ("xoxa-", true, 4),
    ("hf_", true, 6),
    ("AIza", false, 8),
    ("AKIA", false, 8),
];

fn scrub_inline_secret_tokens(line: &str) -> (String, usize) {
    let mut working = line.to_string();
    let mut hits = 0usize;

    // 1. `Bearer <token>`
    let mut from = 0usize;
    while let Some(rel) = find_ascii_case_insensitive(&working[from..], "bearer ") {
        let start = from + rel;
        let left_ok = start == 0
            || !working[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let tok_start = start + "bearer ".len();
        if !left_ok {
            from = tok_start;
            continue;
        }
        if working[tok_start..].starts_with("[REDACTED") {
            from = tok_start + 9;
            continue;
        }
        let tok_len = working[tok_start..]
            .bytes()
            .take_while(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=')
            })
            .count();
        if tok_len >= 5 {
            working.replace_range(tok_start..tok_start + tok_len, "[REDACTED_SECRET]");
            hits += 1;
            from = tok_start + "[REDACTED_SECRET]".len();
        } else {
            from = tok_start;
        }
    }

    // 2. Prefixed API / vault tokens (`sk_live_...`, `ghp_...`, `AKIA...`, `swpq1...`, etc.)
    for &(prefix, ci, min_suffix) in SECRET_TOKEN_PREFIXES {
        let mut cursor = 0usize;
        while cursor < working.len() {
            let found = if ci {
                find_ascii_case_insensitive(&working[cursor..], &prefix.to_ascii_lowercase())
            } else {
                working[cursor..].find(prefix)
            };
            let Some(rel) = found else {
                break;
            };
            let start = cursor + rel;
            let left_ok = start == 0
                || !working[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            let after_prefix = start + prefix.len();
            if !left_ok {
                cursor = after_prefix;
                continue;
            }
            let suffix_len = working[after_prefix..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                .count();
            if suffix_len >= min_suffix {
                working.replace_range(start..after_prefix + suffix_len, "[REDACTED_SECRET]");
                hits += 1;
                cursor = start + "[REDACTED_SECRET]".len();
            } else {
                cursor = after_prefix;
            }
        }
    }

    (working, hits)
}

fn scrub_secrets_seeds_and_configs(text: &str) -> (String, usize, usize, usize) {
    if text.is_empty() {
        return (String::new(), 0, 0, 0);
    }
    let mut secrets_count = 0usize;
    let mut seed_count = 0usize;
    let mut config_count = 0usize;
    let mut out_lines: Vec<String> = Vec::new();

    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim();
        let lower = trimmed.to_ascii_lowercase();

        // 1. Seed phrase / BIP-39 mnemonic lines.
        let has_seed_label = (lower.contains("seed phrase")
            || lower.contains("mnemonic")
            || lower.contains("recovery phrase")
            || lower.contains("bip39")
            || lower.contains("bip-39"))
            && (lower.contains(':') || lower.contains('='));
        let unquoted = trimmed.trim_matches(|c: char| {
            c.is_whitespace()
                || c.is_ascii_punctuation()
                || matches!(c, '“' | '”' | '‘' | '’' | '«' | '»')
        });
        let raw_tokens: Vec<&str> =
            if !unquoted.contains(char::is_whitespace) && unquoted.contains(',') {
                unquoted.split(',').collect()
            } else {
                unquoted.split_whitespace().collect()
            };
        let normalized_words: Vec<String> = raw_tokens
            .into_iter()
            .map(|tok| strip_seed_token_wrappers(tok).to_ascii_lowercase())
            .collect();
        if has_seed_label || looks_like_seed_phrase_words(&normalized_words) {
            seed_count += 1;
            out_lines.push("[REDACTED_SEED_PHRASE]".to_string());
            continue;
        }

        // 2. Raw `selfware.toml` safety/config section leaks.
        if lower == "[safety]"
            || lower == "[agent]"
            || lower.starts_with("[models.")
            || lower.starts_with("allowed_paths =")
            || lower.starts_with("allowed_paths=")
            || lower.starts_with("api_key =")
            || lower.starts_with("api_key=")
            || lower.contains("device_key_32")
        {
            config_count += 1;
            out_lines.push("[REDACTED_CONFIG]".to_string());
            continue;
        }

        // 3. `.env` `KEY=VALUE` secret assignments.
        let mut line_work = raw_line.to_string();
        if let Some((lhs, rhs)) = trimmed.split_once('=') {
            let rhs_val = rhs.trim();
            if !rhs_val.is_empty()
                && !rhs_val.starts_with("[REDACTED")
                && is_env_secret_key_name(lhs)
            {
                let clean_key = lhs.trim();
                line_work = format!("{clean_key}=[REDACTED_SECRET]");
                secrets_count += 1;
            }
        }

        // 4. Inline prefixed tokens (`sk_live_...`, `ghp_...`, `AKIA...`, `Bearer ...`, `swpq1...`).
        let (after_inline, inline_hits) = scrub_inline_secret_tokens(&line_work);
        secrets_count += inline_hits;
        out_lines.push(after_inline);
    }

    (
        out_lines.join("\n"),
        secrets_count,
        seed_count,
        config_count,
    )
}

fn is_email_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn scrub_emails(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut cursor = 0usize;
    let mut hits = 0usize;

    while let Some(rel_at) = text[cursor..].find('@') {
        let at = cursor + rel_at;
        let mut left = at;
        while left > cursor && is_email_char(bytes[left - 1]) {
            left -= 1;
        }
        let mut right = at + 1;
        while right < bytes.len()
            && (bytes[right].is_ascii_alphanumeric() || matches!(bytes[right], b'.' | b'-'))
        {
            right += 1;
        }
        while right > at + 1 && matches!(bytes[right - 1], b'.' | b'-') {
            right -= 1;
        }
        let local = &text[left..at];
        let domain = &text[at + 1..right];
        let valid_email = !local.is_empty()
            && !local.starts_with('.')
            && !local.ends_with('.')
            && domain.contains('.')
            && domain.rsplit('.').next().is_some_and(|tld| {
                (2..=24).contains(&tld.len()) && tld.bytes().all(|b| b.is_ascii_alphabetic())
            });

        if valid_email {
            out.push_str(&text[cursor..left]);
            out.push_str("[REDACTED_EMAIL]");
            hits += 1;
            cursor = right;
        } else {
            out.push_str(&text[cursor..at + 1]);
            cursor = at + 1;
        }
    }
    out.push_str(&text[cursor..]);
    (out, hits)
}

fn scrub_ssns(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    if bytes.len() < 11 {
        return (text.to_string(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut hits = 0usize;

    while i + 11 <= bytes.len() {
        let left_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let right_ok = i + 11 == bytes.len() || !bytes[i + 11].is_ascii_alphanumeric();
        let shape_ok = left_ok
            && right_ok
            && bytes[i..i + 3].iter().all(u8::is_ascii_digit)
            && bytes[i + 3] == b'-'
            && bytes[i + 4..i + 6].iter().all(u8::is_ascii_digit)
            && bytes[i + 6] == b'-'
            && bytes[i + 7..i + 11].iter().all(u8::is_ascii_digit);
        if shape_ok {
            let area = &text[i..i + 3];
            let group = &text[i + 4..i + 6];
            let serial = &text[i + 7..i + 11];
            if area != "000"
                && area != "666"
                && !area.starts_with('9')
                && group != "00"
                && serial != "0000"
            {
                out.push_str("[REDACTED_SSN]");
                hits += 1;
                i += 11;
                continue;
            }
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }
    out.push_str(&text[i..]);
    (out, hits)
}

fn scrub_phone_numbers(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut hits = 0usize;

    while i < bytes.len() {
        let can_start = (bytes[i] == b'+' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
            || (bytes[i] == b'('
                && i + 4 < bytes.len()
                && bytes[i + 1..i + 4].iter().all(u8::is_ascii_digit))
            || (bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()));

        if can_start {
            let mut j = i;
            let mut digits = 0usize;
            let mut sep_count = 0usize;
            let has_plus = bytes[i] == b'+';
            let has_paren = bytes[i] == b'(';
            while j < bytes.len() {
                let b = bytes[j];
                if b.is_ascii_digit() {
                    digits += 1;
                    j += 1;
                } else if b == b'+' && j == i {
                    j += 1;
                } else if matches!(b, b' ' | b'-' | b'.' | b'(' | b')') {
                    if matches!(b, b'-' | b'.' | b'(' | b')') || has_plus || has_paren {
                        sep_count += 1;
                    } else {
                        break;
                    }
                    j += 1;
                } else {
                    break;
                }
            }
            while j > i && !bytes[j - 1].is_ascii_digit() {
                j -= 1;
            }
            let right_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if right_ok && (10..=15).contains(&digits) && (has_plus || has_paren || sep_count >= 2)
            {
                out.push_str("[REDACTED_PHONE]");
                hits += 1;
                i = j;
                continue;
            }
        }

        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }

    (out, hits)
}

fn scrub_pii_tokens(text: &str) -> (String, usize) {
    let (s1, e_hits) = scrub_emails(text);
    let (s2, ssn_hits) = scrub_ssns(&s1);
    let (s3, ph_hits) = scrub_phone_numbers(&s2);
    (s3, e_hits + ssn_hits + ph_hits)
}

#[cfg(test)]
mod airlock_tests {
    use super::*;

    #[test]
    fn airlock_strips_whatsapp_document_jpeg_exif_and_social_url_trackers() {
        // Construct a synthetic valid JPEG containing SOI, APP1 Exif GPS block, DQT, SOS, EOI.
        let mut fake_jpeg = Vec::new();
        fake_jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        let exif_payload = b"Exif\0\0GPSLatitude=37.7749,GPSLongitude=-122.4194";
        let app1_len = (exif_payload.len() + 2) as u16;
        fake_jpeg.extend_from_slice(&[0xFF, 0xE1]);
        fake_jpeg.extend_from_slice(&app1_len.to_be_bytes());
        fake_jpeg.extend_from_slice(exif_payload);
        // Keep a benign APP0 JFIF segment + SOS image bytes + EOI.
        let app0_payload = b"JFIF\0\x01\x01";
        let app0_len = (app0_payload.len() + 2) as u16;
        fake_jpeg.extend_from_slice(&[0xFF, 0xE0]);
        fake_jpeg.extend_from_slice(&app0_len.to_be_bytes());
        fake_jpeg.extend_from_slice(app0_payload);
        fake_jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x11, 0x22, 0xAA, 0xBB, 0xFF, 0xD9]);

        let req = AirlockShareRequest {
            text: "Check photo! GPSLatitude: 37.7749; GPSLongitude: -122.4194 https://www.instagram.com/reel/C9xyz/?igsh=MzRlODBiNWFlZA==&utm_source=ig_web&keep=1 and https://x.com/selfware/status/123?s=46&t=AbCdEf".to_string(),
            strip_exif: true,
            strip_url_trackers: true,
            scrub_pii: true,
            block_on_secrets: true,
            attachment_bytes: Some(fake_jpeg),
        };
        let report = airlock_sanitize_outbound_share(&req);
        assert!(!report.blocked);
        assert!(report.modified);
        assert_eq!(report.gps_tags_remaining, 0);
        assert!(report.exif_tags_stripped >= 3);
        assert_eq!(report.url_trackers_stripped, 4);
        assert!(!report.sanitized_text.contains("igsh="));
        assert!(!report.sanitized_text.contains("utm_source="));
        assert!(!report.sanitized_text.contains("s=46"));
        assert!(!report.sanitized_text.contains("t=AbCdEf"));
        assert!(report
            .sanitized_text
            .contains("https://www.instagram.com/reel/C9xyz/?keep=1"));
        assert!(report
            .sanitized_text
            .contains("https://x.com/selfware/status/123"));
        assert!(!report.sanitized_text.contains("37.7749"));

        let clean_jpeg = report.sanitized_attachment_bytes.expect("clean jpeg");
        assert!(clean_jpeg.starts_with(&[0xFF, 0xD8]));
        assert!(clean_jpeg.ends_with(&[0xAA, 0xBB, 0xFF, 0xD9]));
        assert!(
            !String::from_utf8_lossy(&clean_jpeg).contains("Exif"),
            "APP1 Exif segment must be stripped from Document-mode JPEG"
        );
        assert!(
            String::from_utf8_lossy(&clean_jpeg).contains("JFIF"),
            "non-EXIF image headers and entropy bytes must remain intact"
        );
    }

    #[test]
    fn airlock_blocks_secrets_seeds_configs_and_scrubs_pii_with_warning_haptic() {
        let leak_text = concat!(
            "OPENAI_API_KEY=sk_live_99a8b7c6d5e4f3\n",
            "Token: ghp_1234567890abcdef and swpq1vaultsecretkey99\n",
            "seed phrase: abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about\n",
            "Contact alice.dev@example.org or +1 (415) 555-0199 (SSN 123-45-6789) on 2026-12-10"
        );
        let report = airlock_sanitize_outbound_share_text(leak_text);
        assert!(report.blocked);
        assert!(report.modified);
        assert!(report.secrets_redacted >= 4);
        assert_eq!(report.pii_redacted, 3);
        assert!(report.haptic_trigger.is_some());
        assert_eq!(
            report.haptic_trigger.as_ref().unwrap().pattern,
            "warning_double"
        );
        assert!(!report.sanitized_text.contains("sk_live_"));
        assert!(!report.sanitized_text.contains("ghp_"));
        assert!(!report.sanitized_text.contains("swpq1"));
        assert!(!report.sanitized_text.contains("abandon abandon"));
        assert!(!report.sanitized_text.contains("alice.dev@example.org"));
        assert!(!report.sanitized_text.contains("555-0199"));
        assert!(!report.sanitized_text.contains("123-45-6789"));
        // Calendar date must NOT be false-positived by phone scrubber!
        assert!(report.sanitized_text.contains("2026-12-10"));
    }

    fn make_png_chunk(chunk_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(12 + payload.len());
        v.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        v.extend_from_slice(chunk_type);
        v.extend_from_slice(payload);
        v.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]); // synthetic 4-byte CRC
        v
    }

    #[test]
    fn airlock_fails_closed_on_corrupt_or_unsupported_attachments_and_measures_remaining_gps() {
        // 1. Unsupported / corrupt container carrying raw EXIF/GPS bytes must fail closed
        //    (`blocked = true`, `sanitized_attachment_bytes = None`, `warning_double` haptic,
        //    `corrupt_or_unsupported_attachment_container` finding, and `gps_tags_remaining >= 2`).
        let heic_with_gps =
            b"\0\0\0\x18ftypheicExif\0\0GPSLatitude=37.7749;GPSLongitude=-122.4194".to_vec();
        let blocked_report = airlock_sanitize_outbound_share(&AirlockShareRequest {
            text: "Sharing document photo".to_string(),
            strip_exif: true,
            strip_url_trackers: true,
            scrub_pii: true,
            block_on_secrets: true,
            attachment_bytes: Some(heic_with_gps),
        });
        assert!(blocked_report.blocked);
        assert!(blocked_report.sanitized_attachment_bytes.is_none());
        assert!(
            blocked_report.gps_tags_remaining >= 2,
            "unstripped GPS tags in failed container must be reported: {}",
            blocked_report.gps_tags_remaining
        );
        assert_eq!(
            blocked_report
                .haptic_trigger
                .as_ref()
                .map(|h| h.pattern.as_str()),
            Some("warning_double")
        );
        assert!(blocked_report.findings.iter().any(|f| {
            f.code == AirlockFindingCode::CorruptOrUnsupportedAttachmentContainer
                && f.summary
                    .contains("corrupt_or_unsupported_attachment_container")
        }));
        let finding_json = serde_json::to_string(&blocked_report.findings).unwrap();
        assert!(finding_json.contains("corrupt_or_unsupported_attachment_container"));

        // 2. Measured `gps_tags_remaining` on unblocked shares (never hardcoded `0`):
        //    - A bare EXIF marker mention without `:`/`=` that remains in text is measured honestly.
        let residual_text_report =
            airlock_sanitize_outbound_share_text("Raw dump still mentions GPSLatitude inline");
        assert!(!residual_text_report.blocked);
        assert_eq!(residual_text_report.gps_tags_remaining, 1);

        //    - When `strip_exif == false`, both text and attachment GPS markers are measured.
        let unstripped_report = airlock_sanitize_outbound_share(&AirlockShareRequest {
            text: "GPS: 37.7749, -122.4194".to_string(),
            strip_exif: false,
            strip_url_trackers: true,
            scrub_pii: true,
            block_on_secrets: true,
            attachment_bytes: Some(b"Exif\0\0GPSAltitude=15.2".to_vec()),
        });
        assert!(!unstripped_report.blocked);
        assert_eq!(unstripped_report.gps_tags_remaining, 2);
    }

    #[test]
    fn png_and_jpeg_strippers_enforce_structure_checked_bounds_time_and_post_sos_metadata() {
        // --- PNG validation & `tIME` stripping ---
        let mut valid_png = b"\x89PNG\r\n\x1a\n".to_vec();
        valid_png.extend_from_slice(&make_png_chunk(b"IHDR", &[0u8; 13]));
        valid_png.extend_from_slice(&make_png_chunk(b"tIME", &[0x07, 0xEA, 12, 11, 10, 30, 0]));
        valid_png.extend_from_slice(&make_png_chunk(b"eXIf", b"II*\0GPSLatitude=37.7749"));
        valid_png.extend_from_slice(&make_png_chunk(b"tEXt", b"Comment\0CameraSerialNumber=99"));
        valid_png.extend_from_slice(&make_png_chunk(b"IDAT", &[0x78, 0x9C, 0x63, 0x00]));
        valid_png.extend_from_slice(&make_png_chunk(b"IEND", &[]));

        let (clean_png, png_stripped) =
            strip_png_exif_and_text_chunks(&valid_png).expect("valid PNG must strip cleanly");
        assert_eq!(png_stripped, 3);
        assert!(!clean_png.windows(4).any(|w| w == b"tIME"));
        assert!(!clean_png.windows(4).any(|w| w == b"eXIf"));
        assert!(!clean_png.windows(4).any(|w| w == b"tEXt"));
        assert!(clean_png.windows(4).any(|w| w == b"IHDR"));
        assert!(clean_png.windows(4).any(|w| w == b"IDAT"));
        assert!(clean_png.windows(4).any(|w| w == b"IEND"));

        // Reject PNG when first chunk is not `IHDR`
        let mut non_ihdr_first = b"\x89PNG\r\n\x1a\n".to_vec();
        non_ihdr_first.extend_from_slice(&make_png_chunk(b"tEXt", b"a\0b"));
        non_ihdr_first.extend_from_slice(&make_png_chunk(b"IHDR", &[0u8; 13]));
        non_ihdr_first.extend_from_slice(&make_png_chunk(b"IEND", &[]));
        assert!(strip_png_exif_and_text_chunks(&non_ihdr_first).is_none());

        // Reject PNG missing `IEND`
        let mut missing_iend = b"\x89PNG\r\n\x1a\n".to_vec();
        missing_iend.extend_from_slice(&make_png_chunk(b"IHDR", &[0u8; 13]));
        missing_iend.extend_from_slice(&make_png_chunk(b"IDAT", &[1, 2, 3]));
        assert!(strip_png_exif_and_text_chunks(&missing_iend).is_none());

        // Reject PNG with trailing leftover bytes after `IEND`
        let mut trailing_after_iend = valid_png.clone();
        trailing_after_iend.extend_from_slice(b"Exif\0\0smuggled");
        assert!(strip_png_exif_and_text_chunks(&trailing_after_iend).is_none());

        // Reject PNG with 32-bit overflow-inducing `u32::MAX` / `0xFFFF_FFF8` chunk length
        let mut overflow_png = b"\x89PNG\r\n\x1a\n".to_vec();
        overflow_png.extend_from_slice(&0xFFFF_FFF8u32.to_be_bytes());
        overflow_png.extend_from_slice(b"IHDR");
        overflow_png.extend_from_slice(&[0u8; 8]);
        assert!(strip_png_exif_and_text_chunks(&overflow_png).is_none());

        // --- JPEG post-`SOS` multi-scan metadata stripping & marker/EOI validation ---
        let mut prog_jpeg = vec![0xFF, 0xD8]; // SOI
                                              // Pre-scan APP1 Exif
        let app1_pre = b"Exif\0\0GPSLatitude=37.7749";
        prog_jpeg.extend_from_slice(&[0xFF, 0xE1]);
        prog_jpeg.extend_from_slice(&((app1_pre.len() + 2) as u16).to_be_bytes());
        prog_jpeg.extend_from_slice(app1_pre);
        // DQT (0xFF 0xDB) preserved
        prog_jpeg.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x04, 0x01, 0x02]);
        // First SOS scan with stuffed `0xFF 0x00` and restart marker `0xFF 0xD0` (`RST0`)
        prog_jpeg.extend_from_slice(&[
            0xFF, 0xDA, 0x00, 0x04, 0x01, 0x00, // SOS header (len=4)
            0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56, // entropy stream
        ]);
        // Post-scan APP1 XMP + APP13 IPTC + second SOS scan + pre-EOI COM
        let app1_post = b"http://ns.adobe.com/xap/1.0/\0GPSLongitude=-122.4194";
        prog_jpeg.extend_from_slice(&[0xFF, 0xE1]);
        prog_jpeg.extend_from_slice(&((app1_post.len() + 2) as u16).to_be_bytes());
        prog_jpeg.extend_from_slice(app1_post);
        let app13_post = b"Photoshop 3.0\0IPTC";
        prog_jpeg.extend_from_slice(&[0xFF, 0xED]);
        prog_jpeg.extend_from_slice(&((app13_post.len() + 2) as u16).to_be_bytes());
        prog_jpeg.extend_from_slice(app13_post);
        prog_jpeg.extend_from_slice(&[
            0xFF, 0xDA, 0x00, 0x04, 0x02, 0x00, // second SOS header
            0x78, 0xFF, 0xD7, 0x9A, // entropy with RST7
        ]);
        let com_post = b"CameraSerialNumber=SN-998877";
        prog_jpeg.extend_from_slice(&[0xFF, 0xFE]);
        prog_jpeg.extend_from_slice(&((com_post.len() + 2) as u16).to_be_bytes());
        prog_jpeg.extend_from_slice(com_post);
        prog_jpeg.extend_from_slice(&[0xFF, 0xD9]); // EOI

        let (clean_jpeg, jpeg_stripped) =
            strip_jpeg_exif_and_metadata(&prog_jpeg).expect("progressive JPEG must strip cleanly");
        assert_eq!(jpeg_stripped, 4);
        let clean_lossy = String::from_utf8_lossy(&clean_jpeg);
        assert!(!clean_lossy.contains("GPSLatitude"));
        assert!(!clean_lossy.contains("GPSLongitude"));
        assert!(!clean_lossy.contains("Photoshop"));
        assert!(!clean_lossy.contains("CameraSerialNumber"));
        // Stuffed `0xFF 0x00` and `RST0`/`RST7` entropy bytes + `EOI` remain intact
        assert!(clean_jpeg
            .windows(7)
            .any(|w| w == [0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56]));
        assert!(clean_jpeg.windows(4).any(|w| w == [0x78, 0xFF, 0xD7, 0x9A]));
        assert!(clean_jpeg.ends_with(&[0xFF, 0xD9]));

        // Reject JPEG with non-0xFF byte where marker is expected, truncated SOS, or missing EOI
        assert!(strip_jpeg_exif_and_metadata(&[0xFF, 0xD8, 0x42, 0xFF, 0xD9]).is_none());
        assert!(
            strip_jpeg_exif_and_metadata(&[0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x01, 0xFF, 0xD9])
                .is_none()
        );
        assert!(strip_jpeg_exif_and_metadata(&[
            0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x04, 0x11, 0x22, 0xAA
        ])
        .is_none());
    }

    #[test]
    fn airlock_blocks_auto_capitalized_and_quoted_bip39_seed_phrases() {
        let cases = [
            "Abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
            "\"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about\"",
            "\"Abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about.\"",
            "'LEGAL WINNER THANK YEAR WAVE SAUSAGE WORTH USEFUL LEGAL WINNER THANK YELLOW'",
            "“abandon, abandon, abandon, abandon, abandon, abandon, abandon, abandon, abandon, abandon, abandon, abandon, abandon, abandon, about”",
            "\"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon agent\"",
            "\"Abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art\"",
        ];
        for phrase in cases {
            let report = airlock_sanitize_outbound_share_text(phrase);
            assert!(
                report.blocked,
                "expected seed phrase to be blocked: {phrase}"
            );
            assert_eq!(report.secrets_redacted, 1);
            assert_eq!(report.sanitized_text, "[REDACTED_SEED_PHRASE]");
            assert!(report
                .findings
                .iter()
                .any(|f| f.code == AirlockFindingCode::SeedPhraseDetected));
            assert_eq!(
                report.haptic_trigger.as_ref().map(|h| h.pattern.as_str()),
                Some("warning_double")
            );
        }

        // Direct case-insensitive check on `looks_like_seed_phrase_words`
        let mixed = [
            "Abandon", "abandon", "ABANDON", "abandon", "abandon", "abandon", "abandon", "abandon",
            "abandon", "abandon", "abandon", "About",
        ];
        assert!(looks_like_seed_phrase_words(&mixed));
    }

    #[test]
    fn sovereign_airgap_gates_downloads_tracks_socket_outcomes_and_strict_snapshot_never_fakes_zero(
    ) {
        let mut ledger = PrivacyLedger::default();
        assert!(!ledger.verified_download_window_unlocked);
        assert_eq!(
            ledger.os_socket_measurement_state,
            OsSocketMeasurementState::Unmeasured
        );
        assert!(!ledger.whole_app_zero_egress_verified);

        // 1. P0 #4: SovereignDeviceOnly blocks VerifiedModelDownload until window is explicitly unlocked.
        let pinned_fg = find_pinned_model("functiongemma-270m-it").expect("pinned fg");
        assert!(matches!(
            ledger.authorize_network_egress(pinned_fg.url, EgressPurpose::VerifiedModelDownload),
            Err(PrivacyError::AirGapBlocked {
                purpose: EgressPurpose::VerifiedModelDownload
            })
        ));
        ledger.unlock_verified_download_window();
        ledger
            .authorize_network_egress(pinned_fg.url, EgressPurpose::VerifiedModelDownload)
            .expect("explicitly unlocked verified download window permits pinned HTTPS model");
        ledger.lock_air_gap();
        assert!(!ledger.verified_download_window_unlocked);
        assert!(matches!(
            ledger.authorize_network_egress(pinned_fg.url, EgressPurpose::VerifiedModelDownload),
            Err(PrivacyError::AirGapBlocked {
                purpose: EgressPurpose::VerifiedModelDownload
            })
        ));

        // 2. StrictPrivacySnapshot marks unmeasured OS sockets & missing JSON fields UnknownBlocked (never 0 B).
        let unmeasured_snap = StrictPrivacySnapshot::from_ledger(&ledger);
        assert_eq!(
            unmeasured_snap.os_socket_cloud_bytes_sent,
            StrictPrivacyMetric::UnknownBlocked
        );
        assert!(unmeasured_snap.blocked_by_unknown_or_violation);
        assert!(unmeasured_snap.egress_display_badge.contains("UNKNOWN"));

        let missing_json_snap = StrictPrivacySnapshot::from_json_strict(&serde_json::json!({}));
        assert_eq!(
            missing_json_snap.os_socket_cloud_bytes_sent,
            StrictPrivacyMetric::UnknownBlocked
        );
        assert_eq!(
            missing_json_snap.core_only_cloud_bytes_sent,
            StrictPrivacyMetric::UnknownBlocked
        );
        assert_eq!(missing_json_snap.egress_display_badge, "UNKNOWN (BLOCKED)");

        // 3. Reporting MeasuredZero from OS sockets unlocks whole_app_zero_egress_verified == true.
        ledger
            .record_socket_outcome(&NetworkSocketOutcome {
                os_socket_measured_zero: Some(true),
                ..Default::default()
            })
            .expect("record measured zero");
        assert_eq!(
            ledger.os_socket_measurement_state,
            OsSocketMeasurementState::MeasuredZero
        );
        assert!(ledger.whole_app_zero_egress_verified);
        let verified_snap = StrictPrivacySnapshot::from_ledger(&ledger);
        assert!(!verified_snap.blocked_by_unknown_or_violation);
        assert_eq!(verified_snap.egress_display_badge, "0 B (OS-Verified)");

        // 4. AirGapPolicyController cancels active transfers and awaits quiescence.
        let ctrl = AirGapPolicyController::new(PrivacyMode::AllowPrivateLanPairing);
        assert!(!ctrl.is_hard_locked());
        let xfer = ctrl.begin_transfer().expect("begin transfer");
        assert_eq!(ctrl.active_transfers(), 1);
        assert!(!xfer.is_cancelled());
        let handle_ctrl = ctrl.clone();
        let worker = std::thread::spawn(move || {
            while !xfer.is_cancelled() {
                std::thread::sleep(Duration::from_millis(2));
            }
            drop(xfer);
        });
        ctrl.engage_hard_lock_and_await_quiescence(Duration::from_secs(2))
            .expect("quiesce active transfer");
        worker.join().expect("join transfer worker");
        assert_eq!(handle_ctrl.active_transfers(), 0);
        assert!(handle_ctrl.begin_transfer().is_err());
    }
}
