//! Composable Mobile Component Pipeline (Workflows, Reminders, Productivity, General Charts).
//!
//! Pure-Rust, zero-egress (`0 B`) declarative composition engine connecting 16 canonical
//! mobile components across 4 domains onto Lean-verified [`ComponentAtom`] port pipelines,
//! [`MicroAppBundle`] UI trees, Kaleido Day/Night WCAG contrast audits, and 1:1 Android
//! Jetpack Compose / iOS SwiftUI contracts for Phone and Tablet form factors.
//!
//! # Key Subsystems
//! 1. **Canonical 4-Domain, 16-Component Catalog ([`canonical_composable_components`]):**
//!    - `workflows` (`wf_trigger_gate`, `wf_taint_airlock`, `wf_human_signoff`, `wf_snapshot_commit`)
//!    - `reminders` (`rem_cadence_alarm`, `rem_grace_snooze`, `rem_single_pin`, `rem_biometric_nudge`)
//!    - `productivity` (`prod_inbox_triage`, `prod_focus_timer`, `prod_checklist_anvil`, `prod_budget_tally`)
//!    - `general_charts` (`chart_workflow_spark`, `chart_focus_line`, `chart_habit_bars`, `chart_budget_progress`)
//! 2. **Strict Port-Typed & Taint-Gated Composition ([`compose_component_pipeline`]):**
//!    - Chains `1..=8` components over [`CompositionPortType`] via [`try_compose_chain`], enforcing
//!      `egress_bytes == 0`, `biometric_bytes == 0`, `seed_bytes == 0`, and `preserves_undo == true`.
//!    - Evaluates [`evaluate_composition_autonomy`] fail-closed against tainted `L1`/`L3` or
//!      unconfirmed `L3` requests.
//! 3. **Chart Primitive Safety & Tick Density Guards ([`ChartPrimitiveSpec`]):**
//!    - Enforces finite numeric bounds (`min <= max`, `!is_nan()`, `!is_infinite()`), non-empty
//!      series/unit labels, Kaleido AAA body ink (`>= 7.0:1`), non-text accent contrast (`>= 3.0:1`),
//!      and viewport tick ceilings (`<= 6` on [`ComponentFormFactor::Phone`], `<= 12` on
//!      [`ComponentFormFactor::Tablet`]).
//! 4. **Kaleido Day/Night Audit, Per-Theme OKLCH Projection & 1:1 Platform Contracts:**
//!    - Separates Kaleido body ink AAA (`#181A18` on `#F4EFE4`, `#EDE7DA` on `#101210`) from
//!      UI/non-text accent contrast (`#9E2A2B` on `#F4EFE4`, `#E09F3E` on `#101210`) while
//!      projecting accents cleanly across all [`LayoutAuditTheme::ALL`] themes via
//!      [`solve_universal_aa_accent`] and [`solve_oklch_for_contrast`].
//!    - Emits Phone (`1`-col stack) and Tablet (`2`-col Folio spread, `.presentationSizing(.page)`)
//!      projections (`>= 48 dp` Android, `>= 44 pt` iOS, `corner_radius_px <= 2`) plus 1:1
//!      `testTag` / `accessibilityIdentifier` parity payloads.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::app_archetype_catalog::{
    solve_oklch_for_contrast, solve_universal_aa_accent, OklchColor, ThemeValidationResult,
};
use crate::formal_conformance::{
    evaluate_composition_autonomy, is_privacy_safe, try_compose_chain, AutonomyLevel,
    ComponentAtom, CompositionExecDecision, CompositionPortType, CompositionTaintLevel,
};
use crate::layout::{AppLayoutTemplate, ResponsiveColumns, ResponsiveSpan};
use crate::layout_validator::{
    audit_micro_app_layout_guidelines, contrast_ratio_hex, parse_hex_rgb, LayoutAuditReport,
    LayoutAuditTheme, ViewportPlatform,
};
use crate::micro_app::{
    validate_micro_app_bundle, AmbientCurveBackdrop, ExportFormat, GuardrailCheck, GuardrailRule,
    MicroAppBundle, MicroAppError, SummaryOp, SwlAction, SwlMobileWorkflow, SwlTrigger, UiNode,
};
use crate::privacy::PrivacyMode;
use crate::top_charts_widgets_and_productivity::{
    KALEIDO_DAY_ACCENT_HEX, KALEIDO_DAY_BG_HEX, KALEIDO_DAY_INK_HEX, MAX_KALEIDO_CORNER_RADIUS_PX,
    MIN_HIT_TARGET_DP, MIN_HIT_TARGET_PT, MIN_WCAG_AAA_CONTRAST, NOCTURNE_NIGHT_ACCENT_HEX,
    NOCTURNE_NIGHT_BG_HEX, NOCTURNE_NIGHT_INK_HEX,
};

// ============================================================================
// Constants & Studio Identifiers
// ============================================================================

/// Wire schema version emitted on Android and iOS composable component contracts.
pub const COMPOSABLE_PIPELINE_SCHEMA_VERSION: &str = "sw-composable-component-pipeline-v1";

/// Exact count of canonical composable components in the catalog (`4` domains × `4` components).
pub const CANONICAL_COMPOSABLE_COMPONENT_COUNT: usize = 16;

/// Exact count of canonical composable components per [`ComposableDomain`] (`4`).
pub const CANONICAL_COMPONENTS_PER_DOMAIN: usize = 4;

/// Maximum length of a composed component pipeline chain (`8`).
pub const MAX_COMPOSED_CHAIN_LENGTH: usize = 8;

/// Maximum permitted byte length of a [`ComposableComponentSpec::component_id`] (`48`).
pub const MAX_COMPONENT_ID_LEN: usize = 48;

/// Minimum WCAG 2.1 non-text UI/chart stroke/bar contrast ratio (`3.0:1`).
pub const MIN_CHART_NON_TEXT_CONTRAST: f64 = 3.0;

/// Minimum WCAG 2.1 AA normal-text/accent contrast ratio (`4.5:1`).
pub const MIN_CHART_AA_ACCENT_CONTRAST: f64 = 4.5;

/// Maximum X-axis tick labels permitted on [`ComponentFormFactor::Phone`] viewports (`6`).
pub const MAX_PHONE_CHART_X_TICKS: usize = 6;

/// Maximum X-axis tick labels permitted on [`ComponentFormFactor::Tablet`] viewports (`12`).
pub const MAX_TABLET_CHART_X_TICKS: usize = 12;

/// Minimum Android tablet viewport width in `dp` for 2-column Folio spread (`600 dp`).
pub const TABLET_FOLIO_MIN_WIDTH_DP: u16 = 600;

/// Minimum iPadOS tablet viewport width in `pt` for 2-column Folio spread (`680 pt`).
pub const TABLET_FOLIO_MIN_WIDTH_PT: u16 = 680;

/// Canonical local model identifier recorded on composed bundles.
pub const COMPOSABLE_MODEL_ID: &str = "FunctionGemma-270M-v5.1";

/// Canonical KV-cache precision recorded on composed bundles.
pub const COMPOSABLE_KV_PRECISION: &str = "RotatedQ4_0";

/// Studio tab identifier for the Workflows domain (`comp_tab_workflows`).
pub const STUDIO_TAB_WORKFLOWS: &str = "comp_tab_workflows";

/// Studio tab identifier for the Reminders domain (`comp_tab_reminders`).
pub const STUDIO_TAB_REMINDERS: &str = "comp_tab_reminders";

/// Studio tab identifier for the Productivity domain (`comp_tab_productivity`).
pub const STUDIO_TAB_PRODUCTIVITY: &str = "comp_tab_productivity";

/// Studio tab identifier for the General Charts domain (`comp_tab_charts`).
pub const STUDIO_TAB_CHARTS: &str = "comp_tab_charts";

/// Studio tab identifier for the Multi-Domain Composer workbench (`comp_tab_composer`).
pub const STUDIO_TAB_COMPOSER: &str = "comp_tab_composer";

/// All 5 canonical interactive Studio tabs in deterministic order.
pub const CANONICAL_STUDIO_TABS: [&str; 5] = [
    STUDIO_TAB_WORKFLOWS,
    STUDIO_TAB_REMINDERS,
    STUDIO_TAB_PRODUCTIVITY,
    STUDIO_TAB_CHARTS,
    STUDIO_TAB_COMPOSER,
];

// ============================================================================
// Fail-Closed Pipeline Error Hierarchy
// ============================================================================

/// Structured fail-closed errors emitted by the composable component pipeline.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum ComposablePipelineError {
    /// Pipeline request contained zero `component_ids`.
    #[error("composition rejected: component_ids must contain between 1 and {MAX_COMPOSED_CHAIN_LENGTH} entries")]
    EmptyComponentChain,

    /// Pipeline request exceeded [`MAX_COMPOSED_CHAIN_LENGTH`] (`8`).
    #[error("composition rejected: chain length {len} exceeds maximum {max}")]
    ChainLengthExceeded {
        /// Requested component count.
        len: usize,
        /// Hard maximum (`MAX_COMPOSED_CHAIN_LENGTH`).
        max: usize,
    },

    /// Duplicate `component_id` supplied within a single composition chain.
    #[error("composition rejected: duplicate component_id '{component_id}'")]
    DuplicateComponentId {
        /// Repeated component identifier.
        component_id: String,
    },

    /// `component_id` did not match the strict `^[a-z0-9_]{1,48}$` grammar.
    #[error("composition rejected: component_id '{component_id}' violates ^[a-z0-9_]{{1,48}}$")]
    InvalidComponentId {
        /// Malformed component identifier.
        component_id: String,
    },

    /// Requested `component_id` is not registered in the canonical 16-component catalog.
    #[error("composition rejected: unknown component_id '{component_id}'")]
    UnknownComponentId {
        /// Unknown component identifier.
        component_id: String,
    },

    /// Adjacent components in the chain had incompatible port types (`from.out_port != to.in_port`).
    #[error(
        "composition rejected: port mismatch '{from_component}' ({from_port:?}) -> '{to_component}' ({to_port:?})"
    )]
    PortTypeMismatch {
        /// Upstream component identifier.
        from_component: String,
        /// Upstream output port.
        from_port: CompositionPortType,
        /// Downstream component identifier.
        to_component: String,
        /// Downstream input port.
        to_port: CompositionPortType,
    },

    /// Component atom reported non-zero cloud egress, biometric leakage, or seed leakage.
    #[error(
        "composition rejected: privacy violation on '{component_id}' (egress={egress_bytes}, bio={biometric_bytes}, seed={seed_bytes})"
    )]
    PrivacySafetyViolation {
        /// Offending component identifier.
        component_id: String,
        /// Cloud egress byte count.
        egress_bytes: u64,
        /// Biometric template byte count.
        biometric_bytes: u64,
        /// Seed/mnemonic byte count.
        seed_bytes: u64,
    },

    /// Autonomous `L1` execution blocked because composed output taint is [`CompositionTaintLevel::Tainted`].
    #[error("composition blocked: autonomous L1 execution refused under tainted input")]
    BlockedTaintedAutonomousL1,

    /// Irreversible `L3` execution blocked because composed output taint is [`CompositionTaintLevel::Tainted`].
    #[error("composition blocked: L3 execution unconditionally refused under tainted input")]
    BlockedTaintedL3,

    /// Clean `L3` execution blocked because live `explicit_human_confirmed` or atom L3 gate was absent.
    #[error(
        "composition blocked: L3 execution requires explicit human confirmation and atom gate"
    )]
    BlockedAutonomousL3RequiresHuman,

    /// Chart primitive contained `NaN` or `±Inf` in values or bounds.
    #[error("chart '{component_id}' rejected: non-finite numeric value in '{field}'")]
    NonFiniteChartValue {
        /// Component identifier owning the chart.
        component_id: String,
        /// Field carrying the non-finite `f64`.
        field: String,
    },

    /// Chart primitive had empty title/unit/series or invalid bounds (`min > max`).
    #[error("chart '{component_id}' rejected: invalid bounds [{min}, {max}] or empty series")]
    InvalidChartBounds {
        /// Component identifier owning the chart.
        component_id: String,
        /// Lower bound.
        min: f64,
        /// Upper bound.
        max: f64,
    },

    /// Chart primitive exceeded the viewport X-axis tick density ceiling (`<= 6` phone, `<= 12` tablet).
    #[error(
        "chart '{component_id}' rejected on {form_factor:?}: {ticks} ticks exceeds cap {max_ticks}"
    )]
    ChartTickDensityExceeded {
        /// Component identifier owning the chart.
        component_id: String,
        /// Observed tick count.
        ticks: usize,
        /// Viewport tick ceiling.
        max_ticks: usize,
        /// Target form factor.
        form_factor: ComponentFormFactor,
    },

    /// Corner radius exceeded [`MAX_KALEIDO_CORNER_RADIUS_PX`] (`2 px`).
    #[error("kaleido geometry rejected: corner radius {radius_px}px exceeds max {max_px}px")]
    CornerRadiusExceeded {
        /// Requested corner radius.
        radius_px: u8,
        /// Maximum sharp-edge Kaleido corner radius (`2`).
        max_px: u8,
    },

    /// Kaleido body ink-on-canvas contrast fell below WCAG AAA (`7.0:1`).
    #[error(
        "kaleido contrast rejected: body ink contrast {measured:.2}:1 below required {min_required:.1}:1"
    )]
    BodyInkContrastTooLow {
        /// Measured contrast ratio.
        measured: f64,
        /// Minimum required WCAG AAA ratio (`7.0`).
        min_required: f64,
    },

    /// Kaleido UI/non-text accent contrast fell below WCAG non-text minimum (`3.0:1`).
    #[error(
        "kaleido contrast rejected: accent contrast {measured:.2}:1 below required {min_required:.1}:1"
    )]
    AccentContrastTooLow {
        /// Measured contrast ratio.
        measured: f64,
        /// Minimum required non-text contrast ratio (`3.0`).
        min_required: f64,
    },

    /// Hex color token could not be parsed as `#RRGGBB`.
    #[error("kaleido contrast rejected: invalid hex color '{token}'")]
    InvalidColorToken {
        /// Malformed hex color string.
        token: String,
    },

    /// Component failed `preserves_undo == true` invariant.
    #[error("composition rejected: component '{component_id}' does not preserve 1-tap undo")]
    UndoNotPreserved {
        /// Component violating undo preservation.
        component_id: String,
    },

    /// Component does not support the requested [`ComponentFormFactor`].
    #[error("composition rejected: component '{component_id}' does not support {form_factor:?}")]
    UnsupportedFormFactor {
        /// Component identifier.
        component_id: String,
        /// Unsupported target form factor.
        form_factor: ComponentFormFactor,
    },

    /// Component `tablet_column_span` was outside `1..=2`.
    #[error("composition rejected: component '{component_id}' has invalid tablet_column_span {span} (expected 1..=2)")]
    InvalidTabletColumnSpan {
        /// Component identifier.
        component_id: String,
        /// Invalid span value.
        span: u8,
    },

    /// Resulting [`MicroAppBundle`] failed Stage 1 schema or security validation.
    #[error("micro-app validation error: {0}")]
    MicroApp(#[from] MicroAppError),

    /// Projected Stage 2 [`audit_micro_app_layout_guidelines`] check failed on a theme.
    #[error("layout audit failed on theme {theme:?}: {detail}")]
    LayoutAuditFailed {
        /// Audited theme that reported violations.
        theme: LayoutAuditTheme,
        /// Summary of reported violations.
        detail: String,
    },
}

// ============================================================================
// Canonical Enums & Design Tokens
// ============================================================================

/// Closed 4-variant domain taxonomy for composable mobile components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComposableDomain {
    /// Local workflow DAG gates, taint airlocks, `swpoh1` sign-off, and atomic snapshot commits.
    Workflows,
    /// Deterministic local recurrence alarms, grace-shield snooze, single-pin, and wellness check-ins.
    Reminders,
    /// Inbox triage, acoustic-capped focus chronometers, spaced checklists, and minor-unit tallies.
    Productivity,
    /// Accessible responsive charts (`MetricSparkline`, `LineSeries`, `BarSeries`, `StackedProgress`).
    GeneralCharts,
}

impl ComposableDomain {
    /// All 4 canonical composable component domains in deterministic order.
    pub const ALL: [Self; 4] = [
        Self::Workflows,
        Self::Reminders,
        Self::Productivity,
        Self::GeneralCharts,
    ];

    /// Canonical `snake_case` wire identifier (`"workflows"`, `"reminders"`, `"productivity"`, `"general_charts"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workflows => "workflows",
            Self::Reminders => "reminders",
            Self::Productivity => "productivity",
            Self::GeneralCharts => "general_charts",
        }
    }

    /// Parse a domain wire identifier (case-insensitive, hyphen-tolerant).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "workflows" | "workflow" => Some(Self::Workflows),
            "reminders" | "reminder" => Some(Self::Reminders),
            "productivity" => Some(Self::Productivity),
            "general_charts" | "charts" | "chart" => Some(Self::GeneralCharts),
            _ => None,
        }
    }

    /// Concise human-readable title for UI headers and telemetry.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Workflows => "Workflows",
            Self::Reminders => "Reminders",
            Self::Productivity => "Productivity",
            Self::GeneralCharts => "General Charts",
        }
    }

    /// Canonical Studio tab tag shared 1:1 across Android `testTag` and iOS `accessibilityIdentifier`.
    pub const fn studio_tab_tag(self) -> &'static str {
        match self {
            Self::Workflows => STUDIO_TAB_WORKFLOWS,
            Self::Reminders => STUDIO_TAB_REMINDERS,
            Self::Productivity => STUDIO_TAB_PRODUCTIVITY,
            Self::GeneralCharts => STUDIO_TAB_CHARTS,
        }
    }
}

/// Kaleido archival paper / intaglio dark edition mode.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum KaleidoEditionMode {
    /// Warm archival vellum light palette (`#F4EFE4` canvas, `#181A18` ink, `#9E2A2B` wax-seal accent).
    #[default]
    ArchivalDay,
    /// Deep obsidian intaglio night palette (`#101210` canvas, `#EDE7DA` ink, `#E09F3E` brass accent).
    NocturneNight,
}

impl KaleidoEditionMode {
    /// Both canonical Kaleido edition modes.
    pub const ALL: [Self; 2] = [Self::ArchivalDay, Self::NocturneNight];

    /// Canonical `snake_case` wire identifier (`"archival_day"` | `"nocturne_night"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ArchivalDay => "archival_day",
            Self::NocturneNight => "nocturne_night",
        }
    }

    /// Parse a Kaleido edition mode wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "archival_day" | "day" | "light" => Some(Self::ArchivalDay),
            "nocturne_night" | "night" | "dark" => Some(Self::NocturneNight),
            _ => None,
        }
    }

    /// Canonical background canvas hex (`#F4EFE4` or `#101210`).
    pub const fn bg_hex(self) -> &'static str {
        match self {
            Self::ArchivalDay => KALEIDO_DAY_BG_HEX,
            Self::NocturneNight => NOCTURNE_NIGHT_BG_HEX,
        }
    }

    /// Canonical body ink hex (`#181A18` or `#EDE7DA`).
    pub const fn ink_hex(self) -> &'static str {
        match self {
            Self::ArchivalDay => KALEIDO_DAY_INK_HEX,
            Self::NocturneNight => NOCTURNE_NIGHT_INK_HEX,
        }
    }

    /// Canonical Kaleido accent hex (`#9E2A2B` or `#E09F3E`).
    pub const fn accent_hex(self) -> &'static str {
        match self {
            Self::ArchivalDay => KALEIDO_DAY_ACCENT_HEX,
            Self::NocturneNight => NOCTURNE_NIGHT_ACCENT_HEX,
        }
    }

    /// Sharp-edge Kaleido corner radius (`2 px`).
    pub const fn corner_radius_px(self) -> u8 {
        MAX_KALEIDO_CORNER_RADIUS_PX
    }
}

/// Target device form factor governing responsive stack/folio columns and chart tick ceilings.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ComponentFormFactor {
    /// Phone viewport (`< 600 dp/pt`, `1`-column stack, `>= 48 dp / 44 pt` hit targets, `<= 6` chart ticks).
    #[default]
    Phone,
    /// Tablet viewport (`>= 600 dp/pt`, `2`-column Folio spread, `.presentationSizing(.page)` on iPadOS, `<= 12` chart ticks).
    Tablet,
}

impl ComponentFormFactor {
    /// Both supported form factors.
    pub const ALL: [Self; 2] = [Self::Phone, Self::Tablet];

    /// Canonical `snake_case` wire identifier (`"phone"` | `"tablet"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Tablet => "tablet",
        }
    }

    /// Parse a form factor wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "phone" | "mobile" | "compact" => Some(Self::Phone),
            "tablet" | "ipad" | "folio" => Some(Self::Tablet),
            _ => None,
        }
    }

    /// Maximum X-axis ticks allowed without label overlap (`6` on Phone, `12` on Tablet).
    pub const fn max_chart_x_ticks(self) -> usize {
        match self {
            Self::Phone => MAX_PHONE_CHART_X_TICKS,
            Self::Tablet => MAX_TABLET_CHART_X_TICKS,
        }
    }

    /// Canonical layout column count (`1` on Phone, `2` on Tablet Folio spread).
    pub const fn default_columns(self) -> u8 {
        match self {
            Self::Phone => 1,
            Self::Tablet => 2,
        }
    }

    /// Logical layout mode wire token shared with Android & iOS Studio kits.
    pub const fn layout_mode(self) -> &'static str {
        match self {
            Self::Phone => "single_column_stack",
            Self::Tablet => "two_column_folio_spread",
        }
    }
}

// ============================================================================
// Chart Primitives & Verification
// ============================================================================

/// Closed 4-variant chart primitive taxonomy for [`ComposableDomain::GeneralCharts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartPrimitiveKind {
    /// Continuous trend line chart (`LineSeries`).
    LineSeries,
    /// Categorical/temporal vertical bar series (`BarSeries`).
    BarSeries,
    /// Multi-segment goal allocation bar (`StackedProgress`).
    StackedProgress,
    /// Compact inline latency/activity sparkline (`MetricSparkline`).
    MetricSparkline,
}

impl ChartPrimitiveKind {
    /// All 4 canonical chart primitive kinds.
    pub const ALL: [Self; 4] = [
        Self::LineSeries,
        Self::BarSeries,
        Self::StackedProgress,
        Self::MetricSparkline,
    ];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LineSeries => "line_series",
            Self::BarSeries => "bar_series",
            Self::StackedProgress => "stacked_progress",
            Self::MetricSparkline => "metric_sparkline",
        }
    }

    /// Parse a chart primitive kind wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "line_series" | "line_chart" | "line" => Some(Self::LineSeries),
            "bar_series" | "bar_chart" | "bar" => Some(Self::BarSeries),
            "stacked_progress" | "progress_bar" | "stacked" => Some(Self::StackedProgress),
            "metric_sparkline" | "sparkline" => Some(Self::MetricSparkline),
            _ => None,
        }
    }
}

/// Single labeled finite data sample within a [`ChartPrimitiveSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartDataPoint {
    /// Non-empty X-axis or category label.
    pub label: String,
    /// Primary finite Y-axis numeric sample.
    pub value: f64,
    /// Optional finite secondary/baseline numeric value (used by stacked allocations or targets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_value: Option<f64>,
}

/// Declarative chart specification enforced by finite guards, tick caps, and Kaleido contrast.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartPrimitiveSpec {
    /// Chart primitive visualization kind.
    pub kind: ChartPrimitiveKind,
    /// Accessible chart title.
    pub title: String,
    /// Non-empty accessible measurement unit label (e.g., `"ms"`, `"min"`, `"%"`, `"USD"`).
    pub unit_label: String,
    /// Clamped inclusive lower Y-axis bound (`min_bound <= max_bound`, finite).
    pub min_bound: f64,
    /// Clamped inclusive upper Y-axis bound (`min_bound <= max_bound`, finite).
    pub max_bound: f64,
    /// Non-empty ordered series points.
    pub points: Vec<ChartDataPoint>,
    /// Kaleido edition used for contrast auditing.
    pub edition: KaleidoEditionMode,
}

impl ChartPrimitiveSpec {
    /// Return a clamped copy of all finite point values inside `[self.min_bound, self.max_bound]`.
    pub fn clamped_values(&self) -> Result<Vec<f64>, ComposablePipelineError> {
        if !self.min_bound.is_finite() {
            return Err(ComposablePipelineError::NonFiniteChartValue {
                component_id: self.title.clone(),
                field: "min_bound".to_string(),
            });
        }
        if !self.max_bound.is_finite() {
            return Err(ComposablePipelineError::NonFiniteChartValue {
                component_id: self.title.clone(),
                field: "max_bound".to_string(),
            });
        }
        if self.min_bound > self.max_bound {
            return Err(ComposablePipelineError::InvalidChartBounds {
                component_id: self.title.clone(),
                min: self.min_bound,
                max: self.max_bound,
            });
        }
        let mut out = Vec::with_capacity(self.points.len());
        for (idx, pt) in self.points.iter().enumerate() {
            if !pt.value.is_finite() {
                return Err(ComposablePipelineError::NonFiniteChartValue {
                    component_id: self.title.clone(),
                    field: format!("points[{idx}].value"),
                });
            }
            if let Some(sec) = pt.secondary_value {
                if !sec.is_finite() {
                    return Err(ComposablePipelineError::NonFiniteChartValue {
                        component_id: self.title.clone(),
                        field: format!("points[{idx}].secondary_value"),
                    });
                }
            }
            out.push(pt.value.clamp(self.min_bound, self.max_bound));
        }
        Ok(out)
    }

    /// Validate this chart specification against finite guards, tick density, and Kaleido contrast.
    pub fn validate(
        &self,
        component_id: &str,
        form_factor: ComponentFormFactor,
    ) -> Result<ChartValidationSummary, ComposablePipelineError> {
        validate_chart_primitive(component_id, self, form_factor)
    }
}

/// Verified numeric and WCAG summary produced by [`validate_chart_primitive`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartValidationSummary {
    /// Validated chart kind.
    pub kind: ChartPrimitiveKind,
    /// Total X-axis tick count checked against `max_ticks`.
    pub tick_count: usize,
    /// Maximum ticks allowed on the target form factor.
    pub max_ticks: usize,
    /// Clamped series values inside `[min_bound, max_bound]`.
    pub clamped_values: Vec<f64>,
    /// Measured Kaleido body-ink contrast ratio (`>= 7.0:1`).
    pub body_ink_contrast: f64,
    /// Measured Kaleido non-text stroke/bar accent contrast ratio (`>= 3.0:1`).
    pub non_text_accent_contrast: f64,
}

/// Validate a [`ChartPrimitiveSpec`] fail-closed for finite values, bounds, labels, tick caps,
/// and Kaleido body-ink (`>= 7.0:1`) + non-text accent (`>= 3.0:1`) contrast.
pub fn validate_chart_primitive(
    component_id: &str,
    spec: &ChartPrimitiveSpec,
    form_factor: ComponentFormFactor,
) -> Result<ChartValidationSummary, ComposablePipelineError> {
    if spec.title.trim().is_empty() || spec.unit_label.trim().is_empty() || spec.points.is_empty() {
        return Err(ComposablePipelineError::InvalidChartBounds {
            component_id: component_id.to_string(),
            min: spec.min_bound,
            max: spec.max_bound,
        });
    }
    if !spec.min_bound.is_finite() {
        return Err(ComposablePipelineError::NonFiniteChartValue {
            component_id: component_id.to_string(),
            field: "min_bound".to_string(),
        });
    }
    if !spec.max_bound.is_finite() {
        return Err(ComposablePipelineError::NonFiniteChartValue {
            component_id: component_id.to_string(),
            field: "max_bound".to_string(),
        });
    }
    if spec.min_bound > spec.max_bound {
        return Err(ComposablePipelineError::InvalidChartBounds {
            component_id: component_id.to_string(),
            min: spec.min_bound,
            max: spec.max_bound,
        });
    }

    let max_ticks = form_factor.max_chart_x_ticks();
    if spec.points.len() > max_ticks {
        return Err(ComposablePipelineError::ChartTickDensityExceeded {
            component_id: component_id.to_string(),
            ticks: spec.points.len(),
            max_ticks,
            form_factor,
        });
    }

    let mut clamped_values = Vec::with_capacity(spec.points.len());
    for (idx, pt) in spec.points.iter().enumerate() {
        if pt.label.trim().is_empty() {
            return Err(ComposablePipelineError::InvalidChartBounds {
                component_id: component_id.to_string(),
                min: spec.min_bound,
                max: spec.max_bound,
            });
        }
        if !pt.value.is_finite() {
            return Err(ComposablePipelineError::NonFiniteChartValue {
                component_id: component_id.to_string(),
                field: format!("points[{idx}].value"),
            });
        }
        if let Some(sec) = pt.secondary_value {
            if !sec.is_finite() {
                return Err(ComposablePipelineError::NonFiniteChartValue {
                    component_id: component_id.to_string(),
                    field: format!("points[{idx}].secondary_value"),
                });
            }
        }
        clamped_values.push(pt.value.clamp(spec.min_bound, spec.max_bound));
    }

    let contrast = audit_kaleido_contrast(spec.edition, None, None, None)?;

    Ok(ChartValidationSummary {
        kind: spec.kind,
        tick_count: spec.points.len(),
        max_ticks,
        clamped_values,
        body_ink_contrast: contrast.body_ink_contrast_ratio,
        non_text_accent_contrast: contrast.accent_contrast_ratio,
    })
}

// ============================================================================
// Kaleido Contrast Separation & Per-Theme Projection
// ============================================================================

/// Kaleido Day/Night contrast audit separating body ink AAA (`>= 7.0:1`) from UI/non-text
/// accent (`>= 3.0:1`), plus a tri-theme universal AA projection via [`solve_universal_aa_accent`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KaleidoContrastAudit {
    /// Audited Kaleido edition mode.
    pub edition: KaleidoEditionMode,
    /// Canvas background hex (`#F4EFE4` or `#101210`).
    pub canvas_hex: String,
    /// Body ink foreground hex (`#181A18` or `#EDE7DA`).
    pub ink_hex: String,
    /// UI/chart accent hex (`#9E2A2B` or `#E09F3E`).
    pub accent_hex: String,
    /// Measured W3C WCAG 2.1 contrast ratio of `ink_hex` against `canvas_hex`.
    pub body_ink_contrast_ratio: f64,
    /// Measured W3C WCAG 2.1 contrast ratio of `accent_hex` against `canvas_hex`.
    pub accent_contrast_ratio: f64,
    /// `true` iff `body_ink_contrast_ratio >= 7.0` (WCAG AAA).
    pub body_ink_passes_aaa: bool,
    /// `true` iff `accent_contrast_ratio >= 3.0` (WCAG 2.1 non-text / large UI).
    pub accent_passes_non_text_aa: bool,
    /// `true` iff `accent_contrast_ratio >= 4.5` (WCAG 2.1 AA normal text).
    pub accent_passes_text_aa: bool,
    /// Hue-preserving universal AA accent solved across Dark/Light/NightRecovery via [`solve_universal_aa_accent`].
    pub universal_aa_accent_hex: String,
    /// Minimum WCAG 2.1 contrast ratio of `universal_aa_accent_hex` across all 9 AA surfaces.
    pub universal_aa_min_contrast: f64,
}

/// Validate Kaleido body ink (`>= 7.0:1`) and UI/non-text accent (`>= 3.0:1`) contrast ratios,
/// returning a [`KaleidoContrastAudit`] or failing closed on invalid/low-contrast colors.
pub fn audit_kaleido_contrast(
    edition: KaleidoEditionMode,
    canvas_override: Option<&str>,
    ink_override: Option<&str>,
    accent_override: Option<&str>,
) -> Result<KaleidoContrastAudit, ComposablePipelineError> {
    let canvas_hex = canvas_override.unwrap_or_else(|| edition.bg_hex());
    let ink_hex = ink_override.unwrap_or_else(|| edition.ink_hex());
    let accent_hex = accent_override.unwrap_or_else(|| edition.accent_hex());

    for token in [canvas_hex, ink_hex, accent_hex] {
        if parse_hex_rgb(token).is_none() {
            return Err(ComposablePipelineError::InvalidColorToken {
                token: token.to_string(),
            });
        }
    }

    let body_ink_contrast_ratio = contrast_ratio_hex(ink_hex, canvas_hex).ok_or_else(|| {
        ComposablePipelineError::InvalidColorToken {
            token: ink_hex.to_string(),
        }
    })?;
    if body_ink_contrast_ratio + 1e-6 < MIN_WCAG_AAA_CONTRAST {
        return Err(ComposablePipelineError::BodyInkContrastTooLow {
            measured: body_ink_contrast_ratio,
            min_required: MIN_WCAG_AAA_CONTRAST,
        });
    }

    let accent_contrast_ratio = contrast_ratio_hex(accent_hex, canvas_hex).ok_or_else(|| {
        ComposablePipelineError::InvalidColorToken {
            token: accent_hex.to_string(),
        }
    })?;
    if accent_contrast_ratio + 1e-6 < MIN_CHART_NON_TEXT_CONTRAST {
        return Err(ComposablePipelineError::AccentContrastTooLow {
            measured: accent_contrast_ratio,
            min_required: MIN_CHART_NON_TEXT_CONTRAST,
        });
    }

    let seed = OklchColor::from_hex(accent_hex).ok_or_else(|| {
        ComposablePipelineError::InvalidColorToken {
            token: accent_hex.to_string(),
        }
    })?;
    let (_, universal_aa_accent_hex, universal_aa_min_contrast) = solve_universal_aa_accent(seed);

    Ok(KaleidoContrastAudit {
        edition,
        canvas_hex: canvas_hex.to_string(),
        ink_hex: ink_hex.to_string(),
        accent_hex: accent_hex.to_string(),
        body_ink_contrast_ratio,
        accent_contrast_ratio,
        body_ink_passes_aaa: body_ink_contrast_ratio >= MIN_WCAG_AAA_CONTRAST,
        accent_passes_non_text_aa: accent_contrast_ratio >= MIN_CHART_NON_TEXT_CONTRAST,
        accent_passes_text_aa: accent_contrast_ratio >= MIN_CHART_AA_ACCENT_CONTRAST,
        universal_aa_accent_hex,
        universal_aa_min_contrast,
    })
}

/// Project a bundle's `accent_hex` (and any `ProgressBar.accent_hex`) onto a specific
/// [`LayoutAuditTheme`] via [`solve_universal_aa_accent`] / [`solve_oklch_for_contrast`] so raw
/// Kaleido Day/Night accents are never falsely evaluated on foreign canvases.
fn project_bundle_accent_for_audit_theme(
    bundle: &MicroAppBundle,
    theme: LayoutAuditTheme,
) -> MicroAppBundle {
    let raw_accent = bundle
        .accent_hex
        .as_deref()
        .unwrap_or(KALEIDO_DAY_ACCENT_HEX);
    let seed =
        OklchColor::from_hex(raw_accent).unwrap_or_else(|| OklchColor::new(0.55, 0.14, 25.0));

    let projected_accent = match theme {
        LayoutAuditTheme::HcA11y => {
            let p = theme.palette();
            let bgs = [p.canvas_hex, p.panel_hex, p.panel_alt_hex];
            solve_oklch_for_contrast(seed, &bgs, p.min_ui_accent_contrast + 0.15, true).1
        }
        LayoutAuditTheme::Dark | LayoutAuditTheme::Light | LayoutAuditTheme::NightRecovery => {
            let p = theme.palette();
            let bgs = [p.canvas_hex, p.panel_hex, p.panel_alt_hex];
            let (_, universal_hex, _) = solve_universal_aa_accent(seed);
            let universal_ok = bgs.iter().all(|bg| {
                contrast_ratio_hex(&universal_hex, bg)
                    .is_some_and(|r| r >= p.min_ui_accent_contrast)
            });
            if universal_ok {
                universal_hex
            } else {
                let prefer_lighter = !matches!(theme, LayoutAuditTheme::Light);
                solve_oklch_for_contrast(
                    seed,
                    &bgs,
                    p.min_ui_accent_contrast + 0.15,
                    prefer_lighter,
                )
                .1
            }
        }
    };

    let mut projected = bundle.clone();
    projected.accent_hex = Some(projected_accent.clone());
    rewrite_ui_progress_accents(&mut projected.ui_tree, &projected_accent);
    projected
}

fn rewrite_ui_progress_accents(node: &mut UiNode, accent_hex: &str) {
    match node {
        UiNode::ProgressBar {
            accent_hex: slot_hex,
            ..
        } => {
            if slot_hex.is_some() {
                *slot_hex = Some(accent_hex.to_string());
            }
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                rewrite_ui_progress_accents(child, accent_hex);
            }
        }
        UiNode::List { item_template, .. } => {
            rewrite_ui_progress_accents(item_template, accent_hex);
        }
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                rewrite_ui_progress_accents(&mut tab.content, accent_hex);
            }
        }
        _ => {}
    }
}

// ============================================================================
// Canonical 16 Composable Components (`4` per Domain)
// ============================================================================

/// Validate a component identifier against `^[a-z0-9_]{1,48}$`.
pub fn validate_component_id(component_id: &str) -> Result<(), ComposablePipelineError> {
    let valid = !component_id.is_empty()
        && component_id.len() <= MAX_COMPONENT_ID_LEN
        && component_id
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'));
    if !valid {
        return Err(ComposablePipelineError::InvalidComponentId {
            component_id: component_id.to_string(),
        });
    }
    Ok(())
}

/// Complete specification of a canonical composable mobile component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComposableComponentSpec {
    /// Canonical identifier matching `^[a-z0-9_]{1,48}$`.
    pub component_id: String,
    /// Domain family (`workflows`, `reminders`, `productivity`, `general_charts`).
    pub domain: ComposableDomain,
    /// Concise user-visible title.
    pub title: String,
    /// Concise functional summary.
    pub subtitle: String,
    /// 1:1 Android `testTag` & iOS `accessibilityIdentifier` (`comp_card_<component_id>`).
    pub test_tag: String,
    /// Formal Lean-aligned component atom encoding typed ports, taint, privacy, and undo flags.
    pub atom: ComponentAtom,
    /// Declarative native [`UiNode`] subtree contributed when composed into a [`MicroAppBundle`].
    pub ui_template: UiNode,
    /// Local-only [`SwlAction`] entries backing interactive widgets in `ui_template`.
    pub actions: Vec<SwlAction>,
    /// Local-only [`SwlTrigger`] entries bound to declared actions/buttons in `ui_template`.
    pub triggers: Vec<SwlTrigger>,
    /// Optional chart specification for [`ComposableDomain::GeneralCharts`] components.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart_spec: Option<ChartPrimitiveSpec>,
    /// Whether this component renders cleanly on [`ComponentFormFactor::Phone`] (`< 600 dp/pt`).
    pub supports_phone: bool,
    /// Whether this component renders cleanly on [`ComponentFormFactor::Tablet`] (`>= 600 dp/pt`).
    pub supports_tablet: bool,
    /// Column span (`1..=2`) inside the Tablet 2-column Folio spread.
    pub tablet_column_span: u8,
}

fn clean_atom(in_port: CompositionPortType, out_port: CompositionPortType) -> ComponentAtom {
    ComponentAtom {
        in_port,
        out_port,
        introduces_taint: false,
        egress_bytes: 0,
        biometric_bytes: 0,
        seed_bytes: 0,
        conserves_value: true,
        requires_human_gate_for_l3: true,
        preserves_undo: true,
    }
}

fn component_card_tag(component_id: &str) -> String {
    format!("comp_card_{component_id}")
}

/// Return the complete canonical catalog of `16` composable mobile components (`4` per domain).
pub fn canonical_composable_components() -> Vec<ComposableComponentSpec> {
    vec![
        // ====================================================================
        // Domain 1: Workflows (`4` components)
        // ====================================================================
        ComposableComponentSpec {
            component_id: "wf_trigger_gate".to_string(),
            domain: ComposableDomain::Workflows,
            title: "Trigger Gate".to_string(),
            subtitle: "Local schedule & cooldown trigger gate".to_string(),
            test_tag: component_card_tag("wf_trigger_gate"),
            atom: clean_atom(
                CompositionPortType::TriggerEvent,
                CompositionPortType::TriggerEvent,
            ),
            ui_template: UiNode::Card {
                id: "wf_trigger_gate_card".to_string(),
                title: "Workflow Trigger Gate".to_string(),
                subtitle: Some("Local schedule and sensor cooldown guard".to_string()),
                children: vec![
                    UiNode::Metric {
                        id: "wf_trigger_gate_metric".to_string(),
                        label: "Armed Triggers".to_string(),
                        value_key: "wf_trigger_count".to_string(),
                        unit: Some("rules".to_string()),
                        trend_key: None,
                    },
                    UiNode::Button {
                        id: "wf_trigger_gate_btn".to_string(),
                        label: "Arm Local Trigger".to_string(),
                        action_id: "act_wf_trigger_gate".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::SetStateValue {
                id: "act_wf_trigger_gate".to_string(),
                key: "wf_trigger_armed".to_string(),
                value_field: "armed".to_string(),
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "wf_trigger_gate_btn".to_string(),
                action_id: "act_wf_trigger_gate".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "wf_taint_airlock".to_string(),
            domain: ComposableDomain::Workflows,
            title: "Taint Airlock".to_string(),
            subtitle: "Untrusted payload sanitizer fence".to_string(),
            test_tag: component_card_tag("wf_taint_airlock"),
            atom: clean_atom(
                CompositionPortType::EvidenceBlob,
                CompositionPortType::MarkdownFact,
            ),
            ui_template: UiNode::Card {
                id: "wf_taint_airlock_card".to_string(),
                title: "Taint Quarantine Airlock".to_string(),
                subtitle: Some("Strips BiDi/control smuggling before local storage".to_string()),
                children: vec![
                    UiNode::Text {
                        id: "wf_taint_airlock_status".to_string(),
                        content:
                            "Quarantine fence armed: mutating tools disabled on untrusted input"
                                .to_string(),
                        style: Some("body".to_string()),
                    },
                    UiNode::Button {
                        id: "wf_taint_airlock_btn".to_string(),
                        label: "Sanitize Payload".to_string(),
                        action_id: "act_wf_taint_airlock".to_string(),
                        style: Some("secondary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::AppendRecord {
                id: "act_wf_taint_airlock".to_string(),
                collection: "airlock_facts".to_string(),
                fields: vec!["fact_md".to_string(), "source_hash".to_string()],
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "wf_taint_airlock_btn".to_string(),
                action_id: "act_wf_taint_airlock".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "wf_human_signoff".to_string(),
            domain: ComposableDomain::Workflows,
            title: "Human Sign-Off".to_string(),
            subtitle: "swpoh1 explicit L3 human confirmation step".to_string(),
            test_tag: component_card_tag("wf_human_signoff"),
            atom: clean_atom(
                CompositionPortType::MarkdownFact,
                CompositionPortType::SignedSwPoh1,
            ),
            ui_template: UiNode::Card {
                id: "wf_human_signoff_card".to_string(),
                title: "Explicit Human Sign-Off".to_string(),
                subtitle: Some("Requires swpoh1 live confirmation for L3 execution".to_string()),
                children: vec![
                    UiNode::Toggle {
                        id: "wf_human_signoff_toggle".to_string(),
                        field_key: "human_confirmed".to_string(),
                        label: "Confirm swpoh1 Attestation".to_string(),
                        default_value: false,
                    },
                    UiNode::Button {
                        id: "wf_human_signoff_btn".to_string(),
                        label: "Sign Attestation".to_string(),
                        action_id: "act_wf_human_signoff".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::SetStateValue {
                id: "act_wf_human_signoff".to_string(),
                key: "swpoh1_signed".to_string(),
                value_field: "human_confirmed".to_string(),
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "wf_human_signoff_btn".to_string(),
                action_id: "act_wf_human_signoff".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "wf_snapshot_commit".to_string(),
            domain: ComposableDomain::Workflows,
            title: "Snapshot Commit".to_string(),
            subtitle: "Atomic snapshots/v<N>.enc + 1-tap undo commit".to_string(),
            test_tag: component_card_tag("wf_snapshot_commit"),
            atom: clean_atom(
                CompositionPortType::SignedSwPoh1,
                CompositionPortType::TriggerEvent,
            ),
            ui_template: UiNode::Card {
                id: "wf_snapshot_commit_card".to_string(),
                title: "Atomic Snapshot Commit".to_string(),
                subtitle: Some("Seals encrypted vault snapshot with 1-tap undo".to_string()),
                children: vec![
                    UiNode::Text {
                        id: "wf_snapshot_commit_note".to_string(),
                        content: "Pre-mutation rollback snapshot ready in local vault".to_string(),
                        style: Some("caption".to_string()),
                    },
                    UiNode::Button {
                        id: "wf_snapshot_commit_btn".to_string(),
                        label: "Commit & Snapshot".to_string(),
                        action_id: "act_wf_snapshot_commit".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::ExportLocalFile {
                id: "act_wf_snapshot_commit".to_string(),
                collection: "workflow_snapshots".to_string(),
                format: ExportFormat::Json,
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "wf_snapshot_commit_btn".to_string(),
                action_id: "act_wf_snapshot_commit".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        // ====================================================================
        // Domain 2: Reminders (`4` components)
        // ====================================================================
        ComposableComponentSpec {
            component_id: "rem_cadence_alarm".to_string(),
            domain: ComposableDomain::Reminders,
            title: "Cadence Alarm".to_string(),
            subtitle: "Deterministic local cadence & geofence reminder".to_string(),
            test_tag: component_card_tag("rem_cadence_alarm"),
            atom: clean_atom(
                CompositionPortType::TriggerEvent,
                CompositionPortType::TriggerEvent,
            ),
            ui_template: UiNode::Card {
                id: "rem_cadence_alarm_card".to_string(),
                title: "Local Cadence Alarm".to_string(),
                subtitle: Some("Zero cloud push; fires strictly on-device".to_string()),
                children: vec![
                    UiNode::DatePicker {
                        id: "rem_cadence_alarm_picker".to_string(),
                        label: "Reminder Time".to_string(),
                        field: "scheduled_iso".to_string(),
                        include_time: true,
                    },
                    UiNode::Button {
                        id: "rem_cadence_alarm_btn".to_string(),
                        label: "Schedule Local Alarm".to_string(),
                        action_id: "act_rem_cadence_alarm".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::AppendRecord {
                id: "act_rem_cadence_alarm".to_string(),
                collection: "local_reminders".to_string(),
                fields: vec!["title".to_string(), "scheduled_iso".to_string()],
            }],
            triggers: vec![SwlTrigger::DailyReminder {
                hour: 9,
                minute: 0,
                label: "Daily local cadence check".to_string(),
                action_id: "act_rem_cadence_alarm".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "rem_grace_snooze".to_string(),
            domain: ComposableDomain::Reminders,
            title: "Grace Snooze".to_string(),
            subtitle: "Zero-shame grace-shield snooze & deferral".to_string(),
            test_tag: component_card_tag("rem_grace_snooze"),
            atom: clean_atom(
                CompositionPortType::TriggerEvent,
                CompositionPortType::MarkdownFact,
            ),
            ui_template: UiNode::Card {
                id: "rem_grace_snooze_card".to_string(),
                title: "Grace-Shield Snooze".to_string(),
                subtitle: Some("Protects streaks with reversible snooze windows".to_string()),
                children: vec![
                    UiNode::SegmentedControl {
                        id: "rem_grace_snooze_window".to_string(),
                        label: "Snooze Window".to_string(),
                        field: "snooze_minutes".to_string(),
                        options: vec!["15m".to_string(), "1h".to_string(), "Tomorrow".to_string()],
                        selected: Some("15m".to_string()),
                        action_id: Some("act_rem_grace_snooze".to_string()),
                    },
                    UiNode::Button {
                        id: "rem_grace_snooze_btn".to_string(),
                        label: "Apply Grace Snooze".to_string(),
                        action_id: "act_rem_grace_snooze".to_string(),
                        style: Some("secondary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::SetStateValue {
                id: "act_rem_grace_snooze".to_string(),
                key: "grace_snooze_window".to_string(),
                value_field: "snooze_minutes".to_string(),
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "rem_grace_snooze_btn".to_string(),
                action_id: "act_rem_grace_snooze".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "rem_single_pin".to_string(),
            domain: ComposableDomain::Reminders,
            title: "Single Pin".to_string(),
            subtitle: "Mononote active_notes <= 1 lock-screen pin".to_string(),
            test_tag: component_card_tag("rem_single_pin"),
            atom: clean_atom(
                CompositionPortType::MarkdownFact,
                CompositionPortType::MarkdownFact,
            ),
            ui_template: UiNode::Card {
                id: "rem_single_pin_card".to_string(),
                title: "Single-Focus Pin".to_string(),
                subtitle: Some("Enforces active_notes <= 1 with instant restore".to_string()),
                children: vec![
                    UiNode::TextInput {
                        id: "rem_single_pin_input".to_string(),
                        field_key: "pin_text".to_string(),
                        label: "Pinned Focus Note".to_string(),
                        placeholder: Some("One priority note (<= 280 chars)".to_string()),
                        multiline: false,
                    },
                    UiNode::Button {
                        id: "rem_single_pin_btn".to_string(),
                        label: "Pin Note".to_string(),
                        action_id: "act_rem_single_pin".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::SetStateValue {
                id: "act_rem_single_pin".to_string(),
                key: "active_single_pin".to_string(),
                value_field: "pin_text".to_string(),
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "rem_single_pin_btn".to_string(),
                action_id: "act_rem_single_pin".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "rem_biometric_nudge".to_string(),
            domain: ComposableDomain::Reminders,
            title: "Biometric Nudge".to_string(),
            subtitle: "Local biometric/wellness cadence check-in".to_string(),
            test_tag: component_card_tag("rem_biometric_nudge"),
            atom: clean_atom(
                CompositionPortType::SignedSwPoh1,
                CompositionPortType::BiomarkerSample,
            ),
            ui_template: UiNode::Card {
                id: "rem_biometric_nudge_card".to_string(),
                title: "Wellness Check-In Nudge".to_string(),
                subtitle: Some("On-device check-in with 0 B biometric egress".to_string()),
                children: vec![
                    UiNode::Slider {
                        id: "rem_biometric_nudge_slider".to_string(),
                        label: "Energy Readiness".to_string(),
                        field: "readiness_score".to_string(),
                        min: 1.0,
                        max: 10.0,
                        step: 1.0,
                        value: 7.0,
                        unit: Some("/10".to_string()),
                        action_id: Some("act_rem_biometric_nudge".to_string()),
                    },
                    UiNode::Button {
                        id: "rem_biometric_nudge_btn".to_string(),
                        label: "Log Check-In".to_string(),
                        action_id: "act_rem_biometric_nudge".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::AppendRecord {
                id: "act_rem_biometric_nudge".to_string(),
                collection: "wellness_checkins".to_string(),
                fields: vec!["readiness_score".to_string()],
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "rem_biometric_nudge_btn".to_string(),
                action_id: "act_rem_biometric_nudge".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        // ====================================================================
        // Domain 3: Productivity (`4` components)
        // ====================================================================
        ComposableComponentSpec {
            component_id: "prod_inbox_triage".to_string(),
            domain: ComposableDomain::Productivity,
            title: "Inbox Triage".to_string(),
            subtitle: "4-way swipe triage & draft queue with undo".to_string(),
            test_tag: component_card_tag("prod_inbox_triage"),
            atom: clean_atom(
                CompositionPortType::MarkdownFact,
                CompositionPortType::MarkdownFact,
            ),
            ui_template: UiNode::Card {
                id: "prod_inbox_triage_card".to_string(),
                title: "Zero-Load Inbox Triage".to_string(),
                subtitle: Some("4-way swipe triage & local queue with 1-tap undo".to_string()),
                children: vec![
                    UiNode::SearchBar {
                        id: "prod_inbox_triage_search".to_string(),
                        placeholder: "Filter local inbox items".to_string(),
                        target_collection: "inbox_items".to_string(),
                        filter_fields: vec!["title".to_string(), "bucket".to_string()],
                    },
                    UiNode::Button {
                        id: "prod_inbox_triage_btn".to_string(),
                        label: "Archive Triaged".to_string(),
                        action_id: "act_prod_inbox_triage".to_string(),
                        style: Some("secondary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::ToggleRecordField {
                id: "act_prod_inbox_triage".to_string(),
                collection: "inbox_items".to_string(),
                key_field: "item_id".to_string(),
                field: "archived".to_string(),
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "prod_inbox_triage_btn".to_string(),
                action_id: "act_prod_inbox_triage".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "prod_focus_timer".to_string(),
            domain: ComposableDomain::Productivity,
            title: "Focus Timer".to_string(),
            subtitle: "25m focus chronometer + <= 75 dBA acoustic cap".to_string(),
            test_tag: component_card_tag("prod_focus_timer"),
            atom: clean_atom(
                CompositionPortType::TriggerEvent,
                CompositionPortType::BiomarkerSample,
            ),
            ui_template: UiNode::Card {
                id: "prod_focus_timer_card".to_string(),
                title: "Focus Chronometer (<= 75 dBA)".to_string(),
                subtitle: Some("25-minute calm focus block with acoustic safety cap".to_string()),
                children: vec![
                    UiNode::Timer {
                        id: "prod_focus_timer_clock".to_string(),
                        label: "25m Focus Block".to_string(),
                        duration_seconds: 1_500,
                        on_complete_action_id: Some("act_prod_focus_timer".to_string()),
                    },
                    UiNode::Button {
                        id: "prod_focus_timer_btn".to_string(),
                        label: "Log Focus Session".to_string(),
                        action_id: "act_prod_focus_timer".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            },
            actions: vec![SwlAction::ComputeSummary {
                id: "act_prod_focus_timer".to_string(),
                source_collection: "focus_sessions".to_string(),
                target_metric: "focus_minutes_total".to_string(),
                operation: SummaryOp::Sum,
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "prod_focus_timer_btn".to_string(),
                action_id: "act_prod_focus_timer".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "prod_checklist_anvil".to_string(),
            domain: ComposableDomain::Productivity,
            title: "Checklist Anvil".to_string(),
            subtitle: "Toggleable checklist & FSRS spaced-review card".to_string(),
            test_tag: component_card_tag("prod_checklist_anvil"),
            atom: clean_atom(
                CompositionPortType::InventoryItem,
                CompositionPortType::MarkdownFact,
            ),
            ui_template: UiNode::Card {
                id: "prod_checklist_anvil_card".to_string(),
                title: "Checklist & Spaced Review".to_string(),
                subtitle: Some("1-tap toggle with local FSRS interval tracking".to_string()),
                children: vec![UiNode::Checklist {
                    id: "prod_checklist_anvil_list".to_string(),
                    title: "Action Queue".to_string(),
                    collection: "checklist_items".to_string(),
                    label_field: "label".to_string(),
                    checked_field: "done".to_string(),
                    toggle_action_id: "act_prod_checklist_toggle".to_string(),
                    add_action_id: Some("act_prod_checklist_add".to_string()),
                }],
            },
            actions: vec![
                SwlAction::ToggleRecordField {
                    id: "act_prod_checklist_toggle".to_string(),
                    collection: "checklist_items".to_string(),
                    key_field: "item_id".to_string(),
                    field: "done".to_string(),
                },
                SwlAction::AppendRecord {
                    id: "act_prod_checklist_add".to_string(),
                    collection: "checklist_items".to_string(),
                    fields: vec!["label".to_string(), "done".to_string()],
                },
            ],
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "add checklist item".to_string(),
                action_id: "act_prod_checklist_add".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "prod_budget_tally".to_string(),
            domain: ComposableDomain::Productivity,
            title: "Budget Tally".to_string(),
            subtitle: "Minor-unit value-conserving split tally".to_string(),
            test_tag: component_card_tag("prod_budget_tally"),
            atom: clean_atom(
                CompositionPortType::MoneyMinorUnit,
                CompositionPortType::MoneyMinorUnit,
            ),
            ui_template: UiNode::Card {
                id: "prod_budget_tally_card".to_string(),
                title: "Minor-Unit Budget Tally".to_string(),
                subtitle: Some("Exact integer cent conservation across splits".to_string()),
                children: vec![UiNode::Form {
                    id: "prod_budget_tally_form".to_string(),
                    title: Some("Log Minor-Unit Allocation".to_string()),
                    submit_action_id: "act_prod_budget_tally".to_string(),
                    children: vec![
                        UiNode::NumberInput {
                            id: "prod_budget_tally_cents".to_string(),
                            label: "Amount (cents)".to_string(),
                            field: "amount_cents".to_string(),
                            placeholder: Some("2500".to_string()),
                            min: Some(0.0),
                            max: Some(10_000_000.0),
                            step: Some(100.0),
                            unit: Some("cents".to_string()),
                        },
                        UiNode::Button {
                            id: "prod_budget_tally_btn".to_string(),
                            label: "Record Tally".to_string(),
                            action_id: "act_prod_budget_tally".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                }],
            },
            actions: vec![SwlAction::AppendRecord {
                id: "act_prod_budget_tally".to_string(),
                collection: "budget_entries".to_string(),
                fields: vec!["amount_cents".to_string()],
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "prod_budget_tally_btn".to_string(),
                action_id: "act_prod_budget_tally".to_string(),
            }],
            chart_spec: None,
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        // ====================================================================
        // Domain 4: General Charts (`4` components)
        // ====================================================================
        ComposableComponentSpec {
            component_id: "chart_workflow_spark".to_string(),
            domain: ComposableDomain::GeneralCharts,
            title: "Workflow Sparkline".to_string(),
            subtitle: "Event & run latency MetricSparkline".to_string(),
            test_tag: component_card_tag("chart_workflow_spark"),
            atom: clean_atom(
                CompositionPortType::TriggerEvent,
                CompositionPortType::MarkdownFact,
            ),
            ui_template: UiNode::Card {
                id: "chart_workflow_spark_card".to_string(),
                title: "Workflow Latency Sparkline".to_string(),
                subtitle: Some("Local trigger latency in ms (<= 6 ticks phone)".to_string()),
                children: vec![
                    UiNode::Metric {
                        id: "chart_workflow_spark_metric".to_string(),
                        label: "Median Latency".to_string(),
                        value_key: "wf_latency_ms".to_string(),
                        unit: Some("ms".to_string()),
                        trend_key: None,
                    },
                    UiNode::LineChart {
                        id: "chart_workflow_spark_line".to_string(),
                        title: "Workflow Latency (ms)".to_string(),
                        series_key: "wf_latency_series".to_string(),
                        x_field: "run_label".to_string(),
                        y_field: "latency_ms".to_string(),
                        max_points: Some(6),
                    },
                ],
            },
            actions: vec![SwlAction::ComputeSummary {
                id: "act_chart_workflow_spark".to_string(),
                source_collection: "wf_latency_series".to_string(),
                target_metric: "wf_latency_ms".to_string(),
                operation: SummaryOp::Average,
            }],
            triggers: vec![],
            chart_spec: Some(ChartPrimitiveSpec {
                kind: ChartPrimitiveKind::MetricSparkline,
                title: "Workflow Latency Sparkline".to_string(),
                unit_label: "ms".to_string(),
                min_bound: 0.0,
                max_bound: 250.0,
                points: vec![
                    ChartDataPoint {
                        label: "R1".to_string(),
                        value: 14.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "R2".to_string(),
                        value: 12.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "R3".to_string(),
                        value: 16.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "R4".to_string(),
                        value: 11.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "R5".to_string(),
                        value: 9.5,
                        secondary_value: None,
                    },
                ],
                edition: KaleidoEditionMode::ArchivalDay,
            }),
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
        ComposableComponentSpec {
            component_id: "chart_focus_line".to_string(),
            domain: ComposableDomain::GeneralCharts,
            title: "Focus Line Series".to_string(),
            subtitle: "Time-series focus & cadence LineSeries".to_string(),
            test_tag: component_card_tag("chart_focus_line"),
            atom: clean_atom(
                CompositionPortType::BiomarkerSample,
                CompositionPortType::MarkdownFact,
            ),
            ui_template: UiNode::Card {
                id: "chart_focus_line_card".to_string(),
                title: "Focus Cadence Line Chart".to_string(),
                subtitle: Some("High-contrast LineSeries bounded for mobile clarity".to_string()),
                children: vec![UiNode::LineChart {
                    id: "chart_focus_line_view".to_string(),
                    title: "Daily Focus Minutes".to_string(),
                    series_key: "focus_line_series".to_string(),
                    x_field: "day".to_string(),
                    y_field: "minutes".to_string(),
                    max_points: Some(6),
                }],
            },
            actions: vec![SwlAction::ComputeSummary {
                id: "act_chart_focus_line".to_string(),
                source_collection: "focus_line_series".to_string(),
                target_metric: "focus_avg_min".to_string(),
                operation: SummaryOp::Average,
            }],
            triggers: vec![],
            chart_spec: Some(ChartPrimitiveSpec {
                kind: ChartPrimitiveKind::LineSeries,
                title: "Daily Focus Minutes".to_string(),
                unit_label: "min".to_string(),
                min_bound: 0.0,
                max_bound: 180.0,
                points: vec![
                    ChartDataPoint {
                        label: "Mon".to_string(),
                        value: 50.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Tue".to_string(),
                        value: 75.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Wed".to_string(),
                        value: 60.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Thu".to_string(),
                        value: 90.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Fri".to_string(),
                        value: 100.0,
                        secondary_value: None,
                    },
                ],
                edition: KaleidoEditionMode::ArchivalDay,
            }),
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 2,
        },
        ComposableComponentSpec {
            component_id: "chart_habit_bars".to_string(),
            domain: ComposableDomain::GeneralCharts,
            title: "Habit Adherence Bars".to_string(),
            subtitle: "Multi-day adherence & throughput BarSeries".to_string(),
            test_tag: component_card_tag("chart_habit_bars"),
            atom: clean_atom(
                CompositionPortType::MarkdownFact,
                CompositionPortType::EvidenceBlob,
            ),
            ui_template: UiNode::Card {
                id: "chart_habit_bars_card".to_string(),
                title: "Habit Adherence Bar Series".to_string(),
                subtitle: Some("Accessible non-text contrast >= 3.0:1 bars".to_string()),
                children: vec![UiNode::BarChart {
                    id: "chart_habit_bars_view".to_string(),
                    title: "Weekly Habit Completion (%)".to_string(),
                    collection: "habit_bars".to_string(),
                    x_field: "day".to_string(),
                    y_field: "pct".to_string(),
                    max_bars: 6,
                }],
            },
            actions: vec![SwlAction::ComputeSummary {
                id: "act_chart_habit_bars".to_string(),
                source_collection: "habit_bars".to_string(),
                target_metric: "habit_streak".to_string(),
                operation: SummaryOp::Streak,
            }],
            triggers: vec![],
            chart_spec: Some(ChartPrimitiveSpec {
                kind: ChartPrimitiveKind::BarSeries,
                title: "Weekly Habit Completion".to_string(),
                unit_label: "%".to_string(),
                min_bound: 0.0,
                max_bound: 100.0,
                points: vec![
                    ChartDataPoint {
                        label: "Mon".to_string(),
                        value: 80.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Tue".to_string(),
                        value: 100.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Wed".to_string(),
                        value: 75.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Thu".to_string(),
                        value: 90.0,
                        secondary_value: None,
                    },
                    ChartDataPoint {
                        label: "Fri".to_string(),
                        value: 95.0,
                        secondary_value: None,
                    },
                ],
                edition: KaleidoEditionMode::ArchivalDay,
            }),
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 2,
        },
        ComposableComponentSpec {
            component_id: "chart_budget_progress".to_string(),
            domain: ComposableDomain::GeneralCharts,
            title: "Budget Allocation Progress".to_string(),
            subtitle: "Goal & allocation StackedProgress".to_string(),
            test_tag: component_card_tag("chart_budget_progress"),
            atom: clean_atom(
                CompositionPortType::MoneyMinorUnit,
                CompositionPortType::EvidenceBlob,
            ),
            ui_template: UiNode::Card {
                id: "chart_budget_progress_card".to_string(),
                title: "Budget Allocation Progress".to_string(),
                subtitle: Some("Stacked allocation bars in minor-unit precision".to_string()),
                children: vec![UiNode::ProgressBar {
                    id: "chart_budget_progress_bar".to_string(),
                    label: "Monthly Reserve Target".to_string(),
                    value_key: "budget_reserved_pct".to_string(),
                    goal: 100.0,
                    unit: Some("%".to_string()),
                    accent_hex: Some(KALEIDO_DAY_ACCENT_HEX.to_string()),
                }],
            },
            actions: vec![SwlAction::ComputeSummary {
                id: "act_chart_budget_progress".to_string(),
                source_collection: "budget_entries".to_string(),
                target_metric: "budget_reserved_pct".to_string(),
                operation: SummaryOp::PercentOfGoal { goal: 100_000.0 },
            }],
            triggers: vec![],
            chart_spec: Some(ChartPrimitiveSpec {
                kind: ChartPrimitiveKind::StackedProgress,
                title: "Budget Allocation Progress".to_string(),
                unit_label: "%".to_string(),
                min_bound: 0.0,
                max_bound: 100.0,
                points: vec![
                    ChartDataPoint {
                        label: "Core".to_string(),
                        value: 52.0,
                        secondary_value: Some(50.0),
                    },
                    ChartDataPoint {
                        label: "Savings".to_string(),
                        value: 28.0,
                        secondary_value: Some(30.0),
                    },
                    ChartDataPoint {
                        label: "Buffer".to_string(),
                        value: 20.0,
                        secondary_value: Some(20.0),
                    },
                ],
                edition: KaleidoEditionMode::ArchivalDay,
            }),
            supports_phone: true,
            supports_tablet: true,
            tablet_column_span: 1,
        },
    ]
}

/// Look up a canonical [`ComposableComponentSpec`] by its exact `component_id`.
pub fn get_composable_component(component_id: &str) -> Option<ComposableComponentSpec> {
    canonical_composable_components()
        .into_iter()
        .find(|spec| spec.component_id == component_id)
}

/// List canonical [`ComposableComponentSpec`] items belonging to `domain` (`4` items).
pub fn list_components_by_domain(domain: ComposableDomain) -> Vec<ComposableComponentSpec> {
    canonical_composable_components()
        .into_iter()
        .filter(|spec| spec.domain == domain)
        .collect()
}

// ============================================================================
// Pipeline Request, Projections, Platform Contracts & Composed Blueprint
// ============================================================================

/// Request payload driving [`compose_component_pipeline`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionPipelineRequest {
    /// Target Micro-App identifier (`^[a-z0-9_-]{1,48}$`).
    pub app_id: String,
    /// User-visible Micro-App title.
    pub title: String,
    /// Ordered sequence of `1..=8` canonical `component_id`s to chain together.
    pub component_ids: Vec<String>,
    /// Incoming data taint level at the start of the chain.
    pub incoming_taint: CompositionTaintLevel,
    /// Requested autonomy tier (`L0`–`L3`).
    pub autonomy_level: AutonomyLevel,
    /// Live explicit `swpoh1` human confirmation flag (required for `L3`).
    pub explicit_human_confirmed: bool,
    /// Target viewport form factor (`Phone` or `Tablet`).
    pub target_form_factor: ComponentFormFactor,
    /// Kaleido visual edition (`ArchivalDay` or `NocturneNight`).
    pub edition: KaleidoEditionMode,
}

/// Responsive layout projection metadata for either [`ComponentFormFactor::Phone`] or
/// [`ComponentFormFactor::Tablet`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormFactorProjection {
    /// Target form factor (`Phone` or `Tablet`).
    pub form_factor: ComponentFormFactor,
    /// Resolved column count (`1` for Phone, `2` for Tablet Folio spread).
    pub columns: u8,
    /// `true` when rendering the 2-column Folio spread (`Tablet`).
    pub folio_two_column_spread: bool,
    /// Minimum Android Material 3 interactive hit target (`>= 48 dp`).
    pub min_android_hit_target_dp: u16,
    /// Minimum iOS HIG interactive hit target (`>= 44 pt`).
    pub min_ios_hit_target_pt: u16,
    /// Sharp-edge Kaleido corner radius (`<= 2 px`).
    pub corner_radius_px: u8,
    /// Maximum X-axis ticks allowed for charts (`6` on Phone, `12` on Tablet).
    pub max_chart_x_ticks: usize,
    /// Optional iPadOS sheet presentation sizing (`Some("page")` on Tablet, `None` on Phone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipados_presentation_sizing: Option<String>,
    /// Ordered `(component_id, resolved_column_span)` pairs clamped to `1..=columns`.
    pub component_spans: Vec<(String, u8)>,
}

/// Declarative Android Jetpack Compose contract payload with 1:1 `testTag` parity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AndroidComposeComponentContract {
    /// Contract schema version (`sw-composable-component-pipeline-v1`).
    pub schema_version: String,
    /// Target Micro-App identifier.
    pub app_id: String,
    /// Active Kaleido edition (`archival_day` | `nocturne_night`).
    pub edition: KaleidoEditionMode,
    /// Target form factor (`phone` | `tablet`).
    pub form_factor: ComponentFormFactor,
    /// Material 3 corner radius in `dp` (`<= 2`).
    pub corner_radius_dp: u8,
    /// Minimum touch target dimension in `dp` (`>= 48`).
    pub min_hit_target_dp: u16,
    /// Canvas background hex token.
    pub canvas_hex: String,
    /// Body ink hex token.
    pub ink_hex: String,
    /// Accent hex token.
    pub accent_hex: String,
    /// Canonical Studio tab `testTag` identifiers (`5` tabs).
    pub tab_test_tags: Vec<String>,
    /// Ordered per-component Compose `testTag` identifiers (`comp_card_<component_id>`).
    pub component_test_tags: Vec<String>,
    /// Chart primitives included in this composed app.
    pub chart_primitives: Vec<ChartPrimitiveKind>,
    /// Layout mode (`"single_column_stack"` or `"two_column_folio_spread"`).
    pub layout_mode: String,
    /// Column count (`1` or `2`).
    pub columns: u8,
    /// Rollback snapshot ID (`undo_snapshot_id`).
    pub undo_snapshot_id: String,
    /// Cloud egress bytes (`0`).
    pub egress_bytes: u64,
}

/// Declarative iOS / iPadOS SwiftUI contract payload with 1:1 `accessibilityIdentifier` parity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IosSwiftUiComponentContract {
    /// Contract schema version (`sw-composable-component-pipeline-v1`).
    pub schema_version: String,
    /// Target Micro-App identifier.
    pub app_id: String,
    /// Active Kaleido edition (`archival_day` | `nocturne_night`).
    pub edition: KaleidoEditionMode,
    /// Target form factor (`phone` | `tablet`).
    pub form_factor: ComponentFormFactor,
    /// SwiftUI corner radius in `pt` (`<= 2`).
    pub corner_radius_pt: u8,
    /// Minimum touch target dimension in `pt` (`>= 44`).
    pub min_hit_target_pt: u16,
    /// Canvas background hex token.
    pub canvas_hex: String,
    /// Body ink hex token.
    pub ink_hex: String,
    /// Accent hex token.
    pub accent_hex: String,
    /// Canonical Studio tab `accessibilityIdentifier` list (`5` tabs).
    pub tab_accessibility_ids: Vec<String>,
    /// Ordered per-component SwiftUI `accessibilityIdentifier` list (`comp_card_<component_id>`).
    pub component_accessibility_ids: Vec<String>,
    /// Chart primitives included in this composed app.
    pub chart_primitives: Vec<ChartPrimitiveKind>,
    /// Layout mode (`"single_column_stack"` or `"two_column_folio_spread"`).
    pub layout_mode: String,
    /// Column count (`1` or `2`).
    pub columns: u8,
    /// iPadOS 18+ presentation sizing (`Some("page")` for Tablet, `None` for Phone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipados_presentation_sizing: Option<String>,
    /// Rollback snapshot ID (`undo_snapshot_id`).
    pub undo_snapshot_id: String,
    /// Cloud egress bytes (`0`).
    pub egress_bytes: u64,
}

/// Fully validated composed Micro-App blueprint, audits, projections, and platform contracts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComposedAppBlueprint {
    /// Stage 1 validated declarative [`MicroAppBundle`] (`0 B` egress, local-only).
    pub bundle: MicroAppBundle,
    /// Ordered canonical component IDs included in the chain.
    pub component_ids: Vec<String>,
    /// Deduplicated ordered domains covered by this composed chain.
    pub domains: Vec<ComposableDomain>,
    /// Aggregate Lean-aligned [`ComponentAtom`] produced by [`try_compose_chain`].
    pub composed_atom: ComponentAtom,
    /// Autonomy gate evaluation outcome from [`evaluate_composition_autonomy`].
    pub exec_decision: CompositionExecDecision,
    /// Kaleido body-ink vs UI-accent contrast verification report.
    pub kaleido_contrast_audit: KaleidoContrastAudit,
    /// Per-theme [`LayoutAuditReport`] across all 4 [`LayoutAuditTheme::ALL`] themes.
    pub layout_audits: Vec<LayoutAuditReport>,
    /// Per-theme [`ThemeValidationResult`] summaries across all 4 [`LayoutAuditTheme::ALL`] themes.
    pub theme_validations: Vec<ThemeValidationResult>,
    /// Chart primitive validation summaries for any `GeneralCharts` components in the chain.
    pub chart_validations: Vec<ChartValidationSummary>,
    /// Responsive Phone layout projection (`1`-col stack).
    pub phone_projection: FormFactorProjection,
    /// Responsive Tablet layout projection (`2`-col Folio spread).
    pub tablet_projection: FormFactorProjection,
    /// Declarative Android Jetpack Compose contract payload.
    pub android_compose_contract: AndroidComposeComponentContract,
    /// Declarative iOS / iPadOS SwiftUI contract payload.
    pub ios_swiftui_contract: IosSwiftUiComponentContract,
    /// Shared 1:1 `testTag` / `accessibilityIdentifier` parity list across platforms.
    pub shared_test_tags: Vec<String>,
    /// Deterministic pre-mutation rollback snapshot identifier (`snapshots/v<N>.enc`).
    pub undo_snapshot_id: String,
    /// Always `0` — zero cloud egress emitted or permitted.
    pub egress_bytes: u64,
}

// ============================================================================
// Composition Pipeline Engine
// ============================================================================

/// Compose `1..=8` canonical components into a fully verified [`ComposedAppBlueprint`].
///
/// Enforces all R1.1 fail-closed gates:
/// - Non-empty, non-duplicate, syntactically valid (`^[a-z0-9_]{1,48}$`) `component_ids` up to `8`
/// - Strict port-type alignment and `0 B` privacy safety via [`try_compose_chain`]
/// - Taint and live human confirmation gates via [`evaluate_composition_autonomy`]
/// - Finite numeric bounds and viewport tick caps on all [`ChartPrimitiveSpec`] items
/// - Kaleido sharp-edge corner radius (`<= 2 px`), body ink AAA (`>= 7.0:1`), and accent (`>= 3.0:1`)
/// - Stage 1 [`validate_micro_app_bundle`] and Stage 2 [`audit_micro_app_layout_guidelines`]
///   across all [`LayoutAuditTheme::ALL`] themes via hue-preserving OKLCH projection.
pub fn compose_component_pipeline(
    request: &CompositionPipelineRequest,
) -> Result<ComposedAppBlueprint, ComposablePipelineError> {
    if request.component_ids.is_empty() {
        return Err(ComposablePipelineError::EmptyComponentChain);
    }
    if request.component_ids.len() > MAX_COMPOSED_CHAIN_LENGTH {
        return Err(ComposablePipelineError::ChainLengthExceeded {
            len: request.component_ids.len(),
            max: MAX_COMPOSED_CHAIN_LENGTH,
        });
    }

    let mut seen = HashSet::with_capacity(request.component_ids.len());
    let mut resolved = Vec::with_capacity(request.component_ids.len());
    for cid in &request.component_ids {
        validate_component_id(cid)?;
        if !seen.insert(cid.as_str()) {
            return Err(ComposablePipelineError::DuplicateComponentId {
                component_id: cid.clone(),
            });
        }
        let spec = get_composable_component(cid).ok_or_else(|| {
            ComposablePipelineError::UnknownComponentId {
                component_id: cid.clone(),
            }
        })?;
        resolved.push(spec);
    }

    compose_resolved_specs(request, &resolved, request.edition.corner_radius_px())
}

/// Execute the full fail-closed composition pipeline against an explicit slice of
/// [`ComposableComponentSpec`] definitions and a target `corner_radius_px`.
///
/// Shared implementation used by both [`compose_component_pipeline`] and callers/tests verifying
/// custom or adversarial component definitions without bypassing any safety gate.
pub fn compose_resolved_specs(
    request: &CompositionPipelineRequest,
    specs: &[ComposableComponentSpec],
    corner_radius_px: u8,
) -> Result<ComposedAppBlueprint, ComposablePipelineError> {
    if specs.is_empty() {
        return Err(ComposablePipelineError::EmptyComponentChain);
    }
    if specs.len() > MAX_COMPOSED_CHAIN_LENGTH {
        return Err(ComposablePipelineError::ChainLengthExceeded {
            len: specs.len(),
            max: MAX_COMPOSED_CHAIN_LENGTH,
        });
    }
    if corner_radius_px > MAX_KALEIDO_CORNER_RADIUS_PX {
        return Err(ComposablePipelineError::CornerRadiusExceeded {
            radius_px: corner_radius_px,
            max_px: MAX_KALEIDO_CORNER_RADIUS_PX,
        });
    }

    // 1. Validate component invariants, duplicates, form-factor support, privacy, undo, and charts.
    let mut seen_ids = HashSet::with_capacity(specs.len());
    let mut atoms = Vec::with_capacity(specs.len());
    let mut chart_validations = Vec::new();
    let mut chart_primitives = Vec::new();
    let mut domains = Vec::new();
    let mut seen_domains = HashSet::new();

    for spec in specs {
        validate_component_id(&spec.component_id)?;
        if !seen_ids.insert(spec.component_id.as_str()) {
            return Err(ComposablePipelineError::DuplicateComponentId {
                component_id: spec.component_id.clone(),
            });
        }
        let form_supported = match request.target_form_factor {
            ComponentFormFactor::Phone => spec.supports_phone,
            ComponentFormFactor::Tablet => spec.supports_tablet,
        };
        if !form_supported {
            return Err(ComposablePipelineError::UnsupportedFormFactor {
                component_id: spec.component_id.clone(),
                form_factor: request.target_form_factor,
            });
        }
        if !(1..=2).contains(&spec.tablet_column_span) {
            return Err(ComposablePipelineError::InvalidTabletColumnSpan {
                component_id: spec.component_id.clone(),
                span: spec.tablet_column_span,
            });
        }
        if !is_privacy_safe(&spec.atom) {
            return Err(ComposablePipelineError::PrivacySafetyViolation {
                component_id: spec.component_id.clone(),
                egress_bytes: spec.atom.egress_bytes,
                biometric_bytes: spec.atom.biometric_bytes,
                seed_bytes: spec.atom.seed_bytes,
            });
        }
        if !spec.atom.preserves_undo {
            return Err(ComposablePipelineError::UndoNotPreserved {
                component_id: spec.component_id.clone(),
            });
        }
        if let Some(chart) = &spec.chart_spec {
            let mut chart_for_edition = chart.clone();
            chart_for_edition.edition = request.edition;
            let summary = validate_chart_primitive(
                &spec.component_id,
                &chart_for_edition,
                request.target_form_factor,
            )?;
            chart_primitives.push(chart_for_edition.kind);
            chart_validations.push(summary);
        }
        if seen_domains.insert(spec.domain) {
            domains.push(spec.domain);
        }
        atoms.push(spec.atom);
    }

    // 2. Check adjacent port alignment explicitly for crisp diagnostics, then verify via try_compose_chain.
    for pair in specs.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if a.atom.out_port != b.atom.in_port {
            return Err(ComposablePipelineError::PortTypeMismatch {
                from_component: a.component_id.clone(),
                from_port: a.atom.out_port,
                to_component: b.component_id.clone(),
                to_port: b.atom.in_port,
            });
        }
    }
    let composed_atom = try_compose_chain(&atoms).ok_or_else(|| {
        ComposablePipelineError::PrivacySafetyViolation {
            component_id: specs[0].component_id.clone(),
            egress_bytes: specs.iter().map(|s| s.atom.egress_bytes).sum(),
            biometric_bytes: specs.iter().map(|s| s.atom.biometric_bytes).sum(),
            seed_bytes: specs.iter().map(|s| s.atom.seed_bytes).sum(),
        }
    })?;

    // 3. Evaluate Lean-aligned taint & autonomy lattice gate fail-closed.
    let exec_decision = evaluate_composition_autonomy(
        &composed_atom,
        request.incoming_taint,
        request.autonomy_level,
        request.explicit_human_confirmed,
    );
    match exec_decision {
        CompositionExecDecision::BlockedTaintedAutonomousL1 => {
            return Err(ComposablePipelineError::BlockedTaintedAutonomousL1);
        }
        CompositionExecDecision::BlockedTaintedL3 => {
            return Err(ComposablePipelineError::BlockedTaintedL3);
        }
        CompositionExecDecision::BlockedAutonomousL3RequiresHuman => {
            return Err(ComposablePipelineError::BlockedAutonomousL3RequiresHuman);
        }
        CompositionExecDecision::ExecutedObserveL0
        | CompositionExecDecision::ExecutedAutonomousL1
        | CompositionExecDecision::SurfacedReviewCardL2
        | CompositionExecDecision::ExecutedHumanConfirmedL3 => {}
    }

    // 4. Audit Kaleido body-ink AAA vs UI-accent contrast.
    let kaleido_contrast_audit = audit_kaleido_contrast(request.edition, None, None, None)?;

    // 5. Build Stage 1 MicroAppBundle and validate under PrivacyMode::SovereignDeviceOnly.
    let bundle = build_composed_micro_app_bundle(request, specs, &kaleido_contrast_audit);
    validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)?;

    // 6. Audit all 4 LayoutAuditTheme variants using hue-preserving OKLCH projection.
    let mut layout_audits = Vec::with_capacity(LayoutAuditTheme::ALL.len());
    let mut theme_validations = Vec::with_capacity(LayoutAuditTheme::ALL.len());
    for theme in LayoutAuditTheme::ALL {
        let projected = project_bundle_accent_for_audit_theme(&bundle, theme);
        let report = audit_micro_app_layout_guidelines(&projected, theme);
        if !report.passed {
            let detail = report
                .violations
                .iter()
                .map(|v| v.message.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(ComposablePipelineError::LayoutAuditFailed { theme, detail });
        }
        theme_validations.push(ThemeValidationResult {
            theme,
            passed: report.passed,
            min_contrast_ratio: report.min_contrast_ratio,
            report: report.clone(),
        });
        layout_audits.push(report);
    }

    // 7. Build Phone and Tablet projections + Android/iOS 1:1 parity contracts.
    let phone_projection =
        build_form_factor_projection(ComponentFormFactor::Phone, specs, corner_radius_px);
    let tablet_projection =
        build_form_factor_projection(ComponentFormFactor::Tablet, specs, corner_radius_px);

    let component_ids: Vec<String> = specs.iter().map(|s| s.component_id.clone()).collect();
    let shared_test_tags: Vec<String> = specs.iter().map(|s| s.test_tag.clone()).collect();
    let undo_snapshot_id = derive_undo_snapshot_id(&request.app_id, &component_ids);

    let active_projection = match request.target_form_factor {
        ComponentFormFactor::Phone => &phone_projection,
        ComponentFormFactor::Tablet => &tablet_projection,
    };

    let tab_tags: Vec<String> = CANONICAL_STUDIO_TABS
        .iter()
        .map(|s| (*s).to_string())
        .collect();

    let android_compose_contract = AndroidComposeComponentContract {
        schema_version: COMPOSABLE_PIPELINE_SCHEMA_VERSION.to_string(),
        app_id: request.app_id.clone(),
        edition: request.edition,
        form_factor: request.target_form_factor,
        corner_radius_dp: corner_radius_px,
        min_hit_target_dp: active_projection.min_android_hit_target_dp,
        canvas_hex: kaleido_contrast_audit.canvas_hex.clone(),
        ink_hex: kaleido_contrast_audit.ink_hex.clone(),
        accent_hex: kaleido_contrast_audit.accent_hex.clone(),
        tab_test_tags: tab_tags.clone(),
        component_test_tags: shared_test_tags.clone(),
        chart_primitives: chart_primitives.clone(),
        layout_mode: request.target_form_factor.layout_mode().to_string(),
        columns: active_projection.columns,
        undo_snapshot_id: undo_snapshot_id.clone(),
        egress_bytes: 0,
    };

    let ios_swiftui_contract = IosSwiftUiComponentContract {
        schema_version: COMPOSABLE_PIPELINE_SCHEMA_VERSION.to_string(),
        app_id: request.app_id.clone(),
        edition: request.edition,
        form_factor: request.target_form_factor,
        corner_radius_pt: corner_radius_px,
        min_hit_target_pt: active_projection.min_ios_hit_target_pt,
        canvas_hex: kaleido_contrast_audit.canvas_hex.clone(),
        ink_hex: kaleido_contrast_audit.ink_hex.clone(),
        accent_hex: kaleido_contrast_audit.accent_hex.clone(),
        tab_accessibility_ids: tab_tags,
        component_accessibility_ids: shared_test_tags.clone(),
        chart_primitives,
        layout_mode: request.target_form_factor.layout_mode().to_string(),
        columns: active_projection.columns,
        ipados_presentation_sizing: active_projection.ipados_presentation_sizing.clone(),
        undo_snapshot_id: undo_snapshot_id.clone(),
        egress_bytes: 0,
    };

    Ok(ComposedAppBlueprint {
        bundle,
        component_ids,
        domains,
        composed_atom,
        exec_decision,
        kaleido_contrast_audit,
        layout_audits,
        theme_validations,
        chart_validations,
        phone_projection,
        tablet_projection,
        android_compose_contract,
        ios_swiftui_contract,
        shared_test_tags,
        undo_snapshot_id,
        egress_bytes: 0,
    })
}

fn build_form_factor_projection(
    form_factor: ComponentFormFactor,
    specs: &[ComposableComponentSpec],
    corner_radius_px: u8,
) -> FormFactorProjection {
    let columns = form_factor.default_columns();
    let component_spans = specs
        .iter()
        .map(|s| {
            (
                s.component_id.clone(),
                s.tablet_column_span.min(columns).max(1),
            )
        })
        .collect();

    FormFactorProjection {
        form_factor,
        columns,
        folio_two_column_spread: form_factor == ComponentFormFactor::Tablet,
        min_android_hit_target_dp: MIN_HIT_TARGET_DP
            .max(ViewportPlatform::Android.min_touch_target() as u16),
        min_ios_hit_target_pt: MIN_HIT_TARGET_PT
            .max(ViewportPlatform::Ios.min_touch_target() as u16),
        corner_radius_px,
        max_chart_x_ticks: form_factor.max_chart_x_ticks(),
        ipados_presentation_sizing: match form_factor {
            ComponentFormFactor::Phone => None,
            ComponentFormFactor::Tablet => Some("page".to_string()),
        },
        component_spans,
    }
}

fn derive_undo_snapshot_id(app_id: &str, component_ids: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"selfware:composable:undo:v1:");
    hasher.update(app_id.as_bytes());
    for cid in component_ids {
        hasher.update(b"|");
        hasher.update(cid.as_bytes());
    }
    let digest = hex::encode(hasher.finalize());
    format!("snapshots/v1_{}.enc", &digest[..12])
}

fn build_composed_micro_app_bundle(
    request: &CompositionPipelineRequest,
    specs: &[ComposableComponentSpec],
    contrast: &KaleidoContrastAudit,
) -> MicroAppBundle {
    let mut actions = Vec::new();
    let mut triggers = Vec::new();
    let mut children = Vec::with_capacity(specs.len());
    let mut spans = Vec::with_capacity(specs.len());

    for spec in specs {
        let mut node = spec.ui_template.clone();
        rewrite_ui_progress_accents(&mut node, &contrast.accent_hex);
        children.push(node);
        actions.extend(spec.actions.clone());
        triggers.extend(spec.triggers.clone());
        let tablet_span = spec.tablet_column_span.clamp(1, 2);
        spans.push(ResponsiveSpan {
            compact: 1,
            flagship: tablet_span,
            foldable: tablet_span,
            tablet: tablet_span,
        });
    }

    let (ui_tree, layout_template) = match request.target_form_factor {
        ComponentFormFactor::Phone => (
            UiNode::VStack {
                id: "comp_root_phone_stack".to_string(),
                spacing: Some(12),
                children,
            },
            AppLayoutTemplate::TrackerLog,
        ),
        ComponentFormFactor::Tablet => (
            UiNode::Grid {
                id: "comp_root_tablet_folio".to_string(),
                columns: Some(ResponsiveColumns {
                    compact: 1,
                    flagship: 2,
                    foldable: 2,
                    tablet: 2,
                }),
                min_item_width: Some(140.0),
                spacing: Some(12.0),
                spans: Some(spans),
                children,
            },
            AppLayoutTemplate::DashboardGrid,
        ),
    };

    let domain_list = specs
        .iter()
        .map(|s| s.component_id.as_str())
        .collect::<Vec<_>>()
        .join(" -> ");

    MicroAppBundle {
        id: request.app_id.clone(),
        title: request.title.clone(),
        version: 1,
        description: format!(
            "Sovereign composed pipeline ({domain_list}) with 0 B cloud egress and 1-tap undo"
        ),
        accent_hex: Some(contrast.accent_hex.clone()),
        layout_template: Some(layout_template),
        ambient_curve: AmbientCurveBackdrop::from_series(
            &[12.0, 15.0, 14.0, 18.0, 21.0],
            Some("composable_pipeline".to_string()),
            Some("7d".to_string()),
        ),
        swl_workflow: SwlMobileWorkflow {
            name: format!("{}_workflow", request.app_id.replace('-', "_")),
            triggers,
            actions,
            guardrails: vec![
                GuardrailRule {
                    id: "guard_forbid_network_egress".to_string(),
                    description: "Strict 0 B cloud/WAN network egress enforcement".to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "guard_local_storage_only".to_string(),
                    description: "All composed app state stays inside encrypted local vault"
                        .to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
            ],
        },
        ui_tree,
        created_by_model: COMPOSABLE_MODEL_ID.to_string(),
        kv_precision: COMPOSABLE_KV_PRECISION.to_string(),
    }
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request(
        component_ids: Vec<&str>,
        form_factor: ComponentFormFactor,
        edition: KaleidoEditionMode,
    ) -> CompositionPipelineRequest {
        CompositionPipelineRequest {
            app_id: "comp-studio-demo".to_string(),
            title: "Composable Studio Demo".to_string(),
            component_ids: component_ids.into_iter().map(str::to_string).collect(),
            incoming_taint: CompositionTaintLevel::Clean,
            autonomy_level: AutonomyLevel::L3IrreversibleOrValue,
            explicit_human_confirmed: true,
            target_form_factor: form_factor,
            edition,
        }
    }

    #[test]
    fn catalog_contains_16_components_across_4_domains() {
        let all = canonical_composable_components();
        assert_eq!(all.len(), CANONICAL_COMPOSABLE_COMPONENT_COUNT);

        let mut seen = HashSet::new();
        for domain in ComposableDomain::ALL {
            let per_domain = list_components_by_domain(domain);
            assert_eq!(per_domain.len(), CANONICAL_COMPONENTS_PER_DOMAIN);
            for spec in per_domain {
                validate_component_id(&spec.component_id).expect("valid component_id");
                assert!(seen.insert(spec.component_id.clone()));
                assert!(is_privacy_safe(&spec.atom));
                assert!(spec.atom.preserves_undo);
                assert!(spec.supports_phone);
                assert!(spec.supports_tablet);
                assert!((1..=2).contains(&spec.tablet_column_span));
                assert_eq!(spec.test_tag, format!("comp_card_{}", spec.component_id));
            }
        }
        assert_eq!(seen.len(), 16);
    }

    #[test]
    fn every_single_canonical_component_composes_for_phone_and_tablet_in_day_and_night() {
        for spec in canonical_composable_components() {
            for form_factor in ComponentFormFactor::ALL {
                for edition in KaleidoEditionMode::ALL {
                    let req = CompositionPipelineRequest {
                        app_id: format!("app-{}", spec.component_id.replace('_', "-")),
                        title: spec.title.clone(),
                        component_ids: vec![spec.component_id.clone()],
                        incoming_taint: CompositionTaintLevel::Clean,
                        autonomy_level: AutonomyLevel::L1SafeTransform,
                        explicit_human_confirmed: false,
                        target_form_factor: form_factor,
                        edition,
                    };
                    let bp = compose_component_pipeline(&req)
                        .unwrap_or_else(|e| panic!("{} failed: {e}", spec.component_id));
                    assert_eq!(bp.egress_bytes, 0);
                    assert!(bp.composed_atom.preserves_undo);
                    assert!(bp.kaleido_contrast_audit.body_ink_passes_aaa);
                    assert!(bp.kaleido_contrast_audit.accent_passes_non_text_aa);
                    assert_eq!(bp.layout_audits.len(), LayoutAuditTheme::ALL.len());
                    assert!(bp.layout_audits.iter().all(|a| a.passed));
                    assert_eq!(
                        bp.android_compose_contract.component_test_tags,
                        bp.ios_swiftui_contract.component_accessibility_ids
                    );
                }
            }
        }
    }

    #[test]
    fn cross_domain_and_budget_chains_compose_cleanly() {
        let cross_domain_req = sample_request(
            vec![
                "wf_trigger_gate",
                "rem_grace_snooze",
                "prod_inbox_triage",
                "chart_habit_bars",
            ],
            ComponentFormFactor::Tablet,
            KaleidoEditionMode::NocturneNight,
        );
        let bp = compose_component_pipeline(&cross_domain_req).expect("cross-domain chain passes");
        assert_eq!(bp.composed_atom.in_port, CompositionPortType::TriggerEvent);
        assert_eq!(bp.composed_atom.out_port, CompositionPortType::EvidenceBlob);
        assert_eq!(bp.domains, ComposableDomain::ALL.to_vec());
        assert_eq!(
            bp.exec_decision,
            CompositionExecDecision::ExecutedHumanConfirmedL3
        );
        assert!(bp.tablet_projection.folio_two_column_spread);
        assert_eq!(bp.tablet_projection.columns, 2);
        assert_eq!(
            bp.ios_swiftui_contract
                .ipados_presentation_sizing
                .as_deref(),
            Some("page")
        );
        assert_eq!(bp.phone_projection.columns, 1);
        assert_eq!(bp.phone_projection.ipados_presentation_sizing, None);
        assert!(bp.phone_projection.min_android_hit_target_dp >= 48);
        assert!(bp.phone_projection.min_ios_hit_target_pt >= 44);
        assert!(bp.tablet_projection.corner_radius_px <= 2);

        let budget_req = sample_request(
            vec!["prod_budget_tally", "chart_budget_progress"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        let budget_bp = compose_component_pipeline(&budget_req).expect("budget chain passes");
        assert_eq!(
            budget_bp.composed_atom.in_port,
            CompositionPortType::MoneyMinorUnit
        );
        assert_eq!(
            budget_bp.composed_atom.out_port,
            CompositionPortType::EvidenceBlob
        );
        assert!(budget_bp.composed_atom.conserves_value);
        assert_eq!(budget_bp.chart_validations.len(), 1);
        assert_eq!(
            budget_bp.chart_validations[0].kind,
            ChartPrimitiveKind::StackedProgress
        );
    }

    #[test]
    fn intra_domain_4_step_workflow_cycle_composes_cleanly() {
        let req = sample_request(
            vec![
                "wf_taint_airlock",
                "wf_human_signoff",
                "wf_snapshot_commit",
                "wf_trigger_gate",
            ],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        let bp = compose_component_pipeline(&req).expect("4-step workflow chain passes");
        assert_eq!(bp.composed_atom.in_port, CompositionPortType::EvidenceBlob);
        assert_eq!(bp.composed_atom.out_port, CompositionPortType::TriggerEvent);
        assert_eq!(bp.domains, vec![ComposableDomain::Workflows]);
        assert!(bp.undo_snapshot_id.starts_with("snapshots/v1_"));
    }

    #[test]
    fn kaleido_contrast_separation_matches_day_and_night_thresholds() {
        let day = audit_kaleido_contrast(KaleidoEditionMode::ArchivalDay, None, None, None)
            .expect("ArchivalDay passes");
        assert!(day.body_ink_contrast_ratio >= 15.0);
        assert!(day.body_ink_passes_aaa);
        assert!(day.accent_contrast_ratio >= 6.0);
        assert!(day.accent_passes_non_text_aa);
        assert!(day.accent_passes_text_aa);
        assert!(day.universal_aa_min_contrast >= 3.0);

        let night = audit_kaleido_contrast(KaleidoEditionMode::NocturneNight, None, None, None)
            .expect("NocturneNight passes");
        assert!(night.body_ink_contrast_ratio >= 15.0);
        assert!(night.body_ink_passes_aaa);
        assert!(night.accent_contrast_ratio >= 8.0);
        assert!(night.accent_passes_non_text_aa);
        assert!(night.accent_passes_text_aa);
        assert!(night.universal_aa_min_contrast >= 3.0);
    }

    #[test]
    fn fail_closed_gates_reject_invalid_chains_ports_taint_and_l3_human() {
        // 1. Empty chain
        let empty = sample_request(
            vec![],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        assert!(matches!(
            compose_component_pipeline(&empty),
            Err(ComposablePipelineError::EmptyComponentChain)
        ));

        // 2. Duplicate component
        let dup = sample_request(
            vec!["wf_trigger_gate", "wf_trigger_gate"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        assert!(matches!(
            compose_component_pipeline(&dup),
            Err(ComposablePipelineError::DuplicateComponentId { .. })
        ));

        // 3. Unknown component
        let unknown = sample_request(
            vec!["nonexistent_comp"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        assert!(matches!(
            compose_component_pipeline(&unknown),
            Err(ComposablePipelineError::UnknownComponentId { .. })
        ));

        // 4. Chain length > 8
        let long = sample_request(
            vec![
                "wf_trigger_gate",
                "rem_cadence_alarm",
                "rem_grace_snooze",
                "rem_single_pin",
                "prod_inbox_triage",
                "wf_human_signoff",
                "wf_snapshot_commit",
                "prod_focus_timer",
                "chart_focus_line",
            ],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        assert!(matches!(
            compose_component_pipeline(&long),
            Err(ComposablePipelineError::ChainLengthExceeded { len: 9, max: 8 })
        ));

        // 5. Port mismatch: chart_budget_progress (out=EvidenceBlob) -> wf_trigger_gate (in=TriggerEvent)
        let mismatch = sample_request(
            vec!["chart_budget_progress", "wf_trigger_gate"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        assert!(matches!(
            compose_component_pipeline(&mismatch),
            Err(ComposablePipelineError::PortTypeMismatch {
                from_port: CompositionPortType::EvidenceBlob,
                to_port: CompositionPortType::TriggerEvent,
                ..
            })
        ));

        // 6. Tainted L1 blocked
        let mut tainted_l1 = sample_request(
            vec!["wf_trigger_gate"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        tainted_l1.incoming_taint = CompositionTaintLevel::Tainted;
        tainted_l1.autonomy_level = AutonomyLevel::L1SafeTransform;
        assert!(matches!(
            compose_component_pipeline(&tainted_l1),
            Err(ComposablePipelineError::BlockedTaintedAutonomousL1)
        ));

        // 7. Tainted L3 blocked even when explicit_human_confirmed is true
        let mut tainted_l3 = sample_request(
            vec!["wf_trigger_gate"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        tainted_l3.incoming_taint = CompositionTaintLevel::Tainted;
        tainted_l3.autonomy_level = AutonomyLevel::L3IrreversibleOrValue;
        tainted_l3.explicit_human_confirmed = true;
        assert!(matches!(
            compose_component_pipeline(&tainted_l3),
            Err(ComposablePipelineError::BlockedTaintedL3)
        ));

        // 8. Clean L3 without human confirmation blocked
        let mut unconfirmed_l3 = sample_request(
            vec!["wf_trigger_gate"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        unconfirmed_l3.autonomy_level = AutonomyLevel::L3IrreversibleOrValue;
        unconfirmed_l3.explicit_human_confirmed = false;
        assert!(matches!(
            compose_component_pipeline(&unconfirmed_l3),
            Err(ComposablePipelineError::BlockedAutonomousL3RequiresHuman)
        ));
    }

    #[test]
    fn fail_closed_gates_reject_nan_inf_chart_tick_overflow_radius_and_low_contrast() {
        // 1. NaN and Inf chart values
        let mut nan_chart = get_composable_component("chart_focus_line")
            .expect("chart_focus_line")
            .chart_spec
            .expect("chart_spec");
        nan_chart.points[0].value = f64::NAN;
        assert!(matches!(
            validate_chart_primitive("chart_focus_line", &nan_chart, ComponentFormFactor::Phone),
            Err(ComposablePipelineError::NonFiniteChartValue { .. })
        ));

        let mut inf_chart = get_composable_component("chart_habit_bars")
            .expect("chart_habit_bars")
            .chart_spec
            .expect("chart_spec");
        inf_chart.max_bound = f64::INFINITY;
        assert!(matches!(
            validate_chart_primitive("chart_habit_bars", &inf_chart, ComponentFormFactor::Tablet),
            Err(ComposablePipelineError::NonFiniteChartValue { .. })
        ));

        // 2. Tick density cap: 7 ticks fails on Phone (<= 6) but passes on Tablet (<= 12)
        let mut dense_chart = get_composable_component("chart_focus_line")
            .expect("chart_focus_line")
            .chart_spec
            .expect("chart_spec");
        dense_chart.points = (1..=8)
            .map(|i| ChartDataPoint {
                label: format!("D{i}"),
                value: (i as f64) * 10.0,
                secondary_value: None,
            })
            .collect();
        assert!(matches!(
            validate_chart_primitive("chart_focus_line", &dense_chart, ComponentFormFactor::Phone),
            Err(ComposablePipelineError::ChartTickDensityExceeded {
                ticks: 8,
                max_ticks: 6,
                ..
            })
        ));
        validate_chart_primitive(
            "chart_focus_line",
            &dense_chart,
            ComponentFormFactor::Tablet,
        )
        .expect("8 ticks permitted on Tablet <= 12");

        // 3. Corner radius > 2 rejected
        let spec = get_composable_component("wf_trigger_gate").expect("wf_trigger_gate");
        let req = sample_request(
            vec!["wf_trigger_gate"],
            ComponentFormFactor::Phone,
            KaleidoEditionMode::ArchivalDay,
        );
        assert!(matches!(
            compose_resolved_specs(&req, std::slice::from_ref(&spec), 4),
            Err(ComposablePipelineError::CornerRadiusExceeded {
                radius_px: 4,
                max_px: 2
            })
        ));

        // 4. Privacy leak rejected
        let mut leaky = spec;
        leaky.atom.egress_bytes = 64;
        assert!(matches!(
            compose_resolved_specs(&req, &[leaky], 2),
            Err(ComposablePipelineError::PrivacySafetyViolation {
                egress_bytes: 64,
                ..
            })
        ));

        // 5. Low body ink and low accent contrast rejected
        assert!(matches!(
            audit_kaleido_contrast(
                KaleidoEditionMode::ArchivalDay,
                Some("#F4EFE4"),
                Some("#D8D3C8"),
                None,
            ),
            Err(ComposablePipelineError::BodyInkContrastTooLow { .. })
        ));
        assert!(matches!(
            audit_kaleido_contrast(
                KaleidoEditionMode::ArchivalDay,
                Some("#F4EFE4"),
                Some("#181A18"),
                Some("#E5DFD3"),
            ),
            Err(ComposablePipelineError::AccentContrastTooLow { .. })
        ));
    }

    #[test]
    fn android_and_ios_contracts_preserve_1_to_1_test_tag_parity() {
        let req = sample_request(
            vec!["prod_budget_tally", "chart_budget_progress"],
            ComponentFormFactor::Tablet,
            KaleidoEditionMode::NocturneNight,
        );
        let bp = compose_component_pipeline(&req).expect("compose succeeds");
        assert_eq!(
            bp.android_compose_contract.tab_test_tags,
            bp.ios_swiftui_contract.tab_accessibility_ids
        );
        assert_eq!(
            bp.android_compose_contract.tab_test_tags,
            CANONICAL_STUDIO_TABS
        );
        assert_eq!(
            bp.android_compose_contract.component_test_tags,
            vec![
                "comp_card_prod_budget_tally".to_string(),
                "comp_card_chart_budget_progress".to_string()
            ]
        );
        assert_eq!(
            bp.android_compose_contract.component_test_tags,
            bp.ios_swiftui_contract.component_accessibility_ids
        );
        assert_eq!(bp.android_compose_contract.egress_bytes, 0);
        assert_eq!(bp.ios_swiftui_contract.egress_bytes, 0);
        assert_eq!(
            bp.android_compose_contract.undo_snapshot_id,
            bp.ios_swiftui_contract.undo_snapshot_id
        );
    }
}
