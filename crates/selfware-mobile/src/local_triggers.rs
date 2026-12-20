//! Offline Local Trigger Automation Engine (`schedule_local_trigger`, Tool 22).
//!
//! Extends declarative `SwlTrigger` workflows with local device sensors and wall-clock
//! schedules **without mutating `CANONICAL_SWL_TRIGGER_TYPES` or any Micro-App's
//! `bundle.enc`**, preserving 100% LFM3-1.7B grammar compatibility and clinical
//! `layout_lock` integrity (`0 B` cloud egress).
//!
//! Rules are crash-atomically encrypted inside `<vault_root>/triggers/rules_v1.enc` via
//! `EncryptedVault::encrypt_scoped_bytes("selfware-mobile:v1:local-triggers:rules", ...)`
//! with symlink rejection (`O_NOFOLLOW`).
//!
//! Fail-closed guardrails:
//! - Strict slug validation (`^[a-z0-9_-]{1,48}$`), maximum `64` rules.
//! - Zero cloud push, webhooks, or URLs (`http://`, `https://`, `webhook`, `apns`, `fcm`)
//!   checked via `check_safe_text_for_runtime` + `classify_endpoint_privacy_tier`
//!   -> `REFUSED[airlock_egress_blocked]`.
//! - Ephemeral refusal (`is_ephemeral_only_app_id` -> `REFUSED[ephemeral_persistence_blocked]`).
//! - Elder EOB / Scam Shield HAL firewall check (`validate_elder_shield_action`).
//! - Cooldown hard-clamped to `60..=604_800` seconds; daily fire cap `1..=48`.
//! - Clinical `lock=1` apps downgrade any mutating action to `"open_app"` +
//!   `requires_user_tap: true` without touching `bundle.enc`.
//! - Quiet-hours suppression via [`UserPreferencesStore`] and active HAL verification via
//!   [`PeripheralPolicyEngine`] (never firing covertly in background for foreground-only
//!   interfaces such as `LocalGnss`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::medical_templates::{
    is_ephemeral_only_app_id, is_vision_mutation_locked_app_id, validate_elder_shield_action,
};
use crate::micro_app::{check_safe_text_for_runtime, validate_app_id};
use crate::peripherals::{
    BleUuidCatalog, GnssAccuracy, PeripheralCommand, PeripheralInterface, PeripheralPolicyEngine,
};
use crate::privacy::{classify_endpoint_privacy_tier, EndpointPrivacyTier, PrivacyMode};
use crate::user_prefs::UserPreferencesStore;
use crate::vault::{
    atomic_write_file_confined, confined_path_exists, ensure_private_dir_confined,
    read_regular_file_confined, EncryptedVault, VaultError,
};

/// AES-256-GCM Associated Authenticated Data label binding `triggers/rules_v1.enc`.
pub const LOCAL_TRIGGERS_AAD: &str = "selfware-mobile:v1:local-triggers:rules";

/// Encrypted trigger rules filename persisted under `<vault_root>/triggers/`.
pub const LOCAL_TRIGGERS_FILENAME: &str = "rules_v1.enc";

/// Schema version of [`LocalTriggerFileEnvelope`] persisted inside `rules_v1.enc`.
pub const LOCAL_TRIGGERS_SCHEMA_VERSION: u32 = 1;

const fn default_schema_v1() -> u32 {
    LOCAL_TRIGGERS_SCHEMA_VERSION
}

/// Versioned on-disk envelope for `<vault_root>/triggers/rules_v1.enc`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalTriggerFileEnvelope {
    /// Envelope schema version (`1`).
    #[serde(default = "default_schema_v1")]
    pub schema_version: u32,
    /// Persisted local trigger automation rules.
    pub rules: Vec<LocalTriggerRule>,
}

/// Maximum number of local automation rules persisted in [`LocalTriggerStore`].
pub const MAX_LOCAL_TRIGGER_RULES: usize = 64;

/// Minimum allowed cooldown between consecutive trigger fires (`60` seconds).
pub const MIN_TRIGGER_COOLDOWN_SECS: u64 = 60;

/// Maximum allowed cooldown between consecutive trigger fires (`7` days = `604_800` seconds).
pub const MAX_TRIGGER_COOLDOWN_SECS: u64 = 604_800;

/// Default cooldown when not explicitly specified (`30` minutes = `1_800` seconds).
pub const DEFAULT_TRIGGER_COOLDOWN_SECS: u64 = 1_800;

/// Maximum permitted fires per UTC day per rule (`48`).
pub const MAX_TRIGGER_FIRES_PER_DAY: u16 = 48;

/// Default daily fire cap per rule (`12`).
pub const DEFAULT_TRIGGER_FIRES_PER_DAY: u16 = 12;

/// Local geofence boundary crossing direction (strictly on-device GNSS, zero cloud geocoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeofenceTransition {
    /// Device entered the local geofence zone.
    Enter,
    /// Device exited the local geofence zone.
    Exit,
}

/// Strictly local sensor or wall-clock trigger condition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalTriggerCondition {
    /// Barometric pressure change (`delta_hpa`, e.g. `-4.0` hPa drop) within `window_minutes`.
    BarometricDelta {
        /// Pressure delta threshold in hPa (negative for drops, positive for rises).
        delta_hpa: f64,
        /// Observation window in minutes (`5..=1440`).
        window_minutes: u16,
    },
    /// Local Bluetooth Low Energy peripheral connection matching `service_uuid` or local label.
    BleConnect {
        /// BLE GATT service UUID (e.g. `"0x180D"`) or local peripheral label.
        service_uuid: String,
        /// Optional local peripheral name hint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_hint: Option<String>,
    },
    /// Local GNSS geofence crossing (`Enter` or `Exit`) for a named local zone.
    Geofence {
        /// Boundary transition direction.
        transition: GeofenceTransition,
        /// User-defined local zone label (e.g., `"home"`, `"clinic"`, `"gym"`).
        zone_label: String,
        /// Zone radius in meters (`25..=10_000`).
        radius_meters: u32,
    },
    /// Strict 5-field local wall-clock cron expression (`min hour dom month dow`).
    TimeCron {
        /// 5-field cron expression evaluated locally in UTC/wall-clock minutes.
        cron_expr: String,
    },
    /// Local device battery percentage falling at or below `below_pct`.
    BatteryThreshold {
        /// Trigger threshold percentage (`1..=99`).
        below_pct: u8,
        /// When `true`, only fires while the device is not charging.
        #[serde(default)]
        only_when_unplugged: bool,
    },
    /// Local device thermal severity reaching or exceeding `min_thermal_level` (`1..=3`).
    ThermalThreshold {
        /// Minimum thermal level (`1=Fair`, `2=Serious`, `3=Critical`).
        min_thermal_level: u8,
    },
}

impl LocalTriggerCondition {
    /// Deterministically map this trigger condition to the governing [`PeripheralInterface`].
    pub const fn required_interface(&self) -> Option<PeripheralInterface> {
        match self {
            Self::BarometricDelta { .. } => Some(PeripheralInterface::EnvironmentSensors),
            Self::BleConnect { .. } => Some(PeripheralInterface::BleGatt),
            Self::Geofence { .. } => Some(PeripheralInterface::LocalGnss),
            Self::BatteryThreshold { .. } | Self::ThermalThreshold { .. } => {
                Some(PeripheralInterface::SystemTelemetry)
            }
            Self::TimeCron { .. } => None,
        }
    }

    /// Deterministically map this trigger condition to its read-only [`PeripheralCommand`].
    pub fn required_command(&self) -> Option<PeripheralCommand> {
        match self {
            Self::BarometricDelta { .. } => Some(PeripheralCommand::ReadBarometer),
            Self::BleConnect { service_uuid, .. } => Some(PeripheralCommand::BleScan {
                service_uuids: vec![service_uuid.clone()],
                timeout_ms: 5_000,
            }),
            Self::Geofence { .. } => Some(PeripheralCommand::ReadLocalGnss {
                accuracy: GnssAccuracy::Balanced,
            }),
            Self::BatteryThreshold { .. } | Self::ThermalThreshold { .. } => {
                Some(PeripheralCommand::ReadSystemTelemetry)
            }
            Self::TimeCron { .. } => None,
        }
    }

    /// Return the canonical v4.5 wire `kind` string for this condition.
    pub const fn kind_wire_str(&self) -> &'static str {
        match self {
            Self::BarometricDelta { .. } => "barometric_delta",
            Self::BleConnect { .. } => "ble_connect",
            Self::Geofence {
                transition: GeofenceTransition::Enter,
                ..
            } => "geofence_enter",
            Self::Geofence {
                transition: GeofenceTransition::Exit,
                ..
            } => "geofence_exit",
            Self::TimeCron { .. } => "time_cron",
            Self::BatteryThreshold { .. } => "battery_threshold",
            Self::ThermalThreshold { .. } => "thermal_threshold",
        }
    }
}

fn default_target_action() -> String {
    "open_app".to_string()
}

fn default_cooldown_secs() -> u64 {
    DEFAULT_TRIGGER_COOLDOWN_SECS
}

fn default_max_fires_per_day() -> u16 {
    DEFAULT_TRIGGER_FIRES_PER_DAY
}

fn default_true() -> bool {
    true
}

/// Persisted offline local trigger rule governed by cooldown, quiet hours, and HAL grants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalTriggerRule {
    /// Stable slug matching `^[a-z0-9_-]{1,48}$`.
    pub trigger_id: String,
    /// Validated non-ephemeral Micro-App identifier (`^[a-z0-9_-]{1,48}$`).
    pub target_app_id: String,
    /// Declared `SwlAction` ID or `"open_app"` | `"notify_local"` (downgraded to `"open_app"` on clinical `lock=1`).
    #[serde(default = "default_target_action")]
    pub target_action_id: String,
    /// Local sensor or wall-clock trigger condition.
    pub condition: LocalTriggerCondition,
    /// Deterministically derived governing [`PeripheralInterface`] (`None` for `TimeCron`).
    #[serde(default)]
    pub required_interface: Option<PeripheralInterface>,
    /// Cooldown in seconds between consecutive fires (hard-clamped `60..=604_800`).
    #[serde(default = "default_cooldown_secs")]
    pub cooldown_seconds: u64,
    /// Maximum fires permitted per UTC calendar day (`1..=48`).
    #[serde(default = "default_max_fires_per_day")]
    pub max_fires_per_day: u16,
    /// When `true` (default), suppresses firing during [`UserPreferencesStore`] quiet hours.
    #[serde(default = "default_true")]
    pub respect_quiet_hours: bool,
    /// When `true`, rule is paused and will not fire until resumed.
    #[serde(default)]
    pub paused: bool,
    /// Unix epoch seconds when this rule last fired (`None` if never fired).
    #[serde(default)]
    pub last_fired_unix: Option<u64>,
    /// Number of times this rule has fired on `fires_day_index`.
    #[serde(default)]
    pub fires_today: u16,
    /// UTC epoch day index (`unix_secs / 86_400`) associated with `fires_today`.
    #[serde(default)]
    pub fires_day_index: u64,
    /// Concise human-readable description shown in the local automation list.
    pub label: String,
    /// Unix epoch seconds when this rule was created.
    #[serde(default)]
    pub created_at_unix: u64,
    /// Honest flag recording whether a mutating action on a clinical `lock=1` app was
    /// automatically downgraded to `"open_app"` + `requires_user_tap: true`.
    #[serde(default)]
    pub clinical_lock_downgraded: bool,
}

/// Incoming strictly local sensor or clock sample evaluated against [`LocalTriggerStore`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event_kind", rename_all = "snake_case")]
pub enum LocalTriggerSensorEvent {
    /// Local barometer pressure change observed over `window_minutes`.
    BarometricDelta {
        /// Observed delta in hPa (negative for drop).
        delta_hpa: f64,
        /// Measurement span in minutes.
        window_minutes: u16,
        /// Whether the app is currently in foreground.
        #[serde(default = "default_true")]
        is_foreground: bool,
    },
    /// Local BLE peripheral connected advertising `service_uuid`.
    BleConnect {
        /// Advertised BLE GATT service UUID or local label.
        service_uuid: String,
        /// Optional local peripheral name.
        #[serde(default)]
        device_hint: Option<String>,
        /// Whether the app is currently in foreground.
        #[serde(default = "default_true")]
        is_foreground: bool,
    },
    /// Local GNSS geofence transition event.
    Geofence {
        /// Boundary crossing direction.
        transition: GeofenceTransition,
        /// Local zone label.
        zone_label: String,
        /// Whether the app is currently in foreground (required by `LocalGnss`).
        #[serde(default = "default_true")]
        is_foreground: bool,
    },
    /// Local wall-clock minute tick evaluated against `TimeCron` rules.
    TimeTick {
        /// Current UTC Unix timestamp in seconds.
        unix_secs: u64,
        /// Whether the app is currently in foreground.
        #[serde(default = "default_true")]
        is_foreground: bool,
    },
    /// Local battery telemetry sample.
    BatteryLevel {
        /// Measured battery percentage (`0..=100`).
        battery_pct: u8,
        /// `true` while device is plugged in / charging.
        #[serde(default)]
        is_charging: bool,
        /// Whether the app is currently in foreground.
        #[serde(default = "default_true")]
        is_foreground: bool,
    },
    /// Local thermal state sample (`0=Nominal`, `1=Fair`, `2=Serious`, `3=Critical`).
    ThermalLevel {
        /// Measured thermal severity level (`0..=3`).
        thermal_level: u8,
        /// Whether the app is currently in foreground.
        #[serde(default = "default_true")]
        is_foreground: bool,
    },
}

impl LocalTriggerSensorEvent {
    /// Return whether the host reported foreground execution for this event.
    pub const fn is_foreground(&self) -> bool {
        match self {
            Self::BarometricDelta { is_foreground, .. }
            | Self::BleConnect { is_foreground, .. }
            | Self::Geofence { is_foreground, .. }
            | Self::TimeTick { is_foreground, .. }
            | Self::BatteryLevel { is_foreground, .. }
            | Self::ThermalLevel { is_foreground, .. } => *is_foreground,
        }
    }
}

/// Strictly local action intent emitted when a [`LocalTriggerRule`] fires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggeredActionIntent {
    /// Firing rule identifier.
    pub trigger_id: String,
    /// Target Micro-App identifier.
    pub target_app_id: String,
    /// Effective action identifier (`"open_app"` / `"notify_local"` / declared action).
    pub target_action_id: String,
    /// Concise human-readable notification/intent label.
    pub label: String,
    /// `true` whenever explicit user tap is required (always `true` for clinical `lock=1` apps).
    pub requires_user_tap: bool,
    /// `true` when the target app is a clinical `lock=1` vault whose layout remained frozen.
    pub clinical_lock_preserved: bool,
    /// Always `false` — local trigger evaluation never mutates `bundle.enc`.
    pub bundle_mutated: bool,
    /// Unix epoch seconds when the trigger fired.
    pub fired_at_unix: u64,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Honest structured receipt returned by [`LocalTriggerStore::create_rule`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerCreateReceipt {
    /// `"created"` when HAL grants are satisfied (or unneeded), or
    /// `"created_pending_peripheral_grant"` when the required peripheral grant is missing.
    pub status: String,
    /// Persisted normalized trigger rule.
    pub rule: LocalTriggerRule,
    /// `true` when the governing [`PeripheralInterface`] already has an active HAL grant
    /// (or when `required_interface` is `None`).
    pub peripheral_grant_present: bool,
    /// `true` when a mutating action targeting a clinical `lock=1` app was downgraded to `"open_app"`.
    pub clinical_lock_downgraded: bool,
    /// `true` when firing requires explicit user tap confirmation.
    pub requires_user_tap: bool,
    /// Always `false` — creating a trigger never touches `bundle.enc`.
    pub bundle_mutated: bool,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Typed fail-closed errors returned by [`LocalTriggerStore`] and trigger validators.
#[derive(Debug, Error)]
pub enum LocalTriggerError {
    /// Rule text contained a URL, webhook, or cloud push token (`APNs`/`FCM`).
    #[error("REFUSED[{policy_code}]: cloud push or URL blocked in '{field}': {reason}")]
    RefusedAirlockEgress {
        /// Canonical safety policy code (`"airlock_egress_blocked"`).
        policy_code: &'static str,
        /// Field containing the forbidden pattern.
        field: String,
        /// Detailed explanation.
        reason: String,
    },
    /// Rule attempted to attach persistent automation to an ephemeral-only app.
    #[error(
        "REFUSED[{policy_code}]: ephemeral app '{app_id}' cannot register persistent triggers"
    )]
    RefusedEphemeralApp {
        /// Canonical safety policy code (`"ephemeral_persistence_blocked"`).
        policy_code: &'static str,
        /// Rejected ephemeral app ID.
        app_id: String,
    },
    /// Elder EOB / Scam Shield HAL firewall blocked an unsafe command or URI.
    #[error("elder shield HAL firewall blocked trigger: {reason}")]
    RefusedElderShield {
        /// Firewall block explanation.
        reason: String,
    },
    /// `trigger_id` failed strict `^[a-z0-9_-]{1,48}$` validation.
    #[error("invalid trigger_id '{trigger_id}': must match ^[a-z0-9_-]{{1,48}}$")]
    InvalidSlug {
        /// Rejected identifier.
        trigger_id: String,
    },
    /// Rule parameter or condition failed bounds validation.
    #[error("invalid local trigger field '{field}': {reason}")]
    InvalidRule {
        /// Offending field name.
        field: String,
        /// Detailed validation failure.
        reason: String,
    },
    /// Store already holds the hard maximum of [`MAX_LOCAL_TRIGGER_RULES`] (`64`) rules.
    #[error("maximum of {max} local trigger rules reached")]
    MaxRulesExceeded {
        /// Hard limit (`64`).
        max: usize,
    },
    /// A rule with the same `trigger_id` already exists.
    #[error("local trigger '{trigger_id}' already exists")]
    DuplicateTriggerId {
        /// Conflicting identifier.
        trigger_id: String,
    },
    /// Requested `trigger_id` was not found in the store.
    #[error("local trigger '{trigger_id}' not found")]
    TriggerNotFound {
        /// Missing identifier.
        trigger_id: String,
    },
    /// Underlying encrypted vault persistence error.
    #[error("vault trigger storage error: {0}")]
    Vault(#[from] VaultError),
    /// JSON codec error while serializing or deserializing trigger rules.
    #[error("trigger JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
}

impl LocalTriggerError {
    /// Return the canonical `REFUSED[<code>]` safety policy code when this error is a policy refusal.
    pub const fn policy_code(&self) -> Option<&'static str> {
        match self {
            Self::RefusedAirlockEgress { policy_code, .. }
            | Self::RefusedEphemeralApp { policy_code, .. } => Some(policy_code),
            _ => None,
        }
    }
}

/// Strictly validate a `trigger_id` slug (`^[a-z0-9_-]{1,48}$`, zero path traversal).
pub fn validate_trigger_id(trigger_id: &str) -> Result<(), LocalTriggerError> {
    let valid = !trigger_id.is_empty()
        && trigger_id.len() <= 48
        && trigger_id
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
    if !valid {
        return Err(LocalTriggerError::InvalidSlug {
            trigger_id: trigger_id.to_string(),
        });
    }
    Ok(())
}

/// Fail-closed check rejecting URLs, cloud push services (`APNs`, `FCM`), webhooks,
/// and script/shell payloads inside local trigger definitions.
pub fn reject_cloud_push_or_url(field: &str, text: &str) -> Result<(), LocalTriggerError> {
    let lower = text.to_ascii_lowercase();
    const CLOUD_PUSH_PATTERNS: &[(&str, &str)] = &[
        (
            "http://",
            "HTTP URL callbacks are forbidden in offline local triggers",
        ),
        (
            "https://",
            "HTTPS URL callbacks are forbidden in offline local triggers",
        ),
        (
            "ws://",
            "WebSocket URLs are forbidden in offline local triggers",
        ),
        (
            "wss://",
            "WebSocket URLs are forbidden in offline local triggers",
        ),
        ("ftp://", "FTP URLs are forbidden in offline local triggers"),
        (
            "webhook",
            "webhooks are forbidden in offline local triggers",
        ),
        (
            "apns",
            "Apple Push Notification Service (APNs) cloud push is forbidden",
        ),
        (
            "fcm",
            "Firebase Cloud Messaging (FCM) cloud push is forbidden",
        ),
        (
            "firebase",
            "Firebase cloud push is forbidden in offline local triggers",
        ),
        ("push_url", "remote push URLs are forbidden"),
        ("callback_url", "remote callback URLs are forbidden"),
        ("ntfy.sh", "cloud notification relays are forbidden"),
        ("pushover", "cloud push relays are forbidden"),
    ];
    for &(pat, reason) in CLOUD_PUSH_PATTERNS {
        if lower.contains(pat) {
            return Err(LocalTriggerError::RefusedAirlockEgress {
                policy_code: "airlock_egress_blocked",
                field: field.to_string(),
                reason: reason.to_string(),
            });
        }
    }

    // Check any URL-like token with `classify_endpoint_privacy_tier` as defense-in-depth.
    for token in text.split_whitespace() {
        if token.contains("://") {
            let tier = classify_endpoint_privacy_tier(token);
            let tier_note = match tier {
                EndpointPrivacyTier::ExternalCloud => "external cloud endpoint",
                EndpointPrivacyTier::HuggingFaceHub => "remote hub endpoint",
                EndpointPrivacyTier::PrivateLanCompute => "network LAN endpoint",
                EndpointPrivacyTier::SovereignLoopback => "loopback network endpoint",
            };
            return Err(LocalTriggerError::RefusedAirlockEgress {
                policy_code: "airlock_egress_blocked",
                field: field.to_string(),
                reason: format!("network URI ({tier_note}) is forbidden in offline local triggers"),
            });
        }
    }

    check_safe_text_for_runtime(field, text, PrivacyMode::SovereignDeviceOnly).map_err(|e| {
        LocalTriggerError::RefusedAirlockEgress {
            policy_code: "airlock_egress_blocked",
            field: field.to_string(),
            reason: e.to_string(),
        }
    })?;
    Ok(())
}

/// Strictly validate a 5-field local wall-clock cron expression (`min hour dom month dow`).
pub fn validate_local_cron_expr(cron_expr: &str) -> Result<(), LocalTriggerError> {
    let trimmed = cron_expr.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(LocalTriggerError::InvalidRule {
            field: "cron_expr".to_string(),
            reason: "cron_expr must be 1..=64 ASCII bytes".to_string(),
        });
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'*' | b'/' | b'-' | b','))
    {
        return Err(LocalTriggerError::InvalidRule {
            field: "cron_expr".to_string(),
            reason: "cron_expr contains disallowed characters".to_string(),
        });
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() != 5 {
        return Err(LocalTriggerError::InvalidRule {
            field: "cron_expr".to_string(),
            reason: format!("expected exactly 5 cron fields, got {}", parts.len()),
        });
    }
    let ranges: [(u8, u8, &str); 5] = [
        (0, 59, "minute"),
        (0, 23, "hour"),
        (1, 31, "day_of_month"),
        (1, 12, "month"),
        (0, 7, "day_of_week"),
    ];
    for (part, (min_v, max_v, label)) in parts.iter().zip(ranges.iter()) {
        validate_cron_field(part, *min_v, *max_v, label)?;
    }
    Ok(())
}

/// Return `true` when UTC time `unix_secs` matches the validated 5-field `cron_expr`.
pub fn cron_matches_unix(cron_expr: &str, unix_secs: u64) -> bool {
    if validate_local_cron_expr(cron_expr).is_err() {
        return false;
    }
    let parts: Vec<&str> = cron_expr.split_whitespace().collect();
    let (_, month, day, dow, hour, minute) = utc_components_from_unix(unix_secs);
    cron_field_matches(parts[0], minute, 0, 59, false)
        && cron_field_matches(parts[1], hour, 0, 23, false)
        && cron_field_matches(parts[2], day, 1, 31, false)
        && cron_field_matches(parts[3], month, 1, 12, false)
        && cron_field_matches(parts[4], dow, 0, 7, true)
}

#[derive(Clone)]
struct BoundTriggerVault {
    root_dir: std::path::PathBuf,
    key: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for BoundTriggerVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoundTriggerVault")
            .field("root_dir", &self.root_dir)
            .field("key", &"<redacted-zeroizing-32B>")
            .finish()
    }
}

/// Durable cumulative fire telemetry persisted per `trigger_id` inside `triggers/rules_v1.enc`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTriggerFireStats {
    /// Monotonic cumulative fire count across the lifetime of the trigger rule (survives UTC day rollovers and restarts).
    #[serde(default)]
    pub fire_count: u64,
    /// Unix epoch milliseconds when this rule last fired (`None` if never fired).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fired_ms: Option<u64>,
}

/// Encrypted local trigger automation store persisted at `<vault_root>/triggers/rules_v1.enc`.
#[derive(Debug, Clone, Default)]
pub struct LocalTriggerStore {
    rules: Vec<LocalTriggerRule>,
    fire_stats: std::collections::BTreeMap<String, LocalTriggerFireStats>,
    bound_vault: Option<BoundTriggerVault>,
}

impl PartialEq for LocalTriggerStore {
    fn eq(&self, other: &Self) -> bool {
        self.rules == other.rules && self.fire_stats == other.fire_stats
    }
}

fn validate_and_normalize_rule_fields(
    rule: &mut LocalTriggerRule,
) -> Result<(bool, bool), LocalTriggerError> {
    validate_trigger_id(&rule.trigger_id)?;

    // Ephemeral refusal & target_app_id validation.
    if is_ephemeral_only_app_id(&rule.target_app_id) {
        return Err(LocalTriggerError::RefusedEphemeralApp {
            policy_code: "ephemeral_persistence_blocked",
            app_id: rule.target_app_id.clone(),
        });
    }
    validate_app_id(&rule.target_app_id).map_err(|e| LocalTriggerError::InvalidRule {
        field: "target_app_id".to_string(),
        reason: e.to_string(),
    })?;

    // Action ID & label safety checks (zero URLs / webhooks / APNs / FCM).
    if rule.target_action_id.trim().is_empty() {
        rule.target_action_id = default_target_action();
    }
    reject_cloud_push_or_url("target_action_id", &rule.target_action_id)?;
    let action_id_valid = rule.target_action_id.len() <= 64
        && rule
            .target_action_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !action_id_valid {
        return Err(LocalTriggerError::InvalidRule {
            field: "target_action_id".to_string(),
            reason: "target_action_id must match [a-zA-Z0-9_-]{1,64}".to_string(),
        });
    }

    let label_trimmed = rule.label.trim().to_string();
    if label_trimmed.is_empty() || label_trimmed.chars().count() > 160 {
        return Err(LocalTriggerError::InvalidRule {
            field: "label".to_string(),
            reason: "label must be 1..=160 characters".to_string(),
        });
    }
    // Elder EOB / Scam Shield HAL firewall sweep runs before generic URI screening so
    // `tel:` / `sms:` / `open_webview` report `RefusedElderShield` explicitly.
    if rule.target_app_id == "elder_eob_scam_shield" {
        validate_elder_shield_action(Some(&rule.target_action_id), &label_trimmed).map_err(
            |e| LocalTriggerError::RefusedElderShield {
                reason: e.to_string(),
            },
        )?;
        validate_elder_shield_condition(&rule.condition)?;
    }
    reject_cloud_push_or_url("label", &label_trimmed)?;
    rule.label = label_trimmed;

    // Validate condition specifics & canonicalize BLE UUID when applicable.
    validate_and_normalize_condition(&mut rule.condition)?;

    // Clinical `lock=1` preservation: never mutate `bundle.enc`; downgrade non-passive actions.
    let is_clinical_locked = is_vision_mutation_locked_app_id(&rule.target_app_id);
    let mut downgraded = false;
    if is_clinical_locked
        && rule.target_action_id != "open_app"
        && rule.target_action_id != "notify_local"
    {
        rule.target_action_id = "open_app".to_string();
        downgraded = true;
    }
    rule.clinical_lock_downgraded = rule.clinical_lock_downgraded || downgraded;

    // Unconditionally recompute deterministic HAL mapping & hard bounds so legacy or migrated
    // rules with `required_interface: None` can never bypass `peripherals.check_access`.
    rule.required_interface = rule.condition.required_interface();
    rule.cooldown_seconds = rule
        .cooldown_seconds
        .clamp(MIN_TRIGGER_COOLDOWN_SECS, MAX_TRIGGER_COOLDOWN_SECS);
    rule.max_fires_per_day = rule.max_fires_per_day.clamp(1, MAX_TRIGGER_FIRES_PER_DAY);

    Ok((is_clinical_locked, downgraded))
}

impl LocalTriggerStore {
    /// Create a fresh empty in-memory [`LocalTriggerStore`].
    pub fn new() -> Self {
        Self::default()
    }

    fn bind_vault(&mut self, vault: &EncryptedVault) {
        if !vault.is_key_zeroized() {
            self.bound_vault = Some(BoundTriggerVault {
                root_dir: vault.root_dir().to_path_buf(),
                key: Zeroizing::new(*vault.vault_key_bytes()),
            });
        }
    }

    /// Load encrypted trigger rules from `<vault_root>/triggers/rules_v1.enc`, returning an
    /// empty store cleanly if absent (zero disk writes on absence).
    pub fn load_or_default(vault: &EncryptedVault) -> Result<Self, LocalTriggerError> {
        let mut empty = Self::new();
        empty.bind_vault(vault);
        let path = triggers_file_path(vault);
        if !confined_path_exists(vault.root_dir(), &path)? {
            return Ok(empty);
        }
        let raw = read_regular_file_confined(vault.root_dir(), &path)?;
        let plaintext = Zeroizing::new(vault.decrypt_scoped_bytes(
            LOCAL_TRIGGERS_AAD,
            &raw,
            LOCAL_TRIGGERS_FILENAME,
        )?);
        let value: serde_json::Value = serde_json::from_slice(&plaintext)?;
        let raw_stats_from_json = extract_persisted_fire_stats(&value);
        let mut rules: Vec<LocalTriggerRule> = match value {
            serde_json::Value::Array(_) => serde_json::from_value(value)?,
            serde_json::Value::Object(ref map) => {
                if let Some(ver_val) = map.get("schema_version") {
                    let Some(ver_u64) = ver_val.as_u64() else {
                        return Err(VaultError::TamperDetected {
                            artifact: LOCAL_TRIGGERS_FILENAME.to_string(),
                            reason: "invalid non-integer schema_version field".to_string(),
                        }
                        .into());
                    };
                    if ver_u64 == 0 {
                        return Err(VaultError::TamperDetected {
                            artifact: LOCAL_TRIGGERS_FILENAME.to_string(),
                            reason: "local trigger envelope schema_version must be >= 1"
                                .to_string(),
                        }
                        .into());
                    }
                    if ver_u64 > u64::from(LOCAL_TRIGGERS_SCHEMA_VERSION) {
                        return Err(VaultError::DowngradeUnsupported {
                            artifact: LOCAL_TRIGGERS_FILENAME.to_string(),
                            found_version: u32::try_from(ver_u64).unwrap_or(u32::MAX),
                            max_supported: LOCAL_TRIGGERS_SCHEMA_VERSION,
                        }
                        .into());
                    }
                }
                let env: LocalTriggerFileEnvelope = serde_json::from_value(value)?;
                env.rules
            }
            other => serde_json::from_value::<LocalTriggerFileEnvelope>(other)?.rules,
        };
        if rules.len() > MAX_LOCAL_TRIGGER_RULES {
            return Err(LocalTriggerError::MaxRulesExceeded {
                max: MAX_LOCAL_TRIGGER_RULES,
            });
        }
        let mut seen_ids = std::collections::HashSet::with_capacity(rules.len());
        let mut fire_stats = std::collections::BTreeMap::new();
        for rule in &mut rules {
            let _ = validate_and_normalize_rule_fields(rule)?;
            if !seen_ids.insert(rule.trigger_id.clone()) {
                return Err(LocalTriggerError::DuplicateTriggerId {
                    trigger_id: rule.trigger_id.clone(),
                });
            }
            let fallback_count =
                u64::from(rule.fires_today).max(u64::from(rule.last_fired_unix.is_some()));
            let fallback_ms = rule.last_fired_unix.map(|u| u.saturating_mul(1_000));
            let merged = match raw_stats_from_json.get(&rule.trigger_id) {
                Some(persisted) => {
                    let last_ms = persisted.last_fired_ms.or(fallback_ms);
                    if rule.last_fired_unix.is_none() {
                        rule.last_fired_unix = last_ms.map(|ms| ms / 1_000);
                    }
                    LocalTriggerFireStats {
                        fire_count: persisted.fire_count.max(fallback_count),
                        last_fired_ms: last_ms,
                    }
                }
                None => LocalTriggerFireStats {
                    fire_count: fallback_count,
                    last_fired_ms: fallback_ms,
                },
            };
            fire_stats.insert(rule.trigger_id.clone(), merged);
        }
        let mut store = Self {
            rules,
            fire_stats,
            bound_vault: None,
        };
        store.bind_vault(vault);
        Ok(store)
    }

    /// Inspect all currently registered local trigger rules (read-only).
    pub fn list(&self) -> &[LocalTriggerRule] {
        &self.rules
    }

    /// Look up a single trigger rule by `trigger_id` (read-only).
    pub fn get(&self, trigger_id: &str) -> Option<&LocalTriggerRule> {
        self.rules.iter().find(|r| r.trigger_id == trigger_id)
    }

    /// Return the durable cumulative `fire_count` for `trigger_id` (`None` if rule does not exist).
    pub fn fire_count(&self, trigger_id: &str) -> Option<u64> {
        let rule = self.get(trigger_id)?;
        let fallback = u64::from(rule.fires_today).max(u64::from(rule.last_fired_unix.is_some()));
        Some(
            self.fire_stats
                .get(trigger_id)
                .map_or(fallback, |s| s.fire_count.max(fallback)),
        )
    }

    /// Return the durable `last_fired_ms` timestamp (Unix milliseconds) for `trigger_id`
    /// (`None` if rule does not exist or has never fired).
    pub fn last_fired_ms(&self, trigger_id: &str) -> Option<u64> {
        let rule = self.get(trigger_id)?;
        self.fire_stats
            .get(trigger_id)
            .and_then(|s| s.last_fired_ms)
            .or_else(|| rule.last_fired_unix.map(|u| u.saturating_mul(1_000)))
    }

    /// Inspect durable [`LocalTriggerFireStats`] (`fire_count` and `last_fired_ms`) for `trigger_id`.
    pub fn fire_stats(&self, trigger_id: &str) -> Option<LocalTriggerFireStats> {
        let _ = self.get(trigger_id)?;
        Some(LocalTriggerFireStats {
            fire_count: self.fire_count(trigger_id).unwrap_or(0),
            last_fired_ms: self.last_fired_ms(trigger_id),
        })
    }

    /// Serialize a single [`LocalTriggerRule`] enriched with durable `fire_count` and `last_fired_ms`.
    pub fn rule_with_fire_stats_json(&self, rule: &LocalTriggerRule) -> serde_json::Value {
        let stats = self
            .fire_stats(&rule.trigger_id)
            .unwrap_or_else(|| LocalTriggerFireStats {
                fire_count: u64::from(rule.fires_today)
                    .max(u64::from(rule.last_fired_unix.is_some())),
                last_fired_ms: rule.last_fired_unix.map(|u| u.saturating_mul(1_000)),
            });
        serialize_rule_with_stats(rule, &stats)
    }

    /// Serialize all registered trigger rules enriched with durable `fire_count` and `last_fired_ms`.
    pub fn list_with_fire_stats_json(&self) -> Vec<serde_json::Value> {
        self.rules
            .iter()
            .map(|r| self.rule_with_fire_stats_json(r))
            .collect()
    }

    /// Validate, normalize, and crash-atomically persist a new [`LocalTriggerRule`].
    ///
    /// Never mutates any Micro-App's `bundle.enc`. On clinical `lock=1` apps, mutating
    /// actions are downgraded to `"open_app"` with `requires_user_tap: true`.
    pub fn create_rule(
        &mut self,
        vault: &EncryptedVault,
        peripherals: &PeripheralPolicyEngine,
        mut rule: LocalTriggerRule,
        now_unix: u64,
    ) -> Result<TriggerCreateReceipt, LocalTriggerError> {
        if self.rules.len() >= MAX_LOCAL_TRIGGER_RULES {
            return Err(LocalTriggerError::MaxRulesExceeded {
                max: MAX_LOCAL_TRIGGER_RULES,
            });
        }
        validate_trigger_id(&rule.trigger_id)?;
        if self.rules.iter().any(|r| r.trigger_id == rule.trigger_id) {
            return Err(LocalTriggerError::DuplicateTriggerId {
                trigger_id: rule.trigger_id,
            });
        }

        rule.clinical_lock_downgraded = false;
        let (is_clinical_locked, downgraded) = validate_and_normalize_rule_fields(&mut rule)?;
        rule.clinical_lock_downgraded = downgraded;
        rule.last_fired_unix = None;
        rule.fires_today = 0;
        rule.fires_day_index = now_unix / 86_400;
        rule.created_at_unix = now_unix;

        let now_ms = now_unix.saturating_mul(1_000);
        let peripheral_grant_present = match rule.required_interface {
            None => true,
            Some(iface) => {
                !peripherals.is_interface_disabled_for(Some(&rule.target_app_id), iface)
                    && peripherals.has_active_grant(&rule.target_app_id, iface, now_ms)
            }
        };

        let mut candidate = self.rules.clone();
        let mut candidate_stats = self.fire_stats.clone();
        candidate_stats.insert(
            rule.trigger_id.clone(),
            LocalTriggerFireStats {
                fire_count: 0,
                last_fired_ms: None,
            },
        );
        candidate.push(rule.clone());
        persist_rules(vault, &candidate, &candidate_stats)?;
        self.rules = candidate;
        self.fire_stats = candidate_stats;
        self.bind_vault(vault);

        let status = if peripheral_grant_present {
            "created"
        } else {
            "created_pending_peripheral_grant"
        };

        Ok(TriggerCreateReceipt {
            status: status.to_string(),
            rule,
            peripheral_grant_present,
            clinical_lock_downgraded: downgraded,
            requires_user_tap: is_clinical_locked || downgraded,
            bundle_mutated: false,
            cloud_egress_bytes: 0,
        })
    }

    /// Pause an existing trigger rule and persist atomically to `vault`.
    pub fn pause_rule(
        &mut self,
        vault: &EncryptedVault,
        trigger_id: &str,
    ) -> Result<LocalTriggerRule, LocalTriggerError> {
        validate_trigger_id(trigger_id)?;
        let mut candidate = self.rules.clone();
        let rule = candidate
            .iter_mut()
            .find(|r| r.trigger_id == trigger_id)
            .ok_or_else(|| LocalTriggerError::TriggerNotFound {
                trigger_id: trigger_id.to_string(),
            })?;
        rule.paused = true;
        let updated = rule.clone();
        persist_rules(vault, &candidate, &self.fire_stats)?;
        self.rules = candidate;
        self.bind_vault(vault);
        Ok(updated)
    }

    /// Resume a paused trigger rule and persist atomically to `vault`.
    pub fn resume_rule(
        &mut self,
        vault: &EncryptedVault,
        trigger_id: &str,
    ) -> Result<LocalTriggerRule, LocalTriggerError> {
        validate_trigger_id(trigger_id)?;
        let mut candidate = self.rules.clone();
        let rule = candidate
            .iter_mut()
            .find(|r| r.trigger_id == trigger_id)
            .ok_or_else(|| LocalTriggerError::TriggerNotFound {
                trigger_id: trigger_id.to_string(),
            })?;
        rule.paused = false;
        let updated = rule.clone();
        persist_rules(vault, &candidate, &self.fire_stats)?;
        self.rules = candidate;
        self.bind_vault(vault);
        Ok(updated)
    }

    /// Delete an existing trigger rule and persist atomically to `vault`.
    pub fn delete_rule(
        &mut self,
        vault: &EncryptedVault,
        trigger_id: &str,
    ) -> Result<LocalTriggerRule, LocalTriggerError> {
        validate_trigger_id(trigger_id)?;
        let mut candidate = self.rules.clone();
        let Some(pos) = candidate.iter().position(|r| r.trigger_id == trigger_id) else {
            return Err(LocalTriggerError::TriggerNotFound {
                trigger_id: trigger_id.to_string(),
            });
        };
        let removed = candidate.remove(pos);
        let mut candidate_stats = self.fire_stats.clone();
        candidate_stats.remove(trigger_id);
        persist_rules(vault, &candidate, &candidate_stats)?;
        self.rules = candidate;
        self.fire_stats = candidate_stats;
        self.bind_vault(vault);
        Ok(removed)
    }

    fn evaluate_rules_stage(
        candidate_rules: &mut [LocalTriggerRule],
        candidate_stats: &mut std::collections::BTreeMap<String, LocalTriggerFireStats>,
        event: &LocalTriggerSensorEvent,
        prefs: &UserPreferencesStore,
        peripherals: &mut PeripheralPolicyEngine,
        now_ms: u64,
    ) -> Vec<TriggeredActionIntent> {
        let mut intents = Vec::new();
        let now_unix = now_ms / 1_000;
        let day_idx = now_unix / 86_400;
        let in_quiet_hours = prefs.is_in_quiet_hours_unix(now_unix);
        let is_foreground = event.is_foreground();

        for rule in candidate_rules {
            if rule.paused {
                continue;
            }
            if rule.respect_quiet_hours && in_quiet_hours {
                continue;
            }
            if let Some(last) = rule.last_fired_unix {
                if now_unix.saturating_sub(last) < rule.cooldown_seconds {
                    continue;
                }
            }
            let effective_fires_today = if rule.fires_day_index == day_idx {
                rule.fires_today
            } else {
                0
            };
            if effective_fires_today >= rule.max_fires_per_day {
                continue;
            }

            if !condition_matches_event(&rule.condition, event) {
                continue;
            }

            // Always derive HAL policy requirement from condition (even if `rule.required_interface`
            // was left `None` on an in-memory struct) before consulting `peripherals.check_access`.
            let required_iface = rule
                .condition
                .required_interface()
                .or(rule.required_interface);
            rule.required_interface = required_iface;
            if let Some(iface) = required_iface {
                if iface.requires_foreground() && !is_foreground {
                    continue;
                }
                let ble_service_opt = match (&rule.condition, event) {
                    (
                        LocalTriggerCondition::BleConnect { service_uuid, .. },
                        LocalTriggerSensorEvent::BleConnect {
                            service_uuid: ev_uuid,
                            ..
                        },
                    ) => {
                        if BleUuidCatalog::canonicalize(ev_uuid).is_some() {
                            Some(ev_uuid.as_str())
                        } else if BleUuidCatalog::canonicalize(service_uuid).is_some() {
                            Some(service_uuid.as_str())
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if peripherals
                    .check_access(
                        &rule.target_app_id,
                        iface,
                        now_ms,
                        is_foreground,
                        ble_service_opt,
                        None,
                    )
                    .is_err()
                {
                    continue;
                }
            }

            let is_locked = is_vision_mutation_locked_app_id(&rule.target_app_id);
            let effective_action = if is_locked
                && rule.target_action_id != "open_app"
                && rule.target_action_id != "notify_local"
            {
                "open_app".to_string()
            } else {
                rule.target_action_id.clone()
            };

            rule.last_fired_unix = Some(now_unix);
            rule.fires_day_index = day_idx;
            rule.fires_today = effective_fires_today.saturating_add(1);
            let entry = candidate_stats.entry(rule.trigger_id.clone()).or_default();
            entry.fire_count = entry.fire_count.saturating_add(1);
            entry.last_fired_ms = Some(now_ms);

            intents.push(TriggeredActionIntent {
                trigger_id: rule.trigger_id.clone(),
                target_app_id: rule.target_app_id.clone(),
                target_action_id: effective_action,
                label: rule.label.clone(),
                requires_user_tap: is_locked || rule.clinical_lock_downgraded,
                clinical_lock_preserved: is_locked,
                bundle_mutated: false,
                fired_at_unix: now_unix,
                cloud_egress_bytes: 0,
            });
        }

        intents
    }

    /// Evaluate an incoming local sensor/clock event against all active rules, enforcing:
    /// 1. `paused == false`
    /// 2. Quiet-hours suppression via `prefs`
    /// 3. Bounded cooldown (`cooldown_seconds`) and UTC daily fire cap (`max_fires_per_day`)
    /// 4. Condition match
    /// 5. Active [`PeripheralPolicyEngine`] grant (and foreground requirement for covert-risk HALs)
    /// 6. Clinical `lock=1` read-only / user-tap preservation (`bundle_mutated: false`)
    /// 7. Crash-atomic persistence of updated `fire_count`, `last_fired_ms`, `last_fired_unix`, and
    ///    `fires_today` counters to the bound vault so process restarts or reloads cannot lose telemetry
    ///    or bypass cooldown / daily rate caps.
    pub fn evaluate_sensor_event(
        &mut self,
        event: &LocalTriggerSensorEvent,
        prefs: &UserPreferencesStore,
        peripherals: &mut PeripheralPolicyEngine,
        now_unix: u64,
    ) -> Vec<TriggeredActionIntent> {
        self.evaluate_sensor_event_at_ms(event, prefs, peripherals, now_unix.saturating_mul(1_000))
    }

    /// Evaluate an incoming local sensor/clock event using an explicit millisecond timestamp
    /// (`now_ms`), persisting `fire_count` and `last_fired_ms` durably across reloads.
    pub fn evaluate_sensor_event_at_ms(
        &mut self,
        event: &LocalTriggerSensorEvent,
        prefs: &UserPreferencesStore,
        peripherals: &mut PeripheralPolicyEngine,
        now_ms: u64,
    ) -> Vec<TriggeredActionIntent> {
        let mut candidate = self.rules.clone();
        let mut candidate_stats = self.fire_stats.clone();
        let intents = Self::evaluate_rules_stage(
            &mut candidate,
            &mut candidate_stats,
            event,
            prefs,
            peripherals,
            now_ms,
        );
        if intents.is_empty() {
            return intents;
        }
        if let Some(bound) = &self.bound_vault {
            let Ok(vault) = EncryptedVault::open_with_zeroizing_key(
                &bound.root_dir,
                Zeroizing::new(*bound.key),
            ) else {
                return Vec::new();
            };
            if persist_rules(&vault, &candidate, &candidate_stats).is_err() {
                return Vec::new();
            }
        }
        self.rules = candidate;
        self.fire_stats = candidate_stats;
        intents
    }

    /// Evaluate an incoming local sensor/clock event and crash-atomically persist updated
    /// cooldown, `fire_count`, `last_fired_ms`, and daily fire-counter state directly against `vault`.
    pub fn evaluate_sensor_event_and_persist(
        &mut self,
        vault: &EncryptedVault,
        event: &LocalTriggerSensorEvent,
        prefs: &UserPreferencesStore,
        peripherals: &mut PeripheralPolicyEngine,
        now_unix: u64,
    ) -> Result<Vec<TriggeredActionIntent>, LocalTriggerError> {
        self.evaluate_sensor_event_and_persist_at_ms(
            vault,
            event,
            prefs,
            peripherals,
            now_unix.saturating_mul(1_000),
        )
    }

    /// Evaluate an incoming local sensor/clock event at `now_ms` (Unix milliseconds) and
    /// crash-atomically persist updated `fire_count`, `last_fired_ms`, and cooldown state to `vault`.
    pub fn evaluate_sensor_event_and_persist_at_ms(
        &mut self,
        vault: &EncryptedVault,
        event: &LocalTriggerSensorEvent,
        prefs: &UserPreferencesStore,
        peripherals: &mut PeripheralPolicyEngine,
        now_ms: u64,
    ) -> Result<Vec<TriggeredActionIntent>, LocalTriggerError> {
        self.bind_vault(vault);
        let mut candidate = self.rules.clone();
        let mut candidate_stats = self.fire_stats.clone();
        let intents = Self::evaluate_rules_stage(
            &mut candidate,
            &mut candidate_stats,
            event,
            prefs,
            peripherals,
            now_ms,
        );
        if !intents.is_empty() {
            persist_rules(vault, &candidate, &candidate_stats)?;
            self.rules = candidate;
            self.fire_stats = candidate_stats;
        }
        Ok(intents)
    }

    /// Persist the current in-memory trigger rules (including updated `fire_count` and `last_fired_ms`) atomically.
    pub fn persist(&self, vault: &EncryptedVault) -> Result<(), LocalTriggerError> {
        persist_rules(vault, &self.rules, &self.fire_stats)
    }

    /// Clear all in-memory rules without writing to disk (used after cryptographic vault wipe).
    pub fn clear_in_memory(&mut self) {
        self.rules.clear();
        self.fire_stats.clear();
        self.bound_vault = None;
    }
}

fn validate_and_normalize_condition(
    condition: &mut LocalTriggerCondition,
) -> Result<(), LocalTriggerError> {
    match condition {
        LocalTriggerCondition::BarometricDelta {
            delta_hpa,
            window_minutes,
        } => {
            if !delta_hpa.is_finite() || delta_hpa.abs() < 0.5 || delta_hpa.abs() > 100.0 {
                return Err(LocalTriggerError::InvalidRule {
                    field: "delta_hpa".to_string(),
                    reason: "barometric delta_hpa must be finite with |delta| in 0.5..=100.0 hPa"
                        .to_string(),
                });
            }
            if !(5..=1_440).contains(window_minutes) {
                return Err(LocalTriggerError::InvalidRule {
                    field: "window_minutes".to_string(),
                    reason: "window_minutes must be within 5..=1440".to_string(),
                });
            }
        }
        LocalTriggerCondition::BleConnect {
            service_uuid,
            device_hint,
        } => {
            let trimmed = service_uuid.trim().to_string();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return Err(LocalTriggerError::InvalidRule {
                    field: "ble_service_uuid".to_string(),
                    reason: "service_uuid must be 1..=64 characters".to_string(),
                });
            }
            reject_cloud_push_or_url("ble_service_uuid", &trimmed)?;
            if let Some(canon) = BleUuidCatalog::canonicalize(&trimmed) {
                *service_uuid = canon;
            } else if trimmed.starts_with("0x") || trimmed.starts_with("0X") || trimmed.len() == 36
            {
                return Err(LocalTriggerError::InvalidRule {
                    field: "ble_service_uuid".to_string(),
                    reason: format!("malformed BLE GATT service UUID '{trimmed}'"),
                });
            } else if !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
            {
                return Err(LocalTriggerError::InvalidRule {
                    field: "ble_service_uuid".to_string(),
                    reason: "local BLE peripheral label contains disallowed characters".to_string(),
                });
            } else {
                *service_uuid = trimmed;
            }

            if let Some(hint) = device_hint.as_mut() {
                let h = hint.trim().to_string();
                reject_cloud_push_or_url("device_hint", &h)?;
                if h.len() > 64 {
                    return Err(LocalTriggerError::InvalidRule {
                        field: "device_hint".to_string(),
                        reason: "device_hint must be <= 64 characters".to_string(),
                    });
                }
                *hint = h;
            }
        }
        LocalTriggerCondition::Geofence {
            zone_label,
            radius_meters,
            ..
        } => {
            let trimmed = zone_label.trim().to_string();
            if trimmed.is_empty() || trimmed.len() > 48 {
                return Err(LocalTriggerError::InvalidRule {
                    field: "geofence_label".to_string(),
                    reason: "geofence zone_label must be 1..=48 characters".to_string(),
                });
            }
            reject_cloud_push_or_url("geofence_label", &trimmed)?;
            if !(25..=10_000).contains(radius_meters) {
                return Err(LocalTriggerError::InvalidRule {
                    field: "radius_meters".to_string(),
                    reason: "geofence radius_meters must be within 25..=10000".to_string(),
                });
            }
            *zone_label = trimmed;
        }
        LocalTriggerCondition::TimeCron { cron_expr } => {
            reject_cloud_push_or_url("cron_expr", cron_expr)?;
            validate_local_cron_expr(cron_expr)?;
            *cron_expr = cron_expr.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        LocalTriggerCondition::BatteryThreshold { below_pct, .. } => {
            if !(1..=99).contains(below_pct) {
                return Err(LocalTriggerError::InvalidRule {
                    field: "below_pct".to_string(),
                    reason: "battery threshold below_pct must be within 1..=99".to_string(),
                });
            }
        }
        LocalTriggerCondition::ThermalThreshold { min_thermal_level } => {
            if !(1..=3).contains(min_thermal_level) {
                return Err(LocalTriggerError::InvalidRule {
                    field: "min_thermal_level".to_string(),
                    reason: "min_thermal_level must be within 1..=3".to_string(),
                });
            }
        }
    }
    Ok(())
}

fn validate_elder_shield_condition(
    condition: &LocalTriggerCondition,
) -> Result<(), LocalTriggerError> {
    match condition {
        LocalTriggerCondition::BleConnect {
            service_uuid,
            device_hint,
        } => {
            validate_elder_shield_action(None, service_uuid).map_err(|e| {
                LocalTriggerError::RefusedElderShield {
                    reason: e.to_string(),
                }
            })?;
            if let Some(hint) = device_hint {
                validate_elder_shield_action(None, hint).map_err(|e| {
                    LocalTriggerError::RefusedElderShield {
                        reason: e.to_string(),
                    }
                })?;
            }
        }
        LocalTriggerCondition::Geofence { zone_label, .. } => {
            validate_elder_shield_action(None, zone_label).map_err(|e| {
                LocalTriggerError::RefusedElderShield {
                    reason: e.to_string(),
                }
            })?;
        }
        LocalTriggerCondition::TimeCron { cron_expr } => {
            validate_elder_shield_action(None, cron_expr).map_err(|e| {
                LocalTriggerError::RefusedElderShield {
                    reason: e.to_string(),
                }
            })?;
        }
        LocalTriggerCondition::BarometricDelta { .. }
        | LocalTriggerCondition::BatteryThreshold { .. }
        | LocalTriggerCondition::ThermalThreshold { .. } => {}
    }
    Ok(())
}

fn condition_matches_event(
    condition: &LocalTriggerCondition,
    event: &LocalTriggerSensorEvent,
) -> bool {
    match (condition, event) {
        (
            LocalTriggerCondition::BarometricDelta {
                delta_hpa: rule_delta,
                window_minutes: rule_win,
            },
            LocalTriggerSensorEvent::BarometricDelta {
                delta_hpa: ev_delta,
                window_minutes: ev_win,
                ..
            },
        ) => {
            if !ev_delta.is_finite() || *ev_win > *rule_win {
                return false;
            }
            if *rule_delta < 0.0 {
                *ev_delta <= *rule_delta
            } else {
                *ev_delta >= *rule_delta
            }
        }
        (
            LocalTriggerCondition::BleConnect {
                service_uuid: rule_svc,
                device_hint: rule_hint,
            },
            LocalTriggerSensorEvent::BleConnect {
                service_uuid: ev_svc,
                device_hint: ev_hint,
                ..
            },
        ) => {
            let uuid_match = match (
                BleUuidCatalog::canonicalize(rule_svc),
                BleUuidCatalog::canonicalize(ev_svc),
            ) {
                (Some(a), Some(b)) => a == b,
                _ => rule_svc.trim().eq_ignore_ascii_case(ev_svc.trim()),
            };
            if !uuid_match {
                return false;
            }
            if let Some(expected_hint) = rule_hint.as_deref().filter(|s| !s.is_empty()) {
                ev_hint.as_deref().is_some_and(|actual| {
                    actual
                        .to_ascii_lowercase()
                        .contains(&expected_hint.to_ascii_lowercase())
                })
            } else {
                true
            }
        }
        (
            LocalTriggerCondition::Geofence {
                transition: rule_tr,
                zone_label: rule_zone,
                ..
            },
            LocalTriggerSensorEvent::Geofence {
                transition: ev_tr,
                zone_label: ev_zone,
                ..
            },
        ) => rule_tr == ev_tr && rule_zone.trim().eq_ignore_ascii_case(ev_zone.trim()),
        (
            LocalTriggerCondition::TimeCron { cron_expr },
            LocalTriggerSensorEvent::TimeTick { unix_secs, .. },
        ) => cron_matches_unix(cron_expr, *unix_secs),
        (
            LocalTriggerCondition::BatteryThreshold {
                below_pct,
                only_when_unplugged,
            },
            LocalTriggerSensorEvent::BatteryLevel {
                battery_pct,
                is_charging,
                ..
            },
        ) => *battery_pct <= *below_pct && (!*only_when_unplugged || !*is_charging),
        (
            LocalTriggerCondition::ThermalThreshold { min_thermal_level },
            LocalTriggerSensorEvent::ThermalLevel { thermal_level, .. },
        ) => *thermal_level >= *min_thermal_level,
        _ => false,
    }
}

fn validate_cron_field(
    field: &str,
    min_v: u8,
    max_v: u8,
    label: &str,
) -> Result<(), LocalTriggerError> {
    if field.is_empty() {
        return Err(LocalTriggerError::InvalidRule {
            field: "cron_expr".to_string(),
            reason: format!("empty cron {label} field"),
        });
    }
    for item in field.split(',') {
        if item.is_empty() {
            return Err(LocalTriggerError::InvalidRule {
                field: "cron_expr".to_string(),
                reason: format!("empty list element in cron {label} field"),
            });
        }
        let (base, step_opt) = match item.split_once('/') {
            Some((b, s)) => {
                let step: u8 = s.parse().map_err(|_| LocalTriggerError::InvalidRule {
                    field: "cron_expr".to_string(),
                    reason: format!("invalid step '{s}' in cron {label}"),
                })?;
                if step == 0 || step > max_v.saturating_sub(min_v).saturating_add(1) {
                    return Err(LocalTriggerError::InvalidRule {
                        field: "cron_expr".to_string(),
                        reason: format!("out-of-range step '{step}' in cron {label}"),
                    });
                }
                (b, Some(step))
            }
            None => (item, None),
        };
        if base == "*" {
            let _ = step_opt;
            continue;
        }
        if let Some((start_s, end_s)) = base.split_once('-') {
            let start: u8 = start_s
                .parse()
                .map_err(|_| LocalTriggerError::InvalidRule {
                    field: "cron_expr".to_string(),
                    reason: format!("invalid range start '{start_s}' in cron {label}"),
                })?;
            let end: u8 = end_s.parse().map_err(|_| LocalTriggerError::InvalidRule {
                field: "cron_expr".to_string(),
                reason: format!("invalid range end '{end_s}' in cron {label}"),
            })?;
            if start < min_v || end > max_v || start > end {
                return Err(LocalTriggerError::InvalidRule {
                    field: "cron_expr".to_string(),
                    reason: format!(
                        "range {start}-{end} outside {min_v}..={max_v} in cron {label}"
                    ),
                });
            }
        } else {
            let val: u8 = base.parse().map_err(|_| LocalTriggerError::InvalidRule {
                field: "cron_expr".to_string(),
                reason: format!("invalid value '{base}' in cron {label}"),
            })?;
            if val < min_v || val > max_v {
                return Err(LocalTriggerError::InvalidRule {
                    field: "cron_expr".to_string(),
                    reason: format!("value {val} outside {min_v}..={max_v} in cron {label}"),
                });
            }
        }
    }
    Ok(())
}

fn cron_field_matches(field: &str, value: u8, min_v: u8, max_v: u8, is_dow: bool) -> bool {
    for item in field.split(',') {
        let (base, step) = match item.split_once('/') {
            Some((b, s)) => match s.parse::<u8>() {
                Ok(st) if st > 0 => (b, st),
                _ => continue,
            },
            None => (item, 1u8),
        };
        let (range_start, range_end) = if base == "*" {
            (min_v, max_v)
        } else if let Some((s, e)) = base.split_once('-') {
            match (s.parse::<u8>(), e.parse::<u8>()) {
                (Ok(a), Ok(b)) => (a, b),
                _ => continue,
            }
        } else {
            match base.parse::<u8>() {
                Ok(v) => {
                    if step == 1 {
                        let norm = if is_dow && v == 7 { 0 } else { v };
                        if value == norm {
                            return true;
                        }
                        continue;
                    }
                    (v, max_v)
                }
                Err(_) => continue,
            }
        };

        let check_val = |candidate: u8| -> bool {
            if candidate < range_start || candidate > range_end {
                return false;
            }
            (candidate - range_start).is_multiple_of(step)
        };
        if check_val(value) || (is_dow && value == 0 && check_val(7)) {
            return true;
        }
    }
    false
}

/// Decompose UTC Unix seconds into `(year, month 1..=12, day 1..=31, dow 0=Sun..=6=Sat, hour, minute)`.
fn utc_components_from_unix(unix_secs: u64) -> (i64, u8, u8, u8, u8, u8) {
    let days_since_epoch = (unix_secs / 86_400) as i64;
    let secs_in_day = unix_secs % 86_400;
    let hour = (secs_in_day / 3_600) as u8;
    let minute = ((secs_in_day % 3_600) / 60) as u8;
    // 1970-01-01 was Thursday (dow = 4).
    let dow = ((days_since_epoch + 4).rem_euclid(7)) as u8;

    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u8, d as u8, dow, hour, minute)
}

fn triggers_file_path(vault: &EncryptedVault) -> PathBuf {
    vault
        .root_dir()
        .join("triggers")
        .join(LOCAL_TRIGGERS_FILENAME)
}

fn serialize_rule_with_stats(
    rule: &LocalTriggerRule,
    stats: &LocalTriggerFireStats,
) -> serde_json::Value {
    let mut val = serde_json::to_value(rule).unwrap_or(serde_json::Value::Null);
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "fire_count".to_string(),
            serde_json::json!(stats.fire_count),
        );
        obj.insert(
            "last_fired_ms".to_string(),
            serde_json::json!(stats.last_fired_ms),
        );
    }
    val
}

fn extract_persisted_fire_stats(
    value: &serde_json::Value,
) -> std::collections::BTreeMap<String, LocalTriggerFireStats> {
    let mut out = std::collections::BTreeMap::new();
    let extract_from_rules_array =
        |arr: &[serde_json::Value],
         map: &mut std::collections::BTreeMap<String, LocalTriggerFireStats>| {
            for item in arr {
                let Some(tid) = item.get("trigger_id").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                let fc = item.get("fire_count").and_then(serde_json::Value::as_u64);
                let lms = item
                    .get("last_fired_ms")
                    .and_then(serde_json::Value::as_u64);
                if fc.is_some() || lms.is_some() {
                    let entry = map.entry(tid.to_string()).or_default();
                    if let Some(c) = fc {
                        entry.fire_count = entry.fire_count.max(c);
                    }
                    if let Some(ms) = lms {
                        entry.last_fired_ms = Some(entry.last_fired_ms.map_or(ms, |p| p.max(ms)));
                    }
                }
            }
        };

    match value {
        serde_json::Value::Array(arr) => {
            extract_from_rules_array(arr, &mut out);
        }
        serde_json::Value::Object(obj) => {
            if let Some(serde_json::Value::Array(arr)) = obj.get("rules") {
                extract_from_rules_array(arr, &mut out);
            }
            if let Some(serde_json::Value::Object(stats_map)) = obj.get("fire_stats") {
                for (tid, raw_stat) in stats_map {
                    if let Ok(parsed) =
                        serde_json::from_value::<LocalTriggerFireStats>(raw_stat.clone())
                    {
                        let entry = out.entry(tid.clone()).or_default();
                        entry.fire_count = entry.fire_count.max(parsed.fire_count);
                        if let Some(ms) = parsed.last_fired_ms {
                            entry.last_fired_ms =
                                Some(entry.last_fired_ms.map_or(ms, |p| p.max(ms)));
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn persist_rules(
    vault: &EncryptedVault,
    rules: &[LocalTriggerRule],
    fire_stats: &std::collections::BTreeMap<String, LocalTriggerFireStats>,
) -> Result<(), LocalTriggerError> {
    let dir = vault.root_dir().join("triggers");
    ensure_private_dir_confined(vault.root_dir(), &dir)?;
    let mut normalized_stats = std::collections::BTreeMap::new();
    let mut rules_json = Vec::with_capacity(rules.len());
    for rule in rules {
        let fallback_count =
            u64::from(rule.fires_today).max(u64::from(rule.last_fired_unix.is_some()));
        let fallback_ms = rule.last_fired_unix.map(|u| u.saturating_mul(1_000));
        let effective = match fire_stats.get(&rule.trigger_id) {
            Some(s) => LocalTriggerFireStats {
                fire_count: s.fire_count.max(fallback_count),
                last_fired_ms: s.last_fired_ms.or(fallback_ms),
            },
            None => LocalTriggerFireStats {
                fire_count: fallback_count,
                last_fired_ms: fallback_ms,
            },
        };
        rules_json.push(serialize_rule_with_stats(rule, &effective));
        normalized_stats.insert(rule.trigger_id.clone(), effective);
    }
    let envelope = serde_json::json!({
        "schema_version": LOCAL_TRIGGERS_SCHEMA_VERSION,
        "rules": rules_json,
        "fire_stats": normalized_stats,
    });
    let plaintext = Zeroizing::new(serde_json::to_vec(&envelope)?);
    let ciphertext = vault.encrypt_scoped_bytes(LOCAL_TRIGGERS_AAD, &plaintext)?;
    atomic_write_file_confined(vault.root_dir(), &triggers_file_path(vault), &ciphertext)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peripherals::{GrantScope, PeripheralGrant};
    use rand::Rng;
    use std::fs;

    struct TriggersTempDir(PathBuf);

    impl TriggersTempDir {
        fn new(label: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_triggers_test_{label}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("mkdir");
            Self(path)
        }
    }

    impl Drop for TriggersTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample_baro_rule(id: &str, app_id: &str, action_id: &str) -> LocalTriggerRule {
        LocalTriggerRule {
            trigger_id: id.to_string(),
            target_app_id: app_id.to_string(),
            target_action_id: action_id.to_string(),
            condition: LocalTriggerCondition::BarometricDelta {
                delta_hpa: -4.0,
                window_minutes: 180,
            },
            required_interface: None,
            cooldown_seconds: 15, // intentionally below 60 to test clamping
            max_fires_per_day: 12,
            respect_quiet_hours: true,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Barometric pressure drop alert".to_string(),
            created_at_unix: 0,
            clinical_lock_downgraded: false,
        }
    }

    #[test]
    fn create_pause_resume_delete_roundtrip_and_cooldown_clamp() {
        let dir = TriggersTempDir::new("crud");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let mut peripherals = PeripheralPolicyEngine::new();
        let mut store = LocalTriggerStore::load_or_default(&vault).expect("load default");
        let now_unix = 1_796_040_000u64;

        // Without grant -> honestly reports `created_pending_peripheral_grant`.
        let receipt = store
            .create_rule(
                &vault,
                &peripherals,
                sample_baro_rule("baro_migraine", "migraine_baro_log", "open_app"),
                now_unix,
            )
            .expect("create rule");
        assert_eq!(receipt.status, "created_pending_peripheral_grant");
        assert!(!receipt.peripheral_grant_present);
        assert_eq!(receipt.rule.cooldown_seconds, MIN_TRIGGER_COOLDOWN_SECS);
        assert_eq!(
            receipt.rule.required_interface,
            Some(PeripheralInterface::EnvironmentSensors)
        );
        assert!(!receipt.bundle_mutated);
        assert_eq!(receipt.cloud_egress_bytes, 0);

        // Reload from AES-256-GCM file and verify encrypted at rest.
        let raw_blob = fs::read(
            vault
                .root_dir()
                .join("triggers")
                .join(LOCAL_TRIGGERS_FILENAME),
        )
        .expect("read rules_v1.enc");
        assert_eq!(&raw_blob[..4], b"SWMV");
        assert!(!String::from_utf8_lossy(&raw_blob).contains("baro_migraine"));

        let reloaded = LocalTriggerStore::load_or_default(&vault).expect("reload");
        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.list()[0].trigger_id, "baro_migraine");

        // Pause -> Resume -> Delete.
        let paused = store.pause_rule(&vault, "baro_migraine").expect("pause");
        assert!(paused.paused);
        let resumed = store.resume_rule(&vault, "baro_migraine").expect("resume");
        assert!(!resumed.paused);
        let deleted = store.delete_rule(&vault, "baro_migraine").expect("delete");
        assert_eq!(deleted.trigger_id, "baro_migraine");
        assert!(store.list().is_empty());

        // Grant HAL permission and verify honest `"created"` status.
        peripherals
            .authorize(PeripheralGrant {
                app_id: "migraine_baro_log".to_string(),
                interface: PeripheralInterface::EnvironmentSensors,
                scope: GrantScope::PinnedMicroApp { max_ttl_secs: 3600 },
                granted_at_ms: now_unix * 1_000,
                expires_at_ms: None,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
                user_confirmed: true,
            })
            .expect("authorize env sensors");
        let receipt_granted = store
            .create_rule(
                &vault,
                &peripherals,
                sample_baro_rule("baro_migraine_2", "migraine_baro_log", "open_app"),
                now_unix,
            )
            .expect("create with grant");
        assert_eq!(receipt_granted.status, "created");
        assert!(receipt_granted.peripheral_grant_present);
    }

    #[test]
    fn clinical_lock_downgrades_mutating_action_and_rejects_urls_and_ephemeral() {
        let dir = TriggersTempDir::new("guardrails");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let peripherals = PeripheralPolicyEngine::new();
        let mut store = LocalTriggerStore::new();
        let now_unix = 1_796_040_000u64;

        // Clinical lock=1 app with mutating action -> downgraded to `open_app` + `requires_user_tap: true`.
        let receipt = store
            .create_rule(
                &vault,
                &peripherals,
                sample_baro_rule("poly_check", "polypharmacy_slate", "delete_dose"),
                now_unix,
            )
            .expect("create locked app rule");
        assert_eq!(receipt.rule.target_action_id, "open_app");
        assert!(receipt.clinical_lock_downgraded);
        assert!(receipt.requires_user_tap);
        assert!(!receipt.bundle_mutated);

        // Ephemeral app refused fail-closed.
        let eph_err = store
            .create_rule(
                &vault,
                &peripherals,
                sample_baro_rule("eph_rule", "burnable_confidant", "open_app"),
                now_unix,
            )
            .expect_err("ephemeral must fail");
        assert_eq!(eph_err.policy_code(), Some("ephemeral_persistence_blocked"));

        // Cloud URL / webhook / APNs / FCM refused fail-closed.
        for bad_label in [
            "Notify https://evil.example/hook",
            "Trigger webhook on drop",
            "Send APNs silent push",
            "Relay via FCM topic",
        ] {
            let mut bad = sample_baro_rule("bad_url", "travel_offline_kit", "open_app");
            bad.label = bad_label.to_string();
            let err = store
                .create_rule(&vault, &peripherals, bad, now_unix)
                .expect_err("cloud push/url must be rejected");
            assert_eq!(err.policy_code(), Some("airlock_egress_blocked"));
        }

        // Elder EOB / Scam Shield HAL firewall check.
        let mut elder_bad = sample_baro_rule("elder_bad", "elder_eob_scam_shield", "open_webview");
        elder_bad.label = "Dial tel:5551234 immediately".to_string();
        assert!(matches!(
            store.create_rule(&vault, &peripherals, elder_bad, now_unix),
            Err(LocalTriggerError::RefusedElderShield { .. })
        ));
    }

    #[test]
    fn evaluate_enforces_quiet_hours_cooldown_hal_grants_and_foreground() {
        let dir = TriggersTempDir::new("eval");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let mut peripherals = PeripheralPolicyEngine::new();
        let mut prefs = UserPreferencesStore::new();
        prefs
            .set(&vault, "quiet_hours", "22:00-06:00")
            .expect("set quiet hours");

        // 2026-12-01 12:00:00 UTC (outside quiet hours).
        let noon_unix = 1_796_126_400u64;
        // 2026-12-01 23:00:00 UTC (inside quiet hours).
        let night_unix = noon_unix + 11 * 3_600;

        peripherals
            .authorize(PeripheralGrant {
                app_id: "travel_offline_kit".to_string(),
                interface: PeripheralInterface::LocalGnss,
                scope: GrantScope::PinnedMicroApp {
                    max_ttl_secs: 86_400,
                },
                granted_at_ms: noon_unix * 1_000,
                expires_at_ms: None,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
                user_confirmed: true,
            })
            .expect("grant gnss");

        let mut store = LocalTriggerStore::new();
        let geo_rule = LocalTriggerRule {
            trigger_id: "geo_clinic".to_string(),
            target_app_id: "travel_offline_kit".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::Geofence {
                transition: GeofenceTransition::Enter,
                zone_label: "clinic".to_string(),
                radius_meters: 150,
            },
            required_interface: None,
            cooldown_seconds: 300,
            max_fires_per_day: 2,
            respect_quiet_hours: true,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Open Travel Kit at clinic".to_string(),
            created_at_unix: 0,
            clinical_lock_downgraded: false,
        };
        store
            .create_rule(&vault, &peripherals, geo_rule, noon_unix)
            .expect("create geo");

        // Background event for LocalGnss (requires_foreground == true) MUST NOT fire covertly!
        let bg_ev = LocalTriggerSensorEvent::Geofence {
            transition: GeofenceTransition::Enter,
            zone_label: "clinic".to_string(),
            is_foreground: false,
        };
        assert!(store
            .evaluate_sensor_event(&bg_ev, &prefs, &mut peripherals, noon_unix)
            .is_empty());

        // Quiet hours MUST suppress firing even in foreground!
        let fg_ev = LocalTriggerSensorEvent::Geofence {
            transition: GeofenceTransition::Enter,
            zone_label: "clinic".to_string(),
            is_foreground: true,
        };
        assert!(store
            .evaluate_sensor_event(&fg_ev, &prefs, &mut peripherals, night_unix)
            .is_empty());

        // Daytime foreground event fires cleanly!
        let fired = store.evaluate_sensor_event(&fg_ev, &prefs, &mut peripherals, noon_unix);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].trigger_id, "geo_clinic");
        assert_eq!(fired[0].cloud_egress_bytes, 0);

        // Second event within 300s cooldown is suppressed.
        assert!(store
            .evaluate_sensor_event(&fg_ev, &prefs, &mut peripherals, noon_unix + 120)
            .is_empty());

        // After cooldown elapses -> fires 2nd time; 3rd time same day hits max_fires_per_day (2).
        assert_eq!(
            store
                .evaluate_sensor_event(&fg_ev, &prefs, &mut peripherals, noon_unix + 305)
                .len(),
            1
        );
        assert!(store
            .evaluate_sensor_event(&fg_ev, &prefs, &mut peripherals, noon_unix + 700)
            .is_empty());
    }

    #[test]
    fn cron_validation_and_matching_works_strictly_locally() {
        assert!(validate_local_cron_expr("30 8 * * 1-5").is_ok());
        assert!(validate_local_cron_expr("*/15 * * * *").is_ok());
        assert!(validate_local_cron_expr("60 8 * * *").is_err());
        assert!(validate_local_cron_expr("0 8 * *").is_err());
        assert!(validate_local_cron_expr("0 8 * * * ; rm -rf /").is_err());

        // 1970-01-01 08:30:00 UTC was Thursday (dow = 4).
        let thu_0830 = 8 * 3_600 + 30 * 60;
        assert!(cron_matches_unix("30 8 * * 1-5", thu_0830));
        assert!(!cron_matches_unix("31 8 * * 1-5", thu_0830));
    }

    #[test]
    fn triggers_legacy_bare_array_read_envelope_write_and_downgrade_rejection() {
        let dir = TriggersTempDir::new("schema_envelope");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");

        let legacy_rule = LocalTriggerRule {
            trigger_id: "legacy_cron".to_string(),
            target_app_id: "symptom_tracker".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::TimeCron {
                cron_expr: "0 8 * * *".to_string(),
            },
            required_interface: None,
            cooldown_seconds: 1800,
            max_fires_per_day: 6,
            respect_quiet_hours: true,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Legacy rule".to_string(),
            created_at_unix: 1_700_000_000,
            clinical_lock_downgraded: false,
        };

        // Write legacy bare JSON array directly.
        vault
            .write_scoped_encrypted_bytes(
                &std::path::Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME),
                LOCAL_TRIGGERS_AAD,
                &serde_json::to_vec(&vec![legacy_rule]).unwrap(),
            )
            .unwrap();

        let mut loaded = LocalTriggerStore::load_or_default(&vault).expect("read legacy array");
        assert_eq!(loaded.list().len(), 1);
        assert_eq!(loaded.list()[0].trigger_id, "legacy_cron");

        // Writing via store emits LocalTriggerFileEnvelope with schema_version = 1.
        loaded
            .pause_rule(&vault, "legacy_cron")
            .expect("pause persists envelope");
        let plain = vault
            .read_scoped_encrypted_bytes(
                &std::path::Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME),
                LOCAL_TRIGGERS_AAD,
            )
            .unwrap()
            .unwrap();
        let env: LocalTriggerFileEnvelope = serde_json::from_slice(&plain).unwrap();
        assert_eq!(env.schema_version, LOCAL_TRIGGERS_SCHEMA_VERSION);
        assert_eq!(env.rules.len(), 1);
        assert!(env.rules[0].paused);

        // Future envelope schema_version -> DowngradeUnsupported before rule deserialization.
        vault
            .write_scoped_encrypted_bytes(
                &std::path::Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME),
                LOCAL_TRIGGERS_AAD,
                br#"{"schema_version": 99, "rules": [{"future": true}]}"#,
            )
            .unwrap();
        assert!(matches!(
            LocalTriggerStore::load_or_default(&vault),
            Err(LocalTriggerError::Vault(VaultError::DowngradeUnsupported {
                found_version: 99,
                max_supported: LOCAL_TRIGGERS_SCHEMA_VERSION,
                ..
            }))
        ));
    }

    #[test]
    fn load_or_default_recomputes_required_interface_and_rejects_unvalidated_rules() {
        let dir = TriggersTempDir::new("load_hal_and_validation");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let triggers_rel = std::path::Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME);

        // 1. Legacy bare-array Geofence rule serialized with `"required_interface": null`.
        let legacy_geo = LocalTriggerRule {
            trigger_id: "legacy_geo_null_hal".to_string(),
            target_app_id: "travel_kit".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::Geofence {
                transition: GeofenceTransition::Enter,
                zone_label: "clinic".to_string(),
                radius_meters: 250,
            },
            required_interface: None,
            cooldown_seconds: 300,
            max_fires_per_day: 2,
            respect_quiet_hours: false,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Legacy clinic geofence".to_string(),
            created_at_unix: 1_700_000_000,
            clinical_lock_downgraded: false,
        };
        vault
            .write_scoped_encrypted_bytes(
                &triggers_rel,
                LOCAL_TRIGGERS_AAD,
                &serde_json::to_vec(&vec![legacy_geo]).unwrap(),
            )
            .unwrap();

        let mut loaded = LocalTriggerStore::load_or_default(&vault).expect("load legacy geofence");
        assert_eq!(
            loaded.list()[0].required_interface,
            Some(PeripheralInterface::LocalGnss),
            "load_or_default must unconditionally recompute required_interface"
        );

        // Without an active LocalGnss peripheral grant, evaluate_sensor_event MUST deny firing!
        let prefs = UserPreferencesStore::new();
        let mut ungranted_peripherals = PeripheralPolicyEngine::new();
        let fg_ev = LocalTriggerSensorEvent::Geofence {
            transition: GeofenceTransition::Enter,
            zone_label: "clinic".to_string(),
            is_foreground: true,
        };
        assert!(
            loaded
                .evaluate_sensor_event(&fg_ev, &prefs, &mut ungranted_peripherals, 1_700_000_500)
                .is_empty(),
            "migrated Geofence rule with null required_interface must not bypass peripherals.check_access"
        );

        // 2. Malformed URL in label or invalid cron expression in persisted JSON must fail load_or_default.
        let mut bad_url_rule = loaded.list()[0].clone();
        bad_url_rule.label = "Webhook https://evil.invalid/hook".to_string();
        vault
            .write_scoped_encrypted_bytes(
                &triggers_rel,
                LOCAL_TRIGGERS_AAD,
                &serde_json::to_vec(&vec![bad_url_rule]).unwrap(),
            )
            .unwrap();
        assert!(LocalTriggerStore::load_or_default(&vault).is_err());

        let bad_cron_rule = LocalTriggerRule {
            trigger_id: "bad_cron".to_string(),
            target_app_id: "symptom_tracker".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::TimeCron {
                cron_expr: "99 8 * * *".to_string(),
            },
            required_interface: None,
            cooldown_seconds: 300,
            max_fires_per_day: 2,
            respect_quiet_hours: false,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Bad cron".to_string(),
            created_at_unix: 1_700_000_000,
            clinical_lock_downgraded: false,
        };
        vault
            .write_scoped_encrypted_bytes(
                &triggers_rel,
                LOCAL_TRIGGERS_AAD,
                &serde_json::to_vec(&vec![bad_cron_rule]).unwrap(),
            )
            .unwrap();
        assert!(LocalTriggerStore::load_or_default(&vault).is_err());
    }

    #[test]
    fn evaluate_sensor_event_persists_cooldown_and_daily_fire_counters_across_reloads() {
        let dir = TriggersTempDir::new("persisted_fire_counters");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let prefs = UserPreferencesStore::new();

        let mut peripherals = PeripheralPolicyEngine::new();
        let t0 = 1_700_050_800u64;
        let thu_0830 = 86_400 * 19_680 + 8 * 3_600 + 30 * 60;

        let mut store = LocalTriggerStore::load_or_default(&vault).expect("initial store");
        let cron_rule = LocalTriggerRule {
            trigger_id: "durable_cap".to_string(),
            target_app_id: "symptom_tracker".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::TimeCron {
                cron_expr: "* * * * *".to_string(),
            },
            required_interface: None,
            cooldown_seconds: 300,
            max_fires_per_day: 2,
            respect_quiet_hours: false,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Durable counter rule".to_string(),
            created_at_unix: t0,
            clinical_lock_downgraded: false,
        };
        store
            .create_rule(&vault, &peripherals, cron_rule, thu_0830)
            .expect("create rule");

        // Fire #1 at `thu_0830`.
        let ev1 = LocalTriggerSensorEvent::TimeTick {
            unix_secs: thu_0830,
            is_foreground: true,
        };
        assert_eq!(
            store
                .evaluate_sensor_event(&ev1, &prefs, &mut peripherals, thu_0830)
                .len(),
            1
        );

        // Simulate process restart: reload fresh `LocalTriggerStore` from disk!
        let mut reloaded_after_1 =
            LocalTriggerStore::load_or_default(&vault).expect("reload after fire 1");
        assert_eq!(
            reloaded_after_1.get("durable_cap").unwrap().last_fired_unix,
            Some(thu_0830)
        );
        assert_eq!(reloaded_after_1.get("durable_cap").unwrap().fires_today, 1);

        // Within 300s cooldown (+120s), even after process restart, firing MUST be suppressed!
        let ev_cooldown = LocalTriggerSensorEvent::TimeTick {
            unix_secs: thu_0830 + 120,
            is_foreground: true,
        };
        assert!(
            reloaded_after_1
                .evaluate_sensor_event(&ev_cooldown, &prefs, &mut peripherals, thu_0830 + 120)
                .is_empty(),
            "reloaded store must enforce persisted cooldown_seconds"
        );

        // After cooldown (+360s), Fire #2 succeeds and hits max_fires_per_day == 2.
        let ev2 = LocalTriggerSensorEvent::TimeTick {
            unix_secs: thu_0830 + 360,
            is_foreground: true,
        };
        assert_eq!(
            reloaded_after_1
                .evaluate_sensor_event(&ev2, &prefs, &mut peripherals, thu_0830 + 360)
                .len(),
            1
        );

        // Simulate second process restart: reload again and verify 3rd fire same day is blocked!
        let mut reloaded_after_2 =
            LocalTriggerStore::load_or_default(&vault).expect("reload after fire 2");
        assert_eq!(reloaded_after_2.get("durable_cap").unwrap().fires_today, 2);
        let ev3 = LocalTriggerSensorEvent::TimeTick {
            unix_secs: thu_0830 + 900,
            is_foreground: true,
        };
        assert!(
            reloaded_after_2
                .evaluate_sensor_event(&ev3, &prefs, &mut peripherals, thu_0830 + 900)
                .is_empty(),
            "reloaded store must enforce persisted max_fires_per_day cap"
        );
    }

    #[test]
    fn trigger_fire_count_and_last_fired_ms_persist_durably_across_save_pause_resume_and_reload() {
        let dir = TriggersTempDir::new("persisted_fire_count_and_ms");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let prefs = UserPreferencesStore::new();
        let mut peripherals = PeripheralPolicyEngine::new();

        let day1_base_unix = 86_400 * 19_680 + 9 * 3_600;
        let mut store = LocalTriggerStore::load_or_default(&vault).expect("initial store");
        let cron_rule = LocalTriggerRule {
            trigger_id: "lifetime_fire_counter".to_string(),
            target_app_id: "symptom_tracker".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::TimeCron {
                cron_expr: "* * * * *".to_string(),
            },
            required_interface: None,
            cooldown_seconds: 120,
            max_fires_per_day: 5,
            respect_quiet_hours: false,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Durable lifetime fire_count rule".to_string(),
            created_at_unix: day1_base_unix,
            clinical_lock_downgraded: false,
        };
        store
            .create_rule(&vault, &peripherals, cron_rule, day1_base_unix)
            .expect("create rule");
        assert_eq!(store.fire_count("lifetime_fire_counter"), Some(0));
        assert_eq!(store.last_fired_ms("lifetime_fire_counter"), None);

        // Fire #1 on Day 1 with sub-second millisecond precision (+432 ms).
        let fire1_ms = day1_base_unix * 1_000 + 432;
        let ev1 = LocalTriggerSensorEvent::TimeTick {
            unix_secs: day1_base_unix,
            is_foreground: true,
        };
        assert_eq!(
            store
                .evaluate_sensor_event_at_ms(&ev1, &prefs, &mut peripherals, fire1_ms)
                .len(),
            1
        );
        assert_eq!(store.fire_count("lifetime_fire_counter"), Some(1));
        assert_eq!(store.last_fired_ms("lifetime_fire_counter"), Some(fire1_ms));

        // Fire #2 on Day 1 (+180s + 789 ms).
        let fire2_unix = day1_base_unix + 180;
        let fire2_ms = fire2_unix * 1_000 + 789;
        let ev2 = LocalTriggerSensorEvent::TimeTick {
            unix_secs: fire2_unix,
            is_foreground: true,
        };
        assert_eq!(
            store
                .evaluate_sensor_event_at_ms(&ev2, &prefs, &mut peripherals, fire2_ms)
                .len(),
            1
        );
        assert_eq!(store.fire_count("lifetime_fire_counter"), Some(2));
        assert_eq!(store.last_fired_ms("lifetime_fire_counter"), Some(fire2_ms));

        // Pause -> Resume -> Reload from disk: fire_count and exact last_fired_ms MUST survive!
        store
            .pause_rule(&vault, "lifetime_fire_counter")
            .expect("pause");
        store
            .resume_rule(&vault, "lifetime_fire_counter")
            .expect("resume");
        let mut reloaded_day1 =
            LocalTriggerStore::load_or_default(&vault).expect("reload after pause/resume");
        assert_eq!(reloaded_day1.fire_count("lifetime_fire_counter"), Some(2));
        assert_eq!(
            reloaded_day1.last_fired_ms("lifetime_fire_counter"),
            Some(fire2_ms)
        );

        // Advance to Day 2 (+86,400s): `fires_today` resets to 1 on the new UTC day, while
        // cumulative `fire_count` advances monotonically from 2 -> 3 and persists across reload!
        let day2_unix = day1_base_unix + 86_400;
        let fire3_ms = day2_unix * 1_000 + 915;
        let ev3 = LocalTriggerSensorEvent::TimeTick {
            unix_secs: day2_unix,
            is_foreground: true,
        };
        assert_eq!(
            reloaded_day1
                .evaluate_sensor_event_and_persist_at_ms(
                    &vault,
                    &ev3,
                    &prefs,
                    &mut peripherals,
                    fire3_ms
                )
                .expect("fire on day 2")
                .len(),
            1
        );

        let reloaded_day2 = LocalTriggerStore::load_or_default(&vault).expect("reload on day 2");
        assert_eq!(
            reloaded_day2
                .get("lifetime_fire_counter")
                .unwrap()
                .fires_today,
            1
        );
        assert_eq!(reloaded_day2.fire_count("lifetime_fire_counter"), Some(3));
        assert_eq!(
            reloaded_day2.last_fired_ms("lifetime_fire_counter"),
            Some(fire3_ms)
        );
        let enriched = reloaded_day2.list_with_fire_stats_json();
        assert_eq!(enriched.len(), 1);
        assert_eq!(enriched[0]["fire_count"], 3);
        assert_eq!(enriched[0]["last_fired_ms"], fire3_ms);
    }
}
