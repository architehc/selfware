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

use crate::privacy::{classify_endpoint_privacy_tier, EndpointPrivacyTier, PrivacyMode};

/// Maximum permitted nesting depth for a declarative [`UiNode`] tree.
pub const MAX_UI_TREE_DEPTH: usize = 12;

/// Maximum permitted total node count for a declarative [`UiNode`] tree.
pub const MAX_UI_NODE_COUNT: usize = 256;

/// Maximum permitted byte length of an `app_id`.
pub const MAX_APP_ID_LEN: usize = 48;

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
        /// Ordered child widgets.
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
}

impl UiNode {
    /// Return the unique node identifier of this widget.
    pub fn id(&self) -> &str {
        match self {
            Self::VStack { id, .. }
            | Self::HStack { id, .. }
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
            | Self::VoicePromptButton { id, .. } => id,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
        /// Plaintext speech template.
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
}

impl SwlAction {
    /// Return the unique identifier of this action.
    pub fn id(&self) -> &str {
        match self {
            Self::AppendRecord { id, .. }
            | Self::UpdateRecord { id, .. }
            | Self::ComputeSummary { id, .. }
            | Self::SpeakText { id, .. }
            | Self::ExportLocalFile { id, .. } => id,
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

    let mut action_ids = HashSet::new();
    for (idx, action) in bundle.swl_workflow.actions.iter().enumerate() {
        let prefix = format!("swl_workflow.actions[{idx}]");
        let id = action.id();
        check_non_empty_and_safe(&format!("{prefix}.id"), id, privacy_mode)?;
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
                if fields.is_empty() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.fields"),
                        reason: "AppendRecord requires at least one field".to_string(),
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
                check_identifier_field(&format!("{prefix}.key_field"), key_field)?;
                if fields.is_empty() {
                    return Err(MicroAppError::InvalidField {
                        field: format!("{prefix}.fields"),
                        reason: "UpdateRecord requires at least one field".to_string(),
                    });
                }
                for (f_idx, f) in fields.iter().enumerate() {
                    check_identifier_field(&format!("{prefix}.fields[{f_idx}]"), f)?;
                }
            }
            SwlAction::ComputeSummary {
                source_collection,
                target_metric,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.source_collection"), source_collection)?;
                check_identifier_field(&format!("{prefix}.target_metric"), target_metric)?;
            }
            SwlAction::SpeakText { template, .. } => {
                check_non_empty_and_safe(&format!("{prefix}.template"), template, privacy_mode)?;
            }
            SwlAction::ExportLocalFile { collection, .. } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
            }
        }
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
                require_action(&action_ids, action_id, &format!("{prefix}.action_id"))?;
            }
            SwlTrigger::ButtonTap {
                button_id,
                action_id,
            } => {
                check_non_empty_and_safe(&format!("{prefix}.button_id"), button_id, privacy_mode)?;
                if !button_ids.contains(button_id) {
                    return Err(MicroAppError::DanglingReference {
                        source_field: format!("{prefix}.button_id"),
                        target_kind: "button",
                        target_id: button_id.clone(),
                    });
                }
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
                require_action(&action_ids, action_id, &format!("{prefix}.action_id"))?;
            }
        }
    }

    // Validate workflow guardrails.
    let mut guardrail_ids = HashSet::new();
    for (idx, rule) in bundle.swl_workflow.guardrails.iter().enumerate() {
        let prefix = format!("swl_workflow.guardrails[{idx}]");
        check_non_empty_and_safe(&format!("{prefix}.id"), &rule.id, privacy_mode)?;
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
            GuardrailCheck::ForbidNetworkEgress | GuardrailCheck::RequireLocalStorageOnly => {}
        }
    }

    Ok(())
}

/// Evaluate deterministic [`SwlMobileWorkflow`] guardrails against a candidate record write.
pub fn evaluate_guardrails(
    workflow: &SwlMobileWorkflow,
    collection: &str,
    record: &serde_json::Map<String, serde_json::Value>,
    existing_collection_len: usize,
) -> Result<(), MicroAppError> {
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
                if target == collection && existing_collection_len >= *max_records {
                    return Err(MicroAppError::GuardrailRejected {
                        rule_id: rule.id.clone(),
                        reason: format!(
                            "collection '{collection}' reached max limit of {max_records} records"
                        ),
                    });
                }
            }
            GuardrailCheck::ForbidNetworkEgress | GuardrailCheck::RequireLocalStorageOnly => {}
        }
    }
    Ok(())
}

/// Render a deterministic human-readable `manifest.swl` representation of a validated bundle.
pub fn serialize_swl_manifest(bundle: &MicroAppBundle) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "workflow \"{}\" {{\n  app_id: \"{}\"\n  version: {}\n  model: \"{}\"\n  kv_precision: \"{}\"\n",
        bundle.swl_workflow.name,
        bundle.id,
        bundle.version,
        bundle.created_by_model,
        bundle.kv_precision
    ));

    out.push_str("  triggers: [\n");
    for trigger in &bundle.swl_workflow.triggers {
        match trigger {
            SwlTrigger::VoicePhrase { phrase, action_id } => {
                out.push_str(&format!("    voice_phrase(\"{phrase}\") -> {action_id}\n"));
            }
            SwlTrigger::ButtonTap {
                button_id,
                action_id,
            } => {
                out.push_str(&format!("    button_tap({button_id}) -> {action_id}\n"));
            }
            SwlTrigger::DailyReminder {
                hour,
                minute,
                label,
                action_id,
            } => {
                out.push_str(&format!(
                    "    daily_reminder({hour:02}:{minute:02}, \"{label}\") -> {action_id}\n"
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
                out.push_str(&format!(
                    "    {id}: append_record({collection}, [{}])\n",
                    fields.join(", ")
                ));
            }
            SwlAction::UpdateRecord {
                id,
                collection,
                key_field,
                fields,
            } => {
                out.push_str(&format!(
                    "    {id}: update_record({collection}, key={key_field}, [{}])\n",
                    fields.join(", ")
                ));
            }
            SwlAction::ComputeSummary {
                id,
                source_collection,
                target_metric,
                operation,
            } => {
                out.push_str(&format!(
                    "    {id}: compute_summary({source_collection} -> {target_metric}, {operation:?})\n"
                ));
            }
            SwlAction::SpeakText { id, template } => {
                out.push_str(&format!("    {id}: speak_text(\"{template}\")\n"));
            }
            SwlAction::ExportLocalFile {
                id,
                collection,
                format,
            } => {
                out.push_str(&format!(
                    "    {id}: export_local_file({collection}, {format:?})\n"
                ));
            }
        }
    }
    out.push_str("  ]\n");

    out.push_str("  guardrails: [\n");
    for rule in &bundle.swl_workflow.guardrails {
        out.push_str(&format!("    {}: {:?}\n", rule.id, rule.check));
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
    let values: Vec<f64> = records
        .iter()
        .filter_map(|rec| {
            let obj = rec.as_object()?;
            if let Some(field) = numeric_field {
                obj.get(field)?.as_f64()
            } else {
                obj.values().find_map(serde_json::Value::as_f64)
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
            | UiNode::Card { children, .. }
            | UiNode::Form { children, .. } => {
                for child in children {
                    walk(child, depth + 1, count, max_depth);
                }
            }
            UiNode::List { item_template, .. } => {
                walk(item_template, depth + 1, count, max_depth);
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
    check_non_empty_and_safe(&format!("{path}.id"), id, privacy_mode)?;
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
            if let Some(st) = style {
                check_safe_text(&format!("{path}.style"), st, privacy_mode)?;
            }
        }
        UiNode::Markdown { content, .. } => {
            check_non_empty_and_safe(&format!("{path}.content"), content, privacy_mode)?;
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

    // Reject script / WebView / dynamic evaluation vectors (App Store 2.5.2).
    const FORBIDDEN_SCRIPT_PATTERNS: &[(&str, &str)] = &[
        ("<script", "embedded <script> tag is forbidden"),
        ("</script", "embedded </script> tag is forbidden"),
        ("<iframe", "embedded <iframe> tag is forbidden"),
        ("javascript:", "javascript: URI is forbidden"),
        ("vbscript:", "vbscript: URI is forbidden"),
        ("data:text/html", "HTML data URI is forbidden"),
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
        if lower.contains(pat) {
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
        if lower.contains(pat) {
            return Err(MicroAppError::SecurityViolation {
                field: field.to_string(),
                reason: (*reason).to_string(),
            });
        }
    }

    // Reject embedded URLs / external callbacks.
    const URL_SCHEMES: &[&str] = &["http://", "https://", "ws://", "wss://", "ftp://"];
    for scheme in URL_SCHEMES {
        let mut search_from = 0usize;
        while let Some(rel_idx) = lower[search_from..].find(scheme) {
            let abs_idx = search_from + rel_idx;
            let candidate = value[abs_idx..]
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
    /// Model that created or last edited the bundle.
    pub created_by_model: String,
    /// KV-cache precision recorded on the bundle.
    pub kv_precision: String,
    /// Available rollback snapshot versions (ascending).
    pub snapshot_versions: Vec<u64>,
    /// Extra UI statistics (`nodes`, `depth`).
    pub ui_stats: BTreeMap<String, usize>,
}
