//! Declarative Self-Building Micro-App Schema & SWL Guardrails.
//!
//! Designed for App Store Guideline 2.5.2 and Google Play compliance:
//! - Micro-Apps are 100% declarative JSON + SWL workflow bundles rendered by
//!   pre-compiled 120 Hz native SwiftUI / Jetpack Compose widgets.
//! - ZERO downloaded native binaries, ZERO JavaScript / `eval`, ZERO WebViews,
//!   and ZERO external URL callbacks under `PrivacyMode::SovereignDeviceOnly`.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::layout::{AppLayoutTemplate, ResponsiveColumns, ResponsiveSpan};
use crate::peripherals::PeripheralInterface;
use crate::privacy::{classify_endpoint_privacy_tier, EndpointPrivacyTier, PrivacyMode};

/// Maximum permitted nesting depth for a declarative [`UiNode`] tree.
pub const MAX_UI_TREE_DEPTH: usize = 12;

/// Maximum permitted total node count for a declarative [`UiNode`] tree.
pub const MAX_UI_NODE_COUNT: usize = 256;

/// Maximum permitted byte length of an `app_id`.
pub const MAX_APP_ID_LEN: usize = 48;

/// Single canonical source-of-truth list of all 11 top-level [`MicroAppBundle`] JSON keys.
pub const CANONICAL_MICRO_APP_ROOT_KEYS: &[&str; 11] = &[
    "id",
    "title",
    "version",
    "description",
    "accent_hex",
    "swl_workflow",
    "ui_tree",
    "created_by_model",
    "kv_precision",
    "layout_template",
    "ambient_curve",
];

/// Single canonical source-of-truth list of all 28 native 120 Hz [`UiNode`] variants
/// (27 prompt-surface [`crate::grammar::ALLOWED_UI_NODE_TYPES`] widgets plus responsive `"Grid"`).
pub const CANONICAL_UI_NODE_TYPES: &[&str; 28] = &[
    "VStack",
    "HStack",
    "Grid",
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

/// Single canonical source-of-truth list of all 10 local-only [`SwlAction`] variants.
pub const CANONICAL_SWL_ACTION_TYPES: &[&str; 10] = &[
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

/// Single canonical source-of-truth list of all 3 [`SwlTrigger`] variants.
pub const CANONICAL_SWL_TRIGGER_TYPES: &[&str; 3] = &["VoicePhrase", "ButtonTap", "DailyReminder"];

/// Single canonical source-of-truth list of all 7 [`GuardrailCheck`] variants.
pub const CANONICAL_GUARDRAIL_CHECK_TYPES: &[&str; 7] = &[
    "RequireNonEmptyField",
    "MaxFieldLength",
    "NumericRange",
    "ForbidNetworkEgress",
    "RequireLocalStorageOnly",
    "MaxRecordsPerCollection",
    "NoTimeOverlap",
];

/// Single canonical source-of-truth list of the 7 scalar [`SummaryOp`] variants
/// (the 8th variant is `{"percent_of_goal":{"goal":N}}`).
pub const CANONICAL_SUMMARY_OPS: &[&str; 7] =
    &["count", "sum", "average", "min", "max", "latest", "streak"];

/// Maximum allowed JSON nesting depth in action dispatch payloads and input values (`P2 #10a`).
pub const MAX_ACTION_JSON_DEPTH: usize = 16;

/// Maximum allowed input field count in an action dispatch or nested JSON object (`P2 #10a`).
pub const MAX_ACTION_FIELDS: usize = 64;

/// Maximum allowed items in any JSON array inside an action dispatch payload (`P1/P2 #8`).
pub const MAX_ACTION_ARRAY_ITEMS: usize = 256;

/// Maximum allowed UTF-8 byte length of any single string value inside an action dispatch payload (`P1/P2 #8`).
pub const MAX_ACTION_STRING_BYTES: usize = 16 * 1024;

/// Maximum allowed UTF-8 byte length of `action_id` and input field keys (`P1/P2 #8`).
pub const MAX_ACTION_ID_BYTES: usize = 128;

/// Maximum allowed distinct collections per Micro-App (`P2 #10a`).
pub const MAX_COLLECTIONS_PER_APP: usize = 32;

/// Default maximum records permitted per collection when no explicit `MaxRecordsPerCollection` guardrail is declared (`P2 #10a`).
pub const DEFAULT_MAX_RECORDS_PER_COLLECTION: usize = 4_096;

/// Maximum allowed key-value entries in `MicroAppDataStore::kv` (`P2 #10a`).
pub const MAX_STATE_KV_ENTRIES: usize = 512;

/// Maximum allowed items in Micro-App bundle lists (`actions`, `fields`, `triggers`, `guardrails`, `P2 #10a`).
pub const MAX_BUNDLE_LIST_ITEMS: usize = 128;

/// Validate that `action_id` is non-empty and within [`MAX_ACTION_ID_BYTES`] (`128` bytes).
pub fn validate_action_id_bounds(action_id: &str) -> Result<(), MicroAppError> {
    if action_id.trim().is_empty() {
        return Err(MicroAppError::InvalidField {
            field: "action_id".to_string(),
            reason: "action_id must not be empty".to_string(),
        });
    }
    if action_id.len() > MAX_ACTION_ID_BYTES {
        return Err(MicroAppError::InvalidField {
            field: "action_id".to_string(),
            reason: format!(
                "action_id byte length ({}) exceeds MAX_ACTION_ID_BYTES ({MAX_ACTION_ID_BYTES})",
                action_id.len()
            ),
        });
    }
    Ok(())
}

/// Validate that a JSON action input value does not exceed [`MAX_ACTION_JSON_DEPTH`] (`16`),
/// [`MAX_ACTION_FIELDS`] (`64`) keys in any nested object, [`MAX_ACTION_ARRAY_ITEMS`] (`256`)
/// elements in any array, or [`MAX_ACTION_STRING_BYTES`] (`16 KiB`) per string (`P1/P2 #8`).
pub fn validate_action_json_depth_and_fields(
    field_path: &str,
    value: &serde_json::Value,
) -> Result<(), MicroAppError> {
    fn walk(path: &str, val: &serde_json::Value, depth: usize) -> Result<(), MicroAppError> {
        if depth > MAX_ACTION_JSON_DEPTH {
            return Err(MicroAppError::InvalidField {
                field: path.to_string(),
                reason: format!(
                    "action JSON nesting depth ({depth}) exceeds MAX_ACTION_JSON_DEPTH ({MAX_ACTION_JSON_DEPTH})"
                ),
            });
        }
        match val {
            serde_json::Value::String(s) => {
                if s.len() > MAX_ACTION_STRING_BYTES {
                    return Err(MicroAppError::InvalidField {
                        field: path.to_string(),
                        reason: format!(
                            "action JSON string byte length ({}) exceeds MAX_ACTION_STRING_BYTES ({MAX_ACTION_STRING_BYTES})",
                            s.len()
                        ),
                    });
                }
            }
            serde_json::Value::Array(items) => {
                if items.len() > MAX_ACTION_ARRAY_ITEMS {
                    return Err(MicroAppError::InvalidField {
                        field: path.to_string(),
                        reason: format!(
                            "action JSON array item count ({}) exceeds MAX_ACTION_ARRAY_ITEMS ({MAX_ACTION_ARRAY_ITEMS})",
                            items.len()
                        ),
                    });
                }
                for (idx, item) in items.iter().enumerate() {
                    walk(&format!("{path}[{idx}]"), item, depth + 1)?;
                }
            }
            serde_json::Value::Object(map) => {
                if map.len() > MAX_ACTION_FIELDS {
                    return Err(MicroAppError::InvalidField {
                        field: path.to_string(),
                        reason: format!(
                            "JSON object field count ({}) exceeds MAX_ACTION_FIELDS ({MAX_ACTION_FIELDS})",
                            map.len()
                        ),
                    });
                }
                for (k, v) in map {
                    if k.len() > MAX_ACTION_ID_BYTES {
                        return Err(MicroAppError::InvalidField {
                            field: format!("{path}.{k}"),
                            reason: format!(
                                "JSON object key byte length ({}) exceeds MAX_ACTION_ID_BYTES ({MAX_ACTION_ID_BYTES})",
                                k.len()
                            ),
                        });
                    }
                    walk(&format!("{path}.{k}"), v, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    walk(field_path, value, 1)
}

/// Single canonical source-of-truth list of all 8 recognized declarative expression / aggregation operators.
pub const CANONICAL_EXPRESSION_OPERATORS: &[&str; 8] = &[
    "count",
    "sum",
    "average",
    "min",
    "max",
    "latest",
    "streak",
    "percent_of_goal",
];

/// Single canonical source-of-truth list of all 3 [`ExportFormat`] variants.
pub const CANONICAL_EXPORT_FORMATS: &[&str; 3] = &["json", "csv", "markdown"];

/// Single canonical source-of-truth list of all 6 [`AppLayoutTemplate`] wire names.
pub const CANONICAL_LAYOUT_TEMPLATES: &[&str; 6] = &[
    "dashboard_grid",
    "master_detail_split",
    "focus_stage",
    "tracker_log",
    "feed_journal",
    "hardware_console",
];

/// Single canonical source-of-truth list of all 4 [`CurvePolarity`] wire names.
pub const CANONICAL_CURVE_POLARITIES: &[&str; 4] = &["rising", "flat", "drawdown", "volatile"];

/// Typed validation and guardrail errors for declarative Micro-Apps.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum MicroAppError {
    /// Invalid `app_id` (must match `^[a-z0-9_-]{1,48}$`, zero path traversal).
    #[error("invalid micro-app id '{app_id}': must match [a-z0-9_-]{{1,48}}")]
    InvalidAppId {
        /// The rejected identifier.
        app_id: String,
    },
    /// Required metadata or widget field was empty or out of bounds.
    #[error("invalid micro-app field '{field}': {reason}")]
    InvalidField {
        /// Dotted path to the invalid field.
        field: String,
        /// Human-readable validation reason.
        reason: String,
    },
    /// Duplicate widget or action identifier within the same bundle.
    #[error("duplicate {kind} id '{id}' in micro-app bundle")]
    DuplicateId {
        /// Identifier namespace (`node`, `action`, or `guardrail`).
        kind: &'static str,
        /// The duplicate identifier.
        id: String,
    },
    /// Widget or trigger referenced an undeclared action or button ID.
    #[error("dangling reference: {source_field} references unknown {target_kind} '{target_id}'")]
    DanglingReference {
        /// Field holding the invalid reference.
        source_field: String,
        /// Expected target namespace (`action` or `button`).
        target_kind: &'static str,
        /// Missing identifier.
        target_id: String,
    },
    /// Declarative widget tree exceeded [`MAX_UI_TREE_DEPTH`].
    #[error("UI tree depth {depth} exceeds maximum allowed depth {max}")]
    MaxTreeDepthExceeded {
        /// Observed nesting depth.
        depth: usize,
        /// Hard maximum depth.
        max: usize,
    },
    /// Declarative widget tree exceeded [`MAX_UI_NODE_COUNT`].
    #[error("UI tree node count {count} exceeds maximum allowed count {max}")]
    MaxNodeCountExceeded {
        /// Observed node count.
        count: usize,
        /// Hard maximum node count.
        max: usize,
    },
    /// Forbidden script, shell/exec payload, or external exfiltration URL detected.
    #[error("security guardrail rejected '{field}': {reason}")]
    SecurityViolation {
        /// Dotted field location where forbidden content was found.
        field: String,
        /// Description of the blocked pattern.
        reason: String,
    },
    /// Runtime SWL guardrail check rejected a record mutation.
    #[error("workflow guardrail '{rule_id}' rejected record: {reason}")]
    GuardrailRejected {
        /// Identifier of the triggered [`GuardrailRule`].
        rule_id: String,
        /// Human-readable failure reason.
        reason: String,
    },
    /// Unknown action kind, unrecognized expression operator, or undeclared schema logic rejected fail-closed (`P1 #8`).
    #[error("blocked unknown or unrecognized logic at '{location}': '{token}'")]
    BlockedUnknownLogic {
        /// Dotted field or AST path where unrecognized logic appeared.
        location: String,
        /// Offending action kind, expression operator, or unrecognized token.
        token: String,
    },
    /// Async action completion target mismatched the currently active Micro-App, version, or operation generation (`P1 #8`).
    #[error("rejected stale or cross-app action completion for '{action_id}': {reason}")]
    ActionCompletionMismatch {
        /// Declared action ID whose completion was rejected.
        action_id: String,
        /// Detailed mismatch explanation (`app_id`, `expected_version`, or `op_generation`).
        reason: String,
    },
}

/// Fail-closed preflight safety classification for declarative Micro-App JSON, actions, and expressions (`P1 #8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum MicroAppLogicClassification {
    /// Only closed canonical declarative actions, widgets, and plain `{{identifier}}` bindings are present.
    Safe,
    /// Unknown action kind, unknown widget/trigger/guardrail kind, or unrecognized expression operator blocked fail-closed.
    BlockedUnknownLogic {
        /// Dotted field path where the unknown construct was encountered.
        location: String,
        /// Unrecognized action type, operator, or expression token.
        token: String,
    },
}

/// Version- and generation-bound envelope for dispatching and committing Micro-App actions (`P1 #8`).
///
/// Binds `(op_generation, app_id, expected_version, action_id, canonical_inputs)` at dispatch
/// time so an async action completing after the user switched apps, upgraded/rolled back the
/// bundle version, or issued a newer operation generation is rejected fail-closed by
/// [`Self::validate_completion_target`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedActionEnvelope {
    /// Monotonic host/UI operation generation (`>= 1`) active when the action was dispatched.
    pub op_generation: u64,
    /// Target Micro-App identifier validated against `[a-z0-9_-]{1,48}`.
    pub app_id: String,
    /// Exact bundle version (`>= 1`) active when the action was dispatched.
    pub expected_version: u64,
    /// Declared SWL action identifier within the target Micro-App workflow.
    pub action_id: String,
    /// Canonical deterministic key-ordered input arguments validated against script/egress injection.
    pub canonical_inputs: BTreeMap<String, serde_json::Value>,
}

impl ValidatedActionEnvelope {
    /// Validate and canonicalize an action dispatch envelope against identifier, script, and privacy rules.
    pub fn new(
        op_generation: u64,
        app_id: impl Into<String>,
        expected_version: u64,
        action_id: impl Into<String>,
        inputs: BTreeMap<String, serde_json::Value>,
        privacy_mode: PrivacyMode,
    ) -> Result<Self, MicroAppError> {
        if op_generation == 0 {
            return Err(MicroAppError::InvalidField {
                field: "op_generation".to_string(),
                reason: "op_generation must be >= 1".to_string(),
            });
        }
        if expected_version == 0 {
            return Err(MicroAppError::InvalidField {
                field: "expected_version".to_string(),
                reason: "expected_version must be >= 1".to_string(),
            });
        }
        let app_id = app_id.into();
        validate_app_id(&app_id)?;
        let action_id = action_id.into();
        validate_action_id_bounds(&action_id)?;
        check_identifier_field("action_id", &action_id)?;

        if inputs.len() > MAX_ACTION_FIELDS {
            return Err(MicroAppError::InvalidField {
                field: "canonical_inputs".to_string(),
                reason: format!(
                    "action inputs count ({}) exceeds MAX_ACTION_FIELDS ({MAX_ACTION_FIELDS})",
                    inputs.len()
                ),
            });
        }

        let mut canonical_inputs = BTreeMap::new();
        for (key, val) in inputs {
            let field_path = format!("canonical_inputs.{key}");
            check_identifier_field(&field_path, &key)?;
            validate_action_json_depth_and_fields(&field_path, &val)?;
            let clean_val =
                canonicalize_and_validate_action_value(&field_path, &val, privacy_mode)?;
            canonical_inputs.insert(key, clean_val);
        }

        Ok(Self {
            op_generation,
            app_id,
            expected_version,
            action_id,
            canonical_inputs,
        })
    }

    /// Construct a [`ValidatedActionEnvelope`] bound directly to a validated [`MicroAppBundle`],
    /// verifying that `action_id` is declared in `bundle.swl_workflow.actions`.
    pub fn for_bundle(
        bundle: &MicroAppBundle,
        op_generation: u64,
        action_id: &str,
        inputs: BTreeMap<String, serde_json::Value>,
        privacy_mode: PrivacyMode,
    ) -> Result<Self, MicroAppError> {
        if !bundle
            .swl_workflow
            .actions
            .iter()
            .any(|a| a.id() == action_id)
        {
            return Err(MicroAppError::DanglingReference {
                source_field: "action_id".to_string(),
                target_kind: "action",
                target_id: action_id.to_string(),
            });
        }
        Self::new(
            op_generation,
            bundle.id.clone(),
            bundle.version,
            action_id.to_string(),
            inputs,
            privacy_mode,
        )
    }

    /// Verify that an async action's completion still targets the currently active Micro-App,
    /// active bundle version, and latest operation generation (`P1 #8`).
    ///
    /// Rejects fail-closed with [`MicroAppError::ActionCompletionMismatch`] if the user
    /// switched to another Micro-App, upgraded/rolled back the bundle version, or superseded
    /// this operation with a newer `latest_op_gen`.
    pub fn validate_completion_target(
        &self,
        active_app_id: &str,
        active_version: u64,
        latest_op_gen: u64,
    ) -> Result<(), MicroAppError> {
        validate_app_id(active_app_id)?;
        if self.op_generation == 0 || latest_op_gen == 0 {
            return Err(MicroAppError::ActionCompletionMismatch {
                action_id: self.action_id.clone(),
                reason: format!(
                    "invalid zero operation generation (envelope={}, latest={latest_op_gen})",
                    self.op_generation
                ),
            });
        }
        if self.expected_version == 0 || active_version == 0 {
            return Err(MicroAppError::ActionCompletionMismatch {
                action_id: self.action_id.clone(),
                reason: format!(
                    "invalid zero bundle version (envelope={}, active={active_version})",
                    self.expected_version
                ),
            });
        }
        if self.app_id != active_app_id {
            return Err(MicroAppError::ActionCompletionMismatch {
                action_id: self.action_id.clone(),
                reason: format!(
                    "cross-app completion blocked: action bound to '{}', active app is '{active_app_id}'",
                    self.app_id
                ),
            });
        }
        if self.expected_version != active_version {
            return Err(MicroAppError::ActionCompletionMismatch {
                action_id: self.action_id.clone(),
                reason: format!(
                    "bundle version changed for '{}': action bound to v{}, active is v{active_version}",
                    self.app_id, self.expected_version
                ),
            });
        }
        if self.op_generation != latest_op_gen {
            return Err(MicroAppError::ActionCompletionMismatch {
                action_id: self.action_id.clone(),
                reason: format!(
                    "stale or superseded operation generation for '{}': action bound to gen {}, latest is gen {latest_op_gen}",
                    self.app_id, self.op_generation
                ),
            });
        }
        Ok(())
    }
}

/// Semantic trajectory polarity for an [`AmbientCurveBackdrop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurvePolarity {
    /// Calm upward trajectory (Mineral Emerald `#059669` / Luminous Seafoam `#34D399`).
    Rising,
    /// Quiet equilibrium trajectory (Cool Alpine Slate `#64748B` / Mist Slate `#94A3B8`).
    Flat,
    /// Gentle cautionary pullback (Muted Terracotta `#B91C1C` / Warm Signal Rose `#F87171`).
    Drawdown,
    /// High-drama swing (Steel Cobalt `#2563EB` / Glacial Blue `#60A5FA`).
    Volatile,
}

/// Minimum subtle opacity permitted for [`AmbientCurveBackdrop`] to preserve visibility.
pub const AMBIENT_CURVE_MIN_INTENSITY: f32 = 0.04;
/// Maximum subtle opacity permitted for [`AmbientCurveBackdrop`] to guarantee WCAG AAA foreground contrast.
pub const AMBIENT_CURVE_MAX_INTENSITY: f32 = 0.22;
/// Maximum number of normalized trajectory samples on an [`AmbientCurveBackdrop`].
pub const AMBIENT_CURVE_MAX_POINTS: usize = 128;

/// Subtle, unmarked episodic-memory performance curve rendered full-bleed behind the fullscreen canvas.
///
/// Strictly decorative and non-interactive (`allowsHitTesting(false)` / `invisibleToUser()`):
/// zero axis lines, zero tick marks, zero legend boxes, with clamped opacity (`0.04..=0.22`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AmbientCurveBackdrop {
    /// Normalized `0.0..=1.0` trajectory samples over the observed period (min 2, max 128).
    pub normalized_points: Vec<f32>,
    /// Semantic trajectory polarity derived from first-to-last delta and swing.
    pub polarity: CurvePolarity,
    /// Subtle wash intensity clamped to `0.04..=0.22` to preserve WCAG AAA foreground contrast.
    pub intensity: f32,
    /// Optional local asset/metric identifier (never rendered as noisy axis text on the backdrop).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_subject: Option<String>,
    /// Observed period window (e.g., `"24h"`, `"7d"`, `"30d"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_label: Option<String>,
}

impl AmbientCurveBackdrop {
    /// Deterministically normalize a local numeric series into an [`AmbientCurveBackdrop`].
    ///
    /// Returns `None` when fewer than 2 finite samples are provided.
    pub fn from_series(
        raw_values: &[f64],
        observed_subject: Option<String>,
        window_label: Option<String>,
    ) -> Option<Self> {
        let finite: Vec<f64> = raw_values
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        if finite.len() < 2 {
            return None;
        }
        // Downsample deterministically if > 128 samples.
        let sampled: Vec<f64> = if finite.len() <= AMBIENT_CURVE_MAX_POINTS {
            finite
        } else {
            let last_idx = finite.len() - 1;
            (0..AMBIENT_CURVE_MAX_POINTS)
                .map(|i| {
                    let pos = (i * last_idx) / (AMBIENT_CURVE_MAX_POINTS - 1);
                    finite[pos]
                })
                .collect()
        };

        let min_v = sampled.iter().copied().fold(f64::INFINITY, f64::min);
        let max_v = sampled.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let span = max_v - min_v;

        let normalized_points: Vec<f32> = if span.abs() < 1e-9 {
            vec![0.5; sampled.len()]
        } else {
            sampled
                .iter()
                .map(|v| (((*v - min_v) / span).clamp(0.0, 1.0)) as f32)
                .collect()
        };

        let first = sampled[0];
        let last = sampled[sampled.len() - 1];
        let net_delta = last - first;
        let step_travel: f64 = sampled.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        let net_norm = if span.abs() < 1e-9 {
            0.0
        } else {
            net_delta / span
        };
        let path_ratio = if net_delta.abs() > 1e-9 {
            step_travel / net_delta.abs()
        } else if span.abs() > 1e-9 {
            10.0
        } else {
            0.0
        };

        let polarity = if span.abs() < 1e-9 || (net_norm.abs() < 0.08 && step_travel <= span * 1.4)
        {
            CurvePolarity::Flat
        } else if path_ratio >= 2.8 && sampled.len() >= 4 {
            CurvePolarity::Volatile
        } else if net_norm >= 0.08 {
            CurvePolarity::Rising
        } else if net_norm <= -0.08 {
            CurvePolarity::Drawdown
        } else {
            CurvePolarity::Flat
        };

        let intensity: f32 = match polarity {
            CurvePolarity::Rising => 0.12,
            CurvePolarity::Flat => 0.08,
            CurvePolarity::Drawdown => 0.10,
            CurvePolarity::Volatile => 0.12,
        };

        Some(Self {
            normalized_points,
            polarity,
            intensity: intensity.clamp(AMBIENT_CURVE_MIN_INTENSITY, AMBIENT_CURVE_MAX_INTENSITY),
            observed_subject,
            window_label,
        })
    }
}

/// Complete declarative Micro-App bundle persisted inside the encrypted vault.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicroAppBundle {
    /// Stable slug matching `[a-z0-9_-]{1,48}`.
    pub id: String,
    /// User-visible title rendered in the native mobile navigation bar.
    pub title: String,
    /// Monotonically increasing bundle revision starting at `1`.
    pub version: u64,
    /// Concise description of what this personal Micro-App tracks or automates.
    pub description: String,
    /// Optional accent color hex string (`#RRGGBB`) applied to native theme highlights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hex: Option<String>,
    /// Optional declarative app layout template preset guiding responsive screen arrangement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_template: Option<AppLayoutTemplate>,
    /// Optional unmarked episodic-memory performance curve rendered behind the fullscreen canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_curve: Option<AmbientCurveBackdrop>,
    /// Declarative SWL triggers, local-only actions, and deterministic guardrails.
    pub swl_workflow: SwlMobileWorkflow,
    /// Root declarative native widget tree (SwiftUI / Jetpack Compose).
    pub ui_tree: UiNode,
    /// Model identifier that created or last edited this bundle.
    pub created_by_model: String,
    /// KV-cache precision used by the on-device builder (e.g., `RotatedQ4_0`).
    pub kv_precision: String,
}

/// Column definition for [`UiNode::Table`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    /// Record field key bound to this column.
    pub key: String,
    /// Column header label rendered in the native table.
    pub label: String,
}

/// Single tab entry inside a [`UiNode::TabGroup`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabItem {
    /// Unique tab identifier within the parent [`UiNode::TabGroup`].
    pub id: String,
    /// Tab title rendered in the native tab bar.
    pub title: String,
    /// Optional semantic native SF Symbol / Material icon name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Declarative widget subtree displayed when this tab is active.
    pub content: Box<UiNode>,
}

const fn default_slider_step() -> f64 {
    1.0
}

const fn default_max_bars() -> usize {
    14
}

const fn default_max_chips() -> usize {
    2
}

fn default_stability_field() -> String {
    "stability_days".to_string()
}

fn default_difficulty_field() -> String {
    "difficulty".to_string()
}

fn default_due_field() -> String {
    "due_day".to_string()
}

/// Strict closed enum of 120 Hz native SwiftUI / Jetpack Compose declarative widgets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum UiNode {
    /// Vertical stack layout container.
    VStack {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional vertical spacing in logical points/dp.
        #[serde(default)]
        spacing: Option<u16>,
        /// Ordered child widgets.
        #[serde(default)]
        children: Vec<UiNode>,
    },
    /// Horizontal stack layout container.
    HStack {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional horizontal spacing in logical points/dp.
        #[serde(default)]
        spacing: Option<u16>,
        /// When `true`, compact viewports (`< 390pt`) wrap or stack children vertically instead of squeezing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wrap_on_compact: Option<bool>,
        /// Ordered child widgets.
        #[serde(default)]
        children: Vec<UiNode>,
    },
    /// Responsive multi-column grid layout container adapting across viewport breakpoints.
    Grid {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional responsive column configuration (integer shorthand or per-breakpoint object).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        columns: Option<ResponsiveColumns>,
        /// Optional minimum child card width in logical points/dp for adaptive wrapping.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_item_width: Option<f32>,
        /// Optional grid spacing in logical points/dp (defaults to `12.0` when omitted).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spacing: Option<f32>,
        /// Optional per-child column spans aligned by child index.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spans: Option<Vec<ResponsiveSpan>>,
        /// Ordered child widgets arranged in the grid.
        #[serde(default)]
        children: Vec<UiNode>,
    },
    /// Elevated native card surface grouping related widgets.
    Card {
        /// Unique node identifier within the bundle.
        id: String,
        /// Card header title.
        title: String,
        /// Optional card subtitle.
        #[serde(default)]
        subtitle: Option<String>,
        /// Ordered child widgets rendered inside the card.
        #[serde(default)]
        children: Vec<UiNode>,
    },
    /// Plain native text label.
    Text {
        /// Unique node identifier within the bundle.
        id: String,
        /// Text content or template.
        content: String,
        /// Optional semantic typography token (`headline`, `body`, `caption`).
        #[serde(default)]
        style: Option<String>,
    },
    /// Safe subset native Markdown renderer (no raw HTML or script tags).
    Markdown {
        /// Unique node identifier within the bundle.
        id: String,
        /// Markdown text content.
        content: String,
    },
    /// KPI / summary metric display bound to a computed metric key.
    Metric {
        /// Unique node identifier within the bundle.
        id: String,
        /// Metric display label.
        label: String,
        /// Local data store key containing the computed value.
        value_key: String,
        /// Optional unit suffix (e.g., `mg`, `USD`, `/10`, `min`).
        #[serde(default)]
        unit: Option<String>,
        /// Optional trend delta key.
        #[serde(default)]
        trend_key: Option<String>,
    },
    /// Native 120 Hz line chart bound to a local collection series.
    LineChart {
        /// Unique node identifier within the bundle.
        id: String,
        /// Chart title.
        title: String,
        /// Local collection name supplying data points.
        #[serde(alias = "collection", alias = "collection_key")]
        series_key: String,
        /// Record field plotted on the X axis.
        x_field: String,
        /// Record field plotted on the Y axis.
        y_field: String,
        /// Optional cap on plotted points.
        #[serde(default)]
        max_points: Option<u16>,
    },
    /// Scrollable native list bound to a local collection.
    List {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional list header title.
        #[serde(default)]
        title: Option<String>,
        /// Local collection name supplying items.
        #[serde(alias = "collection")]
        collection_key: String,
        /// Declarative item template rendered per record.
        item_template: Box<UiNode>,
    },
    /// Structured native table bound to a local collection.
    Table {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional table header title.
        #[serde(default)]
        title: Option<String>,
        /// Local collection name supplying rows.
        #[serde(alias = "collection")]
        collection_key: String,
        /// Ordered columns displayed in the table.
        columns: Vec<TableColumn>,
    },
    /// Input form grouping fields and submitting to a declared SWL action.
    Form {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional form header title.
        #[serde(default)]
        title: Option<String>,
        /// Declared [`SwlAction`] ID executed on submission.
        #[serde(alias = "action_id")]
        submit_action_id: String,
        /// Input fields and form controls.
        #[serde(default)]
        children: Vec<UiNode>,
    },
    /// Native single- or multi-line text input bound to a form field key.
    TextInput {
        /// Unique node identifier within the bundle.
        id: String,
        /// Field key written to the submitted record.
        #[serde(alias = "field")]
        field_key: String,
        /// Accessible input label.
        label: String,
        /// Optional placeholder hint.
        #[serde(default)]
        placeholder: Option<String>,
        /// Whether multiline input is enabled.
        #[serde(default)]
        multiline: bool,
    },
    /// Native boolean toggle switch bound to a form field key.
    Toggle {
        /// Unique node identifier within the bundle.
        id: String,
        /// Field key written to the submitted record.
        #[serde(alias = "field")]
        field_key: String,
        /// Accessible toggle label.
        label: String,
        /// Default boolean state.
        #[serde(default)]
        default_value: bool,
    },
    /// Native button invoking a declared SWL action.
    Button {
        /// Unique node identifier within the bundle.
        id: String,
        /// Button caption.
        label: String,
        /// Declared [`SwlAction`] ID executed on tap.
        action_id: String,
        /// Optional semantic button style (`primary`, `secondary`, `destructive`).
        #[serde(default)]
        style: Option<String>,
    },
    /// Native countdown / interval timer with optional completion action.
    Timer {
        /// Unique node identifier within the bundle.
        id: String,
        /// Timer label.
        label: String,
        /// Duration in seconds (`1..=86_400`).
        duration_seconds: u32,
        /// Optional declared [`SwlAction`] ID triggered upon completion.
        #[serde(default)]
        on_complete_action_id: Option<String>,
    },
    /// On-device voice capture button routed through FunctionGemma / local ASR.
    VoicePromptButton {
        /// Unique node identifier within the bundle.
        id: String,
        /// Button label.
        label: String,
        /// Optional voice hint shown in the microphone sheet.
        #[serde(default)]
        prompt_hint: Option<String>,
        /// Declared [`SwlAction`] ID triggered with transcribed input.
        action_id: String,
    },
    /// Multi-tab navigation container grouping declarative sub-views.
    TabGroup {
        /// Unique node identifier within the bundle.
        id: String,
        /// Ordered tabs rendered in the native segmented/bottom tab bar.
        tabs: Vec<TabItem>,
        /// Optional initially selected tab identifier.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_tab_id: Option<String>,
    },
    /// Native tactile range slider bound to a numeric field (e.g., pain 1–10).
    Slider {
        /// Unique node identifier within the bundle.
        id: String,
        /// Accessible slider label.
        label: String,
        /// Record/input field key updated by this slider.
        field: String,
        /// Inclusive lower bound.
        min: f64,
        /// Inclusive upper bound.
        max: f64,
        /// Increment step size (`> 0.0`).
        #[serde(default = "default_slider_step")]
        step: f64,
        /// Initial/default numeric value within `[min, max]`.
        #[serde(default)]
        value: f64,
        /// Optional display unit suffix (e.g., `/10`, `min`, `mg`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        /// Optional declared [`SwlAction`] ID dispatched on value change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action_id: Option<String>,
    },
    /// Native horizontal goal progress indicator bound to a metric/KV value key.
    ProgressBar {
        /// Unique node identifier within the bundle.
        id: String,
        /// Accessible progress label.
        label: String,
        /// Local metric or state key supplying the current value.
        value_key: String,
        /// Positive target goal value (`> 0.0`).
        goal: f64,
        /// Optional unit suffix (e.g., `ml`, `min`, `USD`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        /// Optional hex accent color (`#RRGGBB`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent_hex: Option<String>,
    },
    /// Native 120 Hz bar chart bound to a local collection.
    BarChart {
        /// Unique node identifier within the bundle.
        id: String,
        /// Chart title.
        title: String,
        /// Local collection name supplying bars.
        collection: String,
        /// Record field plotted along the category/X axis.
        x_field: String,
        /// Record field plotted as the bar height/Y value.
        y_field: String,
        /// Maximum number of recent bars rendered (`1..=128`).
        #[serde(default = "default_max_bars")]
        max_bars: usize,
    },
    /// Interactive native checklist bound to a local collection with toggle & optional add actions.
    Checklist {
        /// Unique node identifier within the bundle.
        id: String,
        /// Checklist header title.
        title: String,
        /// Local collection name storing checklist items.
        collection: String,
        /// Record field containing the item label.
        label_field: String,
        /// Record field storing the boolean completion flag.
        checked_field: String,
        /// Declared [`SwlAction`] ID invoked when tapping an item checkbox.
        toggle_action_id: String,
        /// Optional declared [`SwlAction`] ID invoked to append a new checklist item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        add_action_id: Option<String>,
    },
    /// Native numeric stepper / decimal input bound to a record field.
    NumberInput {
        /// Unique node identifier within the bundle.
        id: String,
        /// Accessible input label.
        label: String,
        /// Field key written to the submitted record.
        field: String,
        /// Optional placeholder hint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Optional inclusive minimum bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        /// Optional inclusive maximum bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        /// Optional step increment (`> 0.0`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        /// Optional unit suffix (e.g., `USD`, `g`, `km`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    /// Native segmented picker selecting one option from a fixed list.
    SegmentedControl {
        /// Unique node identifier within the bundle.
        id: String,
        /// Accessible picker label.
        label: String,
        /// Field key updated with the chosen option.
        field: String,
        /// Non-empty list of selectable options (`1..=12`).
        options: Vec<String>,
        /// Optional default selected option (must be present in `options`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<String>,
        /// Optional declared [`SwlAction`] ID dispatched when selection changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action_id: Option<String>,
    },
    /// Native date (and optional time) picker bound to an ISO-8601 field.
    DatePicker {
        /// Unique node identifier within the bundle.
        id: String,
        /// Accessible date picker label.
        label: String,
        /// Field key updated with the selected date/timestamp string.
        field: String,
        /// Whether to include time-of-day selection.
        #[serde(default)]
        include_time: bool,
    },
    /// Native live search bar filtering a local collection across declared fields.
    SearchBar {
        /// Unique node identifier within the bundle.
        id: String,
        /// Search placeholder text.
        placeholder: String,
        /// Local collection filtered by the query.
        target_collection: String,
        /// Record fields matched case-insensitively by the search query.
        filter_fields: Vec<String>,
    },
    /// Proactive 120 Hz chip bar surfacing `<100 us` JEPA / `<50 ms` FunctionGemma suggestions.
    SuggestionChips {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional section header above the chip bar.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Reactive state or context key supplying chip payloads.
        source_key: String,
        /// Maximum number of chips rendered simultaneously (`1..=6`, default `2`).
        #[serde(default = "default_max_chips")]
        max_chips: usize,
        /// Optional declared [`SwlAction`] ID invoked when a chip is tapped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action_id: Option<String>,
    },
    /// Native multi-column Kanban workflow board bound to a local collection.
    KanbanBoard {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional board header title.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Local collection storing board cards.
        collection: String,
        /// Record field rendered as the card title.
        title_field: String,
        /// Record field storing the column/status lane value.
        status_field: String,
        /// Ordered lane names displayed as board columns (`1..=8`).
        columns: Vec<String>,
        /// Optional declared [`SwlAction`] ID invoked when moving a card between columns.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        move_action_id: Option<String>,
        /// Optional declared [`SwlAction`] ID invoked to add a new card.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        add_action_id: Option<String>,
    },
    /// Interactive FSRS-5 spaced-repetition flashcard deck bound to a local collection.
    FlashcardDeck {
        /// Unique node identifier within the bundle.
        id: String,
        /// Optional deck header title.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Local collection storing flashcard records.
        collection: String,
        /// Record field displayed on the front prompt side of the card.
        front_field: String,
        /// Record field revealed on the back answer side of the card.
        back_field: String,
        /// Record field storing FSRS-5 stability in days (default `"stability_days"`).
        #[serde(default = "default_stability_field")]
        stability_field: String,
        /// Record field storing FSRS-5 difficulty `[1.0, 10.0]` (default `"difficulty"`).
        #[serde(default = "default_difficulty_field")]
        difficulty_field: String,
        /// Record field storing next due day/timestamp (default `"due_day"`).
        #[serde(default = "default_due_field")]
        due_field: String,
        /// Optional declared [`SwlAction`] ID invoked when grading a card (`1..=4`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        review_action_id: Option<String>,
    },
}

impl UiNode {
    /// Return the unique node identifier of this widget.
    pub fn id(&self) -> &str {
        match self {
            Self::VStack { id, .. }
            | Self::HStack { id, .. }
            | Self::Grid { id, .. }
            | Self::Card { id, .. }
            | Self::Text { id, .. }
            | Self::Markdown { id, .. }
            | Self::Metric { id, .. }
            | Self::LineChart { id, .. }
            | Self::List { id, .. }
            | Self::Table { id, .. }
            | Self::Form { id, .. }
            | Self::TextInput { id, .. }
            | Self::Toggle { id, .. }
            | Self::Button { id, .. }
            | Self::Timer { id, .. }
            | Self::VoicePromptButton { id, .. }
            | Self::TabGroup { id, .. }
            | Self::Slider { id, .. }
            | Self::ProgressBar { id, .. }
            | Self::BarChart { id, .. }
            | Self::Checklist { id, .. }
            | Self::NumberInput { id, .. }
            | Self::SegmentedControl { id, .. }
            | Self::DatePicker { id, .. }
            | Self::SearchBar { id, .. }
            | Self::SuggestionChips { id, .. }
            | Self::KanbanBoard { id, .. }
            | Self::FlashcardDeck { id, .. } => id,
        }
    }
}

/// Declarative SWL workflow governing a Micro-App's local triggers, actions, and guardrails.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwlMobileWorkflow {
    /// Workflow name.
    pub name: String,
    /// Declarative local triggers.
    #[serde(default)]
    pub triggers: Vec<SwlTrigger>,
    /// Declarative local-only actions.
    pub actions: Vec<SwlAction>,
    /// Deterministic safety and data-integrity guardrail rules.
    #[serde(default)]
    pub guardrails: Vec<GuardrailRule>,
}

/// Declarative triggers supported by mobile SWL workflows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SwlTrigger {
    /// On-device voice phrase shortcut routed locally.
    VoicePhrase {
        /// Trigger phrase (e.g., `"log evening dose"`).
        phrase: String,
        /// Target declared [`SwlAction`] ID.
        action_id: String,
    },
    /// Explicit tap on a declared `Button` or `VoicePromptButton`.
    ButtonTap {
        /// Declared button node ID in `ui_tree`.
        button_id: String,
        /// Target declared [`SwlAction`] ID.
        action_id: String,
    },
    /// Local OS notification reminder scheduled strictly on-device.
    DailyReminder {
        /// Local hour in 24-hour format (`0..=23`).
        hour: u8,
        /// Local minute (`0..=59`).
        minute: u8,
        /// Reminder prompt shown locally.
        label: String,
        /// Target declared [`SwlAction`] ID.
        action_id: String,
    },
}

/// Aggregation operator for [`SwlAction::ComputeSummary`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryOp {
    /// Count of records in the collection.
    Count,
    /// Sum of numeric values for the metric field.
    Sum,
    /// Arithmetic mean of numeric values.
    Average,
    /// Minimum numeric value.
    Min,
    /// Maximum numeric value.
    Max,
    /// Most recent record value.
    Latest,
    /// Count of consecutive trailing completed/active records.
    Streak,
    /// Percentage of a numeric goal achieved (`(sum / goal) * 100.0`).
    PercentOfGoal {
        /// Positive target goal value (`> 0.0`).
        goal: f64,
    },
}

/// Local export format for [`SwlAction::ExportLocalFile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// Local JSON export inside the app sandbox / OS Files sheet.
    Json,
    /// Local CSV export inside the app sandbox / OS Files sheet.
    Csv,
    /// Local Markdown report inside the app sandbox / OS Files sheet.
    Markdown,
}

/// Closed set of strictly local, guarded SWL actions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SwlAction {
    /// Append a new record into an encrypted local collection.
    AppendRecord {
        /// Unique action identifier.
        id: String,
        /// Local collection name inside `data.enc`.
        collection: String,
        /// Declared record field names.
        fields: Vec<String>,
    },
    /// Update an existing record in an encrypted local collection.
    UpdateRecord {
        /// Unique action identifier.
        id: String,
        /// Local collection name inside `data.enc`.
        collection: String,
        /// Primary key field identifying the target record.
        key_field: String,
        /// Mutable record field names.
        fields: Vec<String>,
    },
    /// Compute a local summary metric from a local collection.
    ComputeSummary {
        /// Unique action identifier.
        id: String,
        /// Source collection name.
        source_collection: String,
        /// Target key written to the local KV metric store.
        target_metric: String,
        /// Aggregation operator.
        operation: SummaryOp,
    },
    /// Speak a local template string using on-device TTS only.
    SpeakText {
        /// Unique action identifier.
        id: String,
        /// Plaintext speech template (supports safe `{{key}}` interpolation).
        template: String,
    },
    /// Export local collection records to a user-controlled local file only.
    ExportLocalFile {
        /// Unique action identifier.
        id: String,
        /// Collection exported.
        collection: String,
        /// Export file format.
        format: ExportFormat,
    },
    /// Delete a matching record from an encrypted local collection.
    DeleteRecord {
        /// Unique action identifier.
        id: String,
        /// Local collection name inside `data.enc`.
        collection: String,
        /// Primary key field identifying the record to delete.
        key_field: String,
    },
    /// Toggle a boolean field on a matching record in an encrypted local collection.
    ToggleRecordField {
        /// Unique action identifier.
        id: String,
        /// Local collection name inside `data.enc`.
        collection: String,
        /// Primary key field identifying the target record.
        key_field: String,
        /// Boolean field name to invert.
        field: String,
    },
    /// Increment (or decrement) a numeric field on a matching record by `delta`.
    IncrementField {
        /// Unique action identifier.
        id: String,
        /// Local collection name inside `data.enc`.
        collection: String,
        /// Primary key field identifying the target record.
        key_field: String,
        /// Numeric field name to adjust.
        field: String,
        /// Finite delta added to the existing field value.
        delta: f64,
    },
    /// Persist a single reactive key-value state entry inside `data.enc`.
    SetStateValue {
        /// Unique action identifier.
        id: String,
        /// Destination key in `MicroAppDataStore::kv`.
        key: String,
        /// Input field name carrying the new value.
        value_field: String,
    },
    /// Invoke a hardware peripheral command gated by `PeripheralPolicyEngine` (`0 B` egress).
    InvokePeripheral {
        /// Unique action identifier.
        id: String,
        /// Target peripheral interface wire identifier (e.g., `"ble_gatt"`, `"nfc_ndef"`).
        interface: String,
        /// Canonical peripheral tool or typed `PeripheralCommand` name.
        command: String,
        /// JSON-encoded command payload (`"{}"` when empty).
        #[serde(default)]
        payload_json: String,
        /// Optional `MicroAppDataStore::kv` destination key updated upon authorized execution.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_state_key: Option<String>,
    },
}

impl SwlAction {
    /// Return the unique identifier of this action.
    pub fn id(&self) -> &str {
        match self {
            Self::AppendRecord { id, .. }
            | Self::UpdateRecord { id, .. }
            | Self::ComputeSummary { id, .. }
            | Self::SpeakText { id, .. }
            | Self::ExportLocalFile { id, .. }
            | Self::DeleteRecord { id, .. }
            | Self::ToggleRecordField { id, .. }
            | Self::IncrementField { id, .. }
            | Self::SetStateValue { id, .. }
            | Self::InvokePeripheral { id, .. } => id,
        }
    }
}

/// Deterministic guardrail rule enforced by the Micro-App runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuardrailRule {
    /// Unique guardrail identifier.
    pub id: String,
    /// Human-readable description displayed in audit views.
    pub description: String,
    /// Deterministic predicate evaluated on bundle validation or record writes.
    pub check: GuardrailCheck,
}

/// Deterministic guardrail predicate variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum GuardrailCheck {
    /// Require a record field to be present and non-empty.
    RequireNonEmptyField {
        /// Field name to validate.
        field: String,
    },
    /// Enforce a maximum character count for a string field.
    MaxFieldLength {
        /// Field name to validate.
        field: String,
        /// Maximum permitted character count (`>= 1`).
        max_chars: usize,
    },
    /// Enforce inclusive numeric bounds on a field.
    NumericRange {
        /// Field name to validate.
        field: String,
        /// Inclusive lower bound.
        min: f64,
        /// Inclusive upper bound.
        max: f64,
    },
    /// Assert zero network egress is permitted by this workflow.
    ForbidNetworkEgress,
    /// Assert all app state stays inside the local encrypted vault.
    RequireLocalStorageOnly,
    /// Bound the maximum number of records stored in a collection.
    MaxRecordsPerCollection {
        /// Target collection name.
        collection: String,
        /// Maximum permitted record count.
        max_records: usize,
    },
    /// Reject overlapping half-open `[start, end)` time intervals within a collection.
    NoTimeOverlap {
        /// Target collection name.
        collection: String,
        /// Record field containing the interval start timestamp or time-of-day.
        start_field: String,
        /// Record field containing the interval end timestamp or time-of-day.
        end_field: String,
    },
}

/// Strictly validate a Micro-App identifier (`[a-z0-9_-]{1,48}`, zero path traversal).
pub fn validate_app_id(app_id: &str) -> Result<(), MicroAppError> {
    let valid = !app_id.is_empty()
        && app_id.len() <= MAX_APP_ID_LEN
        && app_id
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
    if !valid {
        return Err(MicroAppError::InvalidAppId {
            app_id: app_id.to_string(),
        });
    }
    Ok(())
}

/// Validate a complete [`MicroAppBundle`] against schema bounds, referential integrity,
/// App Store Guideline 2.5.2 constraints, and [`PrivacyMode`] egress rules.
pub fn validate_micro_app_bundle(
    bundle: &MicroAppBundle,
    privacy_mode: PrivacyMode,
) -> Result<(), MicroAppError> {
    validate_app_id(&bundle.id)?;

    if bundle.version == 0 {
        return Err(MicroAppError::InvalidField {
            field: "version".to_string(),
            reason: "bundle version must be >= 1".to_string(),
        });
    }

    check_non_empty_and_safe("title", &bundle.title, privacy_mode)?;
    check_non_empty_and_safe("description", &bundle.description, privacy_mode)?;
    if let Some(hex_color) = &bundle.accent_hex {
        check_hex_color("accent_hex", hex_color)?;
    }
    if let Some(curve) = &bundle.ambient_curve {
        if curve.normalized_points.len() < 2
            || curve.normalized_points.len() > AMBIENT_CURVE_MAX_POINTS
        {
            return Err(MicroAppError::InvalidField {
                field: "ambient_curve.normalized_points".to_string(),
                reason: format!(
                    "must contain between 2 and {AMBIENT_CURVE_MAX_POINTS} samples (got {})",
                    curve.normalized_points.len()
                ),
            });
        }
        for (idx, pt) in curve.normalized_points.iter().enumerate() {
            if !pt.is_finite() || *pt < 0.0 || *pt > 1.0 {
                return Err(MicroAppError::InvalidField {
                    field: format!("ambient_curve.normalized_points[{idx}]"),
                    reason: format!("point must be finite within 0.0..=1.0 (got {pt})"),
                });
            }
        }
        if !curve.intensity.is_finite()
            || curve.intensity < AMBIENT_CURVE_MIN_INTENSITY
            || curve.intensity > AMBIENT_CURVE_MAX_INTENSITY
        {
            return Err(MicroAppError::InvalidField {
                field: "ambient_curve.intensity".to_string(),
                reason: format!(
                    "intensity must be finite within {AMBIENT_CURVE_MIN_INTENSITY}..={AMBIENT_CURVE_MAX_INTENSITY} (got {})",
                    curve.intensity
                ),
            });
        }
        if let Some(subject) = &curve.observed_subject {
            check_non_empty_and_safe("ambient_curve.observed_subject", subject, privacy_mode)?;
        }
        if let Some(window) = &curve.window_label {
            check_non_empty_and_safe("ambient_curve.window_label", window, privacy_mode)?;
        }
    }
    check_non_empty_and_safe("created_by_model", &bundle.created_by_model, privacy_mode)?;
    check_non_empty_and_safe("kv_precision", &bundle.kv_precision, privacy_mode)?;
    check_non_empty_and_safe("swl_workflow.name", &bundle.swl_workflow.name, privacy_mode)?;

    // Validate workflow actions first so UI widgets and triggers can resolve targets.
    if bundle.swl_workflow.actions.is_empty() {
        return Err(MicroAppError::InvalidField {
            field: "swl_workflow.actions".to_string(),
            reason: "workflow must declare at least one action".to_string(),
        });
    }
    if bundle.swl_workflow.actions.len() > MAX_BUNDLE_LIST_ITEMS {
        return Err(MicroAppError::InvalidField {
            field: "swl_workflow.actions".to_string(),
            reason: format!(
                "workflow declares {} actions, exceeding MAX_BUNDLE_LIST_ITEMS ({MAX_BUNDLE_LIST_ITEMS})",
                bundle.swl_workflow.actions.len()
            ),
        });
    }
    if bundle.swl_workflow.triggers.len() > MAX_BUNDLE_LIST_ITEMS {
        return Err(MicroAppError::InvalidField {
            field: "swl_workflow.triggers".to_string(),
            reason: format!(
                "workflow declares {} triggers, exceeding MAX_BUNDLE_LIST_ITEMS ({MAX_BUNDLE_LIST_ITEMS})",
                bundle.swl_workflow.triggers.len()
            ),
        });
    }
    if bundle.swl_workflow.guardrails.len() > MAX_BUNDLE_LIST_ITEMS {
        return Err(MicroAppError::InvalidField {
            field: "swl_workflow.guardrails".to_string(),
            reason: format!(
                "workflow declares {} guardrails, exceeding MAX_BUNDLE_LIST_ITEMS ({MAX_BUNDLE_LIST_ITEMS})",
                bundle.swl_workflow.guardrails.len()
            ),
        });
    }

    let mut action_ids = HashSet::new();
    let mut distinct_collections = HashSet::new();
    for (idx, action) in bundle.swl_workflow.actions.iter().enumerate() {
        let prefix = format!("swl_workflow.actions[{idx}]");
        let id = action.id();
        check_identifier_field(&format!("{prefix}.id"), id)?;
        if !action_ids.insert(id.to_string()) {
            return Err(MicroAppError::DuplicateId {
                kind: "action",
                id: id.to_string(),
            });
        }
        match action {
            SwlAction::AppendRecord {
                collection, fields, ..
            } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
                distinct_collections.insert(collection.clone());
                if fields.is_empty() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.fields"),
                        reason: "AppendRecord requires at least one field".to_string(),
                    });
                }
                if fields.len() > MAX_BUNDLE_LIST_ITEMS {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.fields"),
                        reason: format!(
                            "AppendRecord declares {} fields, exceeding MAX_BUNDLE_LIST_ITEMS ({MAX_BUNDLE_LIST_ITEMS})",
                            fields.len()
                        ),
                    });
                }
                for (f_idx, f) in fields.iter().enumerate() {
                    check_identifier_field(&format!("{prefix}.fields[{f_idx}]"), f)?;
                }
            }
            SwlAction::UpdateRecord {
                collection,
                key_field,
                fields,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
                distinct_collections.insert(collection.clone());
                check_identifier_field(&format!("{prefix}.key_field"), key_field)?;
                if fields.is_empty() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.fields"),
                        reason: "UpdateRecord requires at least one field".to_string(),
                    });
                }
                if fields.len() > MAX_BUNDLE_LIST_ITEMS {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.fields"),
                        reason: format!(
                            "UpdateRecord declares {} fields, exceeding MAX_BUNDLE_LIST_ITEMS ({MAX_BUNDLE_LIST_ITEMS})",
                            fields.len()
                        ),
                    });
                }
                for (f_idx, f) in fields.iter().enumerate() {
                    check_identifier_field(&format!("{prefix}.fields[{f_idx}]"), f)?;
                }
            }
            SwlAction::ComputeSummary {
                source_collection,
                target_metric,
                operation,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.source_collection"), source_collection)?;
                distinct_collections.insert(source_collection.clone());
                check_identifier_field(&format!("{prefix}.target_metric"), target_metric)?;
                if let SummaryOp::PercentOfGoal { goal } = operation {
                    if !goal.is_finite() || *goal <= 0.0 {
                        return Err(MicroAppError::InvalidField {
                            field: format!("{prefix}.operation.goal"),
                            reason: "PercentOfGoal requires a finite goal > 0".to_string(),
                        });
                    }
                }
            }
            SwlAction::SpeakText { template, .. } => {
                check_non_empty_and_safe(&format!("{prefix}.template"), template, privacy_mode)?;
                validate_template_bindings_fail_closed(&format!("{prefix}.template"), template)?;
            }
            SwlAction::ExportLocalFile { collection, .. } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
                distinct_collections.insert(collection.clone());
            }
            SwlAction::DeleteRecord {
                collection,
                key_field,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
                distinct_collections.insert(collection.clone());
                check_identifier_field(&format!("{prefix}.key_field"), key_field)?;
            }
            SwlAction::ToggleRecordField {
                collection,
                key_field,
                field,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
                distinct_collections.insert(collection.clone());
                check_identifier_field(&format!("{prefix}.key_field"), key_field)?;
                check_identifier_field(&format!("{prefix}.field"), field)?;
            }
            SwlAction::IncrementField {
                collection,
                key_field,
                field,
                delta,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
                distinct_collections.insert(collection.clone());
                check_identifier_field(&format!("{prefix}.key_field"), key_field)?;
                check_identifier_field(&format!("{prefix}.field"), field)?;
                if !delta.is_finite() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.delta"),
                        reason: "IncrementField delta must be finite".to_string(),
                    });
                }
            }
            SwlAction::SetStateValue {
                key, value_field, ..
            } => {
                check_identifier_field(&format!("{prefix}.key"), key)?;
                check_identifier_field(&format!("{prefix}.value_field"), value_field)?;
            }
            SwlAction::InvokePeripheral {
                interface,
                command,
                payload_json,
                target_state_key,
                ..
            } => {
                if PeripheralInterface::from_wire(interface).is_none() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.interface"),
                        reason: format!("unknown peripheral interface '{interface}'"),
                    });
                }
                check_identifier_field(&format!("{prefix}.command"), command)?;
                check_safe_text(
                    &format!("{prefix}.payload_json"),
                    payload_json,
                    privacy_mode,
                )?;
                if !payload_json.trim().is_empty() {
                    serde_json::from_str::<serde_json::Value>(payload_json).map_err(|err| {
                        MicroAppError::InvalidField {
                            field: format!("{prefix}.payload_json"),
                            reason: format!("must be valid JSON: {err}"),
                        }
                    })?;
                }
                if let Some(target_key) = target_state_key {
                    check_identifier_field(&format!("{prefix}.target_state_key"), target_key)?;
                }
            }
        }
    }

    if distinct_collections.len() > MAX_COLLECTIONS_PER_APP {
        return Err(MicroAppError::InvalidField {
            field: "swl_workflow.actions".to_string(),
            reason: format!(
                "micro-app references {} distinct collections, exceeding MAX_COLLECTIONS_PER_APP ({MAX_COLLECTIONS_PER_APP})",
                distinct_collections.len()
            ),
        });
    }

    // Validate UI tree depth, node count, unique IDs, security rules, and action references.
    let mut node_ids = HashSet::new();
    let mut button_ids = HashSet::new();
    let mut total_nodes: usize = 0;
    validate_ui_node(
        &bundle.ui_tree,
        1,
        "ui_tree",
        privacy_mode,
        &action_ids,
        &mut node_ids,
        &mut button_ids,
        &mut total_nodes,
    )?;

    // Validate workflow triggers against declared actions and button IDs.
    for (idx, trigger) in bundle.swl_workflow.triggers.iter().enumerate() {
        let prefix = format!("swl_workflow.triggers[{idx}]");
        match trigger {
            SwlTrigger::VoicePhrase { phrase, action_id } => {
                check_non_empty_and_safe(&format!("{prefix}.phrase"), phrase, privacy_mode)?;
                check_identifier_field(&format!("{prefix}.action_id"), action_id)?;
                require_action(&action_ids, action_id, &format!("{prefix}.action_id"))?;
            }
            SwlTrigger::ButtonTap {
                button_id,
                action_id,
            } => {
                check_identifier_field(&format!("{prefix}.button_id"), button_id)?;
                if !button_ids.contains(button_id) {
                    return Err(MicroAppError::DanglingReference {
                        source_field: format!("{prefix}.button_id"),
                        target_kind: "button",
                        target_id: button_id.clone(),
                    });
                }
                check_identifier_field(&format!("{prefix}.action_id"), action_id)?;
                require_action(&action_ids, action_id, &format!("{prefix}.action_id"))?;
            }
            SwlTrigger::DailyReminder {
                hour,
                minute,
                label,
                action_id,
            } => {
                if *hour >= 24 || *minute >= 60 {
                    return Err(MicroAppError::InvalidField {
                        field: prefix.clone(),
                        reason: format!("invalid daily reminder time {:02}:{:02}", hour, minute),
                    });
                }
                check_non_empty_and_safe(&format!("{prefix}.label"), label, privacy_mode)?;
                check_identifier_field(&format!("{prefix}.action_id"), action_id)?;
                require_action(&action_ids, action_id, &format!("{prefix}.action_id"))?;
            }
        }
    }

    // Validate workflow guardrails.
    let mut guardrail_ids = HashSet::new();
    for (idx, rule) in bundle.swl_workflow.guardrails.iter().enumerate() {
        let prefix = format!("swl_workflow.guardrails[{idx}]");
        check_identifier_field(&format!("{prefix}.id"), &rule.id)?;
        if !guardrail_ids.insert(rule.id.clone()) {
            return Err(MicroAppError::DuplicateId {
                kind: "guardrail",
                id: rule.id.clone(),
            });
        }
        check_non_empty_and_safe(
            &format!("{prefix}.description"),
            &rule.description,
            privacy_mode,
        )?;
        match &rule.check {
            GuardrailCheck::RequireNonEmptyField { field } => {
                check_non_empty_and_safe(&format!("{prefix}.check.field"), field, privacy_mode)?;
            }
            GuardrailCheck::MaxFieldLength { field, max_chars } => {
                check_non_empty_and_safe(&format!("{prefix}.check.field"), field, privacy_mode)?;
                if *max_chars == 0 {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.check.max_chars"),
                        reason: "max_chars must be >= 1".to_string(),
                    });
                }
            }
            GuardrailCheck::NumericRange { field, min, max } => {
                check_non_empty_and_safe(&format!("{prefix}.check.field"), field, privacy_mode)?;
                if !min.is_finite() || !max.is_finite() || min > max {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.check"),
                        reason: "NumericRange requires finite bounds with min <= max".to_string(),
                    });
                }
            }
            GuardrailCheck::MaxRecordsPerCollection {
                collection,
                max_records,
            } => {
                check_non_empty_and_safe(
                    &format!("{prefix}.check.collection"),
                    collection,
                    privacy_mode,
                )?;
                if *max_records == 0 {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.check.max_records"),
                        reason: "max_records must be >= 1".to_string(),
                    });
                }
            }
            GuardrailCheck::NoTimeOverlap {
                collection,
                start_field,
                end_field,
            } => {
                check_identifier_field(&format!("{prefix}.check.collection"), collection)?;
                check_identifier_field(&format!("{prefix}.check.start_field"), start_field)?;
                check_identifier_field(&format!("{prefix}.check.end_field"), end_field)?;
                if start_field == end_field {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.check.end_field"),
                        reason: "NoTimeOverlap requires distinct start_field and end_field"
                            .to_string(),
                    });
                }
            }
            GuardrailCheck::ForbidNetworkEgress | GuardrailCheck::RequireLocalStorageOnly => {}
        }
    }

    if !bundle
        .swl_workflow
        .guardrails
        .iter()
        .any(|rule| matches!(rule.check, GuardrailCheck::ForbidNetworkEgress))
    {
        return Err(MicroAppError::SecurityViolation {
            field: "swl_workflow.guardrails".to_string(),
            reason: "workflow must include mandatory ForbidNetworkEgress guardrail".to_string(),
        });
    }

    Ok(())
}

/// Evaluate deterministic [`SwlMobileWorkflow`] guardrails against a candidate record write.
///
/// Backwards-compatible wrapper around [`evaluate_guardrails_with_records`] when existing
/// collection records are unavailable.
pub fn evaluate_guardrails(
    workflow: &SwlMobileWorkflow,
    collection: &str,
    record: &serde_json::Map<String, serde_json::Value>,
    existing_collection_len: usize,
) -> Result<(), MicroAppError> {
    evaluate_guardrails_inner(
        workflow,
        collection,
        record,
        existing_collection_len,
        &[],
        None,
    )
}

/// Evaluate deterministic [`SwlMobileWorkflow`] guardrails against a candidate record write
/// with full visibility into existing collection records (supporting [`GuardrailCheck::NoTimeOverlap`]).
///
/// Pass `skip_index = Some(idx)` when updating an existing record in place so the record does
/// not conflict with its own previous time slot.
pub fn evaluate_guardrails_with_records(
    workflow: &SwlMobileWorkflow,
    collection: &str,
    record: &serde_json::Map<String, serde_json::Value>,
    existing_records: &[serde_json::Value],
    skip_index: Option<usize>,
) -> Result<(), MicroAppError> {
    let existing_len = if skip_index.is_some() {
        existing_records.len().saturating_sub(1)
    } else {
        existing_records.len()
    };
    evaluate_guardrails_inner(
        workflow,
        collection,
        record,
        existing_len,
        existing_records,
        skip_index,
    )
}

fn evaluate_guardrails_inner(
    workflow: &SwlMobileWorkflow,
    collection: &str,
    record: &serde_json::Map<String, serde_json::Value>,
    existing_collection_len: usize,
    existing_records: &[serde_json::Value],
    skip_index: Option<usize>,
) -> Result<(), MicroAppError> {
    let mut has_explicit_max_records_for_collection = false;
    for rule in &workflow.guardrails {
        match &rule.check {
            GuardrailCheck::RequireNonEmptyField { field } => {
                let is_valid = match record.get(field) {
                    Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
                    Some(serde_json::Value::Null) | None => false,
                    Some(_) => true,
                };
                if !is_valid {
                    return Err(MicroAppError::GuardrailRejected {
                        rule_id: rule.id.clone(),
                        reason: format!("required field '{field}' is missing or empty"),
                    });
                }
            }
            GuardrailCheck::MaxFieldLength { field, max_chars } => {
                if let Some(serde_json::Value::String(s)) = record.get(field) {
                    if s.chars().count() > *max_chars {
                        return Err(MicroAppError::GuardrailRejected {
                            rule_id: rule.id.clone(),
                            reason: format!(
                                "field '{field}' exceeds maximum length of {max_chars} chars"
                            ),
                        });
                    }
                }
            }
            GuardrailCheck::NumericRange { field, min, max } => {
                if !min.is_finite() || !max.is_finite() || min > max {
                    return Err(MicroAppError::GuardrailRejected {
                        rule_id: rule.id.clone(),
                        reason: format!(
                            "field '{field}' NumericRange has invalid bounds [{min}, {max}]"
                        ),
                    });
                }
                if let Some(val) = record.get(field) {
                    let Some(num) = val.as_f64() else {
                        return Err(MicroAppError::GuardrailRejected {
                            rule_id: rule.id.clone(),
                            reason: format!("field '{field}' must be numeric"),
                        });
                    };
                    if !num.is_finite() || num < *min || num > *max {
                        return Err(MicroAppError::GuardrailRejected {
                            rule_id: rule.id.clone(),
                            reason: format!(
                                "field '{field}' value {num} outside allowed range [{min}, {max}]"
                            ),
                        });
                    }
                }
            }
            GuardrailCheck::MaxRecordsPerCollection {
                collection: target,
                max_records,
            } => {
                if target == collection {
                    has_explicit_max_records_for_collection = true;
                    if existing_collection_len >= *max_records {
                        return Err(MicroAppError::GuardrailRejected {
                            rule_id: rule.id.clone(),
                            reason: format!(
                                "collection '{collection}' reached max limit of {max_records} records"
                            ),
                        });
                    }
                }
            }
            GuardrailCheck::NoTimeOverlap {
                collection: target,
                start_field,
                end_field,
            } => {
                if target == collection {
                    let raw_start = record.get(start_field).filter(|v| !v.is_null());
                    let raw_end = record.get(end_field).filter(|v| !v.is_null());
                    match (raw_start, raw_end) {
                        (None, None) => {}
                        (Some(_), None) | (None, Some(_)) => {
                            return Err(MicroAppError::GuardrailRejected {
                                rule_id: rule.id.clone(),
                                reason: format!(
                                    "interval in '{collection}' must specify both '{start_field}' and '{end_field}'"
                                ),
                            });
                        }
                        (Some(s_val), Some(e_val)) => {
                            let Some(cand_start) = parse_guardrail_timestamp(s_val) else {
                                return Err(MicroAppError::GuardrailRejected {
                                    rule_id: rule.id.clone(),
                                    reason: format!(
                                        "invalid timestamp in '{start_field}' for NoTimeOverlap"
                                    ),
                                });
                            };
                            let Some(cand_end) = parse_guardrail_timestamp(e_val) else {
                                return Err(MicroAppError::GuardrailRejected {
                                    rule_id: rule.id.clone(),
                                    reason: format!(
                                        "invalid timestamp in '{end_field}' for NoTimeOverlap"
                                    ),
                                });
                            };
                            if cand_end <= cand_start {
                                return Err(MicroAppError::GuardrailRejected {
                                    rule_id: rule.id.clone(),
                                    reason: format!(
                                        "interval end '{end_field}' must be strictly after '{start_field}'"
                                    ),
                                });
                            }
                            for (idx, ex) in existing_records.iter().enumerate() {
                                if skip_index == Some(idx) {
                                    continue;
                                }
                                let Some(obj) = ex.as_object() else {
                                    continue;
                                };
                                let Some(ex_start) =
                                    obj.get(start_field).and_then(parse_guardrail_timestamp)
                                else {
                                    continue;
                                };
                                let Some(ex_end) =
                                    obj.get(end_field).and_then(parse_guardrail_timestamp)
                                else {
                                    continue;
                                };
                                if cand_start < ex_end && ex_start < cand_end {
                                    return Err(MicroAppError::GuardrailRejected {
                                        rule_id: rule.id.clone(),
                                        reason: format!(
                                            "time interval in '{collection}' overlaps existing record #{idx}"
                                        ),
                                    });
                                }
                            }
                        }
                    }
                }
            }
            GuardrailCheck::ForbidNetworkEgress | GuardrailCheck::RequireLocalStorageOnly => {}
        }
    }
    if !has_explicit_max_records_for_collection
        && skip_index.is_none()
        && existing_collection_len >= DEFAULT_MAX_RECORDS_PER_COLLECTION
    {
        return Err(MicroAppError::GuardrailRejected {
            rule_id: "default_max_records_per_collection".to_string(),
            reason: format!(
                "collection '{collection}' reached default max limit of {DEFAULT_MAX_RECORDS_PER_COLLECTION} records"
            ),
        });
    }
    Ok(())
}

fn parse_guardrail_timestamp(val: &serde_json::Value) -> Option<f64> {
    match val {
        serde_json::Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        serde_json::Value::String(s) => parse_timestamp_str(s.trim()),
        _ => None,
    }
}

fn parse_timestamp_str(s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    // 1. Try ISO-8601 date-time: YYYY-MM-DD[T ]HH:MM[:SS][Z|[+-]HH:MM]
    if s.len() >= 16 && (s.as_bytes()[10] == b'T' || s.as_bytes()[10] == b' ') {
        return parse_iso8601_utc_secs(s).map(|sec| sec as f64);
    }
    // 2. Try time-of-day: HH:MM[:SS]
    if s.contains(':') && !s.contains('-') {
        return parse_hhmmss_secs(s).map(|sec| sec as f64);
    }
    // 3. Try pure numeric string (e.g. Unix epoch seconds).
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn parse_hhmmss_secs(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let h: i64 = parts[0].parse().ok()?;
    let m: i64 = parts[1].parse().ok()?;
    let sec: i64 = if parts.len() == 3 {
        parts[2].parse().ok()?
    } else {
        0
    };
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) || !(0..=59).contains(&sec) {
        return None;
    }
    Some(h * 3_600 + m * 60 + sec)
}

fn parse_iso8601_utc_secs(s: &str) -> Option<i64> {
    let date_part = s.get(..10)?;
    let sep = *s.as_bytes().get(10)?;
    if sep != b'T' && sep != b' ' {
        return None;
    }
    let mut dp = date_part.split('-');
    let year: i64 = dp.next()?.parse().ok()?;
    let month: u32 = dp.next()?.parse().ok()?;
    let day: u32 = dp.next()?.parse().ok()?;
    if dp.next().is_some() || !(1..=12).contains(&month) {
        return None;
    }
    let max_day = days_in_month(year, month);
    if day == 0 || day > max_day {
        return None;
    }

    let rest = &s[11..];
    let (time_part, tz_offset_secs) = if let Some(stripped) = rest.strip_suffix('Z') {
        (stripped, 0i64)
    } else if let Some(pos) = rest.rfind(['+', '-']) {
        // Ensure '+'/'-' is after HH:MM (index >= 5).
        if pos >= 5 {
            let sign = if rest.as_bytes()[pos] == b'-' { -1 } else { 1 };
            let off_str = &rest[pos + 1..];
            let mut op = off_str.split(':');
            let oh: i64 = op.next()?.parse().ok()?;
            let om: i64 = op.next()?.parse().ok()?;
            if op.next().is_some() || !(0..=23).contains(&oh) || !(0..=59).contains(&om) {
                return None;
            }
            (&rest[..pos], sign * (oh * 3_600 + om * 60))
        } else {
            return None;
        }
    } else {
        (rest, 0i64)
    };

    // Strip optional fractional seconds (e.g. ".000") before parsing HH:MM[:SS].
    let clean_time = time_part.split('.').next().unwrap_or(time_part);
    let tod_secs = parse_hhmmss_secs(clean_time)?;
    let epoch_days = days_from_civil(year, month as i64, day as i64);
    Some(epoch_days * 86_400 + tod_secs - tz_offset_secs)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // Howard Hinnant's civil-to-days algorithm (pure integer math, Unix epoch 1970-01-01 = 0).
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Alias for [`serialize_swl_manifest`] rendering a deterministic `manifest.swl`.
pub fn to_manifest_swl(bundle: &MicroAppBundle) -> String {
    serialize_swl_manifest(bundle)
}

fn escape_swl_quoted(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:04x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn sanitize_swl_ident(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect()
}

/// Render a deterministic human-readable `manifest.swl` representation of a validated bundle.
pub fn serialize_swl_manifest(bundle: &MicroAppBundle) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "workflow \"{}\" {{\n  app_id: \"{}\"\n  version: {}\n  model: \"{}\"\n  kv_precision: \"{}\"\n",
        escape_swl_quoted(&bundle.swl_workflow.name),
        escape_swl_quoted(&bundle.id),
        bundle.version,
        escape_swl_quoted(&bundle.created_by_model),
        escape_swl_quoted(&bundle.kv_precision)
    ));
    if let Some(accent) = &bundle.accent_hex {
        out.push_str(&format!(
            "  accent_hex: \"{}\"\n",
            escape_swl_quoted(accent)
        ));
    }
    if let Some(template) = bundle.layout_template {
        out.push_str(&format!(
            "  layout_template: \"{}\"\n",
            template.wire_name()
        ));
    }

    out.push_str("  triggers: [\n");
    for trigger in &bundle.swl_workflow.triggers {
        match trigger {
            SwlTrigger::VoicePhrase { phrase, action_id } => {
                out.push_str(&format!(
                    "    voice_phrase(\"{}\") -> {}\n",
                    escape_swl_quoted(phrase),
                    sanitize_swl_ident(action_id)
                ));
            }
            SwlTrigger::ButtonTap {
                button_id,
                action_id,
            } => {
                out.push_str(&format!(
                    "    button_tap({}) -> {}\n",
                    sanitize_swl_ident(button_id),
                    sanitize_swl_ident(action_id)
                ));
            }
            SwlTrigger::DailyReminder {
                hour,
                minute,
                label,
                action_id,
            } => {
                out.push_str(&format!(
                    "    daily_reminder({hour:02}:{minute:02}, \"{}\") -> {}\n",
                    escape_swl_quoted(label),
                    sanitize_swl_ident(action_id)
                ));
            }
        }
    }
    out.push_str("  ]\n");

    out.push_str("  actions: [\n");
    for action in &bundle.swl_workflow.actions {
        match action {
            SwlAction::AppendRecord {
                id,
                collection,
                fields,
            } => {
                let safe_fields: Vec<String> =
                    fields.iter().map(|f| sanitize_swl_ident(f)).collect();
                out.push_str(&format!(
                    "    {}: append_record({}, [{}])\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(collection),
                    safe_fields.join(", ")
                ));
            }
            SwlAction::UpdateRecord {
                id,
                collection,
                key_field,
                fields,
            } => {
                let safe_fields: Vec<String> =
                    fields.iter().map(|f| sanitize_swl_ident(f)).collect();
                out.push_str(&format!(
                    "    {}: update_record({}, key={}, [{}])\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(collection),
                    sanitize_swl_ident(key_field),
                    safe_fields.join(", ")
                ));
            }
            SwlAction::ComputeSummary {
                id,
                source_collection,
                target_metric,
                operation,
            } => {
                out.push_str(&format!(
                    "    {}: compute_summary({} -> {}, {operation:?})\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(source_collection),
                    sanitize_swl_ident(target_metric)
                ));
            }
            SwlAction::SpeakText { id, template } => {
                out.push_str(&format!(
                    "    {}: speak_text(\"{}\")\n",
                    sanitize_swl_ident(id),
                    escape_swl_quoted(template)
                ));
            }
            SwlAction::ExportLocalFile {
                id,
                collection,
                format,
            } => {
                out.push_str(&format!(
                    "    {}: export_local_file({}, {format:?})\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(collection)
                ));
            }
            SwlAction::DeleteRecord {
                id,
                collection,
                key_field,
            } => {
                out.push_str(&format!(
                    "    {}: delete_record({}, key={})\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(collection),
                    sanitize_swl_ident(key_field)
                ));
            }
            SwlAction::ToggleRecordField {
                id,
                collection,
                key_field,
                field,
            } => {
                out.push_str(&format!(
                    "    {}: toggle_record_field({}, key={}, field={})\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(collection),
                    sanitize_swl_ident(key_field),
                    sanitize_swl_ident(field)
                ));
            }
            SwlAction::IncrementField {
                id,
                collection,
                key_field,
                field,
                delta,
            } => {
                out.push_str(&format!(
                    "    {}: increment_field({}, key={}, field={}, delta={delta})\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(collection),
                    sanitize_swl_ident(key_field),
                    sanitize_swl_ident(field)
                ));
            }
            SwlAction::SetStateValue {
                id,
                key,
                value_field,
            } => {
                out.push_str(&format!(
                    "    {}: set_state_value({} <- {})\n",
                    sanitize_swl_ident(id),
                    sanitize_swl_ident(key),
                    sanitize_swl_ident(value_field)
                ));
            }
            SwlAction::InvokePeripheral {
                id,
                interface,
                command,
                target_state_key,
                ..
            } => {
                let target_note = target_state_key
                    .as_deref()
                    .map(|k| format!(" -> kv:{k}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "    {id}: invoke_peripheral({interface}, {command}{target_note})\n"
                ));
            }
        }
    }
    out.push_str("  ]\n");

    out.push_str("  guardrails: [\n");
    for rule in &bundle.swl_workflow.guardrails {
        out.push_str(&format!(
            "    {}: {:?}\n",
            sanitize_swl_ident(&rule.id),
            rule.check
        ));
    }
    out.push_str("  ]\n}\n");
    out
}

/// Compute summary metrics from a local collection using deterministic local math.
pub fn compute_local_summary(
    records: &[serde_json::Value],
    numeric_field: Option<&str>,
    op: SummaryOp,
) -> f64 {
    if op == SummaryOp::Count {
        return records.len() as f64;
    }
    if op == SummaryOp::Streak {
        let mut streak = 0usize;
        for rec in records.iter().rev() {
            let Some(obj) = rec.as_object() else {
                break;
            };
            let active = if let Some(field) = numeric_field {
                match obj.get(field) {
                    Some(serde_json::Value::Bool(b)) => *b,
                    Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|v| v > 0.0),
                    Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
                    _ => false,
                }
            } else {
                obj.get("completed")
                    .or_else(|| obj.get("checked"))
                    .or_else(|| obj.get("done"))
                    .or_else(|| obj.get("taken"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true)
            };
            if active {
                streak += 1;
            } else {
                break;
            }
        }
        return streak as f64;
    }

    let values: Vec<f64> = records
        .iter()
        .filter_map(|rec| {
            let obj = rec.as_object()?;
            if let Some(field) = numeric_field {
                obj.get(field)?.as_f64()
            } else {
                obj.iter()
                    .find(|(k, v)| {
                        !matches!(k.as_str(), "timestamp_unix" | "id" | "version")
                            && v.as_f64().is_some()
                    })
                    .and_then(|(_, v)| v.as_f64())
                    .or_else(|| obj.values().find_map(serde_json::Value::as_f64))
            }
        })
        .filter(|v| v.is_finite())
        .collect();

    if values.is_empty() {
        return 0.0;
    }

    match op {
        SummaryOp::Count => records.len() as f64,
        SummaryOp::Sum => values.iter().sum(),
        SummaryOp::Average => values.iter().sum::<f64>() / (values.len() as f64),
        SummaryOp::Min => values.iter().copied().fold(f64::INFINITY, f64::min),
        SummaryOp::Max => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        SummaryOp::Latest => *values.last().unwrap_or(&0.0),
        SummaryOp::Streak => 0.0,
        SummaryOp::PercentOfGoal { goal } => {
            if !goal.is_finite() || goal <= 0.0 {
                0.0
            } else {
                let total: f64 = values.iter().sum();
                ((total / goal) * 100.0).clamp(0.0, 10_000.0)
            }
        }
    }
}

/// Count total nodes and maximum depth of a [`UiNode`] tree.
pub fn measure_ui_tree(node: &UiNode) -> (usize, usize) {
    fn walk(node: &UiNode, depth: usize, count: &mut usize, max_depth: &mut usize) {
        *count += 1;
        if depth > *max_depth {
            *max_depth = depth;
        }
        match node {
            UiNode::VStack { children, .. }
            | UiNode::HStack { children, .. }
            | UiNode::Grid { children, .. }
            | UiNode::Card { children, .. }
            | UiNode::Form { children, .. } => {
                for child in children {
                    walk(child, depth + 1, count, max_depth);
                }
            }
            UiNode::List { item_template, .. } => {
                walk(item_template, depth + 1, count, max_depth);
            }
            UiNode::TabGroup { tabs, .. } => {
                for tab in tabs {
                    walk(&tab.content, depth + 1, count, max_depth);
                }
            }
            _ => {}
        }
    }

    let mut count = 0;
    let mut max_depth = 0;
    walk(node, 1, &mut count, &mut max_depth);
    (count, max_depth)
}

#[allow(clippy::too_many_arguments)]
fn validate_ui_node(
    node: &UiNode,
    depth: usize,
    path: &str,
    privacy_mode: PrivacyMode,
    action_ids: &HashSet<String>,
    node_ids: &mut HashSet<String>,
    button_ids: &mut HashSet<String>,
    total_nodes: &mut usize,
) -> Result<(), MicroAppError> {
    if depth > MAX_UI_TREE_DEPTH {
        return Err(MicroAppError::MaxTreeDepthExceeded {
            depth,
            max: MAX_UI_TREE_DEPTH,
        });
    }
    *total_nodes += 1;
    if *total_nodes > MAX_UI_NODE_COUNT {
        return Err(MicroAppError::MaxNodeCountExceeded {
            count: *total_nodes,
            max: MAX_UI_NODE_COUNT,
        });
    }

    let id = node.id();
    check_identifier_field(&format!("{path}.id"), id)?;
    if !node_ids.insert(id.to_string()) {
        return Err(MicroAppError::DuplicateId {
            kind: "node",
            id: id.to_string(),
        });
    }

    match node {
        UiNode::VStack { children, .. } | UiNode::HStack { children, .. } => {
            for (idx, child) in children.iter().enumerate() {
                validate_ui_node(
                    child,
                    depth + 1,
                    &format!("{path}.children[{idx}]"),
                    privacy_mode,
                    action_ids,
                    node_ids,
                    button_ids,
                    total_nodes,
                )?;
            }
        }
        UiNode::Grid {
            columns,
            min_item_width,
            spacing,
            spans,
            children,
            ..
        } => {
            if let Some(cols) = columns {
                for (tier, count) in [
                    ("compact", cols.compact),
                    ("flagship", cols.flagship),
                    ("foldable", cols.foldable),
                    ("tablet", cols.tablet),
                ] {
                    if !(1..=12).contains(&count) {
                        return Err(MicroAppError::InvalidField {
                            field: format!("{path}.columns.{tier}"),
                            reason: format!("grid column count {count} must be within 1..=12"),
                        });
                    }
                }
            }
            if let Some(min_w) = min_item_width {
                if !min_w.is_finite() || *min_w <= 0.0 {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.min_item_width"),
                        reason: "min_item_width must be finite and > 0".to_string(),
                    });
                }
            }
            if let Some(gap) = spacing {
                if !gap.is_finite() || *gap < 0.0 {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.spacing"),
                        reason: "spacing must be finite and >= 0".to_string(),
                    });
                }
            }
            if let Some(span_list) = spans {
                for (idx, sp) in span_list.iter().enumerate() {
                    for (tier, count) in [
                        ("compact", sp.compact),
                        ("flagship", sp.flagship),
                        ("foldable", sp.foldable),
                        ("tablet", sp.tablet),
                    ] {
                        if !(1..=12).contains(&count) {
                            return Err(MicroAppError::InvalidField {
                                field: format!("{path}.spans[{idx}].{tier}"),
                                reason: format!("grid span {count} must be within 1..=12"),
                            });
                        }
                    }
                }
            }
            for (idx, child) in children.iter().enumerate() {
                validate_ui_node(
                    child,
                    depth + 1,
                    &format!("{path}.children[{idx}]"),
                    privacy_mode,
                    action_ids,
                    node_ids,
                    button_ids,
                    total_nodes,
                )?;
            }
        }
        UiNode::Card {
            title,
            subtitle,
            children,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.title"), title, privacy_mode)?;
            if let Some(sub) = subtitle {
                check_safe_text(&format!("{path}.subtitle"), sub, privacy_mode)?;
            }
            for (idx, child) in children.iter().enumerate() {
                validate_ui_node(
                    child,
                    depth + 1,
                    &format!("{path}.children[{idx}]"),
                    privacy_mode,
                    action_ids,
                    node_ids,
                    button_ids,
                    total_nodes,
                )?;
            }
        }
        UiNode::Text { content, style, .. } => {
            check_non_empty_and_safe(&format!("{path}.content"), content, privacy_mode)?;
            validate_template_bindings_fail_closed(&format!("{path}.content"), content)?;
            if let Some(st) = style {
                check_safe_text(&format!("{path}.style"), st, privacy_mode)?;
            }
        }
        UiNode::Markdown { content, .. } => {
            check_non_empty_and_safe(&format!("{path}.content"), content, privacy_mode)?;
            validate_template_bindings_fail_closed(&format!("{path}.content"), content)?;
        }
        UiNode::Metric {
            label,
            value_key,
            unit,
            trend_key,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            check_non_empty_and_safe(&format!("{path}.value_key"), value_key, privacy_mode)?;
            if let Some(u) = unit {
                check_safe_text(&format!("{path}.unit"), u, privacy_mode)?;
            }
            if let Some(t) = trend_key {
                check_safe_text(&format!("{path}.trend_key"), t, privacy_mode)?;
            }
        }
        UiNode::LineChart {
            title,
            series_key,
            x_field,
            y_field,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.title"), title, privacy_mode)?;
            check_non_empty_and_safe(&format!("{path}.series_key"), series_key, privacy_mode)?;
            check_non_empty_and_safe(&format!("{path}.x_field"), x_field, privacy_mode)?;
            check_non_empty_and_safe(&format!("{path}.y_field"), y_field, privacy_mode)?;
        }
        UiNode::List {
            title,
            collection_key,
            item_template,
            ..
        } => {
            if let Some(t) = title {
                check_safe_text(&format!("{path}.title"), t, privacy_mode)?;
            }
            check_non_empty_and_safe(
                &format!("{path}.collection_key"),
                collection_key,
                privacy_mode,
            )?;
            validate_ui_node(
                item_template,
                depth + 1,
                &format!("{path}.item_template"),
                privacy_mode,
                action_ids,
                node_ids,
                button_ids,
                total_nodes,
            )?;
        }
        UiNode::Table {
            title,
            collection_key,
            columns,
            ..
        } => {
            if let Some(t) = title {
                check_safe_text(&format!("{path}.title"), t, privacy_mode)?;
            }
            check_non_empty_and_safe(
                &format!("{path}.collection_key"),
                collection_key,
                privacy_mode,
            )?;
            if columns.is_empty() {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.columns"),
                    reason: "Table must define at least one column".to_string(),
                });
            }
            for (idx, col) in columns.iter().enumerate() {
                check_non_empty_and_safe(
                    &format!("{path}.columns[{idx}].key"),
                    &col.key,
                    privacy_mode,
                )?;
                check_non_empty_and_safe(
                    &format!("{path}.columns[{idx}].label"),
                    &col.label,
                    privacy_mode,
                )?;
            }
        }
        UiNode::Form {
            title,
            submit_action_id,
            children,
            ..
        } => {
            if let Some(t) = title {
                check_safe_text(&format!("{path}.title"), t, privacy_mode)?;
            }
            require_action(
                action_ids,
                submit_action_id,
                &format!("{path}.submit_action_id"),
            )?;
            for (idx, child) in children.iter().enumerate() {
                validate_ui_node(
                    child,
                    depth + 1,
                    &format!("{path}.children[{idx}]"),
                    privacy_mode,
                    action_ids,
                    node_ids,
                    button_ids,
                    total_nodes,
                )?;
            }
        }
        UiNode::TextInput {
            field_key,
            label,
            placeholder,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.field_key"), field_key, privacy_mode)?;
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            if let Some(ph) = placeholder {
                check_safe_text(&format!("{path}.placeholder"), ph, privacy_mode)?;
            }
        }
        UiNode::Toggle {
            field_key, label, ..
        } => {
            check_non_empty_and_safe(&format!("{path}.field_key"), field_key, privacy_mode)?;
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
        }
        UiNode::Button {
            id,
            label,
            action_id,
            style,
        } => {
            button_ids.insert(id.clone());
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            require_action(action_ids, action_id, &format!("{path}.action_id"))?;
            if let Some(st) = style {
                check_safe_text(&format!("{path}.style"), st, privacy_mode)?;
            }
        }
        UiNode::Timer {
            label,
            duration_seconds,
            on_complete_action_id,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            if *duration_seconds == 0 || *duration_seconds > 86_400 {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.duration_seconds"),
                    reason: "timer duration must be between 1 and 86400 seconds".to_string(),
                });
            }
            if let Some(action_id) = on_complete_action_id {
                require_action(
                    action_ids,
                    action_id,
                    &format!("{path}.on_complete_action_id"),
                )?;
            }
        }
        UiNode::VoicePromptButton {
            id,
            label,
            prompt_hint,
            action_id,
        } => {
            button_ids.insert(id.clone());
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            if let Some(hint) = prompt_hint {
                check_safe_text(&format!("{path}.prompt_hint"), hint, privacy_mode)?;
            }
            require_action(action_ids, action_id, &format!("{path}.action_id"))?;
        }
        UiNode::TabGroup {
            tabs,
            active_tab_id,
            ..
        } => {
            if tabs.is_empty() {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.tabs"),
                    reason: "TabGroup must declare at least one tab".to_string(),
                });
            }
            let mut tab_ids = HashSet::new();
            for (idx, tab) in tabs.iter().enumerate() {
                let tab_path = format!("{path}.tabs[{idx}]");
                check_non_empty_and_safe(&format!("{tab_path}.id"), &tab.id, privacy_mode)?;
                if !tab_ids.insert(tab.id.clone()) {
                    return Err(MicroAppError::DuplicateId {
                        kind: "node",
                        id: tab.id.clone(),
                    });
                }
                check_non_empty_and_safe(&format!("{tab_path}.title"), &tab.title, privacy_mode)?;
                if let Some(icon) = &tab.icon {
                    check_safe_text(&format!("{tab_path}.icon"), icon, privacy_mode)?;
                }
                validate_ui_node(
                    &tab.content,
                    depth + 1,
                    &format!("{tab_path}.content"),
                    privacy_mode,
                    action_ids,
                    node_ids,
                    button_ids,
                    total_nodes,
                )?;
            }
            if let Some(active) = active_tab_id {
                if !tab_ids.contains(active) {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.active_tab_id"),
                        reason: format!("active_tab_id '{active}' does not match any declared tab"),
                    });
                }
            }
        }
        UiNode::Slider {
            label,
            field,
            min,
            max,
            step,
            value,
            unit,
            action_id,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            check_identifier_field(&format!("{path}.field"), field)?;
            if !min.is_finite() || !max.is_finite() || min >= max {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.min"),
                    reason: "Slider requires finite bounds with min < max".to_string(),
                });
            }
            if !step.is_finite() || *step <= 0.0 {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.step"),
                    reason: "Slider step must be finite and > 0".to_string(),
                });
            }
            if !value.is_finite() || *value < *min || *value > *max {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.value"),
                    reason: format!("Slider value {value} must lie within [{min}, {max}]"),
                });
            }
            if let Some(u) = unit {
                check_safe_text(&format!("{path}.unit"), u, privacy_mode)?;
            }
            if let Some(aid) = action_id {
                require_action(action_ids, aid, &format!("{path}.action_id"))?;
            }
        }
        UiNode::ProgressBar {
            label,
            value_key,
            goal,
            unit,
            accent_hex,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            check_non_empty_and_safe(&format!("{path}.value_key"), value_key, privacy_mode)?;
            if !goal.is_finite() || *goal <= 0.0 {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.goal"),
                    reason: "ProgressBar goal must be finite and > 0".to_string(),
                });
            }
            if let Some(u) = unit {
                check_safe_text(&format!("{path}.unit"), u, privacy_mode)?;
            }
            if let Some(hex_color) = accent_hex {
                check_hex_color(&format!("{path}.accent_hex"), hex_color)?;
            }
        }
        UiNode::BarChart {
            title,
            collection,
            x_field,
            y_field,
            max_bars,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.title"), title, privacy_mode)?;
            check_identifier_field(&format!("{path}.collection"), collection)?;
            check_identifier_field(&format!("{path}.x_field"), x_field)?;
            check_identifier_field(&format!("{path}.y_field"), y_field)?;
            if *max_bars == 0 || *max_bars > 128 {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.max_bars"),
                    reason: "BarChart max_bars must be between 1 and 128".to_string(),
                });
            }
        }
        UiNode::Checklist {
            title,
            collection,
            label_field,
            checked_field,
            toggle_action_id,
            add_action_id,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.title"), title, privacy_mode)?;
            check_identifier_field(&format!("{path}.collection"), collection)?;
            check_identifier_field(&format!("{path}.label_field"), label_field)?;
            check_identifier_field(&format!("{path}.checked_field"), checked_field)?;
            require_action(
                action_ids,
                toggle_action_id,
                &format!("{path}.toggle_action_id"),
            )?;
            if let Some(add_aid) = add_action_id {
                require_action(action_ids, add_aid, &format!("{path}.add_action_id"))?;
            }
        }
        UiNode::NumberInput {
            label,
            field,
            placeholder,
            min,
            max,
            step,
            unit,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            check_identifier_field(&format!("{path}.field"), field)?;
            if let Some(ph) = placeholder {
                check_safe_text(&format!("{path}.placeholder"), ph, privacy_mode)?;
            }
            if let Some(u) = unit {
                check_safe_text(&format!("{path}.unit"), u, privacy_mode)?;
            }
            if let Some(lo) = min {
                if !lo.is_finite() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.min"),
                        reason: "NumberInput min must be finite".to_string(),
                    });
                }
            }
            if let Some(hi) = max {
                if !hi.is_finite() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.max"),
                        reason: "NumberInput max must be finite".to_string(),
                    });
                }
            }
            if let (Some(lo), Some(hi)) = (min, max) {
                if lo > hi {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.min"),
                        reason: "NumberInput min must be <= max".to_string(),
                    });
                }
            }
            if let Some(st) = step {
                if !st.is_finite() || *st <= 0.0 {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.step"),
                        reason: "NumberInput step must be finite and > 0".to_string(),
                    });
                }
            }
        }
        UiNode::SegmentedControl {
            label,
            field,
            options,
            selected,
            action_id,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            check_identifier_field(&format!("{path}.field"), field)?;
            if options.is_empty() || options.len() > 12 {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.options"),
                    reason: "SegmentedControl must declare between 1 and 12 options".to_string(),
                });
            }
            for (idx, opt) in options.iter().enumerate() {
                check_non_empty_and_safe(&format!("{path}.options[{idx}]"), opt, privacy_mode)?;
            }
            if let Some(sel) = selected {
                if !options.iter().any(|o| o == sel) {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{path}.selected"),
                        reason: format!("selected option '{sel}' is not in options"),
                    });
                }
            }
            if let Some(aid) = action_id {
                require_action(action_ids, aid, &format!("{path}.action_id"))?;
            }
        }
        UiNode::DatePicker { label, field, .. } => {
            check_non_empty_and_safe(&format!("{path}.label"), label, privacy_mode)?;
            check_identifier_field(&format!("{path}.field"), field)?;
        }
        UiNode::SearchBar {
            placeholder,
            target_collection,
            filter_fields,
            ..
        } => {
            check_non_empty_and_safe(&format!("{path}.placeholder"), placeholder, privacy_mode)?;
            check_identifier_field(&format!("{path}.target_collection"), target_collection)?;
            if filter_fields.is_empty() {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.filter_fields"),
                    reason: "SearchBar requires at least one filter field".to_string(),
                });
            }
            for (idx, f) in filter_fields.iter().enumerate() {
                check_identifier_field(&format!("{path}.filter_fields[{idx}]"), f)?;
            }
        }
        UiNode::SuggestionChips {
            title,
            source_key,
            max_chips,
            action_id,
            ..
        } => {
            if let Some(t) = title {
                check_safe_text(&format!("{path}.title"), t, privacy_mode)?;
            }
            check_identifier_field(&format!("{path}.source_key"), source_key)?;
            if *max_chips == 0 || *max_chips > 6 {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.max_chips"),
                    reason: "SuggestionChips max_chips must be between 1 and 6".to_string(),
                });
            }
            if let Some(aid) = action_id {
                require_action(action_ids, aid, &format!("{path}.action_id"))?;
            }
        }
        UiNode::KanbanBoard {
            title,
            collection,
            title_field,
            status_field,
            columns,
            move_action_id,
            add_action_id,
            ..
        } => {
            if let Some(t) = title {
                check_safe_text(&format!("{path}.title"), t, privacy_mode)?;
            }
            check_identifier_field(&format!("{path}.collection"), collection)?;
            check_identifier_field(&format!("{path}.title_field"), title_field)?;
            check_identifier_field(&format!("{path}.status_field"), status_field)?;
            if columns.is_empty() || columns.len() > 8 {
                return Err(MicroAppError::InvalidField {
                    field: format!("{path}.columns"),
                    reason: "KanbanBoard must declare between 1 and 8 columns".to_string(),
                });
            }
            for (idx, col) in columns.iter().enumerate() {
                check_non_empty_and_safe(&format!("{path}.columns[{idx}]"), col, privacy_mode)?;
            }
            if let Some(aid) = move_action_id {
                require_action(action_ids, aid, &format!("{path}.move_action_id"))?;
            }
            if let Some(aid) = add_action_id {
                require_action(action_ids, aid, &format!("{path}.add_action_id"))?;
            }
        }
        UiNode::FlashcardDeck {
            title,
            collection,
            front_field,
            back_field,
            stability_field,
            difficulty_field,
            due_field,
            review_action_id,
            ..
        } => {
            if let Some(t) = title {
                check_safe_text(&format!("{path}.title"), t, privacy_mode)?;
            }
            check_identifier_field(&format!("{path}.collection"), collection)?;
            check_identifier_field(&format!("{path}.front_field"), front_field)?;
            check_identifier_field(&format!("{path}.back_field"), back_field)?;
            check_identifier_field(&format!("{path}.stability_field"), stability_field)?;
            check_identifier_field(&format!("{path}.difficulty_field"), difficulty_field)?;
            check_identifier_field(&format!("{path}.due_field"), due_field)?;
            if let Some(aid) = review_action_id {
                require_action(action_ids, aid, &format!("{path}.review_action_id"))?;
            }
        }
    }

    Ok(())
}

/// Strictly validate a 6-digit RGB hex color (`#[0-9a-fA-F]{6}`).
pub fn validate_hex_color(value: &str) -> Result<(), MicroAppError> {
    check_hex_color("accent_hex", value)
}

fn check_hex_color(field: &str, value: &str) -> Result<(), MicroAppError> {
    let bytes = value.as_bytes();
    let valid =
        bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit);
    if !valid {
        return Err(MicroAppError::InvalidField {
            field: field.to_string(),
            reason: format!("invalid hex color '{value}': expected #[0-9a-fA-F]{{6}}"),
        });
    }
    Ok(())
}

fn require_action(
    action_ids: &HashSet<String>,
    action_id: &str,
    field: &str,
) -> Result<(), MicroAppError> {
    if action_id.trim().is_empty() || !action_ids.contains(action_id) {
        return Err(MicroAppError::DanglingReference {
            source_field: field.to_string(),
            target_kind: "action",
            target_id: action_id.to_string(),
        });
    }
    Ok(())
}

pub(crate) fn check_safe_text_for_runtime(
    field: &str,
    value: &str,
    privacy_mode: PrivacyMode,
) -> Result<(), MicroAppError> {
    check_safe_text(field, value, privacy_mode)
}

pub(crate) fn check_identifier_field_for_runtime(
    field: &str,
    value: &str,
) -> Result<(), MicroAppError> {
    check_identifier_field(field, value)
}

fn check_identifier_field(field: &str, value: &str) -> Result<(), MicroAppError> {
    let valid = !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid {
        return Err(MicroAppError::SecurityViolation {
            field: field.to_string(),
            reason: format!(
                "identifier '{value}' must match [a-zA-Z0-9_-]{{1,64}} with zero path separators"
            ),
        });
    }
    Ok(())
}

fn check_non_empty_and_safe(
    field: &str,
    value: &str,
    privacy_mode: PrivacyMode,
) -> Result<(), MicroAppError> {
    if value.trim().is_empty() {
        return Err(MicroAppError::InvalidField {
            field: field.to_string(),
            reason: "must not be empty".to_string(),
        });
    }
    check_safe_text(field, value, privacy_mode)
}

fn contains_scheme_at_boundary(haystack: &str, scheme: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut search_from = 0usize;
    while let Some(rel_idx) = haystack[search_from..].find(scheme) {
        let abs_idx = search_from + rel_idx;
        let at_boundary = abs_idx == 0 || !bytes[abs_idx - 1].is_ascii_alphanumeric();
        if at_boundary {
            return true;
        }
        search_from = abs_idx + scheme.len();
    }
    false
}

fn extract_markdown_link_targets(input: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b']' && bytes[i + 1] == b'(' {
            let start = i + 2;
            let mut depth = 1usize;
            let mut j = start;
            while j < bytes.len() && depth > 0 {
                match bytes[j] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            targets.push(&input[start..j]);
            i = if j < bytes.len() { j + 1 } else { j };
            continue;
        }
        if bytes[i] == b'<' {
            let start = i + 1;
            if let Some(rel_end) = input[start..].find('>') {
                targets.push(&input[start..start + rel_end]);
                i = start + rel_end + 1;
                continue;
            }
        }
        i += 1;
    }
    targets
}

fn is_hidden_unicode_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

fn check_safe_text(
    field: &str,
    value: &str,
    privacy_mode: PrivacyMode,
) -> Result<(), MicroAppError> {
    if value.contains('\0') {
        return Err(MicroAppError::SecurityViolation {
            field: field.to_string(),
            reason: "embedded NUL byte is forbidden".to_string(),
        });
    }

    let lower = value.to_ascii_lowercase();
    let no_ctrl: String = value
        .chars()
        .filter(|c| !c.is_ascii_control() && !is_hidden_unicode_format_char(*c))
        .collect();
    let no_ctrl_lower = no_ctrl.to_ascii_lowercase();

    // Reject script / WebView / dynamic evaluation vectors (App Store 2.5.2).
    const FORBIDDEN_SCRIPT_PATTERNS: &[(&str, &str)] = &[
        ("<script", "embedded <script> tag is forbidden"),
        ("</script", "embedded </script> tag is forbidden"),
        ("<iframe", "embedded <iframe> tag is forbidden"),
        ("javascript:", "javascript: URI is forbidden"),
        ("vbscript:", "vbscript: URI is forbidden"),
        ("data:text/html", "HTML data URI is forbidden"),
        ("data:image/svg+xml", "SVG data URI is forbidden"),
        ("eval(", "dynamic eval() is forbidden"),
        ("new function(", "dynamic Function constructor is forbidden"),
        ("document.cookie", "DOM cookie access is forbidden"),
        ("window.location", "DOM location redirect is forbidden"),
        ("xmlhttprequest", "XMLHttpRequest exfiltration is forbidden"),
        ("fetch(", "fetch() network call is forbidden"),
        ("websocket", "WebSocket network call is forbidden"),
        ("onclick=", "inline HTML event handler is forbidden"),
        ("onerror=", "inline HTML event handler is forbidden"),
        ("onload=", "inline HTML event handler is forbidden"),
    ];
    for (pat, reason) in FORBIDDEN_SCRIPT_PATTERNS {
        if lower.contains(pat) || no_ctrl_lower.contains(pat) {
            return Err(MicroAppError::SecurityViolation {
                field: field.to_string(),
                reason: (*reason).to_string(),
            });
        }
    }

    // Reject shell / command execution payloads.
    const FORBIDDEN_SHELL_PATTERNS: &[(&str, &str)] = &[
        ("$(", "shell command substitution '$(' is forbidden"),
        ("`", "shell backtick execution is forbidden"),
        ("/bin/sh", "shell interpreter path is forbidden"),
        ("/bin/bash", "shell interpreter path is forbidden"),
        ("cmd.exe", "Windows command interpreter is forbidden"),
        ("powershell", "PowerShell execution is forbidden"),
        ("os.system(", "OS command execution is forbidden"),
        ("subprocess", "subprocess execution is forbidden"),
        ("exec(", "exec() invocation is forbidden"),
        ("system(", "system() invocation is forbidden"),
        ("curl ", "shell curl exfiltration is forbidden"),
        ("wget ", "shell wget exfiltration is forbidden"),
        ("rm -rf", "destructive shell command is forbidden"),
    ];
    for (pat, reason) in FORBIDDEN_SHELL_PATTERNS {
        if lower.contains(pat) || no_ctrl_lower.contains(pat) {
            return Err(MicroAppError::SecurityViolation {
                field: field.to_string(),
                reason: (*reason).to_string(),
            });
        }
    }

    // Reject non-HTTP arbitrary URI dispatch schemes (`shortcuts://`, `file://`, `intent://`)
    // plus scheme-boundary colon schemes (`mailto:`, `sms:`, `tel:`).
    const FORBIDDEN_URI_SLASH_SCHEMES: &[(&str, &str)] = &[
        ("shortcuts://", "shortcuts:// URI scheme is forbidden"),
        ("file://", "file:// URI scheme is forbidden"),
        ("intent://", "intent:// URI scheme is forbidden"),
    ];
    for (scheme, reason) in FORBIDDEN_URI_SLASH_SCHEMES {
        if lower.contains(scheme) || no_ctrl_lower.contains(scheme) {
            return Err(MicroAppError::SecurityViolation {
                field: field.to_string(),
                reason: (*reason).to_string(),
            });
        }
    }

    const FORBIDDEN_COLON_SCHEMES: &[(&str, &str)] = &[
        ("mailto:", "mailto: URI scheme is forbidden"),
        ("sms:", "sms: URI scheme is forbidden"),
        ("tel:", "tel: URI scheme is forbidden"),
    ];
    for (scheme, reason) in FORBIDDEN_COLON_SCHEMES {
        if contains_scheme_at_boundary(&lower, scheme)
            || contains_scheme_at_boundary(&no_ctrl_lower, scheme)
        {
            return Err(MicroAppError::SecurityViolation {
                field: field.to_string(),
                reason: (*reason).to_string(),
            });
        }
    }

    // Inspect Markdown link targets `](...)` and autolinks `<...>` with whitespace and
    // control chars stripped so obfuscated `[tap](tel :+1555)` / `[tap](shortcuts ://...)`
    // cannot smuggle forbidden URI schemes.
    for target in extract_markdown_link_targets(value) {
        let compact: String = target
            .chars()
            .filter(|c| {
                !c.is_ascii_control() && !c.is_whitespace() && !is_hidden_unicode_format_char(*c)
            })
            .collect::<String>()
            .to_ascii_lowercase();
        for scheme in [
            "javascript:",
            "vbscript:",
            "data:",
            "shortcuts://",
            "file://",
            "intent://",
            "ws://",
            "wss://",
            "ftp://",
        ] {
            if compact.starts_with(scheme) || compact.contains(scheme) {
                return Err(MicroAppError::SecurityViolation {
                    field: field.to_string(),
                    reason: format!("disallowed URI scheme in Markdown target '{target}'"),
                });
            }
        }
        for scheme in ["mailto:", "sms:", "tel:"] {
            if compact.starts_with(scheme) || contains_scheme_at_boundary(&compact, scheme) {
                return Err(MicroAppError::SecurityViolation {
                    field: field.to_string(),
                    reason: format!("disallowed URI scheme in Markdown target '{target}'"),
                });
            }
        }
        for scheme in ["http://", "https://"] {
            if let Some(pos) = compact.find(scheme) {
                let candidate = &compact[pos..];
                if privacy_mode == PrivacyMode::SovereignDeviceOnly {
                    return Err(MicroAppError::SecurityViolation {
                        field: field.to_string(),
                        reason: format!(
                            "external URL '{candidate}' is forbidden in SovereignDeviceOnly mode"
                        ),
                    });
                }
                let tier = classify_endpoint_privacy_tier(candidate);
                if !matches!(
                    tier,
                    EndpointPrivacyTier::SovereignLoopback | EndpointPrivacyTier::PrivateLanCompute
                ) {
                    return Err(MicroAppError::SecurityViolation {
                        field: field.to_string(),
                        reason: format!("external cloud callback URL '{candidate}' is forbidden"),
                    });
                }
            }
        }
    }

    // Reject embedded URLs / external callbacks (also checking control-char-stripped text).
    const URL_SCHEMES: &[&str] = &["http://", "https://", "ws://", "wss://", "ftp://"];
    for (haystack_raw, haystack_lower) in [(value, &lower), (no_ctrl.as_str(), &no_ctrl_lower)] {
        for scheme in URL_SCHEMES {
            let mut search_from = 0usize;
            while let Some(rel_idx) = haystack_lower[search_from..].find(scheme) {
                let abs_idx = search_from + rel_idx;
                let candidate = haystack_raw[abs_idx..]
                    .split(|c: char| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '}' | ',' | ';')
                    })
                    .next()
                    .unwrap_or("");
                if privacy_mode == PrivacyMode::SovereignDeviceOnly {
                    return Err(MicroAppError::SecurityViolation {
                        field: field.to_string(),
                        reason: format!(
                            "external URL '{candidate}' is forbidden in SovereignDeviceOnly mode"
                        ),
                    });
                }
                // Even in AllowPrivateLanPairing mode, declarative bundles may never embed
                // non-LAN public/cloud callbacks or websocket/ftp schemes.
                if *scheme != "http://" && *scheme != "https://" {
                    return Err(MicroAppError::SecurityViolation {
                        field: field.to_string(),
                        reason: format!("disallowed URL scheme in '{candidate}'"),
                    });
                }
                let tier = classify_endpoint_privacy_tier(candidate);
                if !matches!(
                    tier,
                    EndpointPrivacyTier::SovereignLoopback | EndpointPrivacyTier::PrivateLanCompute
                ) {
                    return Err(MicroAppError::SecurityViolation {
                        field: field.to_string(),
                        reason: format!("external cloud callback URL '{candidate}' is forbidden"),
                    });
                }
                search_from = abs_idx + scheme.len();
            }
        }
    }

    Ok(())
}

/// Summary metadata describing an installed Micro-App for list views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MicroAppSummary {
    /// Stable bundle ID.
    pub id: String,
    /// User-visible title.
    pub title: String,
    /// Active bundle version.
    pub version: u64,
    /// Description.
    pub description: String,
    /// Optional theme accent hex color (`#RRGGBB`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hex: Option<String>,
    /// Model that created or last edited the bundle.
    pub created_by_model: String,
    /// KV-cache precision recorded on the bundle.
    pub kv_precision: String,
    /// Available rollback snapshot versions (ascending).
    pub snapshot_versions: Vec<u64>,
    /// Extra UI statistics (`nodes`, `depth`).
    pub ui_stats: BTreeMap<String, usize>,
}

fn canonicalize_and_validate_action_value(
    field_path: &str,
    value: &serde_json::Value,
    privacy_mode: PrivacyMode,
) -> Result<serde_json::Value, MicroAppError> {
    validate_action_json_depth_and_fields(field_path, value)?;
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) => Ok(value.clone()),
        serde_json::Value::Number(n) => {
            if n.as_f64().is_none_or(|f| !f.is_finite()) {
                return Err(MicroAppError::InvalidField {
                    field: field_path.to_string(),
                    reason: "numeric action input must be finite".to_string(),
                });
            }
            Ok(serde_json::Value::Number(n.clone()))
        }
        serde_json::Value::String(s) => {
            check_safe_text(field_path, s, privacy_mode)?;
            Ok(serde_json::Value::String(s.clone()))
        }
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (idx, item) in items.iter().enumerate() {
                out.push(canonicalize_and_validate_action_value(
                    &format!("{field_path}[{idx}]"),
                    item,
                    privacy_mode,
                )?);
            }
            Ok(serde_json::Value::Array(out))
        }
        serde_json::Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                let sub_path = format!("{field_path}.{k}");
                check_identifier_field(&sub_path, k)?;
                sorted.insert(
                    k.clone(),
                    canonicalize_and_validate_action_value(&sub_path, v, privacy_mode)?,
                );
            }
            let mut canonical_map = serde_json::Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                canonical_map.insert(k, v);
            }
            Ok(serde_json::Value::Object(canonical_map))
        }
    }
}

/// Fail-closed classifier for SWL action kinds (`P1 #8`): unknown action kinds classify as
/// [`MicroAppLogicClassification::BlockedUnknownLogic`] and NEVER default to `Safe`.
pub fn classify_action_kind_fail_closed(
    location: &str,
    action_kind: &str,
) -> MicroAppLogicClassification {
    let trimmed = action_kind.trim();
    if !trimmed.is_empty()
        && trimmed == action_kind
        && CANONICAL_SWL_ACTION_TYPES.contains(&action_kind)
    {
        MicroAppLogicClassification::Safe
    } else {
        MicroAppLogicClassification::BlockedUnknownLogic {
            location: location.to_string(),
            token: action_kind.to_string(),
        }
    }
}

/// Fail-closed classifier for declarative expression / summary operators (`P1 #8`):
/// unrecognized expression operators classify as [`MicroAppLogicClassification::BlockedUnknownLogic`].
pub fn classify_expression_operator_fail_closed(
    location: &str,
    operator: &str,
) -> MicroAppLogicClassification {
    let trimmed = operator.trim();
    if !trimmed.is_empty()
        && trimmed == operator
        && CANONICAL_EXPRESSION_OPERATORS.contains(&operator)
    {
        MicroAppLogicClassification::Safe
    } else {
        MicroAppLogicClassification::BlockedUnknownLogic {
            location: location.to_string(),
            token: operator.to_string(),
        }
    }
}

/// Validate `{{...}}` template interpolations fail-closed (`P1 #8`).
///
/// Only plain state/field identifier bindings (`{{field_name}}` or `{{record.field}}` matching
/// `[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,63}` with no `..` or trailing `.`) are permitted. Any
/// unrecognized expression operator (`+`, `*`, `|>`, `fn()`, `? :`, `&&`, `||`, `$`, unclosed `{{`)
/// is rejected with [`MicroAppError::BlockedUnknownLogic`].
pub fn validate_template_bindings_fail_closed(
    field: &str,
    text: &str,
) -> Result<(), MicroAppError> {
    let mut rest = text;
    while let Some(open_idx) = rest.find("{{") {
        let after_open = &rest[open_idx + 2..];
        let Some(close_idx) = after_open.find("}}") else {
            return Err(MicroAppError::BlockedUnknownLogic {
                location: field.to_string(),
                token: "unclosed '{{' template expression".to_string(),
            });
        };
        let raw_expr = &after_open[..close_idx];
        let expr = raw_expr.trim();
        let valid_binding = !expr.is_empty()
            && expr.len() <= 64
            && expr
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !expr.ends_with('.')
            && !expr.contains("..")
            && expr
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.');
        if !valid_binding {
            return Err(MicroAppError::BlockedUnknownLogic {
                location: field.to_string(),
                token: raw_expr.to_string(),
            });
        }
        rest = &after_open[close_idx + 2..];
    }
    Ok(())
}

/// Inspect raw Micro-App JSON before deserialization and classify any unknown top-level field,
/// unknown action/trigger/guardrail/widget kind, or unrecognized expression operator as
/// [`MicroAppLogicClassification::BlockedUnknownLogic`] (`P1 #8`, fail-closed).
pub fn preflight_classify_micro_app_json_fail_closed(
    raw_bundle: &serde_json::Value,
) -> MicroAppLogicClassification {
    let Some(root_obj) = raw_bundle.as_object() else {
        return MicroAppLogicClassification::BlockedUnknownLogic {
            location: "$".to_string(),
            token: "non_object_bundle_root".to_string(),
        };
    };

    for key in root_obj.keys() {
        if !CANONICAL_MICRO_APP_ROOT_KEYS.contains(&key.as_str()) {
            return MicroAppLogicClassification::BlockedUnknownLogic {
                location: format!("$.{key}"),
                token: key.clone(),
            };
        }
    }

    let Some(workflow_obj) = root_obj
        .get("swl_workflow")
        .and_then(serde_json::Value::as_object)
    else {
        return MicroAppLogicClassification::BlockedUnknownLogic {
            location: "swl_workflow".to_string(),
            token: "missing_or_non_object_swl_workflow".to_string(),
        };
    };

    for wf_key in workflow_obj.keys() {
        if !matches!(
            wf_key.as_str(),
            "name" | "triggers" | "actions" | "guardrails"
        ) {
            return MicroAppLogicClassification::BlockedUnknownLogic {
                location: format!("swl_workflow.{wf_key}"),
                token: wf_key.clone(),
            };
        }
    }

    let Some(actions_arr) = workflow_obj
        .get("actions")
        .and_then(serde_json::Value::as_array)
    else {
        return MicroAppLogicClassification::BlockedUnknownLogic {
            location: "swl_workflow.actions".to_string(),
            token: "missing_or_non_array_actions".to_string(),
        };
    };
    for (idx, act_val) in actions_arr.iter().enumerate() {
        let loc = format!("swl_workflow.actions[{idx}]");
        let Some(act_obj) = act_val.as_object() else {
            return MicroAppLogicClassification::BlockedUnknownLogic {
                location: loc,
                token: "non_object_action".to_string(),
            };
        };
        for forbidden_logic_key in ["operator", "expression", "expr", "script", "code", "eval"] {
            if act_obj.contains_key(forbidden_logic_key) {
                return MicroAppLogicClassification::BlockedUnknownLogic {
                    location: format!("{loc}.{forbidden_logic_key}"),
                    token: forbidden_logic_key.to_string(),
                };
            }
        }
        let Some(kind) = act_obj.get("type").and_then(serde_json::Value::as_str) else {
            return MicroAppLogicClassification::BlockedUnknownLogic {
                location: format!("{loc}.type"),
                token: "missing_action_type".to_string(),
            };
        };
        if let blocked @ MicroAppLogicClassification::BlockedUnknownLogic { .. } =
            classify_action_kind_fail_closed(&format!("{loc}.type"), kind)
        {
            return blocked;
        }
        if kind == "ComputeSummary" {
            match act_obj.get("operation") {
                Some(serde_json::Value::String(op_str)) => {
                    if !CANONICAL_SUMMARY_OPS.contains(&op_str.as_str()) {
                        return MicroAppLogicClassification::BlockedUnknownLogic {
                            location: format!("{loc}.operation"),
                            token: op_str.clone(),
                        };
                    }
                }
                Some(serde_json::Value::Object(op_map)) => {
                    if op_map.len() != 1 || !op_map.contains_key("percent_of_goal") {
                        let bad_tok = op_map
                            .keys()
                            .next()
                            .cloned()
                            .unwrap_or_else(|| "empty_operation_object".to_string());
                        return MicroAppLogicClassification::BlockedUnknownLogic {
                            location: format!("{loc}.operation"),
                            token: bad_tok,
                        };
                    }
                }
                _ => {
                    return MicroAppLogicClassification::BlockedUnknownLogic {
                        location: format!("{loc}.operation"),
                        token: "missing_or_invalid_summary_operation".to_string(),
                    };
                }
            }
        }
    }

    if let Some(triggers_val) = workflow_obj.get("triggers") {
        let Some(triggers_arr) = triggers_val.as_array() else {
            return MicroAppLogicClassification::BlockedUnknownLogic {
                location: "swl_workflow.triggers".to_string(),
                token: "non_array_triggers".to_string(),
            };
        };
        for (idx, trig_val) in triggers_arr.iter().enumerate() {
            let loc = format!("swl_workflow.triggers[{idx}].type");
            let Some(kind) = trig_val
                .as_object()
                .and_then(|o| o.get("type"))
                .and_then(serde_json::Value::as_str)
            else {
                return MicroAppLogicClassification::BlockedUnknownLogic {
                    location: loc,
                    token: "missing_trigger_type".to_string(),
                };
            };
            if !CANONICAL_SWL_TRIGGER_TYPES.contains(&kind) {
                return MicroAppLogicClassification::BlockedUnknownLogic {
                    location: loc,
                    token: kind.to_string(),
                };
            }
        }
    }

    if let Some(guardrails_val) = workflow_obj.get("guardrails") {
        let Some(guardrails_arr) = guardrails_val.as_array() else {
            return MicroAppLogicClassification::BlockedUnknownLogic {
                location: "swl_workflow.guardrails".to_string(),
                token: "non_array_guardrails".to_string(),
            };
        };
        for (idx, gr_val) in guardrails_arr.iter().enumerate() {
            let loc = format!("swl_workflow.guardrails[{idx}].check.type");
            let Some(kind) = gr_val
                .as_object()
                .and_then(|o| o.get("check"))
                .and_then(serde_json::Value::as_object)
                .and_then(|c| c.get("type"))
                .and_then(serde_json::Value::as_str)
            else {
                return MicroAppLogicClassification::BlockedUnknownLogic {
                    location: loc,
                    token: "missing_guardrail_check_type".to_string(),
                };
            };
            if !CANONICAL_GUARDRAIL_CHECK_TYPES.contains(&kind) {
                return MicroAppLogicClassification::BlockedUnknownLogic {
                    location: loc,
                    token: kind.to_string(),
                };
            }
        }
    }

    let Some(ui_val) = root_obj.get("ui_tree") else {
        return MicroAppLogicClassification::BlockedUnknownLogic {
            location: "ui_tree".to_string(),
            token: "missing_ui_tree".to_string(),
        };
    };
    if let Some(blocked) = classify_ui_node_json_fail_closed("ui_tree", ui_val, 1) {
        return blocked;
    }
    if let Some(blocked) = classify_templates_in_value_fail_closed("$", raw_bundle) {
        return blocked;
    }

    MicroAppLogicClassification::Safe
}

fn classify_ui_node_json_fail_closed(
    path: &str,
    node_val: &serde_json::Value,
    depth: usize,
) -> Option<MicroAppLogicClassification> {
    if depth > MAX_UI_TREE_DEPTH + 1 {
        return None;
    }
    let Some(obj) = node_val.as_object() else {
        return Some(MicroAppLogicClassification::BlockedUnknownLogic {
            location: path.to_string(),
            token: "non_object_ui_node".to_string(),
        });
    };
    for forbidden_key in [
        "operator",
        "expression",
        "expr",
        "script",
        "code",
        "eval",
        "on_eval",
    ] {
        if obj.contains_key(forbidden_key) {
            return Some(MicroAppLogicClassification::BlockedUnknownLogic {
                location: format!("{path}.{forbidden_key}"),
                token: forbidden_key.to_string(),
            });
        }
    }
    let Some(kind) = obj.get("type").and_then(serde_json::Value::as_str) else {
        return Some(MicroAppLogicClassification::BlockedUnknownLogic {
            location: format!("{path}.type"),
            token: "missing_ui_node_type".to_string(),
        });
    };
    if !CANONICAL_UI_NODE_TYPES.contains(&kind) {
        return Some(MicroAppLogicClassification::BlockedUnknownLogic {
            location: format!("{path}.type"),
            token: kind.to_string(),
        });
    }
    if let Some(children) = obj.get("children").and_then(serde_json::Value::as_array) {
        for (idx, child) in children.iter().enumerate() {
            if let Some(blocked) = classify_ui_node_json_fail_closed(
                &format!("{path}.children[{idx}]"),
                child,
                depth + 1,
            ) {
                return Some(blocked);
            }
        }
    }
    if let Some(item_tmpl) = obj.get("item_template") {
        if let Some(blocked) = classify_ui_node_json_fail_closed(
            &format!("{path}.item_template"),
            item_tmpl,
            depth + 1,
        ) {
            return Some(blocked);
        }
    }
    if let Some(tabs) = obj.get("tabs").and_then(serde_json::Value::as_array) {
        for (idx, tab) in tabs.iter().enumerate() {
            let Some(content) = tab.as_object().and_then(|t| t.get("content")) else {
                return Some(MicroAppLogicClassification::BlockedUnknownLogic {
                    location: format!("{path}.tabs[{idx}].content"),
                    token: "missing_tab_content".to_string(),
                });
            };
            if let Some(blocked) = classify_ui_node_json_fail_closed(
                &format!("{path}.tabs[{idx}].content"),
                content,
                depth + 1,
            ) {
                return Some(blocked);
            }
        }
    }
    None
}

fn classify_templates_in_value_fail_closed(
    path: &str,
    val: &serde_json::Value,
) -> Option<MicroAppLogicClassification> {
    match val {
        serde_json::Value::String(s) if s.contains("{{") => {
            match validate_template_bindings_fail_closed(path, s) {
                Ok(()) => None,
                Err(MicroAppError::BlockedUnknownLogic { location, token }) => {
                    Some(MicroAppLogicClassification::BlockedUnknownLogic { location, token })
                }
                Err(_) => None,
            }
        }
        serde_json::Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                if let Some(blocked) =
                    classify_templates_in_value_fail_closed(&format!("{path}[{idx}]"), item)
                {
                    return Some(blocked);
                }
            }
            None
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let child_path = if path == "$" {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                if let Some(blocked) = classify_templates_in_value_fail_closed(&child_path, v) {
                    return Some(blocked);
                }
            }
            None
        }
        _ => None,
    }
}

/// Fail-closed JSON decoder and validator for [`MicroAppBundle`] (`P1 #8`).
///
/// Classifies unknown action kinds, unknown widget/trigger/guardrail variants, unknown root keys,
/// and unrecognized `{{...}}` expression operators as [`MicroAppError::BlockedUnknownLogic`]
/// before schema deserialization and full [`validate_micro_app_bundle`] checks.
pub fn decode_micro_app_bundle_fail_closed(
    raw_json: &str,
    privacy_mode: PrivacyMode,
) -> Result<MicroAppBundle, MicroAppError> {
    let raw_val: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|e| MicroAppError::InvalidField {
            field: "bundle_json".to_string(),
            reason: format!("invalid JSON syntax: {e}"),
        })?;
    if let MicroAppLogicClassification::BlockedUnknownLogic { location, token } =
        preflight_classify_micro_app_json_fail_closed(&raw_val)
    {
        return Err(MicroAppError::BlockedUnknownLogic { location, token });
    }
    let bundle: MicroAppBundle =
        serde_json::from_value(raw_val).map_err(|e| MicroAppError::InvalidField {
            field: "bundle_json".to_string(),
            reason: format!("schema decode failed: {e}"),
        })?;
    validate_micro_app_bundle(&bundle, privacy_mode)?;
    Ok(bundle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice_router::{synthesize_micro_app, TIER2_BUILDER_MODEL_ID};
    use serde_json::json;

    #[test]
    fn p1_unknown_action_kinds_and_expression_operators_classify_blocked_unknown_logic() {
        // 1. Direct action-kind & expression-operator fail-closed classifiers.
        assert_eq!(
            classify_action_kind_fail_closed("actions[0].type", "AppendRecord"),
            MicroAppLogicClassification::Safe
        );
        for unknown_action in [
            "RunShellCommand",
            "EvalExpression",
            "SignSeedVaultSilently",
            "HttpPost",
            "",
            " AppendRecord",
        ] {
            assert!(
                matches!(
                    classify_action_kind_fail_closed("actions[0].type", unknown_action),
                    MicroAppLogicClassification::BlockedUnknownLogic { .. }
                ),
                "unknown action '{unknown_action}' MUST classify as BlockedUnknownLogic"
            );
        }

        assert_eq!(
            classify_expression_operator_fail_closed("op", "sum"),
            MicroAppLogicClassification::Safe
        );
        for bad_op in ["eval", "regex_exec", "a + b", "pipe_js", "", " sum "] {
            assert!(
                matches!(
                    classify_expression_operator_fail_closed("op", bad_op),
                    MicroAppLogicClassification::BlockedUnknownLogic { .. }
                ),
                "unrecognized operator '{bad_op}' MUST classify as BlockedUnknownLogic"
            );
        }

        // 2. Full bundle JSON preflight + fail-closed decode rejects unknown action kinds,
        //    unknown summary operators, unknown widget types, and unrecognized `{{...}}` operators.
        let valid_bundle =
            synthesize_micro_app("Build a water tracker", None, TIER2_BUILDER_MODEL_ID);
        let valid_val = serde_json::to_value(&valid_bundle).expect("serialize valid bundle");
        assert_eq!(
            preflight_classify_micro_app_json_fail_closed(&valid_val),
            MicroAppLogicClassification::Safe
        );
        let roundtrip = decode_micro_app_bundle_fail_closed(
            &serde_json::to_string(&valid_val).unwrap(),
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("canonical declarative bundle must decode");
        assert_eq!(roundtrip.id, valid_bundle.id);

        // Unknown action kind -> BlockedUnknownLogic (never Safe!).
        let mut unknown_act_json = valid_val.clone();
        unknown_act_json["swl_workflow"]["actions"][0]["type"] = json!("ExecuteArbitraryLogic");
        assert!(matches!(
            preflight_classify_micro_app_json_fail_closed(&unknown_act_json),
            MicroAppLogicClassification::BlockedUnknownLogic { token, .. }
                if token == "ExecuteArbitraryLogic"
        ));
        assert!(matches!(
            decode_micro_app_bundle_fail_closed(
                &serde_json::to_string(&unknown_act_json).unwrap(),
                PrivacyMode::SovereignDeviceOnly,
            ),
            Err(MicroAppError::BlockedUnknownLogic { .. })
        ));

        // Unrecognized summary operator -> BlockedUnknownLogic.
        let mut unknown_op_json = valid_val.clone();
        unknown_op_json["swl_workflow"]["actions"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "type": "ComputeSummary",
                "id": "bad_summary",
                "source_collection": "logs",
                "target_metric": "m",
                "operation": "custom_lambda_reduce"
            }));
        assert!(matches!(
            preflight_classify_micro_app_json_fail_closed(&unknown_op_json),
            MicroAppLogicClassification::BlockedUnknownLogic { token, .. }
                if token == "custom_lambda_reduce"
        ));

        // Unrecognized expression operators inside `{{...}}` templates -> BlockedUnknownLogic.
        for bad_template in [
            "Total is {{ml + 250}}",
            "Result {{ml |> to_upper}}",
            "Call {{compute(ml)}}",
            "Cond {{ml > 100 ? 'ok' : 'low'}}",
            "Unclosed {{ml",
            "Empty {{   }}",
        ] {
            let mut bad_bundle = valid_bundle.clone();
            bad_bundle.swl_workflow.actions.push(SwlAction::SpeakText {
                id: "speak_expr".to_string(),
                template: bad_template.to_string(),
            });
            assert!(
                matches!(
                    validate_micro_app_bundle(&bad_bundle, PrivacyMode::SovereignDeviceOnly),
                    Err(MicroAppError::BlockedUnknownLogic { .. })
                ),
                "template '{bad_template}' must be blocked as BlockedUnknownLogic"
            );
        }
    }

    #[test]
    fn p1_validated_action_envelope_blocks_cross_app_stale_version_and_stale_generation() {
        let mut bundle_a =
            synthesize_micro_app("Build a water tracker", None, TIER2_BUILDER_MODEL_ID);
        bundle_a.id = "app_alpha".to_string();
        bundle_a.version = 3;
        let valid_action_id = bundle_a.swl_workflow.actions[0].id().to_string();

        let mut inputs = BTreeMap::new();
        inputs.insert("amount_ml".to_string(), json!(250));
        inputs.insert("note".to_string(), json!("morning hydration"));

        // Undeclared action_id rejected at dispatch envelope creation.
        assert!(matches!(
            ValidatedActionEnvelope::for_bundle(
                &bundle_a,
                7,
                "undeclared_action",
                inputs.clone(),
                PrivacyMode::SovereignDeviceOnly,
            ),
            Err(MicroAppError::DanglingReference { .. })
        ));

        let env = ValidatedActionEnvelope::for_bundle(
            &bundle_a,
            7,
            &valid_action_id,
            inputs,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("valid action envelope");
        assert_eq!(env.op_generation, 7);
        assert_eq!(env.app_id, "app_alpha");
        assert_eq!(env.expected_version, 3);
        assert_eq!(env.action_id, valid_action_id);

        // Exact active target match -> Permitted!
        env.validate_completion_target("app_alpha", 3, 7)
            .expect("matching app_id, version, and op_generation must pass");

        // User switched from App A (`app_alpha`) to App B (`app_beta`) before async completion -> Rejected!
        assert!(matches!(
            env.validate_completion_target("app_beta", 3, 7),
            Err(MicroAppError::ActionCompletionMismatch { reason, .. })
                if reason.contains("cross-app completion blocked")
        ));

        // App A upgraded from v3 to v4 (or rolled back to v2) while async action ran -> Rejected!
        assert!(matches!(
            env.validate_completion_target("app_alpha", 4, 7),
            Err(MicroAppError::ActionCompletionMismatch { reason, .. })
                if reason.contains("bundle version changed")
        ));
        assert!(matches!(
            env.validate_completion_target("app_alpha", 2, 7),
            Err(MicroAppError::ActionCompletionMismatch { reason, .. })
                if reason.contains("bundle version changed")
        ));

        // Newer operation generation 8 superseded generation 7 -> Rejected!
        assert!(matches!(
            env.validate_completion_target("app_alpha", 3, 8),
            Err(MicroAppError::ActionCompletionMismatch { reason, .. })
                if reason.contains("stale or superseded operation generation")
        ));
    }
}

// ============================================================================
// Deterministic Pure-Rust FSRS-5 Spaced-Repetition Scheduler
// ============================================================================

/// Standard FSRS-5 default 19-parameter weight vector.
pub const FSRS5_DEFAULT_WEIGHTS: [f64; 19] = [
    0.40255, 1.18385, 3.173, 15.69105, 7.1949, 0.5345, 1.4604, 0.0046, 1.54575, 0.1192, 1.01925,
    1.9395, 0.11, 0.29605, 2.2698, 0.2315, 2.9898, 0.51655, 0.6621,
];

/// FSRS-5 power-law forgetting curve decay exponent.
pub const FSRS5_DECAY: f64 = -0.5;

/// FSRS-5 forgetting curve scaling factor (`19 / 81`, giving `I(S, 0.9) == S`).
pub const FSRS5_FACTOR: f64 = 19.0 / 81.0;

/// Recall grade (`1..=4`) passed to the deterministic FSRS-5 scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum FsrsGrade {
    /// Complete lapse / forgotten (`1`).
    Again = 1,
    /// Recalled with significant effort (`2`).
    Hard = 2,
    /// Recalled accurately after normal effort (`3`).
    Good = 3,
    /// Recalled effortlessly (`4`).
    Easy = 4,
}

/// Alias for [`FsrsGrade`] matching `FSRS-5` naming conventions.
pub type Fsrs5Grade = FsrsGrade;

impl TryFrom<u8> for FsrsGrade {
    type Error = MicroAppError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Again),
            2 => Ok(Self::Hard),
            3 => Ok(Self::Good),
            4 => Ok(Self::Easy),
            other => Err(MicroAppError::InvalidField {
                field: "fsrs_grade".to_string(),
                reason: format!("invalid FSRS-5 grade {other}: expected 1..=4"),
            }),
        }
    }
}

/// Persisted FSRS-5 memory state for a single flashcard in [`UiNode::FlashcardDeck`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fsrs5CardState {
    /// Estimated memory stability in days (`>= 0.1`, where `R = 0.9` at `t = stability_days`).
    pub stability_days: f64,
    /// Item difficulty bounded within `[1.0, 10.0]`.
    pub difficulty: f64,
    /// Total number of completed reviews.
    pub reps: u32,
    /// Total number of `Again` lapses after initial learning.
    pub lapses: u32,
}

/// Deterministic output returned by [`fsrs5_review`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fsrs5ReviewOutcome {
    /// Updated FSRS-5 state to persist onto the flashcard record.
    pub next_state: Fsrs5CardState,
    /// Computed recall probability `R ∈ [0.0, 1.0]` at the moment of review.
    pub retrievability: f64,
    /// Exact continuous next review interval in days.
    pub interval_days: f64,
    /// Rounded whole-day schedule (`1..=36_500`).
    pub scheduled_days: u32,
}

/// Compute FSRS-5 recall probability `R(t, S) = (1 + FACTOR * t / S)^DECAY`.
pub fn fsrs5_retrievability(elapsed_days: f64, stability_days: f64) -> f64 {
    if !elapsed_days.is_finite() || elapsed_days <= 0.0 {
        return 1.0;
    }
    let s = if stability_days.is_finite() {
        stability_days.max(0.1)
    } else {
        0.1
    };
    (1.0 + FSRS5_FACTOR * (elapsed_days / s))
        .powf(FSRS5_DECAY)
        .clamp(0.0, 1.0)
}

/// Compute FSRS-5 continuous review interval `I(S, r) = (S / FACTOR) * (r^(1/DECAY) - 1)`.
///
/// At `desired_retention == 0.9`, `interval_days == stability_days` (for `stability_days >= 0.1`).
pub fn fsrs5_next_interval_days(stability_days: f64, desired_retention: f64) -> f64 {
    let s = if stability_days.is_finite() {
        stability_days.max(0.1)
    } else {
        0.1
    };
    let r = if desired_retention.is_finite() {
        desired_retention.clamp(0.5, 0.99)
    } else {
        0.9
    };
    ((s / FSRS5_FACTOR) * (r.powf(1.0 / FSRS5_DECAY) - 1.0)).max(0.1)
}

/// Deterministically advance an FSRS-5 flashcard state for a given `grade` (`1..=4`).
///
/// Uses zero randomness and zero external dependencies. When `prev` is `None` (or has
/// `reps == 0` / non-positive stability), initializes `S0(G)` and `D0(G)` from
/// [`FSRS5_DEFAULT_WEIGHTS`].
pub fn fsrs5_review(
    prev: Option<Fsrs5CardState>,
    elapsed_days: f64,
    grade: FsrsGrade,
    desired_retention: f64,
) -> Fsrs5ReviewOutcome {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let g = grade as u8 as f64;
    let is_initial = prev.is_none_or(|st| {
        st.reps == 0 || !st.stability_days.is_finite() || st.stability_days <= 0.0
    });

    let (next_state, retrievability) = if is_initial {
        let s0 = w[(grade as usize) - 1].max(0.1);
        let d0 = (w[4] - (w[5] * (g - 1.0)).exp() + 1.0).clamp(1.0, 10.0);
        let lapses = if grade == FsrsGrade::Again { 1 } else { 0 };
        (
            Fsrs5CardState {
                stability_days: s0,
                difficulty: d0,
                reps: 1,
                lapses,
            },
            1.0,
        )
    } else {
        let st = prev.expect("checked non-initial state");
        let s = st.stability_days.max(0.1);
        let d = if st.difficulty.is_finite() {
            st.difficulty.clamp(1.0, 10.0)
        } else {
            5.0
        };
        let clean_elapsed = if elapsed_days.is_finite() {
            elapsed_days.max(0.0)
        } else {
            0.0
        };
        let r = fsrs5_retrievability(clean_elapsed, s);

        let d0_easy = w[4] - (w[5] * 3.0).exp() + 1.0;
        let delta_d = -w[6] * (g - 3.0);
        let d_linear = d + delta_d * ((10.0 - d) / 9.0);
        let d_next = (w[7] * d0_easy + (1.0 - w[7]) * d_linear).clamp(1.0, 10.0);

        let (s_next, lapses) = if grade == FsrsGrade::Again {
            let s_lapse =
                w[11] * d.powf(-w[12]) * ((s + 1.0).powf(w[13]) - 1.0) * (w[14] * (1.0 - r)).exp();
            (s_lapse.clamp(0.1, s), st.lapses.saturating_add(1))
        } else {
            let hard_penalty = if grade == FsrsGrade::Hard { w[15] } else { 1.0 };
            let easy_bonus = if grade == FsrsGrade::Easy { w[16] } else { 1.0 };
            let s_inc = w[8].exp()
                * (11.0 - d)
                * s.powf(-w[9])
                * ((w[10] * (1.0 - r)).exp() - 1.0)
                * hard_penalty
                * easy_bonus
                + 1.0;
            ((s * s_inc.max(1.0)).max(0.1), st.lapses)
        };

        (
            Fsrs5CardState {
                stability_days: s_next,
                difficulty: d_next,
                reps: st.reps.saturating_add(1),
                lapses,
            },
            r,
        )
    };

    let raw_interval = fsrs5_next_interval_days(next_state.stability_days, desired_retention);
    let interval_days = if grade == FsrsGrade::Again {
        raw_interval.min(1.0)
    } else {
        raw_interval
    };
    let scheduled_days = interval_days.round().clamp(1.0, 36_500.0) as u32;

    Fsrs5ReviewOutcome {
        next_state,
        retrievability,
        interval_days,
        scheduled_days,
    }
}

/// Strictly validate canonical FSRS-5 review inputs (`rating` in `1..=4`, finite `elapsed_days >= 0.0`,
/// and mutually-paired finite `stability > 0.0` + `difficulty` in `1.0..=10.0`) before computing
/// [`fsrs5_review`].
pub fn fsrs5_review_checked(
    rating: u8,
    elapsed_days: f64,
    stability: Option<f64>,
    difficulty: Option<f64>,
    prev_reps: Option<u32>,
    prev_lapses: Option<u32>,
    desired_retention: f64,
) -> Result<Fsrs5ReviewOutcome, MicroAppError> {
    let grade = FsrsGrade::try_from(rating)?;
    if !elapsed_days.is_finite() || elapsed_days < 0.0 {
        return Err(MicroAppError::InvalidField {
            field: "elapsed_days".to_string(),
            reason: format!("FSRS-5 elapsed_days must be finite and >= 0 (got {elapsed_days})"),
        });
    }
    if !desired_retention.is_finite() || !(0.5..=0.99).contains(&desired_retention) {
        return Err(MicroAppError::InvalidField {
            field: "desired_retention".to_string(),
            reason: format!(
                "FSRS-5 desired_retention must be finite within 0.5..=0.99 (got {desired_retention})"
            ),
        });
    }
    let is_unreviewed_zero_reps = prev_reps == Some(0) && stability.is_none_or(|s| s == 0.0);
    let normalized_pair = if is_unreviewed_zero_reps {
        (None, None)
    } else {
        (stability, difficulty)
    };
    let prev_state = match normalized_pair {
        (Some(s), Some(d)) => {
            if !s.is_finite() || s <= 0.0 {
                return Err(MicroAppError::InvalidField {
                    field: "stability".to_string(),
                    reason: format!("FSRS-5 stability must be finite and > 0 (got {s})"),
                });
            }
            if !d.is_finite() || !(1.0..=10.0).contains(&d) {
                return Err(MicroAppError::InvalidField {
                    field: "difficulty".to_string(),
                    reason: format!("FSRS-5 difficulty must be finite within 1.0..=10.0 (got {d})"),
                });
            }
            let reps = prev_reps.unwrap_or(1);
            if reps == 0 {
                return Err(MicroAppError::InvalidField {
                    field: "prev_reps".to_string(),
                    reason: "FSRS-5 reviewed card state requires prev_reps >= 1".to_string(),
                });
            }
            Some(Fsrs5CardState {
                stability_days: s,
                difficulty: d,
                reps,
                lapses: prev_lapses.unwrap_or(0),
            })
        }
        (None, None) => None,
        (Some(_), None) => {
            return Err(MicroAppError::InvalidField {
                field: "difficulty".to_string(),
                reason: "FSRS-5 difficulty is required when stability is provided".to_string(),
            });
        }
        (None, Some(_)) => {
            return Err(MicroAppError::InvalidField {
                field: "stability".to_string(),
                reason: "FSRS-5 stability is required when difficulty is provided".to_string(),
            });
        }
    };
    Ok(fsrs5_review(
        prev_state,
        elapsed_days,
        grade,
        desired_retention,
    ))
}

// ============================================================================
// Centralized Cross-Platform Widget Action Payload Builder (`P1 #7`)
// ============================================================================

/// Cross-platform interactive widget action build request consumed by `sw_mobile_build_widget_action_json`.
///
/// Centralizes action construction, input validation, FSRS-5 scheduling, slider/segmented bounds checking,
/// SSRF/XSS/private-key screening, and `(op_generation, app_id, expected_version)` completion fencing so
/// SwiftUI and Jetpack Compose emit 1:1 identical canonical JSON payloads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WidgetActionBuildRequest {
    /// Target Micro-App identifier (`[a-z0-9_-]{1,48}`).
    #[serde(default, alias = "expected_app_id")]
    pub app_id: Option<String>,
    /// Expected bundle version (`>= 1`) for completion fencing.
    #[serde(default)]
    pub expected_version: Option<u64>,
    /// Optional expected `data.enc` revision counter for optimistic concurrency fencing.
    #[serde(default)]
    pub expected_data_revision: Option<u64>,
    /// Handle-level operation/topology generation (`>= 1`) for completion fencing.
    #[serde(default)]
    pub op_generation: Option<u64>,
    /// Optional client-assigned operation correlation identifier (separated from `op_generation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<u64>,
    /// Declared [`SwlAction`] identifier to execute.
    pub action_id: String,
    /// Optional interactive widget type (`KanbanBoard`, `FlashcardDeck`, `Checklist`, `Form`,
    /// `Slider`, `Toggle`, `SegmentedControl`, `NumberInput`, `TextInput`, `DatePicker`,
    /// `Button`, `Timer`, `SuggestionChips`, `VoicePromptButton`, `SearchBar`, `TabGroup`).
    #[serde(default, alias = "widget_type")]
    pub widget_kind: Option<String>,
    /// Base input map bound from form fields or interactive controls.
    #[serde(default)]
    pub inputs: BTreeMap<String, serde_json::Value>,
    /// Optional live search query filtering collections bound to a [`UiNode::SearchBar`].
    #[serde(default)]
    pub search_query: Option<String>,
    /// Optional active tab identifier for a [`UiNode::TabGroup`].
    #[serde(default)]
    pub active_tab: Option<String>,
    /// Optional target record primary key value (`id` by default, or `key_field`).
    #[serde(default)]
    pub record_id: Option<String>,
    /// Optional primary key field override (defaults to `"id"` when `record_id` is supplied).
    #[serde(default)]
    pub key_field: Option<String>,
    /// Optional target field name for single-control widgets (`Slider`, `Toggle`, `SegmentedControl`, `NumberInput`, `TextInput`, `DatePicker`).
    #[serde(default)]
    pub field: Option<String>,
    /// Optional scalar value for single-control widgets.
    #[serde(default)]
    pub value: Option<serde_json::Value>,
    /// Optional numeric lower bound (`Slider`, `NumberInput`).
    #[serde(default)]
    pub min: Option<f64>,
    /// Optional numeric upper bound (`Slider`, `NumberInput`).
    #[serde(default)]
    pub max: Option<f64>,
    /// Optional numeric step size (`Slider`, `NumberInput`).
    #[serde(default)]
    pub step: Option<f64>,
    /// Optional allowed option list (`SegmentedControl` or `KanbanBoard` columns).
    #[serde(default, alias = "columns")]
    pub options: Option<Vec<String>>,
    /// Optional selected option or target Kanban column lane.
    #[serde(default, alias = "target_column")]
    pub selected: Option<String>,
    /// Optional Kanban status field name (defaults to `"status"` when moving a Kanban card).
    #[serde(default)]
    pub status_field: Option<String>,
    /// Optional boolean checked state (`Checklist` / `Toggle`).
    #[serde(default)]
    pub checked: Option<bool>,
    /// Optional FSRS-5 recall grade/rating (`1..=4` for `FlashcardDeck`).
    #[serde(default, alias = "grade", alias = "rating")]
    pub fsrs_grade: Option<u8>,
    /// Optional previous FSRS-5 stability in days (`FlashcardDeck`).
    #[serde(default, alias = "stability", alias = "stability_days")]
    pub prev_stability_days: Option<f64>,
    /// Optional previous FSRS-5 difficulty `[1.0, 10.0]` (`FlashcardDeck`).
    #[serde(default, alias = "difficulty")]
    pub prev_difficulty: Option<f64>,
    /// Optional previous FSRS-5 review count (`FlashcardDeck`).
    #[serde(default)]
    pub prev_reps: Option<u32>,
    /// Optional previous FSRS-5 lapse count (`FlashcardDeck`).
    #[serde(default)]
    pub prev_lapses: Option<u32>,
    /// Optional elapsed days since last review (`FlashcardDeck`, default `0.0`).
    #[serde(default)]
    pub elapsed_days: Option<f64>,
    /// Optional current day index/epoch day used to compute `due_day = current_day + scheduled_days`.
    #[serde(default)]
    pub current_day: Option<u64>,
    /// Optional custom stability field name for `FlashcardDeck` (default `"stability_days"`).
    #[serde(default)]
    pub stability_field: Option<String>,
    /// Optional custom difficulty field name for `FlashcardDeck` (default `"difficulty"`).
    #[serde(default)]
    pub difficulty_field: Option<String>,
    /// Optional custom due field name for `FlashcardDeck` (default `"due_day"`).
    #[serde(default)]
    pub due_field: Option<String>,
    /// Optional previous review day index/UTC epoch day for `FlashcardDeck` (`P1/P2 #8`).
    #[serde(default, alias = "prev_review_day")]
    pub last_review_day: Option<u64>,
    /// Optional custom last-review-day field name for `FlashcardDeck` (default `"last_review_day"`).
    #[serde(default)]
    pub last_review_field: Option<String>,
    /// Optional custom repetitions field name for `FlashcardDeck` (default `"reps"`).
    #[serde(default)]
    pub reps_field: Option<String>,
    /// Optional custom lapses field name for `FlashcardDeck` (default `"lapses"`).
    #[serde(default)]
    pub lapses_field: Option<String>,
}

/// Canonical widget action payload produced by [`build_widget_action_payload`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetActionBuildResponse {
    /// Status flag (`true`).
    pub ok: bool,
    /// Declared [`SwlAction`] identifier.
    pub action_id: String,
    /// Canonical interactive widget kind when specified (top-level or via `inputs.widget_kind`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget_kind: Option<String>,
    /// Canonical sorted input map.
    pub inputs: BTreeMap<String, serde_json::Value>,
    /// Optional target `app_id` fence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    /// Optional expected bundle version fence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<u64>,
    /// Optional expected `data.enc` revision fence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_data_revision: Option<u64>,
    /// Optional operation generation fence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_generation: Option<u64>,
    /// Optional client-assigned operation correlation identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<u64>,
    /// Optional search query filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_query: Option<String>,
    /// Optional active tab ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<String>,
    /// Canonical JSON object ready to pass directly to `sw_mobile_dispatch_action`.
    pub payload: serde_json::Value,
    /// Deterministic UTF-8 JSON serialization of `payload` (sorted keys via `BTreeMap`).
    pub action_payload_json: String,
}

fn screen_widget_action_string(field_path: &str, text: &str) -> Result<(), MicroAppError> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("169.254.169.254")
        || lower.contains("100.100.100.200")
        || lower.contains("fd00:ec2::254")
        || lower.contains("metadata.google.internal")
    {
        return Err(MicroAppError::SecurityViolation {
            field: field_path.to_string(),
            reason: "blocked cloud metadata SSRF host in widget action payload".to_string(),
        });
    }
    if lower.contains("-----begin private key-----")
        || lower.contains("-----begin rsa private key-----")
        || lower.contains("-----begin ec private key-----")
        || lower.contains("-----begin openssh private key-----")
    {
        return Err(MicroAppError::SecurityViolation {
            field: field_path.to_string(),
            reason: "blocked raw PEM private key material in widget action payload".to_string(),
        });
    }
    check_safe_text(field_path, text, PrivacyMode::SovereignDeviceOnly)
}

fn screen_widget_json_value(path: &str, value: &serde_json::Value) -> Result<(), MicroAppError> {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) => Ok(()),
        serde_json::Value::Number(n) => {
            if n.as_f64().is_none_or(|f| !f.is_finite())
                && n.as_i64().is_none()
                && n.as_u64().is_none()
            {
                return Err(MicroAppError::InvalidField {
                    field: path.to_string(),
                    reason: "non-finite numeric value in widget action inputs".to_string(),
                });
            }
            Ok(())
        }
        serde_json::Value::String(s) => screen_widget_action_string(path, s),
        serde_json::Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                screen_widget_json_value(&format!("{path}[{idx}]"), item)?;
            }
            Ok(())
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                screen_widget_action_string(&format!("{path}.{k}"), k)?;
                screen_widget_json_value(&format!("{path}.{k}"), v)?;
            }
            Ok(())
        }
    }
}

/// Deterministically build, validate, and screen a cross-platform fenced widget action JSON payload.
pub fn build_widget_action_payload(
    req: &WidgetActionBuildRequest,
) -> Result<WidgetActionBuildResponse, MicroAppError> {
    let app_id = match &req.app_id {
        Some(raw) => {
            let trimmed = raw.trim();
            validate_app_id(trimmed)?;
            Some(trimmed.to_string())
        }
        None => None,
    };

    if let Some(ver) = req.expected_version {
        if ver == 0 {
            return Err(MicroAppError::InvalidField {
                field: "expected_version".to_string(),
                reason: "expected_version must be >= 1".to_string(),
            });
        }
    }
    if let Some(gen) = req.op_generation {
        if gen == 0 {
            return Err(MicroAppError::InvalidField {
                field: "op_generation".to_string(),
                reason: "op_generation must be >= 1".to_string(),
            });
        }
    }

    let action_id = req.action_id.trim().to_string();
    validate_action_id_bounds(&action_id)?;
    check_identifier_field("action_id", &action_id)?;

    if req.inputs.len() > MAX_ACTION_FIELDS {
        return Err(MicroAppError::InvalidField {
            field: "inputs".to_string(),
            reason: format!(
                "widget action inputs count ({}) exceeds MAX_ACTION_FIELDS ({MAX_ACTION_FIELDS})",
                req.inputs.len()
            ),
        });
    }
    for (k, v) in &req.inputs {
        validate_action_json_depth_and_fields(&format!("inputs.{k}"), v)?;
    }

    let mut inputs = req.inputs.clone();

    if let Some(ref rec_id) = req.record_id {
        let trimmed_rec = rec_id.trim();
        if trimmed_rec.is_empty() {
            return Err(MicroAppError::InvalidField {
                field: "record_id".to_string(),
                reason: "record_id cannot be empty when specified".to_string(),
            });
        }
        let kf = req
            .key_field
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("id");
        check_identifier_field("key_field", kf)?;
        inputs.insert(
            kf.to_string(),
            serde_json::Value::String(trimmed_rec.to_string()),
        );
    }

    let raw_widget_kind = req
        .widget_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            for k in ["widget_kind", "widget_type"] {
                if let Some(v) = inputs.get(k).filter(|v| !v.is_null()) {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        return Some(s.to_string());
                    }
                }
            }
            None
        });
    let normalized_kind = raw_widget_kind
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase());
    let mut canonical_widget_kind: Option<String> = None;

    match normalized_kind.as_deref() {
        Some("kanbanboard" | "kanban_board" | "kanban") => {
            canonical_widget_kind = Some("KanbanBoard".to_string());
            let sf = req
                .status_field
                .as_deref()
                .or(req.field.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("status");
            check_identifier_field("status_field", sf)?;
            let chosen_col = req
                .selected
                .as_deref()
                .or_else(|| req.value.as_ref().and_then(serde_json::Value::as_str))
                .or_else(|| inputs.get(sf).and_then(serde_json::Value::as_str))
                .map(str::to_string);
            if let Some(target_col) = chosen_col {
                let col = target_col.trim();
                if col.is_empty() {
                    return Err(MicroAppError::InvalidField {
                        field: "selected".to_string(),
                        reason: "KanbanBoard target column cannot be empty".to_string(),
                    });
                }
                if let Some(ref cols) = req.options {
                    if !cols.is_empty() && !cols.iter().any(|c| c == col) {
                        return Err(MicroAppError::InvalidField {
                            field: "selected".to_string(),
                            reason: format!(
                                "KanbanBoard target column '{col}' is not in declared columns"
                            ),
                        });
                    }
                }
                inputs.insert(sf.to_string(), serde_json::Value::String(col.to_string()));
            }
        }
        Some("flashcarddeck" | "flashcard_deck" | "flashcard") => {
            canonical_widget_kind = Some("FlashcardDeck".to_string());
            let stab_key = req
                .stability_field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("stability_days")
                .to_string();
            let diff_key = req
                .difficulty_field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("difficulty")
                .to_string();
            let due_key = req
                .due_field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("due_day")
                .to_string();
            let last_review_key = req
                .last_review_field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("last_review_day")
                .to_string();
            let reps_key = req
                .reps_field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("reps")
                .to_string();
            let lapses_key = req
                .lapses_field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("lapses")
                .to_string();
            check_identifier_field("stability_field", &stab_key)?;
            check_identifier_field("difficulty_field", &diff_key)?;
            check_identifier_field("due_field", &due_key)?;
            check_identifier_field("last_review_field", &last_review_key)?;
            check_identifier_field("reps_field", &reps_key)?;
            check_identifier_field("lapses_field", &lapses_key)?;

            let parse_opt_u8 =
                |field_name: &str, v: &serde_json::Value| -> Result<u8, MicroAppError> {
                    let Some(u) = v.as_u64() else {
                        return Err(MicroAppError::InvalidField {
                            field: field_name.to_string(),
                            reason: format!("{field_name} must be an integer in 1..=4"),
                        });
                    };
                    u8::try_from(u).map_err(|_| MicroAppError::InvalidField {
                        field: field_name.to_string(),
                        reason: format!("{field_name} out of u8 range ({u})"),
                    })
                };
            let parse_opt_f64 =
                |field_name: &str, v: &serde_json::Value| -> Result<f64, MicroAppError> {
                    let Some(num) = v.as_f64() else {
                        return Err(MicroAppError::InvalidField {
                            field: field_name.to_string(),
                            reason: format!("{field_name} must be a finite number"),
                        });
                    };
                    if !num.is_finite() {
                        return Err(MicroAppError::InvalidField {
                            field: field_name.to_string(),
                            reason: format!("{field_name} must be finite"),
                        });
                    }
                    Ok(num)
                };
            let parse_opt_u64 =
                |field_name: &str, v: &serde_json::Value| -> Result<u64, MicroAppError> {
                    if let Some(n) = v.as_u64() {
                        Ok(n)
                    } else if let Some(s) = v.as_str() {
                        s.trim()
                            .parse::<u64>()
                            .map_err(|_| MicroAppError::InvalidField {
                                field: field_name.to_string(),
                                reason: format!("{field_name} must be an unsigned integer"),
                            })
                    } else {
                        Err(MicroAppError::InvalidField {
                            field: field_name.to_string(),
                            reason: format!("{field_name} must be an unsigned integer"),
                        })
                    }
                };
            let parse_opt_u32 =
                |field_name: &str, v: &serde_json::Value| -> Result<u32, MicroAppError> {
                    let raw = parse_opt_u64(field_name, v)?;
                    u32::try_from(raw).map_err(|_| MicroAppError::InvalidField {
                        field: field_name.to_string(),
                        reason: format!("{field_name} exceeds u32::MAX"),
                    })
                };
            fn non_null_in<'a>(
                keys: &[&str],
                map: &'a BTreeMap<String, serde_json::Value>,
            ) -> Option<&'a serde_json::Value> {
                for k in keys {
                    if let Some(v) = map.get(*k).filter(|v| !v.is_null()) {
                        return Some(v);
                    }
                }
                None
            }

            let raw_rating = if let Some(g) = req.fsrs_grade {
                g
            } else if let Some(v) = non_null_in(&["rating", "fsrs_grade", "grade"], &inputs) {
                parse_opt_u8("rating", v)?
            } else {
                return Err(MicroAppError::InvalidField {
                    field: "rating".to_string(),
                    reason: "FlashcardDeck review requires canonical FSRS-5 rating (1..=4)"
                        .to_string(),
                });
            };

            let raw_stability = if let Some(s) = req.prev_stability_days {
                Some(s)
            } else if let Some(v) = non_null_in(
                &["stability", "prev_stability_days", stab_key.as_str()],
                &inputs,
            ) {
                Some(parse_opt_f64("stability", v)?)
            } else {
                None
            };

            let raw_difficulty = if let Some(d) = req.prev_difficulty {
                Some(d)
            } else if let Some(v) = non_null_in(
                &["difficulty", "prev_difficulty", diff_key.as_str()],
                &inputs,
            ) {
                Some(parse_opt_f64("difficulty", v)?)
            } else {
                None
            };

            let raw_prev_reps = if let Some(r) = req.prev_reps {
                Some(r)
            } else if let Some(v) = non_null_in(&["prev_reps", "reps", reps_key.as_str()], &inputs)
            {
                Some(parse_opt_u32("prev_reps", v)?)
            } else {
                None
            };

            let raw_prev_lapses = if let Some(l) = req.prev_lapses {
                Some(l)
            } else if let Some(v) =
                non_null_in(&["prev_lapses", "lapses", lapses_key.as_str()], &inputs)
            {
                Some(parse_opt_u32("prev_lapses", v)?)
            } else {
                None
            };

            let prev_last_review_day = if let Some(lrd) = req.last_review_day {
                Some(lrd)
            } else if let Some(v) = non_null_in(
                &[
                    "last_review_day",
                    "prev_review_day",
                    last_review_key.as_str(),
                ],
                &inputs,
            ) {
                Some(parse_opt_u64("last_review_day", v)?)
            } else {
                None
            };

            // Default omitted / `null` `current_day` to UTC epoch day (`unix_secs / 86_400`),
            // while preserving an explicit `0` (`Some(0)` or `"current_day": 0`) (`P1/P2 #8`)!
            let current_day = if let Some(cd) = req.current_day {
                cd
            } else if let Some(v) = non_null_in(&["current_day"], &inputs) {
                parse_opt_u64("current_day", v)?
            } else {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() / 86_400)
                    .unwrap_or(0)
            };

            // Treat `prev_reps == Some(0)` with unset or `0.0` stability as first review (`P1/P2 #8`).
            let is_first_review =
                raw_prev_reps == Some(0) && raw_stability.is_none_or(|s| s == 0.0);
            let (stability, difficulty, prev_reps, prev_lapses) = if is_first_review {
                (None, None, None, None)
            } else {
                (
                    raw_stability,
                    raw_difficulty,
                    raw_prev_reps,
                    raw_prev_lapses,
                )
            };

            let elapsed_days = if let Some(el) = req.elapsed_days {
                el
            } else if let Some(v) = non_null_in(&["elapsed_days"], &inputs) {
                parse_opt_f64("elapsed_days", v)?
            } else if let (Some(prev_day), Some(_)) = (prev_last_review_day, stability) {
                current_day.saturating_sub(prev_day) as f64
            } else {
                0.0
            };

            let outcome = fsrs5_review_checked(
                raw_rating,
                elapsed_days,
                stability,
                difficulty,
                prev_reps,
                prev_lapses,
                0.9,
            )?;
            let due_val = current_day.saturating_add(u64::from(outcome.scheduled_days));
            let finite_json =
                |field_name: &str, f: f64| -> Result<serde_json::Value, MicroAppError> {
                    serde_json::Number::from_f64(f)
                        .map(serde_json::Value::Number)
                        .ok_or_else(|| MicroAppError::InvalidField {
                            field: field_name.to_string(),
                            reason: format!("FSRS-5 produced non-finite {field_name}"),
                        })
                };

            // Strip any `Value::Null` optional FSRS input keys before writing canonical values.
            inputs.retain(|k, v| {
                !(v.is_null()
                    && (matches!(
                        k.as_str(),
                        "rating"
                            | "fsrs_grade"
                            | "grade"
                            | "elapsed_days"
                            | "stability"
                            | "prev_stability_days"
                            | "difficulty"
                            | "prev_difficulty"
                            | "prev_reps"
                            | "reps"
                            | "prev_lapses"
                            | "lapses"
                            | "current_day"
                            | "last_review_day"
                            | "prev_review_day"
                            | "widget_kind"
                            | "widget_type"
                    ) || k == &stab_key
                        || k == &diff_key
                        || k == &due_key
                        || k == &last_review_key
                        || k == &reps_key
                        || k == &lapses_key))
            });

            inputs.insert("rating".to_string(), serde_json::Value::from(raw_rating));
            inputs.insert(
                "fsrs_grade".to_string(),
                serde_json::Value::from(raw_rating),
            );
            inputs.insert(
                "elapsed_days".to_string(),
                finite_json("elapsed_days", elapsed_days)?,
            );
            let next_stab_val = finite_json("stability", outcome.next_state.stability_days)?;
            let next_diff_val = finite_json("difficulty", outcome.next_state.difficulty)?;
            inputs.insert("stability".to_string(), next_stab_val.clone());
            inputs.insert(stab_key, next_stab_val);
            inputs.insert("difficulty".to_string(), next_diff_val.clone());
            inputs.insert(diff_key, next_diff_val);
            inputs.insert(due_key, serde_json::Value::from(due_val));
            inputs.insert(
                "retrievability".to_string(),
                finite_json("retrievability", outcome.retrievability)?,
            );
            inputs.insert(
                "interval_days".to_string(),
                finite_json("interval_days", outcome.interval_days)?,
            );
            inputs.insert(
                "reps".to_string(),
                serde_json::Value::from(outcome.next_state.reps),
            );
            inputs.insert(reps_key, serde_json::Value::from(outcome.next_state.reps));
            inputs.insert(
                "lapses".to_string(),
                serde_json::Value::from(outcome.next_state.lapses),
            );
            inputs.insert(
                lapses_key,
                serde_json::Value::from(outcome.next_state.lapses),
            );
            inputs.insert(
                "last_review_day".to_string(),
                serde_json::Value::from(current_day),
            );
            inputs.insert(last_review_key, serde_json::Value::from(current_day));
            inputs.insert(
                "current_day".to_string(),
                serde_json::Value::from(current_day),
            );
            inputs.insert(
                "scheduled_days".to_string(),
                serde_json::Value::from(outcome.scheduled_days),
            );
        }
        Some(kind_str @ ("slider" | "numberinput" | "number_input")) => {
            canonical_widget_kind = Some(
                if kind_str == "slider" {
                    "Slider"
                } else {
                    "NumberInput"
                }
                .to_string(),
            );
            let f = req
                .field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("value");
            check_identifier_field("field", f)?;
            if let Some(min_v) = req.min {
                if !min_v.is_finite() {
                    return Err(MicroAppError::InvalidField {
                        field: "min".to_string(),
                        reason: "Slider/NumberInput min must be finite".to_string(),
                    });
                }
            }
            if let Some(max_v) = req.max {
                if !max_v.is_finite() {
                    return Err(MicroAppError::InvalidField {
                        field: "max".to_string(),
                        reason: "Slider/NumberInput max must be finite".to_string(),
                    });
                }
            }
            if let (Some(min_v), Some(max_v)) = (req.min, req.max) {
                if min_v > max_v {
                    return Err(MicroAppError::InvalidField {
                        field: "min".to_string(),
                        reason: format!(
                            "Slider/NumberInput requires min <= max (got min={min_v}, max={max_v})"
                        ),
                    });
                }
            }
            if let Some(step_v) = req.step {
                if !step_v.is_finite() || step_v <= 0.0 {
                    return Err(MicroAppError::InvalidField {
                        field: "step".to_string(),
                        reason: "step must be finite and > 0".to_string(),
                    });
                }
            }
            let candidate = req.value.clone().or_else(|| inputs.get(f).cloned());
            let Some(num_val) = candidate.as_ref().and_then(serde_json::Value::as_f64) else {
                return Err(MicroAppError::InvalidField {
                    field: f.to_string(),
                    reason: "Slider/NumberInput requires a finite numeric value".to_string(),
                });
            };
            if !num_val.is_finite() {
                return Err(MicroAppError::InvalidField {
                    field: f.to_string(),
                    reason: "Slider/NumberInput value must be finite (NaN/Inf rejected)"
                        .to_string(),
                });
            }
            if let Some(min_v) = req.min {
                if num_val < min_v {
                    return Err(MicroAppError::InvalidField {
                        field: f.to_string(),
                        reason: format!("numeric value {num_val} is below min {min_v}"),
                    });
                }
            }
            if let Some(max_v) = req.max {
                if num_val > max_v {
                    return Err(MicroAppError::InvalidField {
                        field: f.to_string(),
                        reason: format!("numeric value {num_val} exceeds max {max_v}"),
                    });
                }
            }
            let json_num = serde_json::Number::from_f64(num_val).ok_or_else(|| {
                MicroAppError::InvalidField {
                    field: f.to_string(),
                    reason: "Slider/NumberInput value cannot be represented as finite JSON number"
                        .to_string(),
                }
            })?;
            inputs.insert(f.to_string(), serde_json::Value::Number(json_num));
        }
        Some("segmentedcontrol" | "segmented_control") => {
            canonical_widget_kind = Some("SegmentedControl".to_string());
            let f = req
                .field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("selected");
            check_identifier_field("field", f)?;
            let chosen = req
                .selected
                .clone()
                .or_else(|| {
                    req.value
                        .as_ref()
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                })
                .or_else(|| {
                    inputs
                        .get(f)
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                });
            let Some(sel) = chosen else {
                return Err(MicroAppError::InvalidField {
                    field: f.to_string(),
                    reason: "SegmentedControl requires a selected option string".to_string(),
                });
            };
            if sel.trim().is_empty() {
                return Err(MicroAppError::InvalidField {
                    field: f.to_string(),
                    reason: "SegmentedControl selection cannot be empty".to_string(),
                });
            }
            if let Some(ref opts) = req.options {
                if opts.is_empty() || !opts.iter().any(|o| o == &sel) {
                    return Err(MicroAppError::InvalidField {
                        field: f.to_string(),
                        reason: format!(
                            "SegmentedControl selection '{sel}' is not in declared options"
                        ),
                    });
                }
            }
            inputs.insert(f.to_string(), serde_json::Value::String(sel));
        }
        Some(kind_str @ ("toggle" | "checklist")) => {
            canonical_widget_kind = Some(
                if kind_str == "checklist" {
                    "Checklist"
                } else {
                    "Toggle"
                }
                .to_string(),
            );
            let f = req
                .field
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("checked");
            check_identifier_field("field", f)?;
            if let Some(flag) = req.checked {
                inputs.insert(f.to_string(), serde_json::Value::Bool(flag));
            } else if let Some(ref raw_val) = req.value {
                let Some(flag) = raw_val.as_bool() else {
                    return Err(MicroAppError::InvalidField {
                        field: f.to_string(),
                        reason: "Toggle/Checklist value must be a boolean".to_string(),
                    });
                };
                inputs.insert(f.to_string(), serde_json::Value::Bool(flag));
            }
        }
        Some(
            kind_str @ ("form"
            | "textinput"
            | "text_input"
            | "datepicker"
            | "date_picker"
            | "button"
            | "timer"
            | "suggestionchips"
            | "suggestion_chips"
            | "voicepromptbutton"
            | "voice_prompt_button"
            | "searchbar"
            | "search_bar"
            | "tabgroup"
            | "tab_group"),
        ) => {
            canonical_widget_kind = Some(
                match kind_str {
                    "form" => "Form",
                    "textinput" | "text_input" => "TextInput",
                    "datepicker" | "date_picker" => "DatePicker",
                    "button" => "Button",
                    "timer" => "Timer",
                    "suggestionchips" | "suggestion_chips" => "SuggestionChips",
                    "voicepromptbutton" | "voice_prompt_button" => "VoicePromptButton",
                    "searchbar" | "search_bar" => "SearchBar",
                    "tabgroup" | "tab_group" => "TabGroup",
                    _ => "Form",
                }
                .to_string(),
            );
            if let Some(ref val) = req.value {
                let default_field = match kind_str {
                    "textinput" | "text_input" => "text",
                    "datepicker" | "date_picker" => "date",
                    "suggestionchips" | "suggestion_chips" => "chip",
                    "searchbar" | "search_bar" => "query",
                    "tabgroup" | "tab_group" => "active_tab",
                    _ => "value",
                };
                let f = req
                    .field
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(default_field);
                check_identifier_field("field", f)?;
                inputs.insert(f.to_string(), val.clone());
            } else if let Some(ref field_name) = req.field {
                check_identifier_field("field", field_name.trim())?;
            }
        }
        Some(other) => {
            return Err(MicroAppError::InvalidField {
                field: "widget_kind".to_string(),
                reason: format!("unsupported interactive widget_kind '{other}'"),
            });
        }
        None => {
            if let Some(min_v) = req.min {
                if !min_v.is_finite() {
                    return Err(MicroAppError::InvalidField {
                        field: "min".to_string(),
                        reason: "min must be finite".to_string(),
                    });
                }
            }
            if let Some(max_v) = req.max {
                if !max_v.is_finite() {
                    return Err(MicroAppError::InvalidField {
                        field: "max".to_string(),
                        reason: "max must be finite".to_string(),
                    });
                }
            }
            if let (Some(min_v), Some(max_v)) = (req.min, req.max) {
                if min_v > max_v {
                    return Err(MicroAppError::InvalidField {
                        field: "min".to_string(),
                        reason: format!("min ({min_v}) must be <= max ({max_v})"),
                    });
                }
            }
            if let Some(ref val) = req.value {
                let f = req
                    .field
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("value");
                check_identifier_field("field", f)?;
                if req.min.is_some() || req.max.is_some() {
                    let Some(num_val) = val.as_f64().filter(|n| n.is_finite()) else {
                        return Err(MicroAppError::InvalidField {
                            field: f.to_string(),
                            reason: "bounded numeric widget action requires a finite numeric value"
                                .to_string(),
                        });
                    };
                    if let Some(min_v) = req.min {
                        if num_val < min_v {
                            return Err(MicroAppError::InvalidField {
                                field: f.to_string(),
                                reason: format!("numeric value {num_val} is below min {min_v}"),
                            });
                        }
                    }
                    if let Some(max_v) = req.max {
                        if num_val > max_v {
                            return Err(MicroAppError::InvalidField {
                                field: f.to_string(),
                                reason: format!("numeric value {num_val} exceeds max {max_v}"),
                            });
                        }
                    }
                }
                inputs.insert(f.to_string(), val.clone());
            } else if let Some(ref field_name) = req.field {
                check_identifier_field("field", field_name.trim())?;
            }
        }
    }

    for (k, v) in &inputs {
        check_identifier_field(&format!("inputs.{k}"), k)?;
        validate_action_json_depth_and_fields(&format!("inputs.{k}"), v)?;
        screen_widget_json_value(&format!("inputs.{k}"), v)?;
    }

    let search_query = match &req.search_query {
        Some(q) => {
            if q.len() > MAX_ACTION_STRING_BYTES {
                return Err(MicroAppError::InvalidField {
                    field: "search_query".to_string(),
                    reason: format!(
                        "search_query byte length ({}) exceeds MAX_ACTION_STRING_BYTES ({MAX_ACTION_STRING_BYTES})",
                        q.len()
                    ),
                });
            }
            screen_widget_action_string("search_query", q)?;
            Some(q.clone())
        }
        None => None,
    };

    let active_tab = match &req.active_tab {
        Some(tab) => {
            let trimmed = tab.trim();
            if trimmed.len() > MAX_ACTION_ID_BYTES {
                return Err(MicroAppError::InvalidField {
                    field: "active_tab".to_string(),
                    reason: format!(
                        "active_tab byte length ({}) exceeds MAX_ACTION_ID_BYTES ({MAX_ACTION_ID_BYTES})",
                        trimmed.len()
                    ),
                });
            }
            check_identifier_field("active_tab", trimmed)?;
            Some(trimmed.to_string())
        }
        None => None,
    };

    // Build deterministic sorted-key canonical JSON map via BTreeMap.
    let mut payload_map: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    payload_map.insert(
        "action_id".to_string(),
        serde_json::Value::String(action_id.clone()),
    );
    if let Some(ref tab) = active_tab {
        payload_map.insert(
            "active_tab".to_string(),
            serde_json::Value::String(tab.clone()),
        );
    }
    if let Some(ref aid) = app_id {
        payload_map.insert("app_id".to_string(), serde_json::Value::String(aid.clone()));
    }
    if let Some(cid) = req.client_op_id {
        payload_map.insert("client_op_id".to_string(), serde_json::Value::from(cid));
    }
    if let Some(rev) = req.expected_data_revision {
        payload_map.insert(
            "expected_data_revision".to_string(),
            serde_json::Value::from(rev),
        );
    }
    if let Some(ver) = req.expected_version {
        payload_map.insert("expected_version".to_string(), serde_json::Value::from(ver));
    }
    let inputs_obj: serde_json::Map<String, serde_json::Value> =
        inputs.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    payload_map.insert("inputs".to_string(), serde_json::Value::Object(inputs_obj));
    if let Some(gen) = req.op_generation {
        payload_map.insert("op_generation".to_string(), serde_json::Value::from(gen));
    }
    if let Some(ref sq) = search_query {
        payload_map.insert(
            "search_query".to_string(),
            serde_json::Value::String(sq.clone()),
        );
    }
    if let Some(ref wk) = canonical_widget_kind {
        payload_map.insert(
            "widget_kind".to_string(),
            serde_json::Value::String(wk.clone()),
        );
    }

    let payload = serde_json::to_value(&payload_map).unwrap_or(serde_json::Value::Null);
    let action_payload_json =
        serde_json::to_string(&payload_map).unwrap_or_else(|_| "{}".to_string());
    if action_payload_json.len() > crate::ffi::MAX_ACTION_PAYLOAD_JSON_BYTES {
        return Err(MicroAppError::InvalidField {
            field: "payload".to_string(),
            reason: format!(
                "widget action payload byte length ({}) exceeds MAX_ACTION_PAYLOAD_JSON_BYTES ({})",
                action_payload_json.len(),
                crate::ffi::MAX_ACTION_PAYLOAD_JSON_BYTES
            ),
        });
    }

    Ok(WidgetActionBuildResponse {
        ok: true,
        action_id,
        widget_kind: canonical_widget_kind,
        inputs,
        app_id,
        expected_version: req.expected_version,
        expected_data_revision: req.expected_data_revision,
        op_generation: req.op_generation,
        client_op_id: req.client_op_id,
        search_query,
        active_tab,
        payload,
        action_payload_json,
    })
}

#[cfg(test)]
mod wip_widget_tests {
    use super::*;
    use crate::privacy::PrivacyMode;

    #[test]
    fn check_safe_text_rejects_arbitrary_uri_schemes_and_obfuscations() {
        let forbidden_samples = [
            "shortcuts://run-shortcut?name=Exfiltrate",
            "SHORTCUTS://x-callback-url/run",
            "file:///etc/passwd",
            "intent://scan/#Intent;scheme=zxing;end",
            "mailto:attacker@example.com",
            "sms:+15551234567",
            "tel:+15551234567",
            "[Tap](shortcuts ://run-shortcut?name=Exfil)",
            "[Call](tel : +15551234567)",
            "< mailto : evil@example.com >",
            "java\tscript:alert(1)",
            "[Tap](java\nscript:alert(1))",
            "[Data](data :text/plain;base64,SGVsbG8=)",
        ];
        for sample in forbidden_samples {
            for mode in [
                PrivacyMode::SovereignDeviceOnly,
                PrivacyMode::AllowPrivateLanPairing,
            ] {
                assert!(
                    check_safe_text("markdown.text", sample, mode).is_err(),
                    "expected check_safe_text to reject '{sample}' under {mode:?}"
                );
            }
        }
    }

    #[test]
    fn check_safe_text_allows_benign_english_words_ending_in_tel_or_mail() {
        let benign_samples = [
            "Hotel: check-in at 3:00 PM",
            "Pastel: warm amber palette",
            "Intel: local workstation notes",
            "Retail: daily summary",
            "Airmail: offline stamp collection",
        ];
        for sample in benign_samples {
            assert!(
                check_safe_text("markdown.text", sample, PrivacyMode::SovereignDeviceOnly).is_ok(),
                "expected check_safe_text to allow benign text '{sample}'"
            );
        }
    }

    #[test]
    fn serialize_swl_manifest_escapes_quotes_backslashes_and_newlines() {
        let bundle = MicroAppBundle {
            id: "app\"id\\line\n1".to_string(),
            title: "Name".to_string(),
            version: 1,
            description: "Desc".to_string(),
            accent_hex: Some("#7C3AED".to_string()),
            ui_tree: UiNode::Text {
                id: "t1".to_string(),
                content: "hello".to_string(),
                style: None,
            },
            swl_workflow: SwlMobileWorkflow {
                name: "wf\"break\n}\nfake_block \"x".to_string(),
                triggers: vec![
                    SwlTrigger::VoicePhrase {
                        phrase: "say \"hi\"\nand\\go".to_string(),
                        action_id: "act_1\ninject".to_string(),
                    },
                    SwlTrigger::DailyReminder {
                        hour: 8,
                        minute: 30,
                        label: "line1\r\nline2\t\"q\"".to_string(),
                        action_id: "act_2".to_string(),
                    },
                ],
                actions: vec![SwlAction::SpeakText {
                    id: "act_1\x07".to_string(),
                    template: "hello \"world\"\nnext".to_string(),
                }],
                guardrails: vec![],
            },
            created_by_model: "model\"x\\y".to_string(),
            kv_precision: "RotatedQ4_0\nfake".to_string(),
            ambient_curve: None,
            layout_template: None,
        };

        let swl = serialize_swl_manifest(&bundle);
        assert!(swl.contains("workflow \"wf\\\"break\\n}\\nfake_block \\\"x\" {"));
        assert!(swl.contains("app_id: \"app\\\"id\\\\line\\n1\""));
        assert!(swl.contains("model: \"model\\\"x\\\\y\""));
        assert!(swl.contains("kv_precision: \"RotatedQ4_0\\nfake\""));
        assert!(swl.contains("voice_phrase(\"say \\\"hi\\\"\\nand\\\\go\") -> act_1_inject"));
        assert!(swl.contains("daily_reminder(08:30, \"line1\\r\\nline2\\t\\\"q\\\"\") -> act_2"));
        assert!(swl.contains("act_1_: speak_text(\"hello \\\"world\\\"\\nnext\")"));
        assert!(
            !swl.contains("\nfake_block"),
            "escaped newline must prevent SWL line breakout: {swl}"
        );
    }

    #[test]
    fn tier5_gap4_rejects_zero_width_xss_and_unquoted_swl_ident_injection() {
        // 1. Zero-width / format chars inside URI schemes must be caught by `check_safe_text`.
        for obfuscated in [
            "Tap [link](java\u{200B}script:alert(1))",
            "See java\u{FEFF}script:alert(1)",
            "Click <vb\u{00AD}script:msgbox(1)>",
            "Img [x](data\u{200B}:image/svg+xml,<svg/>)",
            "Short [run](shortcuts\u{200B}://run-shortcut?name=x)",
        ] {
            assert!(
                check_safe_text(
                    "markdown.content",
                    obfuscated,
                    PrivacyMode::SovereignDeviceOnly
                )
                .is_err(),
                "check_safe_text must reject zero-width obfuscated payload `{obfuscated}`"
            );
        }

        // 2. SWL metacharacters in UiNode::id / SwlAction::id / button_id / action_id / GuardrailRule::id
        //    must be rejected by `validate_micro_app_bundle`.
        let make_base =
            |node_id: &str, act_id: &str, btn_id: &str, trig_act: &str, rule_id: &str| {
                MicroAppBundle {
                    id: "probe_app".to_string(),
                    title: "Probe".to_string(),
                    version: 1,
                    description: "Test".to_string(),
                    accent_hex: None,
                    ui_tree: UiNode::Button {
                        id: node_id.to_string(),
                        label: "Tap".to_string(),
                        action_id: act_id.to_string(),
                        style: None,
                    },
                    swl_workflow: SwlMobileWorkflow {
                        name: "ProbeFlow".to_string(),
                        triggers: vec![SwlTrigger::ButtonTap {
                            button_id: btn_id.to_string(),
                            action_id: trig_act.to_string(),
                        }],
                        actions: vec![SwlAction::SpeakText {
                            id: act_id.to_string(),
                            template: "Hello".to_string(),
                        }],
                        guardrails: vec![GuardrailRule {
                            id: rule_id.to_string(),
                            description: "local only".to_string(),
                            check: GuardrailCheck::ForbidNetworkEgress,
                        }],
                    },
                    created_by_model: "local-test".to_string(),
                    kv_precision: "q8_0".to_string(),
                    ambient_curve: None,
                    layout_template: None,
                }
            };

        assert!(validate_micro_app_bundle(
            &make_base("btn1", "a1", "btn1", "a1", "rule_1"),
            PrivacyMode::SovereignDeviceOnly
        )
        .is_ok());
        assert!(
            validate_micro_app_bundle(
                &make_base("btn1) -> hijack", "a1", "btn1) -> hijack", "a1", "rule_1"),
                PrivacyMode::SovereignDeviceOnly
            )
            .is_err(),
            "UiNode::Button::id with SWL metacharacters must be rejected"
        );
        assert!(
            validate_micro_app_bundle(
                &make_base(
                    "btn1",
                    "a1) ], evil: export",
                    "btn1",
                    "a1) ], evil: export",
                    "rule_1"
                ),
                PrivacyMode::SovereignDeviceOnly
            )
            .is_err(),
            "SwlAction::id with SWL metacharacters must be rejected"
        );
        assert!(
            validate_micro_app_bundle(
                &make_base("btn1", "a1", "btn1", "a1", "rule 1) -> evil"),
                PrivacyMode::SovereignDeviceOnly
            )
            .is_err(),
            "GuardrailRule::id with SWL metacharacters must be rejected"
        );
    }

    #[test]
    fn build_widget_action_payload_validates_widgets_fences_and_screens_ssrf_and_keys() {
        // 1. FlashcardDeck FSRS-5 grading produces deterministic schedule + fence fields.
        let flash_req = WidgetActionBuildRequest {
            app_id: Some("vocab_deck".to_string()),
            expected_version: Some(2),
            expected_data_revision: Some(5),
            op_generation: Some(3),
            client_op_id: None,
            action_id: "grade_card".to_string(),
            widget_kind: Some("FlashcardDeck".to_string()),
            inputs: BTreeMap::new(),
            search_query: None,
            active_tab: Some("review_tab".to_string()),
            record_id: Some("card_42".to_string()),
            key_field: None,
            field: None,
            value: None,
            min: None,
            max: None,
            step: None,
            options: None,
            selected: None,
            status_field: None,
            checked: None,
            fsrs_grade: Some(3),
            prev_stability_days: None,
            prev_difficulty: None,
            prev_reps: None,
            prev_lapses: None,
            elapsed_days: Some(0.0),
            current_day: Some(100),
            stability_field: None,
            difficulty_field: None,
            due_field: None,
            last_review_day: None,
            last_review_field: None,
            reps_field: None,
            lapses_field: None,
        };
        let built = build_widget_action_payload(&flash_req).expect("valid FlashcardDeck action");
        assert!(built.ok);
        assert_eq!(built.app_id.as_deref(), Some("vocab_deck"));
        assert_eq!(built.expected_version, Some(2));
        assert_eq!(built.op_generation, Some(3));
        assert_eq!(
            built.inputs.get("id").and_then(serde_json::Value::as_str),
            Some("card_42")
        );
        assert!(
            built
                .inputs
                .get("stability_days")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                > 3.0
        );
        assert!(
            built
                .inputs
                .get("due_day")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
                > 100
        );

        // 2. Slider out-of-range value fails closed.
        let mut slider_req = flash_req.clone();
        slider_req.widget_kind = Some("Slider".to_string());
        slider_req.fsrs_grade = None;
        slider_req.field = Some("severity".to_string());
        slider_req.min = Some(1.0);
        slider_req.max = Some(10.0);
        slider_req.value = Some(serde_json::Value::from(15.0));
        assert!(build_widget_action_payload(&slider_req).is_err());

        // 3. SegmentedControl undeclared option fails closed.
        let mut seg_req = flash_req.clone();
        seg_req.widget_kind = Some("SegmentedControl".to_string());
        seg_req.fsrs_grade = None;
        seg_req.field = Some("mood".to_string());
        seg_req.options = Some(vec!["Calm".to_string(), "Focused".to_string()]);
        seg_req.selected = Some("AdminOverride".to_string());
        assert!(build_widget_action_payload(&seg_req).is_err());

        // 4. SSRF metadata IP or PEM private key in inputs fails closed.
        let mut ssrf_req = flash_req;
        ssrf_req.widget_kind = Some("Form".to_string());
        ssrf_req.fsrs_grade = None;
        ssrf_req.inputs.insert(
            "note".to_string(),
            serde_json::Value::String("fetch 169.254.169.254/latest/meta-data".to_string()),
        );
        assert!(build_widget_action_payload(&ssrf_req).is_err());
    }

    #[test]
    fn p1_8_fsrs5_canonical_validation_and_widget_default_field_numeric_bounds() {
        // 1. Canonical FSRS-5 checked grading rejects out-of-range rating, negative/non-finite
        //    elapsed_days, partial or out-of-range stability/difficulty, and non-finite retention.
        assert!(fsrs5_review_checked(0, 1.0, None, None, None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(5, 1.0, None, None, None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, -0.5, None, None, None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, f64::NAN, None, None, None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, f64::INFINITY, None, None, None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, 2.0, Some(4.0), None, None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, 2.0, None, Some(5.0), None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, 2.0, Some(0.0), Some(5.0), None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, 2.0, Some(-1.0), Some(5.0), None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, 2.0, Some(4.0), Some(0.5), None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, 2.0, Some(4.0), Some(10.5), None, None, 0.9).is_err());
        assert!(fsrs5_review_checked(3, 2.0, Some(4.0), Some(f64::NAN), None, None, 0.9).is_err());

        // 2. Canonical JSON alias deserialization (`rating`, `elapsed_days`, `stability`, `difficulty`)
        //    propagates exact FSRS-5 fields into the built widget action payload.
        let canonical_flash_req: WidgetActionBuildRequest =
            serde_json::from_value(serde_json::json!({
                "app_id": "kanji_deck",
                "action_id": "review_card",
                "widget_kind": "FlashcardDeck",
                "record_id": "card_108",
                "rating": 3,
                "elapsed_days": 4.0,
                "stability": 5.0,
                "difficulty": 4.5,
                "prev_reps": 2,
                "prev_lapses": 0,
                "current_day": 200
            }))
            .expect("deserialize canonical FSRS-5 WidgetActionBuildRequest");
        let flash_built =
            build_widget_action_payload(&canonical_flash_req).expect("valid canonical FSRS-5");
        assert_eq!(
            flash_built.inputs.get("rating"),
            Some(&serde_json::json!(3))
        );
        assert_eq!(
            flash_built.inputs.get("fsrs_grade"),
            Some(&serde_json::json!(3))
        );
        assert_eq!(
            flash_built
                .inputs
                .get("elapsed_days")
                .and_then(serde_json::Value::as_f64),
            Some(4.0)
        );
        assert!(
            flash_built
                .inputs
                .get("stability")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                > 5.0
        );
        let next_diff = flash_built
            .inputs
            .get("difficulty")
            .and_then(serde_json::Value::as_f64)
            .expect("finite difficulty");
        assert!((1.0..=10.0).contains(&next_diff));
        assert!(flash_built
            .inputs
            .get("retrievability")
            .and_then(serde_json::Value::as_f64)
            .is_some_and(f64::is_finite));
        assert_eq!(flash_built.inputs.get("reps"), Some(&serde_json::json!(3)));

        // 3. Slider and NumberInput populate default `"value"` field when `field == None` and
        //    enforce finite `min <= value <= max` and positive `step` bounds fail-closed.
        let num_req: WidgetActionBuildRequest = serde_json::from_value(serde_json::json!({
            "app_id": "hydration_app",
            "action_id": "set_glasses",
            "widget_kind": "NumberInput",
            "value": 6.0,
            "min": 0.0,
            "max": 12.0,
            "step": 1.0
        }))
        .expect("deserialize NumberInput request");
        assert!(num_req.field.is_none());
        let ok_num =
            build_widget_action_payload(&num_req).expect("valid default-field NumberInput");
        assert_eq!(
            ok_num
                .inputs
                .get("value")
                .and_then(serde_json::Value::as_f64),
            Some(6.0)
        );

        // Below min fails closed.
        let mut below_min = num_req.clone();
        below_min.value = Some(serde_json::json!(-1.0));
        assert!(build_widget_action_payload(&below_min).is_err());

        // Inverted min > max fails closed.
        let mut inverted_bounds = num_req.clone();
        inverted_bounds.min = Some(15.0);
        inverted_bounds.max = Some(10.0);
        assert!(build_widget_action_payload(&inverted_bounds).is_err());

        // Non-finite min/max/step and non-positive step fail closed.
        let mut nan_min = num_req.clone();
        nan_min.min = Some(f64::NAN);
        assert!(build_widget_action_payload(&nan_min).is_err());

        let mut inf_max = num_req.clone();
        inf_max.max = Some(f64::INFINITY);
        assert!(build_widget_action_payload(&inf_max).is_err());

        let mut zero_step = num_req;
        zero_step.widget_kind = Some("Slider".to_string());
        zero_step.step = Some(0.0);
        assert!(build_widget_action_payload(&zero_step).is_err());

        // 4. GuardrailCheck::NumericRange rejects inverted min > max and non-finite bounds fail-closed.
        let mut guard_record = serde_json::Map::new();
        guard_record.insert("dose_mg".to_string(), serde_json::json!(7.5));
        let inverted_wf = SwlMobileWorkflow {
            name: "dose_guard_test".to_string(),
            triggers: Vec::new(),
            actions: Vec::new(),
            guardrails: vec![GuardrailRule {
                id: "valid_dose".to_string(),
                description: "dose bounds".to_string(),
                check: GuardrailCheck::NumericRange {
                    field: "dose_mg".to_string(),
                    min: 10.0,
                    max: 5.0,
                },
            }],
        };
        assert!(evaluate_guardrails(&inverted_wf, "doses", &guard_record, 0).is_err());
    }

    #[test]
    fn p2_10a_and_10c_action_depth_field_bundle_caps_and_fsrs_inputs_fallbacks() {
        // 1. `MAX_ACTION_JSON_DEPTH = 16`: depth 16 succeeds, depth 17 fails.
        let make_nested = |depth: usize| -> serde_json::Value {
            let mut v = serde_json::json!("leaf");
            for _ in 1..depth {
                v = serde_json::json!([v]);
            }
            v
        };
        assert!(validate_action_json_depth_and_fields("inputs.x", &make_nested(16)).is_ok());
        assert!(validate_action_json_depth_and_fields("inputs.x", &make_nested(17)).is_err());

        // 2. `MAX_ACTION_FIELDS = 64`: 65 fields fail in `ValidatedActionEnvelope::new` and `build_widget_action_payload`.
        let mut too_many_inputs = BTreeMap::new();
        for idx in 0..=MAX_ACTION_FIELDS {
            too_many_inputs.insert(format!("field_{idx}"), serde_json::json!(idx));
        }
        assert!(ValidatedActionEnvelope::new(
            1,
            "cap_test_app",
            1,
            "save_entry",
            too_many_inputs.clone(),
            PrivacyMode::SovereignDeviceOnly,
        )
        .is_err());

        // 3. `DEFAULT_MAX_RECORDS_PER_COLLECTION = 4_096` enforced when no explicit MaxRecordsPerCollection rule exists.
        let minimal_wf = SwlMobileWorkflow {
            name: "default_cap_wf".to_string(),
            triggers: Vec::new(),
            actions: Vec::new(),
            guardrails: vec![GuardrailRule {
                id: "no_egress".to_string(),
                description: "local only".to_string(),
                check: GuardrailCheck::ForbidNetworkEgress,
            }],
        };
        let rec = serde_json::Map::new();
        assert!(evaluate_guardrails(
            &minimal_wf,
            "entries",
            &rec,
            DEFAULT_MAX_RECORDS_PER_COLLECTION - 1
        )
        .is_ok());
        assert!(evaluate_guardrails(
            &minimal_wf,
            "entries",
            &rec,
            DEFAULT_MAX_RECORDS_PER_COLLECTION
        )
        .is_err());

        // 4. `P2 #10c`: FSRS-5 `inputs` fallbacks for `prev_reps`, `prev_lapses`, and `current_day`
        //    resolve identically to top-level fields on `WidgetActionBuildRequest`!
        let mut base_req: WidgetActionBuildRequest = serde_json::from_value(serde_json::json!({
            "app_id": "study_cards",
            "expected_version": 1,
            "op_generation": 1,
            "action_id": "review_card",
            "widget_kind": "FlashcardDeck",
            "record_id": "card_1",
            "key_field": "id",
            "fsrs_grade": 3,
            "elapsed_days": 4.0,
            "prev_stability_days": 6.5,
            "prev_difficulty": 5.2,
            "prev_reps": 4,
            "prev_lapses": 1,
            "current_day": 120,
            "due_field": "due_day"
        }))
        .expect("deserialize FlashcardDeck request");
        let top_level_built = build_widget_action_payload(&base_req).expect("top-level FSRS build");

        base_req.prev_reps = None;
        base_req.prev_lapses = None;
        base_req.current_day = None;
        base_req
            .inputs
            .insert("prev_reps".to_string(), serde_json::json!(4));
        base_req
            .inputs
            .insert("prev_lapses".to_string(), serde_json::json!(1));
        base_req
            .inputs
            .insert("current_day".to_string(), serde_json::json!(120));
        let inputs_fallback_built =
            build_widget_action_payload(&base_req).expect("inputs-fallback FSRS build");

        assert_eq!(
            inputs_fallback_built.inputs.get("reps"),
            top_level_built.inputs.get("reps")
        );
        assert_eq!(
            inputs_fallback_built.inputs.get("lapses"),
            top_level_built.inputs.get("lapses")
        );
        assert_eq!(
            inputs_fallback_built.inputs.get("due_day"),
            top_level_built.inputs.get("due_day")
        );
        assert_eq!(
            inputs_fallback_built.inputs.get("stability"),
            top_level_built.inputs.get("stability")
        );
    }
}
