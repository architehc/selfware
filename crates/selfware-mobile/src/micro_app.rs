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
    /// Optional accent color hex string (`#RRGGBB`) applied to native theme highlights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hex: Option<String>,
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
            | Self::SetStateValue { id, .. } => id,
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
                operation,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.source_collection"), source_collection)?;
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
            }
            SwlAction::ExportLocalFile { collection, .. } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
            }
            SwlAction::DeleteRecord {
                collection,
                key_field,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
                check_identifier_field(&format!("{prefix}.key_field"), key_field)?;
            }
            SwlAction::ToggleRecordField {
                collection,
                key_field,
                field,
                ..
            } => {
                check_identifier_field(&format!("{prefix}.collection"), collection)?;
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
    if let Some(accent) = &bundle.accent_hex {
        out.push_str(&format!("  accent_hex: \"{accent}\"\n"));
    }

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
            SwlAction::DeleteRecord {
                id,
                collection,
                key_field,
            } => {
                out.push_str(&format!(
                    "    {id}: delete_record({collection}, key={key_field})\n"
                ));
            }
            SwlAction::ToggleRecordField {
                id,
                collection,
                key_field,
                field,
            } => {
                out.push_str(&format!(
                    "    {id}: toggle_record_field({collection}, key={key_field}, field={field})\n"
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
                    "    {id}: increment_field({collection}, key={key_field}, field={field}, delta={delta})\n"
                ));
            }
            SwlAction::SetStateValue {
                id,
                key,
                value_field,
            } => {
                out.push_str(&format!(
                    "    {id}: set_state_value({key} <- {value_field})\n"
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
