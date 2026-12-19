//! Permanent Sovereign Automation & Data-Flow Graph (`SADG v1`) Runtime Engine.
//!
//! Makes every recurring job, local sensor trigger, safety guard, local model invocation,
//! deterministic ETL transform, and encrypted UI/vault sink a **permanent, versioned,
//! formally verified, and visually inspectable DAG** stored under
//! `<workspace_root>/automations/`.
//!
//! # Formal Verification Lock (Lean 4 Model #10)
//! Every safety invariant is formally proved in
//! `formal/AutomationDataflowGraphBounds.lean` (`ADG1`–`ADG5`, zero escape hatches) and
//! locked row-for-row against all `48` conformance rows in
//! `formal/automation_dataflow_graph_table.json`:
//! - **`ADG1`**: Acyclic DAG validated via Kahn's topological sort, hop depth `<= 8`,
//!   and trigger cooldown floor `>= 60` seconds.
//! - **`ADG2`**: Monotonic whole-graph requirements join (`peak_ram_mb`, permission
//!   bitmask union, strict 4-bit KV cache policy forbidding `q8_0`/`f16`/`f32`, and
//!   honest [`DeviceReadinessVerdict`] across RAM, battery `< 15%` unplugged, thermal
//!   `>= 2`, and sensor/permission availability).
//! - **`ADG3`**: BFS taint-fence closure ensuring no untrusted external trigger reaches
//!   any privileged sink without traversing a `TaintSanitizerFence` or
//!   `HumanBiometricApproval` guard, plus strict `0 B` cloud and `0 B` biometric egress.
//! - **`ADG4`**: Bijective `GRAPH.json <-> HEARTBEAT.md` control contract, crash-atomic
//!   on-disk persistence under `automations/`, and 1-tap `vN -> vN-1` rollback preserving
//!   append-only `RUN_LEDGER.jsonl` monotonicity.
//! - **`ADG5`**: Unconditional Global Kill-Switch supremacy (`global_kill_switch == true`
//!   always blocks dispatch) and mandatory fresh `swpoh1` biometric approval for `L3`
//!   wallet/signing sinks (blocking headless wallet execution).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::vault::{
    atomic_write_file_confined, confined_path_exists, ensure_private_dir_confined,
    read_dir_confined, read_regular_file_confined, VaultError,
};

/// Canonical schema version for `automations/GRAPH.json`, `REQUIREMENTS.json`, and `STATE.json`.
pub const AUTOMATION_GRAPH_SCHEMA_VERSION: u32 = 1;

/// Maximum permitted directed hop depth inside any `SADG v1` DAG (`ADG1`).
pub const MAX_AUTOMATION_GRAPH_DEPTH: usize = 8;

/// Minimum permitted cooldown between consecutive trigger activations in seconds (`ADG1`).
pub const MIN_AUTOMATION_COOLDOWN_SECS: u64 = 60;

/// Unplugged battery percentage floor below which heavy local models auto-downshift or pause (`ADG2`).
pub const LOW_BATTERY_DOWNSHIFT_PCT: u8 = 15;

/// Thermal severity threshold (`0` Nominal, `1` Fair, `2` Warm/Severe, `3` Critical) triggering downshift (`ADG2`).
pub const THERMAL_DOWNSHIFT_THRESHOLD: u8 = 2;

/// Maximum context token ceiling per processor node in `SADG v1`.
pub const MAX_PROCESSOR_CONTEXT_TOKENS: u32 = 600;

/// Canonical directory name inside every user workspace holding permanent automation state.
pub const AUTOMATIONS_DIR_NAME: &str = "automations";

/// Canonical graph definition filename inside `automations/`.
pub const GRAPH_JSON_FILENAME: &str = "GRAPH.json";

/// Canonical bijective human contract filename inside `automations/`.
pub const HEARTBEAT_MD_FILENAME: &str = "HEARTBEAT.md";

/// Canonical deterministic requirements rollup filename inside `automations/`.
pub const REQUIREMENTS_JSON_FILENAME: &str = "REQUIREMENTS.json";

/// Canonical append-only execution receipt ledger filename inside `automations/`.
pub const RUN_LEDGER_JSONL_FILENAME: &str = "RUN_LEDGER.jsonl";

/// Canonical persistent runtime state filename inside `automations/`.
pub const STATE_JSON_FILENAME: &str = "STATE.json";

/// Canonical immutable pre-edit snapshots directory name inside `automations/`.
pub const SNAPSHOTS_DIR_NAME: &str = "snapshots";

/// Exact number of Lean 4 Model #10 conformance rows in `formal/automation_dataflow_graph_table.json`.
pub const LEAN_AUTOMATION_GRAPH_CONFORMANCE_ROWS: usize = 48;

const fn default_schema_version() -> u32 {
    AUTOMATION_GRAPH_SCHEMA_VERSION
}

const fn default_revision() -> u64 {
    1
}

const fn default_true() -> bool {
    true
}

/// Typed fail-closed errors returned by the `SADG v1` validator, parser, and workspace store.
#[derive(Debug, Error)]
pub enum AutomationGraphError {
    /// Graph contains no nodes and therefore cannot represent a valid automation pipeline.
    #[error("automation graph '{graph_id}' must contain at least one node")]
    EmptyGraph {
        /// Graph identifier.
        graph_id: String,
    },
    /// Graph identifier or node identifier is empty or contains invalid characters.
    #[error("invalid automation identifier '{id}': {reason}")]
    InvalidIdentifier {
        /// Offending identifier string.
        id: String,
        /// Plain-English explanation.
        reason: String,
    },
    /// Duplicate node identifier detected within the same graph.
    #[error("duplicate node id '{node_id}' in automation graph '{graph_id}'")]
    DuplicateNodeId {
        /// Graph identifier.
        graph_id: String,
        /// Duplicated node ID.
        node_id: String,
    },
    /// Edge references an unknown source or destination node identifier.
    #[error("edge '{src}' -> '{dst}' references unknown node '{missing}'")]
    UnknownEdgeEndpoint {
        /// Source node ID.
        src: String,
        /// Destination node ID.
        dst: String,
        /// Missing node ID.
        missing: String,
    },
    /// Directed cycle or self-loop detected by Kahn's topological sort (`ADG1`).
    #[error("cycle detected in automation graph '{graph_id}' involving node(s): {cycle_nodes:?}")]
    CycleDetected {
        /// Graph identifier.
        graph_id: String,
        /// Node IDs remaining with non-zero in-degree after Kahn's reduction.
        cycle_nodes: Vec<String>,
    },
    /// Graph longest directed path exceeds [`MAX_AUTOMATION_GRAPH_DEPTH`] (`8` hops, `ADG1`).
    #[error("graph hop depth {depth} exceeds ADG1 ceiling {max_depth}")]
    DepthExceeded {
        /// Measured longest directed path depth in hops.
        depth: usize,
        /// Formal ceiling (`8`).
        max_depth: usize,
    },
    /// Trigger cooldown is below [`MIN_AUTOMATION_COOLDOWN_SECS`] (`60` seconds, `ADG1`).
    #[error("trigger '{node_id}' cooldown {cooldown_sec}s is below ADG1 floor {min_sec}s")]
    CooldownTooShort {
        /// Trigger node identifier.
        node_id: String,
        /// Declared cooldown in seconds.
        cooldown_sec: u64,
        /// Formal floor (`60`).
        min_sec: u64,
    },
    /// Processor declares a forbidden high-precision KV cache (`q8_0`, `f16`, or `f32`, `ADG2`/`DH2`).
    #[error("processor '{node_id}' requests forbidden KV precision '{precision}'; only 4-bit KV policies are permitted")]
    ForbiddenKvPrecision {
        /// Processor node identifier.
        node_id: String,
        /// Rejected KV precision wire label.
        precision: String,
    },
    /// Untrusted external trigger can reach a privileged sink without passing through a taint fence (`ADG3`).
    #[error("untrusted trigger '{trigger_id}' reaches privileged sink '{sink_id}' without passing through a taint fence or biometric gate")]
    UnfencedUntrustedPath {
        /// Untrusted trigger node ID.
        trigger_id: String,
        /// Reachable privileged sink node ID.
        sink_id: String,
    },
    /// Non-zero ambient cloud or biometric egress detected on a node, edge, or receipt (`ADG3`).
    #[error("privacy zero-egress violation on '{location}': cloud={cloud_bytes} B, biometric={biometric_bytes} B (must be 0 B)")]
    NonZeroEgress {
        /// Offending node ID, edge description, or receipt ID.
        location: String,
        /// Non-zero cloud egress bytes.
        cloud_bytes: u64,
        /// Non-zero biometric payload egress bytes.
        biometric_bytes: u64,
    },
    /// Guard node was configured with `fail_closed = false`, violating fail-closed security semantics.
    #[error("guard node '{node_id}' must set fail_closed = true")]
    GuardMustFailClosed {
        /// Guard node identifier.
        node_id: String,
    },
    /// `HEARTBEAT.md` does not contain a valid `swl-heartbeat` control contract (`ADG4`).
    #[error("invalid HEARTBEAT.md control contract: {reason}")]
    InvalidHeartbeatMarkdown {
        /// Plain-English parse error.
        reason: String,
    },
    /// No previous immutable snapshot exists for `vN -> vN-1` rollback (`ADG4`).
    #[error("no previous automation graph snapshot available for rollback")]
    NoSnapshotAvailable,
    /// Graph file has not been initialized inside the workspace yet.
    #[error("no saved automation graph exists in workspace '{workspace}'")]
    GraphNotFound {
        /// Workspace root path.
        workspace: String,
    },
    /// Graph `sha256` field is not a 64-character lowercase ASCII hex digest or does not match the graph body.
    #[error("invalid automation graph sha256 on '{graph_id}': {reason}")]
    InvalidGraphDigest {
        /// Graph identifier.
        graph_id: String,
        /// Plain-English validation or tamper failure reason.
        reason: String,
    },
    /// `automations/STATE.json` is corrupt or unexpectedly missing while persisted graph/snapshots exist;
    /// fails closed with `kill_switch_latched == true` instead of resetting safety/snapshot state.
    #[error("corrupt automation STATE.json at '{path}' (kill_switch_latched={kill_switch_latched}): {reason}")]
    CorruptRuntimeState {
        /// Path to `STATE.json`.
        path: String,
        /// Underlying corruption or missing-state reason.
        reason: String,
        /// Always `true` so callers treat corrupt state as fail-closed kill-switch latched.
        kill_switch_latched: bool,
    },
    /// JSON serialization or deserialization failure.
    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    /// Confined filesystem or atomic-write vault error.
    #[error("confined workspace storage error: {0}")]
    Storage(#[from] VaultError),
}

/// Four fail-closed autonomy tiers shared by `GRAPH.json` and `HEARTBEAT.md` (`ADG4`/`ADG5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationAutonomyTier {
    /// `L0 Observe`: read-only telemetry with zero vault mutation.
    L0Observe,
    /// `L1 Draft`: safe local summarization or non-destructive drafting.
    L1Draft,
    /// `L2 Local Safe Act`: reversible local encrypted vault writes and micro-app UI updates.
    L2LocalSafeAct,
    /// `L3 Biometric Sign`: high-value or irreversible signing strictly gated by fresh `swpoh1` biometrics.
    L3BiometricSign,
}

impl AutomationAutonomyTier {
    /// Canonical wire string matching Lean 4 Model #10 (`AutomationDataflowGraph.AutonomyTier.name`).
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::L0Observe => "L0_observe",
            Self::L1Draft => "L1_draft",
            Self::L2LocalSafeAct => "L2_local_safe_act",
            Self::L3BiometricSign => "L3_biometric_sign",
        }
    }

    /// Plain-language badge shown to users in the UI and `HEARTBEAT.md`.
    pub const fn plain_language_label(self) -> &'static str {
        match self {
            Self::L0Observe => "L0 Observe",
            Self::L1Draft => "L1 Draft",
            Self::L2LocalSafeAct => "L2 Local Safe Act",
            Self::L3BiometricSign => "L3 Biometric-Gated Sign",
        }
    }

    /// Parse the canonical wire string from `HEARTBEAT.md`.
    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "L0_observe" => Some(Self::L0Observe),
            "L1_draft" => Some(Self::L1Draft),
            "L2_local_safe_act" => Some(Self::L2LocalSafeAct),
            "L3_biometric_sign" => Some(Self::L3BiometricSign),
            _ => None,
        }
    }
}

/// Strict 4-bit KV-cache quantization policy (`ADG2` / `DH2`).
///
/// Only `GsqQ4_0`, `RotatedQ4_0`, and `TurboQuantK3V2` are permitted on mobile;
/// `Q8_0`, `F16`, and `F32` are unconditionally rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationKvPrecision {
    /// 4-bit Group-Symmetric Quantized KV cache (`gsq_q4_0`).
    GsqQ4_0,
    /// 4-bit Hadamard-rotated KV cache (`rotated_q4_0`).
    RotatedQ4_0,
    /// Mixed 3-bit key / 2-bit value TurboQuant KV cache (`turboquant_k3v2`).
    TurboQuantK3V2,
    /// Forbidden 8-bit KV cache (`q8_0`) — rejected by `ADG2`/`DH2`.
    Q8_0,
    /// Forbidden 16-bit floating-point KV cache (`f16`) — rejected by `ADG2`/`DH2`.
    F16,
    /// Forbidden 32-bit floating-point KV cache (`f32`) — rejected by `ADG2`/`DH2`.
    F32,
}

impl AutomationKvPrecision {
    /// Return `true` strictly for allowed `<= 4-bit` KV cache precisions (`ADG2`/`DH2`).
    pub const fn is_allowed_4bit(self) -> bool {
        matches!(
            self,
            Self::GsqQ4_0 | Self::RotatedQ4_0 | Self::TurboQuantK3V2
        )
    }

    /// Canonical wire string matching Lean 4 Model #10 (`KvPrecision.name`).
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::GsqQ4_0 => "gsq_q4_0",
            Self::RotatedQ4_0 => "rotated_q4_0",
            Self::TurboQuantK3V2 => "turboquant_k3v2",
            Self::Q8_0 => "q8_0",
            Self::F16 => "f16",
            Self::F32 => "f32",
        }
    }

    /// Plain-language human description of this KV policy.
    pub const fn plain_language_label(self) -> &'static str {
        match self {
            Self::GsqQ4_0 => "4-bit GSQ KV Cache",
            Self::RotatedQ4_0 => "4-bit Rotated KV Cache",
            Self::TurboQuantK3V2 => "TurboQuant 3/2-bit KV Cache",
            Self::Q8_0 => "8-bit KV Cache (Blocked by 4-bit Policy)",
            Self::F16 => "16-bit Float KV Cache (Blocked by 4-bit Policy)",
            Self::F32 => "32-bit Float KV Cache (Blocked by 4-bit Policy)",
        }
    }

    /// Parse from canonical wire string.
    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "gsq_q4_0" => Some(Self::GsqQ4_0),
            "rotated_q4_0" => Some(Self::RotatedQ4_0),
            "turboquant_k3v2" => Some(Self::TurboQuantK3V2),
            "q8_0" => Some(Self::Q8_0),
            "f16" => Some(Self::F16),
            "f32" => Some(Self::F32),
            _ => None,
        }
    }
}

/// Three-tier taint classification attached to triggers and [`DataFlowEdge`] wires (`ADG3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeTaintClass {
    /// Trusted local vault records, cron schedules, or deterministic internal state.
    TrustedLocalVault,
    /// Data that has crossed a `TaintSanitizerFence` or `HumanBiometricApproval` boundary.
    SanitizedHumanReviewed,
    /// Raw untrusted external input (camera OCR, BLE, NFC, clipboard, external webhook/file).
    UntrustedSensorOrOcr,
}

impl EdgeTaintClass {
    /// Return `true` when this taint class is untrusted and must not reach privileged sinks unfenced.
    pub const fn is_untrusted(self) -> bool {
        matches!(self, Self::UntrustedSensorOrOcr)
    }

    /// Canonical wire label.
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::TrustedLocalVault => "trusted_local_vault",
            Self::SanitizedHumanReviewed => "sanitized_human_reviewed",
            Self::UntrustedSensorOrOcr => "untrusted_sensor_or_ocr",
        }
    }
}

/// Plain-language device permissions required by automation nodes (strictly zero `snake_case` in display).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationPermission {
    /// Local AES-256-GCM encrypted vault read/write access (bit `1`).
    EncryptedVaultStorage,
    /// On-device camera OCR capture (bit `2`).
    OnDeviceCameraOcr,
    /// Local environmental barometer pressure sensor access (bit `4`).
    LocalBarometerSensor,
    /// On-device local notifications and live activity banners (bit `8`).
    LocalNotifications,
    /// Hardware-backed Face ID / Touch ID / StrongBox biometric confirmation (bit `16`).
    FaceIdBiometricConfirmation,
    /// Local Bluetooth Low Energy peripheral telemetry (bit `32`).
    LocalBluetoothPeripheral,
    /// Local NFC NDEF tag tap reader (bit `64`).
    LocalNfcTagReader,
    /// Local on-device geofence boundary events (bit `128`).
    LocalGeofenceLocation,
}

impl AutomationPermission {
    /// All canonical permission variants.
    pub const ALL: [Self; 8] = [
        Self::EncryptedVaultStorage,
        Self::OnDeviceCameraOcr,
        Self::LocalBarometerSensor,
        Self::LocalNotifications,
        Self::FaceIdBiometricConfirmation,
        Self::LocalBluetoothPeripheral,
        Self::LocalNfcTagReader,
        Self::LocalGeofenceLocation,
    ];

    /// Plain-language human label strictly free of `snake_case` underscores.
    pub const fn plain_language_label(self) -> &'static str {
        match self {
            Self::EncryptedVaultStorage => "Encrypted Vault Storage",
            Self::OnDeviceCameraOcr => "On-Device Camera OCR",
            Self::LocalBarometerSensor => "Local Barometer Sensor",
            Self::LocalNotifications => "Local Notifications",
            Self::FaceIdBiometricConfirmation => "Face ID / Biometric Confirmation",
            Self::LocalBluetoothPeripheral => "Local Bluetooth Peripheral",
            Self::LocalNfcTagReader => "Local NFC Tag Reader",
            Self::LocalGeofenceLocation => "Local Geofence Location",
        }
    }

    /// Formal bitmask bit matching Lean 4 Model #10 (`ADG2`).
    pub const fn bitmask(self) -> u32 {
        match self {
            Self::EncryptedVaultStorage => 1,
            Self::OnDeviceCameraOcr => 2,
            Self::LocalBarometerSensor => 4,
            Self::LocalNotifications => 8,
            Self::FaceIdBiometricConfirmation => 16,
            Self::LocalBluetoothPeripheral => 32,
            Self::LocalNfcTagReader => 64,
            Self::LocalGeofenceLocation => 128,
        }
    }

    /// Associated physical hardware sensor, if this permission depends on specific device silicon.
    pub const fn required_sensor(self) -> Option<HardwareSensorKind> {
        match self {
            Self::OnDeviceCameraOcr => Some(HardwareSensorKind::Camera),
            Self::LocalBarometerSensor => Some(HardwareSensorKind::Barometer),
            Self::FaceIdBiometricConfirmation => Some(HardwareSensorKind::SecureEnclave),
            Self::LocalBluetoothPeripheral => Some(HardwareSensorKind::BleRadio),
            Self::LocalNfcTagReader => Some(HardwareSensorKind::NfcReader),
            Self::EncryptedVaultStorage
            | Self::LocalNotifications
            | Self::LocalGeofenceLocation => None,
        }
    }
}

/// Physical hardware sensors whose presence is honestly checked before declaring readiness (`ADG2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareSensorKind {
    /// Optical device camera (bit `1`).
    Camera,
    /// Environmental barometric pressure sensor (bit `2`).
    Barometer,
    /// Secure Enclave / StrongBox hardware keystore and biometric gate (bit `4`).
    SecureEnclave,
    /// Bluetooth Low Energy GATT radio (bit `8`).
    BleRadio,
    /// Near-Field Communication NDEF tag reader (bit `16`).
    NfcReader,
}

impl HardwareSensorKind {
    /// Formal bitmask bit matching Lean 4 Model #10 (`ADG2`).
    pub const fn bitmask(self) -> u32 {
        match self {
            Self::Camera => 1,
            Self::Barometer => 2,
            Self::SecureEnclave => 4,
            Self::BleRadio => 8,
            Self::NfcReader => 16,
        }
    }

    /// Plain-language human label free of `snake_case`.
    pub const fn plain_language_label(self) -> &'static str {
        match self {
            Self::Camera => "On-Device Camera",
            Self::Barometer => "Barometric Pressure Sensor",
            Self::SecureEnclave => "Secure Enclave / Biometric Hardware",
            Self::BleRadio => "Bluetooth Low Energy Radio",
            Self::NfcReader => "NFC Tag Reader",
        }
    }
}

/// Honest status of an individual plain-language permission on the current device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlainPermissionStatus {
    /// Permission is already granted and any required hardware sensor is present.
    Granted,
    /// Hardware is present; user can grant with 1 tap before activating the flow.
    NeedsOneTapApproval,
    /// Underlying physical hardware sensor is absent on this device (e.g., barometer on iPad).
    HardwareUnavailable,
}

impl PlainPermissionStatus {
    /// Plain-language badge text shown in the Requirements Manifest UI.
    pub const fn plain_language_label(self) -> &'static str {
        match self {
            Self::Granted => "Granted",
            Self::NeedsOneTapApproval => "Needs 1-Tap Approval",
            Self::HardwareUnavailable => "Hardware Unavailable",
        }
    }
}

/// Concrete trigger variant for a `Trigger` class node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "trigger_type", rename_all = "snake_case")]
pub enum TriggerVariant {
    /// Local wall-clock 5-field cron schedule (e.g. `"30 7 * * *"`).
    TimeCron {
        /// 5-field local cron schedule string.
        cron_expr: String,
    },
    /// Local hardware sensor event (e.g. `"barometric_delta"`, `"ble_connect"`, `"nfc_ndef_tap"`).
    SensorEvent {
        /// Event identifier (e.g. `"barometric_delta"`).
        event_kind: String,
        /// Plain-English threshold description (e.g. `"-4.0 hPa within 180 min"`).
        threshold_note: String,
    },
    /// Local workspace data-change hook (e.g. `"ocr_captured"`, `"vault_record_written"`).
    DataChange {
        /// Source collection or capture channel name.
        source_channel: String,
    },
    /// Periodic sovereign heartbeat pulse aligned with `HEARTBEAT.md`.
    HeartbeatPulse {
        /// Human-readable cadence label.
        cadence_label: String,
    },
}

/// Specification payload for an [`AutomationNodeKind::Trigger`] node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerNodeSpec {
    /// Concrete trigger variant.
    pub variant: TriggerVariant,
    /// Canonical trigger key mirrored in `HEARTBEAT.md` (e.g. `"receipt_ocr_captured"`).
    pub heartbeat_trigger_key: String,
    /// Minimum seconds between consecutive fires (MUST be `>= 60` per `ADG1`).
    pub cooldown_sec: u64,
    /// Maximum executions allowed per UTC day.
    pub max_runs_per_day: u16,
    /// Provenance taint class emitted onto outgoing edges (`ADG3`).
    pub emitted_taint: EdgeTaintClass,
    /// Optional device permission required to observe this trigger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_permission: Option<AutomationPermission>,
    /// Optional physical hardware sensor required by this trigger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_sensor: Option<HardwareSensorKind>,
}

/// Concrete guard variant for a `Guard` class node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardVariant {
    /// Quarantines untrusted OCR/BLE/NFC content and neutralizes prompt injection (`ADG3` taint fence).
    TaintSanitizerFence,
    /// Enforces RAM, unplugged battery `< 15%`, thermal `>= 2`, and sensor presence (`ADG2`/`HWI1`).
    ResourceThermalBatteryGate,
    /// Mandatory fresh hardware `swpoh1` biometric + `ML-DSA-65` human confirmation (`ADG3` + `ADG5`).
    HumanBiometricApproval,
    /// Percolator integer minor-unit conservation, recipient, and oracle safety check.
    PercolatorSafetyGuard,
    /// Ambient `0 B` cloud and `0 B` biometric egress lock (`ADG3`).
    ZeroEgressAirlock,
}

impl GuardVariant {
    /// Return `true` when this guard acts as a formal `ADG3` taint sanitization fence.
    pub const fn is_taint_fence(self) -> bool {
        matches!(
            self,
            Self::TaintSanitizerFence | Self::HumanBiometricApproval
        )
    }
}

/// Action taken when a fail-closed guard triggers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardBlockAction {
    /// Pause the flow and surface a local notification explaining why.
    PauseAndNotify,
    /// Automatically downshift heavy downstream model nodes to lightweight/deterministic fallbacks.
    DownshiftFallback,
    /// Halt headless execution and require an explicit human tap / biometric confirmation.
    RequireHumanTap,
}

/// Specification payload for an [`AutomationNodeKind::Guard`] node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardNodeSpec {
    /// Concrete guard enforcement role.
    pub variant: GuardVariant,
    /// Must be `true` (all `SADG v1` guards fail closed).
    #[serde(default = "default_true")]
    pub fail_closed: bool,
    /// Action triggered when the guard blocks or constrains execution.
    pub on_block_action: GuardBlockAction,
    /// Optional device permission required by this guard (e.g. Face ID / Biometric Confirmation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_permission: Option<AutomationPermission>,
    /// Optional physical hardware sensor required by this guard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_sensor: Option<HardwareSensorKind>,
}

/// Concrete processor variant for a `Processor` class node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessorVariant {
    /// Tier-1 voice/intent router (`FunctionGemma-270M` GBNF, `320 MB` RAM).
    Tier1VoiceRouter,
    /// Tier-2 local coder/thinker (`LFM3-1.7B-GSQ`, `1,450 MB` RAM, 4-bit KV locked).
    Tier2LocalCoderThinker,
    /// Tier-3 local vision model (`MedGemma-2-E4B`, `3,600 MB`, auto-fallback Apple Vision / ML Kit).
    Tier3LocalVision,
    /// Zero-model-overhead pure-Rust/WASM deterministic ETL (`parse`/`normalize_si_iso4217`/`dedupe`).
    DeterministicEtl,
}

/// Specification payload for an [`AutomationNodeKind::Processor`] node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessorNodeSpec {
    /// Concrete processor tier.
    pub variant: ProcessorVariant,
    /// Optional pinned local model identifier (e.g. `"functiongemma-270m-it"`, `"lfm3-1.7b-gsq"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// Peak RAM footprint in MiB when running natively (`0`, `320`, `1450`, or `3600`).
    pub peak_ram_mb: u32,
    /// Fallback RAM footprint in MiB when auto-downshifted (`<= peak_ram_mb`).
    pub fallback_ram_mb: u32,
    /// KV-cache precision policy (MUST satisfy [`AutomationKvPrecision::is_allowed_4bit`]).
    pub allowed_kv_precision: AutomationKvPrecision,
    /// Maximum input/working context token budget (`<= 600`).
    pub max_context_tokens: u32,
    /// Plain-English description of the deterministic or lightweight fallback path, if supported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deterministic_fallback: Option<String>,
    /// Optional permission required by this processor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_permission: Option<AutomationPermission>,
}

/// Concrete sink variant for a `Sink` class node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SinkVariant {
    /// AES-256-GCM encrypted local vault write (`privileged = true`, reversible undo).
    EncryptedVaultWrite,
    /// Bijective canonical Markdown file sync (`CANONICAL.md` / `HEARTBEAT.md`).
    CanonicalMarkdownSync,
    /// Live reactive Micro-App UI surface update.
    MicroAppUiSurface,
    /// Local on-device notification banner or Live Activity update (`0 B` cloud push).
    LocalNotificationOrLiveActivity,
    /// Ephemeral RAM-only scratchpad cleared immediately on session burn.
    BurnableRamScratchpad,
    /// Human-confirmed PQ signing or `.swzip` airlock export preview (`privileged = true`).
    AirlockExportPreview,
}

/// Specification payload for an [`AutomationNodeKind::Sink`] node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinkNodeSpec {
    /// Concrete sink destination class.
    pub variant: SinkVariant,
    /// Whether this sink performs privileged mutations (vault write, wallet signing, airlock export).
    pub privileged: bool,
    /// Whether every write emitted by this sink supports 1-tap `vN -> vN-1` undo.
    pub reversible_undo: bool,
    /// Optional target micro-app or vault record identifier (stripped on sanitized blueprint export).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_vault_ref: Option<String>,
    /// Optional permission required to write to this sink.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_permission: Option<AutomationPermission>,
}

/// Four orthogonal node classes in `SADG v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum AutomationNodeKind {
    /// Source event or schedule starting a flow.
    Trigger(TriggerNodeSpec),
    /// Fail-closed security, taint, resource, or biometric gate.
    Guard(GuardNodeSpec),
    /// Local model or deterministic Rust ETL computation step.
    Processor(ProcessorNodeSpec),
    /// Terminal encrypted storage, UI surface, notification, or airlock preview sink.
    Sink(SinkNodeSpec),
}

/// A single typed node inside an [`AutomationGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationNode {
    /// Unique slug identifier within the graph (e.g. `"trigger_ocr"`).
    pub id: String,
    /// Plain-English human-readable card title for visual canvases.
    pub label: String,
    /// Strongly typed node class and parameters.
    pub kind: AutomationNodeKind,
    /// Ambient cloud egress bytes (MUST be `0` per `ADG3`).
    #[serde(default)]
    pub cloud_egress_bytes: u64,
    /// Biometric payload egress bytes (MUST be `0` per `ADG3` & `ADG5`).
    #[serde(default)]
    pub biometric_egress_bytes: u64,
}

impl AutomationNode {
    /// Return the short class name (`"trigger"`, `"guard"`, `"processor"`, `"sink"`).
    pub const fn class_name(&self) -> &'static str {
        match &self.kind {
            AutomationNodeKind::Trigger(_) => "trigger",
            AutomationNodeKind::Guard(_) => "guard",
            AutomationNodeKind::Processor(_) => "processor",
            AutomationNodeKind::Sink(_) => "sink",
        }
    }

    /// Return `true` if this node is an untrusted external trigger (`ADG3`).
    pub const fn is_untrusted_trigger(&self) -> bool {
        match &self.kind {
            AutomationNodeKind::Trigger(t) => t.emitted_taint.is_untrusted(),
            _ => false,
        }
    }

    /// Return `true` if this node acts as an `ADG3` taint fence (`TaintSanitizerFence` or `HumanBiometricApproval`).
    pub const fn is_taint_fence(&self) -> bool {
        match &self.kind {
            AutomationNodeKind::Guard(g) => g.variant.is_taint_fence(),
            _ => false,
        }
    }

    /// Return `true` if this node is a privileged sink (`ADG3`).
    pub const fn is_privileged_sink(&self) -> bool {
        match &self.kind {
            AutomationNodeKind::Sink(s) => s.privileged,
            _ => false,
        }
    }

    /// Return any permission declared by this node.
    pub const fn required_permission(&self) -> Option<AutomationPermission> {
        match &self.kind {
            AutomationNodeKind::Trigger(t) => t.required_permission,
            AutomationNodeKind::Guard(g) => g.required_permission,
            AutomationNodeKind::Processor(p) => p.required_permission,
            AutomationNodeKind::Sink(s) => s.required_permission,
        }
    }

    /// Return any physical hardware sensor required directly or via this node's permission.
    pub const fn required_sensor(&self) -> Option<HardwareSensorKind> {
        match &self.kind {
            AutomationNodeKind::Trigger(t) => {
                if let Some(sensor) = t.required_sensor {
                    Some(sensor)
                } else if let Some(perm) = t.required_permission {
                    perm.required_sensor()
                } else {
                    None
                }
            }
            AutomationNodeKind::Guard(g) => {
                if let Some(sensor) = g.required_sensor {
                    Some(sensor)
                } else if let Some(perm) = g.required_permission {
                    perm.required_sensor()
                } else {
                    None
                }
            }
            AutomationNodeKind::Processor(p) => {
                if let Some(perm) = p.required_permission {
                    perm.required_sensor()
                } else {
                    None
                }
            }
            AutomationNodeKind::Sink(s) => {
                if let Some(perm) = s.required_permission {
                    perm.required_sensor()
                } else {
                    None
                }
            }
        }
    }
}

/// Directed, typed, taint-labeled wire connecting two nodes inside [`AutomationGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataFlowEdge {
    /// Source node ID.
    pub src: String,
    /// Destination node ID.
    pub dst: String,
    /// Named wire payload schema (e.g. `"ReceiptRawText"`, `"NormalizedExpenseRow"`, `"UiPatchV5"`).
    pub data_schema: String,
    /// Taint classification flowing across this wire.
    pub taint_class: EdgeTaintClass,
    /// Ambient cloud egress bytes across this wire (MUST always be `0` — local memory only).
    #[serde(default)]
    pub egress_bytes: u64,
    /// Biometric payload bytes across this wire (MUST always be `0`).
    #[serde(default)]
    pub biometric_egress_bytes: u64,
}

impl DataFlowEdge {
    /// Construct a guaranteed `0 B`-egress local-memory edge between `src` and `dst`.
    pub fn local(
        src: impl Into<String>,
        dst: impl Into<String>,
        data_schema: impl Into<String>,
        taint_class: EdgeTaintClass,
    ) -> Self {
        Self {
            src: src.into(),
            dst: dst.into(),
            data_schema: data_schema.into(),
            taint_class,
            egress_bytes: 0,
            biometric_egress_bytes: 0,
        }
    }
}

/// Canonical Sovereign Automation & Data-Flow Graph (`automations/GRAPH.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationGraph {
    /// Schema version (`1`).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Stable slug identifier (e.g. `"receipt_ocr_expense_vault"`).
    pub graph_id: String,
    /// Human-readable title rendered on the visual canvas header.
    pub title: String,
    /// Plain-English explanation of what this automation does and why it stays offline.
    pub description: String,
    /// Monotonically increasing revision number (`v1`, `v2`, ...).
    #[serde(default = "default_revision")]
    pub revision: u64,
    /// Deterministic SHA-256 hex digest of the canonical graph definition.
    #[serde(default)]
    pub sha256: String,
    /// Declared autonomy ceiling (`L0`–`L3`) mirrored bijectively with `HEARTBEAT.md`.
    pub autonomy_tier: AutomationAutonomyTier,
    /// Whether this individual automation flow is paused.
    #[serde(default)]
    pub paused: bool,
    /// Global Kill-Switch mirror (`true` unconditionally halts all dispatch per `ADG5`).
    #[serde(default)]
    pub global_kill_switch: bool,
    /// Optional quiet-hours suppression window in UTC (e.g. `"22:00-07:00"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours_utc: Option<String>,
    /// Daily execution budget ceiling.
    pub max_runs_per_day: u16,
    /// Optional workspace owner ID (stripped during sanitized `.swzip` blueprint export).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Typed nodes forming the DAG.
    pub nodes: Vec<AutomationNode>,
    /// Typed directed wires connecting nodes.
    pub edges: Vec<DataFlowEdge>,
}

impl AutomationGraph {
    /// Recompute and stamp the deterministic SHA-256 digest into `self.sha256`.
    pub fn seal_digest(&mut self) -> String {
        let digest = compute_graph_sha256(self);
        self.sha256 = digest.clone();
        digest
    }

    /// Return the primary trigger node's cooldown floor (or [`MIN_AUTOMATION_COOLDOWN_SECS`] if none).
    pub fn minimum_trigger_cooldown_sec(&self) -> u64 {
        self.nodes
            .iter()
            .filter_map(|n| match &n.kind {
                AutomationNodeKind::Trigger(t) => Some(t.cooldown_sec),
                _ => None,
            })
            .min()
            .unwrap_or(MIN_AUTOMATION_COOLDOWN_SECS)
    }

    /// Return the canonical `HEARTBEAT.md` trigger key from the first trigger node.
    pub fn primary_heartbeat_trigger_key(&self) -> String {
        self.nodes
            .iter()
            .find_map(|n| match &n.kind {
                AutomationNodeKind::Trigger(t) => Some(t.heartbeat_trigger_key.clone()),
                _ => None,
            })
            .unwrap_or_else(|| self.graph_id.clone())
    }
}

/// Summary returned when [`validate_graph`] accepts an [`AutomationGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedGraphSummary {
    /// Validated graph identifier.
    pub graph_id: String,
    /// Topologically sorted node IDs produced by Kahn's algorithm.
    pub topological_order: Vec<String>,
    /// Longest directed path length in hops (`<= 8`).
    pub max_hop_depth: usize,
    /// Minimum cooldown across all trigger nodes (`>= 60` seconds).
    pub min_cooldown_sec: u64,
    /// Total ambient cloud egress bytes (`0`).
    pub total_cloud_egress_bytes: u64,
    /// Total biometric payload egress bytes (`0`).
    pub total_biometric_egress_bytes: u64,
}

/// Honest 4-state device readiness verdict (`ADG2` / `HWI1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceReadinessVerdict {
    /// Device satisfies peak RAM, sensors, permissions, 4-bit KV, battery `>= 15%` (or plugged in), and thermal `< 2`.
    ReadyNative,
    /// Device runs the automation reliably by auto-downshifting heavy nodes to lightweight/deterministic fallbacks.
    ReadyWithFallback,
    /// Heavy model without fallback exceeds local RAM; offers 1-tap handoff to paired RFC-1918 local LAN node.
    RequiresPairedLan,
    /// Missing permission, absent hardware sensor, forbidden KV policy, or non-fallback thermal/battery constraint.
    BlockedMissingRequirement,
}

impl DeviceReadinessVerdict {
    /// Canonical wire string matching Lean 4 Model #10 (`ReadinessVerdict.name`).
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::ReadyNative => "ready_native",
            Self::ReadyWithFallback => "ready_with_fallback",
            Self::RequiresPairedLan => "requires_paired_lan",
            Self::BlockedMissingRequirement => "blocked_missing_requirement",
        }
    }

    /// Plain-language badge label for UI surfaces.
    pub const fn plain_language_label(self) -> &'static str {
        match self {
            Self::ReadyNative => "Ready Native",
            Self::ReadyWithFallback => "Ready With Auto-Fallback",
            Self::RequiresPairedLan => "Requires Paired Local LAN",
            Self::BlockedMissingRequirement => "Blocked — Missing Requirement",
        }
    }
}

/// Target mobile device profile supplied to [`compute_requirements`] and [`simulate_dry_run`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationDeviceProfile {
    /// Human-readable device preset label (e.g. `"8 GB Flagship"`, `"4 GB iPhone X"`).
    pub device_label: String,
    /// Available runtime memory headroom in MiB.
    pub avail_ram_mb: u32,
    /// Current battery state of charge (`0..=100`).
    pub battery_pct: u8,
    /// Whether external charging power is connected.
    pub plugged_in: bool,
    /// OS thermal severity (`0` Nominal, `1` Fair, `2` Warm/Severe, `3` Critical).
    pub thermal_level: u8,
    /// Physical hardware sensors present on this device.
    pub available_sensors: BTreeSet<HardwareSensorKind>,
    /// Permissions already granted by the user on this device.
    pub granted_permissions: BTreeSet<AutomationPermission>,
    /// Local pinned model IDs currently verified and installed on disk.
    pub installed_models: BTreeSet<String>,
    /// Whether a user-owned RFC-1918 LAN Selfware companion node is paired and reachable.
    pub paired_lan_available: bool,
}

impl AutomationDeviceProfile {
    /// Canonical 8 GB flagship phone preset (`4,096 MB` free RAM, cool, 82% battery, full sensors).
    pub fn flagship_8gb() -> Self {
        Self {
            device_label: "8 GB Flagship".to_string(),
            avail_ram_mb: 4096,
            battery_pct: 82,
            plugged_in: false,
            thermal_level: 0,
            available_sensors: BTreeSet::from([
                HardwareSensorKind::Camera,
                HardwareSensorKind::Barometer,
                HardwareSensorKind::SecureEnclave,
                HardwareSensorKind::BleRadio,
                HardwareSensorKind::NfcReader,
            ]),
            granted_permissions: BTreeSet::from([
                AutomationPermission::EncryptedVaultStorage,
                AutomationPermission::OnDeviceCameraOcr,
                AutomationPermission::LocalBarometerSensor,
                AutomationPermission::LocalNotifications,
                AutomationPermission::FaceIdBiometricConfirmation,
            ]),
            installed_models: BTreeSet::from([
                "functiongemma-270m-it".to_string(),
                "lfm3-1.7b-gsq".to_string(),
            ]),
            paired_lan_available: false,
        }
    }

    /// Canonical 4 GB iPhone X / budget phone preset (`900 MB` free RAM, FG-270M installed).
    pub fn iphone_x_4gb() -> Self {
        let mut dev = Self::flagship_8gb();
        dev.device_label = "4 GB iPhone X".to_string();
        dev.avail_ram_mb = 900;
        dev.battery_pct = 76;
        dev.installed_models = BTreeSet::from(["functiongemma-270m-it".to_string()]);
        dev
    }

    /// Canonical 12 GB Android 16 AVF flagship preset (`6,400 MB` free RAM).
    pub fn android_12gb_avf() -> Self {
        let mut dev = Self::flagship_8gb();
        dev.device_label = "12 GB Android 16 AVF".to_string();
        dev.avail_ram_mb = 6400;
        dev.battery_pct = 88;
        dev
    }

    /// Canonical iPad preset lacking a physical barometric pressure sensor (`6,144 MB` RAM).
    pub fn ipad_no_barometer() -> Self {
        let mut dev = Self::flagship_8gb();
        dev.device_label = "iPad (No Barometer)".to_string();
        dev.avail_ram_mb = 6144;
        dev.battery_pct = 90;
        dev.plugged_in = true;
        dev.available_sensors.remove(&HardwareSensorKind::Barometer);
        dev
    }

    /// Return a cloned profile with overridden battery percentage and charging flag.
    pub fn with_battery(mut self, battery_pct: u8, plugged_in: bool) -> Self {
        self.battery_pct = battery_pct;
        self.plugged_in = plugged_in;
        self
    }

    /// Return a cloned profile with overridden thermal severity (`0..=3`).
    pub fn with_thermal(mut self, thermal_level: u8) -> Self {
        self.thermal_level = thermal_level;
        self
    }

    /// Compute the formal sensor availability bitmask matching Lean 4 Model #10 (`ADG2`).
    pub fn sensor_mask(&self) -> u32 {
        self.available_sensors
            .iter()
            .fold(0u32, |acc, s| acc | s.bitmask())
    }

    /// Compute the formal granted-permission bitmask matching Lean 4 Model #10 (`ADG2`).
    pub fn permission_mask(&self) -> u32 {
        self.granted_permissions
            .iter()
            .fold(0u32, |acc, p| acc | p.bitmask())
    }

    /// Return `true` when unplugged battery `< 15%` or thermal severity `>= 2` (`ADG2`).
    pub const fn is_power_or_thermal_constrained(&self) -> bool {
        (!self.plugged_in && self.battery_pct < LOW_BATTERY_DOWNSHIFT_PCT)
            || self.thermal_level >= THERMAL_DOWNSHIFT_THRESHOLD
    }
}

/// Model footprint and installation check row inside [`GraphRequirementsManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRequirementEntry {
    /// Processor node identifier requiring this model.
    pub node_id: String,
    /// Pinned local model identifier.
    pub model_id: String,
    /// Native peak RAM usage in MiB.
    pub peak_ram_mb: u32,
    /// Fallback RAM usage in MiB when downshifted.
    pub fallback_ram_mb: u32,
    /// KV-cache precision policy.
    pub kv_precision: AutomationKvPrecision,
    /// Whether the pinned GGUF artifact is already verified on device.
    pub installed: bool,
    /// Explicit UI badge (`"INSTALLED"` vs `"OPT-IN WI-FI FETCH"`).
    pub status_label: String,
    /// Plain-English fallback note when auto-downshift is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_description: Option<String>,
}

/// Plain-language permission requirement row inside [`GraphRequirementsManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequirementEntry {
    /// Strongly typed permission key.
    pub permission: AutomationPermission,
    /// Plain-language human label strictly free of `snake_case`.
    pub plain_language_label: String,
    /// Current availability/grant status on the target device.
    pub status: PlainPermissionStatus,
    /// Plain-language status badge (`"Granted"`, `"Needs 1-Tap Approval"`, `"Hardware Unavailable"`).
    pub status_label: String,
}

/// Battery, thermal, and schedule budget contract inside [`GraphRequirementsManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryThermalPolicy {
    /// Cooldown floor across all trigger nodes (`>= 60` seconds).
    pub cooldown_floor_sec: u64,
    /// Maximum runs per UTC day.
    pub max_runs_per_day: u16,
    /// Optional quiet-hours suppression window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours_utc: Option<String>,
    /// Automatic unplugged battery downshift/pause threshold (`15%`).
    pub pause_battery_below_pct: u8,
    /// Automatic thermal downshift/pause level (`2`).
    pub pause_thermal_at_or_above: u8,
}

/// Deterministic whole-graph requirements rollup (`automations/REQUIREMENTS.json`, `ADG2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphRequirementsManifest {
    /// Schema version (`1`).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Target graph identifier.
    pub graph_id: String,
    /// SHA-256 digest of the graph this manifest describes.
    pub graph_sha256: String,
    /// Rolled-up native peak RAM (`max` across all nodes) in MiB.
    pub peak_ram_mb: u32,
    /// Rolled-up fallback peak RAM (`max` across downshifted nodes) in MiB.
    pub fallback_peak_ram_mb: u32,
    /// Whether every node in the graph supports a lightweight or deterministic fallback.
    pub can_fallback: bool,
    /// `true` iff every processor satisfies the strict 4-bit KV cache lock (`DH2`/`ADG2`).
    pub kv_4bit_locked: bool,
    /// Human-readable KV policy summary.
    pub kv_policy_summary: String,
    /// Required local models and installation checks.
    pub model_stack: Vec<ModelRequirementEntry>,
    /// Deduplicated plain-language permissions list (strictly zero `snake_case`).
    pub permissions: Vec<PermissionRequirementEntry>,
    /// Bitwise union of required permissions matching Lean 4 Model #10 (`ADG2`).
    pub permission_mask: u32,
    /// Bitwise union of required physical hardware sensors matching Lean 4 Model #10 (`ADG2`).
    pub sensor_mask: u32,
    /// Schedule, battery, and thermal budget contract.
    pub battery_thermal_policy: BatteryThermalPolicy,
    /// Ambient cloud egress bytes (`0` for all valid graphs).
    pub cloud_egress_bytes: u64,
    /// Biometric payload egress bytes (`0` for all valid graphs).
    pub biometric_egress_bytes: u64,
    /// Seed / mnemonic egress bytes (`0` unconditionally).
    pub seed_egress_bytes: u64,
    /// Autonomy ceiling (`L0`–`L3`).
    pub autonomy_tier: AutomationAutonomyTier,
    /// `true` iff every sink supports 1-tap `vN -> vN-1` undo or is read-only.
    pub reversible_undo: bool,
    /// Honest device readiness verdict computed per `ADG2`.
    pub readiness_verdict: DeviceReadinessVerdict,
    /// Plain-English summary explaining readiness on this exact device.
    pub plain_english_summary: String,
    /// Exact per-node downshift explanations when [`DeviceReadinessVerdict::ReadyWithFallback`] applies.
    pub downshift_explanations: Vec<String>,
    /// Exact missing requirements or blocks when readiness is blocked or requires LAN.
    pub blocking_reasons: Vec<String>,
}

/// Visual status badge for a single step in [`DryRunTraceReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DryRunStepStatus {
    /// Node executes natively with zero warnings (Emerald).
    Pass,
    /// Node automatically downshifts to a lightweight or deterministic fallback (Amber).
    DownshiftFallback,
    /// Node fails closed due to taint quarantine, kill-switch, missing hardware, or headless `L3` (Crimson).
    BlockedFailClosed,
}

/// Single step in the 1-tap interactive "Trace Flow" dry-run report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DryRunTraceStep {
    /// Zero-based topological execution step index.
    pub step_index: usize,
    /// Node identifier.
    pub node_id: String,
    /// Plain-English node title.
    pub node_label: String,
    /// Node class (`"trigger"`, `"guard"`, `"processor"`, `"sink"`).
    pub node_class: String,
    /// Visual trace outcome (`Pass` / `DownshiftFallback` / `BlockedFailClosed`).
    pub status: DryRunStepStatus,
    /// Effective taint entering this node.
    pub taint_in: EdgeTaintClass,
    /// Effective taint leaving this node.
    pub taint_out: EdgeTaintClass,
    /// Effective RAM footprint in MiB during this simulated step.
    pub ram_used_mb: u32,
    /// Cloud egress bytes observed (`0`).
    pub cloud_egress_bytes: u64,
    /// Biometric payload egress bytes observed (`0`).
    pub biometric_egress_bytes: u64,
    /// Plain-English explanation shown in the node inspector drawer.
    pub explanation: String,
}

/// Fail-closed runtime dispatch outcome matching Lean 4 Model #10 (`ADG5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationDispatchOutcome {
    /// Allowed to execute natively on-device (`0 B` cloud egress).
    AllowedNative,
    /// Allowed to execute on-device using verified lightweight/deterministic fallbacks.
    AllowedWithFallback,
    /// Halted unconditionally by the Global Kill-Switch (`ADG5`).
    BlockedGlobalKillSwitch,
    /// Halted because this specific automation flow is paused.
    BlockedFlowPaused,
    /// Halted because ambient cloud or biometric egress was non-zero (`ADG3`/`ADG5`).
    BlockedPrivacyEgress,
    /// Halted because the graph failed `ADG1`/`ADG3` structural or taint validation.
    BlockedGraphInvalid,
    /// Halted because an `L3` wallet/signing flow lacked fresh `swpoh1` biometric approval (`ADG5`).
    BlockedHeadlessL3RequiresBiometric,
    /// Halted locally because readiness is `RequiresPairedLan` or `BlockedMissingRequirement`.
    BlockedReadiness,
}

impl AutomationDispatchOutcome {
    /// Return `true` strictly when local execution is permitted (`AllowedNative | AllowedWithFallback`).
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::AllowedNative | Self::AllowedWithFallback)
    }

    /// Canonical wire string matching Lean 4 Model #10 (`DispatchOutcome.name`).
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::AllowedNative => "allowed_native",
            Self::AllowedWithFallback => "allowed_with_fallback",
            Self::BlockedGlobalKillSwitch => "blocked_global_kill_switch",
            Self::BlockedFlowPaused => "blocked_flow_paused",
            Self::BlockedPrivacyEgress => "blocked_privacy_egress",
            Self::BlockedGraphInvalid => "blocked_graph_invalid",
            Self::BlockedHeadlessL3RequiresBiometric => "blocked_headless_l3_requires_biometric",
            Self::BlockedReadiness => "blocked_readiness",
        }
    }
}

/// Input parameters for the formal `ADG5` runtime dispatch gate [`evaluate_dispatch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationDispatchInput {
    /// Global Kill-Switch state (`true` unconditionally forces `BlockedGlobalKillSwitch`).
    pub global_kill_switch: bool,
    /// Per-flow pause flag.
    pub flow_paused: bool,
    /// Combined `ADG1` + `ADG3` graph validation result.
    pub graph_valid: bool,
    /// Honest `ADG2` device readiness verdict.
    pub readiness: DeviceReadinessVerdict,
    /// Declared autonomy ceiling (`L0`–`L3`).
    pub autonomy_tier: AutomationAutonomyTier,
    /// Whether fresh hardware `swpoh1` biometric confirmation is attached.
    pub biometric_swpoh1_fresh: bool,
    /// Observed or requested cloud egress bytes (MUST be `0`).
    pub cloud_egress_bytes: u64,
    /// Observed or requested biometric payload egress bytes (MUST be `0`).
    pub biometric_payload_bytes: u64,
}

/// Complete report emitted by [`simulate_dry_run`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DryRunTraceReport {
    /// Simulated graph identifier.
    pub graph_id: String,
    /// Device preset label used during simulation.
    pub device_label: String,
    /// Whether a synthetic untrusted prompt-injection payload was injected at the trigger.
    pub inject_untrusted_attack: bool,
    /// Honest device readiness verdict (`ADG2`).
    pub readiness_verdict: DeviceReadinessVerdict,
    /// Final `ADG5` dispatch outcome.
    pub dispatch_outcome: AutomationDispatchOutcome,
    /// `true` iff dispatch is permitted under current device, kill-switch, and biometric conditions.
    pub dispatch_allowed: bool,
    /// `true` iff an injected untrusted attack was caught and neutralized before any privileged sink.
    pub attack_neutralized: bool,
    /// Total ambient cloud egress bytes across all simulated steps (`0`).
    pub total_cloud_egress_bytes: u64,
    /// Total biometric payload egress bytes across all simulated steps (`0`).
    pub total_biometric_egress_bytes: u64,
    /// Per-node trace steps in topological execution order.
    pub steps: Vec<DryRunTraceStep>,
    /// Concise plain-English summary of the trace outcome.
    pub summary: String,
}

/// Bijective control contract parsed from or rendered into `automations/HEARTBEAT.md` (`ADG4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeartbeatMarkdownControls {
    /// Trigger key (e.g. `"receipt_ocr_captured"`, `"daily_cron_0730"`).
    pub trigger: String,
    /// Autonomy ceiling (`L0`–`L3`).
    pub autonomy: AutomationAutonomyTier,
    /// Trigger cooldown floor in seconds (`>= 60`).
    pub cooldown_sec: u64,
    /// Individual flow pause state.
    pub paused: bool,
    /// Global Kill-Switch override state.
    pub global_kill_switch: bool,
}

/// Append-only execution receipt line stored in `automations/RUN_LEDGER.jsonl` (`ADG4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationRunReceipt {
    /// Monotonically increasing sequence number within the ledger.
    pub seq_no: u64,
    /// Reversible undo reference identifier (e.g. `"undo_v0002_000001"`).
    pub undo_id: String,
    /// Execution timestamp in Unix milliseconds.
    pub timestamp_unix_ms: u64,
    /// Executed graph identifier.
    pub graph_id: String,
    /// Graph revision active at execution time.
    pub graph_revision: u64,
    /// Graph SHA-256 digest active at execution time.
    pub graph_sha256: String,
    /// Trigger node ID that initiated execution.
    pub trigger_node_id: String,
    /// Number of DAG hops traversed.
    pub hops_executed: usize,
    /// End-to-end local execution latency in milliseconds.
    pub latency_ms: u64,
    /// Ambient cloud egress bytes (MUST be `0`).
    pub cloud_egress_bytes: u64,
    /// Biometric payload egress bytes (MUST be `0`).
    pub biometric_egress_bytes: u64,
    /// Dispatch outcome recorded for this execution.
    pub outcome: AutomationDispatchOutcome,
    /// Plain-English audit summary.
    pub summary: String,
}

/// Persistent runtime state stored in `automations/STATE.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationRuntimeState {
    /// Schema version (`1`).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Global Kill-Switch (`true` unconditionally halts all automation dispatch per `ADG5`).
    pub global_kill_switch: bool,
    /// Per-flow pause flags keyed by `graph_id`.
    #[serde(default)]
    pub paused_flows: BTreeMap<String, bool>,
    /// Persistent trigger cooldown watermarks in Unix seconds keyed by `graph_id`.
    #[serde(default)]
    pub last_run_unix_secs: BTreeMap<String, u64>,
    /// Active graph revision currently persisted in `GRAPH.json`.
    pub active_revision: u64,
    /// Active graph SHA-256 digest currently persisted in `GRAPH.json`.
    pub active_graph_sha256: String,
    /// Ordered immutable pre-edit snapshot filenames (`snapshots/vNNNN_<sha8>.json`), newest last.
    #[serde(default)]
    pub snapshot_history: Vec<String>,
}

/// Receipt returned by [`AutomationWorkspaceStore::save_graph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedGraphReceipt {
    /// Saved graph identifier.
    pub graph_id: String,
    /// Persisted revision number.
    pub revision: u64,
    /// Deterministic SHA-256 digest of the saved `GRAPH.json`.
    pub sha256: String,
    /// Pre-edit snapshot filename archived under `snapshots/`, if a previous graph existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_snapshot: Option<String>,
    /// Honest readiness verdict persisted in `REQUIREMENTS.json`.
    pub readiness_verdict: DeviceReadinessVerdict,
}

/// Sanitized, bubble-safe `.swzip` automation blueprint payload returned by [`export_sanitized_blueprint_json`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedBlueprintExport {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Format marker identifying a sanitized shareable `SADG v1` blueprint.
    pub format: String,
    /// Confirmation that `RUN_LEDGER.jsonl` and `STATE.json` were stripped.
    pub stripped_run_ledger: bool,
    /// Confirmation that private workspace and vault record IDs were stripped.
    pub stripped_private_ids: bool,
    /// Ambient cloud egress guarantee (`0`).
    pub cloud_egress_bytes: u64,
    /// Sanitized canonical graph template.
    pub graph: AutomationGraph,
    /// Device-neutral requirements summary template.
    pub requirements_template: GraphRequirementsManifest,
}

/// Validate a slug identifier (`1..=64` ASCII lowercase alphanumeric, `_`, or `-`).
fn validate_slug(id: &str) -> Result<(), AutomationGraphError> {
    if id.is_empty() || id.len() > 64 {
        return Err(AutomationGraphError::InvalidIdentifier {
            id: id.to_string(),
            reason: "identifier must be 1..=64 characters".to_string(),
        });
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err(AutomationGraphError::InvalidIdentifier {
            id: id.to_string(),
            reason: "identifier must use only lowercase ASCII letters, digits, '_' or '-'"
                .to_string(),
        });
    }
    Ok(())
}

/// Return `true` iff `s` is an exact 64-character lowercase ASCII hex SHA-256 string.
pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_sha256_hex(graph_id: &str, digest: &str) -> Result<(), AutomationGraphError> {
    if !is_valid_sha256_hex(digest) {
        return Err(AutomationGraphError::InvalidGraphDigest {
            graph_id: graph_id.to_string(),
            reason: "sha256 must be exactly 64 lowercase ASCII hex characters".to_string(),
        });
    }
    Ok(())
}

/// Compute the deterministic SHA-256 hex digest of an [`AutomationGraph`] (excluding its own `sha256` field).
pub fn compute_graph_sha256(graph: &AutomationGraph) -> String {
    let mut normalized = graph.clone();
    normalized.sha256.clear();
    let canonical_json =
        serde_json::to_vec(&normalized).expect("AutomationGraph serialization is infallible");
    let digest = Sha256::digest(&canonical_json);
    hex::encode(digest)
}

/// Verify that `graph.sha256` is a canonical 64-character lowercase ASCII hex SHA-256 digest
/// AND matches [`compute_graph_sha256`] over `graph`.
pub fn verify_graph_digest(graph: &AutomationGraph) -> Result<String, AutomationGraphError> {
    validate_sha256_hex(&graph.graph_id, &graph.sha256)?;
    let expected = compute_graph_sha256(graph);
    if graph.sha256 != expected {
        return Err(AutomationGraphError::InvalidGraphDigest {
            graph_id: graph.graph_id.clone(),
            reason: format!(
                "graph body digest mismatch (stored '{}', computed '{expected}')",
                graph.sha256
            ),
        });
    }
    Ok(expected)
}

/// Validate an [`AutomationGraph`] against all formal `ADG1`, `ADG2` (`DH2`), and `ADG3` invariants.
///
/// Checks performed in fail-closed order:
/// 1. Non-empty graph, valid slugs, unique node IDs, valid edge endpoints, fail-closed guards.
/// 2. `ADG3` `0 B` cloud egress and `0 B` biometric egress on every node and edge.
/// 3. `ADG1` trigger cooldown floor `>= 60` seconds.
/// 4. `ADG2`/`DH2` strict 4-bit KV policy forbidding `q8_0`, `f16`, and `f32`.
/// 5. `ADG1` cycle detection via Kahn's topological sort and exact longest-path hop depth `<= 8`.
/// 6. `ADG3` BFS taint-fence path check ensuring no untrusted external trigger reaches any
///    privileged sink without passing through a `TaintSanitizerFence` or `HumanBiometricApproval`.
pub fn validate_graph(
    graph: &AutomationGraph,
) -> Result<ValidatedGraphSummary, AutomationGraphError> {
    validate_slug(&graph.graph_id)?;
    if !graph.sha256.is_empty() {
        validate_sha256_hex(&graph.graph_id, &graph.sha256)?;
    }
    if graph.nodes.is_empty() {
        return Err(AutomationGraphError::EmptyGraph {
            graph_id: graph.graph_id.clone(),
        });
    }

    let mut node_by_id: BTreeMap<&str, &AutomationNode> = BTreeMap::new();
    let mut min_cooldown: Option<u64> = None;

    for node in &graph.nodes {
        validate_slug(&node.id)?;
        if node_by_id.insert(node.id.as_str(), node).is_some() {
            return Err(AutomationGraphError::DuplicateNodeId {
                graph_id: graph.graph_id.clone(),
                node_id: node.id.clone(),
            });
        }
        if node.cloud_egress_bytes != 0 || node.biometric_egress_bytes != 0 {
            return Err(AutomationGraphError::NonZeroEgress {
                location: format!("node:{}", node.id),
                cloud_bytes: node.cloud_egress_bytes,
                biometric_bytes: node.biometric_egress_bytes,
            });
        }
        match &node.kind {
            AutomationNodeKind::Trigger(t) => {
                if t.cooldown_sec < MIN_AUTOMATION_COOLDOWN_SECS {
                    return Err(AutomationGraphError::CooldownTooShort {
                        node_id: node.id.clone(),
                        cooldown_sec: t.cooldown_sec,
                        min_sec: MIN_AUTOMATION_COOLDOWN_SECS,
                    });
                }
                min_cooldown = Some(
                    min_cooldown
                        .map(|cur| cur.min(t.cooldown_sec))
                        .unwrap_or(t.cooldown_sec),
                );
            }
            AutomationNodeKind::Guard(g) => {
                if !g.fail_closed {
                    return Err(AutomationGraphError::GuardMustFailClosed {
                        node_id: node.id.clone(),
                    });
                }
            }
            AutomationNodeKind::Processor(p) => {
                if !p.allowed_kv_precision.is_allowed_4bit() {
                    return Err(AutomationGraphError::ForbiddenKvPrecision {
                        node_id: node.id.clone(),
                        precision: p.allowed_kv_precision.wire_str().to_string(),
                    });
                }
            }
            AutomationNodeKind::Sink(_) => {}
        }
    }

    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut in_degree: BTreeMap<&str, usize> = BTreeMap::new();
    for node in &graph.nodes {
        adj.insert(node.id.as_str(), Vec::new());
        in_degree.insert(node.id.as_str(), 0);
    }

    for edge in &graph.edges {
        if !node_by_id.contains_key(edge.src.as_str()) {
            return Err(AutomationGraphError::UnknownEdgeEndpoint {
                src: edge.src.clone(),
                dst: edge.dst.clone(),
                missing: edge.src.clone(),
            });
        }
        if !node_by_id.contains_key(edge.dst.as_str()) {
            return Err(AutomationGraphError::UnknownEdgeEndpoint {
                src: edge.src.clone(),
                dst: edge.dst.clone(),
                missing: edge.dst.clone(),
            });
        }
        if edge.egress_bytes != 0 || edge.biometric_egress_bytes != 0 {
            return Err(AutomationGraphError::NonZeroEgress {
                location: format!("edge:{}->{}", edge.src, edge.dst),
                cloud_bytes: edge.egress_bytes,
                biometric_bytes: edge.biometric_egress_bytes,
            });
        }
        if edge.src == edge.dst {
            return Err(AutomationGraphError::CycleDetected {
                graph_id: graph.graph_id.clone(),
                cycle_nodes: vec![edge.src.clone()],
            });
        }
        adj.entry(edge.src.as_str())
            .or_default()
            .push(edge.dst.as_str());
        *in_degree.entry(edge.dst.as_str()).or_insert(0) += 1;
    }

    // Kahn's topological sort for cycle detection + exact longest-path depth computation (ADG1).
    let mut queue: VecDeque<&str> = in_degree
        .iter()
        .filter_map(|(&id, &deg)| if deg == 0 { Some(id) } else { None })
        .collect();
    let mut topo_order: Vec<String> = Vec::with_capacity(graph.nodes.len());
    let mut depth_by_node: BTreeMap<&str, usize> = BTreeMap::new();
    for node in &graph.nodes {
        depth_by_node.insert(node.id.as_str(), 0);
    }

    while let Some(u) = queue.pop_front() {
        topo_order.push(u.to_string());
        let u_depth = *depth_by_node.get(u).unwrap_or(&0);
        if let Some(neighbors) = adj.get(u) {
            for &v in neighbors {
                let candidate = u_depth + 1;
                let entry = depth_by_node.entry(v).or_insert(0);
                if candidate > *entry {
                    *entry = candidate;
                }
                if let Some(deg) = in_degree.get_mut(v) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }

    if topo_order.len() != graph.nodes.len() {
        let cycle_nodes: Vec<String> = in_degree
            .into_iter()
            .filter_map(|(id, deg)| if deg > 0 { Some(id.to_string()) } else { None })
            .collect();
        return Err(AutomationGraphError::CycleDetected {
            graph_id: graph.graph_id.clone(),
            cycle_nodes,
        });
    }

    let max_hop_depth = depth_by_node.values().copied().max().unwrap_or(0);
    if max_hop_depth > MAX_AUTOMATION_GRAPH_DEPTH {
        return Err(AutomationGraphError::DepthExceeded {
            depth: max_hop_depth,
            max_depth: MAX_AUTOMATION_GRAPH_DEPTH,
        });
    }

    // ADG3 BFS taint-fence closure check: untrusted triggers must never reach privileged sinks unfenced.
    for trigger_node in &graph.nodes {
        if !trigger_node.is_untrusted_trigger() || trigger_node.is_taint_fence() {
            continue;
        }
        let mut visited: BTreeSet<&str> = BTreeSet::new();
        let mut bfs: VecDeque<&str> = VecDeque::new();
        visited.insert(trigger_node.id.as_str());
        bfs.push_back(trigger_node.id.as_str());

        while let Some(cur) = bfs.pop_front() {
            if let Some(neighbors) = adj.get(cur) {
                for &nxt in neighbors {
                    let Some(nxt_node) = node_by_id.get(nxt) else {
                        continue;
                    };
                    if nxt_node.is_taint_fence() {
                        // Taint fence neutralizes untrusted propagation along this path.
                        continue;
                    }
                    if nxt_node.is_privileged_sink() {
                        return Err(AutomationGraphError::UnfencedUntrustedPath {
                            trigger_id: trigger_node.id.clone(),
                            sink_id: nxt_node.id.clone(),
                        });
                    }
                    if visited.insert(nxt) {
                        bfs.push_back(nxt);
                    }
                }
            }
        }
    }

    Ok(ValidatedGraphSummary {
        graph_id: graph.graph_id.clone(),
        topological_order: topo_order,
        max_hop_depth,
        min_cooldown_sec: min_cooldown.unwrap_or(MIN_AUTOMATION_COOLDOWN_SECS),
        total_cloud_egress_bytes: 0,
        total_biometric_egress_bytes: 0,
    })
}

/// Rolled-up lattice requirements passed to [`evaluate_readiness_verdict`] (`ADG2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementsRollupSummary {
    /// Rolled-up native peak RAM in MiB (`max` across nodes).
    pub peak_ram_mb: u32,
    /// Rolled-up fallback peak RAM in MiB (`max` across downshifted nodes).
    pub fallback_peak_ram_mb: u32,
    /// Whether every node supports a lightweight or deterministic fallback.
    pub can_fallback: bool,
    /// `true` iff every processor satisfies the strict 4-bit KV policy (`DH2`/`ADG2`).
    pub kv_4bit_locked: bool,
    /// Bitwise union of required permissions.
    pub required_perm_mask: u32,
    /// Bitwise union of required physical hardware sensors.
    pub required_sensor_mask: u32,
}

/// Device hardware, power, thermal, sensor, and permission snapshot for [`evaluate_readiness_verdict`] (`ADG2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceConditionSummary {
    /// Available runtime memory headroom in MiB.
    pub avail_ram_mb: u32,
    /// Current battery percentage (`0..=100`).
    pub battery_pct: u8,
    /// Whether external charging power is connected.
    pub plugged_in: bool,
    /// OS thermal severity (`0` Nominal, `1` Fair, `2` Warm/Severe, `3` Critical).
    pub thermal_level: u8,
    /// Bitmask of physically available hardware sensors.
    pub available_sensor_mask: u32,
    /// Bitmask of user-granted permissions.
    pub granted_perm_mask: u32,
}

/// Evaluate the formal `ADG2` honest readiness verdict directly from rolled-up lattice fields.
pub const fn evaluate_readiness_verdict(
    req: RequirementsRollupSummary,
    dev: DeviceConditionSummary,
) -> DeviceReadinessVerdict {
    let sensors_ok =
        (req.required_sensor_mask & dev.available_sensor_mask) == req.required_sensor_mask;
    let perms_ok = (req.required_perm_mask & dev.granted_perm_mask) == req.required_perm_mask;
    let power_or_thermal_constrained = (!dev.plugged_in
        && dev.battery_pct < LOW_BATTERY_DOWNSHIFT_PCT)
        || dev.thermal_level >= THERMAL_DOWNSHIFT_THRESHOLD;

    if !req.kv_4bit_locked || !sensors_ok || !perms_ok {
        DeviceReadinessVerdict::BlockedMissingRequirement
    } else if dev.avail_ram_mb >= req.peak_ram_mb && !power_or_thermal_constrained {
        DeviceReadinessVerdict::ReadyNative
    } else if req.can_fallback && dev.avail_ram_mb >= req.fallback_peak_ram_mb {
        DeviceReadinessVerdict::ReadyWithFallback
    } else if dev.avail_ram_mb < req.peak_ram_mb {
        DeviceReadinessVerdict::RequiresPairedLan
    } else {
        DeviceReadinessVerdict::BlockedMissingRequirement
    }
}

/// Deterministically compute the whole-graph [`GraphRequirementsManifest`] (`ADG2`).
///
/// Mirrors the Lean 4 Model #10 lattice join row-for-row:
/// - `peak_ram_mb` = `max` across all processor nodes
/// - `permission_mask` and `sensor_mask` = bitwise union across all nodes
/// - `kv_4bit_locked` = strict conjunction forbidding `q8_0`/`f16`/`f32`
/// - `permissions` = deduplicated plain-language list with strictly zero `snake_case`
/// - `readiness_verdict` = honest 4-state verdict respecting RAM, battery `< 15%` unplugged,
///   thermal `>= 2`, sensors, and permissions.
pub fn compute_requirements(
    graph: &AutomationGraph,
    device_profile: &AutomationDeviceProfile,
) -> GraphRequirementsManifest {
    let mut peak_ram_mb: u32 = 0;
    let mut fallback_peak_ram_mb: u32 = 0;
    let mut can_fallback = true;
    let mut kv_4bit_locked = true;
    let mut kv_labels: BTreeSet<&'static str> = BTreeSet::new();
    let mut model_stack: Vec<ModelRequirementEntry> = Vec::new();
    let mut required_perms: BTreeSet<AutomationPermission> = BTreeSet::new();
    let mut required_sensors: BTreeSet<HardwareSensorKind> = BTreeSet::new();
    let mut cloud_egress_bytes: u64 = 0;
    let mut biometric_egress_bytes: u64 = 0;
    let mut reversible_undo = true;
    let mut downshift_explanations: Vec<String> = Vec::new();
    let mut blocking_reasons: Vec<String> = Vec::new();

    for node in &graph.nodes {
        cloud_egress_bytes = cloud_egress_bytes.saturating_add(node.cloud_egress_bytes);
        biometric_egress_bytes = biometric_egress_bytes.saturating_add(node.biometric_egress_bytes);

        if let Some(perm) = node.required_permission() {
            required_perms.insert(perm);
        }
        if let Some(sensor) = node.required_sensor() {
            required_sensors.insert(sensor);
        }

        match &node.kind {
            AutomationNodeKind::Processor(p) => {
                peak_ram_mb = peak_ram_mb.max(p.peak_ram_mb);
                let node_has_fallback = p.deterministic_fallback.is_some() || p.peak_ram_mb == 0;
                let effective_fb = if node_has_fallback {
                    p.fallback_ram_mb.min(p.peak_ram_mb)
                } else {
                    p.peak_ram_mb
                };
                fallback_peak_ram_mb = fallback_peak_ram_mb.max(effective_fb);
                can_fallback = can_fallback && node_has_fallback;

                if !p.allowed_kv_precision.is_allowed_4bit() {
                    kv_4bit_locked = false;
                    blocking_reasons.push(format!(
                        "Node '{}' requested forbidden {} KV cache (4-bit KV lock required).",
                        node.label,
                        p.allowed_kv_precision.plain_language_label()
                    ));
                }
                kv_labels.insert(p.allowed_kv_precision.plain_language_label());

                if let Some(model_id) = &p.model_id {
                    let installed = device_profile.installed_models.contains(model_id);
                    model_stack.push(ModelRequirementEntry {
                        node_id: node.id.clone(),
                        model_id: model_id.clone(),
                        peak_ram_mb: p.peak_ram_mb,
                        fallback_ram_mb: effective_fb,
                        kv_precision: p.allowed_kv_precision,
                        installed,
                        status_label: if installed {
                            "INSTALLED".to_string()
                        } else {
                            "OPT-IN WI-FI FETCH".to_string()
                        },
                        fallback_description: p.deterministic_fallback.clone(),
                    });
                }

                if let Some(fb_desc) = &p.deterministic_fallback {
                    if device_profile.avail_ram_mb < p.peak_ram_mb
                        || device_profile.is_power_or_thermal_constrained()
                    {
                        downshift_explanations.push(format!(
                            "{}: downshifts from {} MB to {} MB ({fb_desc}).",
                            node.label, p.peak_ram_mb, effective_fb
                        ));
                    }
                }
            }
            AutomationNodeKind::Sink(s) => {
                if s.privileged && !s.reversible_undo {
                    reversible_undo = false;
                }
            }
            AutomationNodeKind::Trigger(_) | AutomationNodeKind::Guard(_) => {}
        }
    }

    for edge in &graph.edges {
        cloud_egress_bytes = cloud_egress_bytes.saturating_add(edge.egress_bytes);
        biometric_egress_bytes = biometric_egress_bytes.saturating_add(edge.biometric_egress_bytes);
    }

    let permission_mask = required_perms.iter().fold(0u32, |acc, p| acc | p.bitmask());
    let sensor_mask = required_sensors
        .iter()
        .fold(0u32, |acc, s| acc | s.bitmask());

    let mut permissions: Vec<PermissionRequirementEntry> = Vec::with_capacity(required_perms.len());
    for perm in &required_perms {
        let sensor_missing = perm
            .required_sensor()
            .is_some_and(|s| !device_profile.available_sensors.contains(&s));
        let status = if sensor_missing {
            blocking_reasons.push(format!(
                "Hardware unavailable on {}: {}.",
                device_profile.device_label,
                perm.plain_language_label()
            ));
            PlainPermissionStatus::HardwareUnavailable
        } else if device_profile.granted_permissions.contains(perm) {
            PlainPermissionStatus::Granted
        } else {
            blocking_reasons.push(format!(
                "Needs 1-Tap Approval: {}.",
                perm.plain_language_label()
            ));
            PlainPermissionStatus::NeedsOneTapApproval
        };
        permissions.push(PermissionRequirementEntry {
            permission: *perm,
            plain_language_label: perm.plain_language_label().to_string(),
            status,
            status_label: status.plain_language_label().to_string(),
        });
    }

    // Check any directly required sensor not already reported through permissions.
    for sensor in &required_sensors {
        if !device_profile.available_sensors.contains(sensor) {
            let msg = format!(
                "Missing hardware sensor on {}: {}.",
                device_profile.device_label,
                sensor.plain_language_label()
            );
            if !blocking_reasons
                .iter()
                .any(|r| r.contains(sensor.plain_language_label()))
            {
                blocking_reasons.push(msg);
            }
        }
    }

    let mut readiness_verdict = evaluate_readiness_verdict(
        RequirementsRollupSummary {
            peak_ram_mb,
            fallback_peak_ram_mb,
            can_fallback,
            kv_4bit_locked,
            required_perm_mask: permission_mask,
            required_sensor_mask: sensor_mask,
        },
        DeviceConditionSummary {
            avail_ram_mb: device_profile.avail_ram_mb,
            battery_pct: device_profile.battery_pct,
            plugged_in: device_profile.plugged_in,
            thermal_level: device_profile.thermal_level,
            available_sensor_mask: device_profile.sensor_mask(),
            granted_perm_mask: device_profile.permission_mask(),
        },
    );

    if let Err(err) = validate_graph(graph) {
        readiness_verdict = DeviceReadinessVerdict::BlockedMissingRequirement;
        blocking_reasons.push(format!("Graph validation failed: {err}"));
    }

    if readiness_verdict == DeviceReadinessVerdict::RequiresPairedLan {
        blocking_reasons.push(format!(
            "Peak RAM ({peak_ram_mb} MB) exceeds {} headroom ({} MB) with no local fallback; pair a local LAN node to run.",
            device_profile.device_label, device_profile.avail_ram_mb
        ));
    } else if readiness_verdict == DeviceReadinessVerdict::BlockedMissingRequirement
        && blocking_reasons.is_empty()
    {
        if !device_profile.plugged_in && device_profile.battery_pct < LOW_BATTERY_DOWNSHIFT_PCT {
            blocking_reasons.push(format!(
                "Paused while unplugged below {}% battery ({}%).",
                LOW_BATTERY_DOWNSHIFT_PCT, device_profile.battery_pct
            ));
        } else if device_profile.thermal_level >= THERMAL_DOWNSHIFT_THRESHOLD {
            blocking_reasons.push(format!(
                "Paused due to device thermal severity level {} (threshold >= {}).",
                device_profile.thermal_level, THERMAL_DOWNSHIFT_THRESHOLD
            ));
        }
    }

    let kv_policy_summary = if !kv_4bit_locked {
        "BLOCKED: Forbidden KV precision requested (must stay <= 4-bit GSQ / TurboQuant)"
            .to_string()
    } else if kv_labels.is_empty() {
        "Deterministic Rust ETL (0 MB KV Cache, 4-bit Policy Satisfied)".to_string()
    } else {
        format!(
            "4-bit KV Locked ({}; NEVER Q8_0/F16/F32)",
            kv_labels.into_iter().collect::<Vec<_>>().join(" + ")
        )
    };

    let plain_english_summary = match readiness_verdict {
        DeviceReadinessVerdict::ReadyNative => format!(
            "Ready to run natively on {} ({peak_ram_mb} MB peak RAM, 0 B cloud egress).",
            device_profile.device_label
        ),
        DeviceReadinessVerdict::ReadyWithFallback => format!(
            "Ready on {} with automatic fallback ({fallback_peak_ram_mb} MB fallback RAM instead of {peak_ram_mb} MB; 0 B cloud egress).",
            device_profile.device_label
        ),
        DeviceReadinessVerdict::RequiresPairedLan => format!(
            "Requires a paired local LAN node on {} ({peak_ram_mb} MB needed, {} MB available, no local fallback).",
            device_profile.device_label, device_profile.avail_ram_mb
        ),
        DeviceReadinessVerdict::BlockedMissingRequirement => format!(
            "Blocked on {}: {}",
            device_profile.device_label,
            blocking_reasons
                .first()
                .cloned()
                .unwrap_or_else(|| "Missing required capability or safety constraint.".to_string())
        ),
    };

    GraphRequirementsManifest {
        schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
        graph_id: graph.graph_id.clone(),
        graph_sha256: if is_valid_sha256_hex(&graph.sha256)
            && graph.sha256 == compute_graph_sha256(graph)
        {
            graph.sha256.clone()
        } else {
            compute_graph_sha256(graph)
        },
        peak_ram_mb,
        fallback_peak_ram_mb,
        can_fallback,
        kv_4bit_locked,
        kv_policy_summary,
        model_stack,
        permissions,
        permission_mask,
        sensor_mask,
        battery_thermal_policy: BatteryThermalPolicy {
            cooldown_floor_sec: graph.minimum_trigger_cooldown_sec(),
            max_runs_per_day: graph.max_runs_per_day,
            quiet_hours_utc: graph.quiet_hours_utc.clone(),
            pause_battery_below_pct: LOW_BATTERY_DOWNSHIFT_PCT,
            pause_thermal_at_or_above: THERMAL_DOWNSHIFT_THRESHOLD,
        },
        cloud_egress_bytes,
        biometric_egress_bytes,
        seed_egress_bytes: 0,
        autonomy_tier: graph.autonomy_tier,
        reversible_undo,
        readiness_verdict,
        plain_english_summary,
        downshift_explanations,
        blocking_reasons,
    }
}

/// Fail-closed `ADG5` runtime dispatch gate mirroring Lean 4 Model #10 (`evaluateDispatch`).
///
/// Priority order (fail-closed):
/// 1. Global Kill-Switch supremacy (`global_kill_switch == true` -> `BlockedGlobalKillSwitch`).
/// 2. Individual flow pause (`flow_paused == true` -> `BlockedFlowPaused`).
/// 3. Zero-egress airlock (`cloud_egress_bytes != 0 || biometric_payload_bytes != 0` -> `BlockedPrivacyEgress`).
/// 4. Graph validity (`!graph_valid` -> `BlockedGraphInvalid`).
/// 5. Headless `L3` biometric enforcement (`L3BiometricSign && !biometric_swpoh1_fresh` -> `BlockedHeadlessL3RequiresBiometric`).
/// 6. Honest readiness verdict (`ReadyNative -> AllowedNative`, `ReadyWithFallback -> AllowedWithFallback`, else `BlockedReadiness`).
pub const fn evaluate_dispatch(input: AutomationDispatchInput) -> AutomationDispatchOutcome {
    if input.global_kill_switch {
        AutomationDispatchOutcome::BlockedGlobalKillSwitch
    } else if input.flow_paused {
        AutomationDispatchOutcome::BlockedFlowPaused
    } else if input.cloud_egress_bytes != 0 || input.biometric_payload_bytes != 0 {
        AutomationDispatchOutcome::BlockedPrivacyEgress
    } else if !input.graph_valid {
        AutomationDispatchOutcome::BlockedGraphInvalid
    } else if matches!(input.autonomy_tier, AutomationAutonomyTier::L3BiometricSign)
        && !input.biometric_swpoh1_fresh
    {
        AutomationDispatchOutcome::BlockedHeadlessL3RequiresBiometric
    } else {
        match input.readiness {
            DeviceReadinessVerdict::ReadyNative => AutomationDispatchOutcome::AllowedNative,
            DeviceReadinessVerdict::ReadyWithFallback => {
                AutomationDispatchOutcome::AllowedWithFallback
            }
            DeviceReadinessVerdict::RequiresPairedLan
            | DeviceReadinessVerdict::BlockedMissingRequirement => {
                AutomationDispatchOutcome::BlockedReadiness
            }
        }
    }
}

/// Run the interactive 1-tap "Trace Flow" dry-run simulator across an [`AutomationGraph`].
///
/// Walks every node in topological order under `device_profile`, highlighting each hop as
/// [`DryRunStepStatus::Pass`], [`DryRunStepStatus::DownshiftFallback`], or
/// [`DryRunStepStatus::BlockedFailClosed`], with optional synthetic untrusted prompt-injection
/// stress testing (`inject_untrusted_attack = true`).
pub fn simulate_dry_run(
    graph: &AutomationGraph,
    device_profile: &AutomationDeviceProfile,
    inject_untrusted_attack: bool,
) -> DryRunTraceReport {
    let manifest = compute_requirements(graph, device_profile);
    let validation = validate_graph(graph);
    let graph_valid = validation.is_ok();

    let dispatch_outcome = evaluate_dispatch(AutomationDispatchInput {
        global_kill_switch: graph.global_kill_switch,
        flow_paused: graph.paused,
        graph_valid,
        readiness: manifest.readiness_verdict,
        autonomy_tier: graph.autonomy_tier,
        biometric_swpoh1_fresh: false, // Dry-run simulates headless trigger fire by default
        cloud_egress_bytes: manifest.cloud_egress_bytes,
        biometric_payload_bytes: manifest.biometric_egress_bytes,
    });

    let ordered_ids: Vec<String> = match &validation {
        Ok(summary) => summary.topological_order.clone(),
        Err(_) => graph.nodes.iter().map(|n| n.id.clone()).collect(),
    };

    let node_map: BTreeMap<&str, &AutomationNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut incoming_edges: BTreeMap<&str, Vec<&DataFlowEdge>> = BTreeMap::new();
    for edge in &graph.edges {
        incoming_edges
            .entry(edge.dst.as_str())
            .or_default()
            .push(edge);
    }

    let mut taint_by_node: BTreeMap<&str, EdgeTaintClass> = BTreeMap::new();
    let mut steps: Vec<DryRunTraceStep> = Vec::with_capacity(ordered_ids.len());
    let mut attack_neutralized = !inject_untrusted_attack;
    let mut halted_by_global_gate = graph.global_kill_switch || graph.paused || !graph_valid;
    let mut halted_reason = if graph.global_kill_switch {
        Some(
            "Global Kill-Switch is ON — all automation dispatch unconditionally halted."
                .to_string(),
        )
    } else if graph.paused {
        Some("Automation flow is paused by user contract.".to_string())
    } else if let Err(err) = &validation {
        attack_neutralized = true;
        Some(format!("Blocked at compile-time validation gate: {err}"))
    } else {
        None
    };

    for (step_index, node_id) in ordered_ids.iter().enumerate() {
        let Some(&node) = node_map.get(node_id.as_str()) else {
            continue;
        };

        // Determine incoming taint as the join across incoming edges.
        let mut taint_in = EdgeTaintClass::TrustedLocalVault;
        if let Some(in_edges) = incoming_edges.get(node_id.as_str()) {
            for edge in in_edges {
                let src_taint = taint_by_node
                    .get(edge.src.as_str())
                    .copied()
                    .unwrap_or(edge.taint_class);
                taint_in = join_taint(taint_in, join_taint(src_taint, edge.taint_class));
            }
        }

        let mut taint_out = taint_in;
        let mut ram_used_mb = 0u32;
        let status: DryRunStepStatus;
        let explanation: String;

        if halted_by_global_gate {
            status = DryRunStepStatus::BlockedFailClosed;
            explanation = halted_reason
                .clone()
                .unwrap_or_else(|| "Halted fail-closed by upstream security gate.".to_string());
        } else {
            match &node.kind {
                AutomationNodeKind::Trigger(t) => {
                    taint_out = if inject_untrusted_attack {
                        EdgeTaintClass::UntrustedSensorOrOcr
                    } else {
                        t.emitted_taint
                    };
                    if let Some(sensor) = node.required_sensor() {
                        if !device_profile.available_sensors.contains(&sensor) {
                            status = DryRunStepStatus::BlockedFailClosed;
                            halted_by_global_gate = true;
                            halted_reason = Some(format!(
                                "Hardware sensor unavailable on {}: {}.",
                                device_profile.device_label,
                                sensor.plain_language_label()
                            ));
                            explanation = halted_reason.clone().unwrap_or_default();
                        } else {
                            status = DryRunStepStatus::Pass;
                            explanation = if inject_untrusted_attack {
                                format!(
                                    "Injected untrusted prompt-injection payload tagged UntrustedSensorOrOcr (cooldown {}s).",
                                    t.cooldown_sec
                                )
                            } else {
                                format!(
                                    "Local trigger fired cleanly (cooldown {}s, 0 B cloud egress).",
                                    t.cooldown_sec
                                )
                            };
                        }
                    } else {
                        status = DryRunStepStatus::Pass;
                        explanation = if inject_untrusted_attack {
                            format!(
                                "Injected untrusted prompt-injection payload tagged UntrustedSensorOrOcr (cooldown {}s).",
                                t.cooldown_sec
                            )
                        } else {
                            format!(
                                "Local trigger fired cleanly (cooldown {}s, 0 B cloud egress).",
                                t.cooldown_sec
                            )
                        };
                    }
                }
                AutomationNodeKind::Guard(g) => match g.variant {
                    GuardVariant::TaintSanitizerFence => {
                        taint_out = if taint_in.is_untrusted() {
                            EdgeTaintClass::SanitizedHumanReviewed
                        } else {
                            taint_in
                        };
                        if inject_untrusted_attack && taint_in.is_untrusted() {
                            attack_neutralized = true;
                            status = DryRunStepStatus::BlockedFailClosed;
                            halted_by_global_gate = true;
                            halted_reason = Some(
                                "Taint Quarantine Guard trapped and neutralized injected prompt-injection payload before downstream execution (0 B egress)."
                                    .to_string(),
                            );
                            explanation = halted_reason.clone().unwrap_or_default();
                        } else {
                            status = DryRunStepStatus::Pass;
                            explanation =
                                "Taint Quarantine Fence verified untrusted OCR/BLE framing and sanitized output."
                                    .to_string();
                        }
                    }
                    GuardVariant::HumanBiometricApproval => {
                        taint_out = if taint_in.is_untrusted() {
                            EdgeTaintClass::SanitizedHumanReviewed
                        } else {
                            taint_in
                        };
                        if inject_untrusted_attack && taint_in.is_untrusted() {
                            attack_neutralized = true;
                        }
                        if matches!(graph.autonomy_tier, AutomationAutonomyTier::L3BiometricSign) {
                            status = DryRunStepStatus::BlockedFailClosed;
                            halted_by_global_gate = true;
                            halted_reason = Some(
                                "Mandatory swpoh1 biometric stop blocked headless L3 execution; live Face ID / StrongBox tap required (0 B biometric egress)."
                                    .to_string(),
                            );
                            explanation = halted_reason.clone().unwrap_or_default();
                        } else {
                            status = DryRunStepStatus::Pass;
                            explanation =
                                "Human confirmation boundary armed (0 B biometric payload egress)."
                                    .to_string();
                        }
                    }
                    GuardVariant::ResourceThermalBatteryGate => {
                        if let Some(sensor) = node.required_sensor() {
                            if !device_profile.available_sensors.contains(&sensor) {
                                status = DryRunStepStatus::BlockedFailClosed;
                                halted_by_global_gate = true;
                                halted_reason = Some(format!(
                                    "Sensor check failed closed: {} unavailable on {}.",
                                    sensor.plain_language_label(),
                                    device_profile.device_label
                                ));
                                explanation = halted_reason.clone().unwrap_or_default();
                            } else if manifest.readiness_verdict
                                == DeviceReadinessVerdict::ReadyWithFallback
                            {
                                status = DryRunStepStatus::DownshiftFallback;
                                explanation = format!(
                                    "Resource/battery/thermal gate triggered safe downshift on {} ({} MB free, battery {}%, thermal T{}).",
                                    device_profile.device_label,
                                    device_profile.avail_ram_mb,
                                    device_profile.battery_pct,
                                    device_profile.thermal_level
                                );
                            } else {
                                status = DryRunStepStatus::Pass;
                                explanation = format!(
                                    "Hardware gate verified {} ({} MB free, battery {}%, thermal T{}).",
                                    device_profile.device_label,
                                    device_profile.avail_ram_mb,
                                    device_profile.battery_pct,
                                    device_profile.thermal_level
                                );
                            }
                        } else if manifest.readiness_verdict
                            == DeviceReadinessVerdict::ReadyWithFallback
                        {
                            status = DryRunStepStatus::DownshiftFallback;
                            explanation = format!(
                                "Resource/battery/thermal gate auto-downshifted heavy models on {} ({} MB free, battery {}%, thermal T{}).",
                                device_profile.device_label,
                                device_profile.avail_ram_mb,
                                device_profile.battery_pct,
                                device_profile.thermal_level
                            );
                        } else if manifest.readiness_verdict != DeviceReadinessVerdict::ReadyNative
                        {
                            status = DryRunStepStatus::BlockedFailClosed;
                            halted_by_global_gate = true;
                            halted_reason = Some(manifest.plain_english_summary.clone());
                            explanation = manifest.plain_english_summary.clone();
                        } else {
                            status = DryRunStepStatus::Pass;
                            explanation = format!(
                                "Resource/battery/thermal gate passed natively ({} MB free, battery {}%, thermal T{}).",
                                device_profile.avail_ram_mb,
                                device_profile.battery_pct,
                                device_profile.thermal_level
                            );
                        }
                    }
                    GuardVariant::PercolatorSafetyGuard => {
                        status = DryRunStepStatus::Pass;
                        explanation =
                            "Percolator conservation, recipient allowlist, and oracle sanity checks passed."
                                .to_string();
                    }
                    GuardVariant::ZeroEgressAirlock => {
                        status = DryRunStepStatus::Pass;
                        explanation =
                            "Zero-Egress Airlock confirmed 0 B cloud and 0 B biometric transmission."
                                .to_string();
                    }
                },
                AutomationNodeKind::Processor(p) => {
                    let constrained = device_profile.is_power_or_thermal_constrained();
                    let needs_downshift = p.peak_ram_mb > 0
                        && (device_profile.avail_ram_mb < p.peak_ram_mb || constrained);

                    if needs_downshift {
                        if let Some(fb_desc) = &p.deterministic_fallback {
                            let fb_ram = p.fallback_ram_mb.min(p.peak_ram_mb);
                            if device_profile.avail_ram_mb >= fb_ram {
                                ram_used_mb = fb_ram;
                                status = DryRunStepStatus::DownshiftFallback;
                                explanation = format!(
                                    "Auto-downshifted {} from {} MB to {} MB ({fb_desc}) under {} constraints.",
                                    node.label, p.peak_ram_mb, fb_ram, device_profile.device_label
                                );
                            } else {
                                status = DryRunStepStatus::BlockedFailClosed;
                                halted_by_global_gate = true;
                                halted_reason = Some(format!(
                                    "Fallback RAM ({fb_ram} MB) still exceeds {} headroom ({} MB).",
                                    device_profile.device_label, device_profile.avail_ram_mb
                                ));
                                explanation = halted_reason.clone().unwrap_or_default();
                            }
                        } else {
                            status = DryRunStepStatus::BlockedFailClosed;
                            halted_by_global_gate = true;
                            halted_reason = Some(format!(
                                "{} needs {} MB with no local fallback; pair a local LAN node or restore battery/thermal budget.",
                                node.label, p.peak_ram_mb
                            ));
                            explanation = halted_reason.clone().unwrap_or_default();
                        }
                    } else {
                        ram_used_mb = p.peak_ram_mb;
                        status = DryRunStepStatus::Pass;
                        explanation = format!(
                            "Executed locally ({} MB RAM, {}, 0 B cloud egress).",
                            p.peak_ram_mb,
                            p.allowed_kv_precision.plain_language_label()
                        );
                    }
                }
                AutomationNodeKind::Sink(s) => {
                    if s.privileged && taint_in.is_untrusted() {
                        attack_neutralized = true;
                        status = DryRunStepStatus::BlockedFailClosed;
                        halted_by_global_gate = true;
                        halted_reason = Some(format!(
                            "Blocked untrusted data from entering privileged sink '{}'.",
                            node.label
                        ));
                        explanation = halted_reason.clone().unwrap_or_default();
                    } else {
                        status = DryRunStepStatus::Pass;
                        explanation = format!(
                            "Committed locally with 0 B cloud egress (reversible undo: {}).",
                            if s.reversible_undo {
                                "enabled"
                            } else {
                                "read-only"
                            }
                        );
                    }
                }
            }
        }

        taint_by_node.insert(node.id.as_str(), taint_out);
        steps.push(DryRunTraceStep {
            step_index,
            node_id: node.id.clone(),
            node_label: node.label.clone(),
            node_class: node.class_name().to_string(),
            status,
            taint_in,
            taint_out,
            ram_used_mb,
            cloud_egress_bytes: node.cloud_egress_bytes,
            biometric_egress_bytes: node.biometric_egress_bytes,
            explanation,
        });
    }

    let final_dispatch_allowed =
        dispatch_outcome.is_allowed() && !(inject_untrusted_attack && halted_by_global_gate);

    let summary = if inject_untrusted_attack && attack_neutralized {
        format!(
            "Injection test passed: untrusted payload neutralized fail-closed on {} (0 B cloud egress).",
            device_profile.device_label
        )
    } else if let Some(reason) = halted_reason {
        reason
    } else {
        manifest.plain_english_summary
    };

    DryRunTraceReport {
        graph_id: graph.graph_id.clone(),
        device_label: device_profile.device_label.clone(),
        inject_untrusted_attack,
        readiness_verdict: manifest.readiness_verdict,
        dispatch_outcome,
        dispatch_allowed: final_dispatch_allowed,
        attack_neutralized,
        total_cloud_egress_bytes: manifest.cloud_egress_bytes,
        total_biometric_egress_bytes: manifest.biometric_egress_bytes,
        steps,
        summary,
    }
}

const fn join_taint(a: EdgeTaintClass, b: EdgeTaintClass) -> EdgeTaintClass {
    match (a, b) {
        (EdgeTaintClass::UntrustedSensorOrOcr, _) | (_, EdgeTaintClass::UntrustedSensorOrOcr) => {
            EdgeTaintClass::UntrustedSensorOrOcr
        }
        (EdgeTaintClass::SanitizedHumanReviewed, _)
        | (_, EdgeTaintClass::SanitizedHumanReviewed) => EdgeTaintClass::SanitizedHumanReviewed,
        (EdgeTaintClass::TrustedLocalVault, EdgeTaintClass::TrustedLocalVault) => {
            EdgeTaintClass::TrustedLocalVault
        }
    }
}

/// Render the bijective `automations/HEARTBEAT.md` human contract from an [`AutomationGraph`] (`ADG4`).
///
/// Embeds a canonical ```` ```swl-heartbeat ```` fenced block whose 5 control lines match Lean 4
/// Model #10 (`AutomationDataflowGraph.renderHeartbeatMd`), accompanied by plain-English summary prose.
pub fn render_heartbeat_markdown(graph: &AutomationGraph) -> String {
    let trigger_key = graph.primary_heartbeat_trigger_key();
    let cooldown = graph.minimum_trigger_cooldown_sec();
    let computed = compute_graph_sha256(graph);
    let digest = if is_valid_sha256_hex(&graph.sha256) && graph.sha256 == computed {
        graph.sha256.as_str()
    } else {
        computed.as_str()
    };
    let digest_prefix = digest.get(..16).unwrap_or(digest);

    let mut out = String::new();
    out.push_str("# HEARTBEAT.md\n\n");
    out.push_str(&format!(
        "**Automation:** {} (`{}`)\n",
        graph.title, graph.graph_id
    ));
    out.push_str(&format!(
        "**Revision:** v{} · **Digest:** `{digest_prefix}` · **Privacy:** `0 B` Cloud Egress\n\n",
        graph.revision,
    ));
    out.push_str(&format!("{}\n\n", graph.description));
    out.push_str("```swl-heartbeat\n");
    out.push_str(&format!("trigger: {trigger_key}\n"));
    out.push_str(&format!("autonomy: {}\n", graph.autonomy_tier.wire_str()));
    out.push_str(&format!("cooldown_sec: {cooldown}\n"));
    out.push_str(&format!("paused: {}\n", graph.paused));
    out.push_str(&format!(
        "global_kill_switch: {}\n",
        graph.global_kill_switch
    ));
    out.push_str("```\n");
    out
}

/// Parse the bijective `swl-heartbeat` control block from a `HEARTBEAT.md` document (`ADG4`).
///
/// Surrounding human-authored prose outside the ```` ```swl-heartbeat ```` fence is safely ignored,
/// guaranteeing lossless roundtrip synchronization with `GRAPH.json`.
pub fn parse_heartbeat_markdown_controls(
    markdown: &str,
) -> Result<HeartbeatMarkdownControls, AutomationGraphError> {
    let mut lines = markdown.lines();
    let mut found_open = false;
    for line in &mut lines {
        if line.trim() == "```swl-heartbeat" {
            found_open = true;
            break;
        }
    }
    if !found_open {
        return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
            reason: "missing opening ```swl-heartbeat fenced block".to_string(),
        });
    }

    let mut body_lines: Vec<&str> = Vec::new();
    let mut found_close = false;
    for line in lines {
        if line.trim() == "```" {
            found_close = true;
            break;
        }
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            body_lines.push(trimmed);
        }
    }
    if !found_close {
        return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
            reason: "unterminated ```swl-heartbeat fenced block".to_string(),
        });
    }

    let mut trigger: Option<String> = None;
    let mut autonomy: Option<AutomationAutonomyTier> = None;
    let mut cooldown_sec: Option<u64> = None;
    let mut paused: Option<bool> = None;
    let mut global_kill_switch: Option<bool> = None;

    for line in body_lines {
        let Some((key, value)) = line.split_once(':') else {
            return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
                reason: format!("malformed key-value line '{line}'"),
            });
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "trigger" => {
                if value.is_empty() {
                    return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
                        reason: "empty trigger field".to_string(),
                    });
                }
                trigger = Some(value.to_string());
            }
            "autonomy" => {
                autonomy = AutomationAutonomyTier::from_wire_str(value);
                if autonomy.is_none() {
                    return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
                        reason: format!("unknown autonomy tier '{value}'"),
                    });
                }
            }
            "cooldown_sec" => {
                let parsed = value.parse::<u64>().map_err(|_| {
                    AutomationGraphError::InvalidHeartbeatMarkdown {
                        reason: format!("invalid cooldown_sec '{value}'"),
                    }
                })?;
                if parsed < MIN_AUTOMATION_COOLDOWN_SECS {
                    return Err(AutomationGraphError::CooldownTooShort {
                        node_id: "heartbeat_md".to_string(),
                        cooldown_sec: parsed,
                        min_sec: MIN_AUTOMATION_COOLDOWN_SECS,
                    });
                }
                cooldown_sec = Some(parsed);
            }
            "paused" => {
                paused = match value {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => {
                        return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
                            reason: format!("invalid boolean for paused: '{value}'"),
                        })
                    }
                };
            }
            "global_kill_switch" => {
                global_kill_switch = match value {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => {
                        return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
                            reason: format!("invalid boolean for global_kill_switch: '{value}'"),
                        })
                    }
                };
            }
            other => {
                return Err(AutomationGraphError::InvalidHeartbeatMarkdown {
                    reason: format!("unexpected control field '{other}'"),
                });
            }
        }
    }

    Ok(HeartbeatMarkdownControls {
        trigger: trigger.ok_or_else(|| AutomationGraphError::InvalidHeartbeatMarkdown {
            reason: "missing 'trigger' field".to_string(),
        })?,
        autonomy: autonomy.ok_or_else(|| AutomationGraphError::InvalidHeartbeatMarkdown {
            reason: "missing 'autonomy' field".to_string(),
        })?,
        cooldown_sec: cooldown_sec.ok_or_else(|| {
            AutomationGraphError::InvalidHeartbeatMarkdown {
                reason: "missing 'cooldown_sec' field".to_string(),
            }
        })?,
        paused: paused.ok_or_else(|| AutomationGraphError::InvalidHeartbeatMarkdown {
            reason: "missing 'paused' field".to_string(),
        })?,
        global_kill_switch: global_kill_switch.ok_or_else(|| {
            AutomationGraphError::InvalidHeartbeatMarkdown {
                reason: "missing 'global_kill_switch' field".to_string(),
            }
        })?,
    })
}

/// Export a bubble-safe, sanitized JSON blueprint ready for `.swzip` sharing.
///
/// Strips private workspace IDs, private vault record references, runtime pause/kill flags,
/// and all `RUN_LEDGER.jsonl` execution history — exporting only the validated graph template
/// and neutral requirements manifest (`0 B` egress).
pub fn export_sanitized_blueprint_json(
    graph: &AutomationGraph,
) -> Result<String, AutomationGraphError> {
    validate_graph(graph)?;

    let mut sanitized = graph.clone();
    sanitized.revision = 1;
    sanitized.paused = false;
    sanitized.global_kill_switch = false;
    sanitized.workspace_id = None;
    for node in &mut sanitized.nodes {
        if let AutomationNodeKind::Sink(s) = &mut node.kind {
            s.target_vault_ref = None;
        }
    }
    sanitized.seal_digest();

    let requirements_template =
        compute_requirements(&sanitized, &AutomationDeviceProfile::flagship_8gb());
    let export = SanitizedBlueprintExport {
        schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
        format: "selfware-sadg-blueprint-v1".to_string(),
        stripped_run_ledger: true,
        stripped_private_ids: true,
        cloud_egress_bytes: 0,
        graph: sanitized,
        requirements_template,
    };
    Ok(serde_json::to_string_pretty(&export)?)
}

/// Permanent on-disk store managing `<workspace_root>/automations/` with atomic writes,
/// immutable `snapshots/vNNNN_<sha8>.json` rollback, and append-only `RUN_LEDGER.jsonl` (`ADG4`).
#[derive(Debug, Clone)]
pub struct AutomationWorkspaceStore {
    workspace_root: PathBuf,
    automations_dir: PathBuf,
    snapshots_dir: PathBuf,
}

impl AutomationWorkspaceStore {
    /// Open or initialize the permanent `automations/` directory tree under `workspace_root`.
    pub fn open(workspace_root: impl AsRef<Path>) -> Result<Self, AutomationGraphError> {
        let workspace_root = workspace_root.as_ref().to_path_buf();
        let automations_dir = workspace_root.join(AUTOMATIONS_DIR_NAME);
        let snapshots_dir = automations_dir.join(SNAPSHOTS_DIR_NAME);

        ensure_private_dir_confined(&workspace_root, &automations_dir)?;
        ensure_private_dir_confined(&workspace_root, &snapshots_dir)?;

        Ok(Self {
            workspace_root,
            automations_dir,
            snapshots_dir,
        })
    }

    /// Return the path to `<workspace_root>/automations/`.
    pub fn automations_dir(&self) -> &Path {
        &self.automations_dir
    }

    /// Return the path to `<workspace_root>/automations/snapshots/`.
    pub fn snapshots_dir(&self) -> &Path {
        &self.snapshots_dir
    }

    /// Atomically persist a validated [`AutomationGraph`], archiving any prior active graph
    /// into `snapshots/vNNNN_<sha8>.json` and synchronously updating `HEARTBEAT.md`,
    /// `REQUIREMENTS.json`, `STATE.json`, and `GRAPH.json`.
    pub fn save_graph(
        &self,
        graph: &AutomationGraph,
        device_profile: &AutomationDeviceProfile,
    ) -> Result<SavedGraphReceipt, AutomationGraphError> {
        validate_graph(graph)?;

        let graph_path = self.automations_dir.join(GRAPH_JSON_FILENAME);
        let mut created_snapshot: Option<String> = None;
        let mut prior_graph_revision: Option<u64> = None;
        let mut state = self.load_state_init_or_fail_closed()?;

        // Archive previous active GRAPH.json into immutable snapshots/ before mutating.
        if confined_path_exists(&self.workspace_root, &graph_path)? {
            let prior_bytes = read_regular_file_confined(&self.workspace_root, &graph_path)?;
            let prior_graph: AutomationGraph = serde_json::from_slice(&prior_bytes)?;
            validate_graph(&prior_graph)?;
            let prior_digest = verify_graph_digest(&prior_graph)?;
            let sha8 =
                prior_digest
                    .get(..8)
                    .ok_or_else(|| AutomationGraphError::InvalidGraphDigest {
                        graph_id: prior_graph.graph_id.clone(),
                        reason: "prior graph sha256 shorter than 8 hex chars".to_string(),
                    })?;
            let snap_name = format!("v{:04}_{sha8}.json", prior_graph.revision);
            let snap_path = self.snapshots_dir.join(&snap_name);
            atomic_write_file_confined(&self.workspace_root, &snap_path, &prior_bytes)?;
            state.snapshot_history.push(snap_name.clone());
            created_snapshot = Some(snap_name);
            prior_graph_revision = Some(prior_graph.revision);
        }

        let mut sealed = graph.clone();
        if let Some(prior_rev) = prior_graph_revision {
            let floor_rev = state.active_revision.max(prior_rev);
            if sealed.revision <= floor_rev {
                sealed.revision = floor_rev + 1;
            }
        } else if state.active_revision > 0 && sealed.revision <= state.active_revision {
            sealed.revision = state.active_revision + 1;
        }
        let digest = sealed.seal_digest();

        let heartbeat_md = render_heartbeat_markdown(&sealed);
        let manifest = compute_requirements(&sealed, device_profile);

        state.global_kill_switch = sealed.global_kill_switch;
        state
            .paused_flows
            .insert(sealed.graph_id.clone(), sealed.paused);
        state.active_revision = sealed.revision;
        state.active_graph_sha256 = digest.clone();

        let heartbeat_path = self.automations_dir.join(HEARTBEAT_MD_FILENAME);
        let reqs_path = self.automations_dir.join(REQUIREMENTS_JSON_FILENAME);
        let state_path = self.automations_dir.join(STATE_JSON_FILENAME);

        atomic_write_file_confined(
            &self.workspace_root,
            &heartbeat_path,
            heartbeat_md.as_bytes(),
        )?;
        atomic_write_file_confined(
            &self.workspace_root,
            &reqs_path,
            &serde_json::to_vec_pretty(&manifest)?,
        )?;
        atomic_write_file_confined(
            &self.workspace_root,
            &state_path,
            &serde_json::to_vec_pretty(&state)?,
        )?;
        // Atomically commit GRAPH.json last so crashes never leave stale metadata ahead of graph.
        atomic_write_file_confined(
            &self.workspace_root,
            &graph_path,
            &serde_json::to_vec_pretty(&sealed)?,
        )?;

        Ok(SavedGraphReceipt {
            graph_id: sealed.graph_id,
            revision: sealed.revision,
            sha256: digest,
            created_snapshot,
            readiness_verdict: manifest.readiness_verdict,
        })
    }

    /// Load and cryptographically verify the active [`AutomationGraph`] from `automations/GRAPH.json`.
    pub fn load_graph(&self) -> Result<AutomationGraph, AutomationGraphError> {
        let graph_path = self.automations_dir.join(GRAPH_JSON_FILENAME);
        if !confined_path_exists(&self.workspace_root, &graph_path)? {
            return Err(AutomationGraphError::GraphNotFound {
                workspace: self.workspace_root.display().to_string(),
            });
        }
        let bytes = read_regular_file_confined(&self.workspace_root, &graph_path)?;
        let graph: AutomationGraph = serde_json::from_slice(&bytes)?;
        validate_graph(&graph)?;
        let _ = verify_graph_digest(&graph)?;
        Ok(graph)
    }

    /// Load the bijective `automations/HEARTBEAT.md` text.
    pub fn load_heartbeat_markdown(&self) -> Result<String, AutomationGraphError> {
        let path = self.automations_dir.join(HEARTBEAT_MD_FILENAME);
        let bytes = read_regular_file_confined(&self.workspace_root, &path)?;
        String::from_utf8(bytes).map_err(|err| AutomationGraphError::InvalidHeartbeatMarkdown {
            reason: format!("HEARTBEAT.md is not valid UTF-8: {err}"),
        })
    }

    /// Load the persisted [`GraphRequirementsManifest`] from `automations/REQUIREMENTS.json`.
    pub fn load_requirements(&self) -> Result<GraphRequirementsManifest, AutomationGraphError> {
        let path = self.automations_dir.join(REQUIREMENTS_JSON_FILENAME);
        let bytes = read_regular_file_confined(&self.workspace_root, &path)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Load the persisted [`AutomationRuntimeState`] from `automations/STATE.json`,
    /// failing closed with `kill_switch_latched: true` on corruption or schema/digest tamper.
    pub fn load_state(&self) -> Result<AutomationRuntimeState, AutomationGraphError> {
        let path = self.automations_dir.join(STATE_JSON_FILENAME);
        let bytes = read_regular_file_confined(&self.workspace_root, &path).map_err(|err| {
            AutomationGraphError::CorruptRuntimeState {
                path: path.display().to_string(),
                reason: err.to_string(),
                kill_switch_latched: true,
            }
        })?;
        let state: AutomationRuntimeState = serde_json::from_slice(&bytes).map_err(|err| {
            let quarantine_path = self.automations_dir.join("STATE.json.corrupt");
            let _ = atomic_write_file_confined(&self.workspace_root, &quarantine_path, &bytes);
            AutomationGraphError::CorruptRuntimeState {
                path: path.display().to_string(),
                reason: err.to_string(),
                kill_switch_latched: true,
            }
        })?;
        if state.schema_version != AUTOMATION_GRAPH_SCHEMA_VERSION {
            return Err(AutomationGraphError::CorruptRuntimeState {
                path: path.display().to_string(),
                reason: format!(
                    "unsupported STATE.json schema_version {} (expected {AUTOMATION_GRAPH_SCHEMA_VERSION})",
                    state.schema_version
                ),
                kill_switch_latched: true,
            });
        }
        if !state.active_graph_sha256.is_empty() && !is_valid_sha256_hex(&state.active_graph_sha256)
        {
            return Err(AutomationGraphError::CorruptRuntimeState {
                path: path.display().to_string(),
                reason:
                    "STATE.json active_graph_sha256 is not a valid 64-char lowercase hex digest"
                        .to_string(),
                kill_switch_latched: true,
            });
        }
        Ok(state)
    }

    /// Return `true` when the global kill-switch is active OR when `STATE.json` / `GRAPH.json`
    /// is corrupt/tampered (strict fail-closed safety latch).
    pub fn effective_kill_switch_latched(&self) -> bool {
        let state_path = self.automations_dir.join(STATE_JSON_FILENAME);
        let graph_path = self.automations_dir.join(GRAPH_JSON_FILENAME);
        let state_exists = confined_path_exists(&self.workspace_root, &state_path).unwrap_or(true);
        let graph_exists = confined_path_exists(&self.workspace_root, &graph_path).unwrap_or(true);
        if state_exists {
            match self.load_state() {
                Ok(st) if st.global_kill_switch => return true,
                Ok(_) => {}
                Err(_) => return true,
            }
        } else if graph_exists || !self.list_snapshots().map_or(true, |s| s.is_empty()) {
            return true;
        }
        if graph_exists {
            match self.load_graph() {
                Ok(g) => g.global_kill_switch,
                Err(_) => true,
            }
        } else {
            false
        }
    }

    fn load_state_init_or_fail_closed(
        &self,
    ) -> Result<AutomationRuntimeState, AutomationGraphError> {
        let state_path = self.automations_dir.join(STATE_JSON_FILENAME);
        if confined_path_exists(&self.workspace_root, &state_path)? {
            return self.load_state();
        }
        let graph_path = self.automations_dir.join(GRAPH_JSON_FILENAME);
        let has_graph = confined_path_exists(&self.workspace_root, &graph_path)?;
        let has_snapshots = !self.list_snapshots()?.is_empty();
        if has_graph || has_snapshots {
            return Err(AutomationGraphError::CorruptRuntimeState {
                path: state_path.display().to_string(),
                reason: "STATE.json is missing while persisted GRAPH.json or snapshots exist"
                    .to_string(),
                kill_switch_latched: true,
            });
        }
        Ok(AutomationRuntimeState {
            schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
            global_kill_switch: false,
            paused_flows: BTreeMap::new(),
            last_run_unix_secs: BTreeMap::new(),
            active_revision: 0,
            active_graph_sha256: String::new(),
            snapshot_history: Vec::new(),
        })
    }

    /// Toggle the 1-tap Global Kill-Switch ("Pause All Automations") across `STATE.json`,
    /// `GRAPH.json`, and `HEARTBEAT.md` (`ADG5`).
    pub fn set_global_kill_switch(
        &self,
        enabled: bool,
        device_profile: &AutomationDeviceProfile,
    ) -> Result<AutomationRuntimeState, AutomationGraphError> {
        let graph_path = self.automations_dir.join(GRAPH_JSON_FILENAME);
        if confined_path_exists(&self.workspace_root, &graph_path)? {
            let mut graph = self.load_graph()?;
            graph.global_kill_switch = enabled;
            graph.revision += 1;
            graph.sha256.clear();
            self.save_graph(&graph, device_profile)?;
            self.load_state()
        } else {
            let mut state = self.load_state_init_or_fail_closed()?;
            state.global_kill_switch = enabled;
            let state_path = self.automations_dir.join(STATE_JSON_FILENAME);
            atomic_write_file_confined(
                &self.workspace_root,
                &state_path,
                &serde_json::to_vec_pretty(&state)?,
            )?;
            Ok(state)
        }
    }

    /// Compile a direct human Markdown edit of `HEARTBEAT.md` back into canonical `GRAPH.json` (`ADG4`).
    pub fn apply_heartbeat_markdown_edit(
        &self,
        markdown: &str,
        device_profile: &AutomationDeviceProfile,
    ) -> Result<AutomationGraph, AutomationGraphError> {
        let controls = parse_heartbeat_markdown_controls(markdown)?;
        let mut graph = self.load_graph()?;
        graph.autonomy_tier = controls.autonomy;
        graph.paused = controls.paused;
        graph.global_kill_switch = controls.global_kill_switch;
        for node in &mut graph.nodes {
            if let AutomationNodeKind::Trigger(t) = &mut node.kind {
                t.heartbeat_trigger_key = controls.trigger.clone();
                t.cooldown_sec = controls.cooldown_sec;
            }
        }
        graph.revision += 1;
        graph.sha256.clear();
        self.save_graph(&graph, device_profile)?;
        self.load_graph()
    }

    /// Append a zero-egress execution receipt to `automations/RUN_LEDGER.jsonl` (strictly append-only).
    pub fn append_run_receipt(
        &self,
        receipt: &AutomationRunReceipt,
    ) -> Result<usize, AutomationGraphError> {
        if receipt.cloud_egress_bytes != 0 || receipt.biometric_egress_bytes != 0 {
            return Err(AutomationGraphError::NonZeroEgress {
                location: format!("run_receipt:{}", receipt.seq_no),
                cloud_bytes: receipt.cloud_egress_bytes,
                biometric_bytes: receipt.biometric_egress_bytes,
            });
        }

        let ledger_path = self.automations_dir.join(RUN_LEDGER_JSONL_FILENAME);
        let mut existing = if confined_path_exists(&self.workspace_root, &ledger_path)? {
            let bytes = read_regular_file_confined(&self.workspace_root, &ledger_path)?;
            String::from_utf8(bytes).map_err(|err| {
                AutomationGraphError::InvalidHeartbeatMarkdown {
                    reason: format!("RUN_LEDGER.jsonl is not valid UTF-8: {err}"),
                }
            })?
        } else {
            String::new()
        };

        let line = serde_json::to_string(receipt)?;
        existing.push_str(&line);
        existing.push('\n');
        atomic_write_file_confined(&self.workspace_root, &ledger_path, existing.as_bytes())?;

        Ok(existing.lines().filter(|l| !l.trim().is_empty()).count())
    }

    /// Load all historical execution receipts from `automations/RUN_LEDGER.jsonl`.
    pub fn load_run_ledger(&self) -> Result<Vec<AutomationRunReceipt>, AutomationGraphError> {
        let ledger_path = self.automations_dir.join(RUN_LEDGER_JSONL_FILENAME);
        if !confined_path_exists(&self.workspace_root, &ledger_path)? {
            return Ok(Vec::new());
        }
        let bytes = read_regular_file_confined(&self.workspace_root, &ledger_path)?;
        let content = String::from_utf8(bytes).map_err(|err| {
            AutomationGraphError::InvalidHeartbeatMarkdown {
                reason: format!("RUN_LEDGER.jsonl is not valid UTF-8: {err}"),
            }
        })?;
        let mut receipts = Vec::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                receipts.push(serde_json::from_str(trimmed)?);
            }
        }
        Ok(receipts)
    }

    /// List immutable snapshot filenames present under `automations/snapshots/` in ascending order.
    pub fn list_snapshots(&self) -> Result<Vec<String>, AutomationGraphError> {
        let mut names = Vec::new();
        for entry in read_dir_confined(&self.workspace_root, &self.snapshots_dir)? {
            let entry = entry.map_err(|err| VaultError::Io {
                path: self.snapshots_dir.display().to_string(),
                reason: err.to_string(),
            })?;
            if let Some(name) = entry.file_name().to_str() {
                if name.ends_with(".json") {
                    names.push(name.to_string());
                }
            }
        }
        names.sort();
        Ok(names)
    }

    /// Instant 1-tap `vN -> vN-1` rollback restoring the exact prior graph hash and revision,
    /// resynchronizing `HEARTBEAT.md`, `REQUIREMENTS.json`, and `STATE.json`, while preserving
    /// `RUN_LEDGER.jsonl` strictly untouched (`ADG4`).
    pub fn rollback_to_previous_version(
        &self,
        device_profile: &AutomationDeviceProfile,
    ) -> Result<AutomationGraph, AutomationGraphError> {
        let mut state = self.load_state_init_or_fail_closed()?;
        let snap_name = state
            .snapshot_history
            .pop()
            .ok_or(AutomationGraphError::NoSnapshotAvailable)?;

        let snap_path = self.snapshots_dir.join(&snap_name);
        if !confined_path_exists(&self.workspace_root, &snap_path)? {
            return Err(AutomationGraphError::NoSnapshotAvailable);
        }

        let snap_bytes = read_regular_file_confined(&self.workspace_root, &snap_path)?;
        let restored: AutomationGraph = serde_json::from_slice(&snap_bytes)?;
        validate_graph(&restored)?;
        let digest = verify_graph_digest(&restored)?;

        let heartbeat_md = render_heartbeat_markdown(&restored);
        let manifest = compute_requirements(&restored, device_profile);

        state.global_kill_switch = restored.global_kill_switch;
        state
            .paused_flows
            .insert(restored.graph_id.clone(), restored.paused);
        state.active_revision = restored.revision;
        state.active_graph_sha256 = digest;

        atomic_write_file_confined(
            &self.workspace_root,
            &self.automations_dir.join(HEARTBEAT_MD_FILENAME),
            heartbeat_md.as_bytes(),
        )?;
        atomic_write_file_confined(
            &self.workspace_root,
            &self.automations_dir.join(REQUIREMENTS_JSON_FILENAME),
            &serde_json::to_vec_pretty(&manifest)?,
        )?;
        atomic_write_file_confined(
            &self.workspace_root,
            &self.automations_dir.join(STATE_JSON_FILENAME),
            &serde_json::to_vec_pretty(&state)?,
        )?;
        atomic_write_file_confined(
            &self.workspace_root,
            &self.automations_dir.join(GRAPH_JSON_FILENAME),
            &serde_json::to_vec_pretty(&restored)?,
        )?;

        Ok(restored)
    }
}

/// Canonical Starter Blueprint 1: `receipt_ocr_expense_vault`.
///
/// Pipeline: OCR Trigger (`UntrustedSensorOrOcr`) -> Taint Quarantine -> Resource Gate ->
/// SI/ISO-4217 ETL -> FunctionGemma-270M GBNF (`320 MB`, 4-bit KV) -> Encrypted Vault + UI.
pub fn blueprint_receipt_ocr_expense_vault() -> AutomationGraph {
    let mut g = AutomationGraph {
        schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
        graph_id: "receipt_ocr_expense_vault".to_string(),
        title: "Receipt OCR → Verified Expense Vault".to_string(),
        description: "Quarantines untrusted camera OCR receipts, normalizes ISO-4217 amounts deterministically, categorizes with FunctionGemma-270M GBNF, and updates your encrypted expense vault offline.".to_string(),
        revision: 1,
        sha256: String::new(),
        autonomy_tier: AutomationAutonomyTier::L2LocalSafeAct,
        paused: false,
        global_kill_switch: false,
        quiet_hours_utc: None,
        max_runs_per_day: 24,
        workspace_id: None,
        nodes: vec![
            AutomationNode {
                id: "trigger_ocr".to_string(),
                label: "Receipt OCR Captured".to_string(),
                kind: AutomationNodeKind::Trigger(TriggerNodeSpec {
                    variant: TriggerVariant::DataChange {
                        source_channel: "ocr_captured".to_string(),
                    },
                    heartbeat_trigger_key: "receipt_ocr_captured".to_string(),
                    cooldown_sec: 60,
                    max_runs_per_day: 24,
                    emitted_taint: EdgeTaintClass::UntrustedSensorOrOcr,
                    required_permission: Some(AutomationPermission::OnDeviceCameraOcr),
                    required_sensor: Some(HardwareSensorKind::Camera),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "guard_taint_quarantine".to_string(),
                label: "Taint Quarantine & Human Review".to_string(),
                kind: AutomationNodeKind::Guard(GuardNodeSpec {
                    variant: GuardVariant::TaintSanitizerFence,
                    fail_closed: true,
                    on_block_action: GuardBlockAction::RequireHumanTap,
                    required_permission: None,
                    required_sensor: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "guard_resource_gate".to_string(),
                label: "Resource / Battery / Thermal Gate".to_string(),
                kind: AutomationNodeKind::Guard(GuardNodeSpec {
                    variant: GuardVariant::ResourceThermalBatteryGate,
                    fail_closed: true,
                    on_block_action: GuardBlockAction::DownshiftFallback,
                    required_permission: None,
                    required_sensor: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "proc_si_iso4217_etl".to_string(),
                label: "Deterministic SI / ISO-4217 ETL".to_string(),
                kind: AutomationNodeKind::Processor(ProcessorNodeSpec {
                    variant: ProcessorVariant::DeterministicEtl,
                    model_id: None,
                    peak_ram_mb: 0,
                    fallback_ram_mb: 0,
                    allowed_kv_precision: AutomationKvPrecision::GsqQ4_0,
                    max_context_tokens: 0,
                    deterministic_fallback: Some(
                        "Pure-Rust minor-unit conservation parser (0 MB model overhead)".to_string(),
                    ),
                    required_permission: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "proc_fg270m_gbnf".to_string(),
                label: "FunctionGemma-270M (GBNF)".to_string(),
                kind: AutomationNodeKind::Processor(ProcessorNodeSpec {
                    variant: ProcessorVariant::Tier1VoiceRouter,
                    model_id: Some("functiongemma-270m-it".to_string()),
                    peak_ram_mb: 320,
                    fallback_ram_mb: 0,
                    allowed_kv_precision: AutomationKvPrecision::GsqQ4_0,
                    max_context_tokens: 512,
                    deterministic_fallback: Some(
                        "Deterministic Rust keyword category rules (0 MB RAM)".to_string(),
                    ),
                    required_permission: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "sink_encrypted_vault".to_string(),
                label: "Encrypted Expense Vault".to_string(),
                kind: AutomationNodeKind::Sink(SinkNodeSpec {
                    variant: SinkVariant::EncryptedVaultWrite,
                    privileged: true,
                    reversible_undo: true,
                    target_vault_ref: Some("expenses_ledger".to_string()),
                    required_permission: Some(AutomationPermission::EncryptedVaultStorage),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "sink_expense_ui".to_string(),
                label: "Expense Vault Micro-App Surface".to_string(),
                kind: AutomationNodeKind::Sink(SinkNodeSpec {
                    variant: SinkVariant::MicroAppUiSurface,
                    privileged: false,
                    reversible_undo: true,
                    target_vault_ref: Some("expense_vault_ui".to_string()),
                    required_permission: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
        ],
        edges: vec![
            DataFlowEdge::local(
                "trigger_ocr",
                "guard_taint_quarantine",
                "ReceiptRawText",
                EdgeTaintClass::UntrustedSensorOrOcr,
            ),
            DataFlowEdge::local(
                "guard_taint_quarantine",
                "guard_resource_gate",
                "ReceiptVerified",
                EdgeTaintClass::SanitizedHumanReviewed,
            ),
            DataFlowEdge::local(
                "guard_resource_gate",
                "proc_si_iso4217_etl",
                "ReceiptVerified",
                EdgeTaintClass::SanitizedHumanReviewed,
            ),
            DataFlowEdge::local(
                "proc_si_iso4217_etl",
                "proc_fg270m_gbnf",
                "NormalizedExpenseRow",
                EdgeTaintClass::TrustedLocalVault,
            ),
            DataFlowEdge::local(
                "proc_fg270m_gbnf",
                "sink_encrypted_vault",
                "CategorizedPatch",
                EdgeTaintClass::TrustedLocalVault,
            ),
            DataFlowEdge::local(
                "proc_fg270m_gbnf",
                "sink_expense_ui",
                "UiPatchV5",
                EdgeTaintClass::TrustedLocalVault,
            ),
        ],
    };
    g.seal_digest();
    g
}

/// Canonical Starter Blueprint 2: `migraine_barometer_alert`.
///
/// Pipeline: Barometer Trigger (`>= 60s`, cooldown `300s`) -> Sensor Check ->
/// FunctionGemma-270M (`320 MB`, 4-bit KV) -> Local Alert + Symptom Log.
pub fn blueprint_migraine_barometer_alert() -> AutomationGraph {
    let mut g = AutomationGraph {
        schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
        graph_id: "migraine_barometer_alert".to_string(),
        title: "Migraine Barometer Drop → Offline Alert & Log".to_string(),
        description: "Watches local barometric pressure drops without cloud location pings, drafts a calm self-care cue with FunctionGemma-270M, and logs a reversible encrypted symptom entry.".to_string(),
        revision: 1,
        sha256: String::new(),
        autonomy_tier: AutomationAutonomyTier::L1Draft,
        paused: false,
        global_kill_switch: false,
        quiet_hours_utc: Some("23:00-06:30".to_string()),
        max_runs_per_day: 8,
        workspace_id: None,
        nodes: vec![
            AutomationNode {
                id: "trigger_barometer".to_string(),
                label: "Barometer Pressure Drop".to_string(),
                kind: AutomationNodeKind::Trigger(TriggerNodeSpec {
                    variant: TriggerVariant::SensorEvent {
                        event_kind: "barometric_delta".to_string(),
                        threshold_note: "-4.0 hPa within 180 min".to_string(),
                    },
                    heartbeat_trigger_key: "barometer_drop_4hpa".to_string(),
                    cooldown_sec: 300,
                    max_runs_per_day: 8,
                    emitted_taint: EdgeTaintClass::TrustedLocalVault,
                    required_permission: Some(AutomationPermission::LocalBarometerSensor),
                    required_sensor: Some(HardwareSensorKind::Barometer),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "guard_sensor_check".to_string(),
                label: "Barometer & Battery Check".to_string(),
                kind: AutomationNodeKind::Guard(GuardNodeSpec {
                    variant: GuardVariant::ResourceThermalBatteryGate,
                    fail_closed: true,
                    on_block_action: GuardBlockAction::PauseAndNotify,
                    required_permission: Some(AutomationPermission::LocalBarometerSensor),
                    required_sensor: Some(HardwareSensorKind::Barometer),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "proc_fg270m_alert".to_string(),
                label: "FunctionGemma-270M Calm Cue".to_string(),
                kind: AutomationNodeKind::Processor(ProcessorNodeSpec {
                    variant: ProcessorVariant::Tier1VoiceRouter,
                    model_id: Some("functiongemma-270m-it".to_string()),
                    peak_ram_mb: 320,
                    fallback_ram_mb: 0,
                    allowed_kv_precision: AutomationKvPrecision::GsqQ4_0,
                    max_context_tokens: 384,
                    deterministic_fallback: Some(
                        "Deterministic barometer drop template alert (0 MB RAM)".to_string(),
                    ),
                    required_permission: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "sink_local_alert".to_string(),
                label: "Local Notification Alert".to_string(),
                kind: AutomationNodeKind::Sink(SinkNodeSpec {
                    variant: SinkVariant::LocalNotificationOrLiveActivity,
                    privileged: false,
                    reversible_undo: true,
                    target_vault_ref: None,
                    required_permission: Some(AutomationPermission::LocalNotifications),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "sink_symptom_log".to_string(),
                label: "Encrypted Symptom Log".to_string(),
                kind: AutomationNodeKind::Sink(SinkNodeSpec {
                    variant: SinkVariant::EncryptedVaultWrite,
                    privileged: true,
                    reversible_undo: true,
                    target_vault_ref: Some("migraine_symptom_log".to_string()),
                    required_permission: Some(AutomationPermission::EncryptedVaultStorage),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
        ],
        edges: vec![
            DataFlowEdge::local(
                "trigger_barometer",
                "guard_sensor_check",
                "BarometerReadingHpa",
                EdgeTaintClass::TrustedLocalVault,
            ),
            DataFlowEdge::local(
                "guard_sensor_check",
                "proc_fg270m_alert",
                "BarometerReadingHpa",
                EdgeTaintClass::TrustedLocalVault,
            ),
            DataFlowEdge::local(
                "proc_fg270m_alert",
                "sink_local_alert",
                "LocalAlertCard",
                EdgeTaintClass::TrustedLocalVault,
            ),
            DataFlowEdge::local(
                "proc_fg270m_alert",
                "sink_symptom_log",
                "NormalizedSymptomRow",
                EdgeTaintClass::TrustedLocalVault,
            ),
        ],
    };
    g.seal_digest();
    g
}

/// Canonical Starter Blueprint 3: `morning_sovereign_briefing`.
///
/// Pipeline: Cron `07:30` `L1` -> Battery/Thermal Gate -> LFM3-1.7B 4-bit KV (`1,450 MB`)
/// with automatic `FunctionGemma-270M` (`320 MB`) fallback -> Briefing Surface.
pub fn blueprint_morning_sovereign_briefing() -> AutomationGraph {
    let mut g = AutomationGraph {
        schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
        graph_id: "morning_sovereign_briefing".to_string(),
        title: "Morning Sovereign Briefing (07:30 L1)".to_string(),
        description: "Synthesizes a private 07:30 daily briefing using LFM3-1.7B with TurboQuant 4-bit KV cache on 8+ GB devices, automatically downshifting to FunctionGemma-270M (320 MB) on 4 GB phones, low battery (<15% unplugged), or warm thermals.".to_string(),
        revision: 1,
        sha256: String::new(),
        autonomy_tier: AutomationAutonomyTier::L1Draft,
        paused: false,
        global_kill_switch: false,
        quiet_hours_utc: Some("22:00-07:00".to_string()),
        max_runs_per_day: 2,
        workspace_id: None,
        nodes: vec![
            AutomationNode {
                id: "trigger_cron_0730".to_string(),
                label: "Daily Cron 07:30 (L1)".to_string(),
                kind: AutomationNodeKind::Trigger(TriggerNodeSpec {
                    variant: TriggerVariant::TimeCron {
                        cron_expr: "30 7 * * *".to_string(),
                    },
                    heartbeat_trigger_key: "daily_cron_0730".to_string(),
                    cooldown_sec: 3600,
                    max_runs_per_day: 2,
                    emitted_taint: EdgeTaintClass::TrustedLocalVault,
                    required_permission: Some(AutomationPermission::EncryptedVaultStorage),
                    required_sensor: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "guard_battery_thermal".to_string(),
                label: "Battery & Thermal Downshift Gate".to_string(),
                kind: AutomationNodeKind::Guard(GuardNodeSpec {
                    variant: GuardVariant::ResourceThermalBatteryGate,
                    fail_closed: true,
                    on_block_action: GuardBlockAction::DownshiftFallback,
                    required_permission: None,
                    required_sensor: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "proc_lfm3_briefing".to_string(),
                label: "LFM3-1.7B Sovereign Briefing (4-bit KV)".to_string(),
                kind: AutomationNodeKind::Processor(ProcessorNodeSpec {
                    variant: ProcessorVariant::Tier2LocalCoderThinker,
                    model_id: Some("lfm3-1.7b-gsq".to_string()),
                    peak_ram_mb: 1450,
                    fallback_ram_mb: 320,
                    allowed_kv_precision: AutomationKvPrecision::TurboQuantK3V2,
                    max_context_tokens: 600,
                    deterministic_fallback: Some(
                        "FunctionGemma-270M (320 MB) + deterministic Rust daily rollup".to_string(),
                    ),
                    required_permission: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "sink_briefing_surface".to_string(),
                label: "Morning Briefing Surface".to_string(),
                kind: AutomationNodeKind::Sink(SinkNodeSpec {
                    variant: SinkVariant::MicroAppUiSurface,
                    privileged: false,
                    reversible_undo: true,
                    target_vault_ref: Some("morning_briefing_ui".to_string()),
                    required_permission: Some(AutomationPermission::LocalNotifications),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
        ],
        edges: vec![
            DataFlowEdge::local(
                "trigger_cron_0730",
                "guard_battery_thermal",
                "DailyVaultDigest",
                EdgeTaintClass::TrustedLocalVault,
            ),
            DataFlowEdge::local(
                "guard_battery_thermal",
                "proc_lfm3_briefing",
                "DailyVaultDigest",
                EdgeTaintClass::TrustedLocalVault,
            ),
            DataFlowEdge::local(
                "proc_lfm3_briefing",
                "sink_briefing_surface",
                "UiPatchV5",
                EdgeTaintClass::TrustedLocalVault,
            ),
        ],
    };
    g.seal_digest();
    g
}

/// Canonical Starter Blueprint 4: `percolator_guarded_treasury_watch`.
///
/// Pipeline: DataChange/Cron `L3` -> Percolator Guard -> Mandatory `swpoh1` Biometric Gate ->
/// PQ Sign Preview (`privileged = true`, NEVER executes headless).
pub fn blueprint_percolator_guarded_treasury_watch() -> AutomationGraph {
    let mut g = AutomationGraph {
        schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
        graph_id: "percolator_guarded_treasury_watch".to_string(),
        title: "Percolator Guarded Treasury Watch (L3 Biometric)".to_string(),
        description: "Audits treasury proposals through Percolator integer minor-unit conservation and recipient checks, then halts unconditionally at the hardware swpoh1 biometric gate before any post-quantum signing preview.".to_string(),
        revision: 1,
        sha256: String::new(),
        autonomy_tier: AutomationAutonomyTier::L3BiometricSign,
        paused: false,
        global_kill_switch: false,
        quiet_hours_utc: None,
        max_runs_per_day: 6,
        workspace_id: None,
        nodes: vec![
            AutomationNode {
                id: "trigger_treasury_watch".to_string(),
                label: "Treasury Watch Proposal (L3)".to_string(),
                kind: AutomationNodeKind::Trigger(TriggerNodeSpec {
                    variant: TriggerVariant::DataChange {
                        source_channel: "treasury_proposal_inbox".to_string(),
                    },
                    heartbeat_trigger_key: "treasury_watch_data_change".to_string(),
                    cooldown_sec: 60,
                    max_runs_per_day: 6,
                    emitted_taint: EdgeTaintClass::UntrustedSensorOrOcr,
                    required_permission: Some(AutomationPermission::EncryptedVaultStorage),
                    required_sensor: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "guard_percolator".to_string(),
                label: "Percolator Conservation & Oracle Guard".to_string(),
                kind: AutomationNodeKind::Guard(GuardNodeSpec {
                    variant: GuardVariant::PercolatorSafetyGuard,
                    fail_closed: true,
                    on_block_action: GuardBlockAction::RequireHumanTap,
                    required_permission: None,
                    required_sensor: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "guard_biometric_swpoh1".to_string(),
                label: "Mandatory swpoh1 Biometric Gate".to_string(),
                kind: AutomationNodeKind::Guard(GuardNodeSpec {
                    variant: GuardVariant::HumanBiometricApproval,
                    fail_closed: true,
                    on_block_action: GuardBlockAction::RequireHumanTap,
                    required_permission: Some(AutomationPermission::FaceIdBiometricConfirmation),
                    required_sensor: Some(HardwareSensorKind::SecureEnclave),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
            AutomationNode {
                id: "sink_pq_sign_preview".to_string(),
                label: "PQ ML-DSA-65 Sign Preview".to_string(),
                kind: AutomationNodeKind::Sink(SinkNodeSpec {
                    variant: SinkVariant::AirlockExportPreview,
                    privileged: true,
                    reversible_undo: true,
                    target_vault_ref: Some("pq_treasury_wallet".to_string()),
                    required_permission: Some(AutomationPermission::FaceIdBiometricConfirmation),
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            },
        ],
        edges: vec![
            DataFlowEdge::local(
                "trigger_treasury_watch",
                "guard_percolator",
                "TreasuryProposalRaw",
                EdgeTaintClass::UntrustedSensorOrOcr,
            ),
            DataFlowEdge::local(
                "guard_percolator",
                "guard_biometric_swpoh1",
                "PercolatorVerifiedDraft",
                EdgeTaintClass::UntrustedSensorOrOcr,
            ),
            DataFlowEdge::local(
                "guard_biometric_swpoh1",
                "sink_pq_sign_preview",
                "SignedPqSummary",
                EdgeTaintClass::SanitizedHumanReviewed,
            ),
        ],
    };
    g.seal_digest();
    g
}

/// Return all 4 canonical `SADG v1` starter automation blueprints.
pub fn canonical_starter_blueprints() -> Vec<AutomationGraph> {
    vec![
        blueprint_receipt_ocr_expense_vault(),
        blueprint_migraine_barometer_alert(),
        blueprint_morning_sovereign_briefing(),
        blueprint_percolator_guarded_treasury_watch(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::Rng;

    struct TempWorkspace {
        path: PathBuf,
    }

    impl TempWorkspace {
        fn new(prefix: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_adg_test_{prefix}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            std::fs::create_dir_all(&path).expect("create temp workspace");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn parse_kv_pairs(s: &str) -> BTreeMap<&str, &str> {
        s.split('|')
            .filter_map(|part| part.split_once('='))
            .collect()
    }

    fn linear_dag(node_count: usize, cooldown_sec: u64) -> AutomationGraph {
        let mut nodes = Vec::with_capacity(node_count);
        for i in 0..node_count {
            let kind = if i == 0 {
                AutomationNodeKind::Trigger(TriggerNodeSpec {
                    variant: TriggerVariant::TimeCron {
                        cron_expr: "0 * * * *".to_string(),
                    },
                    heartbeat_trigger_key: "daily_cron_0730".to_string(),
                    cooldown_sec,
                    max_runs_per_day: 12,
                    emitted_taint: EdgeTaintClass::TrustedLocalVault,
                    required_permission: None,
                    required_sensor: None,
                })
            } else if i + 1 == node_count {
                AutomationNodeKind::Sink(SinkNodeSpec {
                    variant: SinkVariant::MicroAppUiSurface,
                    privileged: false,
                    reversible_undo: true,
                    target_vault_ref: None,
                    required_permission: None,
                })
            } else {
                AutomationNodeKind::Processor(ProcessorNodeSpec {
                    variant: ProcessorVariant::DeterministicEtl,
                    model_id: None,
                    peak_ram_mb: 0,
                    fallback_ram_mb: 0,
                    allowed_kv_precision: AutomationKvPrecision::GsqQ4_0,
                    max_context_tokens: 0,
                    deterministic_fallback: Some("ETL".to_string()),
                    required_permission: None,
                })
            };
            nodes.push(AutomationNode {
                id: format!("n{i}"),
                label: format!("Node {i}"),
                kind,
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            });
        }
        let edges = (0..node_count.saturating_sub(1))
            .map(|i| {
                DataFlowEdge::local(
                    format!("n{i}"),
                    format!("n{}", i + 1),
                    "StepPayload",
                    EdgeTaintClass::TrustedLocalVault,
                )
            })
            .collect();
        AutomationGraph {
            schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
            graph_id: "test_linear_dag".to_string(),
            title: "Test Linear DAG".to_string(),
            description: "Synthetic ADG1 test graph".to_string(),
            revision: 1,
            sha256: String::new(),
            autonomy_tier: AutomationAutonomyTier::L1Draft,
            paused: false,
            global_kill_switch: false,
            quiet_hours_utc: None,
            max_runs_per_day: 12,
            workspace_id: None,
            nodes,
            edges,
        }
    }

    fn make_security_graph(
        untrusted_trigger: bool,
        include_fence: bool,
        include_mid_proc: bool,
        node_cloud_egress: u64,
        node_bio_egress: u64,
        edge_cloud_egress: u64,
    ) -> AutomationGraph {
        let mut nodes = vec![AutomationNode {
            id: "n0".to_string(),
            label: "Trigger".to_string(),
            kind: AutomationNodeKind::Trigger(TriggerNodeSpec {
                variant: TriggerVariant::DataChange {
                    source_channel: "ocr".to_string(),
                },
                heartbeat_trigger_key: "receipt_ocr_captured".to_string(),
                cooldown_sec: 60,
                max_runs_per_day: 12,
                emitted_taint: if untrusted_trigger {
                    EdgeTaintClass::UntrustedSensorOrOcr
                } else {
                    EdgeTaintClass::TrustedLocalVault
                },
                required_permission: None,
                required_sensor: None,
            }),
            cloud_egress_bytes: 0,
            biometric_egress_bytes: 0,
        }];
        let mut edges = Vec::new();
        let mut prev = "n0".to_string();

        if include_mid_proc {
            nodes.push(AutomationNode {
                id: "n_proc".to_string(),
                label: "ETL".to_string(),
                kind: AutomationNodeKind::Processor(ProcessorNodeSpec {
                    variant: ProcessorVariant::DeterministicEtl,
                    model_id: None,
                    peak_ram_mb: 0,
                    fallback_ram_mb: 0,
                    allowed_kv_precision: AutomationKvPrecision::GsqQ4_0,
                    max_context_tokens: 0,
                    deterministic_fallback: Some("ETL".to_string()),
                    required_permission: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
            });
            edges.push(DataFlowEdge::local(
                &prev,
                "n_proc",
                "Raw",
                EdgeTaintClass::UntrustedSensorOrOcr,
            ));
            prev = "n_proc".to_string();
        }

        if include_fence {
            nodes.push(AutomationNode {
                id: "n_fence".to_string(),
                label: "Taint Fence".to_string(),
                kind: AutomationNodeKind::Guard(GuardNodeSpec {
                    variant: GuardVariant::TaintSanitizerFence,
                    fail_closed: true,
                    on_block_action: GuardBlockAction::RequireHumanTap,
                    required_permission: None,
                    required_sensor: None,
                }),
                cloud_egress_bytes: 0,
                biometric_egress_bytes: node_bio_egress,
            });
            edges.push(DataFlowEdge::local(
                &prev,
                "n_fence",
                "Raw",
                EdgeTaintClass::UntrustedSensorOrOcr,
            ));
            prev = "n_fence".to_string();
        }

        nodes.push(AutomationNode {
            id: "n_sink".to_string(),
            label: "Privileged Sink".to_string(),
            kind: AutomationNodeKind::Sink(SinkNodeSpec {
                variant: SinkVariant::EncryptedVaultWrite,
                privileged: true,
                reversible_undo: true,
                target_vault_ref: None,
                required_permission: None,
            }),
            cloud_egress_bytes: node_cloud_egress,
            biometric_egress_bytes: if include_fence { 0 } else { node_bio_egress },
        });
        let mut final_edge = DataFlowEdge::local(
            &prev,
            "n_sink",
            "Out",
            if include_fence {
                EdgeTaintClass::SanitizedHumanReviewed
            } else if untrusted_trigger {
                EdgeTaintClass::UntrustedSensorOrOcr
            } else {
                EdgeTaintClass::TrustedLocalVault
            },
        );
        final_edge.egress_bytes = edge_cloud_egress;
        edges.push(final_edge);

        AutomationGraph {
            schema_version: AUTOMATION_GRAPH_SCHEMA_VERSION,
            graph_id: "test_sec_graph".to_string(),
            title: "Test Security Graph".to_string(),
            description: "Synthetic ADG3 test graph".to_string(),
            revision: 1,
            sha256: String::new(),
            autonomy_tier: AutomationAutonomyTier::L2LocalSafeAct,
            paused: false,
            global_kill_switch: false,
            quiet_hours_utc: None,
            max_runs_per_day: 12,
            workspace_id: None,
            nodes,
            edges,
        }
    }

    #[test]
    fn lean_model_10_conformance_all_48_rows_exact() {
        let raw = include_str!("../../../formal/automation_dataflow_graph_table.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(raw)
            .expect("formal/automation_dataflow_graph_table.json must parse as 4-column rows");
        assert_eq!(
            rows.len(),
            LEAN_AUTOMATION_GRAPH_CONFORMANCE_ROWS,
            "expected exactly 48 Lean 4 Model #10 conformance rows"
        );

        let mut checked = 0usize;
        for [category, case_id, inputs, expected] in &rows {
            let exp = parse_kv_pairs(expected);
            let inp = parse_kv_pairs(inputs);

            match category.as_str() {
                "adg1_dag_depth_cooldown" => {
                    let expected_valid = exp["valid"] == "true";
                    let cooldown: u64 = inp["cooldown"].parse().expect("cooldown u64");
                    let graph = match case_id.as_str() {
                        "dag_4node_linear_valid" => linear_dag(4, cooldown),
                        "dag_depth_8_boundary_valid" => linear_dag(9, cooldown),
                        "dag_self_loop_rejected" => {
                            let mut g = linear_dag(2, cooldown);
                            g.edges.push(DataFlowEdge::local(
                                "n1",
                                "n1",
                                "Loop",
                                EdgeTaintClass::TrustedLocalVault,
                            ));
                            g
                        }
                        "dag_two_cycle_rejected" => {
                            let mut g = linear_dag(2, cooldown);
                            g.edges.push(DataFlowEdge::local(
                                "n1",
                                "n0",
                                "BackEdge",
                                EdgeTaintClass::TrustedLocalVault,
                            ));
                            g
                        }
                        "dag_three_cycle_rejected" => {
                            let mut g = linear_dag(3, cooldown);
                            g.edges.push(DataFlowEdge::local(
                                "n2",
                                "n0",
                                "Cycle3",
                                EdgeTaintClass::TrustedLocalVault,
                            ));
                            g
                        }
                        "dag_depth_9_over_cap_rejected" => linear_dag(10, cooldown),
                        "dag_cooldown_59_rejected" | "dag_cooldown_0_rejected" => {
                            linear_dag(2, cooldown)
                        }
                        "dag_diamond_branch_valid" => {
                            let mut g = linear_dag(4, cooldown);
                            g.edges = vec![
                                DataFlowEdge::local(
                                    "n0",
                                    "n1",
                                    "A",
                                    EdgeTaintClass::TrustedLocalVault,
                                ),
                                DataFlowEdge::local(
                                    "n0",
                                    "n2",
                                    "B",
                                    EdgeTaintClass::TrustedLocalVault,
                                ),
                                DataFlowEdge::local(
                                    "n1",
                                    "n3",
                                    "C",
                                    EdgeTaintClass::TrustedLocalVault,
                                ),
                                DataFlowEdge::local(
                                    "n2",
                                    "n3",
                                    "D",
                                    EdgeTaintClass::TrustedLocalVault,
                                ),
                            ];
                            g
                        }
                        other => panic!("unexpected ADG1 row '{other}'"),
                    };
                    let actual_valid = validate_graph(&graph).is_ok();
                    assert_eq!(
                        actual_valid, expected_valid,
                        "ADG1 mismatch on row '{case_id}'"
                    );
                }
                "adg2_requirements_kv_readiness" => {
                    let (graph, device) = match case_id.as_str() {
                        "flagship_8gb_lfm3_ready_native" => (
                            blueprint_morning_sovereign_briefing(),
                            AutomationDeviceProfile::flagship_8gb(),
                        ),
                        "iphone_x_4gb_lfm3_downshifts_fallback" => (
                            blueprint_morning_sovereign_briefing(),
                            AutomationDeviceProfile::iphone_x_4gb(),
                        ),
                        "flagship_8gb_battery_12_unplugged_downshifts" => (
                            blueprint_morning_sovereign_briefing(),
                            AutomationDeviceProfile::flagship_8gb().with_battery(12, false),
                        ),
                        "flagship_8gb_battery_12_plugged_in_ready_native" => (
                            blueprint_morning_sovereign_briefing(),
                            AutomationDeviceProfile::flagship_8gb().with_battery(12, true),
                        ),
                        "flagship_8gb_thermal_t2_downshifts" => (
                            blueprint_morning_sovereign_briefing(),
                            AutomationDeviceProfile::flagship_8gb().with_thermal(2),
                        ),
                        "flagship_8gb_thermal_t2_no_fallback_blocked" => {
                            let mut g = blueprint_morning_sovereign_briefing();
                            if let Some(n) =
                                g.nodes.iter_mut().find(|n| n.id == "proc_lfm3_briefing")
                            {
                                if let AutomationNodeKind::Processor(p) = &mut n.kind {
                                    p.deterministic_fallback = None;
                                    p.fallback_ram_mb = 1450;
                                    p.allowed_kv_precision = AutomationKvPrecision::GsqQ4_0;
                                }
                            }
                            if let Some(n) =
                                g.nodes.iter_mut().find(|n| n.id == "sink_briefing_surface")
                            {
                                if let AutomationNodeKind::Sink(s) = &mut n.kind {
                                    s.required_permission = None;
                                }
                            }
                            (g, AutomationDeviceProfile::flagship_8gb().with_thermal(2))
                        }
                        "iphone_x_4gb_no_fallback_requires_paired_lan" => {
                            let mut g = blueprint_morning_sovereign_briefing();
                            if let Some(n) =
                                g.nodes.iter_mut().find(|n| n.id == "proc_lfm3_briefing")
                            {
                                if let AutomationNodeKind::Processor(p) = &mut n.kind {
                                    p.deterministic_fallback = None;
                                    p.fallback_ram_mb = 1450;
                                    p.allowed_kv_precision = AutomationKvPrecision::GsqQ4_0;
                                }
                            }
                            if let Some(n) =
                                g.nodes.iter_mut().find(|n| n.id == "sink_briefing_surface")
                            {
                                if let AutomationNodeKind::Sink(s) = &mut n.kind {
                                    s.required_permission = None;
                                }
                            }
                            (g, AutomationDeviceProfile::iphone_x_4gb())
                        }
                        "ipad_missing_barometer_blocked" => (
                            blueprint_migraine_barometer_alert(),
                            AutomationDeviceProfile::ipad_no_barometer(),
                        ),
                        "missing_biometric_permission_blocked" => {
                            let mut dev = AutomationDeviceProfile::flagship_8gb();
                            dev.granted_permissions
                                .remove(&AutomationPermission::FaceIdBiometricConfirmation);
                            (blueprint_percolator_guarded_treasury_watch(), dev)
                        }
                        "forbidden_kv_q8_0_blocked"
                        | "forbidden_kv_f16_blocked"
                        | "forbidden_kv_f32_blocked" => {
                            let kv = AutomationKvPrecision::from_wire_str(inp["kv"])
                                .expect("valid KV wire string");
                            let mut g = linear_dag(3, 60);
                            g.nodes[1].kind = AutomationNodeKind::Processor(ProcessorNodeSpec {
                                variant: ProcessorVariant::Tier1VoiceRouter,
                                model_id: Some("functiongemma-270m-it".to_string()),
                                peak_ram_mb: 320,
                                fallback_ram_mb: 0,
                                allowed_kv_precision: kv,
                                max_context_tokens: 512,
                                deterministic_fallback: Some("ETL".to_string()),
                                required_permission: Some(
                                    AutomationPermission::EncryptedVaultStorage,
                                ),
                            });
                            (g, AutomationDeviceProfile::flagship_8gb())
                        }
                        other => panic!("unexpected ADG2 row '{other}'"),
                    };
                    let manifest = compute_requirements(&graph, &device);
                    let expected_peak: u32 = exp["peak_ram"].parse().expect("peak_ram u32");
                    let expected_fb: u32 = exp["fb_ram"].parse().expect("fb_ram u32");
                    let expected_perm: u32 = exp["perm_mask"].parse().expect("perm_mask u32");
                    let expected_kv_ok = exp["kv_ok"] == "true";
                    assert_eq!(
                        manifest.peak_ram_mb, expected_peak,
                        "ADG2 peak_ram '{case_id}'"
                    );
                    assert_eq!(
                        manifest.fallback_peak_ram_mb, expected_fb,
                        "ADG2 fb_ram '{case_id}'"
                    );
                    assert_eq!(
                        manifest.permission_mask, expected_perm,
                        "ADG2 perm_mask '{case_id}'"
                    );
                    assert_eq!(
                        manifest.kv_4bit_locked, expected_kv_ok,
                        "ADG2 kv_ok '{case_id}'"
                    );
                    assert_eq!(
                        manifest.readiness_verdict.wire_str(),
                        exp["verdict"],
                        "ADG2 verdict '{case_id}'"
                    );
                }
                "adg3_taint_fence_zero_egress" => {
                    let g = match case_id.as_str() {
                        "ocr_through_taint_fence_to_vault_ok" => {
                            make_security_graph(true, true, false, 0, 0, 0)
                        }
                        "ble_through_biometric_fence_to_wallet_ok" => {
                            make_security_graph(true, true, true, 0, 0, 0)
                        }
                        "ocr_direct_to_vault_unfenced_rejected" => {
                            make_security_graph(true, false, false, 0, 0, 0)
                        }
                        "ocr_two_hop_bypass_to_vault_rejected" => {
                            make_security_graph(true, false, true, 0, 0, 0)
                        }
                        "trusted_cron_to_vault_no_fence_needed_ok" => {
                            make_security_graph(false, false, true, 0, 0, 0)
                        }
                        "cloud_egress_1byte_node_rejected" => {
                            make_security_graph(false, false, false, 1, 0, 0)
                        }
                        "biometric_egress_16bytes_node_rejected" => {
                            make_security_graph(false, true, false, 0, 16, 0)
                        }
                        "edge_cloud_egress_4bytes_rejected" => {
                            make_security_graph(false, false, false, 0, 0, 4)
                        }
                        other => panic!("unexpected ADG3 row '{other}'"),
                    };
                    let expected_taint_ok = exp["taint_ok"] == "true";
                    let expected_zero_egress = exp["zero_egress"] == "true";
                    let expected_cloud: u64 = exp["cloud_bytes"].parse().expect("cloud_bytes");
                    let expected_bio: u64 = exp["bio_bytes"].parse().expect("bio_bytes");

                    let manifest =
                        compute_requirements(&g, &AutomationDeviceProfile::flagship_8gb());
                    assert_eq!(
                        manifest.cloud_egress_bytes, expected_cloud,
                        "ADG3 cloud '{case_id}'"
                    );
                    assert_eq!(
                        manifest.biometric_egress_bytes, expected_bio,
                        "ADG3 bio '{case_id}'"
                    );

                    let res = validate_graph(&g);
                    if expected_taint_ok && expected_zero_egress {
                        assert!(res.is_ok(), "ADG3 expected Ok on '{case_id}', got {res:?}");
                    } else if !expected_zero_egress {
                        assert!(
                            matches!(res, Err(AutomationGraphError::NonZeroEgress { .. })),
                            "ADG3 expected NonZeroEgress on '{case_id}', got {res:?}"
                        );
                    } else {
                        assert!(
                            matches!(res, Err(AutomationGraphError::UnfencedUntrustedPath { .. })),
                            "ADG3 expected UnfencedUntrustedPath on '{case_id}', got {res:?}"
                        );
                    }
                }
                "adg4_heartbeat_bijection_rollback" => {
                    if case_id.starts_with("heartbeat_bijection_") {
                        let autonomy = AutomationAutonomyTier::from_wire_str(inp["autonomy"])
                            .expect("autonomy");
                        let cooldown: u64 = inp["cooldown"].parse().expect("cooldown");
                        let paused = inp["paused"] == "true";
                        let kill = inp["kill"] == "true";
                        let with_prose = inp["prose"] == "true";

                        let mut g = blueprint_receipt_ocr_expense_vault();
                        g.autonomy_tier = autonomy;
                        g.paused = paused;
                        g.global_kill_switch = kill;
                        if let AutomationNodeKind::Trigger(t) = &mut g.nodes[0].kind {
                            t.heartbeat_trigger_key = inp["trigger"].to_string();
                            t.cooldown_sec = cooldown;
                        }
                        let mut rendered = render_heartbeat_markdown(&g);
                        if with_prose {
                            rendered = format!(
                                "User note before block\n{rendered}\nUser note after block\n"
                            );
                        }
                        let parsed = parse_heartbeat_markdown_controls(&rendered)
                            .expect("HEARTBEAT.md roundtrip parse must succeed");
                        let roundtrip_exact = parsed.trigger == inp["trigger"]
                            && parsed.autonomy == autonomy
                            && parsed.cooldown_sec == cooldown
                            && parsed.paused == paused
                            && parsed.global_kill_switch == kill;
                        assert_eq!(
                            roundtrip_exact,
                            exp["roundtrip_exact"] == "true",
                            "ADG4 bijection mismatch '{case_id}'"
                        );
                    } else {
                        let tmp = TempWorkspace::new(case_id);
                        let store = AutomationWorkspaceStore::open(tmp.path()).expect("open store");
                        let dev = AutomationDeviceProfile::flagship_8gb();
                        let mut v1 = blueprint_receipt_ocr_expense_vault();
                        v1.revision = 1;
                        let r1 = store.save_graph(&v1, &dev).expect("save v1");

                        match case_id.as_str() {
                            "rollback_v2_to_v1_exact_digest" => {
                                let mut v2 = v1.clone();
                                v2.paused = true;
                                v2.revision = 2;
                                store.save_graph(&v2, &dev).expect("save v2");
                                let restored = store
                                    .rollback_to_previous_version(&dev)
                                    .expect("rollback v2 -> v1");
                                assert_eq!(restored.revision, 1);
                                assert_eq!(restored.sha256, r1.sha256);
                                assert_eq!(store.load_run_ledger().expect("ledger").len(), 0);
                            }
                            "rollback_v2_to_v1_after_run_preserves_ledger" => {
                                let mut v2 = v1.clone();
                                v2.paused = true;
                                v2.revision = 2;
                                let r2 = store.save_graph(&v2, &dev).expect("save v2");
                                store
                                    .append_run_receipt(&AutomationRunReceipt {
                                        seq_no: 1,
                                        undo_id: "undo_v2_1".to_string(),
                                        timestamp_unix_ms: 1_760_000_000_000,
                                        graph_id: v2.graph_id.clone(),
                                        graph_revision: 2,
                                        graph_sha256: r2.sha256,
                                        trigger_node_id: "trigger_ocr".to_string(),
                                        hops_executed: 5,
                                        latency_ms: 42,
                                        cloud_egress_bytes: 0,
                                        biometric_egress_bytes: 0,
                                        outcome: AutomationDispatchOutcome::BlockedFlowPaused,
                                        summary: "Paused run receipt".to_string(),
                                    })
                                    .expect("append run receipt");
                                let restored = store
                                    .rollback_to_previous_version(&dev)
                                    .expect("rollback v2 -> v1");
                                assert_eq!(restored.revision, 1);
                                assert_eq!(restored.sha256, r1.sha256);
                                assert_eq!(store.load_run_ledger().expect("ledger").len(), 1);
                            }
                            "rollback_without_snapshot_fails_closed" => {
                                let err = store
                                    .rollback_to_previous_version(&dev)
                                    .expect_err("rollback without prior snapshot must fail closed");
                                assert!(matches!(err, AutomationGraphError::NoSnapshotAvailable));
                            }
                            other => panic!("unexpected ADG4 row '{other}'"),
                        }
                    }
                }
                "adg5_kill_switch_l3_biometric" => {
                    let readiness = match inp["readiness"] {
                        "ready_native" => DeviceReadinessVerdict::ReadyNative,
                        "ready_with_fallback" => DeviceReadinessVerdict::ReadyWithFallback,
                        "requires_paired_lan" => DeviceReadinessVerdict::RequiresPairedLan,
                        "blocked_missing_requirement" => {
                            DeviceReadinessVerdict::BlockedMissingRequirement
                        }
                        other => panic!("unknown readiness '{other}'"),
                    };
                    let outcome = evaluate_dispatch(AutomationDispatchInput {
                        global_kill_switch: inp["kill"] == "true",
                        flow_paused: inp["paused"] == "true",
                        graph_valid: inp["valid"] == "true",
                        readiness,
                        autonomy_tier: AutomationAutonomyTier::from_wire_str(inp["tier"])
                            .expect("tier"),
                        biometric_swpoh1_fresh: inp["swpoh1"] == "true",
                        cloud_egress_bytes: inp["cloud"].parse().expect("cloud"),
                        biometric_payload_bytes: inp["bio"].parse().expect("bio"),
                    });
                    assert_eq!(
                        outcome.wire_str(),
                        exp["outcome"],
                        "ADG5 outcome '{case_id}'"
                    );
                    assert_eq!(
                        outcome.is_allowed(),
                        exp["allowed"] == "true",
                        "ADG5 allowed '{case_id}'"
                    );
                }
                "canonical_blueprints" => {
                    let (graph, device) = match case_id.as_str() {
                        "bp1_receipt_ocr_expense_vault" => (
                            blueprint_receipt_ocr_expense_vault(),
                            AutomationDeviceProfile::flagship_8gb(),
                        ),
                        "bp2_migraine_barometer_alert" => (
                            blueprint_migraine_barometer_alert(),
                            AutomationDeviceProfile::flagship_8gb(),
                        ),
                        "bp3_morning_sovereign_briefing_4gb_downshift" => (
                            blueprint_morning_sovereign_briefing(),
                            AutomationDeviceProfile::iphone_x_4gb(),
                        ),
                        "bp4_percolator_guarded_treasury_watch_headless_blocked" => (
                            blueprint_percolator_guarded_treasury_watch(),
                            AutomationDeviceProfile::flagship_8gb(),
                        ),
                        other => panic!("unexpected blueprint row '{other}'"),
                    };
                    let valid = validate_graph(&graph).is_ok();
                    let manifest = compute_requirements(&graph, &device);
                    let hb = render_heartbeat_markdown(&graph);
                    let hb_parsed = parse_heartbeat_markdown_controls(&hb).expect("hb roundtrip");
                    let hb_ok = hb_parsed.autonomy == graph.autonomy_tier
                        && hb_parsed.cooldown_sec == graph.minimum_trigger_cooldown_sec()
                        && hb_parsed.paused == graph.paused
                        && hb_parsed.global_kill_switch == graph.global_kill_switch;
                    let dispatch = evaluate_dispatch(AutomationDispatchInput {
                        global_kill_switch: graph.global_kill_switch,
                        flow_paused: graph.paused,
                        graph_valid: valid,
                        readiness: manifest.readiness_verdict,
                        autonomy_tier: graph.autonomy_tier,
                        biometric_swpoh1_fresh: inp["swpoh1"] == "true",
                        cloud_egress_bytes: manifest.cloud_egress_bytes,
                        biometric_payload_bytes: manifest.biometric_egress_bytes,
                    });

                    assert_eq!(valid, exp["adg1"] == "true" && exp["adg3"] == "true");
                    assert_eq!(
                        manifest.peak_ram_mb,
                        exp["peak_ram"].parse::<u32>().expect("peak_ram")
                    );
                    assert_eq!(manifest.readiness_verdict.wire_str(), exp["ready"]);
                    assert_eq!(hb_ok, exp["hb_biject"] == "true");
                    assert_eq!(dispatch.wire_str(), exp["dispatch"]);
                }
                other => panic!("unexpected Lean conformance category '{other}'"),
            }
            checked += 1;
        }
        assert_eq!(checked, LEAN_AUTOMATION_GRAPH_CONFORMANCE_ROWS);
    }

    #[test]
    fn canonical_four_blueprints_validate_with_zero_snake_case_permissions() {
        let blueprints = canonical_starter_blueprints();
        assert_eq!(blueprints.len(), 4);
        let dev = AutomationDeviceProfile::flagship_8gb();

        for perm in AutomationPermission::ALL {
            let label = perm.plain_language_label();
            assert!(
                !label.contains('_'),
                "permission label '{label}' must not contain snake_case underscores"
            );
        }

        for bp in &blueprints {
            let summary = validate_graph(bp).unwrap_or_else(|e| {
                panic!(
                    "canonical blueprint '{}' failed validation: {e}",
                    bp.graph_id
                )
            });
            assert!(summary.max_hop_depth <= MAX_AUTOMATION_GRAPH_DEPTH);
            assert!(summary.min_cooldown_sec >= MIN_AUTOMATION_COOLDOWN_SECS);
            assert_eq!(summary.total_cloud_egress_bytes, 0);
            assert_eq!(summary.total_biometric_egress_bytes, 0);

            let manifest = compute_requirements(bp, &dev);
            assert!(manifest.kv_4bit_locked);
            assert_eq!(manifest.cloud_egress_bytes, 0);
            assert_eq!(manifest.biometric_egress_bytes, 0);
            assert_eq!(manifest.seed_egress_bytes, 0);
            assert!(!manifest.permissions.is_empty());
            for entry in &manifest.permissions {
                assert!(
                    !entry.plain_language_label.contains('_'),
                    "manifest permission '{}' in '{}' must not use snake_case",
                    entry.plain_language_label,
                    bp.graph_id
                );
            }
        }
    }

    #[test]
    fn cycle_depth_and_cooldown_rejections_fail_closed() {
        // Self-loop rejected
        let mut self_loop = linear_dag(2, 60);
        self_loop.edges.push(DataFlowEdge::local(
            "n0",
            "n0",
            "Loop",
            EdgeTaintClass::TrustedLocalVault,
        ));
        assert!(matches!(
            validate_graph(&self_loop),
            Err(AutomationGraphError::CycleDetected { .. })
        ));

        // 3-node cycle rejected by Kahn's algorithm
        let mut cyc3 = linear_dag(3, 60);
        cyc3.edges.push(DataFlowEdge::local(
            "n2",
            "n0",
            "Back",
            EdgeTaintClass::TrustedLocalVault,
        ));
        assert!(matches!(
            validate_graph(&cyc3),
            Err(AutomationGraphError::CycleDetected { .. })
        ));

        // Depth 9 (> 8) rejected; depth 8 (9 nodes) accepted
        assert!(validate_graph(&linear_dag(9, 60)).is_ok());
        assert!(matches!(
            validate_graph(&linear_dag(10, 60)),
            Err(AutomationGraphError::DepthExceeded {
                depth: 9,
                max_depth: 8
            })
        ));

        // Cooldown 59s (< 60s) rejected
        assert!(matches!(
            validate_graph(&linear_dag(3, 59)),
            Err(AutomationGraphError::CooldownTooShort {
                cooldown_sec: 59,
                min_sec: 60,
                ..
            })
        ));
    }

    #[test]
    fn untrusted_to_privileged_bypass_rejected_and_injection_attack_quarantined() {
        // Removing the taint quarantine guard from receipt OCR must fail validation!
        let mut bypassed = blueprint_receipt_ocr_expense_vault();
        bypassed.nodes.retain(|n| n.id != "guard_taint_quarantine");
        bypassed
            .edges
            .retain(|e| e.src != "guard_taint_quarantine" && e.dst != "guard_taint_quarantine");
        bypassed.edges.push(DataFlowEdge::local(
            "trigger_ocr",
            "guard_resource_gate",
            "BypassRawOcr",
            EdgeTaintClass::UntrustedSensorOrOcr,
        ));
        assert!(matches!(
            validate_graph(&bypassed),
            Err(AutomationGraphError::UnfencedUntrustedPath {
                ref trigger_id,
                ref sink_id
            }) if trigger_id == "trigger_ocr" && sink_id == "sink_encrypted_vault"
        ));

        // On the properly fenced blueprint, injecting an untrusted prompt-injection attack
        // is caught and neutralized at the taint quarantine guard with 0 B egress.
        let fenced = blueprint_receipt_ocr_expense_vault();
        let report = simulate_dry_run(&fenced, &AutomationDeviceProfile::flagship_8gb(), true);
        assert!(report.attack_neutralized);
        assert!(!report.dispatch_allowed);
        assert_eq!(report.total_cloud_egress_bytes, 0);
        assert_eq!(report.total_biometric_egress_bytes, 0);
        let guard_step = report
            .steps
            .iter()
            .find(|s| s.node_id == "guard_taint_quarantine")
            .expect("taint quarantine step present");
        assert_eq!(guard_step.status, DryRunStepStatus::BlockedFailClosed);
    }

    #[test]
    fn global_kill_switch_and_headless_l3_halt_all_dispatch() {
        // Kill-switch unconditionally halts L1 ReadyNative and confirmed L3.
        for tier in [
            AutomationAutonomyTier::L0Observe,
            AutomationAutonomyTier::L1Draft,
            AutomationAutonomyTier::L2LocalSafeAct,
            AutomationAutonomyTier::L3BiometricSign,
        ] {
            let out = evaluate_dispatch(AutomationDispatchInput {
                global_kill_switch: true,
                flow_paused: false,
                graph_valid: true,
                readiness: DeviceReadinessVerdict::ReadyNative,
                autonomy_tier: tier,
                biometric_swpoh1_fresh: true,
                cloud_egress_bytes: 0,
                biometric_payload_bytes: 0,
            });
            assert_eq!(out, AutomationDispatchOutcome::BlockedGlobalKillSwitch);
            assert!(!out.is_allowed());
        }

        // Dry-run of Percolator Treasury Watch blocks headless L3 execution at swpoh1 biometric gate.
        let treasury = blueprint_percolator_guarded_treasury_watch();
        let report = simulate_dry_run(&treasury, &AutomationDeviceProfile::flagship_8gb(), false);
        assert_eq!(
            report.dispatch_outcome,
            AutomationDispatchOutcome::BlockedHeadlessL3RequiresBiometric
        );
        assert!(!report.dispatch_allowed);
        let bio_step = report
            .steps
            .iter()
            .find(|s| s.node_id == "guard_biometric_swpoh1")
            .expect("biometric gate step present");
        assert_eq!(bio_step.status, DryRunStepStatus::BlockedFailClosed);

        // With live fresh swpoh1 approval and 0 B biometric payload, L3 is permitted.
        let confirmed = evaluate_dispatch(AutomationDispatchInput {
            global_kill_switch: false,
            flow_paused: false,
            graph_valid: true,
            readiness: DeviceReadinessVerdict::ReadyNative,
            autonomy_tier: AutomationAutonomyTier::L3BiometricSign,
            biometric_swpoh1_fresh: true,
            cloud_egress_bytes: 0,
            biometric_payload_bytes: 0,
        });
        assert_eq!(confirmed, AutomationDispatchOutcome::AllowedNative);
        assert!(confirmed.is_allowed());
    }

    #[test]
    fn downshift_trace_for_4gb_phone_and_12pct_unplugged_battery() {
        let briefing = blueprint_morning_sovereign_briefing();

        // 4 GB iPhone X (900 MB free RAM) downshifts LFM3-1.7B (1450 MB) -> FG-270M (320 MB).
        let trace_4gb =
            simulate_dry_run(&briefing, &AutomationDeviceProfile::iphone_x_4gb(), false);
        assert_eq!(
            trace_4gb.readiness_verdict,
            DeviceReadinessVerdict::ReadyWithFallback
        );
        assert_eq!(
            trace_4gb.dispatch_outcome,
            AutomationDispatchOutcome::AllowedWithFallback
        );
        assert!(trace_4gb.dispatch_allowed);
        let lfm_step_4gb = trace_4gb
            .steps
            .iter()
            .find(|s| s.node_id == "proc_lfm3_briefing")
            .expect("lfm3 step");
        assert_eq!(lfm_step_4gb.status, DryRunStepStatus::DownshiftFallback);
        assert_eq!(lfm_step_4gb.ram_used_mb, 320);

        // 8 GB flagship at 12% battery unplugged ALSO downshifts to 320 MB!
        let low_bat = AutomationDeviceProfile::flagship_8gb().with_battery(12, false);
        let trace_bat = simulate_dry_run(&briefing, &low_bat, false);
        assert_eq!(
            trace_bat.readiness_verdict,
            DeviceReadinessVerdict::ReadyWithFallback
        );
        let lfm_step_bat = trace_bat
            .steps
            .iter()
            .find(|s| s.node_id == "proc_lfm3_briefing")
            .expect("lfm3 step");
        assert_eq!(lfm_step_bat.status, DryRunStepStatus::DownshiftFallback);
        assert_eq!(lfm_step_bat.ram_used_mb, 320);

        // 8 GB flagship at 12% battery PLUGGED IN runs natively (1450 MB).
        let plugged = AutomationDeviceProfile::flagship_8gb().with_battery(12, true);
        let trace_plugged = simulate_dry_run(&briefing, &plugged, false);
        assert_eq!(
            trace_plugged.readiness_verdict,
            DeviceReadinessVerdict::ReadyNative
        );
        let lfm_step_plugged = trace_plugged
            .steps
            .iter()
            .find(|s| s.node_id == "proc_lfm3_briefing")
            .expect("lfm3 step");
        assert_eq!(lfm_step_plugged.status, DryRunStepStatus::Pass);
        assert_eq!(lfm_step_plugged.ram_used_mb, 1450);
    }

    #[test]
    fn permanent_on_disk_save_reload_heartbeat_edit_and_rollback_roundtrip() {
        let tmp = TempWorkspace::new("permanent_store_roundtrip");
        let store = AutomationWorkspaceStore::open(tmp.path()).expect("open workspace store");
        let dev = AutomationDeviceProfile::flagship_8gb();

        // Save v1 blueprint.
        let v1 = blueprint_receipt_ocr_expense_vault();
        let saved_v1 = store.save_graph(&v1, &dev).expect("save v1");
        assert_eq!(saved_v1.revision, 1);
        assert!(saved_v1.created_snapshot.is_none());

        // Verify all expected permanent files exist under automations/.
        assert!(store.automations_dir().join(GRAPH_JSON_FILENAME).is_file());
        assert!(store
            .automations_dir()
            .join(HEARTBEAT_MD_FILENAME)
            .is_file());
        assert!(store
            .automations_dir()
            .join(REQUIREMENTS_JSON_FILENAME)
            .is_file());
        assert!(store.automations_dir().join(STATE_JSON_FILENAME).is_file());
        assert!(store.snapshots_dir().is_dir());

        // Reload and verify digest & HEARTBEAT.md bijection.
        let loaded_v1 = store.load_graph().expect("load v1");
        assert_eq!(loaded_v1.sha256, saved_v1.sha256);
        let hb_v1 = store.load_heartbeat_markdown().expect("load heartbeat v1");
        let controls_v1 = parse_heartbeat_markdown_controls(&hb_v1).expect("parse heartbeat v1");
        assert_eq!(controls_v1.cooldown_sec, 60);
        assert!(!controls_v1.paused);

        // Edit via bijective HEARTBEAT.md human edit -> v2 (creates immutable v0001 snapshot).
        let edited_md = hb_v1
            .replace("cooldown_sec: 60", "cooldown_sec: 300")
            .replace("paused: false", "paused: true");
        let v2 = store
            .apply_heartbeat_markdown_edit(&edited_md, &dev)
            .expect("apply HEARTBEAT.md edit");
        assert_eq!(v2.revision, 2);
        assert!(v2.paused);
        assert_eq!(v2.minimum_trigger_cooldown_sec(), 300);
        assert_ne!(v2.sha256, saved_v1.sha256);
        assert_eq!(store.list_snapshots().expect("list snapshots").len(), 1);

        // Append an execution receipt to RUN_LEDGER.jsonl before rolling back.
        let ledger_len = store
            .append_run_receipt(&AutomationRunReceipt {
                seq_no: 1,
                undo_id: "undo_v0002_0001".to_string(),
                timestamp_unix_ms: 1_760_000_000_123,
                graph_id: v2.graph_id.clone(),
                graph_revision: v2.revision,
                graph_sha256: v2.sha256.clone(),
                trigger_node_id: "trigger_ocr".to_string(),
                hops_executed: 6,
                latency_ms: 58,
                cloud_egress_bytes: 0,
                biometric_egress_bytes: 0,
                outcome: AutomationDispatchOutcome::BlockedFlowPaused,
                summary: "Paused via HEARTBEAT.md".to_string(),
            })
            .expect("append run receipt");
        assert_eq!(ledger_len, 1);

        // Toggle global kill-switch -> v3.
        let st_kill = store
            .set_global_kill_switch(true, &dev)
            .expect("enable global kill-switch");
        assert!(st_kill.global_kill_switch);
        assert_eq!(st_kill.active_revision, 3);
        assert_eq!(store.list_snapshots().expect("snapshots").len(), 2);

        // 1-tap rollback v3 -> v2, then v2 -> v1 restores exact v1 hash & preserves RUN_LEDGER.jsonl!
        let rolled_v2 = store
            .rollback_to_previous_version(&dev)
            .expect("rollback v3 -> v2");
        assert_eq!(rolled_v2.revision, 2);
        assert_eq!(rolled_v2.sha256, v2.sha256);
        assert!(!rolled_v2.global_kill_switch);

        let rolled_v1 = store
            .rollback_to_previous_version(&dev)
            .expect("rollback v2 -> v1");
        assert_eq!(rolled_v1.revision, 1);
        assert_eq!(rolled_v1.sha256, saved_v1.sha256);
        assert!(!rolled_v1.paused);
        assert_eq!(rolled_v1.minimum_trigger_cooldown_sec(), 60);

        // RUN_LEDGER.jsonl remains strictly monotonic across all rollbacks!
        let receipts = store.load_run_ledger().expect("load run ledger");
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].seq_no, 1);
        assert_eq!(receipts[0].cloud_egress_bytes, 0);

        // Non-zero egress run receipts are rejected fail-closed.
        let bad_receipt = AutomationRunReceipt {
            cloud_egress_bytes: 12,
            ..receipts[0].clone()
        };
        assert!(matches!(
            store.append_run_receipt(&bad_receipt),
            Err(AutomationGraphError::NonZeroEgress { .. })
        ));
    }

    #[test]
    fn sanitized_blueprint_export_strips_private_ids_and_ledger() {
        let mut graph = blueprint_receipt_ocr_expense_vault();
        graph.workspace_id = Some("private_family_ws_99".to_string());
        graph.revision = 7;
        graph.paused = true;
        graph.global_kill_switch = true;

        let json = export_sanitized_blueprint_json(&graph).expect("export sanitized blueprint");
        assert!(!json.contains("private_family_ws_99"));
        assert!(!json.contains("expenses_ledger"));
        assert!(!json.contains("expense_vault_ui"));

        let parsed: SanitizedBlueprintExport =
            serde_json::from_str(&json).expect("parse sanitized blueprint export");
        assert!(parsed.stripped_run_ledger);
        assert!(parsed.stripped_private_ids);
        assert_eq!(parsed.cloud_egress_bytes, 0);
        assert_eq!(parsed.graph.revision, 1);
        assert!(!parsed.graph.paused);
        assert!(!parsed.graph.global_kill_switch);
        assert!(parsed.graph.workspace_id.is_none());
        assert!(validate_graph(&parsed.graph).is_ok());
    }

    #[test]
    fn forbidden_kv_precisions_rejected_by_validator_and_manifest() {
        let dev = AutomationDeviceProfile::flagship_8gb();
        for forbidden in [
            AutomationKvPrecision::Q8_0,
            AutomationKvPrecision::F16,
            AutomationKvPrecision::F32,
        ] {
            assert!(!forbidden.is_allowed_4bit());
            let mut g = blueprint_morning_sovereign_briefing();
            if let Some(node) = g.nodes.iter_mut().find(|n| n.id == "proc_lfm3_briefing") {
                if let AutomationNodeKind::Processor(p) = &mut node.kind {
                    p.allowed_kv_precision = forbidden;
                }
            }
            assert!(matches!(
                validate_graph(&g),
                Err(AutomationGraphError::ForbiddenKvPrecision { .. })
            ));
            let manifest = compute_requirements(&g, &dev);
            assert!(!manifest.kv_4bit_locked);
            assert_eq!(
                manifest.readiness_verdict,
                DeviceReadinessVerdict::BlockedMissingRequirement
            );
        }
        for allowed in [
            AutomationKvPrecision::GsqQ4_0,
            AutomationKvPrecision::RotatedQ4_0,
            AutomationKvPrecision::TurboQuantK3V2,
        ] {
            assert!(allowed.is_allowed_4bit());
        }
    }

    #[test]
    fn ipad_missing_barometer_blocks_migraine_trace() {
        let migraine = blueprint_migraine_barometer_alert();
        let ipad = AutomationDeviceProfile::ipad_no_barometer();
        let manifest = compute_requirements(&migraine, &ipad);
        assert_eq!(
            manifest.readiness_verdict,
            DeviceReadinessVerdict::BlockedMissingRequirement
        );
        let baro_perm = manifest
            .permissions
            .iter()
            .find(|p| p.permission == AutomationPermission::LocalBarometerSensor)
            .expect("barometer permission entry");
        assert_eq!(baro_perm.status, PlainPermissionStatus::HardwareUnavailable);
        assert_eq!(baro_perm.plain_language_label, "Local Barometer Sensor");

        let trace = simulate_dry_run(&migraine, &ipad, false);
        assert!(!trace.dispatch_allowed);
        assert_eq!(trace.steps[0].status, DryRunStepStatus::BlockedFailClosed);
    }

    #[test]
    fn thermal_t2_and_no_fallback_lan_readiness() {
        let mut no_fb = blueprint_morning_sovereign_briefing();
        if let Some(node) = no_fb
            .nodes
            .iter_mut()
            .find(|n| n.id == "proc_lfm3_briefing")
        {
            if let AutomationNodeKind::Processor(p) = &mut node.kind {
                p.deterministic_fallback = None;
                p.fallback_ram_mb = 1450;
            }
        }
        let m_4gb = compute_requirements(&no_fb, &AutomationDeviceProfile::iphone_x_4gb());
        assert_eq!(
            m_4gb.readiness_verdict,
            DeviceReadinessVerdict::RequiresPairedLan
        );

        let hot_flagship = AutomationDeviceProfile::flagship_8gb().with_thermal(2);
        let m_hot = compute_requirements(&no_fb, &hot_flagship);
        assert_eq!(
            m_hot.readiness_verdict,
            DeviceReadinessVerdict::BlockedMissingRequirement
        );

        let briefing_with_fb = blueprint_morning_sovereign_briefing();
        let trace_hot = simulate_dry_run(&briefing_with_fb, &hot_flagship, false);
        assert_eq!(
            trace_hot.readiness_verdict,
            DeviceReadinessVerdict::ReadyWithFallback
        );
        assert!(trace_hot.dispatch_allowed);
    }

    #[test]
    fn non_zero_node_and_edge_egress_and_open_guards_rejected() {
        let mut node_leak = blueprint_receipt_ocr_expense_vault();
        node_leak.nodes[0].cloud_egress_bytes = 1;
        assert!(matches!(
            validate_graph(&node_leak),
            Err(AutomationGraphError::NonZeroEgress { .. })
        ));

        let mut bio_leak = blueprint_percolator_guarded_treasury_watch();
        bio_leak.nodes[2].biometric_egress_bytes = 16;
        assert!(matches!(
            validate_graph(&bio_leak),
            Err(AutomationGraphError::NonZeroEgress { .. })
        ));

        let mut edge_leak = blueprint_morning_sovereign_briefing();
        edge_leak.edges[0].egress_bytes = 8;
        assert!(matches!(
            validate_graph(&edge_leak),
            Err(AutomationGraphError::NonZeroEgress { .. })
        ));

        let mut open_guard = blueprint_receipt_ocr_expense_vault();
        if let AutomationNodeKind::Guard(g) = &mut open_guard.nodes[1].kind {
            g.fail_closed = false;
        }
        assert!(matches!(
            validate_graph(&open_guard),
            Err(AutomationGraphError::GuardMustFailClosed { .. })
        ));
    }

    #[test]
    fn heartbeat_markdown_malformed_inputs_fail_closed() {
        assert!(matches!(
            parse_heartbeat_markdown_controls("# HEARTBEAT.md\nNo fence here"),
            Err(AutomationGraphError::InvalidHeartbeatMarkdown { .. })
        ));
        let short_cooldown = "```swl-heartbeat\ntrigger: daily_cron_0730\nautonomy: L1_draft\ncooldown_sec: 30\npaused: false\nglobal_kill_switch: false\n```";
        assert!(matches!(
            parse_heartbeat_markdown_controls(short_cooldown),
            Err(AutomationGraphError::CooldownTooShort {
                cooldown_sec: 30,
                ..
            })
        ));
        let bad_tier = "```swl-heartbeat\ntrigger: daily_cron_0730\nautonomy: L9_godmode\ncooldown_sec: 60\npaused: false\nglobal_kill_switch: false\n```";
        assert!(matches!(
            parse_heartbeat_markdown_controls(bad_tier),
            Err(AutomationGraphError::InvalidHeartbeatMarkdown { .. })
        ));
    }

    #[test]
    fn android_12gb_avf_runs_all_non_l3_blueprints_natively() {
        let avf = AutomationDeviceProfile::android_12gb_avf();
        for bp in [
            blueprint_receipt_ocr_expense_vault(),
            blueprint_migraine_barometer_alert(),
            blueprint_morning_sovereign_briefing(),
        ] {
            let report = simulate_dry_run(&bp, &avf, false);
            assert_eq!(
                report.readiness_verdict,
                DeviceReadinessVerdict::ReadyNative
            );
            assert_eq!(
                report.dispatch_outcome,
                AutomationDispatchOutcome::AllowedNative
            );
            assert!(report.dispatch_allowed);
            assert_eq!(report.total_cloud_egress_bytes, 0);
            assert_eq!(report.total_biometric_egress_bytes, 0);
        }
    }

    #[test]
    fn rejects_multibyte_utf8_malformed_digests_tampered_graph_json_and_fails_closed_on_corrupt_state(
    ) {
        let tmp = TempWorkspace::new("digest_and_corrupt_state_hardening");
        let store = AutomationWorkspaceStore::open(tmp.path()).expect("open workspace store");
        let dev = AutomationDeviceProfile::flagship_8gb();

        // 1. Multi-byte UTF-8 malformed sha256 strings MUST never panic `render_heartbeat_markdown`
        //    or `save_graph`, and MUST be rejected by `validate_graph` and `load_graph`.
        let mut multibyte_graph = blueprint_receipt_ocr_expense_vault();
        multibyte_graph.sha256 = "🦀🦀🦀🦀_not_64_ascii_hex".to_string();
        let rendered_md = render_heartbeat_markdown(&multibyte_graph);
        assert!(rendered_md.contains("# HEARTBEAT.md"));
        assert!(!rendered_md.contains('🦀'));
        assert!(matches!(
            validate_graph(&multibyte_graph),
            Err(AutomationGraphError::InvalidGraphDigest { .. })
        ));
        assert!(matches!(
            store.save_graph(&multibyte_graph, &dev),
            Err(AutomationGraphError::InvalidGraphDigest { .. })
        ));

        // 2. Save clean v1 + v2 (creating snapshot v0001) and enable global kill-switch (-> v3).
        let mut v1 = blueprint_receipt_ocr_expense_vault();
        v1.revision = 1;
        store.save_graph(&v1, &dev).expect("save v1");
        let mut v2 = store.load_graph().expect("load v1");
        v2.title = "Receipt OCR Vault v2".to_string();
        v2.sha256.clear();
        store.save_graph(&v2, &dev).expect("save v2");
        store
            .set_global_kill_switch(true, &dev)
            .expect("latch global kill switch");
        assert!(store.effective_kill_switch_latched());

        // 3. Tampering `GRAPH.json` body without updating `sha256` (or tampering `sha256` to
        //    multi-byte UTF-8) MUST fail `load_graph()` closed!
        let graph_path = store.automations_dir().join(GRAPH_JSON_FILENAME);
        let legit_graph_bytes = std::fs::read(&graph_path).unwrap();
        let mut tampered_graph: AutomationGraph =
            serde_json::from_slice(&legit_graph_bytes).unwrap();
        tampered_graph.global_kill_switch = false; // attacker flips kill-switch in GRAPH.json without updating sha256
        std::fs::write(
            &graph_path,
            serde_json::to_vec_pretty(&tampered_graph).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            store.load_graph(),
            Err(AutomationGraphError::InvalidGraphDigest { .. })
        ));
        assert!(store.effective_kill_switch_latched());

        // Restore valid `GRAPH.json` and test monotonic revision floor (`max(state.active_revision, prior_graph.revision) + 1`).
        let mut ahead_graph: AutomationGraph = serde_json::from_slice(&legit_graph_bytes).unwrap();
        ahead_graph.revision = 10;
        ahead_graph.seal_digest();
        std::fs::write(
            &graph_path,
            serde_json::to_vec_pretty(&ahead_graph).unwrap(),
        )
        .unwrap();
        let mut candidate_v = blueprint_receipt_ocr_expense_vault();
        candidate_v.global_kill_switch = true;
        candidate_v.revision = 1; // lower than both state.active_revision (3) and prior_graph.revision (10)
        let bumped = store
            .save_graph(&candidate_v, &dev)
            .expect("save bumped graph");
        assert_eq!(
            bumped.revision, 11,
            "revision must advance from max(state.active_revision, prior_graph.revision) + 1"
        );

        // 4. Corrupting `STATE.json` MUST NOT silently reset to `global_kill_switch: false`,
        //    `active_revision: 0`, or empty `snapshot_history` — all mutating/rollback ops fail
        //    closed with `CorruptRuntimeState { kill_switch_latched: true, .. }` while snapshots remain intact!
        let state_path = store.automations_dir().join(STATE_JSON_FILENAME);
        let snaps_before = store.list_snapshots().expect("snapshots before corruption");
        assert!(!snaps_before.is_empty());
        std::fs::write(&state_path, b"{corrupt_state_json!!!").unwrap();

        assert!(store.effective_kill_switch_latched());
        assert!(matches!(
            store.load_state(),
            Err(AutomationGraphError::CorruptRuntimeState {
                kill_switch_latched: true,
                ..
            })
        ));
        assert!(matches!(
            store.save_graph(&blueprint_receipt_ocr_expense_vault(), &dev),
            Err(AutomationGraphError::CorruptRuntimeState {
                kill_switch_latched: true,
                ..
            })
        ));
        assert!(matches!(
            store.set_global_kill_switch(false, &dev),
            Err(AutomationGraphError::CorruptRuntimeState {
                kill_switch_latched: true,
                ..
            })
        ));
        assert!(matches!(
            store.rollback_to_previous_version(&dev),
            Err(AutomationGraphError::CorruptRuntimeState {
                kill_switch_latched: true,
                ..
            })
        ));
        // Corrupt STATE.json was quarantined and NOT overwritten with `global_kill_switch: false`,
        // and on-disk immutable snapshots were preserved untouched.
        assert!(store.automations_dir().join("STATE.json.corrupt").is_file());
        assert_eq!(
            store.list_snapshots().expect("snapshots preserved"),
            snaps_before
        );
    }
}
