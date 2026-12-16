//! Lean 4 Formal Conformance Bridge, Canonical Semantic Compressor, Cross-App Gene-Splicer,
//! 4-Gear Builder Self-Evolution FSM, PQ Wallet & Percolator Safety Gate, Hardware
//! Introspection / `swpoh1` Proof-of-Human / Monotonic Setup FSM, Sovereign Heartbeat /
//! 6-Stage Local ETL / Full-Pixel Spatial Canvas Bounds, and Compositional Micro-App
//! Lattice Safety Evaluator for `selfware-mobile`.
//!
//! This module implements the production Rust counterparts to the core mobile Lean 4 formal
//! specifications under `formal/` and locks `crates/selfware-mobile` row-for-row against all
//! `935` Lean-proved conformance rows in this module (`28 + 415 + 252 + 75 + 45 + 42 + 40 + 38`,
//! bringing total locked mobile Lean conformance rows to `965` = `100%` of all `9` mobile Lean
//! models together with the `30` `MC1`–`MC4` rows in [`crate::markdown_context`]):
//!
//! 1. **Semantic Compression & Canonical Normalizer (`SC1`–`SC4`)**
//!    — mirrors `formal/SemanticCompressionBounds.lean` (`28` rows):
//!    - [`CanonicalSculptOp`] and [`compress_sculpt_ops`]: cancels adjacent reversible ops
//!      followed by `undo`, collapses shadowed global style ops in canonical rank order
//!      (`palette < font < density < radius`), and deduplicates idempotent/shadowed structural
//!      ops (`hide_slot`, `show_slot`, `move_top`, `set_columns`).
//!    - [`CompressedSculptProgram`], [`encode_compressed_program`], and
//!      [`decode_compressed_program`]: bijective wire codec bounded within
//!      [`MOBILE_DECODE_TOKEN_BUDGET`] (`256` tokens) for canonical `<= 3`-op chains.
//! 2. **Cross-App Gear 3 Gene-Splicer (`SC5`)**
//!    — mirrors `composeArchetypes` and `splice_preserves_zero_egress_and_depth`:
//!    - [`compose_archetype_slot`]: grafts a semantic slot subtree from a donor
//!      [`MicroAppBundle`] into a host [`MicroAppBundle`] with disjoint `splice_<src>_<id>`
//!      namespace-prefixed node & action IDs, strictly preserving
//!      [`GuardrailCheck::ForbidNetworkEgress`], unique node IDs, and bounded tree depth
//!      (`<= MAX_GENE_SPLICE_DEPTH = 6`), validated by Stage 1–3
//!      [`crate::app_archetype_catalog::run_full_ui_validation_oracle`].
//! 3. **UI Layout Geometry & WCAG 2.1 Contrast Bounds (`UL1`–`UL4`)**
//!    — mirrors `formal/UiLayoutAndContrastBounds.lean` (`415` rows: `400` contrast + `15`
//!    viewport × density projection rows), cross-checked live against
//!    [`crate::app_archetype_catalog::StyleGenome`],
//!    [`crate::app_archetype_catalog::solve_oklch_for_contrast`],
//!    [`crate::app_archetype_catalog::project_bundle_to_viewport_pages`], and
//!    [`crate::layout_validator::contrast_ratio_hex`].
//! 4. **Device Capability Honesty, LFM3 KV Policy & Sovereign Bubble (`DH1`, `DH2`, `PS1`–`PS4`)**
//!    — mirrors `formal/DeviceCapabilityHonestyBounds.lean` (`252` rows), cross-checked live
//!    against [`crate::app_archetype_catalog::resolve_device_capabilities`],
//!    [`crate::neural::sanitize_lfm3_auto_kv_precision`], and
//!    [`crate::privacy::PrivacyLedger`].
//! 5. **4-Gear Builder Self-Evolution FSM & 1-Click Chip Refresh (`BE1`–`BE5`)**
//!    — mirrors `formal/BuilderSelfEvolutionBounds.lean` (`75` rows):
//!    - [`BuilderEvolutionState`], [`BuilderEvolutionEvent`], [`builder_evolution_step`],
//!      [`BuilderEvolutionRuntime`], [`decide_oracle_transition`], [`bounded_repair_loop`],
//!      and [`NextStepChipRail`].
//! 6. **Post-Quantum Sovereign Wallet, Percolator Conservation, Zero Blind Signing & Store Gate (`PQW1`, `PQW2`, `PERC1`–`PERC3`, `PUB1`)**
//!    — mirrors `formal/PqWalletAndPercolatorSafetyBounds.lean` (`45` rows):
//!    - [`PqEntropy`], [`PqMnemonicPhrase`], [`PqSeedSink`], [`PercolatorDomain`],
//!      [`PercolatorLedger`], [`PercolatorTransferOp`], [`HiddenManipulationFlags`],
//!      [`MlDsa65PreflightDecision`], [`StorePublishChecklist`], and [`StorePublishDecision`].
//! 7. **Hardware Introspection, `swpoh1` Proof-of-Human & Monotonic Guided Setup FSM (`HWI1`, `POH1`, `SETUP1`)**
//!    — mirrors `formal/HardwareSetupAndHumanPqAttestationBounds.lean` (`42` rows):
//!    - [`HardwareIntrospectionProfile`], [`RunnableModelTier`], [`OptimalKvSelection`],
//!      [`ExecutionSubstrateTier`], [`SwPoh1Challenge`], [`SwPoh1EnclaveProof`],
//!      [`SwPoh1Decision`], [`SetupStage`], and [`SetupFsmState`].
//! 8. **Sovereign Heartbeat (`HB1`), 6-Stage Verified Local ETL (`ETL1`), and Full-Pixel Adjustable Spatial Canvas (`SPATIAL1`)**
//!    — mirrors `formal/HeartbeatAndPipelineSoundnessBounds.lean` (`40` rows):
//!    - [`AutonomyLevel`], [`HeartbeatContext`], [`HeartbeatOutcome`], [`HeartbeatResult`],
//!      [`evaluate_heartbeat`], [`PipelineRecord`], [`PipelineDecision`], [`PipelineLedger`],
//!      [`evaluate_pipeline_record`], [`ingest_pipeline_record`], [`ingest_pipeline_batch`],
//!      [`GoldenRuleCandidate`], [`can_promote_pipeline_rule`], [`SpatialMode`],
//!      [`SpatialViewportBudget`], [`build_viewport_budget`], [`DualPaneSplitRequest`],
//!      [`DualPaneSplit`], and [`split_dual_pane`].
//! 9. **Compositional Micro-App Lattice Safety Bounds (`COMP1`–`COMP4` + Flagship Synergies)**
//!    — mirrors `formal/ComponentCompositionLatticeBounds.lean` (`38` rows):
//!    - [`CompositionTaintLevel`], [`CompositionDataSource`], [`CompositionPortType`],
//!      [`ComponentAtom`], [`compose_atoms`], [`compose_chain`], [`try_compose_typed`],
//!      [`try_compose_chain`], [`evaluate_composition_autonomy`], [`ValueFlowStep`],
//!      [`ComposedValueFlow`], [`compose_value_chain`], [`ComposedViewLens`],
//!      [`ComposedSpatialCanvas`], [`compose_spatial_canvas`], [`try_compose_verified_canvas`],
//!      [`CanvasEscapeEvent`], [`CanvasEscapeOutcome`], and [`try_canvas_escape`].

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::app_archetype_catalog::{
    device_group_supports_feature, CanonicalViewportProfile, ColorTuneOp, CornerRadiusPreset,
    DeviceSpecificFeature, FontPairGenome, FullUiValidationOracleReport, LayoutDensity,
    PalettePreset, SemanticSlotName,
};
use crate::engine::KvPrecision;
use crate::layout_validator::{LayoutAuditTheme, ViewportPlatform};
use crate::micro_app::{
    measure_ui_tree, validate_micro_app_bundle, GuardrailCheck, MicroAppBundle, MicroAppError,
    SwlAction, SwlTrigger, TabItem, UiNode, MAX_UI_NODE_COUNT,
};
use crate::neural::sanitize_lfm3_auto_kv_precision;
use crate::privacy::PrivacyMode;

/// Mobile FunctionGemma / constrained-decoding token budget for canonical `<= 3`-op chains (`SC2`).
pub const MOBILE_DECODE_TOKEN_BUDGET: usize = 256;

/// Maximum UI tree depth permitted after Gear 3 cross-app gene splicing (`SC5`).
pub const MAX_GENE_SPLICE_DEPTH: usize = 6;

/// Typed errors emitted by formal conformance codec and cross-app gene-splicing operations.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum FormalConformanceError {
    /// Host and donor archetypes share the same identifier, violating namespace disjointness (`SC5`).
    #[error("gene splice rejected: host and donor share archetype id '{archetype_id}'")]
    SameArchetypeNamespace {
        /// Conflicting archetype identifier.
        archetype_id: String,
    },
    /// Either host or donor bundle lacks the mandatory [`GuardrailCheck::ForbidNetworkEgress`] rule.
    #[error("gene splice rejected: {role} bundle '{archetype_id}' lacks ForbidNetworkEgress")]
    MissingZeroEgressGuardrail {
        /// `"host"` or `"donor"`.
        role: &'static str,
        /// Offending bundle identifier.
        archetype_id: String,
    },
    /// Requested semantic slot container was not found inside the donor bundle.
    #[error("gene splice rejected: donor '{donor_id}' does not contain slot '{slot}'")]
    SlotNotFound {
        /// Donor bundle identifier.
        donor_id: String,
        /// Missing semantic slot wire name.
        slot: &'static str,
    },
    /// Spliced subtree referenced an action missing from the donor workflow.
    #[error("gene splice rejected: donor '{donor_id}' missing referenced action '{action_id}'")]
    DanglingDonorAction {
        /// Donor bundle identifier.
        donor_id: String,
        /// Missing SWL action identifier.
        action_id: String,
    },
    /// Splicing would exceed the [`MAX_GENE_SPLICE_DEPTH`] (`6`) bound (`SC5`).
    #[error("gene splice rejected: resulting depth {depth} exceeds max depth {max}")]
    DepthBoundExceeded {
        /// Computed resulting UI tree depth.
        depth: usize,
        /// Maximum permitted depth (`MAX_GENE_SPLICE_DEPTH`).
        max: usize,
    },
    /// Splicing would exceed [`MAX_UI_NODE_COUNT`] (`256`).
    #[error("gene splice rejected: resulting node count {count} exceeds max {max}")]
    NodeCountBoundExceeded {
        /// Computed resulting UI node count.
        count: usize,
        /// Maximum permitted node count (`MAX_UI_NODE_COUNT`).
        max: usize,
    },
    /// Invalid 1-click suggestion index (must be `< 4` for `Fin 4` wire codec).
    #[error("invalid suggestion index {index}: must be in 0..4")]
    InvalidSuggestionIndex {
        /// Out-of-range suggestion index.
        index: u8,
    },
    /// Resulting spliced bundle failed Stage 1 [`validate_micro_app_bundle`] verification.
    #[error("spliced micro-app validation error: {0}")]
    MicroApp(#[from] MicroAppError),
}

// ============================================================================
// 1. Semantic Compression Normalizer & Bijective Wire Codec (`SC1`–`SC4`)
// ============================================================================

/// Declarative widget additions modelled in `formal/SemanticCompressionBounds.lean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalWidgetKind {
    /// Countdown / interval timer card.
    Timer,
    /// Local 120 Hz bar chart card.
    BarChart,
    /// Interactive toggleable checklist card.
    Checklist,
    /// Local-only CSV export card (`0 B` egress).
    ExportCsv,
    /// On-device OCR / barcode scanner card.
    Scanner,
}

impl CanonicalWidgetKind {
    /// Canonical `snake_case` wire identifier matching `WidgetKind.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Timer => "timer",
            Self::BarChart => "bar_chart",
            Self::Checklist => "checklist",
            Self::ExportCsv => "export_csv",
            Self::Scanner => "scanner",
        }
    }

    /// Parse a canonical widget kind wire token.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "timer" => Some(Self::Timer),
            "bar_chart" => Some(Self::BarChart),
            "checklist" => Some(Self::Checklist),
            "export_csv" => Some(Self::ExportCsv),
            "scanner" => Some(Self::Scanner),
            _ => None,
        }
    }
}

/// Responsive column layout mode modelled in `formal/SemanticCompressionBounds.lean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalColsMode {
    /// Single-column compact/flagship presentation (`cols1`).
    Cols1,
    /// Two-column compact/flagship presentation (`cols2`).
    Cols2,
}

impl CanonicalColsMode {
    /// Canonical wire identifier matching `ColsMode.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cols1 => "cols1",
            Self::Cols2 => "cols2",
        }
    }

    /// Parse a canonical column mode wire token.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "cols1" => Some(Self::Cols1),
            "cols2" => Some(Self::Cols2),
            _ => None,
        }
    }
}

/// Typed semantic UI sculpt operation matching `SemanticCompression.SculptOp` in Lean (`SC1`–`SC4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CanonicalSculptOp {
    /// Set the global OKLCH palette preset (rank 0 in canonical style order).
    SetPalette(PalettePreset),
    /// Set the global typography genome (rank 1 in canonical style order).
    SetFont(FontPairGenome),
    /// Set the global layout spacing density (rank 2 in canonical style order).
    SetDensity(LayoutDensity),
    /// Set the global corner radius preset (rank 3 in canonical style order).
    SetRadius(CornerRadiusPreset),
    /// Hide a named semantic slot.
    HideSlot(SemanticSlotName),
    /// Show a named semantic slot.
    ShowSlot(SemanticSlotName),
    /// Append a declarative widget card.
    AddWidget(CanonicalWidgetKind),
    /// Move a named semantic slot to the top of the screen.
    MoveTop(SemanticSlotName),
    /// Switch responsive grid column mode (`cols1` or `cols2`).
    SetColumns(CanonicalColsMode),
    /// Gear 3 cross-app gene splice of `slot` from `donor_archetype`.
    SpliceSlot {
        /// Canonical numeric donor archetype index (`0..100`).
        donor_archetype: usize,
        /// Semantic slot grafted from the donor archetype.
        slot: SemanticSlotName,
    },
    /// Revert the immediately preceding committed non-undo sculpt op.
    Undo,
}

impl CanonicalSculptOp {
    /// Format this op into the exact canonical wire string from `SculptOp.wire` in Lean.
    pub fn to_wire(self) -> String {
        match self {
            Self::SetPalette(p) => format!("set_palette:{}", p.as_str()),
            Self::SetFont(f) => format!("set_font:{}", f.as_str()),
            Self::SetDensity(d) => format!("set_density:{}", d.as_str()),
            Self::SetRadius(r) => format!("set_radius:{}", r.as_str()),
            Self::HideSlot(s) => format!("hide_slot:{}", s.as_str()),
            Self::ShowSlot(s) => format!("show_slot:{}", s.as_str()),
            Self::AddWidget(w) => format!("add_widget:{}", w.as_str()),
            Self::MoveTop(s) => format!("move_top:{}", s.as_str()),
            Self::SetColumns(c) => format!("set_columns:{}", c.as_str()),
            Self::SpliceSlot {
                donor_archetype,
                slot,
            } => format!("splice_slot:{donor_archetype}:{}", slot.as_str()),
            Self::Undo => "undo".to_string(),
        }
    }

    /// Parse a canonical wire string emitted by [`Self::to_wire`] back into a [`CanonicalSculptOp`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed == "undo" {
            return Some(Self::Undo);
        }
        let (kind, rest) = trimmed.split_once(':')?;
        match kind {
            "set_palette" => PalettePreset::parse(rest).map(Self::SetPalette),
            "set_font" => FontPairGenome::parse(rest).map(Self::SetFont),
            "set_density" => LayoutDensity::parse(rest).map(Self::SetDensity),
            "set_radius" => CornerRadiusPreset::parse(rest).map(Self::SetRadius),
            "hide_slot" => SemanticSlotName::parse(rest).map(Self::HideSlot),
            "show_slot" => SemanticSlotName::parse(rest).map(Self::ShowSlot),
            "add_widget" => CanonicalWidgetKind::parse(rest).map(Self::AddWidget),
            "move_top" => SemanticSlotName::parse(rest).map(Self::MoveTop),
            "set_columns" => CanonicalColsMode::parse(rest).map(Self::SetColumns),
            "splice_slot" => {
                let (aid_str, slot_str) = rest.split_once(':')?;
                let donor_archetype = aid_str.parse::<usize>().ok()?;
                let slot = SemanticSlotName::parse(slot_str)?;
                Some(Self::SpliceSlot {
                    donor_archetype,
                    slot,
                })
            }
            _ => None,
        }
    }

    /// Conservative upper bound on FunctionGemma wire tokens for this op (`opTokenCost` in Lean).
    pub const fn token_cost(self) -> usize {
        match self {
            Self::SetPalette(_) => 8,
            Self::SetFont(_) => 8,
            Self::SetDensity(_) => 7,
            Self::SetRadius(_) => 7,
            Self::HideSlot(_) => 9,
            Self::ShowSlot(_) => 9,
            Self::AddWidget(_) => 14,
            Self::MoveTop(_) => 10,
            Self::SetColumns(_) => 8,
            Self::SpliceSlot { .. } => 16,
            Self::Undo => 6,
        }
    }
}

/// Format a slice of [`CanonicalSculptOp`] values as a semicolon-delimited wire chain.
pub fn ops_to_wire(ops: &[CanonicalSculptOp]) -> String {
    ops.iter()
        .map(|op| op.to_wire())
        .collect::<Vec<_>>()
        .join(";")
}

/// Parse a semicolon-delimited wire chain into [`CanonicalSculptOp`] values (empty string -> `[]`).
pub fn parse_ops_wire(raw: &str) -> Option<Vec<CanonicalSculptOp>> {
    if raw.trim().is_empty() {
        return Some(Vec::new());
    }
    raw.split(';').map(CanonicalSculptOp::from_wire).collect()
}

/// Visibility bitmap for all 7 canonical semantic slots (`SlotVisibility` in Lean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CanonicalSlotVisibility {
    /// `hero_kpi` slot visibility.
    pub hero_kpi: bool,
    /// `primary_chart` slot visibility.
    pub primary_chart: bool,
    /// `quick_add` slot visibility.
    pub quick_add: bool,
    /// `filter_bar` slot visibility.
    pub filter_bar: bool,
    /// `main_list` slot visibility.
    pub main_list: bool,
    /// `bottom_cta` slot visibility.
    pub bottom_cta: bool,
    /// `device_hud` slot visibility.
    pub device_hud: bool,
}

impl Default for CanonicalSlotVisibility {
    fn default() -> Self {
        Self {
            hero_kpi: true,
            primary_chart: true,
            quick_add: true,
            filter_bar: true,
            main_list: true,
            bottom_cta: true,
            device_hud: true,
        }
    }
}

impl CanonicalSlotVisibility {
    /// Set the visibility flag for `slot`.
    pub fn set(&mut self, slot: SemanticSlotName, visible: bool) {
        match slot {
            SemanticSlotName::HeroKpi => self.hero_kpi = visible,
            SemanticSlotName::PrimaryChart => self.primary_chart = visible,
            SemanticSlotName::QuickAdd => self.quick_add = visible,
            SemanticSlotName::FilterBar => self.filter_bar = visible,
            SemanticSlotName::MainList => self.main_list = visible,
            SemanticSlotName::BottomCta => self.bottom_cta = visible,
            SemanticSlotName::DeviceHud => self.device_hud = visible,
        }
    }
}

/// Pure rendered UI core state matching `SemanticCompression.UiCoreState` in Lean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalUiCoreState {
    /// Active OKLCH palette preset.
    pub palette: PalettePreset,
    /// Active typography genome.
    pub font: FontPairGenome,
    /// Active spacing density preset.
    pub density: LayoutDensity,
    /// Active corner radius preset.
    pub radius: CornerRadiusPreset,
    /// Visibility bitmap for all 7 semantic slots.
    pub visibility: CanonicalSlotVisibility,
    /// Current vertical slot ordering.
    pub slot_order: Vec<SemanticSlotName>,
    /// Active responsive column mode.
    pub columns: CanonicalColsMode,
    /// Appended declarative widget kinds in insertion order.
    pub added_widgets: Vec<CanonicalWidgetKind>,
    /// Spliced cross-app `(donor_archetype, slot)` grafts in insertion order.
    pub spliced_slots: Vec<(usize, SemanticSlotName)>,
    /// Sovereign zero-network-egress invariant flag.
    pub forbid_network_egress: bool,
    /// Current UI tree nesting depth.
    pub depth: usize,
}

impl Default for CanonicalUiCoreState {
    fn default() -> Self {
        Self {
            palette: PalettePreset::MidnightEmerald,
            font: FontPairGenome::SystemClean,
            density: LayoutDensity::Cozy,
            radius: CornerRadiusPreset::Soft,
            visibility: CanonicalSlotVisibility::default(),
            slot_order: SemanticSlotName::ALL.to_vec(),
            columns: CanonicalColsMode::Cols1,
            added_widgets: Vec::new(),
            spliced_slots: Vec::new(),
            forbid_network_egress: true,
            depth: 4,
        }
    }
}

/// Full stateful sculpt session matching `SemanticCompression.UiState` in Lean (`SC1`, `SC3`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CanonicalUiState {
    /// Current visible UI state.
    pub core: CanonicalUiCoreState,
    /// LIFO stack of prior [`CanonicalUiCoreState`] snapshots (head = most recent).
    pub history: Vec<CanonicalUiCoreState>,
    /// Sovereign encrypted vault record count (strictly invariant across all sculpt/undo ops).
    pub vault_records: usize,
}

/// Move `slot` to the front of `order` without duplicate occurrences (`moveToFront` in Lean).
fn move_slot_to_front(slot: SemanticSlotName, order: &[SemanticSlotName]) -> Vec<SemanticSlotName> {
    let mut out = Vec::with_capacity(order.len() + 1);
    out.push(slot);
    for &item in order {
        if item != slot {
            out.push(item);
        }
    }
    out
}

/// Apply a single non-undo [`CanonicalSculptOp`] to a [`CanonicalUiCoreState`] (`applyCoreOp` in Lean).
pub fn apply_canonical_core_op(
    core: &CanonicalUiCoreState,
    op: CanonicalSculptOp,
) -> CanonicalUiCoreState {
    let mut next = core.clone();
    match op {
        CanonicalSculptOp::SetPalette(p) => next.palette = p,
        CanonicalSculptOp::SetFont(f) => next.font = f,
        CanonicalSculptOp::SetDensity(d) => next.density = d,
        CanonicalSculptOp::SetRadius(r) => next.radius = r,
        CanonicalSculptOp::HideSlot(s) => next.visibility.set(s, false),
        CanonicalSculptOp::ShowSlot(s) => next.visibility.set(s, true),
        CanonicalSculptOp::AddWidget(w) => next.added_widgets.push(w),
        CanonicalSculptOp::MoveTop(s) => next.slot_order = move_slot_to_front(s, &core.slot_order),
        CanonicalSculptOp::SetColumns(c) => next.columns = c,
        CanonicalSculptOp::SpliceSlot {
            donor_archetype,
            slot,
        } => next.spliced_slots.push((donor_archetype, slot)),
        CanonicalSculptOp::Undo => {}
    }
    next
}

/// Advance a snapshot-backed [`CanonicalUiState`] by one [`CanonicalSculptOp`] (`stepWithHistory` in Lean).
pub fn step_canonical_ui_state(
    state: &CanonicalUiState,
    op: CanonicalSculptOp,
) -> CanonicalUiState {
    let mut next = state.clone();
    match op {
        CanonicalSculptOp::Undo => {
            if let Some(prev) = next.history.pop() {
                next.core = prev;
            }
        }
        other => {
            next.history.push(next.core.clone());
            next.core = apply_canonical_core_op(&next.core, other);
        }
    }
    next
}

/// Execute a slice of [`CanonicalSculptOp`] steps on a [`CanonicalUiState`] (`execWithHistory` in Lean).
pub fn exec_canonical_ui_state(
    state: &CanonicalUiState,
    ops: &[CanonicalSculptOp],
) -> CanonicalUiState {
    ops.iter()
        .fold(state.clone(), |acc, &op| step_canonical_ui_state(&acc, op))
}

/// Evaluate the visible [`CanonicalUiCoreState`] produced by executing `ops` from `state` (`applyOps` in Lean).
pub fn apply_canonical_sculpt_ops(
    state: &CanonicalUiState,
    ops: &[CanonicalSculptOp],
) -> CanonicalUiCoreState {
    exec_canonical_ui_state(state, ops).core
}

/// Returns `true` iff `next` completely shadows or deduplicates adjacent predecessor `prev`
/// (`shadowsPrev` in `formal/SemanticCompressionBounds.lean`).
const fn shadows_prev(prev: CanonicalSculptOp, next: CanonicalSculptOp) -> bool {
    match (prev, next) {
        (CanonicalSculptOp::HideSlot(s1), CanonicalSculptOp::HideSlot(s2))
        | (CanonicalSculptOp::ShowSlot(s1), CanonicalSculptOp::ShowSlot(s2))
        | (CanonicalSculptOp::HideSlot(s1), CanonicalSculptOp::ShowSlot(s2))
        | (CanonicalSculptOp::ShowSlot(s1), CanonicalSculptOp::HideSlot(s2))
        | (CanonicalSculptOp::MoveTop(s1), CanonicalSculptOp::MoveTop(s2)) => s1 as u8 == s2 as u8,
        (CanonicalSculptOp::SetColumns(_), CanonicalSculptOp::SetColumns(_)) => true,
        _ => false,
    }
}

/// Lean-verified canonical algebraic diff normalizer (`compressOps` in `formal/SemanticCompressionBounds.lean`).
///
/// Proved sound (`SC1`) and length-monotonic (`SC2`) in Lean 4:
/// 1. Cancels adjacent reversible ops followed by [`CanonicalSculptOp::Undo`] (including nested
///    undo chains), preserving any unmatched leading undos.
/// 2. Collapses shadowed global style ops (`palette`, `font`, `density`, `radius`) using
///    last-write-wins semantics and emits active style overrides in deterministic canonical rank
///    order: `palette < font < density < radius`.
/// 3. Deduplicates adjacent idempotent or shadowed structural ops (`hide_slot`, `show_slot`,
///    `move_top`, `set_columns`).
pub fn compress_sculpt_ops(ops: &[CanonicalSculptOp]) -> Vec<CanonicalSculptOp> {
    // Phase 1: stack-based cancellation of reversible ops canceled by `Undo`.
    let mut leading_undos = 0usize;
    let mut pure_ops: Vec<CanonicalSculptOp> = Vec::with_capacity(ops.len());
    for &op in ops {
        match op {
            CanonicalSculptOp::Undo => {
                if pure_ops.pop().is_none() {
                    leading_undos += 1;
                }
            }
            non_undo => pure_ops.push(non_undo),
        }
    }

    // Phase 2: extract last-write-wins commuting global style ops + ordered structural ops.
    let mut palette: Option<PalettePreset> = None;
    let mut font: Option<FontPairGenome> = None;
    let mut density: Option<LayoutDensity> = None;
    let mut radius: Option<CornerRadiusPreset> = None;
    let mut struct_ops: Vec<CanonicalSculptOp> = Vec::with_capacity(pure_ops.len());

    for op in pure_ops {
        match op {
            CanonicalSculptOp::SetPalette(p) => palette = Some(p),
            CanonicalSculptOp::SetFont(f) => font = Some(f),
            CanonicalSculptOp::SetDensity(d) => density = Some(d),
            CanonicalSculptOp::SetRadius(r) => radius = Some(r),
            other => struct_ops.push(other),
        }
    }

    // Phase 3: deduplicate adjacent shadowed/idempotent structural ops (`dedupStructOps` in Lean).
    let mut deduped_struct: Vec<CanonicalSculptOp> = Vec::with_capacity(struct_ops.len());
    for op in struct_ops {
        if let Some(&prev) = deduped_struct.last() {
            if shadows_prev(prev, op) {
                deduped_struct.pop();
            }
        }
        deduped_struct.push(op);
    }

    // Assemble canonical sequence: leading undos + ranked style ops + deduped structural ops.
    let mut out = Vec::with_capacity(leading_undos + 4 + deduped_struct.len());
    out.resize(leading_undos, CanonicalSculptOp::Undo);
    if let Some(p) = palette {
        out.push(CanonicalSculptOp::SetPalette(p));
    }
    if let Some(f) = font {
        out.push(CanonicalSculptOp::SetFont(f));
    }
    if let Some(d) = density {
        out.push(CanonicalSculptOp::SetDensity(d));
    }
    if let Some(r) = radius {
        out.push(CanonicalSculptOp::SetRadius(r));
    }
    out.extend(deduped_struct);
    out
}

/// Compact semantic UI program matching `SemanticCompression.CompressedProgram` in Lean (`SC2`, `SC4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompressedSculptProgram {
    /// Canonical archetype index (`0..100`).
    pub archetype_id: usize,
    /// Optional currently tapped semantic slot (`sel=` header tag).
    pub selected_slot: Option<SemanticSlotName>,
    /// Optional 0-based 1-click suggestion index (`0..4`, matching Lean `Fin 4`).
    pub suggestion_idx: Option<u8>,
    /// Initial OKLCH palette preset.
    pub initial_palette: PalettePreset,
    /// Initial typography genome.
    pub initial_font: FontPairGenome,
    /// Initial layout density preset.
    pub initial_density: LayoutDensity,
    /// Initial corner radius preset.
    pub initial_radius: CornerRadiusPreset,
    /// Ordered sequence of semantic sculpt ops.
    pub ops: Vec<CanonicalSculptOp>,
}

/// Return a copy of `prog` with its `ops` normalized via [`compress_sculpt_ops`].
pub fn compress_sculpt_program(prog: &CompressedSculptProgram) -> CompressedSculptProgram {
    let mut out = prog.clone();
    out.ops = compress_sculpt_ops(&prog.ops);
    out
}

/// Conservative total wire token bound (`48 + opListTokenCost + 16`, `encodedTokenBound` in Lean).
pub fn encoded_program_token_bound(prog: &CompressedSculptProgram) -> usize {
    let ops_cost: usize = prog.ops.iter().map(|op| op.token_cost()).sum();
    48 + ops_cost + 16
}

/// Constrained grammar wire terminal matching `SemanticCompression.WireToken` in Lean (`SC4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CanonicalWireToken {
    /// `recall_app_archetype` preamble marker.
    TokRecall,
    /// Archetype index terminal.
    TokArchetype(usize),
    /// `sel=none` header tag.
    TokSelNone,
    /// `sel=<slot>` header tag.
    TokSelSome(SemanticSlotName),
    /// `sug=none` header tag.
    TokSugNone,
    /// `sug=<0..4>` header tag.
    TokSugSome(u8),
    /// Initial palette preset terminal.
    TokPalette(PalettePreset),
    /// Initial typography genome terminal.
    TokFont(FontPairGenome),
    /// Initial layout density terminal.
    TokDensity(LayoutDensity),
    /// Initial corner radius terminal.
    TokRadius(CornerRadiusPreset),
    /// Beginning of canonical `sculpt_ui_surface` diff stream.
    TokSculptBegin,
    /// `set_palette` diff op terminal.
    TokOpPalette(PalettePreset),
    /// `set_font` diff op terminal.
    TokOpFont(FontPairGenome),
    /// `set_density` diff op terminal.
    TokOpDensity(LayoutDensity),
    /// `set_radius` diff op terminal.
    TokOpRadius(CornerRadiusPreset),
    /// `hide_slot` diff op terminal.
    TokOpHide(SemanticSlotName),
    /// `show_slot` diff op terminal.
    TokOpShow(SemanticSlotName),
    /// `add_widget` diff op terminal.
    TokOpAddWidget(CanonicalWidgetKind),
    /// `move_top` diff op terminal.
    TokOpMoveTop(SemanticSlotName),
    /// `set_columns` diff op terminal.
    TokOpSetColumns(CanonicalColsMode),
    /// `splice_slot` Gear 3 diff op terminal.
    TokOpSplice {
        /// Donor archetype index.
        donor_id: usize,
        /// Grafted semantic slot.
        slot: SemanticSlotName,
    },
    /// `undo` diff op terminal.
    TokOpUndo,
    /// End-of-program sentinel terminal.
    TokEnd,
}

const fn encode_wire_op(op: CanonicalSculptOp) -> CanonicalWireToken {
    match op {
        CanonicalSculptOp::SetPalette(p) => CanonicalWireToken::TokOpPalette(p),
        CanonicalSculptOp::SetFont(f) => CanonicalWireToken::TokOpFont(f),
        CanonicalSculptOp::SetDensity(d) => CanonicalWireToken::TokOpDensity(d),
        CanonicalSculptOp::SetRadius(r) => CanonicalWireToken::TokOpRadius(r),
        CanonicalSculptOp::HideSlot(s) => CanonicalWireToken::TokOpHide(s),
        CanonicalSculptOp::ShowSlot(s) => CanonicalWireToken::TokOpShow(s),
        CanonicalSculptOp::AddWidget(w) => CanonicalWireToken::TokOpAddWidget(w),
        CanonicalSculptOp::MoveTop(s) => CanonicalWireToken::TokOpMoveTop(s),
        CanonicalSculptOp::SetColumns(c) => CanonicalWireToken::TokOpSetColumns(c),
        CanonicalSculptOp::SpliceSlot {
            donor_archetype,
            slot,
        } => CanonicalWireToken::TokOpSplice {
            donor_id: donor_archetype,
            slot,
        },
        CanonicalSculptOp::Undo => CanonicalWireToken::TokOpUndo,
    }
}

const fn decode_wire_op(tok: CanonicalWireToken) -> Option<CanonicalSculptOp> {
    match tok {
        CanonicalWireToken::TokOpPalette(p) => Some(CanonicalSculptOp::SetPalette(p)),
        CanonicalWireToken::TokOpFont(f) => Some(CanonicalSculptOp::SetFont(f)),
        CanonicalWireToken::TokOpDensity(d) => Some(CanonicalSculptOp::SetDensity(d)),
        CanonicalWireToken::TokOpRadius(r) => Some(CanonicalSculptOp::SetRadius(r)),
        CanonicalWireToken::TokOpHide(s) => Some(CanonicalSculptOp::HideSlot(s)),
        CanonicalWireToken::TokOpShow(s) => Some(CanonicalSculptOp::ShowSlot(s)),
        CanonicalWireToken::TokOpAddWidget(w) => Some(CanonicalSculptOp::AddWidget(w)),
        CanonicalWireToken::TokOpMoveTop(s) => Some(CanonicalSculptOp::MoveTop(s)),
        CanonicalWireToken::TokOpSetColumns(c) => Some(CanonicalSculptOp::SetColumns(c)),
        CanonicalWireToken::TokOpSplice { donor_id, slot } => Some(CanonicalSculptOp::SpliceSlot {
            donor_archetype: donor_id,
            slot,
        }),
        CanonicalWireToken::TokOpUndo => Some(CanonicalSculptOp::Undo),
        _ => None,
    }
}

/// Encode a [`CompressedSculptProgram`] into canonical constrained-decoding wire tokens (`SC4`).
pub fn encode_compressed_program(
    prog: &CompressedSculptProgram,
) -> Result<Vec<CanonicalWireToken>, FormalConformanceError> {
    let sug_tok = match prog.suggestion_idx {
        None => CanonicalWireToken::TokSugNone,
        Some(idx) if idx < 4 => CanonicalWireToken::TokSugSome(idx),
        Some(index) => return Err(FormalConformanceError::InvalidSuggestionIndex { index }),
    };
    let sel_tok = match prog.selected_slot {
        None => CanonicalWireToken::TokSelNone,
        Some(slot) => CanonicalWireToken::TokSelSome(slot),
    };

    let mut out = Vec::with_capacity(10 + prog.ops.len());
    out.push(CanonicalWireToken::TokRecall);
    out.push(CanonicalWireToken::TokArchetype(prog.archetype_id));
    out.push(sel_tok);
    out.push(sug_tok);
    out.push(CanonicalWireToken::TokPalette(prog.initial_palette));
    out.push(CanonicalWireToken::TokFont(prog.initial_font));
    out.push(CanonicalWireToken::TokDensity(prog.initial_density));
    out.push(CanonicalWireToken::TokRadius(prog.initial_radius));
    out.push(CanonicalWireToken::TokSculptBegin);
    for &op in &prog.ops {
        out.push(encode_wire_op(op));
    }
    out.push(CanonicalWireToken::TokEnd);
    Ok(out)
}

/// Decode canonical constrained-decoding wire tokens back into a [`CompressedSculptProgram`] (`SC4`).
///
/// Exact left inverse of [`encode_compressed_program`]: returns `Some(prog)` iff the token stream
/// is a valid unambiguous encoding terminated by [`CanonicalWireToken::TokEnd`].
pub fn decode_compressed_program(tokens: &[CanonicalWireToken]) -> Option<CompressedSculptProgram> {
    if tokens.len() < 10 {
        return None;
    }
    let (
        CanonicalWireToken::TokRecall,
        CanonicalWireToken::TokArchetype(archetype_id),
        sel_tok,
        sug_tok,
        CanonicalWireToken::TokPalette(initial_palette),
        CanonicalWireToken::TokFont(initial_font),
        CanonicalWireToken::TokDensity(initial_density),
        CanonicalWireToken::TokRadius(initial_radius),
        CanonicalWireToken::TokSculptBegin,
    ) = (
        tokens[0], tokens[1], tokens[2], tokens[3], tokens[4], tokens[5], tokens[6], tokens[7],
        tokens[8],
    )
    else {
        return None;
    };

    let selected_slot = match sel_tok {
        CanonicalWireToken::TokSelNone => None,
        CanonicalWireToken::TokSelSome(s) => Some(s),
        _ => return None,
    };
    let suggestion_idx = match sug_tok {
        CanonicalWireToken::TokSugNone => None,
        CanonicalWireToken::TokSugSome(idx) if idx < 4 => Some(idx),
        _ => return None,
    };

    let rest = &tokens[9..];
    if rest.last() != Some(&CanonicalWireToken::TokEnd) {
        return None;
    }
    let mut ops = Vec::with_capacity(rest.len().saturating_sub(1));
    for &tok in &rest[..rest.len() - 1] {
        ops.push(decode_wire_op(tok)?);
    }

    Some(CompressedSculptProgram {
        archetype_id,
        selected_slot,
        suggestion_idx,
        initial_palette,
        initial_font,
        initial_density,
        initial_radius,
        ops,
    })
}

// ============================================================================
// 2. Cross-App Gear 3 Gene-Splicer (`SC5`)
// ============================================================================

/// Abstract surface summary matching `SemanticCompression.ArchetypeSurface` in Lean (`SC5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneSpliceSurface {
    /// Owning archetype numeric index.
    pub archetype_id: usize,
    /// Whether `ForbidNetworkEgress` is strictly active.
    pub forbid_network_egress: bool,
    /// Namespace-tagged `(owner_archetype_id, slot)` entries present on the surface.
    pub slot_ids: Vec<(usize, SemanticSlotName)>,
    /// Maximum UI tree depth of the surface.
    pub max_depth: usize,
}

/// Abstract Gear 3 gene-splice composition matching `composeArchetypes` in Lean (`SC5`).
pub fn compose_archetype_surfaces(
    host: &GeneSpliceSurface,
    donor: &GeneSpliceSurface,
    donor_slot: SemanticSlotName,
    donor_subtree_depth: usize,
) -> GeneSpliceSurface {
    let mut slot_ids = host.slot_ids.clone();
    slot_ids.push((donor.archetype_id, donor_slot));
    GeneSpliceSurface {
        archetype_id: host.archetype_id,
        forbid_network_egress: host.forbid_network_egress && donor.forbid_network_egress,
        slot_ids,
        max_depth: host.max_depth.max(1 + donor_subtree_depth),
    }
}

/// Typed receipt returned by production [`compose_archetype_slot`] (`SC5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeneSpliceReceipt {
    /// Resulting Stage 1–3 valid spliced [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Target host archetype identifier.
    pub host_archetype_id: String,
    /// Source donor archetype identifier.
    pub donor_archetype_id: String,
    /// Semantic slot grafted from the donor archetype.
    pub spliced_slot: SemanticSlotName,
    /// Root node ID of the grafted slot (`splice_<src>_<slot_node_id>`).
    pub spliced_root_node_id: String,
    /// Ordered list of every namespace-prefixed node ID introduced by the splice.
    pub spliced_node_ids: Vec<String>,
    /// `true` iff [`GuardrailCheck::ForbidNetworkEgress`] is strictly preserved.
    pub forbid_network_egress: bool,
    /// Measured UI tree nesting depth of the spliced bundle (`<= MAX_GENE_SPLICE_DEPTH`).
    pub tree_depth: usize,
    /// Measured total UI node count of the spliced bundle (`<= MAX_UI_NODE_COUNT`).
    pub total_nodes: usize,
}

fn bundle_forbids_network_egress(bundle: &MicroAppBundle) -> bool {
    bundle
        .swl_workflow
        .guardrails
        .iter()
        .any(|g| matches!(g.check, GuardrailCheck::ForbidNetworkEgress))
}

fn sanitize_splice_namespace(donor_id: &str) -> String {
    let mut ns = String::with_capacity(donor_id.len());
    for ch in donor_id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            ns.push(ch.to_ascii_lowercase());
        } else {
            ns.push('_');
        }
    }
    if ns.is_empty() {
        "donor".to_string()
    } else {
        ns
    }
}

fn collect_bundle_node_ids(node: &UiNode, out: &mut HashSet<String>) {
    out.insert(node.id().to_string());
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                collect_bundle_node_ids(child, out);
            }
        }
        UiNode::List { item_template, .. } => collect_bundle_node_ids(item_template, out),
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                out.insert(tab.id.clone());
                collect_bundle_node_ids(&tab.content, out);
            }
        }
        _ => {}
    }
}

fn find_slot_node(root: &UiNode, slot: SemanticSlotName) -> Option<&UiNode> {
    let target_id = slot.node_id();
    if root.id() == target_id {
        return Some(root);
    }
    match root {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                if let Some(found) = find_slot_node(child, slot) {
                    return Some(found);
                }
            }
            None
        }
        UiNode::List { item_template, .. } => find_slot_node(item_template, slot),
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                if let Some(found) = find_slot_node(&tab.content, slot) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn allocate_prefixed_id(src_ns: &str, orig_id: &str, used: &mut HashSet<String>) -> String {
    let base = format!("splice_{src_ns}_{orig_id}");
    if used.insert(base.clone()) {
        return base;
    }
    let mut suffix = 2usize;
    loop {
        let cand = format!("{base}_{suffix}");
        if used.insert(cand.clone()) {
            return cand;
        }
        suffix += 1;
    }
}

fn clone_action_with_id(action: &SwlAction, new_id: String) -> SwlAction {
    match action {
        SwlAction::AppendRecord {
            collection, fields, ..
        } => SwlAction::AppendRecord {
            id: new_id,
            collection: collection.clone(),
            fields: fields.clone(),
        },
        SwlAction::UpdateRecord {
            collection,
            key_field,
            fields,
            ..
        } => SwlAction::UpdateRecord {
            id: new_id,
            collection: collection.clone(),
            key_field: key_field.clone(),
            fields: fields.clone(),
        },
        SwlAction::ComputeSummary {
            source_collection,
            target_metric,
            operation,
            ..
        } => SwlAction::ComputeSummary {
            id: new_id,
            source_collection: source_collection.clone(),
            target_metric: target_metric.clone(),
            operation: *operation,
        },
        SwlAction::SpeakText { template, .. } => SwlAction::SpeakText {
            id: new_id,
            template: template.clone(),
        },
        SwlAction::ExportLocalFile {
            collection, format, ..
        } => SwlAction::ExportLocalFile {
            id: new_id,
            collection: collection.clone(),
            format: *format,
        },
        SwlAction::DeleteRecord {
            collection,
            key_field,
            ..
        } => SwlAction::DeleteRecord {
            id: new_id,
            collection: collection.clone(),
            key_field: key_field.clone(),
        },
        SwlAction::ToggleRecordField {
            collection,
            key_field,
            field,
            ..
        } => SwlAction::ToggleRecordField {
            id: new_id,
            collection: collection.clone(),
            key_field: key_field.clone(),
            field: field.clone(),
        },
        SwlAction::IncrementField {
            collection,
            key_field,
            field,
            delta,
            ..
        } => SwlAction::IncrementField {
            id: new_id,
            collection: collection.clone(),
            key_field: key_field.clone(),
            field: field.clone(),
            delta: *delta,
        },
        SwlAction::SetStateValue {
            key, value_field, ..
        } => SwlAction::SetStateValue {
            id: new_id,
            key: key.clone(),
            value_field: value_field.clone(),
        },
        SwlAction::InvokePeripheral {
            interface,
            command,
            payload_json,
            target_state_key,
            ..
        } => SwlAction::InvokePeripheral {
            id: new_id,
            interface: interface.clone(),
            command: command.clone(),
            payload_json: payload_json.clone(),
            target_state_key: target_state_key.clone(),
        },
    }
}

struct SpliceRewriteCtx<'a> {
    src_ns: &'a str,
    donor_id: &'a str,
    host_accent_hex: Option<&'a str>,
    donor_actions: &'a BTreeMap<String, SwlAction>,
    used_node_ids: &'a mut HashSet<String>,
    used_action_ids: &'a mut HashSet<String>,
    remapped_actions: &'a mut BTreeMap<String, String>,
    added_actions: &'a mut Vec<SwlAction>,
    remapped_buttons: &'a mut BTreeMap<String, String>,
    added_node_ids: &'a mut Vec<String>,
}

impl SpliceRewriteCtx<'_> {
    fn remap_node_id(&mut self, orig_id: &str) -> String {
        let new_id = allocate_prefixed_id(self.src_ns, orig_id, self.used_node_ids);
        self.added_node_ids.push(new_id.clone());
        new_id
    }

    fn remap_action_id(&mut self, orig_action_id: &str) -> Result<String, FormalConformanceError> {
        if let Some(existing) = self.remapped_actions.get(orig_action_id) {
            return Ok(existing.clone());
        }
        let donor_action = self.donor_actions.get(orig_action_id).ok_or_else(|| {
            FormalConformanceError::DanglingDonorAction {
                donor_id: self.donor_id.to_string(),
                action_id: orig_action_id.to_string(),
            }
        })?;
        let new_action_id = allocate_prefixed_id(self.src_ns, orig_action_id, self.used_action_ids);
        self.added_actions
            .push(clone_action_with_id(donor_action, new_action_id.clone()));
        self.remapped_actions
            .insert(orig_action_id.to_string(), new_action_id.clone());
        Ok(new_action_id)
    }

    fn rewrite_node(&mut self, node: &UiNode) -> Result<UiNode, FormalConformanceError> {
        let new_id = self.remap_node_id(node.id());
        let rewritten = match node {
            UiNode::VStack {
                spacing, children, ..
            } => UiNode::VStack {
                id: new_id,
                spacing: *spacing,
                children: children
                    .iter()
                    .map(|c| self.rewrite_node(c))
                    .collect::<Result<Vec<_>, _>>()?,
            },
            UiNode::HStack {
                spacing,
                wrap_on_compact,
                children,
                ..
            } => UiNode::HStack {
                id: new_id,
                spacing: *spacing,
                wrap_on_compact: *wrap_on_compact,
                children: children
                    .iter()
                    .map(|c| self.rewrite_node(c))
                    .collect::<Result<Vec<_>, _>>()?,
            },
            UiNode::Grid {
                columns,
                min_item_width,
                spacing,
                spans,
                children,
                ..
            } => UiNode::Grid {
                id: new_id,
                columns: *columns,
                min_item_width: *min_item_width,
                spacing: *spacing,
                spans: spans.clone(),
                children: children
                    .iter()
                    .map(|c| self.rewrite_node(c))
                    .collect::<Result<Vec<_>, _>>()?,
            },
            UiNode::Card {
                title,
                subtitle,
                children,
                ..
            } => UiNode::Card {
                id: new_id,
                title: title.clone(),
                subtitle: subtitle.clone(),
                children: children
                    .iter()
                    .map(|c| self.rewrite_node(c))
                    .collect::<Result<Vec<_>, _>>()?,
            },
            UiNode::Text { content, style, .. } => UiNode::Text {
                id: new_id,
                content: content.clone(),
                style: style.clone(),
            },
            UiNode::Markdown { content, .. } => UiNode::Markdown {
                id: new_id,
                content: content.clone(),
            },
            UiNode::Metric {
                label,
                value_key,
                unit,
                trend_key,
                ..
            } => UiNode::Metric {
                id: new_id,
                label: label.clone(),
                value_key: value_key.clone(),
                unit: unit.clone(),
                trend_key: trend_key.clone(),
            },
            UiNode::LineChart {
                title,
                series_key,
                x_field,
                y_field,
                max_points,
                ..
            } => UiNode::LineChart {
                id: new_id,
                title: title.clone(),
                series_key: series_key.clone(),
                x_field: x_field.clone(),
                y_field: y_field.clone(),
                max_points: *max_points,
            },
            UiNode::List {
                title,
                collection_key,
                item_template,
                ..
            } => UiNode::List {
                id: new_id,
                title: title.clone(),
                collection_key: collection_key.clone(),
                item_template: Box::new(self.rewrite_node(item_template)?),
            },
            UiNode::Table {
                title,
                collection_key,
                columns,
                ..
            } => UiNode::Table {
                id: new_id,
                title: title.clone(),
                collection_key: collection_key.clone(),
                columns: columns.clone(),
            },
            UiNode::Form {
                title,
                submit_action_id,
                children,
                ..
            } => {
                let mapped_submit = self.remap_action_id(submit_action_id)?;
                UiNode::Form {
                    id: new_id,
                    title: title.clone(),
                    submit_action_id: mapped_submit,
                    children: children
                        .iter()
                        .map(|c| self.rewrite_node(c))
                        .collect::<Result<Vec<_>, _>>()?,
                }
            }
            UiNode::TextInput {
                field_key,
                label,
                placeholder,
                multiline,
                ..
            } => UiNode::TextInput {
                id: new_id,
                field_key: field_key.clone(),
                label: label.clone(),
                placeholder: placeholder.clone(),
                multiline: *multiline,
            },
            UiNode::Toggle {
                field_key,
                label,
                default_value,
                ..
            } => UiNode::Toggle {
                id: new_id,
                field_key: field_key.clone(),
                label: label.clone(),
                default_value: *default_value,
            },
            UiNode::Button {
                id: orig_id,
                label,
                action_id,
                style,
            } => {
                self.remapped_buttons
                    .insert(orig_id.clone(), new_id.clone());
                let mapped_action = self.remap_action_id(action_id)?;
                UiNode::Button {
                    id: new_id,
                    label: label.clone(),
                    action_id: mapped_action,
                    style: style.clone(),
                }
            }
            UiNode::Timer {
                label,
                duration_seconds,
                on_complete_action_id,
                ..
            } => {
                let mapped_complete = match on_complete_action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                UiNode::Timer {
                    id: new_id,
                    label: label.clone(),
                    duration_seconds: *duration_seconds,
                    on_complete_action_id: mapped_complete,
                }
            }
            UiNode::VoicePromptButton {
                id: orig_id,
                label,
                prompt_hint,
                action_id,
            } => {
                self.remapped_buttons
                    .insert(orig_id.clone(), new_id.clone());
                let mapped_action = self.remap_action_id(action_id)?;
                UiNode::VoicePromptButton {
                    id: new_id,
                    label: label.clone(),
                    prompt_hint: prompt_hint.clone(),
                    action_id: mapped_action,
                }
            }
            UiNode::TabGroup {
                tabs,
                active_tab_id,
                ..
            } => {
                let mut tab_id_map = BTreeMap::new();
                let mut new_tabs = Vec::with_capacity(tabs.len());
                for tab in tabs {
                    let mapped_tab_id = self.remap_node_id(&tab.id);
                    tab_id_map.insert(tab.id.clone(), mapped_tab_id.clone());
                    new_tabs.push(TabItem {
                        id: mapped_tab_id,
                        title: tab.title.clone(),
                        icon: tab.icon.clone(),
                        content: Box::new(self.rewrite_node(&tab.content)?),
                    });
                }
                let mapped_active = active_tab_id
                    .as_ref()
                    .and_then(|aid| tab_id_map.get(aid).cloned())
                    .or_else(|| new_tabs.first().map(|t| t.id.clone()));
                UiNode::TabGroup {
                    id: new_id,
                    tabs: new_tabs,
                    active_tab_id: mapped_active,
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
                let mapped_action = match action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                UiNode::Slider {
                    id: new_id,
                    label: label.clone(),
                    field: field.clone(),
                    min: *min,
                    max: *max,
                    step: *step,
                    value: *value,
                    unit: unit.clone(),
                    action_id: mapped_action,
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
                let harmonized_accent = if accent_hex.is_some() {
                    self.host_accent_hex
                        .map(ToString::to_string)
                        .or_else(|| accent_hex.clone())
                } else {
                    None
                };
                UiNode::ProgressBar {
                    id: new_id,
                    label: label.clone(),
                    value_key: value_key.clone(),
                    goal: *goal,
                    unit: unit.clone(),
                    accent_hex: harmonized_accent,
                }
            }
            UiNode::BarChart {
                title,
                collection,
                x_field,
                y_field,
                max_bars,
                ..
            } => UiNode::BarChart {
                id: new_id,
                title: title.clone(),
                collection: collection.clone(),
                x_field: x_field.clone(),
                y_field: y_field.clone(),
                max_bars: *max_bars,
            },
            UiNode::Checklist {
                title,
                collection,
                label_field,
                checked_field,
                toggle_action_id,
                add_action_id,
                ..
            } => {
                let mapped_toggle = self.remap_action_id(toggle_action_id)?;
                let mapped_add = match add_action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                UiNode::Checklist {
                    id: new_id,
                    title: title.clone(),
                    collection: collection.clone(),
                    label_field: label_field.clone(),
                    checked_field: checked_field.clone(),
                    toggle_action_id: mapped_toggle,
                    add_action_id: mapped_add,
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
            } => UiNode::NumberInput {
                id: new_id,
                label: label.clone(),
                field: field.clone(),
                placeholder: placeholder.clone(),
                min: *min,
                max: *max,
                step: *step,
                unit: unit.clone(),
            },
            UiNode::SegmentedControl {
                label,
                field,
                options,
                selected,
                action_id,
                ..
            } => {
                let mapped_action = match action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                UiNode::SegmentedControl {
                    id: new_id,
                    label: label.clone(),
                    field: field.clone(),
                    options: options.clone(),
                    selected: selected.clone(),
                    action_id: mapped_action,
                }
            }
            UiNode::DatePicker {
                label,
                field,
                include_time,
                ..
            } => UiNode::DatePicker {
                id: new_id,
                label: label.clone(),
                field: field.clone(),
                include_time: *include_time,
            },
            UiNode::SearchBar {
                placeholder,
                target_collection,
                filter_fields,
                ..
            } => UiNode::SearchBar {
                id: new_id,
                placeholder: placeholder.clone(),
                target_collection: target_collection.clone(),
                filter_fields: filter_fields.clone(),
            },
            UiNode::SuggestionChips {
                title,
                source_key,
                max_chips,
                action_id,
                ..
            } => {
                let mapped_action = match action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                UiNode::SuggestionChips {
                    id: new_id,
                    title: title.clone(),
                    source_key: source_key.clone(),
                    max_chips: *max_chips,
                    action_id: mapped_action,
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
                let mapped_move = match move_action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                let mapped_add = match add_action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                UiNode::KanbanBoard {
                    id: new_id,
                    title: title.clone(),
                    collection: collection.clone(),
                    title_field: title_field.clone(),
                    status_field: status_field.clone(),
                    columns: columns.clone(),
                    move_action_id: mapped_move,
                    add_action_id: mapped_add,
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
                let mapped_review = match review_action_id {
                    Some(aid) => Some(self.remap_action_id(aid)?),
                    None => None,
                };
                UiNode::FlashcardDeck {
                    id: new_id,
                    title: title.clone(),
                    collection: collection.clone(),
                    front_field: front_field.clone(),
                    back_field: back_field.clone(),
                    stability_field: stability_field.clone(),
                    difficulty_field: difficulty_field.clone(),
                    due_field: due_field.clone(),
                    review_action_id: mapped_review,
                }
            }
        };
        Ok(rewritten)
    }
}

/// Gear 3 cross-app gene-splicer (`SC5`): splice semantic `slot` from `donor` archetype into `host`.
///
/// Guarantees every invariant proved in `SemanticCompressionBounds.lean` (`SC5`):
/// - Disjoint namespaces (`host.id != donor.id`) with every spliced node and action ID prefixed
///   by `splice_<src>_<id>`.
/// - Strict preservation of [`GuardrailCheck::ForbidNetworkEgress`] (fails closed if either
///   `host` or `donor` omits the zero-egress guardrail).
/// - Bounded UI tree depth (`<= MAX_GENE_SPLICE_DEPTH = 6`) and node count (`<= MAX_UI_NODE_COUNT`).
/// - Full referential integrity for spliced buttons, forms, timers, checklists, and actions,
///   verified via [`validate_micro_app_bundle`] under [`PrivacyMode::SovereignDeviceOnly`].
pub fn compose_archetype_slot(
    host: &MicroAppBundle,
    donor: &MicroAppBundle,
    slot: SemanticSlotName,
) -> Result<GeneSpliceReceipt, FormalConformanceError> {
    if host.id == donor.id {
        return Err(FormalConformanceError::SameArchetypeNamespace {
            archetype_id: host.id.clone(),
        });
    }
    if !bundle_forbids_network_egress(host) {
        return Err(FormalConformanceError::MissingZeroEgressGuardrail {
            role: "host",
            archetype_id: host.id.clone(),
        });
    }
    if !bundle_forbids_network_egress(donor) {
        return Err(FormalConformanceError::MissingZeroEgressGuardrail {
            role: "donor",
            archetype_id: donor.id.clone(),
        });
    }

    let donor_slot_node = find_slot_node(&donor.ui_tree, slot).ok_or_else(|| {
        FormalConformanceError::SlotNotFound {
            donor_id: donor.id.clone(),
            slot: slot.as_str(),
        }
    })?;

    let (host_nodes, host_depth) = measure_ui_tree(&host.ui_tree);
    let (slot_nodes, slot_depth) = measure_ui_tree(donor_slot_node);
    let root_is_vstack = matches!(host.ui_tree, UiNode::VStack { .. });
    let projected_depth = if root_is_vstack {
        host_depth.max(1 + slot_depth)
    } else {
        (1 + host_depth).max(1 + slot_depth)
    };
    if projected_depth > MAX_GENE_SPLICE_DEPTH {
        return Err(FormalConformanceError::DepthBoundExceeded {
            depth: projected_depth,
            max: MAX_GENE_SPLICE_DEPTH,
        });
    }
    let projected_nodes = host_nodes + slot_nodes + usize::from(!root_is_vstack);
    if projected_nodes > MAX_UI_NODE_COUNT {
        return Err(FormalConformanceError::NodeCountBoundExceeded {
            count: projected_nodes,
            max: MAX_UI_NODE_COUNT,
        });
    }

    let mut spliced = host.clone();
    spliced.version = host.version.saturating_add(1);

    let mut used_node_ids = HashSet::new();
    collect_bundle_node_ids(&spliced.ui_tree, &mut used_node_ids);

    let mut used_action_ids: HashSet<String> = spliced
        .swl_workflow
        .actions
        .iter()
        .map(|a| a.id().to_string())
        .collect();

    let donor_actions: BTreeMap<String, SwlAction> = donor
        .swl_workflow
        .actions
        .iter()
        .map(|a| (a.id().to_string(), a.clone()))
        .collect();

    let src_ns = sanitize_splice_namespace(&donor.id);
    let mut remapped_actions = BTreeMap::new();
    let mut added_actions = Vec::new();
    let mut remapped_buttons = BTreeMap::new();
    let mut added_node_ids = Vec::new();

    let spliced_slot_node = {
        let mut ctx = SpliceRewriteCtx {
            src_ns: &src_ns,
            donor_id: &donor.id,
            host_accent_hex: spliced.accent_hex.as_deref(),
            donor_actions: &donor_actions,
            used_node_ids: &mut used_node_ids,
            used_action_ids: &mut used_action_ids,
            remapped_actions: &mut remapped_actions,
            added_actions: &mut added_actions,
            remapped_buttons: &mut remapped_buttons,
            added_node_ids: &mut added_node_ids,
        };
        let node = ctx.rewrite_node(donor_slot_node)?;

        // Carry over ButtonTap triggers targeting any spliced button using remapped IDs.
        for trigger in &donor.swl_workflow.triggers {
            if let SwlTrigger::ButtonTap {
                button_id,
                action_id,
            } = trigger
            {
                if let Some(new_button_id) = ctx.remapped_buttons.get(button_id).cloned() {
                    let new_action_id = ctx.remap_action_id(action_id)?;
                    spliced.swl_workflow.triggers.push(SwlTrigger::ButtonTap {
                        button_id: new_button_id,
                        action_id: new_action_id,
                    });
                }
            }
        }
        node
    };

    let spliced_root_node_id = spliced_slot_node.id().to_string();
    spliced.swl_workflow.actions.extend(added_actions);

    match &mut spliced.ui_tree {
        UiNode::VStack { children, .. } => {
            // Insert before bottom CTA bar when present so footer remains anchored at the bottom.
            if let Some(cta_idx) = children
                .iter()
                .position(|c| c.id() == SemanticSlotName::BottomCta.node_id())
            {
                children.insert(cta_idx, spliced_slot_node);
            } else {
                children.push(spliced_slot_node);
            }
        }
        other => {
            let prev_root = other.clone();
            let root_id = allocate_prefixed_id(&src_ns, "root", &mut used_node_ids);
            *other = UiNode::VStack {
                id: root_id,
                spacing: Some(12),
                children: vec![prev_root, spliced_slot_node],
            };
        }
    }

    validate_micro_app_bundle(&spliced, PrivacyMode::SovereignDeviceOnly)?;

    let (total_nodes, tree_depth) = measure_ui_tree(&spliced.ui_tree);
    let forbid_network_egress = bundle_forbids_network_egress(&spliced);

    Ok(GeneSpliceReceipt {
        bundle: spliced,
        host_archetype_id: host.id.clone(),
        donor_archetype_id: donor.id.clone(),
        spliced_slot: slot,
        spliced_root_node_id,
        spliced_node_ids: added_node_ids,
        forbid_network_egress,
        tree_depth,
        total_nodes,
    })
}

// ============================================================================
// 3. Discrete UI Layout Geometry & Fixed-Point WCAG 2.1 Solver (`UL1`–`UL4`)
// ============================================================================

/// Exact integer logical-point/dp bounding rectangle (`UiLayoutAndContrast.Rect` in Lean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiscreteRect {
    /// Left-edge X coordinate.
    pub x: u32,
    /// Top-edge Y coordinate.
    pub y: u32,
    /// Bounding-box width.
    pub w: u32,
    /// Bounding-box height.
    pub h: u32,
}

/// Concrete discrete viewport metrics matching `UiLayoutAndContrast.ViewportSpec` in Lean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiscreteViewportSpec {
    /// Target UI platform (`Ios`, `Android`, or `Web`).
    pub platform: ViewportPlatform,
    /// Full viewport logical width (`pt`/`dp`/`px`).
    pub width: u32,
    /// Full viewport logical height (`pt`/`dp`/`px`).
    pub height: u32,
    /// Top safe-area inset.
    pub safe_top: u32,
    /// Bottom safe-area inset.
    pub safe_bottom: u32,
    /// Leading horizontal safe-area inset.
    pub safe_lead: u32,
    /// Trailing horizontal safe-area inset.
    pub safe_trail: u32,
    /// Dynamic Type / font scale percentage (`100` = `1.0x`, `200` = `2.0x`).
    pub font_scale_pct: u32,
    /// Right-to-Left layout flag.
    pub rtl: bool,
}

impl DiscreteViewportSpec {
    /// Convert a live [`CanonicalViewportProfile`] into its exact discrete specification.
    pub fn from_canonical_profile(profile: &CanonicalViewportProfile) -> Self {
        Self {
            platform: profile.platform,
            width: profile.width.round() as u32,
            height: profile.height.round() as u32,
            safe_top: profile.safe_area.top.round() as u32,
            safe_bottom: profile.safe_area.bottom.round() as u32,
            safe_lead: profile.safe_area.leading.round() as u32,
            safe_trail: profile.safe_area.trailing.round() as u32,
            font_scale_pct: (profile.font_scale * 100.0).round() as u32,
            rtl: profile.is_rtl,
        }
    }

    /// Usable horizontal span inside safe-area insets (`usableWidth` in Lean).
    pub const fn usable_width(self) -> u32 {
        self.width
            .saturating_sub(self.safe_lead)
            .saturating_sub(self.safe_trail)
    }

    /// Integer platform minimum touch-target edge (`44` iOS/Web, `48` Android).
    pub const fn min_touch_target(self) -> u32 {
        match self.platform {
            ViewportPlatform::Android => 48,
            ViewportPlatform::Ios | ViewportPlatform::Web => 44,
        }
    }
}

/// Responsive maximum grid column ceiling (`maxGridCols` in `formal/UiLayoutAndContrastBounds.lean`).
pub const fn max_grid_cols_for_viewport(vp: DiscreteViewportSpec) -> u32 {
    if vp.width < 390 {
        if vp.font_scale_pct >= 200 {
            1
        } else {
            2
        }
    } else if vp.width < 600 {
        2
    } else if vp.width < 840 {
        3
    } else {
        4
    }
}

/// Grid cell width for `cols` columns with `spacing` inside `vp` (`gridCellWidth` in Lean).
pub const fn grid_cell_width_for_viewport(
    vp: DiscreteViewportSpec,
    spacing: u32,
    cols: u32,
) -> u32 {
    if cols == 0 {
        return 0;
    }
    vp.usable_width()
        .saturating_sub(cols.saturating_sub(1).saturating_mul(spacing))
        / cols
}

/// Project a vertical stack of sibling children inside `vp`'s horizontal safe area (`projectVStack` in Lean).
pub fn project_vstack_rects(
    vp: DiscreteViewportSpec,
    start_y: u32,
    spacing: u32,
    heights: &[u32],
) -> Vec<DiscreteRect> {
    let min_t = vp.min_touch_target();
    let uw = vp.usable_width();
    let mut y = start_y;
    let mut out = Vec::with_capacity(heights.len());
    for &h0 in heights {
        let eff_h = h0.max(min_t);
        out.push(DiscreteRect {
            x: vp.safe_lead,
            y,
            w: uw,
            h: eff_h,
        });
        y = y.saturating_add(eff_h).saturating_add(spacing);
    }
    out
}

/// Project `count` responsive grid items inside `vp` (`projectResponsiveGrid` in Lean).
pub fn project_responsive_grid_rects(
    vp: DiscreteViewportSpec,
    start_y: u32,
    spacing: u32,
    requested_cols: u32,
    row_height: u32,
    count: u32,
) -> Vec<DiscreteRect> {
    let cols = requested_cols.min(max_grid_cols_for_viewport(vp)).max(1);
    let cell_w = grid_cell_width_for_viewport(vp, spacing, cols);
    let cell_h = row_height.max(vp.min_touch_target());
    let mut out = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let row = idx / cols;
        let col = idx % cols;
        out.push(DiscreteRect {
            x: vp.safe_lead + col * (cell_w + spacing),
            y: start_y + row * (cell_h + spacing),
            w: cell_w,
            h: cell_h,
        });
    }
    out
}

/// Mirror a rectangle horizontally across `vp`'s safe-area span (`mirrorRtl` in Lean, `UL2`).
pub const fn mirror_rtl_rect(vp: DiscreteViewportSpec, r: DiscreteRect) -> DiscreteRect {
    let span_sum = vp.safe_lead + (vp.width.saturating_sub(vp.safe_trail));
    DiscreteRect {
        x: span_sum.saturating_sub(r.x + r.w),
        y: r.y,
        w: r.w,
        h: r.h,
    }
}

/// Returns `true` iff two rectangles have zero positive-area intersection (`Disjoint` in Lean, `UL1`).
pub const fn rects_disjoint(r1: DiscreteRect, r2: DiscreteRect) -> bool {
    r1.x + r1.w <= r2.x || r2.x + r2.w <= r1.x || r1.y + r1.h <= r2.y || r2.y + r2.h <= r1.y
}

/// Returns `true` iff every distinct pair of rects in `rects` is disjoint (`PairwiseDisjoint` in Lean, `UL1`).
pub fn rects_pairwise_disjoint(rects: &[DiscreteRect]) -> bool {
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            if !rects_disjoint(rects[i], rects[j]) {
                return false;
            }
        }
    }
    true
}

/// Returns `true` iff `r` lies horizontally inside `[safe_lead, width - safe_trail]` (`InsideSafeArea` in Lean, `UL2`).
pub const fn rect_inside_safe_area(vp: DiscreteViewportSpec, r: DiscreteRect) -> bool {
    vp.safe_lead <= r.x && r.x + r.w <= vp.width.saturating_sub(vp.safe_trail)
}

/// Returns `true` iff `r` meets platform touch-target floors (`MeetsTouchTarget` in Lean, `UL3`).
pub const fn rect_meets_touch_target(vp: DiscreteViewportSpec, r: DiscreteRect) -> bool {
    let min_t = vp.min_touch_target();
    r.w >= min_t && r.h >= min_t
}

/// Quantized fixed-point WCAG 2.1 contrast result (`solvePaletteContrast` in Lean, `UL4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct QuantizedContrastResult {
    /// Scaled background luminance (`0..=10000`).
    pub bg_lum: u32,
    /// Clamped scaled foreground luminance (`0..=10000`).
    pub fg_lum: u32,
    /// Required scaled contrast floor (`450` = 4.50:1 AA, `700` = 7.00:1 AAA).
    pub floor_scaled: u32,
    /// Whether `contrast_ok_scaled(bg_lum, fg_lum, floor_scaled)` holds.
    pub passed: bool,
}

/// Exact integer WCAG 2.1 contrast check over scaled luminances `0..=10000` (`contrastOkScaled` in Lean).
pub const fn contrast_ok_scaled(l1: u32, l2: u32, floor_scaled: u32) -> bool {
    let hi = if l1 >= l2 { l1 } else { l2 };
    let lo = if l1 <= l2 { l1 } else { l2 };
    100u64 * (hi as u64 + 500) >= (floor_scaled as u64) * (lo as u64 + 500)
}

const fn palette_seed_lum(palette: PalettePreset) -> u32 {
    match palette {
        PalettePreset::MidnightEmerald => 3400,
        PalettePreset::WarmPaper => 1400,
        PalettePreset::TactilePlay => 2800,
        PalettePreset::SwissFinance => 1600,
        PalettePreset::CalmTimeline => 3100,
        PalettePreset::BrutalistInk => 2500,
        PalettePreset::OledFocus => 3800,
        PalettePreset::SolarAmber => 3600,
        PalettePreset::HighLegibility => 5800,
        PalettePreset::MaterialYouSeed => 3000,
        PalettePreset::NordicFrost => 1500,
        PalettePreset::MatchaStudio => 2900,
        PalettePreset::TerracottaClay => 1450,
        PalettePreset::DieterIndustrial => 3500,
        PalettePreset::CyberAcid => 5400,
        PalettePreset::EinkMonochrome => 450,
    }
}

fn effective_bg_lum(theme: LayoutAuditTheme, tune: &ColorTuneOp) -> u32 {
    match theme {
        LayoutAuditTheme::Light => {
            if matches!(tune, ColorTuneOp::WarmPaper) {
                9350
            } else {
                9085
            }
        }
        LayoutAuditTheme::Dark => {
            if matches!(tune, ColorTuneOp::OledBlack) {
                0
            } else {
                110
            }
        }
        LayoutAuditTheme::NightRecovery => {
            if matches!(tune, ColorTuneOp::OledBlack) {
                0
            } else {
                91
            }
        }
        LayoutAuditTheme::HcA11y => 61,
    }
}

fn required_contrast_floor(theme: LayoutAuditTheme, tune: &ColorTuneOp) -> u32 {
    if matches!(theme, LayoutAuditTheme::HcA11y) || matches!(tune, ColorTuneOp::ContrastAaa) {
        700
    } else {
        450
    }
}

fn apply_tune_delta(seed_lum: u32, tune: &ColorTuneOp) -> u32 {
    match tune {
        ColorTuneOp::Warmer => (seed_lum + 150).min(10_000),
        ColorTuneOp::Cooler => seed_lum.saturating_sub(120),
        ColorTuneOp::Darker => seed_lum.saturating_sub(700),
        ColorTuneOp::Lighter => (seed_lum + 700).min(10_000),
        ColorTuneOp::Calmer => seed_lum.saturating_sub(200),
        ColorTuneOp::Vivid => (seed_lum + 350).min(10_000),
        ColorTuneOp::OledBlack => (seed_lum + 400).min(10_000),
        ColorTuneOp::WarmPaper => seed_lum.saturating_sub(500),
        ColorTuneOp::ContrastAa
        | ColorTuneOp::ContrastAaa
        | ColorTuneOp::MaterialYouSync
        | ColorTuneOp::CustomHex(_) => seed_lum,
    }
}

const fn clamp_fg_for_contrast(bg_lum: u32, seed_fg: u32, floor_scaled: u32) -> u32 {
    if bg_lum >= 5000 {
        let max_allowed = ((100 * (bg_lum + 500)) / floor_scaled).saturating_sub(500);
        if seed_fg <= max_allowed {
            seed_fg
        } else {
            max_allowed
        }
    } else {
        let min_required = (floor_scaled * (bg_lum + 500))
            .div_ceil(100)
            .saturating_sub(500);
        let raised = if seed_fg >= min_required {
            seed_fg
        } else {
            min_required
        };
        if raised <= 10_000 {
            raised
        } else {
            10_000
        }
    }
}

/// Complete quantized fixed-point WCAG 2.1 contrast solver (`solvePaletteContrast` in Lean, `UL4`).
pub fn solve_quantized_palette_contrast(
    palette: PalettePreset,
    theme: LayoutAuditTheme,
    tune: &ColorTuneOp,
) -> QuantizedContrastResult {
    let bg_lum = effective_bg_lum(theme, tune);
    let floor_scaled = required_contrast_floor(theme, tune);
    let seed_fg = apply_tune_delta(palette_seed_lum(palette), tune);
    let fg_lum = clamp_fg_for_contrast(bg_lum, seed_fg, floor_scaled);
    let passed = contrast_ok_scaled(bg_lum, fg_lum, floor_scaled);
    QuantizedContrastResult {
        bg_lum,
        fg_lum,
        floor_scaled,
        passed,
    }
}

// ============================================================================
// 4. Device Capability Honesty, LFM3 Auto-KV & Sovereign Bubble (`DH1`–`PS4`)
// ============================================================================

/// Honest device capability probe lattice matching `DeviceCapabilityHonesty.SupportStatus` in Lean (`DH1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HonestCapabilitySupport {
    /// Natively available on the target device group.
    Supported,
    /// Blocked by OS API / browser runtime floor (e.g., Android API < 31 or Web offline STT).
    UnavailableOsFloor,
    /// Hardware or OS capability does not exist on this device class.
    Unsupported,
    /// Hardware exists but requires explicit runtime OS permission before activation.
    PermissionRequired,
}

impl HonestCapabilitySupport {
    /// Canonical wire name matching `SupportStatus.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::UnavailableOsFloor => "unavailable_os_floor",
            Self::Unsupported => "unsupported",
            Self::PermissionRequired => "permission_required",
        }
    }
}

/// Honest capability binding outcome matching `DeviceCapabilityHonesty.FeatureBinding` in Lean (`DH1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "binding", rename_all = "snake_case")]
pub enum HonestFeatureBinding {
    /// Native hardware binding active.
    Active,
    /// Honestly degraded with non-empty fallback slug.
    DegradedFallback {
        /// Stable non-empty fallback identifier matching Lean `fallbackGuidance`.
        fallback_note: String,
    },
}

/// Canonical non-empty fallback guidance slug matching `fallbackGuidance` in Lean (`DH1`).
pub const fn fallback_guidance_slug(feature: DeviceSpecificFeature) -> &'static str {
    match feature {
        DeviceSpecificFeature::LiveActivityDynamicIsland => "in_app_pinned_timer_banner",
        DeviceSpecificFeature::CoreHaptics => "visual_pulse_or_os_vibration",
        DeviceSpecificFeature::AppleVisionOcr => "mlkit_ocr_or_manual_entry",
        DeviceSpecificFeature::CoreMotionBarometer => "manual_hpa_log_entry",
        DeviceSpecificFeature::ApplePencilProMotion => "touch_canvas_and_checklist_markup",
        DeviceSpecificFeature::SecureEnclavePq => "strongbox_or_software_pq_vault",
        DeviceSpecificFeature::MaterialYouDynamicColor => "closed_loop_oklch_palette_tokens",
        DeviceSpecificFeature::MlKitBarcodeOcr => "apple_vision_ocr_or_manual_entry",
        DeviceSpecificFeature::FoldableDualPane => "responsive_single_pane_vstack",
        DeviceSpecificFeature::HealthConnectBleGatt => "foreground_manual_biometric_log",
        DeviceSpecificFeature::NfcNdefTrigger => "local_qr_scan_or_quick_trigger",
        DeviceSpecificFeature::StrongBoxKeystore => "secure_enclave_or_software_pq_vault",
        DeviceSpecificFeature::OfflineSttVoice => "keyboard_quick_add_no_stt",
        DeviceSpecificFeature::WebGpuStudioGrid => "native_grid_or_wasm_simd_cpu",
        DeviceSpecificFeature::LocalEncryptedSwzip => "sandboxed_local_swzip_archive",
    }
}

/// Classify honest hardware/OS capability support across all 12 canonical device groups (`DH1`).
///
/// Directly delegates native support to [`device_group_supports_feature`] and refines OS-floor
/// blocks (`dg6_android_legacy_nongms`, `dg11_web_webgpu_128m`, `dg12_web_wasm_simd_cpu` for
/// [`DeviceSpecificFeature::OfflineSttVoice`]) into [`HonestCapabilitySupport::UnavailableOsFloor`].
pub fn device_capability_honest_status(
    device_group: &str,
    feature: DeviceSpecificFeature,
) -> HonestCapabilitySupport {
    if device_group_supports_feature(device_group, feature) {
        return HonestCapabilitySupport::Supported;
    }
    let dg = device_group.trim().to_ascii_lowercase();
    if feature == DeviceSpecificFeature::OfflineSttVoice
        && matches!(
            dg.as_str(),
            "dg6_android_legacy_nongms" | "dg11_web_webgpu_128m" | "dg12_web_wasm_simd_cpu"
        )
    {
        return HonestCapabilitySupport::UnavailableOsFloor;
    }
    HonestCapabilitySupport::Unsupported
}

/// Bind a [`DeviceSpecificFeature`] honestly onto `device_group` (`bindFeature` in Lean, `DH1`).
pub fn bind_honest_capability(
    device_group: &str,
    feature: DeviceSpecificFeature,
) -> HonestFeatureBinding {
    match device_capability_honest_status(device_group, feature) {
        HonestCapabilitySupport::Supported => HonestFeatureBinding::Active,
        HonestCapabilitySupport::UnavailableOsFloor
        | HonestCapabilitySupport::Unsupported
        | HonestCapabilitySupport::PermissionRequired => HonestFeatureBinding::DegradedFallback {
            fallback_note: fallback_guidance_slug(feature).to_string(),
        },
    }
}

/// Deterministic `LFM3-1.7B-GSQ` auto-KV precision selector across all 12 canonical device groups
/// (`autoLfm3Kv` in Lean, `DH2`), hardened through [`sanitize_lfm3_auto_kv_precision`].
///
/// Provably selects exclusively from `{GsqQ4_0, RotatedQ4_0, TurboQuantK3V2}` and NEVER
/// returns `Q8_0`, `F16`, or `F32`.
pub fn auto_lfm3_kv_precision_for_device_group(device_group: &str) -> KvPrecision {
    let raw = match device_group.trim().to_ascii_lowercase().as_str() {
        "dg1_iphone_pro_metal"
        | "dg3_ios_flagship_sme2"
        | "dg4_ios_pro_tablet_m5"
        | "dg7_android_flagship_vulkan"
        | "dg9_android_seeker_hsm"
        | "dg10_android_mediatek_dimensity" => KvPrecision::GsqQ4_0,
        "dg2_ios_mid_iphone" | "dg8_android_adreno840_guard" => KvPrecision::RotatedQ4_0,
        "dg5_android_floor_tablet"
        | "dg6_android_legacy_nongms"
        | "dg11_web_webgpu_128m"
        | "dg12_web_wasm_simd_cpu" => KvPrecision::TurboQuantK3V2,
        _ => KvPrecision::GsqQ4_0,
    };
    sanitize_lfm3_auto_kv_precision(raw)
}

/// Outbound or destructive actions guarded by the sovereign airlock (`BoundaryAction` in Lean, `PS2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BubbleBoundaryAction {
    /// Export an encrypted `.swzip` bundle across the bubble boundary.
    ExportSwzip,
    /// Delegate heavy workload to a verified private LAN node.
    PairedLanDelegate,
    /// Execute a destructive local vault wipe.
    DestructiveVaultWipe,
}

impl BubbleBoundaryAction {
    /// Canonical wire name matching `BoundaryAction.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExportSwzip => "export_swzip",
            Self::PairedLanDelegate => "paired_lan_delegate",
            Self::DestructiveVaultWipe => "destructive_vault_wipe",
        }
    }

    /// Parse a canonical boundary action wire name.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "export_swzip" => Some(Self::ExportSwzip),
            "paired_lan_delegate" => Some(Self::PairedLanDelegate),
            "destructive_vault_wipe" => Some(Self::DestructiveVaultWipe),
            _ => None,
        }
    }
}

/// Trust/provenance taint classification matching `InputTaint` in Lean (`PS2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BubbleInputTaint {
    /// Direct authenticated user gesture/command.
    TrustedUser,
    /// Text extracted from untrusted on-device camera/Vision OCR.
    UntrustedVisionOcr,
    /// Payload originating from an untrusted external file or feed.
    UntrustedExternalFile,
}

impl BubbleInputTaint {
    /// Canonical wire name matching `InputTaint.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TrustedUser => "trusted_user",
            Self::UntrustedVisionOcr => "untrusted_vision_ocr",
            Self::UntrustedExternalFile => "untrusted_external_file",
        }
    }

    /// Parse a canonical taint class wire name.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "trusted_user" => Some(Self::TrustedUser),
            "untrusted_vision_ocr" => Some(Self::UntrustedVisionOcr),
            "untrusted_external_file" => Some(Self::UntrustedExternalFile),
            _ => None,
        }
    }
}

/// Structured authorization request to cross the sovereign bubble boundary (`PS2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundaryCrossingRequest {
    /// Target boundary or destructive action.
    pub action: BubbleBoundaryAction,
    /// Explicit authenticated user confirmation received.
    pub explicit_user_consent: bool,
    /// DLP / secret-scan cleanliness check passed.
    pub dlp_clean: bool,
    /// Denied secret/credential paths excluded.
    pub denied_paths_excluded: bool,
    /// Payload encrypted (`.swzip`/PQ) or metadata-stripped.
    pub encrypted_or_stripped: bool,
    /// Provenance taint class of the triggering input.
    pub taint: BubbleInputTaint,
}

/// Sovereign airlock boundary gate matching `allowBoundaryCrossing` in Lean (`PS2`).
///
/// Returns `true` iff ALL 5 invariants hold simultaneously: explicit user consent, DLP
/// cleanliness, denied-path exclusion, encryption/stripping, AND `taint == TrustedUser`.
pub const fn allow_boundary_crossing(req: &BoundaryCrossingRequest) -> bool {
    req.explicit_user_consent
        && req.dlp_clean
        && req.denied_paths_excluded
        && req.encrypted_or_stripped
        && matches!(req.taint, BubbleInputTaint::TrustedUser)
}

/// Storage destination sink matching `StorageSink` in Lean (`PS4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SovereignStorageSink {
    /// Local post-quantum + AES-256-GCM encrypted device vault.
    PqEncryptedLocalVault,
    /// Ephemeral RAM-only burnable scratch buffer.
    EphemeralBurnableRam,
    /// External cloud server (strictly forbidden for sovereign personalization).
    ExternalCloud,
}

impl SovereignStorageSink {
    /// Canonical wire name matching `StorageSink.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PqEncryptedLocalVault => "pq_encrypted_local_vault",
            Self::EphemeralBurnableRam => "ephemeral_burnable_ram",
            Self::ExternalCloud => "external_cloud",
        }
    }
}

/// Every in-bubble studio operation (`InBubbleOp` in Lean, `PS1` & `PS4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InBubbleOperation {
    /// Recall one of the 100 local archetypes.
    RecallArchetype,
    /// Voice-sculpt UI surface locally.
    VoiceSculpt,
    /// Execute a 1-click JEPA next-step chip locally.
    ApplyOneClickChip,
    /// Execute Gear 3 cross-app gene splicing locally.
    GeneSplice,
    /// Run on-device Vision / ML Kit OCR.
    LocalVisionOcr,
    /// Run on-device offline speech-to-text.
    LocalOfflineStt,
    /// Run on-device FunctionGemma / LFM3 inference.
    LocalLlmInference,
    /// Persist a learned user preference into the local PQ vault.
    LearnPreference,
    /// Create an evolved local app branch in encrypted workspace SCM.
    CreateEvolvedBranch,
}

impl InBubbleOperation {
    /// All 9 in-bubble studio operations.
    pub const ALL: [Self; 9] = [
        Self::RecallArchetype,
        Self::VoiceSculpt,
        Self::ApplyOneClickChip,
        Self::GeneSplice,
        Self::LocalVisionOcr,
        Self::LocalOfflineStt,
        Self::LocalLlmInference,
        Self::LearnPreference,
        Self::CreateEvolvedBranch,
    ];
}

/// Runtime state of the sovereign on-device Private Singularity Bubble (`BubbleState` in Lean, `PS1`, `PS4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SovereignBubbleState {
    /// Active privacy posture (defaults to [`PrivacyMode::SovereignDeviceOnly`]).
    pub privacy_mode: PrivacyMode,
    /// Mandatory zero-egress guardrail flag.
    pub forbid_network_egress: bool,
    /// Cumulative ambient outbound egress bytes (`0` invariant under `SovereignDeviceOnly`).
    pub ambient_egress_bytes: u64,
    /// Destination storage sink for personalization/evolution writes.
    pub last_personalization_sink: SovereignStorageSink,
    /// Total count of executed in-bubble local operations.
    pub local_op_count: u64,
}

impl Default for SovereignBubbleState {
    fn default() -> Self {
        Self {
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
            forbid_network_egress: true,
            ambient_egress_bytes: 0,
            last_personalization_sink: SovereignStorageSink::PqEncryptedLocalVault,
            local_op_count: 0,
        }
    }
}

impl SovereignBubbleState {
    /// Execute one in-bubble operation strictly on-device (`0 B` ambient egress, local PQ sink).
    pub const fn exec_op(self, op: InBubbleOperation) -> Self {
        let sink = match op {
            InBubbleOperation::LearnPreference | InBubbleOperation::CreateEvolvedBranch => {
                SovereignStorageSink::PqEncryptedLocalVault
            }
            _ => self.last_personalization_sink,
        };
        Self {
            privacy_mode: self.privacy_mode,
            forbid_network_egress: self.forbid_network_egress,
            ambient_egress_bytes: self.ambient_egress_bytes,
            last_personalization_sink: sink,
            local_op_count: self.local_op_count + 1,
        }
    }
}

/// Persistent sovereign vault & preference snapshot (`PersistentMemory` in Lean, `PS3`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SovereignPersistentMemory {
    /// Persisted encrypted vault record IDs.
    pub vault_records: Vec<u64>,
    /// Persisted user preference signal IDs.
    pub pref_signals: Vec<u64>,
    /// Count of evolved local app branches.
    pub evolved_branches: usize,
}

/// Ephemeral operation executed inside a burnable RAM-only session (`BurnableOp` in Lean, `PS3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BurnableBubbleOp {
    /// Log a scratch record strictly in RAM.
    LogScratchRecord(u64),
    /// Record an ephemeral scratch preference strictly in RAM.
    LearnScratchPref(u64),
    /// Perform an ephemeral UI sculpt strictly in RAM.
    SculptScratch,
    /// Perform an ephemeral on-device Vision OCR scan strictly in RAM.
    VisionOcrScratch,
}

/// Ephemeral burnable session holding an immutable pre-session snapshot and RAM-only scratch
/// buffers discarded on [`Self::end_and_zeroize`] (`BurnableSession` in Lean, `PS3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurnableBubbleSession {
    frozen_persistent: SovereignPersistentMemory,
    scratch_records: Vec<u64>,
    scratch_prefs: Vec<u64>,
}

impl BurnableBubbleSession {
    /// Start an ephemeral burnable session freezing `persistent` read-only.
    pub fn start(persistent: SovereignPersistentMemory) -> Self {
        Self {
            frozen_persistent: persistent,
            scratch_records: Vec::new(),
            scratch_prefs: Vec::new(),
        }
    }

    /// Execute one ephemeral op inside RAM-only scratch storage without touching persistent state.
    pub fn step(&mut self, op: BurnableBubbleOp) {
        match op {
            BurnableBubbleOp::LogScratchRecord(v) => self.scratch_records.push(v),
            BurnableBubbleOp::LearnScratchPref(v) => self.scratch_prefs.push(v),
            BurnableBubbleOp::SculptScratch | BurnableBubbleOp::VisionOcrScratch => {}
        }
    }

    /// Run a sequence of ephemeral ops and discard all scratch state, returning bit-identical
    /// pre-session persistent memory (`PS3`).
    pub fn run_and_burn(
        persistent: SovereignPersistentMemory,
        ops: &[BurnableBubbleOp],
    ) -> SovereignPersistentMemory {
        let mut session = Self::start(persistent);
        for &op in ops {
            session.step(op);
        }
        session.end_and_zeroize()
    }

    /// Zeroize RAM-only scratch buffers and restore the untouched persistent snapshot (`endBurnable` in Lean).
    pub fn end_and_zeroize(mut self) -> SovereignPersistentMemory {
        self.scratch_records.fill(0);
        self.scratch_records.clear();
        self.scratch_prefs.fill(0);
        self.scratch_prefs.clear();
        self.frozen_persistent
    }
}

/// Personalization write event class matching `PersonalizationEvent` in Lean (`PS4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonalizationEvent {
    /// Learned local user preference.
    LearnedPreference,
    /// Local behavioral habit proposal.
    HabitProposal,
    /// Local evolved app workspace branch.
    EvolvedAppBranch,
}

impl PersonalizationEvent {
    /// Canonical wire name matching `PersonalizationEvent.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LearnedPreference => "learned_preference",
            Self::HabitProposal => "habit_proposal",
            Self::EvolvedAppBranch => "evolved_app_branch",
        }
    }

    /// Parse a canonical personalization event wire name.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "learned_preference" => Some(Self::LearnedPreference),
            "habit_proposal" => Some(Self::HabitProposal),
            "evolved_app_branch" => Some(Self::EvolvedAppBranch),
            _ => None,
        }
    }
}

/// Destination sink for every personalization write (`personalizationSink` in Lean, `PS4`).
///
/// Strictly routes to [`SovereignStorageSink::PqEncryptedLocalVault`], never `ExternalCloud`.
pub const fn personalization_storage_sink(event: PersonalizationEvent) -> SovereignStorageSink {
    match event {
        PersonalizationEvent::LearnedPreference
        | PersonalizationEvent::HabitProposal
        | PersonalizationEvent::EvolvedAppBranch => SovereignStorageSink::PqEncryptedLocalVault,
    }
}

// ============================================================================
// 5. 4-Gear Builder Self-Evolution FSM & 1-Click Chip Refresh (`BE1`–`BE5`)
// ============================================================================

/// All 12 states of the 4-Gear Selfware Mobile Builder Self-Evolution FSM
/// (`BuilderSelfEvolution.BuilderState` in `formal/BuilderSelfEvolutionBounds.lean`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuilderEvolutionState {
    /// Browsing the 100 proven canonical starter archetypes.
    Browsing100Proven,
    /// Local forked workspace awaiting first live commit.
    ForkedWorkspace,
    /// Live verified canvas (central hub of all 4 builder gears).
    LiveCanvas,
    /// Live OKLCH aesthetic & density tuning strip.
    TuningStrip,
    /// 1-click contextual JEPA next-step suggestion cascade.
    OneClickCascade,
    /// Gear 3 cross-app gene-splicing workbench.
    GeneSplicing,
    /// Gear 4 unbounded freeform voice vibecoding escape hatch.
    FreeformVibecode,
    /// Invisible Stage 1–3 headless verification oracle gate.
    VerifyingOracle,
    /// Bounded invisible auto-repair loop.
    AutoRepairing,
    /// Behavioral self-evolution proposal awaiting explicit user confirmation (`BE1`).
    ProposalPending,
    /// Side-by-side local branch comparison inside the sovereign bubble.
    BranchComparing,
    /// Clean snapshot rollback restoring the last verified live canvas.
    RollingBack,
}

impl BuilderEvolutionState {
    /// All 12 FSM states in canonical Lean order.
    pub const ALL: [Self; 12] = [
        Self::Browsing100Proven,
        Self::ForkedWorkspace,
        Self::LiveCanvas,
        Self::TuningStrip,
        Self::OneClickCascade,
        Self::GeneSplicing,
        Self::FreeformVibecode,
        Self::VerifyingOracle,
        Self::AutoRepairing,
        Self::ProposalPending,
        Self::BranchComparing,
        Self::RollingBack,
    ];

    /// All 5 primary interactive builder states covered by `BE5` (`IsInteractiveBuilderState`).
    pub const INTERACTIVE_STATES: [Self; 5] = [
        Self::Browsing100Proven,
        Self::LiveCanvas,
        Self::TuningStrip,
        Self::OneClickCascade,
        Self::BranchComparing,
    ];

    /// Canonical `snake_case` wire identifier matching `BuilderState.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Browsing100Proven => "browsing_100_proven",
            Self::ForkedWorkspace => "forked_workspace",
            Self::LiveCanvas => "live_canvas",
            Self::TuningStrip => "tuning_strip",
            Self::OneClickCascade => "one_click_cascade",
            Self::GeneSplicing => "gene_splicing",
            Self::FreeformVibecode => "freeform_vibecode",
            Self::VerifyingOracle => "verifying_oracle",
            Self::AutoRepairing => "auto_repairing",
            Self::ProposalPending => "proposal_pending",
            Self::BranchComparing => "branch_comparing",
            Self::RollingBack => "rolling_back",
        }
    }

    /// Parse a canonical builder state wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "browsing_100_proven" => Some(Self::Browsing100Proven),
            "forked_workspace" => Some(Self::ForkedWorkspace),
            "live_canvas" => Some(Self::LiveCanvas),
            "tuning_strip" => Some(Self::TuningStrip),
            "one_click_cascade" => Some(Self::OneClickCascade),
            "gene_splicing" => Some(Self::GeneSplicing),
            "freeform_vibecode" => Some(Self::FreeformVibecode),
            "verifying_oracle" => Some(Self::VerifyingOracle),
            "auto_repairing" => Some(Self::AutoRepairing),
            "proposal_pending" => Some(Self::ProposalPending),
            "branch_comparing" => Some(Self::BranchComparing),
            "rolling_back" => Some(Self::RollingBack),
            _ => None,
        }
    }

    /// Returns `true` iff this state is one of the 5 interactive builder states (`BE5`).
    pub const fn is_interactive(self) -> bool {
        matches!(
            self,
            Self::Browsing100Proven
                | Self::LiveCanvas
                | Self::TuningStrip
                | Self::OneClickCascade
                | Self::BranchComparing
        )
    }
}

/// All 18 events of the 4-Gear Builder Self-Evolution FSM
/// (`BuilderSelfEvolution.BuilderEvent` in `formal/BuilderSelfEvolutionBounds.lean`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuilderEvolutionEvent {
    /// Select one of the 100 proven starter archetypes.
    SelectStarter,
    /// Fork an app into an isolated local workspace.
    ForkApp,
    /// Tap any UI object and speak a direct sculpt command (`BE5`).
    TapObjectAndSpeak,
    /// Tap a 1-click contextual JEPA next-step suggestion chip.
    ClickNextStepChip,
    /// Open the live OKLCH aesthetic/density tuning strip.
    OpenLiveTuner,
    /// Enter Gear 3 cross-app gene splicing.
    SpliceArchetype,
    /// Enter Gear 4 unbounded freeform voice vibecoding (`BE5`).
    FreeformVoiceVibecode,
    /// Passive local usage/habit signal proposing a behavioral evolution (`BE1`).
    UsageSignal,
    /// Explicit user confirmation of a pending behavioral proposal (`BE1`).
    UserConfirmProposal,
    /// Explicit user dismissal of a pending behavioral proposal (`BE1`).
    UserDismissProposal,
    /// All 3 verification oracle stages passed (`BE3`).
    OraclePassAll3,
    /// At least one verification oracle stage failed (`BE3`).
    OracleFail,
    /// Execute one bounded invisible auto-repair attempt (`BE3`).
    RepairStep,
    /// Auto-repair fuel exhausted; roll back cleanly (`BE3`).
    RepairExhausted,
    /// Create a local branch for side-by-side comparison.
    CreateBranch,
    /// Switch active live canvas to the compared branch.
    SwitchBranch,
    /// Undo or roll back cleanly to the last verified snapshot (`BE4`).
    UndoRollback,
    /// Commit staged changes toward live canvas or oracle verification.
    CommitLive,
}

impl BuilderEvolutionEvent {
    /// All 18 FSM events in canonical Lean order.
    pub const ALL: [Self; 18] = [
        Self::SelectStarter,
        Self::ForkApp,
        Self::TapObjectAndSpeak,
        Self::ClickNextStepChip,
        Self::OpenLiveTuner,
        Self::SpliceArchetype,
        Self::FreeformVoiceVibecode,
        Self::UsageSignal,
        Self::UserConfirmProposal,
        Self::UserDismissProposal,
        Self::OraclePassAll3,
        Self::OracleFail,
        Self::RepairStep,
        Self::RepairExhausted,
        Self::CreateBranch,
        Self::SwitchBranch,
        Self::UndoRollback,
        Self::CommitLive,
    ];

    /// Canonical `snake_case` wire identifier matching `BuilderEvent.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelectStarter => "select_starter",
            Self::ForkApp => "fork_app",
            Self::TapObjectAndSpeak => "tap_object_and_speak",
            Self::ClickNextStepChip => "click_next_step_chip",
            Self::OpenLiveTuner => "open_live_tuner",
            Self::SpliceArchetype => "splice_archetype",
            Self::FreeformVoiceVibecode => "freeform_voice_vibecode",
            Self::UsageSignal => "usage_signal",
            Self::UserConfirmProposal => "user_confirm_proposal",
            Self::UserDismissProposal => "user_dismiss_proposal",
            Self::OraclePassAll3 => "oracle_pass_all_3",
            Self::OracleFail => "oracle_fail",
            Self::RepairStep => "repair_step",
            Self::RepairExhausted => "repair_exhausted",
            Self::CreateBranch => "create_branch",
            Self::SwitchBranch => "switch_branch",
            Self::UndoRollback => "undo_rollback",
            Self::CommitLive => "commit_live",
        }
    }

    /// Parse a canonical builder event wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "select_starter" => Some(Self::SelectStarter),
            "fork_app" => Some(Self::ForkApp),
            "tap_object_and_speak" => Some(Self::TapObjectAndSpeak),
            "click_next_step_chip" => Some(Self::ClickNextStepChip),
            "open_live_tuner" => Some(Self::OpenLiveTuner),
            "splice_archetype" => Some(Self::SpliceArchetype),
            "freeform_voice_vibecode" => Some(Self::FreeformVoiceVibecode),
            "usage_signal" => Some(Self::UsageSignal),
            "user_confirm_proposal" => Some(Self::UserConfirmProposal),
            "user_dismiss_proposal" => Some(Self::UserDismissProposal),
            "oracle_pass_all_3" => Some(Self::OraclePassAll3),
            "oracle_fail" => Some(Self::OracleFail),
            "repair_step" => Some(Self::RepairStep),
            "repair_exhausted" => Some(Self::RepairExhausted),
            "create_branch" => Some(Self::CreateBranch),
            "switch_branch" => Some(Self::SwitchBranch),
            "undo_rollback" => Some(Self::UndoRollback),
            "commit_live" => Some(Self::CommitLive),
            _ => None,
        }
    }
}

/// Deterministic 4-Gear builder self-evolution transition function
/// (`BuilderSelfEvolution.step` in `formal/BuilderSelfEvolutionBounds.lean`).
///
/// Encodes all 47 verified transitions across 12 states × 18 events (`BE1`–`BE5`), returning
/// `None` for any disallowed transition.
pub const fn builder_evolution_step(
    state: BuilderEvolutionState,
    event: BuilderEvolutionEvent,
) -> Option<BuilderEvolutionState> {
    use BuilderEvolutionEvent as E;
    use BuilderEvolutionState as S;
    match (state, event) {
        // Browsing the 100 proven starters
        (S::Browsing100Proven, E::SelectStarter) => Some(S::LiveCanvas),
        (S::Browsing100Proven, E::ForkApp) => Some(S::ForkedWorkspace),
        (S::Browsing100Proven, E::TapObjectAndSpeak) => Some(S::LiveCanvas),
        (S::Browsing100Proven, E::FreeformVoiceVibecode) => Some(S::FreeformVibecode),

        // Forked local workspace before first live commit
        (S::ForkedWorkspace, E::CommitLive) => Some(S::LiveCanvas),
        (S::ForkedWorkspace, E::TapObjectAndSpeak) => Some(S::LiveCanvas),
        (S::ForkedWorkspace, E::FreeformVoiceVibecode) => Some(S::FreeformVibecode),
        (S::ForkedWorkspace, E::UndoRollback) => Some(S::RollingBack),

        // Live verified canvas (hub of all 4 gears)
        (S::LiveCanvas, E::SelectStarter) => Some(S::Browsing100Proven),
        (S::LiveCanvas, E::ForkApp) => Some(S::ForkedWorkspace),
        (S::LiveCanvas, E::TapObjectAndSpeak) => Some(S::LiveCanvas),
        (S::LiveCanvas, E::ClickNextStepChip) => Some(S::OneClickCascade),
        (S::LiveCanvas, E::OpenLiveTuner) => Some(S::TuningStrip),
        (S::LiveCanvas, E::SpliceArchetype) => Some(S::GeneSplicing),
        (S::LiveCanvas, E::FreeformVoiceVibecode) => Some(S::FreeformVibecode),
        (S::LiveCanvas, E::UsageSignal) => Some(S::ProposalPending),
        (S::LiveCanvas, E::CreateBranch) => Some(S::BranchComparing),
        (S::LiveCanvas, E::UndoRollback) => Some(S::RollingBack),

        // Live aesthetic/density tuning strip
        (S::TuningStrip, E::TapObjectAndSpeak) => Some(S::LiveCanvas),
        (S::TuningStrip, E::FreeformVoiceVibecode) => Some(S::FreeformVibecode),
        (S::TuningStrip, E::CommitLive) => Some(S::LiveCanvas),
        (S::TuningStrip, E::UndoRollback) => Some(S::RollingBack),

        // 1-click contextual JEPA next-step cascade
        (S::OneClickCascade, E::TapObjectAndSpeak) => Some(S::LiveCanvas),
        (S::OneClickCascade, E::ClickNextStepChip) => Some(S::OneClickCascade),
        (S::OneClickCascade, E::FreeformVoiceVibecode) => Some(S::FreeformVibecode),
        (S::OneClickCascade, E::CommitLive) => Some(S::LiveCanvas),
        (S::OneClickCascade, E::UndoRollback) => Some(S::RollingBack),

        // Gear 3 cross-app gene splicing (must pass 3-stage oracle before live swap)
        (S::GeneSplicing, E::CommitLive) => Some(S::VerifyingOracle),
        (S::GeneSplicing, E::UndoRollback) => Some(S::RollingBack),

        // Gear 4 unbounded freeform voice vibecoding (always verified invisibly by oracle)
        (S::FreeformVibecode, E::CommitLive) => Some(S::VerifyingOracle),
        (S::FreeformVibecode, E::UndoRollback) => Some(S::RollingBack),

        // Invisible Stage 1–3 verification oracle
        (S::VerifyingOracle, E::OraclePassAll3) => Some(S::LiveCanvas),
        (S::VerifyingOracle, E::OracleFail) => Some(S::AutoRepairing),
        (S::VerifyingOracle, E::UndoRollback) => Some(S::RollingBack),

        // Bounded invisible auto-repair loop
        (S::AutoRepairing, E::RepairStep) => Some(S::VerifyingOracle),
        (S::AutoRepairing, E::RepairExhausted) => Some(S::RollingBack),
        (S::AutoRepairing, E::UndoRollback) => Some(S::RollingBack),

        // Behavioral self-evolution proposal awaiting explicit user confirmation
        (S::ProposalPending, E::UserConfirmProposal) => Some(S::VerifyingOracle),
        (S::ProposalPending, E::UserDismissProposal) => Some(S::LiveCanvas),
        (S::ProposalPending, E::UndoRollback) => Some(S::RollingBack),

        // Side-by-side branch comparison inside the sovereign bubble
        (S::BranchComparing, E::SwitchBranch) => Some(S::LiveCanvas),
        (S::BranchComparing, E::TapObjectAndSpeak) => Some(S::LiveCanvas),
        (S::BranchComparing, E::FreeformVoiceVibecode) => Some(S::FreeformVibecode),
        (S::BranchComparing, E::CommitLive) => Some(S::LiveCanvas),
        (S::BranchComparing, E::UndoRollback) => Some(S::RollingBack),

        // Clean snapshot rollback back to verified live canvas
        (S::RollingBack, E::CommitLive) => Some(S::LiveCanvas),
        (S::RollingBack, E::UndoRollback) => Some(S::LiveCanvas),

        _ => None,
    }
}

/// Stateful builder runtime pairing FSM state with live UI revision, pending proposal flag,
/// and sovereign vault record count (`BuilderRuntime` in Lean, `BE1`, `BE4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderEvolutionRuntime {
    /// Active FSM state.
    pub fsm: BuilderEvolutionState,
    /// Monotonic verified live canvas revision.
    pub live_version: u64,
    /// Whether an unconfirmed behavioral proposal is awaiting explicit user approval (`BE1`).
    pub has_pending_proposal: bool,
    /// Sovereign encrypted vault record count (strictly preserved across all transitions, `BE4`).
    pub vault_records: usize,
}

impl Default for BuilderEvolutionRuntime {
    fn default() -> Self {
        Self {
            fsm: BuilderEvolutionState::LiveCanvas,
            live_version: 1,
            has_pending_proposal: false,
            vault_records: 0,
        }
    }
}

impl BuilderEvolutionRuntime {
    /// Advance builder runtime on a valid event; invalid events leave state unchanged (`stepRuntime` in Lean).
    pub const fn step(self, event: BuilderEvolutionEvent) -> Self {
        let Some(next_fsm) = builder_evolution_step(self.fsm, event) else {
            return self;
        };
        match (self.fsm, event) {
            (BuilderEvolutionState::LiveCanvas, BuilderEvolutionEvent::UsageSignal) => Self {
                fsm: next_fsm,
                has_pending_proposal: true,
                ..self
            },
            (
                BuilderEvolutionState::ProposalPending,
                BuilderEvolutionEvent::UserConfirmProposal
                | BuilderEvolutionEvent::UserDismissProposal,
            ) => Self {
                fsm: next_fsm,
                has_pending_proposal: false,
                ..self
            },
            (BuilderEvolutionState::VerifyingOracle, BuilderEvolutionEvent::OraclePassAll3)
            | (BuilderEvolutionState::LiveCanvas, BuilderEvolutionEvent::TapObjectAndSpeak)
            | (BuilderEvolutionState::TuningStrip, BuilderEvolutionEvent::CommitLive)
            | (BuilderEvolutionState::OneClickCascade, BuilderEvolutionEvent::CommitLive) => Self {
                fsm: next_fsm,
                live_version: self.live_version + 1,
                ..self
            },
            _ => Self {
                fsm: next_fsm,
                ..self
            },
        }
    }
}

/// Results of the 3 mandatory verification oracle stages (`OracleStages` in Lean, `BE3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OracleStageOutcome {
    /// Stage 1: Schema, references, bounds, and `SovereignDeviceOnly` security validation.
    pub stage1_schema_ok: bool,
    /// Stage 2: WCAG 2.1 contrast and HIG/M3 static audit across all 4 canonical themes.
    pub stage2_wcag_ok: bool,
    /// Stage 3: Headless 5-viewport geometry audit (non-overlap, safe area, touch floors, RTL).
    pub stage3_geometry_ok: bool,
}

impl OracleStageOutcome {
    /// Project a live [`FullUiValidationOracleReport`] into its 3-stage boolean gate tuple.
    pub const fn from_oracle_report(report: &FullUiValidationOracleReport) -> Self {
        Self {
            stage1_schema_ok: report.stage1_schema_ok,
            stage2_wcag_ok: report.stage2_wcag_ok,
            stage3_geometry_ok: report.stage3_geometry_ok,
        }
    }
}

/// Deterministic 3-stage oracle routing from `VerifyingOracle` (`oracleDecide` in Lean, `BE3`).
///
/// Transitions to [`BuilderEvolutionState::LiveCanvas`] iff ALL 3 stages pass; otherwise routes
/// strictly to [`BuilderEvolutionState::AutoRepairing`] while `repair_fuel > 0` or
/// [`BuilderEvolutionState::RollingBack`] when `repair_fuel == 0`.
pub const fn decide_oracle_transition(
    stages: OracleStageOutcome,
    repair_fuel: usize,
) -> BuilderEvolutionState {
    if stages.stage1_schema_ok && stages.stage2_wcag_ok && stages.stage3_geometry_ok {
        BuilderEvolutionState::LiveCanvas
    } else if repair_fuel > 0 {
        BuilderEvolutionState::AutoRepairing
    } else {
        BuilderEvolutionState::RollingBack
    }
}

/// Bounded invisible self-repair loop matching `repairLoop` in Lean (`BE3`).
///
/// Guaranteed to terminate in at most `attempts + fuel` total attempts.
pub fn bounded_repair_loop<F>(mut passes_oracle: F, mut fuel: usize, mut attempts: usize) -> usize
where
    F: FnMut(usize) -> bool,
{
    while fuel > 0 {
        attempts += 1;
        fuel -= 1;
        if passes_oracle(attempts) {
            return attempts;
        }
    }
    attempts
}

/// All 4 orthogonal 1-click JEPA next-step suggestion pillars (`ChipPillar` in Lean, `BE2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NextStepChipPillar {
    /// OKLCH palette / typography / contrast refinement pillar.
    Aesthetic,
    /// Domain-aware missing widget / layout pillar.
    AddObject,
    /// Honest device-specific hardware/OS capability pillar.
    DeviceFeature,
    /// Offline CSV / encrypted `.swzip` / a11y lock pillar.
    ShareLock,
}

impl NextStepChipPillar {
    /// All 4 orthogonal pillars in canonical order.
    pub const ALL: [Self; 4] = [
        Self::Aesthetic,
        Self::AddObject,
        Self::DeviceFeature,
        Self::ShareLock,
    ];

    /// Canonical `snake_case` wire identifier matching `ChipPillar.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aesthetic => "aesthetic",
            Self::AddObject => "add_object",
            Self::DeviceFeature => "device_feature",
            Self::ShareLock => "share_lock",
        }
    }

    /// Parse a canonical pillar wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "aesthetic" => Some(Self::Aesthetic),
            "add_object" => Some(Self::AddObject),
            "device_feature" => Some(Self::DeviceFeature),
            "share_lock" => Some(Self::ShareLock),
            _ => None,
        }
    }
}

/// Typed 1-click suggestion chip identified by `(pillar, generation)` (`ChipId` in Lean, `BE2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NextStepChipId {
    /// Orthogonal suggestion pillar.
    pub pillar: NextStepChipPillar,
    /// Monotonic per-pillar generation counter.
    pub generation: u64,
}

/// Per-pillar generation rail producing 4 non-repeating orthogonal chips (`ChipRail` in Lean, `BE2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NextStepChipRail {
    /// Current generation for [`NextStepChipPillar::Aesthetic`].
    pub aesthetic_ver: u64,
    /// Current generation for [`NextStepChipPillar::AddObject`].
    pub add_obj_ver: u64,
    /// Current generation for [`NextStepChipPillar::DeviceFeature`].
    pub dev_feat_ver: u64,
    /// Current generation for [`NextStepChipPillar::ShareLock`].
    pub share_lock_ver: u64,
}

impl NextStepChipRail {
    /// Construct a rail with every pillar initialized to `generation`.
    pub const fn uniform(generation: u64) -> Self {
        Self {
            aesthetic_ver: generation,
            add_obj_ver: generation,
            dev_feat_ver: generation,
            share_lock_ver: generation,
        }
    }

    /// Materialize the 4 orthogonal chips for this rail (`refreshChips` in Lean, `BE2b`).
    pub const fn refresh_chips(self) -> [NextStepChipId; 4] {
        [
            NextStepChipId {
                pillar: NextStepChipPillar::Aesthetic,
                generation: self.aesthetic_ver,
            },
            NextStepChipId {
                pillar: NextStepChipPillar::AddObject,
                generation: self.add_obj_ver,
            },
            NextStepChipId {
                pillar: NextStepChipPillar::DeviceFeature,
                generation: self.dev_feat_ver,
            },
            NextStepChipId {
                pillar: NextStepChipPillar::ShareLock,
                generation: self.share_lock_ver,
            },
        ]
    }

    /// Apply `chip`, advancing its pillar strictly past `chip.generation` so `chip` cannot
    /// immediately repeat in [`Self::refresh_chips`] (`applyChip` in Lean, `BE2a`).
    pub const fn apply_chip(self, chip: NextStepChipId) -> Self {
        match chip.pillar {
            NextStepChipPillar::Aesthetic => Self {
                aesthetic_ver: max_u64(self.aesthetic_ver, chip.generation) + 1,
                ..self
            },
            NextStepChipPillar::AddObject => Self {
                add_obj_ver: max_u64(self.add_obj_ver, chip.generation) + 1,
                ..self
            },
            NextStepChipPillar::DeviceFeature => Self {
                dev_feat_ver: max_u64(self.dev_feat_ver, chip.generation) + 1,
                ..self
            },
            NextStepChipPillar::ShareLock => Self {
                share_lock_ver: max_u64(self.share_lock_ver, chip.generation) + 1,
                ..self
            },
        }
    }
}

const fn max_u64(a: u64, b: u64) -> u64 {
    if a >= b {
        a
    } else {
        b
    }
}

// ============================================================================
// 6. Post-Quantum Wallet, Percolator Conservation, Zero Blind Signing & Store
//    Publish Gate (`PQW1`, `PQW2`, `PERC1`–`PERC3`, `PUB1`)
// ============================================================================

/// Written paper recovery phrase word count (`24` × `11` bits = `264` bits = `256` entropy + `8` checksum).
pub const PQ_MNEMONIC_WORD_COUNT: usize = 24;

/// BIP-39 11-bit word dictionary cardinality (`2^11 = 2048`).
pub const PQ_MNEMONIC_WORD_RADIX: u16 = 2048;

/// Exact 8-bit checksum ceiling (`2^8 = 256`).
pub const PQ_MNEMONIC_CHECKSUM_BOUND: u16 = 256;

/// Mersenne prime modulus `2^61 - 1` matching `mixSeedMod` in `formal/PqWalletAndPercolatorSafetyBounds.lean`.
pub const PQ_MIX_SEED_MOD: u128 = (1u128 << 61) - 1;

/// Basis-point denominator (`10_000 bps = 100%`) matching `bpsDenom` in Lean.
pub const PERCOLATOR_BPS_DENOM: u64 = 10_000;

/// Exact number of Lean 4 conformance rows in `formal/pq_wallet_percolator_safety_table.json`.
pub const LEAN_PQ_WALLET_PERCOLATOR_CONFORMANCE_ROWS: usize = 45;

/// Exact 256-bit post-quantum master entropy represented as four 64-bit unsigned limbs (`PqEntropy` in Lean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct PqEntropy {
    /// Least-significant 64-bit entropy limb (`w0`).
    pub w0: u64,
    /// Second 64-bit entropy limb (`w1`).
    pub w1: u64,
    /// Third 64-bit entropy limb (`w2`).
    pub w2: u64,
    /// Most-significant 64-bit entropy limb (`w3`).
    pub w3: u64,
}

/// Written 24-word recovery phrase (`MnemonicPhrase` in Lean, `PQW1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PqMnemonicPhrase {
    /// Little-endian 11-bit word indices (`0..2047`) encoding `CS || ENT`.
    pub words: Vec<u16>,
    /// Explicit 8-bit checksum value (`0..255` when valid).
    pub checksum: u16,
}

/// Optional user passphrase tag for deterministic domain-separated PQ key derivation (`PassphraseTag` in Lean).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct PqPassphraseTag {
    /// Human-chosen optional passphrase label.
    pub label: String,
    /// Domain-separation numeric salt.
    pub salt: u64,
}

/// Deterministically derived post-quantum wallet public keys and primary address (`PqWalletKeys` in Lean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PqWalletKeys {
    /// Derived `ML-DSA-65` signing public key tag (`≡ 1 mod 8`).
    pub mldsa65_pub: u64,
    /// Derived `ML-KEM-768` key-encapsulation public key tag (`≡ 2 mod 8`).
    pub mlkem768_pub: u64,
    /// Derived primary sovereign address tag (`≡ 3 mod 8`).
    pub primary_addr: u64,
}

impl PqWalletKeys {
    /// Returns `true` iff all three derived cryptographic key materials are pairwise distinct (`PQW1h`).
    pub const fn is_domain_separated(&self) -> bool {
        self.mldsa65_pub != self.mlkem768_pub
            && self.mldsa65_pub != self.primary_addr
            && self.mlkem768_pub != self.primary_addr
    }
}

/// Deterministic 8-bit integrity checksum over all four 64-bit entropy limbs (`checksumByte` in Lean).
pub const fn pq_entropy_checksum_byte(entropy: PqEntropy) -> u8 {
    let sum = (entropy.w0 as u128) * 17
        + (entropy.w1 as u128) * 31
        + (entropy.w2 as u128) * 73
        + (entropy.w3 as u128) * 137
        + 97;
    (sum % 256) as u8
}

/// Pack `(checksum, PqEntropy)` into exact 264-bit little-endian codeword bytes (`cs + 256 * entropyToNat`).
fn pack_pq_bits264(checksum: u8, entropy: PqEntropy) -> [u8; 33] {
    let mut bytes = [0u8; 33];
    bytes[0] = checksum;
    bytes[1..9].copy_from_slice(&entropy.w0.to_le_bytes());
    bytes[9..17].copy_from_slice(&entropy.w1.to_le_bytes());
    bytes[17..25].copy_from_slice(&entropy.w2.to_le_bytes());
    bytes[25..33].copy_from_slice(&entropy.w3.to_le_bytes());
    bytes
}

/// Decode 24 little-endian 11-bit words (`0..2047`) into `(embedded_checksum, PqEntropy)`.
fn unpack_pq_words24(words: &[u16]) -> (u8, PqEntropy) {
    let mut bytes = [0u8; 33];
    for (idx, &word) in words.iter().enumerate() {
        let bit_start = idx * 11;
        let byte_idx = bit_start / 8;
        let bit_shift = bit_start % 8;
        let shifted = u32::from(word) << bit_shift;
        bytes[byte_idx] |= (shifted & 0xFF) as u8;
        if byte_idx + 1 < 33 {
            bytes[byte_idx + 1] |= ((shifted >> 8) & 0xFF) as u8;
        }
        if byte_idx + 2 < 33 {
            bytes[byte_idx + 2] |= ((shifted >> 16) & 0xFF) as u8;
        }
    }
    let embedded_cs = bytes[0];
    let w0 = u64::from_le_bytes([
        bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8],
    ]);
    let w1 = u64::from_le_bytes([
        bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15], bytes[16],
    ]);
    let w2 = u64::from_le_bytes([
        bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23], bytes[24],
    ]);
    let w3 = u64::from_le_bytes([
        bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30], bytes[31], bytes[32],
    ]);
    (embedded_cs, PqEntropy { w0, w1, w2, w3 })
}

/// Encode a 256-bit [`PqEntropy`] into a written 24-word [`PqMnemonicPhrase`] with its 8-bit checksum
/// embedded in the 264-bit codeword (`encodeMnemonic` in Lean, `PQW1`).
pub fn encode_pq_mnemonic(entropy: PqEntropy) -> PqMnemonicPhrase {
    let cs = pq_entropy_checksum_byte(entropy);
    let bytes = pack_pq_bits264(cs, entropy);
    let mut words = Vec::with_capacity(PQ_MNEMONIC_WORD_COUNT);
    for idx in 0..PQ_MNEMONIC_WORD_COUNT {
        let bit_start = idx * 11;
        let byte_idx = bit_start / 8;
        let bit_shift = bit_start % 8;
        let b0 = u32::from(bytes[byte_idx]);
        let b1 = u32::from(bytes.get(byte_idx + 1).copied().unwrap_or(0));
        let b2 = u32::from(bytes.get(byte_idx + 2).copied().unwrap_or(0));
        let combined = b0 | (b1 << 8) | (b2 << 16);
        words.push(((combined >> bit_shift) & 0x7FF) as u16);
    }
    PqMnemonicPhrase {
        words,
        checksum: u16::from(cs),
    }
}

/// Fail-closed integrity check verifying exact word count (`24`), every word index `< 2048`,
/// 8-bit checksum range (`< 256`), and exact match between embedded, explicit, and recomputed
/// checksums (`verifyChecksum` in Lean, `PQW1`).
pub fn verify_pq_mnemonic_checksum(phrase: &PqMnemonicPhrase) -> bool {
    if phrase.words.len() != PQ_MNEMONIC_WORD_COUNT {
        return false;
    }
    if !phrase.words.iter().all(|&w| w < PQ_MNEMONIC_WORD_RADIX) {
        return false;
    }
    if phrase.checksum >= PQ_MNEMONIC_CHECKSUM_BOUND {
        return false;
    }
    let (embedded_cs, entropy) = unpack_pq_words24(&phrase.words);
    embedded_cs == pq_entropy_checksum_byte(entropy) && phrase.checksum == u16::from(embedded_cs)
}

/// Decode a written 24-word mnemonic back to [`PqEntropy`], failing closed (`None`) whenever
/// [`verify_pq_mnemonic_checksum`] fails (`decodeMnemonic` in Lean, `PQW1`).
pub fn decode_pq_mnemonic(phrase: &PqMnemonicPhrase) -> Option<PqEntropy> {
    if !verify_pq_mnemonic_checksum(phrase) {
        return None;
    }
    let (_, entropy) = unpack_pq_words24(&phrase.words);
    Some(entropy)
}

/// Deterministic entropy + passphrase mixing function (`mixSeed` in Lean, `PQW1`).
pub fn mix_pq_seed(entropy: PqEntropy, passphrase: &PqPassphraseTag) -> u64 {
    let label_len = passphrase.label.chars().count() as u128;
    let linear = u128::from(entropy.w0)
        + 3 * u128::from(entropy.w1)
        + 5 * u128::from(entropy.w2)
        + 7 * u128::from(entropy.w3)
        + 11 * u128::from(passphrase.salt)
        + 13 * label_len;
    let mixed =
        ((linear % PQ_MIX_SEED_MOD) * 2_654_435_761u128 + 1_013_904_223u128) % PQ_MIX_SEED_MOD;
    mixed as u64
}

/// Deterministic domain-separated `ML-DSA-65` + `ML-KEM-768` + primary-address key derivation
/// (`derivePqWallet` in Lean, `PQW1h`).
pub fn derive_pq_wallet(entropy: PqEntropy, passphrase: &PqPassphraseTag) -> PqWalletKeys {
    let base = u128::from(mix_pq_seed(entropy, passphrase));
    let mldsa65_pub = (1 + 8 * ((base * 3 + 17) % PQ_MIX_SEED_MOD)) as u64;
    let mlkem768_pub = (2 + 8 * ((base * 5 + 29) % PQ_MIX_SEED_MOD)) as u64;
    let primary_addr = (3 + 8 * ((base * 7 + 43) % PQ_MIX_SEED_MOD)) as u64;
    PqWalletKeys {
        mldsa65_pub,
        mlkem768_pub,
        primary_addr,
    }
}

/// Restore a post-quantum wallet from a written 24-word paper mnemonic and passphrase tag;
/// fails closed (`None`) on any transcription or checksum error (`restoreFromWrittenWords` in Lean).
pub fn restore_pq_wallet_from_written_words(
    phrase: &PqMnemonicPhrase,
    passphrase: &PqPassphraseTag,
) -> Option<PqWalletKeys> {
    decode_pq_mnemonic(phrase).map(|entropy| derive_pq_wallet(entropy, passphrase))
}

/// All possible output boundaries in the mobile runtime where wallet seed/mnemonic material
/// could attempt to flow (`WalletBoundarySink` in `formal/PqWalletAndPercolatorSafetyBounds.lean`, `PQW2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PqSeedSink {
    /// Hardware-backed secure storage (Secure Enclave / StrongBox / Keychain).
    HsmSecureStorage,
    /// Air-gapped offline paper backup display screen.
    PaperOfflineDisplay,
    /// Application diagnostic log sink (strictly forbidden).
    AppLog,
    /// On-device or remote LLM prompt context sink (strictly forbidden).
    LlmContext,
    /// Exportable `.swzip` workspace bundle archive (strictly forbidden).
    SwzipExport,
    /// External cloud/network egress sink (strictly forbidden).
    CloudNetwork,
}

impl PqSeedSink {
    /// All 6 wallet boundary sinks in canonical Lean order.
    pub const ALL: [Self; 6] = [
        Self::HsmSecureStorage,
        Self::PaperOfflineDisplay,
        Self::AppLog,
        Self::LlmContext,
        Self::SwzipExport,
        Self::CloudNetwork,
    ];

    /// Canonical `snake_case` wire identifier matching `WalletBoundarySink.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HsmSecureStorage => "hsm_secure_storage",
            Self::PaperOfflineDisplay => "paper_offline_display",
            Self::AppLog => "app_log",
            Self::LlmContext => "llm_context",
            Self::SwzipExport => "swzip_export",
            Self::CloudNetwork => "cloud_network",
        }
    }

    /// Parse a canonical seed sink wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "hsm_secure_storage" => Some(Self::HsmSecureStorage),
            "paper_offline_display" => Some(Self::PaperOfflineDisplay),
            "app_log" => Some(Self::AppLog),
            "llm_context" => Some(Self::LlmContext),
            "swzip_export" => Some(Self::SwzipExport),
            "cloud_network" => Some(Self::CloudNetwork),
            _ => None,
        }
    }
}

/// Strict allowlist gate permitting seed/mnemonic output ONLY to hardware secure storage or an
/// offline paper-backup display (`allowSeedOutput` in Lean, `PQW2`).
pub const fn allow_pq_seed_output(sink: PqSeedSink) -> bool {
    matches!(
        sink,
        PqSeedSink::HsmSecureStorage | PqSeedSink::PaperOfflineDisplay
    )
}

/// Guarded seed emitter enforcing [`allow_pq_seed_output`] (`emitSeedToSink` in Lean, `PQW2c`).
pub const fn emit_pq_seed_to_sink(entropy: PqEntropy, sink: PqSeedSink) -> Option<PqEntropy> {
    if allow_pq_seed_output(sink) {
        Some(entropy)
    } else {
        None
    }
}

/// Guarded 24-word mnemonic emitter enforcing [`allow_pq_seed_output`] (`emitMnemonicToSink` in Lean, `PQW2d`).
pub fn emit_pq_mnemonic_to_sink(
    phrase: &PqMnemonicPhrase,
    sink: PqSeedSink,
) -> Option<PqMnemonicPhrase> {
    if allow_pq_seed_output(sink) {
        Some(phrase.clone())
    } else {
        None
    }
}

/// In-memory and on-device state of an active or ephemeral sovereign PQ wallet (`WalletVaultState` in Lean).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PqWalletVaultState {
    /// Active 256-bit master seed if present.
    pub seed: Option<PqEntropy>,
    /// Active 24-word recovery phrase if cached for offline backup display.
    pub mnemonic: Option<PqMnemonicPhrase>,
    /// Active derived public wallet keys if unlocked.
    pub active_keys: Option<PqWalletKeys>,
    /// Ambient cloud network egress counter in bytes.
    pub ambient_egress_bytes: u64,
    /// Whether this wallet state has been zeroized via [`burn_pq_wallet`].
    pub burned: bool,
}

/// Zeroizing burn operation wiping ephemeral or destroyed wallet material with zero network egress
/// (`burnWallet` in Lean, `PQW2e`–`PQW2g`).
pub fn burn_pq_wallet(_state: PqWalletVaultState) -> PqWalletVaultState {
    PqWalletVaultState {
        seed: None,
        mnemonic: None,
        active_keys: None,
        ambient_egress_bytes: 0,
        burned: true,
    }
}

/// `.swzip` bundle sanitizer stripping all secret seed/mnemonic material while retaining only
/// public keys and zero ambient egress (`sanitizeForSwzipExport` in Lean, `PQW2h`).
pub fn sanitize_pq_wallet_for_swzip(state: &PqWalletVaultState) -> PqWalletVaultState {
    PqWalletVaultState {
        seed: None,
        mnemonic: None,
        active_keys: state.active_keys,
        ambient_egress_bytes: 0,
        burned: state.burned,
    }
}

/// Floor basis-point fee calculation `(amount * fee_bps) / 10_000` (`checkedFeeAmount` in Lean, `PERC3`).
pub const fn checked_fee_amount(amount: u64, fee_bps: u64) -> u64 {
    let prod = (amount as u128) * (fee_bps as u128);
    let fee = prod / (PERCOLATOR_BPS_DENOM as u128);
    if fee > u64::MAX as u128 {
        u64::MAX
    } else {
        fee as u64
    }
}

/// Net principal transferred after deducting [`checked_fee_amount`] (`checkedNetAmount` in Lean, `PERC3b`).
pub const fn checked_net_amount(amount: u64, fee_bps: u64) -> u64 {
    amount.saturating_sub(checked_fee_amount(amount, fee_bps))
}

/// Panic-free checked division returning `None` on zero divisor (`checkedDiv` in Lean, `PERC3c`).
pub const fn checked_div_u64(numerator: u64, denominator: u64) -> Option<u64> {
    numerator.checked_div(denominator)
}

/// Panic-free checked 64-bit multiplication rejecting `>= 2^64` overflow (`checkedMulU64` in Lean, `PERC3d`).
pub const fn checked_mul_u64(a: u128, b: u128) -> Option<u64> {
    match a.checked_mul(b) {
        Some(prod) if prod <= u64::MAX as u128 => Some(prod as u64),
        _ => None,
    }
}

/// Panic-free checked margin ratio in basis points `(equity * 10_000) / notional`, returning `None`
/// when `notional == 0` or scaling overflows `u64` (`checkedMarginBps` in Lean, `PERC3e`–`PERC3f`).
pub const fn checked_margin_bps(equity: u64, notional: u64) -> Option<u64> {
    match equity.checked_mul(PERCOLATOR_BPS_DENOM) {
        Some(scaled) => scaled.checked_div(notional),
        None => None,
    }
}

/// Isolated accounting domains modelled after `percolator` & `percolator-lean` (`LedgerDomain` in Lean, `PERC1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PercolatorDomain {
    /// Base collateral stock pool.
    BaseStock,
    /// Isolated trading/vault Domain A.
    DomainA,
    /// Isolated trading/vault Domain B.
    DomainB,
    /// Protocol insurance fee pool.
    InsurancePool,
}

impl PercolatorDomain {
    /// All 4 Percolator accounting domains in canonical Lean order.
    pub const ALL: [Self; 4] = [
        Self::BaseStock,
        Self::DomainA,
        Self::DomainB,
        Self::InsurancePool,
    ];

    /// Canonical `snake_case` wire identifier matching `LedgerDomain.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BaseStock => "base_stock",
            Self::DomainA => "domain_a",
            Self::DomainB => "domain_b",
            Self::InsurancePool => "insurance_pool",
        }
    }

    /// Parse a canonical Percolator domain wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "base_stock" => Some(Self::BaseStock),
            "domain_a" => Some(Self::DomainA),
            "domain_b" => Some(Self::DomainB),
            "insurance_pool" => Some(Self::InsurancePool),
            _ => None,
        }
    }
}

/// Four-bucket isolated collateral ledger (`DomainLedger` in Lean, `PERC1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct PercolatorLedger {
    /// Balance held in [`PercolatorDomain::BaseStock`].
    pub base_stock: u64,
    /// Balance held in [`PercolatorDomain::DomainA`].
    pub domain_a: u64,
    /// Balance held in [`PercolatorDomain::DomainB`].
    pub domain_b: u64,
    /// Balance held in [`PercolatorDomain::InsurancePool`].
    pub insurance_pool: u64,
}

impl PercolatorLedger {
    /// Exact conserved total value across all four isolated domains (`totalBalance` in Lean).
    pub const fn total_balance(&self) -> u128 {
        (self.base_stock as u128)
            + (self.domain_a as u128)
            + (self.domain_b as u128)
            + (self.insurance_pool as u128)
    }

    /// Read balance of a specific [`PercolatorDomain`] (`domainBalance` in Lean).
    pub const fn domain_balance(&self, domain: PercolatorDomain) -> u64 {
        match domain {
            PercolatorDomain::BaseStock => self.base_stock,
            PercolatorDomain::DomainA => self.domain_a,
            PercolatorDomain::DomainB => self.domain_b,
            PercolatorDomain::InsurancePool => self.insurance_pool,
        }
    }

    /// Add `amount` to `domain`, returning `None` on `u64` overflow (`addDomain` in Lean).
    pub const fn checked_add_domain(self, domain: PercolatorDomain, amount: u64) -> Option<Self> {
        match domain {
            PercolatorDomain::BaseStock => match self.base_stock.checked_add(amount) {
                Some(v) => Some(Self {
                    base_stock: v,
                    ..self
                }),
                None => None,
            },
            PercolatorDomain::DomainA => match self.domain_a.checked_add(amount) {
                Some(v) => Some(Self {
                    domain_a: v,
                    ..self
                }),
                None => None,
            },
            PercolatorDomain::DomainB => match self.domain_b.checked_add(amount) {
                Some(v) => Some(Self {
                    domain_b: v,
                    ..self
                }),
                None => None,
            },
            PercolatorDomain::InsurancePool => match self.insurance_pool.checked_add(amount) {
                Some(v) => Some(Self {
                    insurance_pool: v,
                    ..self
                }),
                None => None,
            },
        }
    }

    /// Subtract `amount` from `domain` using saturating arithmetic (`subDomain` in Lean).
    pub const fn sub_domain(self, domain: PercolatorDomain, amount: u64) -> Self {
        match domain {
            PercolatorDomain::BaseStock => Self {
                base_stock: self.base_stock.saturating_sub(amount),
                ..self
            },
            PercolatorDomain::DomainA => Self {
                domain_a: self.domain_a.saturating_sub(amount),
                ..self
            },
            PercolatorDomain::DomainB => Self {
                domain_b: self.domain_b.saturating_sub(amount),
                ..self
            },
            PercolatorDomain::InsurancePool => Self {
                insurance_pool: self.insurance_pool.saturating_sub(amount),
                ..self
            },
        }
    }
}

/// Percolator-style state transition operation (`ContractTransferOp` in Lean, `PERC1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PercolatorTransferOp {
    /// Source collateral domain.
    pub from_domain: PercolatorDomain,
    /// Destination collateral domain.
    pub to_domain: PercolatorDomain,
    /// Gross principal amount debited from `from_domain`.
    pub amount: u64,
    /// Protocol fee rate in basis points (`0..=10_000`).
    pub fee_bps: u64,
    /// Whether the price oracle feed is stale.
    pub oracle_stale: bool,
    /// Observed oracle price move in basis points.
    pub price_move_bps: u64,
    /// Maximum allowed oracle price-clamp band in basis points.
    pub max_price_clamp_bps: u64,
    /// Post-trade account margin ratio in basis points.
    pub post_margin_bps: u64,
    /// Required maintenance margin floor in basis points.
    pub maint_margin_bps: u64,
    /// Explicit signed cross-domain transfer authorization flag.
    pub explicit_cross_domain_auth: bool,
}

impl PercolatorTransferOp {
    /// Returns `true` iff this transfer crosses distinct domains without explicit cross-domain
    /// authorization (`unauthorizedCrossDomainDrain` in Lean, `PERC1b`).
    pub const fn unauthorized_cross_domain_drain(&self) -> bool {
        (self.from_domain as u8 != self.to_domain as u8) && !self.explicit_cross_domain_auth
    }
}

/// Percolator-inspired guarded ledger transition enforcing all 7 conservation & isolation checks
/// (`applyPercolatorStep` in Lean, `PERC1`).
pub const fn apply_percolator_step(
    ledger: PercolatorLedger,
    op: &PercolatorTransferOp,
) -> Option<PercolatorLedger> {
    if op.unauthorized_cross_domain_drain() {
        return None;
    }
    if op.oracle_stale {
        return None;
    }
    if op.price_move_bps > op.max_price_clamp_bps {
        return None;
    }
    if op.post_margin_bps < op.maint_margin_bps {
        return None;
    }
    if op.fee_bps > PERCOLATOR_BPS_DENOM {
        return None;
    }
    if op.amount > ledger.domain_balance(op.from_domain) {
        return None;
    }
    let fee = checked_fee_amount(op.amount, op.fee_bps);
    let net = checked_net_amount(op.amount, op.fee_bps);
    let l1 = ledger.sub_domain(op.from_domain, op.amount);
    let Some(l2) = l1.checked_add_domain(op.to_domain, net) else {
        return None;
    };
    l2.checked_add_domain(PercolatorDomain::InsurancePool, fee)
}

/// Atomic step executor returning `(updated, true)` on a valid step or exact rollback `(ledger, false)`
/// on any invariant rejection (`applyPercolatorStepOrRollback` in Lean, `PERC1i`–`PERC1j`).
pub const fn apply_percolator_step_or_rollback(
    ledger: PercolatorLedger,
    op: &PercolatorTransferOp,
) -> (PercolatorLedger, bool) {
    match apply_percolator_step(ledger, op) {
        Some(next) => (next, true),
        None => (ledger, false),
    }
}

/// Execute an arbitrary sequence of Percolator contract ops with atomic rollback on rejected steps
/// (`applyPercolatorTrace` in Lean, `PERC1k`).
pub fn apply_percolator_trace(
    ledger: PercolatorLedger,
    ops: &[PercolatorTransferOp],
) -> PercolatorLedger {
    ops.iter().fold(ledger, |acc, op| {
        apply_percolator_step_or_rollback(acc, op).0
    })
}

/// All 7 classes of hidden contract manipulation blocked prior to `ML-DSA-65` signing
/// (`ManipulationReason` in Lean, `PERC2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HiddenManipulationReason {
    /// Silent delegate/authority takeover hidden inside contract call data.
    HiddenAuthorityTakeover,
    /// Token approval exceeds the user-declared spend cap.
    ApprovalExceedsUserCap,
    /// Simulated recipient differs from the user-confirmed recipient.
    RecipientMismatch,
    /// Percolator ledger simulation detected a conservation or cross-domain drain violation.
    ConservationViolation,
    /// Stale oracle or out-of-clamp price/matcher toxicity detected.
    ToxicOracleOrMatcher,
    /// Post-trade margin falls below maintenance margin solvency threshold.
    MarginInsolvency,
    /// Transaction originated from untrusted external or OCR-tainted input.
    UntrustedOriginTaint,
}

impl HiddenManipulationReason {
    /// All 7 hidden manipulation reasons in canonical priority order.
    pub const ALL: [Self; 7] = [
        Self::HiddenAuthorityTakeover,
        Self::ApprovalExceedsUserCap,
        Self::RecipientMismatch,
        Self::ConservationViolation,
        Self::ToxicOracleOrMatcher,
        Self::MarginInsolvency,
        Self::UntrustedOriginTaint,
    ];

    /// Canonical `snake_case` wire identifier matching `ManipulationReason.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HiddenAuthorityTakeover => "hidden_authority_takeover",
            Self::ApprovalExceedsUserCap => "approval_exceeds_user_cap",
            Self::RecipientMismatch => "recipient_mismatch",
            Self::ConservationViolation => "conservation_violation",
            Self::ToxicOracleOrMatcher => "toxic_oracle_or_matcher",
            Self::MarginInsolvency => "margin_insolvency",
            Self::UntrustedOriginTaint => "untrusted_origin_taint",
        }
    }
}

/// Full pre-flight inspection report covering all 7 hidden contract manipulation vectors plus
/// user biometric confirmation (`TxPreflightInspection` in Lean, `PERC2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct HiddenManipulationFlags {
    /// Hidden authority/delegate takeover detected.
    pub hidden_authority_takeover: bool,
    /// Token approval exceeds user cap.
    pub approval_exceeds_user_cap: bool,
    /// Recipient address mismatch detected.
    pub recipient_mismatch: bool,
    /// Conservation or unauthorized cross-domain violation detected.
    pub conservation_violation: bool,
    /// Stale oracle or price-clamp breach detected.
    pub toxic_oracle_or_matcher: bool,
    /// Post-trade maintenance margin insolvency detected.
    pub margin_insolvency: bool,
    /// Untrusted external/OCR origin taint detected.
    pub untrusted_origin_taint: bool,
    /// Explicit local biometric confirmation granted by the user.
    pub biometric_confirmed: bool,
}

impl HiddenManipulationFlags {
    /// Disjunction over all 7 hidden contract manipulation detectors (`hasAnyHiddenManipulation` in Lean).
    pub const fn has_any_hidden_manipulation(&self) -> bool {
        self.hidden_authority_takeover
            || self.approval_exceeds_user_cap
            || self.recipient_mismatch
            || self.conservation_violation
            || self.toxic_oracle_or_matcher
            || self.margin_insolvency
            || self.untrusted_origin_taint
    }
}

/// Decision emitted by the pre-flight contract guard prior to any `ML-DSA-65` hardware signing
/// request (`SignDecision` in Lean, `PERC2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "decision", content = "reason", rename_all = "snake_case")]
pub enum MlDsa65PreflightDecision {
    /// All 7 manipulation checks are clean AND biometric confirmation was granted.
    ApprovedMlDsa65,
    /// Signing was unconditionally blocked by the first triggered hidden manipulation check.
    BlockedHiddenManipulation(HiddenManipulationReason),
    /// All 7 manipulation checks are clean, awaiting local biometric confirmation.
    AwaitingBiometric,
}

impl MlDsa65PreflightDecision {
    /// Canonical wire string matching `SignDecision.name` in Lean.
    pub fn wire_name(self) -> String {
        match self {
            Self::ApprovedMlDsa65 => "approved_mldsa65".to_string(),
            Self::BlockedHiddenManipulation(reason) => format!("blocked:{}", reason.as_str()),
            Self::AwaitingBiometric => "awaiting_biometric".to_string(),
        }
    }

    /// Returns `true` iff the decision authorizes `ML-DSA-65` signing.
    pub const fn is_approved(self) -> bool {
        matches!(self, Self::ApprovedMlDsa65)
    }
}

/// Pre-flight gate evaluated BEFORE any `ML-DSA-65` signature can be emitted: every hidden
/// manipulation check executes strictly ahead of `biometric_confirmed` (`preflightAndSignMlDsa65` in Lean).
pub const fn preflight_and_sign_mldsa65(
    flags: &HiddenManipulationFlags,
) -> MlDsa65PreflightDecision {
    if flags.hidden_authority_takeover {
        MlDsa65PreflightDecision::BlockedHiddenManipulation(
            HiddenManipulationReason::HiddenAuthorityTakeover,
        )
    } else if flags.approval_exceeds_user_cap {
        MlDsa65PreflightDecision::BlockedHiddenManipulation(
            HiddenManipulationReason::ApprovalExceedsUserCap,
        )
    } else if flags.recipient_mismatch {
        MlDsa65PreflightDecision::BlockedHiddenManipulation(
            HiddenManipulationReason::RecipientMismatch,
        )
    } else if flags.conservation_violation {
        MlDsa65PreflightDecision::BlockedHiddenManipulation(
            HiddenManipulationReason::ConservationViolation,
        )
    } else if flags.toxic_oracle_or_matcher {
        MlDsa65PreflightDecision::BlockedHiddenManipulation(
            HiddenManipulationReason::ToxicOracleOrMatcher,
        )
    } else if flags.margin_insolvency {
        MlDsa65PreflightDecision::BlockedHiddenManipulation(
            HiddenManipulationReason::MarginInsolvency,
        )
    } else if flags.untrusted_origin_taint {
        MlDsa65PreflightDecision::BlockedHiddenManipulation(
            HiddenManipulationReason::UntrustedOriginTaint,
        )
    } else if flags.biometric_confirmed {
        MlDsa65PreflightDecision::ApprovedMlDsa65
    } else {
        MlDsa65PreflightDecision::AwaitingBiometric
    }
}

/// Build a [`HiddenManipulationFlags`] report directly from a Percolator contract simulation plus
/// authority, cap, recipient, origin-taint, and biometric checks (`inspectSimulatedTransfer` in Lean, `PERC2g`).
pub const fn inspect_simulated_percolator_transfer(
    ledger: PercolatorLedger,
    op: &PercolatorTransferOp,
    authority_takeover: bool,
    approval_over_cap: bool,
    recipient_diff: bool,
    origin_taint: bool,
    biometric: bool,
) -> HiddenManipulationFlags {
    let sim = apply_percolator_step(ledger, op);
    let toxic = op.oracle_stale || (op.price_move_bps > op.max_price_clamp_bps);
    let insolvent = op.post_margin_bps < op.maint_margin_bps;
    let conservation_fail = op.unauthorized_cross_domain_drain()
        || (op.fee_bps > PERCOLATOR_BPS_DENOM)
        || (op.amount > ledger.domain_balance(op.from_domain))
        || sim.is_none();
    HiddenManipulationFlags {
        hidden_authority_takeover: authority_takeover,
        approval_exceeds_user_cap: approval_over_cap,
        recipient_mismatch: recipient_diff,
        conservation_violation: conservation_fail,
        toxic_oracle_or_matcher: toxic,
        margin_insolvency: insolvent,
        untrusted_origin_taint: origin_taint,
        biometric_confirmed: biometric,
    }
}

/// Six mandatory App Store & Google Play compliance gates for user-built declarative mobile apps
/// (`StorePublishCheck` in Lean, `PUB1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct StorePublishChecklist {
    /// App Store Guideline 2.5.2 declarative-only bundle verification passed.
    pub declarative_only_252: bool,
    /// Zero-egress privacy nutrition label matches runtime airlock proofs.
    pub zero_egress_privacy_label: bool,
    /// All OS hardware/sensor permission rationale strings are complete.
    pub permission_rationales_complete: bool,
    /// WCAG 2.1 contrast and all 5 canonical viewports passed Stage 1–3 oracle.
    pub wcag_and_5_viewports_pass: bool,
    /// Android 16 KiB ELF page-alignment verified for native `.so` binaries.
    pub android_16kb_elf_aligned: bool,
    /// Post-quantum `ML-DSA-65` manifest signature verified.
    pub pq_manifest_signed: bool,
}

impl StorePublishChecklist {
    /// Boolean publication gate requiring every single store compliance check (`canPublishToStore` in Lean).
    pub const fn can_publish(&self) -> bool {
        self.declarative_only_252
            && self.zero_egress_privacy_label
            && self.permission_rationales_complete
            && self.wcag_and_5_viewports_pass
            && self.android_16kb_elf_aligned
            && self.pq_manifest_signed
    }
}

/// Specific failing store-compliance blocker for actionable release diagnostics (`PublishBlocker` in Lean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorePublishBlocker {
    /// App Store Guideline 2.5.2 declarative-only gate failed.
    AppStore252DeclarativeOnly,
    /// Zero-egress privacy label verification failed.
    ZeroEgressPrivacyLabel,
    /// Required permission rationale strings incomplete.
    PermissionRationales,
    /// WCAG 2.1 contrast or 5-viewport layout audit failed.
    WcagAnd5Viewports,
    /// Android 16 KiB ELF page alignment gate failed.
    Android16KbElfAlignment,
    /// Post-quantum manifest signature verification failed.
    PqManifestSignature,
}

impl StorePublishBlocker {
    /// Canonical `snake_case` wire identifier matching `PublishBlocker.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppStore252DeclarativeOnly => "app_store_252_declarative_only",
            Self::ZeroEgressPrivacyLabel => "zero_egress_privacy_label",
            Self::PermissionRationales => "permission_rationales",
            Self::WcagAnd5Viewports => "wcag_and_5_viewports",
            Self::Android16KbElfAlignment => "android_16kb_elf_alignment",
            Self::PqManifestSignature => "pq_manifest_signature",
        }
    }
}

/// Diagnostic App Store & Google Play publishing gate decision (`PublishGateOutcome` in Lean, `PUB1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "outcome", content = "blocker", rename_all = "snake_case")]
pub enum StorePublishDecision {
    /// All 6 mandatory store compliance checks passed.
    ReadyForStoreSubmission,
    /// Publishing blocked by the first failing store compliance gate.
    BlockedCompliance(StorePublishBlocker),
}

impl StorePublishDecision {
    /// Canonical wire string matching `PublishGateOutcome.name` in Lean.
    pub fn wire_name(self) -> String {
        match self {
            Self::ReadyForStoreSubmission => "ready_for_store_submission".to_string(),
            Self::BlockedCompliance(blocker) => format!("blocked:{}", blocker.as_str()),
        }
    }

    /// Returns `true` iff the app passed all 6 store submission gates.
    pub const fn is_ready(self) -> bool {
        matches!(self, Self::ReadyForStoreSubmission)
    }
}

/// Evaluate all 6 App Store & Google Play publishing compliance gates (`evaluateStorePublish` in Lean).
pub const fn evaluate_store_publish(checklist: &StorePublishChecklist) -> StorePublishDecision {
    if !checklist.declarative_only_252 {
        StorePublishDecision::BlockedCompliance(StorePublishBlocker::AppStore252DeclarativeOnly)
    } else if !checklist.zero_egress_privacy_label {
        StorePublishDecision::BlockedCompliance(StorePublishBlocker::ZeroEgressPrivacyLabel)
    } else if !checklist.permission_rationales_complete {
        StorePublishDecision::BlockedCompliance(StorePublishBlocker::PermissionRationales)
    } else if !checklist.wcag_and_5_viewports_pass {
        StorePublishDecision::BlockedCompliance(StorePublishBlocker::WcagAnd5Viewports)
    } else if !checklist.android_16kb_elf_aligned {
        StorePublishDecision::BlockedCompliance(StorePublishBlocker::Android16KbElfAlignment)
    } else if !checklist.pq_manifest_signed {
        StorePublishDecision::BlockedCompliance(StorePublishBlocker::PqManifestSignature)
    } else {
        StorePublishDecision::ReadyForStoreSubmission
    }
}

// ============================================================================
// 7. Hardware Introspection, `swpoh1` Proof-of-Human & Monotonic Guided Setup
//    FSM (`HWI1`, `POH1`, `SETUP1`)
// ============================================================================

/// Maximum challenge freshness window (`120` seconds) for `swpoh1` presence proofs (`maxPohChallengeTtlSec` in Lean).
pub const MAX_POH_CHALLENGE_TTL_SEC: u64 = 120;

/// Exact number of Lean 4 conformance rows in `formal/hardware_setup_human_pq_table.json`.
pub const LEAN_HARDWARE_SETUP_HUMAN_PQ_CONFORMANCE_ROWS: usize = 42;

/// Host operating system class (`OsKind` in `formal/HardwareSetupAndHumanPqAttestationBounds.lean`, `HWI1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareOsKind {
    /// Apple iOS / iPadOS mobile sandbox.
    Ios,
    /// Android mobile OS.
    Android,
    /// macOS / Linux / Windows desktop workstation.
    Desktop,
}

impl HardwareOsKind {
    /// Canonical `snake_case` wire identifier matching `OsKind.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ios => "ios",
            Self::Android => "android",
            Self::Desktop => "desktop",
        }
    }

    /// Parse a canonical OS kind wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ios" => Some(Self::Ios),
            "android" => Some(Self::Android),
            "desktop" => Some(Self::Desktop),
            _ => None,
        }
    }
}

/// Coarse GPU/accelerator hardware class (`GpuClass` in Lean, `HWI1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareGpuClass {
    /// CPU-only execution without usable mobile GPU offload.
    CpuOnly,
    /// Entry-level mobile GPU.
    MobileEntry,
    /// Mid-range mobile GPU.
    MobileMid,
    /// Flagship mobile GPU (e.g., A18 Pro, Snapdragon 8 Elite, Tensor G5).
    MobileFlagship,
    /// Apple Silicon unified-memory GPU (M-series).
    AppleSilicon,
    /// Discrete workstation GPU.
    DesktopDiscrete,
}

impl HardwareGpuClass {
    /// Canonical `snake_case` wire identifier matching `GpuClass.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CpuOnly => "cpu_only",
            Self::MobileEntry => "mobile_entry",
            Self::MobileMid => "mobile_mid",
            Self::MobileFlagship => "mobile_flagship",
            Self::AppleSilicon => "apple_silicon",
            Self::DesktopDiscrete => "desktop_discrete",
        }
    }
}

/// Probed hardware & power snapshot reported by the device introspector (`HardwareProfile` in Lean, `HWI1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HardwareIntrospectionProfile {
    /// Total physical RAM in MiB.
    pub ram_mb: u32,
    /// Currently available working RAM headroom in MiB.
    pub avail_ram_mb: u32,
    /// iOS Jetsam per-process memory ceiling in MiB (`0` on non-iOS).
    pub jetsam_mb: u32,
    /// Performance CPU core count.
    pub p_cores: u16,
    /// Efficiency CPU core count.
    pub e_cores: u16,
    /// Coarse GPU/accelerator class.
    pub gpu_class: HardwareGpuClass,
    /// On-device NPU throughput in TOPS.
    pub npu_tops: u16,
    /// OS thermal pressure (`0` Nominal, `1` Fair, `2` Warm, `3` Serious, `4` Critical).
    pub thermal_state: u8,
    /// Battery charge percentage (`0..=100`).
    pub battery_pct: u8,
    /// Whether the device is connected to external power.
    pub plugged_in: bool,
    /// Host operating system class.
    pub os_kind: HardwareOsKind,
    /// Android API level (e.g., `34`, `35`, `36`) or iOS/Desktop major version.
    pub os_api_level: u16,
    /// Whether Android Virtualization Framework protected KVM is enabled on-device.
    pub avf_pkvm: bool,
    /// Paired trusted LAN companion node RAM in GiB (`0` when unpaired).
    pub lan_paired_ram_gb: u16,
}

/// Runnable on-device model tier selected from a [`HardwareIntrospectionProfile`] (`ModelTier` in Lean, `HWI1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnableModelTier {
    /// Below the 700 MiB minimum safe RAM floor; local inference blocked honestly.
    BlockedInsufficientRam,
    /// Tier 1 lightweight 270M router floor (safe thermal/battery downshift target).
    Tier1Router270M,
    /// Tier 2 LFM3 GSQ-RCO on-device coder/builder model.
    Tier2CoderLfm3Gsq,
    /// Tier 3 flagship multimodal vision sidecar + coder residency.
    Tier3VisionSidecar,
}

impl RunnableModelTier {
    /// Canonical `snake_case` wire identifier matching `ModelTier.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BlockedInsufficientRam => "blocked_insufficient_ram",
            Self::Tier1Router270M => "tier1_router_270m",
            Self::Tier2CoderLfm3Gsq => "tier2_coder_lfm3_gsq",
            Self::Tier3VisionSidecar => "tier3_vision_sidecar",
        }
    }

    /// Parse a canonical model tier wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "blocked_insufficient_ram" => Some(Self::BlockedInsufficientRam),
            "tier1_router_270m" => Some(Self::Tier1Router270M),
            "tier2_coder_lfm3_gsq" => Some(Self::Tier2CoderLfm3Gsq),
            "tier3_vision_sidecar" => Some(Self::Tier3VisionSidecar),
            _ => None,
        }
    }
}

/// KV-cache precision / quantization selection matching Model #7 `KvPrecision` in Lean (`HWI1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptimalKvSelection {
    /// Uncompressed FP16 KV cache (never selected on mobile or LFM3).
    F16,
    /// 8-bit Q8_0 KV cache (desktop high-RAM only; never selected on mobile or LFM3).
    Q8_0,
    /// 4-bit GSQ Q4_0 compressed KV cache.
    GsqQ4_0,
    /// 4-bit Hadamard-rotated Q4_0 compressed KV cache.
    RotatedQ4_0,
    /// Extreme memory/thermal-pressure TurboQuant K3/V2 compressed KV cache.
    TurboQuantK3V2,
    /// Inference blocked due to insufficient RAM (`< 700 MiB`).
    NoneBlocked,
}

impl OptimalKvSelection {
    /// Canonical `snake_case` wire identifier matching Lean Model #7 `KvPrecision.name`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::F16 => "f16",
            Self::Q8_0 => "q8_0",
            Self::GsqQ4_0 => "gsq_q4_0",
            Self::RotatedQ4_0 => "rotated_q4_0",
            Self::TurboQuantK3V2 => "turboquant_k3v2",
            Self::NoneBlocked => "none_blocked",
        }
    }

    /// Returns `true` iff this KV mode is uncompressed (`f16` or `q8_0`), which is strictly
    /// forbidden on all mobile devices and all LFM3 configurations (`HWI1`).
    pub const fn is_uncompressed(self) -> bool {
        matches!(self, Self::F16 | Self::Q8_0)
    }
}

/// Four-tier OS-honest execution sandbox substrate (`ExecutionSubstrate` in Lean, `HWI1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSubstrateTier {
    /// Universal zero-privilege in-process WASI sandbox.
    InProcessWasi,
    /// Android 15+ (API `>= 35`) AVF protected-KVM rootless Podman micro-VM.
    AndroidAvfPkvmPodman,
    /// Paired trusted LAN companion micro-VM (`>= 8 GiB` companion RAM).
    PairedLanMicroVm,
    /// Local desktop Docker daemon (desktop workstations only; never claimed on iOS/Android).
    DesktopLocalDockerd,
}

impl ExecutionSubstrateTier {
    /// Canonical `snake_case` wire identifier matching `ExecutionSubstrate.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProcessWasi => "in_process_wasi",
            Self::AndroidAvfPkvmPodman => "android_avf_pkvm_podman",
            Self::PairedLanMicroVm => "paired_lan_micro_vm",
            Self::DesktopLocalDockerd => "desktop_local_dockerd",
        }
    }

    /// Parse a canonical execution substrate wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "in_process_wasi" => Some(Self::InProcessWasi),
            "android_avf_pkvm_podman" => Some(Self::AndroidAvfPkvmPodman),
            "paired_lan_micro_vm" => Some(Self::PairedLanMicroVm),
            "desktop_local_dockerd" => Some(Self::DesktopLocalDockerd),
            _ => None,
        }
    }
}

/// Deterministic hardware-honest model tier selector (`selectRunnableModelTier` in Lean, `HWI1`).
pub const fn select_runnable_model_tier(
    profile: &HardwareIntrospectionProfile,
) -> RunnableModelTier {
    if profile.avail_ram_mb < 700 {
        RunnableModelTier::BlockedInsufficientRam
    } else if profile.avail_ram_mb >= 4200
        && profile.thermal_state <= 1
        && (profile.plugged_in || profile.battery_pct >= 25)
    {
        RunnableModelTier::Tier3VisionSidecar
    } else if profile.avail_ram_mb >= 1800
        && profile.thermal_state <= 2
        && (profile.plugged_in || profile.battery_pct >= 15)
    {
        RunnableModelTier::Tier2CoderLfm3Gsq
    } else {
        RunnableModelTier::Tier1Router270M
    }
}

/// Memory, Jetsam, thermal, or unplugged-battery pressure predicate for Tier-2 LFM3 KV
/// (`isLfm3UnderPressure` in Lean, `HWI1`).
pub const fn is_lfm3_under_pressure(profile: &HardwareIntrospectionProfile) -> bool {
    profile.avail_ram_mb < 3200
        || profile.thermal_state >= 2
        || (matches!(profile.os_kind, HardwareOsKind::Ios) && profile.jetsam_mb <= 3600)
        || (!profile.plugged_in && profile.battery_pct < 30)
}

/// Deterministic KV-cache precision selector (`selectOptimalKvPrecision` in Lean, `HWI1`).
///
/// Guarantees LFM3 and all mobile devices (`Ios`/`Android`) never select uncompressed `F16` or `Q8_0`.
pub const fn select_optimal_kv_precision(
    profile: &HardwareIntrospectionProfile,
    tier: RunnableModelTier,
) -> OptimalKvSelection {
    match tier {
        RunnableModelTier::BlockedInsufficientRam => OptimalKvSelection::NoneBlocked,
        RunnableModelTier::Tier1Router270M => {
            if profile.avail_ram_mb < 1800
                || profile.thermal_state >= 2
                || (matches!(profile.os_kind, HardwareOsKind::Ios) && profile.jetsam_mb < 2500)
            {
                OptimalKvSelection::TurboQuantK3V2
            } else if matches!(profile.os_kind, HardwareOsKind::Desktop)
                && profile.avail_ram_mb >= 8192
            {
                OptimalKvSelection::Q8_0
            } else {
                OptimalKvSelection::GsqQ4_0
            }
        }
        RunnableModelTier::Tier2CoderLfm3Gsq => {
            if is_lfm3_under_pressure(profile) {
                OptimalKvSelection::TurboQuantK3V2
            } else if profile.avail_ram_mb >= 5600 && profile.thermal_state == 0 {
                OptimalKvSelection::RotatedQ4_0
            } else {
                OptimalKvSelection::GsqQ4_0
            }
        }
        RunnableModelTier::Tier3VisionSidecar => {
            if matches!(profile.os_kind, HardwareOsKind::Desktop)
                && profile.avail_ram_mb >= 16384
                && profile.thermal_state == 0
            {
                OptimalKvSelection::Q8_0
            } else if profile.avail_ram_mb < 6144
                || profile.thermal_state >= 1
                || (matches!(profile.os_kind, HardwareOsKind::Ios) && profile.jetsam_mb <= 5500)
            {
                OptimalKvSelection::TurboQuantK3V2
            } else {
                OptimalKvSelection::RotatedQ4_0
            }
        }
    }
}

/// Exact per-tier availability predicate for the 4-tier execution sandbox matrix
/// (`substrateAvailable` in Lean, `HWI1`).
pub const fn execution_substrate_available(
    profile: &HardwareIntrospectionProfile,
    substrate: ExecutionSubstrateTier,
) -> bool {
    match substrate {
        ExecutionSubstrateTier::InProcessWasi => true,
        ExecutionSubstrateTier::AndroidAvfPkvmPodman => {
            matches!(profile.os_kind, HardwareOsKind::Android)
                && profile.os_api_level >= 35
                && profile.avf_pkvm
        }
        ExecutionSubstrateTier::PairedLanMicroVm => profile.lan_paired_ram_gb >= 8,
        ExecutionSubstrateTier::DesktopLocalDockerd => {
            matches!(profile.os_kind, HardwareOsKind::Desktop)
        }
    }
}

/// Deterministic highest-capability OS-honest execution sandbox selector
/// (`selectExecutionSubstrate` in Lean, `HWI1`).
pub const fn select_execution_substrate(
    profile: &HardwareIntrospectionProfile,
) -> ExecutionSubstrateTier {
    if matches!(profile.os_kind, HardwareOsKind::Desktop) {
        ExecutionSubstrateTier::DesktopLocalDockerd
    } else if profile.lan_paired_ram_gb >= 8 {
        ExecutionSubstrateTier::PairedLanMicroVm
    } else if matches!(profile.os_kind, HardwareOsKind::Android)
        && profile.os_api_level >= 35
        && profile.avf_pkvm
    {
        ExecutionSubstrateTier::AndroidAvfPkvmPodman
    } else {
        ExecutionSubstrateTier::InProcessWasi
    }
}

/// Deterministic domain-separated 64-bit tag mixer (`mixTag` in Lean, `POH1`).
pub const fn swpoh1_mix_tag(domain: u64, a: u64, b: u64, c: u64) -> u64 {
    domain
        .wrapping_mul(2_654_435_761)
        .wrapping_add(a.wrapping_mul(2_246_822_519))
        .wrapping_add(b.wrapping_mul(3_266_489_917))
        .wrapping_add(c.wrapping_mul(668_265_263))
}

/// Freshness + monotonic anti-replay challenge issued to a user's PQ identity
/// (`HumanPresenceChallenge` in Lean, `POH1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SwPoh1Challenge {
    /// Single-use cryptographic challenge nonce.
    pub nonce: u64,
    /// Challenge issue UNIX timestamp in seconds.
    pub issued_at_sec: u64,
    /// Requested challenge time-to-live in seconds (capped at [`MAX_POH_CHALLENGE_TTL_SEC`]).
    pub ttl_sec: u64,
    /// Previous verified hardware monotonic counter.
    pub prev_counter: u64,
    /// New monotonic hardware counter presented by the enclave.
    pub new_counter: u64,
}

/// Local hardware enclave (Apple Secure Enclave / Android StrongBox) presence evidence tied to
/// a Post-Quantum (`ML-DSA-65`) root DID (`EnclavePresenceProof` in Lean, `POH1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SwPoh1EnclaveProof {
    /// Post-quantum root decentralized identifier.
    pub pq_did: u64,
    /// Bound hardware enclave key identifier.
    pub enclave_id: u64,
    /// Whether the `ML-DSA-65` root signature over the enclave binding verified.
    pub pq_root_valid: bool,
    /// Whether the enclave is hardware-backed (Secure Enclave / StrongBox, not emulated).
    pub enclave_hardware_backed: bool,
    /// Whether local biometric verification unlocked the enclave key.
    pub local_biometric_unlocked: bool,
    /// Whether the local human liveness gesture passed.
    pub liveness_gesture_passed: bool,
    /// Whether this device enclave binding is currently active (not revoked).
    pub enclave_binding_active: bool,
    /// Biometric template bytes leaked outside the hardware enclave (always `0` on capture).
    pub biometric_bytes_leaked: u64,
}

/// Emitted `swpoh1` Proof-of-Human attestation wire payload (`SwPoh1Attestation` in Lean, `POH1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SwPoh1Attestation {
    /// Protocol version tag (`"swpoh1"`).
    pub protocol_tag: String,
    /// Attested post-quantum root DID.
    pub pq_did: u64,
    /// Attested hardware enclave identifier.
    pub enclave_id: u64,
    /// Echoed challenge nonce.
    pub nonce: u64,
    /// Verified advancing monotonic enclave counter.
    pub counter: u64,
    /// Attestation UNIX timestamp in seconds.
    pub attested_at_sec: u64,
    /// Domain-separated `ML-DSA-65` signature tag.
    pub mldsa65_sig_tag: u64,
    /// Domain-separated hardware enclave quote tag.
    pub enclave_quote_tag: u64,
    /// Biometric template bytes included in the payload (strictly `0`).
    pub biometric_bytes_in_payload: u64,
    /// Raw seed bytes included in the payload (strictly `0`).
    pub raw_seed_bytes_in_payload: u64,
    /// Ambient cloud egress bytes incurred (strictly `0`).
    pub ambient_cloud_egress_bytes: u64,
}

/// Typed fail-closed rejection causes for `swpoh1` verification (`PohRejectionReason` in Lean, `POH1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwPoh1RejectionReason {
    /// Post-quantum `ML-DSA-65` root verification failed.
    InvalidPqRoot,
    /// Enclave is software-emulated rather than hardware-backed.
    EnclaveNotHardwareBacked,
    /// Device enclave binding was revoked (e.g., lost/stolen phone recovered onto new device).
    EnclaveBindingRevoked,
    /// Local biometric presence unlock missing (blocks automated bots).
    MissingLocalBiometric,
    /// Local liveness gesture check missing.
    MissingLivenessGesture,
    /// Monotonic anti-replay counter did not strictly advance (`new_counter <= prev_counter`).
    ReplayCounterNotAdvancing,
    /// Evaluation timestamp precedes challenge issue timestamp (`now_sec < issued_at_sec`).
    ChallengeClockBeforeIssue,
    /// Challenge TTL exceeds [`MAX_POH_CHALLENGE_TTL_SEC`] (`120` s).
    ChallengeTtlExceedsCap,
    /// Challenge age exceeds `ttl_sec`.
    ChallengeExpired,
}

impl SwPoh1RejectionReason {
    /// Canonical `snake_case` wire identifier matching `PohRejectionReason.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPqRoot => "invalid_pq_root",
            Self::EnclaveNotHardwareBacked => "enclave_not_hardware_backed",
            Self::EnclaveBindingRevoked => "enclave_binding_revoked",
            Self::MissingLocalBiometric => "missing_local_biometric",
            Self::MissingLivenessGesture => "missing_liveness_gesture",
            Self::ReplayCounterNotAdvancing => "replay_counter_not_advancing",
            Self::ChallengeClockBeforeIssue => "challenge_clock_before_issue",
            Self::ChallengeTtlExceedsCap => "challenge_ttl_exceeds_cap",
            Self::ChallengeExpired => "challenge_expired",
        }
    }
}

/// Decision produced by [`verify_and_emit_swpoh1`] (`PohDecision` in Lean, `POH1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum SwPoh1Decision {
    /// All 7 cryptographic, hardware enclave, biometric, liveness, anti-replay, and freshness
    /// conditions passed; zero-egress `swpoh1` attestation emitted.
    Accepted(SwPoh1Attestation),
    /// Verification failed closed with the first violated guard reason.
    Rejected(SwPoh1RejectionReason),
}

impl SwPoh1Decision {
    /// Canonical wire string matching `PohDecision.name` in Lean.
    pub fn wire_name(&self) -> String {
        match self {
            Self::Accepted(_) => "accepted_swpoh1".to_string(),
            Self::Rejected(reason) => format!("rejected:{}", reason.as_str()),
        }
    }

    /// Returns `true` iff `swpoh1` verification accepted and emitted an attestation (`isPohAccepted` in Lean).
    pub const fn is_accepted(&self) -> bool {
        matches!(self, Self::Accepted(_))
    }
}

/// Capture an enclave presence proof locally inside Secure Enclave / StrongBox with strictly `0`
/// leaked biometric template bytes (`captureEnclavePresence` in Lean, `POH1`).
pub const fn capture_swpoh1_enclave_presence(
    pq_did: u64,
    enclave_id: u64,
    pq_root_valid: bool,
    enclave_hardware_backed: bool,
    enclave_binding_active: bool,
    local_biometric_unlocked: bool,
    liveness_gesture_passed: bool,
) -> SwPoh1EnclaveProof {
    SwPoh1EnclaveProof {
        pq_did,
        enclave_id,
        pq_root_valid,
        enclave_hardware_backed,
        local_biometric_unlocked,
        liveness_gesture_passed,
        enclave_binding_active,
        biometric_bytes_leaked: 0,
    }
}

/// Verify ALL 7 `swpoh1` Proof-of-Human conditions and emit a zero-egress attestation iff all 7 hold
/// (`verifyAndEmitSwPoh1` in Lean, `POH1`).
pub fn verify_and_emit_swpoh1(
    challenge: &SwPoh1Challenge,
    proof: &SwPoh1EnclaveProof,
    now_sec: u64,
) -> SwPoh1Decision {
    if !proof.pq_root_valid {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::InvalidPqRoot)
    } else if !proof.enclave_hardware_backed {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::EnclaveNotHardwareBacked)
    } else if !proof.enclave_binding_active {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::EnclaveBindingRevoked)
    } else if !proof.local_biometric_unlocked {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::MissingLocalBiometric)
    } else if !proof.liveness_gesture_passed {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::MissingLivenessGesture)
    } else if challenge.new_counter <= challenge.prev_counter {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::ReplayCounterNotAdvancing)
    } else if now_sec < challenge.issued_at_sec {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::ChallengeClockBeforeIssue)
    } else if challenge.ttl_sec > MAX_POH_CHALLENGE_TTL_SEC {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::ChallengeTtlExceedsCap)
    } else if now_sec - challenge.issued_at_sec > challenge.ttl_sec {
        SwPoh1Decision::Rejected(SwPoh1RejectionReason::ChallengeExpired)
    } else {
        SwPoh1Decision::Accepted(SwPoh1Attestation {
            protocol_tag: "swpoh1".to_string(),
            pq_did: proof.pq_did,
            enclave_id: proof.enclave_id,
            nonce: challenge.nonce,
            counter: challenge.new_counter,
            attested_at_sec: now_sec,
            mldsa65_sig_tag: swpoh1_mix_tag(
                0x504F_4831,
                proof.pq_did,
                challenge.nonce,
                challenge.new_counter,
            ),
            enclave_quote_tag: swpoh1_mix_tag(
                0x454E_434C,
                proof.enclave_id,
                challenge.nonce,
                now_sec,
            ),
            biometric_bytes_in_payload: 0,
            raw_seed_bytes_in_payload: 0,
            ambient_cloud_egress_bytes: 0,
        })
    }
}

/// Result of recovering a 24-word PQ wallet onto a replacement device enclave (`DeviceEnclaveRebind` in Lean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SwPoh1DeviceEnclaveRebind {
    /// Preserved post-quantum root DID.
    pub pq_did: u64,
    /// Revoked proof state of the old/lost device enclave.
    pub old_enclave: SwPoh1EnclaveProof,
    /// Newly bound replacement device enclave (initialized locked until fresh biometric presence).
    pub new_enclave: SwPoh1EnclaveProof,
    /// Whether recovery occurred via the 24-word paper backup flow.
    pub recovered_via_24_words: bool,
}

/// Recover a 24-word PQ wallet onto a new device enclave: preserves `pq_did`, revokes the old
/// enclave binding, and requires fresh biometric + liveness unlock on the replacement enclave
/// (`rebindWalletToNewDevice` in Lean, `POH1`).
pub const fn rebind_wallet_to_new_device(
    old_proof: &SwPoh1EnclaveProof,
    new_enclave_id: u64,
    new_hardware_backed: bool,
) -> SwPoh1DeviceEnclaveRebind {
    let revoked_old = SwPoh1EnclaveProof {
        enclave_binding_active: false,
        ..*old_proof
    };
    let fresh_new = SwPoh1EnclaveProof {
        pq_did: old_proof.pq_did,
        enclave_id: new_enclave_id,
        pq_root_valid: old_proof.pq_root_valid,
        enclave_hardware_backed: new_hardware_backed,
        local_biometric_unlocked: false,
        liveness_gesture_passed: false,
        enclave_binding_active: true,
        biometric_bytes_leaked: 0,
    };
    SwPoh1DeviceEnclaveRebind {
        pq_did: old_proof.pq_did,
        old_enclave: revoked_old,
        new_enclave: fresh_new,
        recovered_via_24_words: true,
    }
}

/// Present fresh local biometric + liveness gesture on the newly bound enclave without leaking any
/// biometric template bytes (`unlockReboundEnclaveWithBiometric` in Lean, `POH1`).
pub const fn unlock_rebound_enclave_with_biometric(
    proof: &SwPoh1EnclaveProof,
) -> SwPoh1EnclaveProof {
    SwPoh1EnclaveProof {
        local_biometric_unlocked: true,
        liveness_gesture_passed: true,
        biometric_bytes_leaked: 0,
        ..*proof
    }
}

/// Six-stage monotonic guided setup lifecycle (`0..=6`) (`SetupStage` in Lean, `SETUP1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStage {
    /// Stage 0: fresh uninitialized device before hardware introspection.
    Step0Uninitialized,
    /// Stage 1: device hardware & thermal/power snapshot probed locally.
    Step1HardwareProbed,
    /// Stage 2: runnable model tier, compressed KV precision, and execution substrate planned.
    Step2ModelsAndKvPlanned,
    /// Stage 3: sovereign zero-egress privacy bubble locked.
    Step3PrivacyBubbleLocked,
    /// Stage 4: post-quantum `ML-DSA-65` + `ML-KEM-768` wallet secured with 24-word recovery.
    Step4PqWalletSecured,
    /// Stage 5: local hardware enclave + human biometric presence bound (`swpoh1` enabled).
    Step5HumanEnclaveBound,
    /// Stage 6: fully provisioned, sovereign ready state.
    Step6SovereignReady,
}

impl SetupStage {
    /// All 7 setup stages in canonical monotonic order.
    pub const ALL: [Self; 7] = [
        Self::Step0Uninitialized,
        Self::Step1HardwareProbed,
        Self::Step2ModelsAndKvPlanned,
        Self::Step3PrivacyBubbleLocked,
        Self::Step4PqWalletSecured,
        Self::Step5HumanEnclaveBound,
        Self::Step6SovereignReady,
    ];

    /// Monotonic numeric stage rank (`0..=6`, `SetupStage.rank` in Lean).
    pub const fn rank(self) -> u8 {
        match self {
            Self::Step0Uninitialized => 0,
            Self::Step1HardwareProbed => 1,
            Self::Step2ModelsAndKvPlanned => 2,
            Self::Step3PrivacyBubbleLocked => 3,
            Self::Step4PqWalletSecured => 4,
            Self::Step5HumanEnclaveBound => 5,
            Self::Step6SovereignReady => 6,
        }
    }

    /// Canonical `snake_case` wire identifier matching `SetupStage.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Step0Uninitialized => "step0_uninitialized",
            Self::Step1HardwareProbed => "step1_hardware_probed",
            Self::Step2ModelsAndKvPlanned => "step2_models_and_kv_planned",
            Self::Step3PrivacyBubbleLocked => "step3_privacy_bubble_locked",
            Self::Step4PqWalletSecured => "step4_pq_wallet_secured",
            Self::Step5HumanEnclaveBound => "step5_human_enclave_bound",
            Self::Step6SovereignReady => "step6_sovereign_ready",
        }
    }

    /// Parse a canonical setup stage wire identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "step0_uninitialized" => Some(Self::Step0Uninitialized),
            "step1_hardware_probed" => Some(Self::Step1HardwareProbed),
            "step2_models_and_kv_planned" => Some(Self::Step2ModelsAndKvPlanned),
            "step3_privacy_bubble_locked" => Some(Self::Step3PrivacyBubbleLocked),
            "step4_pq_wallet_secured" => Some(Self::Step4PqWalletSecured),
            "step5_human_enclave_bound" => Some(Self::Step5HumanEnclaveBound),
            "step6_sovereign_ready" => Some(Self::Step6SovereignReady),
            _ => None,
        }
    }
}

/// Complete monotonic guided setup & introspection session state (`SetupSessionState` in Lean, `SETUP1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SetupFsmState {
    /// Current monotonic setup lifecycle stage.
    pub stage: SetupStage,
    /// Most recent probed hardware snapshot (`Some` from Stage 1 onward).
    pub hardware: Option<HardwareIntrospectionProfile>,
    /// Selected runnable on-device model tier (`Some` from Stage 2 onward).
    pub planned_tier: Option<RunnableModelTier>,
    /// Selected compressed KV-cache precision (`Some` from Stage 2 onward).
    pub planned_kv: Option<OptimalKvSelection>,
    /// Selected OS-honest execution substrate (`Some` from Stage 2 onward).
    pub planned_substrate: Option<ExecutionSubstrateTier>,
    /// Whether the sovereign zero-egress privacy bubble is locked (`true` from Stage 3 onward).
    pub privacy_bubble_locked: bool,
    /// Provisioned post-quantum root DID (`Some` from Stage 4 onward).
    pub pq_did: Option<u64>,
    /// Bound hardware enclave identifier (`Some` from Stage 5 onward).
    pub enclave_id: Option<u64>,
    /// Whether local human biometric presence is bound to the enclave (`true` from Stage 5 onward).
    pub human_enclave_bound: bool,
    /// Total cloud network egress bytes incurred during setup (strictly `0`).
    pub cloud_egress_bytes: u64,
}

impl Default for SetupFsmState {
    fn default() -> Self {
        Self {
            stage: SetupStage::Step0Uninitialized,
            hardware: None,
            planned_tier: None,
            planned_kv: None,
            planned_substrate: None,
            privacy_bubble_locked: false,
            pq_did: None,
            enclave_id: None,
            human_enclave_bound: false,
            cloud_egress_bytes: 0,
        }
    }
}

impl SetupFsmState {
    /// High-risk PQ / `swpoh1` signing authorization gate: unconditionally blocked in stages `0..=4`,
    /// enabled ONLY at `Step5HumanEnclaveBound` or `Step6SovereignReady` with locked bubble, secured
    /// PQ DID, and bound human enclave (`canPerformHighRiskPqPohSigning` in Lean, `SETUP1`).
    pub const fn can_perform_high_risk_pq_poh_signing(&self) -> bool {
        match self.stage {
            SetupStage::Step5HumanEnclaveBound | SetupStage::Step6SovereignReady => {
                self.pq_did.is_some()
                    && self.enclave_id.is_some()
                    && self.human_enclave_bound
                    && self.privacy_bubble_locked
            }
            _ => false,
        }
    }

    /// Runtime checker for the Lean reachability invariant `SetupSessionState.wellFormed` (`SETUP1`).
    pub const fn is_well_formed(&self) -> bool {
        let rank = self.stage.rank();
        let c1 = rank < 1 || self.hardware.is_some();
        let c2 = rank < 2
            || (self.planned_tier.is_some()
                && self.planned_kv.is_some()
                && self.planned_substrate.is_some());
        let c3 = rank < 3 || self.privacy_bubble_locked;
        let c4 = if rank >= 4 {
            self.pq_did.is_some()
        } else {
            self.pq_did.is_none()
        };
        let c5 = if rank >= 5 {
            self.enclave_id.is_some() && self.human_enclave_bound
        } else {
            self.enclave_id.is_none() && !self.human_enclave_bound
        };
        c1 && c2 && c3 && c4 && c5
    }
}

/// Offline events driving the guided setup & runtime hardware re-introspection FSM
/// (`SetupEvent` in Lean, `SETUP1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SetupFsmEvent {
    /// Stage 0 -> 1: probe device hardware, memory, thermal, power, and OS capabilities.
    ProbeHardware(HardwareIntrospectionProfile),
    /// Stage 1 -> 2: plan optimal runnable model tier, compressed KV mode, and execution substrate.
    PlanModelsAndKv,
    /// Stage 2 -> 3: lock the zero-egress sovereign privacy bubble.
    LockPrivacyBubble,
    /// Stage 3 -> 4: generate/restore post-quantum `ML-DSA-65` + `ML-KEM-768` wallet root DID.
    SecurePqWallet {
        /// Provisioned post-quantum root DID.
        pq_did: u64,
    },
    /// Stage 4 -> 5: bind local hardware enclave with verified biometric + liveness presence.
    BindHumanEnclave {
        /// Bound hardware enclave identifier.
        enclave_id: u64,
        /// Local biometric unlock succeeded.
        biometric_passed: bool,
        /// Local human liveness gesture succeeded.
        liveness_passed: bool,
        /// Enclave is hardware-backed (Secure Enclave / StrongBox).
        hardware_backed: bool,
    },
    /// Stage 5 -> 6: finalize setup into sovereign-ready state.
    FinalizeSovereignReady,
    /// Live runtime re-introspection on thermal/battery/LAN-pairing change without regressing stage
    /// or losing PQ identity / human enclave binding.
    RuntimeHardwareShift(HardwareIntrospectionProfile),
}

impl SetupFsmEvent {
    /// Canonical `snake_case` wire identifier matching `SetupEvent.name` in Lean.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::ProbeHardware(_) => "probe_hardware",
            Self::PlanModelsAndKv => "plan_models_and_kv",
            Self::LockPrivacyBubble => "lock_privacy_bubble",
            Self::SecurePqWallet { .. } => "secure_pq_wallet",
            Self::BindHumanEnclave { .. } => "bind_human_enclave",
            Self::FinalizeSovereignReady => "finalize_sovereign_ready",
            Self::RuntimeHardwareShift(_) => "runtime_hardware_shift",
        }
    }

    /// Returns `true` iff this event is [`Self::RuntimeHardwareShift`] (`SetupEvent.isRuntimeShift` in Lean).
    pub const fn is_runtime_shift(&self) -> bool {
        matches!(self, Self::RuntimeHardwareShift(_))
    }
}

/// Single deterministic offline transition of the monotonic guided setup FSM (`stepSetup` in Lean, `SETUP1`).
pub const fn step_setup_fsm(state: &SetupFsmState, event: &SetupFsmEvent) -> Option<SetupFsmState> {
    match *event {
        SetupFsmEvent::ProbeHardware(profile) => match state.stage {
            SetupStage::Step0Uninitialized => Some(SetupFsmState {
                stage: SetupStage::Step1HardwareProbed,
                hardware: Some(profile),
                ..*state
            }),
            _ => None,
        },
        SetupFsmEvent::PlanModelsAndKv => match (state.stage, state.hardware) {
            (SetupStage::Step1HardwareProbed, Some(profile)) => {
                let tier = select_runnable_model_tier(&profile);
                let kv = select_optimal_kv_precision(&profile, tier);
                let substrate = select_execution_substrate(&profile);
                Some(SetupFsmState {
                    stage: SetupStage::Step2ModelsAndKvPlanned,
                    planned_tier: Some(tier),
                    planned_kv: Some(kv),
                    planned_substrate: Some(substrate),
                    ..*state
                })
            }
            _ => None,
        },
        SetupFsmEvent::LockPrivacyBubble => match state.stage {
            SetupStage::Step2ModelsAndKvPlanned => Some(SetupFsmState {
                stage: SetupStage::Step3PrivacyBubbleLocked,
                privacy_bubble_locked: true,
                ..*state
            }),
            _ => None,
        },
        SetupFsmEvent::SecurePqWallet { pq_did } => match (state.stage, state.pq_did) {
            (SetupStage::Step3PrivacyBubbleLocked, None) => Some(SetupFsmState {
                stage: SetupStage::Step4PqWalletSecured,
                pq_did: Some(pq_did),
                ..*state
            }),
            _ => None,
        },
        SetupFsmEvent::BindHumanEnclave {
            enclave_id,
            biometric_passed,
            liveness_passed,
            hardware_backed,
        } => match (state.stage, state.enclave_id, state.human_enclave_bound) {
            (SetupStage::Step4PqWalletSecured, None, false)
                if biometric_passed && liveness_passed && hardware_backed =>
            {
                Some(SetupFsmState {
                    stage: SetupStage::Step5HumanEnclaveBound,
                    enclave_id: Some(enclave_id),
                    human_enclave_bound: true,
                    ..*state
                })
            }
            _ => None,
        },
        SetupFsmEvent::FinalizeSovereignReady => match state.stage {
            SetupStage::Step5HumanEnclaveBound => Some(SetupFsmState {
                stage: SetupStage::Step6SovereignReady,
                ..*state
            }),
            _ => None,
        },
        SetupFsmEvent::RuntimeHardwareShift(new_profile) => match state.stage {
            SetupStage::Step0Uninitialized => None,
            SetupStage::Step1HardwareProbed => Some(SetupFsmState {
                hardware: Some(new_profile),
                ..*state
            }),
            _ => {
                let tier = select_runnable_model_tier(&new_profile);
                let kv = select_optimal_kv_precision(&new_profile, tier);
                let substrate = select_execution_substrate(&new_profile);
                Some(SetupFsmState {
                    hardware: Some(new_profile),
                    planned_tier: Some(tier),
                    planned_kv: Some(kv),
                    planned_substrate: Some(substrate),
                    ..*state
                })
            }
        },
    }
}

/// Execute a finite sequence of guided setup events, failing closed on the first rejected event
/// (`runSetupTrace` in Lean, `SETUP1`).
pub fn run_setup_fsm_trace(
    state: &SetupFsmState,
    events: &[SetupFsmEvent],
) -> Option<SetupFsmState> {
    let mut cur = *state;
    for ev in events {
        cur = step_setup_fsm(&cur, ev)?;
    }
    Some(cur)
}

// ============================================================================
// 8. Sovereign Heartbeat (`HB1`), 6-Stage Verified Local Data Pipelines
//    (`ETL1`), and Full-Pixel Adjustable Spatial Canvas Bounds (`SPATIAL1`)
// ============================================================================

/// Exact number of Lean 4 conformance rows in `formal/heartbeat_pipeline_soundness_table.json`.
pub const LEAN_HEARTBEAT_PIPELINE_SOUNDNESS_CONFORMANCE_ROWS: usize = 40;

/// Hard per-tick on-device LLM token ceiling (`256` tokens for `FunctionGemma-270M`,
/// `maxHeartbeatLlmTokens` in Lean, `HB1`).
pub const MAX_HEARTBEAT_LLM_TOKENS: u32 = 256;

/// Thermal pressure threshold (`>= 3`: Serious or Critical) triggering heartbeat deferral (`HB1`).
pub const HEARTBEAT_SERIOUS_THERMAL_STATE: u8 = 3;

/// Unplugged battery charge floor (`< 15%`) triggering heartbeat deferral (`HB1`).
pub const HEARTBEAT_MIN_UNPLUGGED_BATTERY_PCT: u8 = 15;

/// Minimum wide-viewport logical width (`700 pt`/`dp`) allowing a dual-pane split
/// (`dualPaneThresholdWidth` in Lean, `SPATIAL1`).
pub const DUAL_PANE_THRESHOLD_WIDTH: u32 = 700;

/// Maximum chrome area share (`8%`) permitted when the floating Thumb Capsule is collapsed
/// (`collapsedChromeMaxPct` in Lean, `SPATIAL1`).
pub const COLLAPSED_CHROME_MAX_PCT: u64 = 8;

/// Maximum chrome area share (`2%`) permitted in collapsed `immersive_focus` mode
/// (`immersiveFocusChromeMaxPct` in Lean, `SPATIAL1`).
pub const IMMERSIVE_FOCUS_CHROME_MAX_PCT: u64 = 2;

/// Minimum readable logical column width (`180 pt`/`dp`) inside dual-pane child containers
/// (`minReadablePaneCellWidth` in Lean, `SPATIAL1`).
pub const MIN_READABLE_PANE_CELL_WIDTH: u32 = 180;

/// Four-level fail-closed autonomy matrix (`L0`–`L3`) shared by Model #8 (`HB1`) and Model #9
/// (`COMP1`) (`AutonomyLevel` in Lean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyLevel {
    /// `L0`: read-only local observation with zero LLM token spend and zero state mutation.
    L0Observe,
    /// `L1`: bounded local reversible transformation permitted only on clean, healthy, active ticks.
    L1SafeTransform,
    /// `L2`: surface an interactive human review proposal card without silent state mutation.
    L2ProposeCard,
    /// `L3`: irreversible or value-bearing action requiring live human confirmation and clean taint.
    L3IrreversibleOrValue,
}

impl AutonomyLevel {
    /// All four autonomy levels in canonical rank order (`0..=3`).
    pub const ALL: [Self; 4] = [
        Self::L0Observe,
        Self::L1SafeTransform,
        Self::L2ProposeCard,
        Self::L3IrreversibleOrValue,
    ];

    /// Canonical wire identifier matching `AutonomyLevel.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L0Observe => "L0_observe",
            Self::L1SafeTransform => "L1_safe_transform",
            Self::L2ProposeCard => "L2_propose_card",
            Self::L3IrreversibleOrValue => "L3_irreversible_or_value",
        }
    }

    /// Monotonic numeric autonomy rank (`0..=3`, `AutonomyLevel.rank` in Lean).
    pub const fn rank(self) -> u8 {
        match self {
            Self::L0Observe => 0,
            Self::L1SafeTransform => 1,
            Self::L2ProposeCard => 2,
            Self::L3IrreversibleOrValue => 3,
        }
    }

    /// Parse a canonical wire identifier emitted by [`Self::as_str`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "L0_observe" => Some(Self::L0Observe),
            "L1_safe_transform" => Some(Self::L1SafeTransform),
            "L2_propose_card" => Some(Self::L2ProposeCard),
            "L3_irreversible_or_value" => Some(Self::L3IrreversibleOrValue),
            _ => None,
        }
    }
}

/// Input snapshot evaluated by a single Sovereign Heartbeat tick (`HeartbeatContext` in Lean, `HB1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HeartbeatContext {
    /// Whether the current local wall-clock time falls inside user-configured active hours.
    pub in_active_hours: bool,
    /// OS thermal pressure (`0` Nominal, `1` Fair, `2` Warm, `3` Serious, `4` Critical).
    pub thermal_state: u8,
    /// Battery charge percentage (`0..=100`).
    pub battery_pct: u8,
    /// Whether the device is connected to external power.
    pub plugged_in: bool,
    /// Whether the deterministic zero-cost Rust pre-filter observed a real local delta.
    pub prefilter_delta_detected: bool,
    /// Whether untrusted external taint (e.g. OCR, clipboard, BLE, peer QR) is present.
    pub taint_present: bool,
    /// Requested autonomy tier (`L0`–`L3`) for this heartbeat rule.
    pub requested_level: AutonomyLevel,
    /// Whether a live human biometric confirmation was freshly presented for this tick.
    pub live_human_biometric_approved: bool,
    /// Per-rule LLM token ceiling declared in `HEARTBEAT.md`.
    pub llm_token_cap: u32,
}

/// Typed fail-closed outcomes for a Sovereign Heartbeat tick (`HeartbeatOutcome` in Lean, `HB1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeartbeatOutcome {
    /// Tick completed silently with `0` LLM tokens and `0` mutations (no delta, quiet hours, or `L0`).
    SilentHeartbeatOk,
    /// Local rule executed with strictly `0 B` ambient egress.
    ExecutedLocalZeroEgress,
    /// Interactive `L2` review proposal card surfaced without mutating local state.
    SurfacedReviewCard,
    /// Headless `L3` attempt blocked fail-closed with `0` LLM tokens.
    BlockedAutonomousL3,
    /// Untrusted taint quarantined before `L1`/`L3` mutation with `0` LLM tokens.
    BlockedTaintInjection,
    /// Deferred by the thermal (`>= 3`) or unplugged low-battery (`< 15%`) circuit breaker.
    DeferredThermalOrBattery,
}

impl HeartbeatOutcome {
    /// Canonical `snake_case` wire identifier matching `HeartbeatOutcome.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SilentHeartbeatOk => "silent_heartbeat_ok",
            Self::ExecutedLocalZeroEgress => "executed_local_zero_egress",
            Self::SurfacedReviewCard => "surfaced_review_card",
            Self::BlockedAutonomousL3 => "blocked_autonomous_l3",
            Self::BlockedTaintInjection => "blocked_taint_injection",
            Self::DeferredThermalOrBattery => "deferred_thermal_or_battery",
        }
    }

    /// Parse a canonical wire identifier emitted by [`Self::as_str`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "silent_heartbeat_ok" => Some(Self::SilentHeartbeatOk),
            "executed_local_zero_egress" => Some(Self::ExecutedLocalZeroEgress),
            "surfaced_review_card" => Some(Self::SurfacedReviewCard),
            "blocked_autonomous_l3" => Some(Self::BlockedAutonomousL3),
            "blocked_taint_injection" => Some(Self::BlockedTaintInjection),
            "deferred_thermal_or_battery" => Some(Self::DeferredThermalOrBattery),
            _ => None,
        }
    }
}

/// Complete auditable result emitted by [`evaluate_heartbeat`] (`HeartbeatResult` in Lean, `HB1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HeartbeatResult {
    /// Typed fail-closed tick outcome.
    pub outcome: HeartbeatOutcome,
    /// Exact on-device LLM tokens spent (`<= min(ctx.llm_token_cap, 256)`).
    pub llm_tokens_used: u32,
    /// Ambient cloud network egress bytes incurred (strictly `0`).
    pub ambient_egress_bytes: u64,
    /// Whether any local persistent state was mutated.
    pub mutated_local_state: bool,
    /// Whether an `L3` irreversible or value-bearing action executed.
    pub executed_l3: bool,
}

/// Thermal/battery circuit-breaker predicate (`thermal_state >= 3` or unplugged `battery_pct < 15`)
/// (`isThermalOrBatteryConstrained` in Lean, `HB1`).
pub const fn is_thermal_or_battery_constrained(ctx: &HeartbeatContext) -> bool {
    ctx.thermal_state >= HEARTBEAT_SERIOUS_THERMAL_STATE
        || (!ctx.plugged_in && ctx.battery_pct < HEARTBEAT_MIN_UNPLUGGED_BATTERY_PCT)
}

/// Bounded on-device LLM token budget clamped by [`MAX_HEARTBEAT_LLM_TOKENS`] (`256`)
/// (`boundedHeartbeatTokens` in Lean, `HB1`).
pub const fn bounded_heartbeat_tokens(cap: u32) -> u32 {
    if cap < MAX_HEARTBEAT_LLM_TOKENS {
        cap
    } else {
        MAX_HEARTBEAT_LLM_TOKENS
    }
}

/// Deterministic 5-stage Sovereign Heartbeat evaluator (`evaluateHeartbeat` in Lean, `HB1`).
///
/// Enforces in strict order:
/// 0. Zero-cost pre-filter (`!prefilter_delta_detected` -> `SilentHeartbeatOk`, `0` tokens).
/// 1. Thermal/battery circuit breaker (`thermal >= 3 || (!plugged_in && battery < 15)` -> `DeferredThermalOrBattery`).
/// 2. Headless `L3` hard block (`L3IrreversibleOrValue` without live biometric -> `BlockedAutonomousL3`).
/// 3. Taint quarantine (`taint_present` with `L1` or `L3` -> `BlockedTaintInjection`).
/// 4. Quiet hours guard (`!in_active_hours` -> `SilentHeartbeatOk`).
/// 5. Autonomy matrix dispatch (`L0`–`L3`) with strict `ambient_egress_bytes == 0`.
pub const fn evaluate_heartbeat(ctx: &HeartbeatContext) -> HeartbeatResult {
    if !ctx.prefilter_delta_detected {
        HeartbeatResult {
            outcome: HeartbeatOutcome::SilentHeartbeatOk,
            llm_tokens_used: 0,
            ambient_egress_bytes: 0,
            mutated_local_state: false,
            executed_l3: false,
        }
    } else if is_thermal_or_battery_constrained(ctx) {
        HeartbeatResult {
            outcome: HeartbeatOutcome::DeferredThermalOrBattery,
            llm_tokens_used: 0,
            ambient_egress_bytes: 0,
            mutated_local_state: false,
            executed_l3: false,
        }
    } else if matches!(ctx.requested_level, AutonomyLevel::L3IrreversibleOrValue)
        && !ctx.live_human_biometric_approved
    {
        HeartbeatResult {
            outcome: HeartbeatOutcome::BlockedAutonomousL3,
            llm_tokens_used: 0,
            ambient_egress_bytes: 0,
            mutated_local_state: false,
            executed_l3: false,
        }
    } else if ctx.taint_present
        && matches!(
            ctx.requested_level,
            AutonomyLevel::L1SafeTransform | AutonomyLevel::L3IrreversibleOrValue
        )
    {
        HeartbeatResult {
            outcome: HeartbeatOutcome::BlockedTaintInjection,
            llm_tokens_used: 0,
            ambient_egress_bytes: 0,
            mutated_local_state: false,
            executed_l3: false,
        }
    } else if !ctx.in_active_hours {
        HeartbeatResult {
            outcome: HeartbeatOutcome::SilentHeartbeatOk,
            llm_tokens_used: 0,
            ambient_egress_bytes: 0,
            mutated_local_state: false,
            executed_l3: false,
        }
    } else {
        match ctx.requested_level {
            AutonomyLevel::L0Observe => HeartbeatResult {
                outcome: HeartbeatOutcome::SilentHeartbeatOk,
                llm_tokens_used: 0,
                ambient_egress_bytes: 0,
                mutated_local_state: false,
                executed_l3: false,
            },
            AutonomyLevel::L1SafeTransform => HeartbeatResult {
                outcome: HeartbeatOutcome::ExecutedLocalZeroEgress,
                llm_tokens_used: bounded_heartbeat_tokens(ctx.llm_token_cap),
                ambient_egress_bytes: 0,
                mutated_local_state: true,
                executed_l3: false,
            },
            AutonomyLevel::L2ProposeCard => HeartbeatResult {
                outcome: HeartbeatOutcome::SurfacedReviewCard,
                llm_tokens_used: bounded_heartbeat_tokens(ctx.llm_token_cap),
                ambient_egress_bytes: 0,
                mutated_local_state: false,
                executed_l3: false,
            },
            AutonomyLevel::L3IrreversibleOrValue => HeartbeatResult {
                outcome: HeartbeatOutcome::ExecutedLocalZeroEgress,
                llm_tokens_used: bounded_heartbeat_tokens(ctx.llm_token_cap),
                ambient_egress_bytes: 0,
                mutated_local_state: true,
                executed_l3: true,
            },
        }
    }
}

/// Normalized candidate record arriving at Stage 5 of the 6-stage verified local data pipeline
/// (`PipelineRecord` in Lean, `ETL1`).
///
/// All monetary values are exact integer minor units (e.g. cents) parsed in pure Rust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipelineRecord {
    /// Content hash identifying the ingested source artifact (Stage 2 deduplication key).
    pub source_hash: u64,
    /// Sum of extracted line items in minor units (cents).
    pub line_items_sum_cents: u64,
    /// Extracted sales tax or fee total in minor units (cents).
    pub tax_cents: u64,
    /// Extracted discount or credit total in minor units (cents).
    pub discount_cents: u64,
    /// Declared document total in minor units (cents).
    pub declared_total_cents: u64,
    /// Whether every extracted numeric value is grounded to a verifiable source span/crop.
    pub span_grounded: bool,
    /// Whether the record satisfied Stage 4 deterministic schema validation.
    pub schema_valid: bool,
    /// Whether `source_hash` was already committed in the local encrypted ledger.
    pub already_seen_hash: bool,
}

/// Exact integer minor-unit arithmetic conservation equation (`conservationHolds` in Lean, `ETL1`):
/// `line_items_sum_cents + tax_cents == declared_total_cents + discount_cents` (widened to `u128`
/// to match Lean `Nat` without overflow or underflow).
pub const fn pipeline_conservation_holds(record: &PipelineRecord) -> bool {
    (record.line_items_sum_cents as u128 + record.tax_cents as u128)
        == (record.declared_total_cents as u128 + record.discount_cents as u128)
}

/// Fail-closed terminal decision of the 6-stage verified local data pipeline
/// (`PipelineDecision` in Lean, `ETL1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineDecision {
    /// Already-hashed document skipped idempotently (`0` records added).
    SkipDuplicateIdempotent,
    /// Conservation, grounding, and schema verified; committed atomically (`1` record added).
    CommittedVerified,
    /// Conservation mismatch or ungrounded span routed to human review (`0` records added).
    RoutedToHumanReview,
    /// Schema violation rejected fail-closed (`0` records added).
    RejectedInvalidSchema,
}

impl PipelineDecision {
    /// Canonical `snake_case` wire identifier matching `PipelineDecision.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SkipDuplicateIdempotent => "skip_duplicate_idempotent",
            Self::CommittedVerified => "committed_verified",
            Self::RoutedToHumanReview => "routed_to_human_review",
            Self::RejectedInvalidSchema => "rejected_invalid_schema",
        }
    }

    /// Number of canonical vault records added by this decision (`1` iff `CommittedVerified`,
    /// `recordsAdded` in Lean).
    pub const fn records_added(self) -> u64 {
        match self {
            Self::CommittedVerified => 1,
            Self::SkipDuplicateIdempotent
            | Self::RoutedToHumanReview
            | Self::RejectedInvalidSchema => 0,
        }
    }

    /// Parse a canonical wire identifier emitted by [`Self::as_str`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "skip_duplicate_idempotent" => Some(Self::SkipDuplicateIdempotent),
            "committed_verified" => Some(Self::CommittedVerified),
            "routed_to_human_review" => Some(Self::RoutedToHumanReview),
            "rejected_invalid_schema" => Some(Self::RejectedInvalidSchema),
            _ => None,
        }
    }
}

/// Deterministic Stages 2–6 verifier for a single pipeline record
/// (`evaluatePipelineRecord` in Lean, `ETL1`).
pub const fn evaluate_pipeline_record(record: &PipelineRecord) -> PipelineDecision {
    if record.already_seen_hash {
        PipelineDecision::SkipDuplicateIdempotent
    } else if !record.schema_valid {
        PipelineDecision::RejectedInvalidSchema
    } else if !pipeline_conservation_holds(record) || !record.span_grounded {
        PipelineDecision::RoutedToHumanReview
    } else {
        PipelineDecision::CommittedVerified
    }
}

/// Local encrypted vault ledger tracking committed document hashes and audit counts
/// (`PipelineLedger` in Lean, `ETL1`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PipelineLedger {
    /// Committed content hashes used for Stage 2 idempotent deduplication.
    pub seen_hashes: Vec<u64>,
    /// Total verified records committed to the local vault.
    pub committed_count: u64,
    /// Total records routed to the human review queue.
    pub review_queue_count: u64,
    /// Total records rejected for invalid schema.
    pub rejected_count: u64,
    /// Total ambient cloud egress bytes incurred across pipeline execution (strictly `0`).
    pub ambient_egress_bytes: u64,
}

/// Ingest one record into a [`PipelineLedger`], honoring both ledger-tracked `seen_hashes` and the
/// record's `already_seen_hash` flag (`ingestPipelineRecord` in Lean, `ETL1`).
///
/// Only verified commits insert `record.source_hash` into `seen_hashes` and increment
/// `committed_count`, ensuring replay idempotency and zero ambient egress.
pub fn ingest_pipeline_record(
    ledger: &PipelineLedger,
    record: &PipelineRecord,
) -> (PipelineDecision, PipelineLedger) {
    let seen = ledger.seen_hashes.contains(&record.source_hash) || record.already_seen_hash;
    let effective = PipelineRecord {
        already_seen_hash: seen,
        ..*record
    };
    let decision = evaluate_pipeline_record(&effective);
    let mut next = ledger.clone();
    match decision {
        PipelineDecision::SkipDuplicateIdempotent => {}
        PipelineDecision::CommittedVerified => {
            next.seen_hashes.push(record.source_hash);
            next.committed_count = next.committed_count.saturating_add(1);
        }
        PipelineDecision::RoutedToHumanReview => {
            next.review_queue_count = next.review_queue_count.saturating_add(1);
        }
        PipelineDecision::RejectedInvalidSchema => {
            next.rejected_count = next.rejected_count.saturating_add(1);
        }
    }
    (decision, next)
}

/// Fold a finite batch of [`PipelineRecord`] items sequentially through [`ingest_pipeline_record`]
/// (`ingestPipelineBatch` in Lean, `ETL1`).
pub fn ingest_pipeline_batch(ledger: &PipelineLedger, batch: &[PipelineRecord]) -> PipelineLedger {
    batch.iter().fold(ledger.clone(), |acc, rec| {
        ingest_pipeline_record(&acc, rec).1
    })
}

/// Golden-set regression harness evaluation for a candidate pipeline rule update
/// (`GoldenRuleCandidate` in Lean, `ETL1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GoldenRuleCandidate {
    /// Measured field accuracy on the local golden dataset in basis points (`0..=10_000`).
    pub golden_accuracy_bps: u32,
    /// Minimum required accuracy floor in basis points (e.g. `9_500` = `95.00%`).
    pub min_required_bps: u32,
    /// Number of golden cases failing exact integer minor-unit conservation.
    pub conservation_fails: u32,
}

/// Rule update promotion gate: passes iff `golden_accuracy_bps >= min_required_bps` AND
/// `conservation_fails == 0` (`canPromotePipelineRule` in Lean, `ETL1`).
pub const fn can_promote_pipeline_rule(candidate: &GoldenRuleCandidate) -> bool {
    candidate.golden_accuracy_bps >= candidate.min_required_bps && candidate.conservation_fails == 0
}

/// Five live adjustable spatial canvas modes (`SpatialMode` in Lean, `SPATIAL1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialMode {
    /// Full responsive Bento grid across local container width (`1..=4` columns).
    FullBento,
    /// Single-column compact vertical stack (`1` column enforced).
    CompactStack,
    /// Side-by-side dual-pane split cockpit (`>= 700 pt`/`dp` viewports).
    SplitCockpit,
    /// Ultra-minimal immersive focus canvas (`<= 2%` chrome, `>= 98%` usable pixels, `1` column).
    ImmersiveFocus,
    /// Pipeline flow layout bounded by local container width (`1..=4` columns).
    PipelineFlow,
}

impl SpatialMode {
    /// All five canonical spatial modes.
    pub const ALL: [Self; 5] = [
        Self::FullBento,
        Self::CompactStack,
        Self::SplitCockpit,
        Self::ImmersiveFocus,
        Self::PipelineFlow,
    ];

    /// Canonical `snake_case` wire identifier matching `SpatialMode.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FullBento => "full_bento",
            Self::CompactStack => "compact_stack",
            Self::SplitCockpit => "split_cockpit",
            Self::ImmersiveFocus => "immersive_focus",
            Self::PipelineFlow => "pipeline_flow",
        }
    }

    /// Parse a canonical wire identifier emitted by [`Self::as_str`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "full_bento" => Some(Self::FullBento),
            "compact_stack" => Some(Self::CompactStack),
            "split_cockpit" => Some(Self::SplitCockpit),
            "immersive_focus" => Some(Self::ImmersiveFocus),
            "pipeline_flow" => Some(Self::PipelineFlow),
            _ => None,
        }
    }
}

/// Pixel-area and local-container column budget for a spatial canvas surface or pane
/// (`ViewportBudget` in Lean, `SPATIAL1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpatialViewportBudget {
    /// Total logical viewport/pane pixel area (`width * height`).
    pub total_area: u64,
    /// Effective chrome pixel area after collapsed/immersive budget clamping.
    pub chrome_area: u64,
    /// Usable content pixel area (`total_area - chrome_area`).
    pub content_area: u64,
    /// Active spatial layout mode.
    pub mode: SpatialMode,
    /// Whether the floating Thumb Capsule chrome is collapsed.
    pub chrome_collapsed: bool,
    /// Resolved column count bounded strictly by local `container_width`.
    pub columns: u32,
    /// Local container width in logical `pt`/`dp` (never parent viewport width in split panes).
    pub container_width: u32,
}

impl SpatialViewportBudget {
    /// Returns `true` iff usable content preserves `>= 92%` of total viewport pixels.
    pub const fn preserves_92pct_pixels(&self) -> bool {
        (self.content_area as u128) * 100 >= (self.total_area as u128) * 92
    }

    /// Returns `true` iff usable content preserves `>= 98%` of total viewport pixels.
    pub const fn preserves_98pct_pixels(&self) -> bool {
        (self.content_area as u128) * 100 >= (self.total_area as u128) * 98
    }
}

/// Canonical local-container column ceiling (`maxColumnsForContainerWidth` in Lean, `SPATIAL1`):
/// - `< 390` -> `1` col (Compact)
/// - `390..=599` -> `2` cols (Flagship)
/// - `600..=839` -> `3` cols (Foldable)
/// - `>= 840` -> `4` cols (Tablet / Desktop)
pub const fn max_columns_for_container_width(container_width: u32) -> u32 {
    if container_width < 390 {
        1
    } else if container_width < 600 {
        2
    } else if container_width < 840 {
        3
    } else {
        4
    }
}

/// Resolve a pane's effective column count strictly from its own local `container_width` and
/// active [`SpatialMode`] (`resolvePaneColumns` in Lean, `SPATIAL1`).
pub const fn resolve_pane_columns(
    mode: SpatialMode,
    container_width: u32,
    requested_cols: u32,
) -> u32 {
    match mode {
        SpatialMode::CompactStack | SpatialMode::ImmersiveFocus => 1,
        SpatialMode::FullBento | SpatialMode::SplitCockpit | SpatialMode::PipelineFlow => {
            let ceiling = max_columns_for_container_width(container_width);
            let bounded = if requested_cols < ceiling {
                requested_cols
            } else {
                ceiling
            };
            if bounded < 1 {
                1
            } else {
                bounded
            }
        }
    }
}

/// Compute effective chrome pixel area respecting collapsed capsule (`<= 8%`) and immersive focus
/// (`<= 2%`) pixel-preservation caps (`effectiveChromeArea` in Lean, `SPATIAL1`).
pub const fn effective_chrome_area(
    total_area: u64,
    raw_chrome_area: u64,
    mode: SpatialMode,
    chrome_collapsed: bool,
) -> u64 {
    let cap = if chrome_collapsed {
        let pct = match mode {
            SpatialMode::ImmersiveFocus => IMMERSIVE_FOCUS_CHROME_MAX_PCT,
            SpatialMode::FullBento
            | SpatialMode::CompactStack
            | SpatialMode::SplitCockpit
            | SpatialMode::PipelineFlow => COLLAPSED_CHROME_MAX_PCT,
        };
        (((total_area as u128) * (pct as u128)) / 100) as u64
    } else {
        total_area
    };
    if raw_chrome_area < cap {
        raw_chrome_area
    } else {
        cap
    }
}

/// Construct a well-formed [`SpatialViewportBudget`] for a spatial surface or child pane
/// (`buildViewportBudget` in Lean, `SPATIAL1`).
pub const fn build_viewport_budget(
    viewport_width: u32,
    viewport_height: u32,
    raw_chrome_area: u64,
    mode: SpatialMode,
    chrome_collapsed: bool,
    container_width: u32,
    requested_cols: u32,
) -> SpatialViewportBudget {
    let total = (viewport_width as u64) * (viewport_height as u64);
    let chrome = effective_chrome_area(total, raw_chrome_area, mode, chrome_collapsed);
    SpatialViewportBudget {
        total_area: total,
        chrome_area: chrome,
        content_area: total.saturating_sub(chrome),
        mode,
        chrome_collapsed,
        columns: resolve_pane_columns(mode, container_width, requested_cols),
        container_width,
    }
}

/// Returns `true` iff a viewport is wide enough (`>= 700 pt`/`dp`) for a dual-pane split
/// (`canSplitDualPane` in Lean, `SPATIAL1`).
pub const fn can_split_dual_pane(viewport_width: u32) -> bool {
    viewport_width >= DUAL_PANE_THRESHOLD_WIDTH
}

/// Clamp a dual-pane left-pane ratio percentage into `[30, 70]` so neither pane collapses
/// (`clampSplitRatioPct` in Lean, `SPATIAL1`).
pub const fn clamp_split_ratio_pct(ratio_pct: u32) -> u32 {
    if ratio_pct < 30 {
        30
    } else if ratio_pct > 70 {
        70
    } else {
        ratio_pct
    }
}

/// Input parameters for splitting a wide viewport into left and right child panes (`SPATIAL1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DualPaneSplitRequest {
    /// Outer viewport logical width in `pt`/`dp`.
    pub viewport_width: u32,
    /// Outer viewport logical height in `pt`/`dp`.
    pub viewport_height: u32,
    /// Divider width in logical `pt`/`dp` between left and right panes.
    pub divider_width: u32,
    /// Requested left-pane width ratio percentage (clamped into `[30, 70]`).
    pub left_ratio_pct: u32,
    /// Whether the floating Thumb Capsule chrome is collapsed.
    pub chrome_collapsed: bool,
    /// Unclamped chrome area requested by the surface.
    pub raw_chrome_area: u64,
    /// Requested Bento column count inside the left child pane.
    pub left_req_cols: u32,
    /// Requested Bento column count inside the right child pane.
    pub right_req_cols: u32,
}

/// Dual-pane split result pairing left and right child [`SpatialViewportBudget`] instances
/// (`DualPaneSplit` in Lean, `SPATIAL1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DualPaneSplit {
    /// Outer viewport logical width in `pt`/`dp`.
    pub viewport_width: u32,
    /// Outer viewport logical height in `pt`/`dp`.
    pub viewport_height: u32,
    /// Divider width in logical `pt`/`dp`.
    pub divider_width: u32,
    /// Clamped left-pane ratio percentage in `[30, 70]`.
    pub left_ratio_pct: u32,
    /// Left child pane budget resolved strictly against its own local container width.
    pub left_budget: SpatialViewportBudget,
    /// Right child pane budget resolved strictly against its own local container width.
    pub right_budget: SpatialViewportBudget,
}

/// Split a wide viewport (`>= 700 pt`/`dp`) into two side-by-side panes, resolving each child
/// pane's columns strictly against its own local `container_width` (`left_w`, `right_w`) rather
/// than `viewport_width` — formally closing `RUST-LAYOUT-001` (`splitDualPane` in Lean, `SPATIAL1`).
pub const fn split_dual_pane(req: &DualPaneSplitRequest) -> DualPaneSplit {
    let usable_w = req.viewport_width.saturating_sub(req.divider_width);
    let ratio = clamp_split_ratio_pct(req.left_ratio_pct);
    let left_w = (((usable_w as u64) * (ratio as u64)) / 100) as u32;
    let right_w = usable_w.saturating_sub(left_w);
    let left_budget = build_viewport_budget(
        left_w,
        req.viewport_height,
        req.raw_chrome_area,
        SpatialMode::SplitCockpit,
        req.chrome_collapsed,
        left_w,
        req.left_req_cols,
    );
    let right_budget = build_viewport_budget(
        right_w,
        req.viewport_height,
        req.raw_chrome_area,
        SpatialMode::SplitCockpit,
        req.chrome_collapsed,
        right_w,
        req.right_req_cols,
    );
    DualPaneSplit {
        viewport_width: req.viewport_width,
        viewport_height: req.viewport_height,
        divider_width: req.divider_width,
        left_ratio_pct: ratio,
        left_budget,
        right_budget,
    }
}

// ============================================================================
// 9. Compositional Micro-App Lattice Safety Bounds (`COMP1`–`COMP4` +
//    Flagship Cross-Domain Synergies)
// ============================================================================

/// Exact number of Lean 4 conformance rows in `formal/component_composition_lattice_table.json`.
pub const LEAN_COMPONENT_COMPOSITION_LATTICE_CONFORMANCE_ROWS: usize = 38;

/// Exact aggregate count of locked mobile Core Lean 4 conformance rows across all 9 mobile models
/// (`28 + 415 + 252 + 75 + 30 + 45 + 42 + 40 + 38 = 965`).
pub const LEAN_TOTAL_MOBILE_CONFORMANCE_ROWS: usize = 965;

/// Maximum chrome area share (`8%`) when the floating Thumb Capsule is collapsed
/// (`collapsedCapsuleMaxChromePct` in Lean, `COMP4`).
pub const COLLAPSED_CAPSULE_MAX_CHROME_PCT: u64 = 8;

/// Minimum active view lenses permitted on a composed spatial canvas (`1`,
/// `minComposedLenses` in Lean, `COMP4`).
pub const MIN_COMPOSED_LENSES: usize = 1;

/// Maximum active view lenses permitted on a composed spatial canvas (`7`,
/// `maxComposedLenses` in Lean, `COMP4`).
pub const MAX_COMPOSED_LENSES: usize = 7;

/// Minimum WCAG AA normal-text contrast ratio scaled by `100` (`4.5:1 = 450`,
/// `minWcagAaContrastX100` in Lean, `COMP4`).
pub const MIN_WCAG_AA_CONTRAST_X100: u32 = 450;

/// Two-point monotonic taint join-semilattice (`Clean < Tainted`, `TaintLevel` in Lean, `COMP1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositionTaintLevel {
    /// Verified local clean provenance (bottom element of the lattice).
    Clean,
    /// Untrusted external provenance (absorbing top element of the lattice).
    Tainted,
}

impl CompositionTaintLevel {
    /// Both elements of the taint join-semilattice in order (`Clean < Tainted`).
    pub const ALL: [Self; 2] = [Self::Clean, Self::Tainted];

    /// Canonical `snake_case` wire identifier matching `TaintLevel.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Tainted => "tainted",
        }
    }

    /// Parse a canonical wire identifier emitted by [`Self::as_str`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "clean" => Some(Self::Clean),
            "tainted" => Some(Self::Tainted),
            _ => None,
        }
    }
}

/// Join-semilattice supremum (`joinTaint` in Lean, `COMP1`).
pub const fn join_taint(
    a: CompositionTaintLevel,
    b: CompositionTaintLevel,
) -> CompositionTaintLevel {
    match (a, b) {
        (CompositionTaintLevel::Clean, CompositionTaintLevel::Clean) => {
            CompositionTaintLevel::Clean
        }
        _ => CompositionTaintLevel::Tainted,
    }
}

/// Partial order induced by [`join_taint`] (`Clean <= Clean`, `Clean <= Tainted`,
/// `Tainted <= Tainted`; `taintLe` in Lean, `COMP1`).
pub const fn taint_le(a: CompositionTaintLevel, b: CompositionTaintLevel) -> bool {
    match (a, b) {
        (CompositionTaintLevel::Clean, _) => true,
        (CompositionTaintLevel::Tainted, CompositionTaintLevel::Tainted) => true,
        (CompositionTaintLevel::Tainted, CompositionTaintLevel::Clean) => false,
    }
}

/// External and internal ingress sources feeding Selfware micro-app chains
/// (`DataSource` in Lean, `COMP1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositionDataSource {
    /// Camera / document OCR capture (untrusted -> `Tainted`).
    CameraOcr,
    /// OS clipboard paste buffer (untrusted -> `Tainted`).
    Clipboard,
    /// Bluetooth Low Energy GATT peripheral telemetry (untrusted -> `Tainted`).
    Ble,
    /// Peer-to-peer QR payload (untrusted -> `Tainted`).
    PeerQr,
    /// Locally signed encrypted vault record (trusted -> `Clean`).
    LocalSignedVault,
}

impl CompositionDataSource {
    /// All five canonical data ingress sources.
    pub const ALL: [Self; 5] = [
        Self::CameraOcr,
        Self::Clipboard,
        Self::Ble,
        Self::PeerQr,
        Self::LocalSignedVault,
    ];

    /// Canonical `snake_case` wire identifier matching `DataSource.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CameraOcr => "camera_ocr",
            Self::Clipboard => "clipboard",
            Self::Ble => "ble",
            Self::PeerQr => "peer_qr",
            Self::LocalSignedVault => "local_signed_vault",
        }
    }

    /// Parse a canonical wire identifier emitted by [`Self::as_str`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "camera_ocr" => Some(Self::CameraOcr),
            "clipboard" => Some(Self::Clipboard),
            "ble" => Some(Self::Ble),
            "peer_qr" => Some(Self::PeerQr),
            "local_signed_vault" => Some(Self::LocalSignedVault),
            _ => None,
        }
    }
}

/// Map a [`CompositionDataSource`] to its initial lattice taint (`sourceTaint` in Lean, `COMP1`).
///
/// Every untrusted external source unconditionally injects [`CompositionTaintLevel::Tainted`].
pub const fn source_taint(src: CompositionDataSource) -> CompositionTaintLevel {
    match src {
        CompositionDataSource::LocalSignedVault => CompositionTaintLevel::Clean,
        CompositionDataSource::CameraOcr
        | CompositionDataSource::Clipboard
        | CompositionDataSource::Ble
        | CompositionDataSource::PeerQr => CompositionTaintLevel::Tainted,
    }
}

/// Strongly typed data-flow port taxonomy across Selfware micro-app components
/// (`PortType` in Lean, `COMP3`).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositionPortType {
    /// Integer minor-unit monetary value stream (`money_minor_unit`).
    MoneyMinorUnit = 0,
    /// Raw local document/image/sensor evidence payload (`evidence_blob`).
    EvidenceBlob = 1,
    /// Normalized lab/biometric clinical measurement (`biomarker_sample`).
    BiomarkerSample = 2,
    /// Pantry/asset inventory item (`inventory_item`).
    InventoryItem = 3,
    /// Post-quantum signed `swpoh1` human attestation (`signed_swpoh1`).
    SignedSwPoh1 = 4,
    /// Canonical sovereign Markdown fact (`markdown_fact`).
    MarkdownFact = 5,
    /// Local trigger / alert event (`trigger_event`).
    TriggerEvent = 6,
}

impl CompositionPortType {
    /// Canonical `snake_case` wire identifier matching `PortType.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MoneyMinorUnit => "money_minor_unit",
            Self::EvidenceBlob => "evidence_blob",
            Self::BiomarkerSample => "biomarker_sample",
            Self::InventoryItem => "inventory_item",
            Self::SignedSwPoh1 => "signed_swpoh1",
            Self::MarkdownFact => "markdown_fact",
            Self::TriggerEvent => "trigger_event",
        }
    }

    /// Parse a canonical wire identifier emitted by [`Self::as_str`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "money_minor_unit" => Some(Self::MoneyMinorUnit),
            "evidence_blob" => Some(Self::EvidenceBlob),
            "biomarker_sample" => Some(Self::BiomarkerSample),
            "inventory_item" => Some(Self::InventoryItem),
            "signed_swpoh1" => Some(Self::SignedSwPoh1),
            "markdown_fact" => Some(Self::MarkdownFact),
            "trigger_event" => Some(Self::TriggerEvent),
            _ => None,
        }
    }
}

/// Atomic composable Selfware micro-app component specification (`ComponentAtom` in Lean,
/// `COMP1`–`COMP4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ComponentAtom {
    /// Strongly typed input port consumed by this component.
    pub in_port: CompositionPortType,
    /// Strongly typed output port produced by this component.
    pub out_port: CompositionPortType,
    /// Whether this atom itself introduces untrusted external taint.
    pub introduces_taint: bool,
    /// Cloud network egress bytes emitted by this atom (`0` required by `COMP2`).
    pub egress_bytes: u64,
    /// Biometric template bytes emitted by this atom (`0` required by `COMP2`).
    pub biometric_bytes: u64,
    /// Post-quantum seed/mnemonic bytes emitted by this atom (`0` required by `COMP2`).
    pub seed_bytes: u64,
    /// Whether this atom preserves exact integer minor-unit value conservation (`COMP3`).
    pub conserves_value: bool,
    /// Whether this atom enforces the live human confirmation gate for `L3` (`COMP1`).
    pub requires_human_gate_for_l3: bool,
    /// Whether this atom preserves 1-step `BE5` undo rollback (`COMP4`).
    pub preserves_undo: bool,
}

/// Taint level introduced by a single [`ComponentAtom`] (`atomTaint` in Lean, `COMP1`).
pub const fn atom_taint(atom: &ComponentAtom) -> CompositionTaintLevel {
    if atom.introduces_taint {
        CompositionTaintLevel::Tainted
    } else {
        CompositionTaintLevel::Clean
    }
}

/// Executable privacy-zero check (`egress == 0 && biometric == 0 && seed == 0`,
/// `isPrivacySafe` in Lean, `COMP2`).
pub const fn is_privacy_safe(atom: &ComponentAtom) -> bool {
    atom.egress_bytes == 0 && atom.biometric_bytes == 0 && atom.seed_bytes == 0
}

/// Algebraic sequential composition of two component atoms (`composeAtoms` in Lean, `COMP1`–`COMP4`).
///
/// Uses saturating addition on leak counters so overflow can never wrap a positive leak back to `0`.
pub const fn compose_atoms(a: &ComponentAtom, b: &ComponentAtom) -> ComponentAtom {
    ComponentAtom {
        in_port: a.in_port,
        out_port: b.out_port,
        introduces_taint: a.introduces_taint || b.introduces_taint,
        egress_bytes: a.egress_bytes.saturating_add(b.egress_bytes),
        biometric_bytes: a.biometric_bytes.saturating_add(b.biometric_bytes),
        seed_bytes: a.seed_bytes.saturating_add(b.seed_bytes),
        conserves_value: a.conserves_value && b.conserves_value,
        requires_human_gate_for_l3: a.requires_human_gate_for_l3 && b.requires_human_gate_for_l3,
        preserves_undo: a.preserves_undo && b.preserves_undo,
    }
}

/// Compose an arbitrary finite slice of [`ComponentAtom`] values (`None` on empty slice,
/// `composeChain` in Lean, `COMP1`).
pub fn compose_chain(atoms: &[ComponentAtom]) -> Option<ComponentAtom> {
    let (first, rest) = atoms.split_first()?;
    Some(
        rest.iter()
            .fold(*first, |acc, next| compose_atoms(&acc, next)),
    )
}

/// Propagate an incoming stream taint level through a single [`ComponentAtom`]
/// (`propagateTaint` in Lean, `COMP1`).
pub const fn propagate_taint(
    incoming: CompositionTaintLevel,
    atom: &ComponentAtom,
) -> CompositionTaintLevel {
    join_taint(incoming, atom_taint(atom))
}

/// Propagate an incoming stream taint level sequentially across an arbitrary finite slice of
/// [`ComponentAtom`] values (`propagateChainTaint` in Lean, `COMP1`).
pub fn propagate_chain_taint(
    incoming: CompositionTaintLevel,
    atoms: &[ComponentAtom],
) -> CompositionTaintLevel {
    atoms.iter().fold(incoming, propagate_taint)
}

/// Fail-closed execution decision for a composed component at a requested [`AutonomyLevel`]
/// (`ExecDecision` in Lean, `COMP1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositionExecDecision {
    /// Read-only `L0` observation executed with zero mutation.
    ExecutedObserveL0,
    /// Clean autonomous `L1` local transform executed.
    ExecutedAutonomousL1,
    /// Interactive `L2` human review proposal card surfaced with zero silent mutation.
    SurfacedReviewCardL2,
    /// Clean, human-gated, live-confirmed `L3` action executed.
    ExecutedHumanConfirmedL3,
    /// Autonomous `L1` blocked because composed output taint is `Tainted`.
    BlockedTaintedAutonomousL1,
    /// Clean `L3` blocked because live human confirmation or atom gate was absent.
    BlockedAutonomousL3RequiresHuman,
    /// `L3` unconditionally blocked because composed output taint is `Tainted`.
    BlockedTaintedL3,
}

impl CompositionExecDecision {
    /// Canonical `snake_case` wire identifier matching `ExecDecision.name` in Lean.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExecutedObserveL0 => "executed_observe_l0",
            Self::ExecutedAutonomousL1 => "executed_autonomous_l1",
            Self::SurfacedReviewCardL2 => "surfaced_review_card_l2",
            Self::ExecutedHumanConfirmedL3 => "executed_human_confirmed_l3",
            Self::BlockedTaintedAutonomousL1 => "blocked_tainted_autonomous_l1",
            Self::BlockedAutonomousL3RequiresHuman => "blocked_autonomous_l3_requires_human",
            Self::BlockedTaintedL3 => "blocked_tainted_l3",
        }
    }

    /// Returns `true` iff this decision allows autonomous `L1` execution (`allowsL1Execution`).
    pub const fn allows_l1_execution(self) -> bool {
        matches!(self, Self::ExecutedAutonomousL1)
    }

    /// Returns `true` iff this decision allows `L3` execution (`allowsL3Execution`).
    pub const fn allows_l3_execution(self) -> bool {
        matches!(self, Self::ExecutedHumanConfirmedL3)
    }

    /// Returns `true` iff this decision mutates local state (`mutatesState`).
    pub const fn mutates_state(self) -> bool {
        matches!(
            self,
            Self::ExecutedAutonomousL1 | Self::ExecutedHumanConfirmedL3
        )
    }
}

/// Evaluate the autonomy gate for a composed [`ComponentAtom`] given incoming lattice taint,
/// requested [`AutonomyLevel`], and live explicit human confirmation
/// (`evaluateCompositionAutonomy` in Lean, `COMP1`).
pub const fn evaluate_composition_autonomy(
    composed: &ComponentAtom,
    incoming: CompositionTaintLevel,
    level: AutonomyLevel,
    explicit_human_confirmed: bool,
) -> CompositionExecDecision {
    let out_taint = propagate_taint(incoming, composed);
    match level {
        AutonomyLevel::L0Observe => CompositionExecDecision::ExecutedObserveL0,
        AutonomyLevel::L1SafeTransform => match out_taint {
            CompositionTaintLevel::Tainted => CompositionExecDecision::BlockedTaintedAutonomousL1,
            CompositionTaintLevel::Clean => CompositionExecDecision::ExecutedAutonomousL1,
        },
        AutonomyLevel::L2ProposeCard => CompositionExecDecision::SurfacedReviewCardL2,
        AutonomyLevel::L3IrreversibleOrValue => match out_taint {
            CompositionTaintLevel::Tainted => CompositionExecDecision::BlockedTaintedL3,
            CompositionTaintLevel::Clean => {
                if !explicit_human_confirmed || !composed.requires_human_gate_for_l3 {
                    CompositionExecDecision::BlockedAutonomousL3RequiresHuman
                } else {
                    CompositionExecDecision::ExecutedHumanConfirmedL3
                }
            }
        },
    }
}

/// Fail-closed typed and privacy-gated pairwise composition (`tryComposeTyped` in Lean, `COMP2`,
/// `COMP3`).
///
/// Returns `Some(compose_atoms(a, b))` iff `a.out_port == b.in_port` AND both components satisfy
/// `egress_bytes == 0 && biometric_bytes == 0 && seed_bytes == 0`.
pub const fn try_compose_typed(a: &ComponentAtom, b: &ComponentAtom) -> Option<ComponentAtom> {
    if (a.out_port as u8 == b.in_port as u8) && is_privacy_safe(a) && is_privacy_safe(b) {
        Some(compose_atoms(a, b))
    } else {
        None
    }
}

/// Fail-closed typed and privacy-gated chain composition over any finite slice of
/// [`ComponentAtom`] values (`tryComposeChain` in Lean, `COMP2`, `COMP3`).
pub fn try_compose_chain(atoms: &[ComponentAtom]) -> Option<ComponentAtom> {
    let (first, rest) = atoms.split_first()?;
    if rest.is_empty() {
        return is_privacy_safe(first).then_some(*first);
    }
    let mut acc = *first;
    for next in rest {
        acc = try_compose_typed(&acc, next)?;
    }
    Some(acc)
}

/// Adjacent port-alignment predicate over an arbitrary finite slice of [`ComponentAtom`] values
/// (`portsAligned` in Lean, `COMP3`).
pub fn ports_aligned(atoms: &[ComponentAtom]) -> bool {
    atoms
        .windows(2)
        .all(|pair| pair[0].out_port == pair[1].in_port)
}

/// Single atomic minor-unit value-flow step carried by a [`ComponentAtom`]
/// (`ValueFlowStep` in Lean, `COMP3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ValueFlowStep {
    /// Underlying component atom executing this value-flow step.
    pub atom: ComponentAtom,
    /// Incoming value in exact integer minor units (cents).
    pub in_cents: u64,
    /// Outgoing value handed to the next stage in exact integer minor units (cents).
    pub out_cents: u64,
    /// Tax, plan write-off, copay, deductible, or escrow fee in exact integer minor units (cents).
    pub fee_cents: u64,
}

impl ValueFlowStep {
    /// Executable single-step value conservation check (`ValueFlowStep.isConserving` in Lean,
    /// `COMP3`): `atom.conserves_value && in_cents == out_cents + fee_cents`.
    pub const fn is_conserving(&self) -> bool {
        self.atom.conserves_value
            && (self.in_cents as u128 == self.out_cents as u128 + self.fee_cents as u128)
    }
}

/// Aggregated end-to-end minor-unit accounting across a composed pipeline chain
/// (`ComposedValueFlow` in Lean, `COMP3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ComposedValueFlow {
    /// Initial incoming value at the start of the chain in exact integer minor units (cents).
    pub total_in_cents: u64,
    /// Terminal outgoing value at the end of the chain in exact integer minor units (cents).
    pub total_out_cents: u64,
    /// Sum of all intermediate fees/adjustments across the chain in exact integer minor units.
    pub total_fees_cents: u64,
}

impl ComposedValueFlow {
    /// Returns `true` iff `total_in_cents == total_out_cents + total_fees_cents` (exact `u128`
    /// arithmetic without overflow).
    pub const fn conserves(&self) -> bool {
        self.total_in_cents as u128
            == (self.total_out_cents as u128) + (self.total_fees_cents as u128)
    }
}

/// Validate a single [`ValueFlowStep`] into a [`ComposedValueFlow`] (`stepToFlow` in Lean, `COMP3`).
pub const fn step_to_flow(step: &ValueFlowStep) -> Option<ComposedValueFlow> {
    if step.is_conserving() {
        Some(ComposedValueFlow {
            total_in_cents: step.in_cents,
            total_out_cents: step.out_cents,
            total_fees_cents: step.fee_cents,
        })
    } else {
        None
    }
}

/// Sequentially compose two [`ComposedValueFlow`] values iff handoff continuity holds
/// (`f1.total_out_cents == f2.total_in_cents`) and fee summation does not overflow
/// (`tryComposeValueFlow` in Lean, `COMP3`).
pub const fn try_compose_value_flow(
    f1: &ComposedValueFlow,
    f2: &ComposedValueFlow,
) -> Option<ComposedValueFlow> {
    if f1.total_out_cents != f2.total_in_cents {
        return None;
    }
    match f1.total_fees_cents.checked_add(f2.total_fees_cents) {
        Some(total_fees_cents) => Some(ComposedValueFlow {
            total_in_cents: f1.total_in_cents,
            total_out_cents: f2.total_out_cents,
            total_fees_cents,
        }),
        None => None,
    }
}

/// End-to-end fail-closed Percolator minor-unit conservation checker for any finite value-flow
/// chain (`composeValueChain` in Lean, `COMP3`).
pub fn compose_value_chain(steps: &[ValueFlowStep]) -> Option<ComposedValueFlow> {
    let (first, rest) = steps.split_first()?;
    let mut acc = step_to_flow(first)?;
    for step in rest {
        let next_flow = step_to_flow(step)?;
        acc = try_compose_value_flow(&acc, &next_flow)?;
    }
    Some(acc)
}

/// Adjacent handoff continuity predicate (`s1.out_cents == s2.in_cents` for every adjacent pair,
/// `valueStepsLinked` in Lean, `COMP3`).
pub fn value_steps_linked(steps: &[ValueFlowStep]) -> bool {
    steps
        .windows(2)
        .all(|pair| pair[0].out_cents == pair[1].in_cents)
}

/// Single view lens contributed by a composed Selfware micro-app onto the spatial canvas
/// (`ViewLens` in Lean, `COMP4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ComposedViewLens {
    /// Measured WCAG normal-text contrast ratio scaled by `100` (e.g. `450` = `4.5:1`).
    pub wcag_contrast_x100: u32,
    /// Whether this lens preserves 1-step `BE5` undo rollback.
    pub preserves_undo: bool,
    /// Whether tap-object-and-speak escape hatch remains reachable on this lens.
    pub allows_tap_object_speak: bool,
    /// Whether freeform voice vibecoding escape hatch remains reachable on this lens.
    pub allows_freeform_vibecode: bool,
    /// Ambient cloud egress bytes emitted by this lens (`0` required).
    pub egress_bytes: u64,
}

impl ComposedViewLens {
    /// Construct a fully compliant [`ComposedViewLens`] with the given WCAG contrast (`x100`),
    /// undo/BE5 escape hatches enabled, and `0 B` egress (`compliantLens` in Lean).
    pub const fn compliant(wcag_contrast_x100: u32) -> Self {
        Self {
            wcag_contrast_x100,
            preserves_undo: true,
            allows_tap_object_speak: true,
            allows_freeform_vibecode: true,
            egress_bytes: 0,
        }
    }

    /// Compliance predicate for an individual lens (`ViewLens.isCompliant` in Lean, `COMP4`).
    pub const fn is_compliant(&self) -> bool {
        self.wcag_contrast_x100 >= MIN_WCAG_AA_CONTRAST_X100
            && self.preserves_undo
            && self.allows_tap_object_speak
            && self.allows_freeform_vibecode
            && self.egress_bytes == 0
    }
}

/// Total ambient egress bytes summed across a slice of [`ComposedViewLens`] values using
/// saturating addition so positive leaks can never wrap to `0` (`sumLensEgress` in Lean, `COMP4`).
pub fn sum_lens_egress(lenses: &[ComposedViewLens]) -> u64 {
    lenses
        .iter()
        .fold(0u64, |acc, lens| acc.saturating_add(lens.egress_bytes))
}

/// Composed spatial canvas hosting `1 <= k <= 7` active lenses inside a Thumb Capsule viewport
/// (`ComposedSpatialCanvas` in Lean, `COMP4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ComposedSpatialCanvas {
    /// Total logical viewport pixel area (`viewport_width * viewport_height`).
    pub total_area: u64,
    /// Effective Thumb Capsule chrome area after collapsed `<= 8%` clamping.
    pub chrome_area: u64,
    /// Usable content area (`total_area - chrome_area`).
    pub usable_area: u64,
    /// Number of active composed view lenses (`1..=7`).
    pub lens_count: usize,
    /// Whether the floating Thumb Capsule chrome is collapsed.
    pub chrome_collapsed: bool,
    /// Whether every lens meets WCAG AA contrast (`>= 4.5:1`).
    pub wcag_contrast_ok: bool,
    /// Whether every lens preserves 1-step `BE5` undo rollback.
    pub undo_available: bool,
    /// Whether tap-object-and-speak remains reachable across every lens.
    pub tap_object_speak_reachable: bool,
    /// Whether freeform voice vibecoding remains reachable across every lens.
    pub freeform_vibecode_reachable: bool,
    /// Sum of ambient egress bytes across all lenses (`0` required by verified gate).
    pub total_egress_bytes: u64,
}

impl ComposedSpatialCanvas {
    /// Returns `true` iff usable pixels preserve `>= 92%` of total viewport area.
    pub const fn preserves_92pct_pixels(&self) -> bool {
        (self.usable_area as u128) * 100 >= (self.total_area as u128) * 92
    }
}

/// Compute effective Thumb Capsule chrome area capping collapsed chrome at `<= 8%`
/// (`composedEffectiveChrome` in Lean, `COMP4`).
pub const fn composed_effective_chrome(
    total_area: u64,
    raw_chrome_area: u64,
    chrome_collapsed: bool,
) -> u64 {
    let cap = if chrome_collapsed {
        (((total_area as u128) * (COLLAPSED_CAPSULE_MAX_CHROME_PCT as u128)) / 100) as u64
    } else {
        total_area
    };
    if raw_chrome_area < cap {
        raw_chrome_area
    } else {
        cap
    }
}

/// Compose `k` view lenses (`1 <= k <= 7`) onto a spatial canvas viewport, failing closed (`None`)
/// when `k == 0` or `k > 7` (`composeSpatialCanvas` in Lean, `COMP4`).
pub fn compose_spatial_canvas(
    viewport_width: u32,
    viewport_height: u32,
    raw_chrome_area: u64,
    chrome_collapsed: bool,
    lenses: &[ComposedViewLens],
) -> Option<ComposedSpatialCanvas> {
    if lenses.len() < MIN_COMPOSED_LENSES || lenses.len() > MAX_COMPOSED_LENSES {
        return None;
    }
    let total = (viewport_width as u64) * (viewport_height as u64);
    let chrome = composed_effective_chrome(total, raw_chrome_area, chrome_collapsed);
    Some(ComposedSpatialCanvas {
        total_area: total,
        chrome_area: chrome,
        usable_area: total.saturating_sub(chrome),
        lens_count: lenses.len(),
        chrome_collapsed,
        wcag_contrast_ok: lenses
            .iter()
            .all(|l| l.wcag_contrast_x100 >= MIN_WCAG_AA_CONTRAST_X100),
        undo_available: lenses.iter().all(|l| l.preserves_undo),
        tap_object_speak_reachable: lenses.iter().all(|l| l.allows_tap_object_speak),
        freeform_vibecode_reachable: lenses.iter().all(|l| l.allows_freeform_vibecode),
        total_egress_bytes: sum_lens_egress(lenses),
    })
}

/// Fail-closed verified spatial canvas gate (`tryComposeVerifiedCanvas` in Lean, `COMP4`).
///
/// Accepts `lenses` iff `1 <= k <= 7` AND every lens satisfies WCAG AA contrast, undo
/// availability, `BE5` non-trapping escape hatches, and `0 B` egress.
pub fn try_compose_verified_canvas(
    viewport_width: u32,
    viewport_height: u32,
    raw_chrome_area: u64,
    chrome_collapsed: bool,
    lenses: &[ComposedViewLens],
) -> Option<ComposedSpatialCanvas> {
    let canvas = compose_spatial_canvas(
        viewport_width,
        viewport_height,
        raw_chrome_area,
        chrome_collapsed,
        lenses,
    )?;
    if canvas.wcag_contrast_ok
        && canvas.undo_available
        && canvas.tap_object_speak_reachable
        && canvas.freeform_vibecode_reachable
        && canvas.total_egress_bytes == 0
    {
        Some(canvas)
    } else {
        None
    }
}

/// Interactive `BE5` non-trapping escape-hatch events available on any composed spatial canvas
/// (`CanvasEscapeEvent` in Lean, `COMP4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanvasEscapeEvent {
    /// 1-step deterministic undo rollback.
    UndoRollback,
    /// Direct tap-object-and-speak local sculpting escape hatch.
    TapObjectAndSpeak,
    /// Freeform voice vibecoding escape hatch.
    FreeformVoiceVibecode,
}

/// Deterministic 1-step outcome of invoking a `BE5` escape hatch on a composed spatial canvas
/// (`CanvasEscapeOutcome` in Lean, `COMP4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanvasEscapeOutcome {
    /// Reverted cleanly via 1-step undo rollback.
    RolledBackCleanly,
    /// Entered direct tap-object-and-speak sculpting mode.
    EnteredTapObjectSpeak,
    /// Entered freeform voice vibecoding mode.
    EnteredFreeformVibecode,
}

/// Execute a 1-step `BE5` escape hatch from a [`ComposedSpatialCanvas`]
/// (`tryCanvasEscape` in Lean, `COMP4`).
pub const fn try_canvas_escape(
    canvas: &ComposedSpatialCanvas,
    event: CanvasEscapeEvent,
) -> Option<CanvasEscapeOutcome> {
    match event {
        CanvasEscapeEvent::UndoRollback => {
            if canvas.undo_available {
                Some(CanvasEscapeOutcome::RolledBackCleanly)
            } else {
                None
            }
        }
        CanvasEscapeEvent::TapObjectAndSpeak => {
            if canvas.tap_object_speak_reachable {
                Some(CanvasEscapeOutcome::EnteredTapObjectSpeak)
            } else {
                None
            }
        }
        CanvasEscapeEvent::FreeformVoiceVibecode => {
            if canvas.freeform_vibecode_reachable {
                Some(CanvasEscapeOutcome::EnteredFreeformVibecode)
            } else {
                None
            }
        }
    }
}

// ============================================================================
// 10. Embedded 935-Row Lean 4 Conformance Test Suite + Live Gene-Splice E2E
//     (`935 + 30 markdown_context = 965` Total Locked Mobile Lean Rows)
// ============================================================================

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

    use super::*;
    use crate::app_archetype_catalog::{
        list_app_archetype_specs, project_bundle_to_viewport_pages, recall_app_archetype_bundle,
        resolve_device_capabilities, run_full_ui_validation_oracle, solve_oklch_for_contrast,
        RecallArchetypeRequest, SculptSession, StyleGenome,
    };
    use crate::layout_validator::{
        audit_rendered_viewport_geometry, contrast_ratio_hex, relative_luminance_hex,
    };
    use crate::privacy::{EgressPurpose, PrivacyLedger};
    use crate::user_prefs::UserPreferences;
    use crate::voice_router::mobile_kv_precision_label;

    fn parse_pipe_kv(spec: &str) -> BTreeMap<String, String> {
        spec.split('|')
            .filter_map(|pair| {
                pair.split_once('=')
                    .map(|(k, v)| (k.to_string(), v.to_string()))
            })
            .collect()
    }

    fn find_feature_by_wire(name: &str) -> DeviceSpecificFeature {
        DeviceSpecificFeature::ALL
            .iter()
            .copied()
            .find(|f| f.as_str() == name)
            .unwrap_or_else(|| panic!("unknown DeviceSpecificFeature wire name '{name}'"))
    }

    /// Test 1: Exhaustively locks all 28 rows of `formal/semantic_compression_table.json`
    /// against `compress_sculpt_ops`, undo invertibility (`SC3`), bijective codec + `<= 256`
    /// token budget (`SC2`, `SC4`), and `compose_archetype_slot` gene-splicing (`SC5`).
    #[test]
    fn conformance_semantic_compression_table_28_rows() {
        let raw = include_str!("../../../formal/semantic_compression_table.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(raw)
            .expect("formal/semantic_compression_table.json must parse as 4-col rows");
        assert_eq!(
            rows.len(),
            28,
            "semantic_compression_table.json must contain exactly 28 Lean-proved rows"
        );

        let all_specs = list_app_archetype_specs(None);
        assert_eq!(all_specs.len(), 100);

        let mut checked = 0usize;
        for [kind, case_id, input, expected] in &rows {
            match kind.as_str() {
                "normalize" => {
                    let ops = parse_ops_wire(input).unwrap_or_else(|| {
                        panic!("failed to parse ops wire '{input}' for {case_id}")
                    });
                    let comp = compress_sculpt_ops(&ops);
                    let init = CanonicalUiState::default();
                    let sound_ok = apply_canonical_sculpt_ops(&init, &comp)
                        == apply_canonical_sculpt_ops(&init, &ops);
                    let len_ok = comp.len() <= ops.len();
                    let actual = format!(
                        "{}|len={}|sound={}|le={}",
                        ops_to_wire(&comp),
                        comp.len(),
                        sound_ok,
                        len_ok
                    );
                    assert_eq!(
                        actual, *expected,
                        "Lean SC1/SC2 normalize mismatch on '{case_id}'"
                    );
                    assert!(sound_ok, "SC1 soundness violated on '{case_id}'");
                    assert!(len_ok, "SC2 length monotonicity violated on '{case_id}'");
                    checked += 1;
                }
                "undo_roundtrip" => {
                    let op = CanonicalSculptOp::from_wire(input).unwrap_or_else(|| {
                        panic!("failed to parse undo op '{input}' for {case_id}")
                    });
                    let init = CanonicalUiState {
                        core: CanonicalUiCoreState::default(),
                        history: Vec::new(),
                        vault_records: 7,
                    };
                    let after_op = step_canonical_ui_state(&init, op);
                    let restored = step_canonical_ui_state(&after_op, CanonicalSculptOp::Undo);
                    let exact = restored == init;
                    let actual = format!("restored={exact}|vault={}", restored.vault_records);
                    assert_eq!(
                        actual, *expected,
                        "Lean SC3 undo roundtrip mismatch on '{case_id}'"
                    );
                    assert!(
                        exact,
                        "SC3 undo failed to restore exact state on '{case_id}'"
                    );
                    assert_eq!(restored.vault_records, 7);
                    checked += 1;
                }
                "codec_roundtrip" => {
                    let kv = parse_pipe_kv(input);
                    let archetype_id: usize = kv["arch"].parse().expect("numeric arch");
                    let ops = parse_ops_wire(&kv["ops"]).expect("valid ops wire");
                    let (selected_slot, suggestion_idx, pal, fnt, den, rad) = match case_id.as_str()
                    {
                        "prog_timeline_3op" => (
                            Some(SemanticSlotName::HeroKpi),
                            Some(0u8),
                            PalettePreset::CalmTimeline,
                            FontPairGenome::SoftRounded,
                            LayoutDensity::Cozy,
                            CornerRadiusPreset::PillSoft,
                        ),
                        "prog_crm_splice" => (
                            Some(SemanticSlotName::MainList),
                            Some(2u8),
                            PalettePreset::SwissFinance,
                            FontPairGenome::SwissFinance,
                            LayoutDensity::Compact,
                            CornerRadiusPreset::Sharp,
                        ),
                        "prog_minimal_empty_ops" => (
                            None,
                            None,
                            PalettePreset::HighLegibility,
                            FontPairGenome::HighLegibility,
                            LayoutDensity::RelaxedA11y,
                            CornerRadiusPreset::Soft,
                        ),
                        "prog_compressed_within_256" => (
                            Some(SemanticSlotName::QuickAdd),
                            Some(3u8),
                            PalettePreset::MidnightEmerald,
                            FontPairGenome::SystemClean,
                            LayoutDensity::Cozy,
                            CornerRadiusPreset::Soft,
                        ),
                        other => panic!("unexpected codec_roundtrip case_id '{other}'"),
                    };
                    let prog = CompressedSculptProgram {
                        archetype_id,
                        selected_slot,
                        suggestion_idx,
                        initial_palette: pal,
                        initial_font: fnt,
                        initial_density: den,
                        initial_radius: rad,
                        ops,
                    };
                    let encoded =
                        encode_compressed_program(&prog).expect("encode_compressed_program");
                    let decoded = decode_compressed_program(&encoded);
                    let rt_ok = decoded.as_ref() == Some(&prog);
                    let tok_bound = encoded_program_token_bound(&prog);
                    let within_256 = tok_bound <= MOBILE_DECODE_TOKEN_BUDGET;
                    let actual =
                        format!("roundtrip={rt_ok}|tokens={tok_bound}|within_256={within_256}");
                    assert_eq!(
                        actual, *expected,
                        "Lean SC2/SC4 codec roundtrip mismatch on '{case_id}'"
                    );
                    assert!(rt_ok && within_256);
                    checked += 1;
                }
                "gene_splice" => {
                    let kv = parse_pipe_kv(input);
                    let host_id: usize = kv["host"].parse().expect("host idx");
                    let donor_id: usize = kv["donor"].parse().expect("donor idx");
                    let slot = SemanticSlotName::parse(&kv["slot"]).expect("valid slot");

                    // 1) Exact Lean SC5 surface composition check (`composeArchetypes`).
                    let (host_depth, sub_depth) = match case_id.as_str() {
                        "splice_crm_into_timeline" => (4usize, 4usize),
                        "splice_timer_into_budget" => (5usize, 5usize),
                        "splice_scanner_into_pantry" => (4usize, 3usize),
                        "splice_hud_into_iot" => (6usize, 5usize),
                        other => panic!("unexpected gene_splice case_id '{other}'"),
                    };
                    let host_surf = GeneSpliceSurface {
                        archetype_id: host_id,
                        forbid_network_egress: true,
                        slot_ids: vec![
                            (host_id, SemanticSlotName::HeroKpi),
                            (host_id, SemanticSlotName::MainList),
                        ],
                        max_depth: host_depth,
                    };
                    let donor_surf = GeneSpliceSurface {
                        archetype_id: donor_id,
                        forbid_network_egress: true,
                        slot_ids: vec![(donor_id, slot)],
                        max_depth: 1 + sub_depth,
                    };
                    let res = compose_archetype_surfaces(&host_surf, &donor_surf, slot, sub_depth);
                    let disjoint_ok = host_surf.slot_ids.iter().all(|&e| e != (donor_id, slot));
                    let actual = format!(
                        "zero_egress={}|depth={}|depth_ok={}|disjoint={}",
                        res.forbid_network_egress,
                        res.max_depth,
                        res.max_depth <= MAX_GENE_SPLICE_DEPTH,
                        disjoint_ok
                    );
                    assert_eq!(
                        actual, *expected,
                        "Lean SC5 gene_splice mismatch on '{case_id}'"
                    );

                    // 2) Live production `compose_archetype_slot` against real catalog bundles!
                    let host_receipt = recall_app_archetype_bundle(&RecallArchetypeRequest {
                        archetype_id: all_specs[host_id].id.clone(),
                        ..Default::default()
                    })
                    .expect("recall host archetype");
                    let donor_receipt = recall_app_archetype_bundle(&RecallArchetypeRequest {
                        archetype_id: all_specs[donor_id].id.clone(),
                        ..Default::default()
                    })
                    .expect("recall donor archetype");
                    let live_splice =
                        compose_archetype_slot(&host_receipt.bundle, &donor_receipt.bundle, slot)
                            .unwrap_or_else(|e| {
                                panic!("live compose_archetype_slot failed on '{case_id}': {e}")
                            });
                    assert!(live_splice.forbid_network_egress);
                    assert!(live_splice.tree_depth <= MAX_GENE_SPLICE_DEPTH);
                    let expected_prefix = format!(
                        "splice_{}_",
                        sanitize_splice_namespace(&donor_receipt.bundle.id)
                    );
                    assert!(
                        live_splice
                            .spliced_root_node_id
                            .starts_with(&expected_prefix),
                        "spliced root id '{}' must start with '{expected_prefix}'",
                        live_splice.spliced_root_node_id
                    );
                    assert!(
                        live_splice
                            .spliced_node_ids
                            .iter()
                            .all(|id| id.starts_with(&expected_prefix)),
                        "all spliced node IDs must be namespace-prefixed"
                    );
                    let mut host_ids = HashSet::new();
                    collect_bundle_node_ids(&host_receipt.bundle.ui_tree, &mut host_ids);
                    assert!(
                        live_splice
                            .spliced_node_ids
                            .iter()
                            .all(|id| !host_ids.contains(id)),
                        "spliced node IDs must be strictly disjoint from host node IDs"
                    );
                    checked += 1;
                }
                other => panic!("unexpected row kind '{other}' in semantic_compression_table.json"),
            }
        }
        assert_eq!(checked, 28, "must verify all 28 rows");
    }

    /// Test 2: Exhaustively locks all 415 rows of `formal/ui_layout_contrast_table.json`
    /// (`400` palette × theme × tune WCAG contrast rows + `15` viewport × density projection rows)
    /// against BOTH the quantized Lean solver AND Rust's live OKLCH WCAG solver + headless
    /// 5-viewport geometry projector (`UL1`–`UL4`).
    #[test]
    fn conformance_ui_layout_contrast_table_415_rows() {
        let raw = include_str!("../../../formal/ui_layout_contrast_table.json");
        let rows: Vec<[String; 6]> = serde_json::from_str(raw)
            .expect("formal/ui_layout_contrast_table.json must parse as 6-col rows");
        assert_eq!(
            rows.len(),
            415,
            "ui_layout_contrast_table.json must contain exactly 415 Lean-proved rows"
        );

        // Sanity-lock that Lean's `effectiveBgLum` conservatively bounds LayoutAuditTheme's real
        // worst-case surface luminances (for Light: Lean <= live; for Dark/Night/HcA11y: Lean >= live,
        // so Lean's WCAG contrast check is strictly at least as hard as the live sRGB surface).
        for (theme, lean_bg_scaled, is_light) in [
            (LayoutAuditTheme::Light, 9085u32, true),
            (LayoutAuditTheme::Dark, 110u32, false),
            (LayoutAuditTheme::NightRecovery, 91u32, false),
            (LayoutAuditTheme::HcA11y, 61u32, false),
        ] {
            let worst_hex = theme.palette().panel_alt_hex;
            let live_lum = relative_luminance_hex(worst_hex).expect("valid surface hex");
            let scaled = (live_lum * 10_000.0).round() as u32;
            if is_light {
                assert!(
                    lean_bg_scaled <= scaled && scaled - lean_bg_scaled <= 5,
                    "Light theme surface '{}' luminance {} vs Lean {}",
                    worst_hex,
                    scaled,
                    lean_bg_scaled
                );
            } else {
                assert!(
                    scaled <= lean_bg_scaled && lean_bg_scaled - scaled <= 5,
                    "Dark theme {:?} surface '{}' luminance {} vs Lean {}",
                    theme,
                    worst_hex,
                    scaled,
                    lean_bg_scaled
                );
            }
        }

        // Recall one representative bundle for live 5-viewport × 3-density projection audits.
        let sample_receipt = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "hubspot_crm_deal_pipeline".to_string(),
            ..Default::default()
        })
        .expect("recall sample archetype");

        let mut contrast_checked = 0usize;
        let mut viewport_checked = 0usize;

        for [kind, col1, col2, col3, col4, expected] in &rows {
            match kind.as_str() {
                "contrast" => {
                    let palette = PalettePreset::parse(col1)
                        .unwrap_or_else(|| panic!("unknown palette '{col1}'"));
                    let theme = LayoutAuditTheme::parse(col2)
                        .unwrap_or_else(|| panic!("unknown theme '{col2}'"));
                    let tune = ColorTuneOp::parse(col3)
                        .unwrap_or_else(|e| panic!("unknown tune '{col3}': {e}"));

                    // 1) Exact Lean fixed-point quantized contrast solver check (`UL4`).
                    let q = solve_quantized_palette_contrast(palette, theme, &tune);
                    let actual_metrics =
                        format!("bg={}|fg={}|floor={}", q.bg_lum, q.fg_lum, q.floor_scaled);
                    assert_eq!(
                        actual_metrics, *col4,
                        "Lean UL4 quantized contrast mismatch for ({col1}, {col2}, {col3})"
                    );
                    assert_eq!(
                        q.passed.to_string(),
                        *expected,
                        "Lean UL4 pass flag mismatch for ({col1}, {col2}, {col3})"
                    );
                    assert!(q.bg_lum <= 10_000 && q.fg_lum <= 10_000 && q.passed);

                    // 2) Live Rust OKLCH + `layout_validator::contrast_ratio_hex` solver check!
                    let mut style = StyleGenome::from_defaults(
                        palette,
                        FontPairGenome::SystemClean,
                        LayoutDensity::Cozy,
                        CornerRadiusPreset::Soft,
                    );
                    style.apply_color_tune(&tune);
                    let tokens = style.resolve_theme_tokens();

                    // Verify live `StyleGenome::resolve_theme_tokens()` per-theme accent meets WCAG.
                    let theme_pal = theme.palette();
                    let theme_bgs = [
                        theme_pal.canvas_hex,
                        theme_pal.panel_hex,
                        theme_pal.panel_alt_hex,
                    ];
                    let per_theme_hex = tokens.per_theme.for_theme(theme);
                    let per_theme_floor = if theme == LayoutAuditTheme::HcA11y {
                        7.0
                    } else {
                        4.5
                    };
                    for bg in theme_bgs {
                        let cr = contrast_ratio_hex(per_theme_hex, bg)
                            .expect("valid solved per-theme hex");
                        assert!(
                            cr + 1e-6 >= per_theme_floor,
                            "live resolve_theme_tokens contrast {cr:.2} < {per_theme_floor} for ({col1}, {col2}, {col3}) on {bg}"
                        );
                    }

                    // Verify direct closed-loop OKLCH solver satisfies the exact required floor (`4.5` AA or `7.0` AAA).
                    let req_floor_f64 = f64::from(q.floor_scaled) / 100.0;
                    let prefer_lighter = theme != LayoutAuditTheme::Light;
                    let (_, solved_hex, solved_cr) = solve_oklch_for_contrast(
                        style.seed_oklch,
                        &theme_bgs,
                        req_floor_f64,
                        prefer_lighter,
                    );
                    assert!(
                        solved_cr + 1e-6 >= req_floor_f64,
                        "live solve_oklch_for_contrast failed floor {req_floor_f64} for ({col1}, {col2}, {col3}): got {solved_cr:.2}"
                    );
                    for bg in theme_bgs {
                        let cr = contrast_ratio_hex(&solved_hex, bg).expect("valid solved hex");
                        assert!(
                            cr + 1e-6 >= req_floor_f64,
                            "live contrast_ratio_hex({solved_hex}, {bg}) = {cr:.2} < {req_floor_f64}"
                        );
                    }

                    contrast_checked += 1;
                }
                "viewport" => {
                    let profile = CanonicalViewportProfile::ALL
                        .iter()
                        .copied()
                        .find(|p| p.name == col1)
                        .unwrap_or_else(|| panic!("unknown CanonicalViewportProfile '{col1}'"));
                    let density = LayoutDensity::parse(col2)
                        .unwrap_or_else(|| panic!("unknown LayoutDensity '{col2}'"));

                    let vp = DiscreteViewportSpec::from_canonical_profile(&profile);
                    let spacing = u32::from(density.stack_spacing());
                    let max_cols = max_grid_cols_for_viewport(vp);
                    let cell_w = grid_cell_width_for_viewport(vp, spacing, max_cols);
                    let min_t = vp.min_touch_target();
                    let safe_w = vp.usable_width();

                    // Assert exact match to Lean `viewportRows`.
                    let actual_col3 = format!("cols={max_cols}|cell_w={cell_w}|min_touch={min_t}");
                    assert_eq!(
                        actual_col3, *col3,
                        "Lean UL1-UL3 viewport grid metrics mismatch on ({col1}, {col2})"
                    );

                    let sample_rect = DiscreteRect {
                        x: vp.safe_lead,
                        y: vp.safe_top,
                        w: cell_w,
                        h: min_t,
                    };
                    let rtl_inv =
                        mirror_rtl_rect(vp, mirror_rtl_rect(vp, sample_rect)) == sample_rect;
                    let actual_col4 = format!("safe_w={safe_w}|rtl_inv={rtl_inv}");
                    assert_eq!(
                        actual_col4, *col4,
                        "Lean UL2 safe_w/rtl_inv mismatch on ({col1}, {col2})"
                    );
                    let touch_ok = min_t <= cell_w && min_t <= safe_w;
                    assert_eq!(
                        (touch_ok && rtl_inv).to_string(),
                        *expected,
                        "Lean UL1-UL3 pass mismatch on ({col1}, {col2})"
                    );

                    // Verify UL1/UL2/UL3 on projected discrete VStack + ResponsiveGrid + RTL mirror.
                    let vstack_rects =
                        project_vstack_rects(vp, vp.safe_top, spacing, &[36, 48, 64, 44]);
                    let grid_rects =
                        project_responsive_grid_rects(vp, vp.safe_top, spacing, 4, 40, 6);
                    assert!(rects_pairwise_disjoint(&vstack_rects));
                    assert!(rects_pairwise_disjoint(&grid_rects));
                    for &r in vstack_rects.iter().chain(grid_rects.iter()) {
                        assert!(rect_inside_safe_area(vp, r));
                        assert!(rect_meets_touch_target(vp, r));
                        let mirrored = mirror_rtl_rect(vp, r);
                        assert_eq!(mirror_rtl_rect(vp, mirrored), r);
                        assert!(rect_inside_safe_area(vp, mirrored));
                        assert!(rect_meets_touch_target(vp, mirrored));
                    }
                    let mirrored_grid: Vec<DiscreteRect> =
                        grid_rects.iter().map(|&r| mirror_rtl_rect(vp, r)).collect();
                    assert!(rects_pairwise_disjoint(&mirrored_grid));

                    // Verify live headless projection + `audit_rendered_viewport_geometry` passes with 0 violations!
                    let mut live_style = sample_receipt.style_genome.clone();
                    live_style.density = density;
                    let pages = project_bundle_to_viewport_pages(
                        &sample_receipt.bundle,
                        &profile,
                        Some(&live_style),
                    );
                    assert!(!pages.is_empty());
                    for page in &pages {
                        let audit = audit_rendered_viewport_geometry(page);
                        assert!(
                            audit.passed,
                            "live viewport audit failed for ({col1}, {col2}): {:?}",
                            audit.violations
                        );
                    }

                    viewport_checked += 1;
                }
                other => panic!("unexpected row kind '{other}' in ui_layout_contrast_table.json"),
            }
        }

        assert_eq!(contrast_checked, 400, "must verify all 400 contrast rows");
        assert_eq!(viewport_checked, 15, "must verify all 15 viewport rows");
        assert_eq!(contrast_checked + viewport_checked, 415);
    }

    /// Test 3: Exhaustively locks all 252 rows of `formal/device_capability_honesty_table.json`
    /// (`180` capability rows + `12` LFM3 auto-KV rows + `54` airlock anti-taint rows + `3`
    /// burnable zero-residue rows + `3` local PQ personalization rows) against Rust's live
    /// `resolve_device_capabilities`, `neural::sanitize_lfm3_auto_kv_precision`, and `PrivacyLedger`.
    #[test]
    fn conformance_device_capability_honesty_table_252_rows() {
        let raw = include_str!("../../../formal/device_capability_honesty_table.json");
        let rows: Vec<[String; 5]> = serde_json::from_str(raw)
            .expect("formal/device_capability_honesty_table.json must parse as 5-col rows");
        assert_eq!(
            rows.len(),
            252,
            "device_capability_honesty_table.json must contain exactly 252 Lean-proved rows"
        );

        let mut cap_checked = 0usize;
        let mut kv_checked = 0usize;
        let mut airlock_checked = 0usize;
        let mut burnable_checked = 0usize;
        let mut pers_checked = 0usize;

        for [kind, col1, col2, col3, col4] in &rows {
            match kind.as_str() {
                "capability" => {
                    let feature = find_feature_by_wire(col2);
                    let honest_status = device_capability_honest_status(col1, feature);
                    assert_eq!(
                        honest_status.as_str(),
                        col3,
                        "Lean DH1 support status mismatch for ({col1}, {col2})"
                    );

                    let binding = bind_honest_capability(col1, feature);
                    let actual_binding_str = match &binding {
                        HonestFeatureBinding::Active => "active:native_hardware".to_string(),
                        HonestFeatureBinding::DegradedFallback { fallback_note } => {
                            assert!(!fallback_note.is_empty());
                            format!("degraded_fallback:{fallback_note}")
                        }
                    };
                    assert_eq!(
                        actual_binding_str, *col4,
                        "Lean DH1 feature binding mismatch for ({col1}, {col2})"
                    );

                    // Lock LIVE `app_archetype_catalog::resolve_device_capabilities` (zero fake green!).
                    let live_report = resolve_device_capabilities(col1, &[feature]);
                    assert_eq!(live_report.bindings.len(), 1);
                    let live_binding = &live_report.bindings[0];
                    let expected_active = honest_status == HonestCapabilitySupport::Supported;
                    assert_eq!(
                        live_binding.active, expected_active,
                        "live resolve_device_capabilities fake-green/mismatch on ({col1}, {col2})"
                    );
                    assert!(!live_binding.status_note.is_empty());
                    if !expected_active {
                        assert!(live_report.active_features.is_empty());
                        assert_eq!(live_report.degraded_features, vec![feature]);
                        assert!(
                            live_binding
                                .status_note
                                .contains(feature.default_fallback()),
                            "degraded status_note must include honest fallback guidance"
                        );
                    } else {
                        assert_eq!(live_report.active_features, vec![feature]);
                        assert!(live_report.degraded_features.is_empty());
                    }

                    cap_checked += 1;
                }
                "lfm3_kv" => {
                    assert_eq!(col2, "auto_lfm3_kv");
                    let kv = auto_lfm3_kv_precision_for_device_group(col1);
                    // Live neural.rs sanitizer must be a fixed point and must never permit Q8_0/F16.
                    assert_eq!(sanitize_lfm3_auto_kv_precision(kv), kv);
                    assert_ne!(kv, KvPrecision::Q8_0);
                    assert_ne!(kv, KvPrecision::F16);
                    assert_ne!(kv, KvPrecision::F32);
                    assert_eq!(
                        mobile_kv_precision_label(kv),
                        col3,
                        "Lean DH2 LFM3 auto-KV label mismatch on '{col1}'"
                    );
                    let safe = kv != KvPrecision::Q8_0 && kv != KvPrecision::F16;
                    assert_eq!(format!("forbids_q8_f16={safe}"), *col4);
                    kv_checked += 1;
                }
                "airlock" => {
                    let action = BubbleBoundaryAction::parse(col1)
                        .unwrap_or_else(|| panic!("unknown BoundaryAction '{col1}'"));
                    let taint = BubbleInputTaint::parse(col2)
                        .unwrap_or_else(|| panic!("unknown InputTaint '{col2}'"));
                    let kv = parse_pipe_kv(col3);
                    let req = BoundaryCrossingRequest {
                        action,
                        explicit_user_consent: kv["consent"].parse().expect("bool consent"),
                        dlp_clean: kv["dlp"].parse().expect("bool dlp"),
                        denied_paths_excluded: kv["denied"].parse().expect("bool denied"),
                        encrypted_or_stripped: kv["enc"].parse().expect("bool enc"),
                        taint,
                    };
                    let allowed = allow_boundary_crossing(&req);
                    assert_eq!(
                        allowed.to_string(),
                        *col4,
                        "Lean PS2 airlock gate mismatch for ({col1}, {col2}, {col3})"
                    );
                    if taint != BubbleInputTaint::TrustedUser {
                        assert!(
                            !allowed,
                            "PS2 anti-taint violated: untrusted taint {taint:?} crossed boundary"
                        );
                    }
                    airlock_checked += 1;
                }
                "burnable" => {
                    let mem = SovereignPersistentMemory {
                        vault_records: vec![101, 202],
                        pref_signals: vec![7],
                        evolved_branches: 2,
                    };
                    let ops: Vec<BurnableBubbleOp> = match col1.as_str() {
                        "burn_empty" => vec![],
                        "burn_records_and_prefs" => vec![
                            BurnableBubbleOp::LogScratchRecord(999),
                            BurnableBubbleOp::LearnScratchPref(42),
                            BurnableBubbleOp::SculptScratch,
                        ],
                        "burn_vision_ocr" => vec![
                            BurnableBubbleOp::VisionOcrScratch,
                            BurnableBubbleOp::LogScratchRecord(555),
                            BurnableBubbleOp::LearnScratchPref(88),
                        ],
                        other => panic!("unexpected burnable case '{other}'"),
                    };
                    assert_eq!(format!("ops={}", ops.len()), *col2);
                    let after = BurnableBubbleSession::run_and_burn(mem.clone(), &ops);
                    let zero_residue = after == mem;
                    assert_eq!(format!("zero_residue={zero_residue}"), *col3);
                    assert_eq!(col4, "pq_local_untouched");
                    assert!(zero_residue);
                    burnable_checked += 1;
                }
                "personalization" => {
                    let ev = PersonalizationEvent::parse(col1)
                        .unwrap_or_else(|| panic!("unknown PersonalizationEvent '{col1}'"));
                    assert_eq!(col2, "sovereign_device_only");
                    let sink = personalization_storage_sink(ev);
                    assert_eq!(sink.as_str(), col3);
                    let non_cloud = sink != SovereignStorageSink::ExternalCloud;
                    assert_eq!(format!("non_cloud={non_cloud}"), *col4);
                    assert!(non_cloud);
                    pers_checked += 1;
                }
                other => {
                    panic!("unexpected row kind '{other}' in device_capability_honesty_table.json")
                }
            }
        }

        // Cross-check live `neural.rs` sanitizer against forbidden precisions & `PS1`/`PS4` sovereign invariants.
        assert_eq!(
            sanitize_lfm3_auto_kv_precision(KvPrecision::Q8_0),
            KvPrecision::GsqQ4_0
        );
        assert_eq!(
            sanitize_lfm3_auto_kv_precision(KvPrecision::F16),
            KvPrecision::GsqQ4_0
        );
        let mut ledger = PrivacyLedger::default();
        assert_eq!(ledger.privacy_mode, PrivacyMode::SovereignDeviceOnly);
        assert_eq!(ledger.cloud_bytes_sent, 0);
        assert!(ledger
            .authorize_network_egress(
                "https://api.openai.com/v1/chat/completions",
                EgressPurpose::Inference
            )
            .is_err());
        assert_eq!(ledger.cloud_bytes_sent, 0);

        let bubble_after = InBubbleOperation::ALL
            .iter()
            .fold(SovereignBubbleState::default(), |st, &op| st.exec_op(op));
        assert_eq!(bubble_after.privacy_mode, PrivacyMode::SovereignDeviceOnly);
        assert!(bubble_after.forbid_network_egress);
        assert_eq!(bubble_after.ambient_egress_bytes, 0);
        assert_eq!(
            bubble_after.last_personalization_sink,
            SovereignStorageSink::PqEncryptedLocalVault
        );
        let mut prefs = UserPreferences::default();
        assert_eq!(
            prefs.effective_coder_target(PrivacyMode::SovereignDeviceOnly),
            "tier2_lfm3"
        );
        prefs.default_coder_target = "paired_lan".to_string();
        assert_eq!(
            prefs.effective_coder_target(PrivacyMode::SovereignDeviceOnly),
            "tier2_lfm3"
        );

        assert_eq!(cap_checked, 180);
        assert_eq!(kv_checked, 12);
        assert_eq!(airlock_checked, 54);
        assert_eq!(burnable_checked, 3);
        assert_eq!(pers_checked, 3);
        assert_eq!(
            cap_checked + kv_checked + airlock_checked + burnable_checked + pers_checked,
            252
        );
    }

    /// Test 4: Exhaustively locks all 75 rows of `formal/builder_self_evolution_table.json`
    /// (`47` FSM transitions + `16` 3-stage oracle gate decisions + `12` chip refresh rows) AND
    /// proves the entire `12 × 18 = 216` transition matrix, `BE1`–`BE5` invariants, and live
    /// `SculptSession` non-repeating 1-click chip refresh!
    #[test]
    fn conformance_builder_self_evolution_table_75_rows() {
        let raw = include_str!("../../../formal/builder_self_evolution_table.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(raw)
            .expect("formal/builder_self_evolution_table.json must parse as 4-col rows");
        assert_eq!(
            rows.len(),
            75,
            "builder_self_evolution_table.json must contain exactly 75 Lean-proved rows"
        );

        let mut fsm_checked = 0usize;
        let mut oracle_checked = 0usize;
        let mut chip_checked = 0usize;
        let mut seen_fsm_edges = BTreeSet::new();

        for [kind, col1, col2, col3] in &rows {
            match kind.as_str() {
                "fsm" => {
                    let state = BuilderEvolutionState::parse(col1)
                        .unwrap_or_else(|| panic!("unknown BuilderEvolutionState '{col1}'"));
                    let event = BuilderEvolutionEvent::parse(col2)
                        .unwrap_or_else(|| panic!("unknown BuilderEvolutionEvent '{col2}'"));
                    let expected_next = BuilderEvolutionState::parse(col3)
                        .unwrap_or_else(|| panic!("unknown next BuilderEvolutionState '{col3}'"));
                    let actual = builder_evolution_step(state, event);
                    assert_eq!(
                        actual,
                        Some(expected_next),
                        "Lean FSM mismatch for ({col1}, {col2})"
                    );
                    assert!(seen_fsm_edges.insert((state, event)));
                    fsm_checked += 1;
                }
                "oracle_gate" => {
                    let st_kv = parse_pipe_kv(col1);
                    let fuel_kv = parse_pipe_kv(col2);
                    let stages = OracleStageOutcome {
                        stage1_schema_ok: st_kv["s1"].parse().expect("bool s1"),
                        stage2_wcag_ok: st_kv["s2"].parse().expect("bool s2"),
                        stage3_geometry_ok: st_kv["s3"].parse().expect("bool s3"),
                    };
                    let fuel: usize = fuel_kv["fuel"].parse().expect("usize fuel");
                    let expected_next = BuilderEvolutionState::parse(col3)
                        .unwrap_or_else(|| panic!("unknown oracle next state '{col3}'"));
                    assert_eq!(
                        decide_oracle_transition(stages, fuel),
                        expected_next,
                        "Lean BE3 oracle_gate mismatch for ({col1}, {col2})"
                    );
                    oracle_checked += 1;
                }
                "chip_refresh" => {
                    let gen_kv = parse_pipe_kv(col1);
                    let gen: u64 = gen_kv["gen"].parse().expect("u64 gen");
                    let (pillar_str, ver_str) = col2
                        .split_once(':')
                        .unwrap_or_else(|| panic!("malformed chip spec '{col2}'"));
                    let pillar = NextStepChipPillar::parse(pillar_str)
                        .unwrap_or_else(|| panic!("unknown pillar '{pillar_str}'"));
                    let ver: u64 = ver_str.parse().expect("u64 ver");

                    let rail = NextStepChipRail::uniform(gen);
                    let applied = NextStepChipId {
                        pillar,
                        generation: ver,
                    };
                    let refreshed = rail.apply_chip(applied).refresh_chips();
                    let not_repeated = !refreshed.contains(&applied);
                    let actual = format!("len={}|not_repeated={not_repeated}", refreshed.len());
                    assert_eq!(
                        actual, *col3,
                        "Lean BE2 chip_refresh mismatch for ({col1}, {col2})"
                    );
                    assert_eq!(refreshed.len(), 4);
                    assert!(not_repeated);
                    chip_checked += 1;
                }
                other => {
                    panic!("unexpected row kind '{other}' in builder_self_evolution_table.json")
                }
            }
        }

        // Exhaustive negative check over ALL 12 × 18 = 216 `(state, event)` pairs!
        for &state in &BuilderEvolutionState::ALL {
            for &event in &BuilderEvolutionEvent::ALL {
                if !seen_fsm_edges.contains(&(state, event)) {
                    assert_eq!(
                        builder_evolution_step(state, event),
                        None,
                        "extra unlisted FSM transition ({:?}, {:?}) diverges from Lean table",
                        state,
                        event
                    );
                }
            }
        }

        // BE1: Zero silent behavioral mutation & explicit user confirmation required.
        let rt0 = BuilderEvolutionRuntime {
            fsm: BuilderEvolutionState::LiveCanvas,
            live_version: 5,
            has_pending_proposal: false,
            vault_records: 19,
        };
        let rt_pending = rt0.step(BuilderEvolutionEvent::UsageSignal);
        assert_eq!(rt_pending.fsm, BuilderEvolutionState::ProposalPending);
        assert_eq!(rt_pending.live_version, 5);
        assert!(rt_pending.has_pending_proposal);
        assert_eq!(rt_pending.vault_records, 19);
        for &ev in &BuilderEvolutionEvent::ALL {
            let next_rt = rt_pending.step(ev);
            assert_eq!(
                next_rt.live_version, 5,
                "BE1b violated: event {ev:?} mutated live_version directly from ProposalPending"
            );
            assert_eq!(
                next_rt.fsm == BuilderEvolutionState::VerifyingOracle,
                ev == BuilderEvolutionEvent::UserConfirmProposal
            );
            assert_eq!(next_rt.vault_records, 19);
        }

        // BE3: Bounded repair loop termination (`<= attempts + fuel`).
        for fuel in 0..=4 {
            assert!(bounded_repair_loop(|_| false, fuel, 0) <= fuel);
            assert_eq!(bounded_repair_loop(|a| a == 2, fuel, 0), fuel.min(2));
        }

        // BE4: Deadlock freedom — every state reaches `LiveCanvas` via finite valid transitions,
        // and every runtime step preserves `vault_records`.
        for &start in &BuilderEvolutionState::ALL {
            let mut visited = BTreeSet::new();
            let mut queue = VecDeque::from([start]);
            let mut reached_live = false;
            while let Some(cur) = queue.pop_front() {
                if cur == BuilderEvolutionState::LiveCanvas {
                    reached_live = true;
                    break;
                }
                if !visited.insert(cur) {
                    continue;
                }
                for &ev in &BuilderEvolutionEvent::ALL {
                    let rt = BuilderEvolutionRuntime {
                        fsm: cur,
                        live_version: 1,
                        has_pending_proposal: false,
                        vault_records: 42,
                    };
                    assert_eq!(rt.step(ev).vault_records, 42);
                    if let Some(next) = builder_evolution_step(cur, ev) {
                        queue.push_back(next);
                    }
                }
            }
            assert!(
                reached_live,
                "BE4 deadlock freedom violated: state {start:?} cannot reach LiveCanvas"
            );
        }

        // BE5: All 5 interactive builder states have valid 1-step `TapObjectAndSpeak` AND
        // `FreeformVoiceVibecode` transitions.
        for &state in &BuilderEvolutionState::INTERACTIVE_STATES {
            assert!(state.is_interactive());
            assert_eq!(
                builder_evolution_step(state, BuilderEvolutionEvent::TapObjectAndSpeak),
                Some(BuilderEvolutionState::LiveCanvas)
            );
            assert_eq!(
                builder_evolution_step(state, BuilderEvolutionEvent::FreeformVoiceVibecode),
                Some(BuilderEvolutionState::FreeformVibecode)
            );
        }

        // Live `SculptSession` BE2 check: tapping chip 1..=4 refreshes 4 orthogonal chips and
        // does not repeat the just-applied chip ID.
        for chip_index in 1u8..=4 {
            let (mut session, _) = SculptSession::from_archetype(&RecallArchetypeRequest {
                archetype_id: "hubspot_crm_deal_pipeline".to_string(),
                device_group: Some("dg1_iphone_pro_metal".to_string()),
                ..Default::default()
            })
            .expect("init sculpt session");
            let applied_id = session.latest_suggestions[(chip_index - 1) as usize]
                .id
                .clone();
            let receipt = session
                .apply_one_click_index(chip_index)
                .expect("apply 1-click chip");
            assert_eq!(receipt.next_step_suggestions.len(), 4);
            assert!(
                receipt
                    .next_step_suggestions
                    .iter()
                    .all(|c| c.id != applied_id),
                "live BE2 violation: chip '{applied_id}' repeated immediately after apply"
            );
        }

        assert_eq!(fsm_checked, 47);
        assert_eq!(oracle_checked, 16);
        assert_eq!(chip_checked, 12);
        assert_eq!(fsm_checked + oracle_checked + chip_checked, 75);
    }

    /// Test 5: Live end-to-end Gear 3 cross-app gene-splice of a semantic slot from
    /// `flighty_boarding_gate_tracker` into `hubspot_crm_deal_pipeline`, proving the spliced
    /// `MicroAppBundle` passes `run_full_ui_validation_oracle` (`5/5` viewports, all `4` themes,
    /// `0` violations, `ForbidNetworkEgress`, unique `splice_flighty_boarding_gate_tracker_*` IDs,
    /// and bounded tree depth `<= 6`).
    #[test]
    fn compose_archetype_slot_live_hubspot_plus_flighty_passes_3_stage_oracle() {
        let host = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "hubspot_crm_deal_pipeline".to_string(),
            device_group: Some("dg1_iphone_pro_metal".to_string()),
            ..Default::default()
        })
        .expect("recall hubspot_crm_deal_pipeline");

        let donor = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "flighty_boarding_gate_tracker".to_string(),
            device_group: Some("dg1_iphone_pro_metal".to_string()),
            ..Default::default()
        })
        .expect("recall flighty_boarding_gate_tracker");

        // Splice Flighty's primary boarding-gate countdown slot into HubSpot's CRM deal pipeline!
        let spliced =
            compose_archetype_slot(&host.bundle, &donor.bundle, SemanticSlotName::PrimaryChart)
                .expect("compose_archetype_slot(hubspot, flighty, PrimaryChart) must succeed");

        assert_eq!(spliced.host_archetype_id, "hubspot_crm_deal_pipeline");
        assert_eq!(spliced.donor_archetype_id, "flighty_boarding_gate_tracker");
        assert_eq!(spliced.spliced_slot, SemanticSlotName::PrimaryChart);
        assert_eq!(
            spliced.spliced_root_node_id,
            "splice_flighty_boarding_gate_tracker_slot_primary_chart"
        );
        assert!(spliced.forbid_network_egress);
        assert!(
            spliced
                .bundle
                .swl_workflow
                .guardrails
                .iter()
                .any(|g| matches!(g.check, GuardrailCheck::ForbidNetworkEgress)),
            "ForbidNetworkEgress guardrail must remain active on spliced bundle"
        );
        assert!(
            spliced.tree_depth <= MAX_GENE_SPLICE_DEPTH,
            "spliced tree depth {} must stay <= {}",
            spliced.tree_depth,
            MAX_GENE_SPLICE_DEPTH
        );
        assert!(
            spliced
                .spliced_node_ids
                .iter()
                .all(|id| id.starts_with("splice_flighty_boarding_gate_tracker_")),
            "all spliced node IDs must carry the disjoint donor prefix"
        );

        // Verify full 3-stage headless UI Validation Oracle (`5/5` viewports, all `4` themes, `0` violations).
        let oracle = run_full_ui_validation_oracle(
            &spliced.bundle,
            Some(&host.resolved_theme),
            Some(&host.style_genome),
        );
        assert!(
            oracle.ok,
            "spliced HubSpot+Flighty bundle failed 3-stage UI oracle: {:?}",
            oracle.errors
        );
        assert!(oracle.stage1_schema_ok);
        assert!(oracle.stage2_wcag_ok);
        assert!(oracle.stage3_geometry_ok);
        assert_eq!(oracle.theme_reports.len(), 4);
        assert!(oracle.theme_reports.iter().all(|t| t.passed));
        assert_eq!(oracle.viewports_passed, 5);
        assert_eq!(oracle.viewports_total, 5);
        assert!(oracle
            .viewport_reports
            .iter()
            .all(|v| v.passed && v.violations.is_empty()));
        assert!(oracle.errors.is_empty());

        // Confirm BE3 3-stage oracle gate routes the passing spliced bundle straight to `LiveCanvas`.
        let gate_next =
            decide_oracle_transition(OracleStageOutcome::from_oracle_report(&oracle), 2);
        assert_eq!(gate_next, BuilderEvolutionState::LiveCanvas);
    }

    /// Test 6: Exhaustively locks all 45 rows of `formal/pq_wallet_percolator_safety_table.json`
    /// (`8` PQW1 mnemonic round-trip + `7` PQW2 seed-sink & burn/swzip isolation + `9` PERC1
    /// Percolator conservation & rollback + `4` PERC3 checked arithmetic + `10` PERC2 pre-flight
    /// `ML-DSA-65` guard + `7` PUB1 store publish gate rows) plus exhaustive `2^8` & `2^6` theorem
    /// checks.
    #[test]
    fn conformance_pq_wallet_percolator_safety_table_45_rows() {
        let raw = include_str!("../../../formal/pq_wallet_percolator_safety_table.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(raw)
            .expect("formal/pq_wallet_percolator_safety_table.json must parse as 4-col rows");
        assert_eq!(
            rows.len(),
            LEAN_PQ_WALLET_PERCOLATOR_CONFORMANCE_ROWS,
            "pq_wallet_percolator_safety_table.json must contain exactly 45 Lean-proved rows"
        );

        let sample_entropy_primary = PqEntropy {
            w0: 0x0123_4567_89AB_CDEF,
            w1: 0xFEDC_BA98_7654_3210,
            w2: 0x1122_3344_5566_7788,
            w3: 0x8877_6655_4433_2211,
        };
        let sample_entropy_zero = PqEntropy::default();
        let sample_entropy_max = PqEntropy {
            w0: u64::MAX,
            w1: u64::MAX,
            w2: u64::MAX,
            w3: u64::MAX,
        };
        let empty_pp = PqPassphraseTag {
            label: String::new(),
            salt: 0,
        };
        let hardened_pp = PqPassphraseTag {
            label: "sovereign_vault_2026".to_string(),
            salt: 9001,
        };

        let m_primary = encode_pq_mnemonic(sample_entropy_primary);
        let m_zero = encode_pq_mnemonic(sample_entropy_zero);
        let m_max = encode_pq_mnemonic(sample_entropy_max);

        let corrupt_first_word = |m: &PqMnemonicPhrase| -> PqMnemonicPhrase {
            let mut out = m.clone();
            if let Some(first) = out.words.first_mut() {
                *first = (*first + 1) % PQ_MNEMONIC_WORD_RADIX;
            }
            out
        };
        let corrupt_checksum_only = |m: &PqMnemonicPhrase| -> PqMnemonicPhrase {
            let mut out = m.clone();
            out.checksum = (out.checksum + 1) % PQ_MNEMONIC_CHECKSUM_BOUND;
            out
        };
        let truncate_phrase = |m: &PqMnemonicPhrase| -> PqMnemonicPhrase {
            PqMnemonicPhrase {
                words: m.words.iter().skip(1).copied().collect(),
                checksum: m.checksum,
            }
        };
        let inject_out_of_range_word = |m: &PqMnemonicPhrase| -> PqMnemonicPhrase {
            let mut out = m.clone();
            if let Some(first) = out.words.first_mut() {
                *first = PQ_MNEMONIC_WORD_RADIX;
            }
            out
        };

        let sample_ledger = PercolatorLedger {
            base_stock: 100_000,
            domain_a: 50_000,
            domain_b: 40_000,
            insurance_pool: 10_000,
        };
        let op_same_domain_settle = PercolatorTransferOp {
            from_domain: PercolatorDomain::DomainA,
            to_domain: PercolatorDomain::DomainA,
            amount: 10_000,
            fee_bps: 25,
            oracle_stale: false,
            price_move_bps: 120,
            max_price_clamp_bps: 500,
            post_margin_bps: 1200,
            maint_margin_bps: 500,
            explicit_cross_domain_auth: false,
        };
        let op_authorized_cross_domain = PercolatorTransferOp {
            from_domain: PercolatorDomain::DomainA,
            to_domain: PercolatorDomain::BaseStock,
            amount: 20_000,
            fee_bps: 50,
            oracle_stale: false,
            price_move_bps: 200,
            max_price_clamp_bps: 500,
            post_margin_bps: 900,
            maint_margin_bps: 500,
            explicit_cross_domain_auth: true,
        };
        let op_unauthorized_drain = PercolatorTransferOp {
            from_domain: PercolatorDomain::DomainB,
            to_domain: PercolatorDomain::DomainA,
            amount: 15_000,
            fee_bps: 10,
            oracle_stale: false,
            price_move_bps: 50,
            max_price_clamp_bps: 500,
            post_margin_bps: 1500,
            maint_margin_bps: 500,
            explicit_cross_domain_auth: false,
        };
        let op_stale_oracle = PercolatorTransferOp {
            oracle_stale: true,
            ..op_authorized_cross_domain
        };
        let op_clamped_price_breach = PercolatorTransferOp {
            price_move_bps: 650,
            max_price_clamp_bps: 500,
            ..op_authorized_cross_domain
        };
        let op_insolvent_margin = PercolatorTransferOp {
            post_margin_bps: 450,
            maint_margin_bps: 500,
            ..op_authorized_cross_domain
        };
        let op_source_overdraw = PercolatorTransferOp {
            amount: 99_999,
            ..op_authorized_cross_domain
        };
        let op_excessive_fee = PercolatorTransferOp {
            fee_bps: 10_001,
            ..op_authorized_cross_domain
        };

        let clean_tx_bio = HiddenManipulationFlags {
            biometric_confirmed: true,
            ..Default::default()
        };

        let mut pq_mnemonic_checked = 0usize;
        let mut pq_sink_checked = 0usize;
        let mut percolator_checked = 0usize;
        let mut checked_arith_checked = 0usize;
        let mut preflight_checked = 0usize;
        let mut store_publish_checked = 0usize;

        for [kind, case_id, input, expected] in &rows {
            match kind.as_str() {
                "pq_mnemonic_roundtrip" => {
                    let (phrase, pp, expected_ent) = match case_id.as_str() {
                        "primary_seed_empty_passphrase" => {
                            (m_primary.clone(), &empty_pp, Some(sample_entropy_primary))
                        }
                        "primary_seed_hardened_passphrase" => (
                            m_primary.clone(),
                            &hardened_pp,
                            Some(sample_entropy_primary),
                        ),
                        "zero_entropy_boundary" => {
                            (m_zero.clone(), &empty_pp, Some(sample_entropy_zero))
                        }
                        "max_u64_limbs_boundary" => {
                            (m_max.clone(), &hardened_pp, Some(sample_entropy_max))
                        }
                        "paper_typo_word0_rejected" => {
                            (corrupt_first_word(&m_primary), &empty_pp, None)
                        }
                        "corrupted_checksum_rejected" => {
                            (corrupt_checksum_only(&m_primary), &empty_pp, None)
                        }
                        "truncated_23_words_rejected" => {
                            (truncate_phrase(&m_primary), &empty_pp, None)
                        }
                        "out_of_range_word_2048_rejected" => {
                            (inject_out_of_range_word(&m_primary), &empty_pp, None)
                        }
                        other => panic!("unexpected pq_mnemonic_roundtrip case_id '{other}'"),
                    };
                    let actual_input = format!(
                        "words={}|cs={}|pp_salt={}",
                        phrase.words.len(),
                        phrase.checksum,
                        pp.salt
                    );
                    assert_eq!(
                        actual_input, *input,
                        "Lean PQW1 input mismatch on '{case_id}'"
                    );

                    let chk_ok = verify_pq_mnemonic_checksum(&phrase);
                    let decoded = decode_pq_mnemonic(&phrase);
                    let restored = restore_pq_wallet_from_written_words(&phrase, pp);
                    let decode_match = decoded == expected_ent;
                    let wallet_match = match expected_ent {
                        Some(ent) => restored == Some(derive_pq_wallet(ent, pp)),
                        None => restored.is_none(),
                    };
                    let domain_sep = match restored {
                        Some(keys) => keys.is_domain_separated().to_string(),
                        None => "na".to_string(),
                    };
                    let actual_expected = format!(
                        "checksum_ok={chk_ok}|restored_some={}|decode_match={decode_match}|wallet_match={wallet_match}|domain_sep={domain_sep}",
                        restored.is_some()
                    );
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean PQW1 output mismatch on '{case_id}'"
                    );
                    assert!(decode_match && wallet_match);
                    if let Some(keys) = restored {
                        assert!(keys.is_domain_separated());
                    }
                    pq_mnemonic_checked += 1;
                }
                "pq_seed_sink_isolation" => {
                    if case_id == "burn_wallet_and_swzip_sanitize" {
                        let active_vault = PqWalletVaultState {
                            seed: Some(sample_entropy_primary),
                            mnemonic: Some(m_primary.clone()),
                            active_keys: Some(derive_pq_wallet(
                                sample_entropy_primary,
                                &hardened_pp,
                            )),
                            ambient_egress_bytes: 42,
                            burned: false,
                        };
                        let actual_input = format!(
                            "pre_seed={}|pre_mnemonic={}|pre_egress={}",
                            active_vault.seed.is_some(),
                            active_vault.mnemonic.is_some(),
                            active_vault.ambient_egress_bytes
                        );
                        assert_eq!(actual_input, *input);

                        let burned = burn_pq_wallet(active_vault.clone());
                        let swzip = sanitize_pq_wallet_for_swzip(&active_vault);
                        let actual_expected = format!(
                            "burn_seed_none={}|burn_mnem_none={}|burn_keys_none={}|burn_egress={}|swzip_seed_none={}|swzip_mnem_none={}|swzip_egress={}",
                            burned.seed.is_none(),
                            burned.mnemonic.is_none(),
                            burned.active_keys.is_none(),
                            burned.ambient_egress_bytes,
                            swzip.seed.is_none(),
                            swzip.mnemonic.is_none(),
                            swzip.ambient_egress_bytes
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean PQW2 burn/swzip mismatch on '{case_id}'"
                        );
                        assert!(burned.burned);
                        assert_eq!(burn_pq_wallet(burned.clone()), burned);
                        assert_eq!(swzip.active_keys, active_vault.active_keys);
                    } else {
                        let sink = PqSeedSink::parse(case_id)
                            .unwrap_or_else(|| panic!("unknown PqSeedSink '{case_id}'"));
                        assert_eq!(format!("sink={}", sink.as_str()), *input);
                        let allowed = allow_pq_seed_output(sink);
                        let emit_seed =
                            emit_pq_seed_to_sink(sample_entropy_primary, sink).is_some();
                        let emit_mnem = emit_pq_mnemonic_to_sink(&m_primary, sink).is_some();
                        let actual_expected = format!(
                            "allow_seed={allowed}|emit_seed={emit_seed}|emit_mnemonic={emit_mnem}"
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean PQW2 sink mismatch on '{case_id}'"
                        );
                        if allowed {
                            assert!(matches!(
                                sink,
                                PqSeedSink::HsmSecureStorage | PqSeedSink::PaperOfflineDisplay
                            ));
                        } else {
                            assert!(!emit_seed && !emit_mnem);
                        }
                    }
                    pq_sink_checked += 1;
                }
                "percolator_conservation" => {
                    if case_id == "mixed_6op_trace_conservation" {
                        let trace_ops = [
                            op_same_domain_settle,
                            op_unauthorized_drain,
                            op_authorized_cross_domain,
                            op_stale_oracle,
                            op_insolvent_margin,
                            op_source_overdraw,
                        ];
                        let actual_input = format!(
                            "ops={}|start_total={}",
                            trace_ops.len(),
                            sample_ledger.total_balance()
                        );
                        assert_eq!(actual_input, *input);
                        let trace_final = apply_percolator_trace(sample_ledger, &trace_ops);
                        let conserved =
                            trace_final.total_balance() == sample_ledger.total_balance();
                        let actual_expected = format!(
                            "end_total={}|conserved={conserved}|domain_b={}|insurance={}",
                            trace_final.total_balance(),
                            trace_final.domain_b,
                            trace_final.insurance_pool
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean PERC1 trace mismatch on '{case_id}'"
                        );
                        assert!(conserved);
                    } else {
                        let op = match case_id.as_str() {
                            "same_domain_a_fee_settlement" => op_same_domain_settle,
                            "authorized_cross_domain_a_to_base" => op_authorized_cross_domain,
                            "unauthorized_domain_b_drain_blocked" => op_unauthorized_drain,
                            "stale_oracle_blocked" => op_stale_oracle,
                            "price_clamp_breach_blocked" => op_clamped_price_breach,
                            "insolvent_margin_blocked" => op_insolvent_margin,
                            "source_overdraw_blocked" => op_source_overdraw,
                            "excessive_fee_bps_blocked" => op_excessive_fee,
                            other => panic!("unexpected percolator_conservation case_id '{other}'"),
                        };
                        let actual_input = format!(
                            "from={}|to={}|amt={}|fee_bps={}",
                            op.from_domain.as_str(),
                            op.to_domain.as_str(),
                            op.amount,
                            op.fee_bps
                        );
                        assert_eq!(
                            actual_input, *input,
                            "Lean PERC1 input mismatch on '{case_id}'"
                        );
                        let (after_ledger, accepted) =
                            apply_percolator_step_or_rollback(sample_ledger, &op);
                        let conserved =
                            after_ledger.total_balance() == sample_ledger.total_balance();
                        let domain_b_isolated = after_ledger.domain_b == sample_ledger.domain_b;
                        let outcome = if accepted {
                            "committed"
                        } else if after_ledger == sample_ledger {
                            "rolled_back_exact"
                        } else {
                            "rollback_mismatch"
                        };
                        let actual_expected = format!(
                            "accepted={accepted}|outcome={outcome}|conserved={conserved}|domain_b_isolated={domain_b_isolated}|total={}",
                            after_ledger.total_balance()
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean PERC1 output mismatch on '{case_id}'"
                        );
                        assert!(conserved && domain_b_isolated);
                    }
                    percolator_checked += 1;
                }
                "checked_arithmetic" => {
                    let kv = parse_pipe_kv(input);
                    let actual_expected = match case_id.as_str() {
                        "fee_25bps_on_10000" | "fee_10000bps_full_cap" => {
                            let amt: u64 = kv["amt"].parse().expect("u64 amt");
                            let bps: u64 = kv["bps"].parse().expect("u64 bps");
                            let fee = checked_fee_amount(amt, bps);
                            let net = checked_net_amount(amt, bps);
                            let le_principal = fee <= amt;
                            assert!(le_principal);
                            assert_eq!(net + fee, amt);
                            format!("fee={fee}|net={net}|le_principal={le_principal}")
                        }
                        "margin_zero_notional_guarded" => {
                            let equity: u64 = kv["equity"].parse().expect("u64 equity");
                            let notional: u64 = kv["notional"].parse().expect("u64 notional");
                            let margin_none = checked_margin_bps(equity, notional).is_none();
                            let div_zero_none = checked_div_u64(equity, notional).is_none();
                            assert!(margin_none && div_zero_none);
                            format!("margin_none={margin_none}|div_zero_none={div_zero_none}")
                        }
                        "margin_valid_and_u64_overflow" => {
                            let equity: u64 = kv["equity"].parse().expect("u64 equity");
                            let notional: u64 = kv["notional"].parse().expect("u64 notional");
                            let margin_bps = checked_margin_bps(equity, notional).unwrap_or(0);
                            let mul_overflow_none = checked_mul_u64(1u128 << 64, 2).is_none();
                            assert!(mul_overflow_none);
                            format!("margin_bps={margin_bps}|mul_overflow_none={mul_overflow_none}")
                        }
                        other => panic!("unexpected checked_arithmetic case_id '{other}'"),
                    };
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean PERC3 arithmetic mismatch on '{case_id}'"
                    );
                    checked_arith_checked += 1;
                }
                "preflight_mldsa65_guard" => {
                    let tx = match case_id.as_str() {
                        "clean_biometric_approved" => clean_tx_bio,
                        "clean_without_biometric_awaits" => HiddenManipulationFlags {
                            biometric_confirmed: false,
                            ..clean_tx_bio
                        },
                        "block_1_hidden_authority_takeover" => HiddenManipulationFlags {
                            hidden_authority_takeover: true,
                            ..clean_tx_bio
                        },
                        "block_2_approval_exceeds_user_cap" => HiddenManipulationFlags {
                            approval_exceeds_user_cap: true,
                            ..clean_tx_bio
                        },
                        "block_3_recipient_mismatch" => HiddenManipulationFlags {
                            recipient_mismatch: true,
                            ..clean_tx_bio
                        },
                        "block_4_conservation_violation" => HiddenManipulationFlags {
                            conservation_violation: true,
                            ..clean_tx_bio
                        },
                        "block_5_toxic_oracle_or_matcher" => HiddenManipulationFlags {
                            toxic_oracle_or_matcher: true,
                            ..clean_tx_bio
                        },
                        "block_6_margin_insolvency" => HiddenManipulationFlags {
                            margin_insolvency: true,
                            ..clean_tx_bio
                        },
                        "block_7_untrusted_origin_taint" => HiddenManipulationFlags {
                            untrusted_origin_taint: true,
                            ..clean_tx_bio
                        },
                        "sim_bridge_unauthorized_drain_blocked" => {
                            inspect_simulated_percolator_transfer(
                                sample_ledger,
                                &op_unauthorized_drain,
                                false,
                                false,
                                false,
                                false,
                                true,
                            )
                        }
                        other => panic!("unexpected preflight_mldsa65_guard case_id '{other}'"),
                    };
                    let actual_input = format!(
                        "has_manip={}|bio={}",
                        tx.has_any_hidden_manipulation(),
                        tx.biometric_confirmed
                    );
                    assert_eq!(
                        actual_input, *input,
                        "Lean PERC2 input mismatch on '{case_id}'"
                    );
                    let dec = preflight_and_sign_mldsa65(&tx);
                    let actual_expected = format!(
                        "decision={}|approved={}",
                        dec.wire_name(),
                        dec.is_approved()
                    );
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean PERC2 output mismatch on '{case_id}'"
                    );
                    preflight_checked += 1;
                }
                "store_publish_gate" => {
                    let kv = parse_pipe_kv(input);
                    let checklist = StorePublishChecklist {
                        declarative_only_252: kv["d252"].parse().expect("bool d252"),
                        zero_egress_privacy_label: kv["priv"].parse().expect("bool priv"),
                        permission_rationales_complete: kv["perm"].parse().expect("bool perm"),
                        wcag_and_5_viewports_pass: kv["wcag"].parse().expect("bool wcag"),
                        android_16kb_elf_aligned: kv["elf16k"].parse().expect("bool elf16k"),
                        pq_manifest_signed: kv["pqsig"].parse().expect("bool pqsig"),
                    };
                    let can_pub = checklist.can_publish();
                    let decision = evaluate_store_publish(&checklist);
                    let actual_expected =
                        format!("can_publish={can_pub}|outcome={}", decision.wire_name());
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean PUB1 store publish gate mismatch on '{case_id}'"
                    );
                    assert_eq!(decision.is_ready(), can_pub);
                    store_publish_checked += 1;
                }
                other => panic!(
                    "unexpected row kind '{other}' in formal/pq_wallet_percolator_safety_table.json"
                ),
            }
        }

        // Exhaustive PERC2d biconditional verification over all 2^8 = 256 flag combinations.
        for mask in 0u16..256 {
            let flags = HiddenManipulationFlags {
                hidden_authority_takeover: (mask & 1) != 0,
                approval_exceeds_user_cap: (mask & 2) != 0,
                recipient_mismatch: (mask & 4) != 0,
                conservation_violation: (mask & 8) != 0,
                toxic_oracle_or_matcher: (mask & 16) != 0,
                margin_insolvency: (mask & 32) != 0,
                untrusted_origin_taint: (mask & 64) != 0,
                biometric_confirmed: (mask & 128) != 0,
            };
            let dec = preflight_and_sign_mldsa65(&flags);
            let should_approve = !flags.has_any_hidden_manipulation() && flags.biometric_confirmed;
            assert_eq!(dec.is_approved(), should_approve);
            if flags.has_any_hidden_manipulation() {
                assert!(matches!(
                    dec,
                    MlDsa65PreflightDecision::BlockedHiddenManipulation(_)
                ));
            } else if !flags.biometric_confirmed {
                assert_eq!(dec, MlDsa65PreflightDecision::AwaitingBiometric);
            }
        }

        // Exhaustive PUB1a–c verification over all 2^6 = 64 checklist combinations.
        for mask in 0u8..64 {
            let checklist = StorePublishChecklist {
                declarative_only_252: (mask & 1) != 0,
                zero_egress_privacy_label: (mask & 2) != 0,
                permission_rationales_complete: (mask & 4) != 0,
                wcag_and_5_viewports_pass: (mask & 8) != 0,
                android_16kb_elf_aligned: (mask & 16) != 0,
                pq_manifest_signed: (mask & 32) != 0,
            };
            let dec = evaluate_store_publish(&checklist);
            assert_eq!(checklist.can_publish(), mask == 63);
            assert_eq!(dec.is_ready(), checklist.can_publish());
        }

        assert_eq!(pq_mnemonic_checked, 8);
        assert_eq!(pq_sink_checked, 7);
        assert_eq!(percolator_checked, 9);
        assert_eq!(checked_arith_checked, 4);
        assert_eq!(preflight_checked, 10);
        assert_eq!(store_publish_checked, 7);
        assert_eq!(
            pq_mnemonic_checked
                + pq_sink_checked
                + percolator_checked
                + checked_arith_checked
                + preflight_checked
                + store_publish_checked,
            45
        );
    }

    /// Test 7: Exhaustively locks all 42 rows of `formal/hardware_setup_human_pq_table.json`
    /// (`17` HWI1 hardware introspection & KV/substrate + `13` POH1 `swpoh1` attestation &
    /// 24-word recovery rebind + `12` SETUP1 monotonic guided setup FSM rows) plus full theorem
    /// parity checks (`HWI1`, `POH1`, `SETUP1`).
    #[test]
    fn conformance_hardware_setup_human_pq_table_42_rows() {
        let raw = include_str!("../../../formal/hardware_setup_human_pq_table.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(raw)
            .expect("formal/hardware_setup_human_pq_table.json must parse as 4-col rows");
        assert_eq!(
            rows.len(),
            LEAN_HARDWARE_SETUP_HUMAN_PQ_CONFORMANCE_ROWS,
            "hardware_setup_human_pq_table.json must contain exactly 42 Lean-proved rows"
        );

        let hw_android_go_2gb_blocked = HardwareIntrospectionProfile {
            ram_mb: 2048,
            avail_ram_mb: 520,
            jetsam_mb: 0,
            p_cores: 0,
            e_cores: 4,
            gpu_class: HardwareGpuClass::CpuOnly,
            npu_tops: 0,
            thermal_state: 0,
            battery_pct: 70,
            plugged_in: false,
            os_kind: HardwareOsKind::Android,
            os_api_level: 33,
            avf_pkvm: false,
            lan_paired_ram_gb: 0,
        };
        let hw_android_go_2gb_router_floor = HardwareIntrospectionProfile {
            avail_ram_mb: 780,
            ..hw_android_go_2gb_blocked
        };
        let hw_iphone_se_4gb = HardwareIntrospectionProfile {
            ram_mb: 4096,
            avail_ram_mb: 2100,
            jetsam_mb: 2400,
            p_cores: 2,
            e_cores: 4,
            gpu_class: HardwareGpuClass::MobileMid,
            npu_tops: 15,
            thermal_state: 0,
            battery_pct: 80,
            plugged_in: false,
            os_kind: HardwareOsKind::Ios,
            os_api_level: 18,
            avf_pkvm: false,
            lan_paired_ram_gb: 0,
        };
        let hw_iphone_13_6gb = HardwareIntrospectionProfile {
            ram_mb: 6144,
            avail_ram_mb: 3400,
            jetsam_mb: 3400,
            p_cores: 2,
            e_cores: 4,
            gpu_class: HardwareGpuClass::MobileMid,
            npu_tops: 15,
            thermal_state: 1,
            battery_pct: 55,
            plugged_in: false,
            os_kind: HardwareOsKind::Ios,
            os_api_level: 18,
            avf_pkvm: false,
            lan_paired_ram_gb: 0,
        };
        let hw_iphone_16_pro_8gb = HardwareIntrospectionProfile {
            ram_mb: 8192,
            avail_ram_mb: 3900,
            jetsam_mb: 4600,
            p_cores: 2,
            e_cores: 4,
            gpu_class: HardwareGpuClass::MobileFlagship,
            npu_tops: 35,
            thermal_state: 0,
            battery_pct: 90,
            plugged_in: false,
            os_kind: HardwareOsKind::Ios,
            os_api_level: 18,
            avf_pkvm: false,
            lan_paired_ram_gb: 0,
        };
        let hw_galaxy_s25_s26_ultra_12gb = HardwareIntrospectionProfile {
            ram_mb: 12288,
            avail_ram_mb: 6400,
            jetsam_mb: 0,
            p_cores: 2,
            e_cores: 6,
            gpu_class: HardwareGpuClass::MobileFlagship,
            npu_tops: 45,
            thermal_state: 0,
            battery_pct: 85,
            plugged_in: false,
            os_kind: HardwareOsKind::Android,
            os_api_level: 35,
            avf_pkvm: true,
            lan_paired_ram_gb: 0,
        };
        let hw_pixel_10_pro_android16_avf = HardwareIntrospectionProfile {
            ram_mb: 16384,
            avail_ram_mb: 7200,
            jetsam_mb: 0,
            p_cores: 2,
            e_cores: 6,
            gpu_class: HardwareGpuClass::MobileFlagship,
            npu_tops: 50,
            thermal_state: 0,
            battery_pct: 78,
            plugged_in: false,
            os_kind: HardwareOsKind::Android,
            os_api_level: 36,
            avf_pkvm: true,
            lan_paired_ram_gb: 0,
        };
        let hw_ipad_pro_13_16gb = HardwareIntrospectionProfile {
            ram_mb: 16384,
            avail_ram_mb: 8400,
            jetsam_mb: 10240,
            p_cores: 4,
            e_cores: 6,
            gpu_class: HardwareGpuClass::AppleSilicon,
            npu_tops: 38,
            thermal_state: 0,
            battery_pct: 92,
            plugged_in: false,
            os_kind: HardwareOsKind::Ios,
            os_api_level: 18,
            avf_pkvm: false,
            lan_paired_ram_gb: 0,
        };
        let hw_ipad_pro_13_paired_lan = HardwareIntrospectionProfile {
            lan_paired_ram_gb: 32,
            ..hw_ipad_pro_13_16gb
        };
        let hw_iphone_13_paired_lan = HardwareIntrospectionProfile {
            lan_paired_ram_gb: 16,
            ..hw_iphone_13_6gb
        };
        let hw_legacy_android_api34 = HardwareIntrospectionProfile {
            ram_mb: 8192,
            avail_ram_mb: 3600,
            jetsam_mb: 0,
            p_cores: 2,
            e_cores: 6,
            gpu_class: HardwareGpuClass::MobileMid,
            npu_tops: 20,
            thermal_state: 0,
            battery_pct: 75,
            plugged_in: false,
            os_kind: HardwareOsKind::Android,
            os_api_level: 34,
            avf_pkvm: true,
            lan_paired_ram_gb: 0,
        };
        let hw_android15_no_pkvm = HardwareIntrospectionProfile {
            os_api_level: 35,
            avf_pkvm: false,
            ..hw_legacy_android_api34
        };
        let hw_thermal_serious_3 = HardwareIntrospectionProfile {
            thermal_state: 3,
            ..hw_galaxy_s25_s26_ultra_12gb
        };
        let hw_thermal_warm_2 = HardwareIntrospectionProfile {
            thermal_state: 2,
            ..hw_pixel_10_pro_android16_avf
        };
        let hw_low_battery_unplugged = HardwareIntrospectionProfile {
            plugged_in: false,
            battery_pct: 10,
            ..hw_pixel_10_pro_android16_avf
        };
        let hw_low_battery_plugged_in = HardwareIntrospectionProfile {
            plugged_in: true,
            battery_pct: 10,
            ..hw_pixel_10_pro_android16_avf
        };
        let hw_desktop_workstation = HardwareIntrospectionProfile {
            ram_mb: 65536,
            avail_ram_mb: 32768,
            jetsam_mb: 0,
            p_cores: 12,
            e_cores: 4,
            gpu_class: HardwareGpuClass::AppleSilicon,
            npu_tops: 38,
            thermal_state: 0,
            battery_pct: 100,
            plugged_in: true,
            os_kind: HardwareOsKind::Desktop,
            os_api_level: 15,
            avf_pkvm: false,
            lan_paired_ram_gb: 0,
        };

        let base_challenge = SwPoh1Challenge {
            nonce: 0x9F12_A401,
            issued_at_sec: 1_770_000_000,
            ttl_sec: 120,
            prev_counter: 41,
            new_counter: 42,
        };
        let valid_enclave_proof =
            capture_swpoh1_enclave_presence(0x51A0_9C01, 101, true, true, true, true, true);
        assert_eq!(valid_enclave_proof.biometric_bytes_leaked, 0);

        let setup_at_stage =
            |profile: HardwareIntrospectionProfile, did: u64, eid: u64, stage_idx: u8| {
                let events: Vec<SetupFsmEvent> = match stage_idx {
                    0 => vec![],
                    1 => vec![SetupFsmEvent::ProbeHardware(profile)],
                    2 => vec![
                        SetupFsmEvent::ProbeHardware(profile),
                        SetupFsmEvent::PlanModelsAndKv,
                    ],
                    3 => vec![
                        SetupFsmEvent::ProbeHardware(profile),
                        SetupFsmEvent::PlanModelsAndKv,
                        SetupFsmEvent::LockPrivacyBubble,
                    ],
                    4 => vec![
                        SetupFsmEvent::ProbeHardware(profile),
                        SetupFsmEvent::PlanModelsAndKv,
                        SetupFsmEvent::LockPrivacyBubble,
                        SetupFsmEvent::SecurePqWallet { pq_did: did },
                    ],
                    5 => vec![
                        SetupFsmEvent::ProbeHardware(profile),
                        SetupFsmEvent::PlanModelsAndKv,
                        SetupFsmEvent::LockPrivacyBubble,
                        SetupFsmEvent::SecurePqWallet { pq_did: did },
                        SetupFsmEvent::BindHumanEnclave {
                            enclave_id: eid,
                            biometric_passed: true,
                            liveness_passed: true,
                            hardware_backed: true,
                        },
                    ],
                    _ => vec![
                        SetupFsmEvent::ProbeHardware(profile),
                        SetupFsmEvent::PlanModelsAndKv,
                        SetupFsmEvent::LockPrivacyBubble,
                        SetupFsmEvent::SecurePqWallet { pq_did: did },
                        SetupFsmEvent::BindHumanEnclave {
                            enclave_id: eid,
                            biometric_passed: true,
                            liveness_passed: true,
                            hardware_backed: true,
                        },
                        SetupFsmEvent::FinalizeSovereignReady,
                    ],
                };
                let st = run_setup_fsm_trace(&SetupFsmState::default(), &events)
                    .expect("canonical setup trace must succeed");
                assert!(st.is_well_formed());
                st
            };

        let did = 0x51A0_9C01u64;
        let eid = 101u64;

        let mut hwi_checked = 0usize;
        let mut poh_checked = 0usize;
        let mut setup_checked = 0usize;

        for [kind, case_id, input, expected] in &rows {
            match kind.as_str() {
                "hwi_hardware_introspection" => {
                    let profile = match case_id.as_str() {
                        "android_go_2gb_blocked_ram" => hw_android_go_2gb_blocked,
                        "android_go_2gb_router_floor" => hw_android_go_2gb_router_floor,
                        "iphone_se_4gb_lfm3_gsq" => hw_iphone_se_4gb,
                        "iphone_13_6gb_lfm3_gsq" => hw_iphone_13_6gb,
                        "iphone_16_pro_8gb_lfm3_gsq" => hw_iphone_16_pro_8gb,
                        "galaxy_s25_s26_ultra_12gb_vision" => hw_galaxy_s25_s26_ultra_12gb,
                        "pixel_10_pro_android16_avf" => hw_pixel_10_pro_android16_avf,
                        "ipad_pro_13_16gb_m4_vision" => hw_ipad_pro_13_16gb,
                        "ipad_pro_13_paired_lan_microvm" => hw_ipad_pro_13_paired_lan,
                        "iphone_13_paired_lan_microvm" => hw_iphone_13_paired_lan,
                        "legacy_android_api34_no_avf" => hw_legacy_android_api34,
                        "android15_avf_disabled_no_pkvm" => hw_android15_no_pkvm,
                        "thermal_serious_3_downshift" => hw_thermal_serious_3,
                        "thermal_warm_2_caps_vision_to_lfm3" => hw_thermal_warm_2,
                        "low_battery_10pct_unplugged_downshift" => hw_low_battery_unplugged,
                        "low_battery_10pct_plugged_in_allowed" => hw_low_battery_plugged_in,
                        "desktop_workstation_local_dockerd" => hw_desktop_workstation,
                        other => panic!("unexpected hwi_hardware_introspection case_id '{other}'"),
                    };
                    let actual_input = format!(
                        "os={}|api={}|avail_mb={}|th={}|bat={}|plug={}|avf={}|lan_gb={}",
                        profile.os_kind.as_str(),
                        profile.os_api_level,
                        profile.avail_ram_mb,
                        profile.thermal_state,
                        profile.battery_pct,
                        profile.plugged_in,
                        profile.avf_pkvm,
                        profile.lan_paired_ram_gb
                    );
                    assert_eq!(
                        actual_input, *input,
                        "Lean HWI1 input mismatch on '{case_id}'"
                    );

                    let tier = select_runnable_model_tier(&profile);
                    let kv = select_optimal_kv_precision(&profile, tier);
                    let lfm3_kv =
                        select_optimal_kv_precision(&profile, RunnableModelTier::Tier2CoderLfm3Gsq);
                    let sub = select_execution_substrate(&profile);
                    let docker_avail = execution_substrate_available(
                        &profile,
                        ExecutionSubstrateTier::DesktopLocalDockerd,
                    );
                    let avf_avail = execution_substrate_available(
                        &profile,
                        ExecutionSubstrateTier::AndroidAvfPkvmPodman,
                    );
                    let actual_expected = format!(
                        "tier={}|kv={}|lfm3_kv={}|substrate={}|dockerd_avail={docker_avail}|avf_avail={avf_avail}",
                        tier.as_str(),
                        kv.as_str(),
                        lfm3_kv.as_str(),
                        sub.as_str()
                    );
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean HWI1 output mismatch on '{case_id}'"
                    );

                    // Enforce HWI1 proved invariants on every device profile.
                    assert!(execution_substrate_available(&profile, sub));
                    assert!(!lfm3_kv.is_uncompressed());
                    if profile.os_kind != HardwareOsKind::Desktop {
                        assert!(!kv.is_uncompressed());
                        assert!(!docker_avail);
                        assert_ne!(sub, ExecutionSubstrateTier::DesktopLocalDockerd);
                    }
                    if profile.os_kind == HardwareOsKind::Ios {
                        assert!(!avf_avail);
                        assert_ne!(sub, ExecutionSubstrateTier::AndroidAvfPkvmPodman);
                    }
                    hwi_checked += 1;
                }
                "poh_swpoh1_attestation" => {
                    if case_id == "recovery_24word_rebind_and_fresh_unlock" {
                        let rb = rebind_wallet_to_new_device(&valid_enclave_proof, 202, true);
                        let actual_input = format!(
                            "old_enclave={}|new_enclave={}|recovered_24w={}",
                            rb.old_enclave.enclave_id,
                            rb.new_enclave.enclave_id,
                            rb.recovered_via_24_words
                        );
                        assert_eq!(actual_input, *input);

                        let old_after =
                            verify_and_emit_swpoh1(&base_challenge, &rb.old_enclave, 1_770_000_045);
                        let new_locked =
                            verify_and_emit_swpoh1(&base_challenge, &rb.new_enclave, 1_770_000_045);
                        let new_unlocked = unlock_rebound_enclave_with_biometric(&rb.new_enclave);
                        let new_after_bio =
                            verify_and_emit_swpoh1(&base_challenge, &new_unlocked, 1_770_000_045);
                        let zero_egress_post_bio = matches!(
                            &new_after_bio,
                            SwPoh1Decision::Accepted(att)
                                if att.protocol_tag == "swpoh1"
                                    && att.biometric_bytes_in_payload == 0
                                    && att.raw_seed_bytes_in_payload == 0
                                    && att.ambient_cloud_egress_bytes == 0
                                    && att.pq_did == valid_enclave_proof.pq_did
                                    && att.enclave_id == 202
                        );
                        let actual_expected = format!(
                            "pq_did_preserved={}|old_revoked={}|old_rejected={}|new_pre_bio_rejected={}|new_post_bio_accepted={}|zero_egress_and_did_match={zero_egress_post_bio}",
                            rb.pq_did == valid_enclave_proof.pq_did,
                            !rb.old_enclave.enclave_binding_active,
                            !old_after.is_accepted(),
                            !new_locked.is_accepted(),
                            new_after_bio.is_accepted()
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean POH1 rebind mismatch on '{case_id}'"
                        );
                        assert!(zero_egress_post_bio);
                    } else {
                        let (challenge, proof, now_sec) = match case_id.as_str() {
                            "valid_swpoh1_human_presence_fresh" => {
                                (base_challenge, valid_enclave_proof, 1_770_000_045u64)
                            }
                            "valid_swpoh1_ttl_boundary_120s" => {
                                (base_challenge, valid_enclave_proof, 1_770_000_120u64)
                            }
                            "bot_attack_no_biometric_rejected" => (
                                base_challenge,
                                SwPoh1EnclaveProof {
                                    local_biometric_unlocked: false,
                                    ..valid_enclave_proof
                                },
                                1_770_000_045u64,
                            ),
                            "bot_attack_no_liveness_rejected" => (
                                base_challenge,
                                SwPoh1EnclaveProof {
                                    liveness_gesture_passed: false,
                                    ..valid_enclave_proof
                                },
                                1_770_000_045u64,
                            ),
                            "replay_attack_equal_counter_rejected" => (
                                SwPoh1Challenge {
                                    prev_counter: 42,
                                    new_counter: 42,
                                    ..base_challenge
                                },
                                valid_enclave_proof,
                                1_770_000_045u64,
                            ),
                            "replay_attack_rollback_counter_rejected" => (
                                SwPoh1Challenge {
                                    prev_counter: 42,
                                    new_counter: 41,
                                    ..base_challenge
                                },
                                valid_enclave_proof,
                                1_770_000_045u64,
                            ),
                            "expired_challenge_121s_rejected" => {
                                (base_challenge, valid_enclave_proof, 1_770_000_121u64)
                            }
                            "excessive_ttl_121s_rejected" => (
                                SwPoh1Challenge {
                                    ttl_sec: 121,
                                    ..base_challenge
                                },
                                valid_enclave_proof,
                                1_770_000_000u64,
                            ),
                            "clock_skew_before_issue_rejected" => {
                                (base_challenge, valid_enclave_proof, 1_769_999_999u64)
                            }
                            "revoked_lost_phone_enclave_rejected" => (
                                base_challenge,
                                SwPoh1EnclaveProof {
                                    enclave_binding_active: false,
                                    ..valid_enclave_proof
                                },
                                1_770_000_045u64,
                            ),
                            "software_emulated_enclave_rejected" => (
                                base_challenge,
                                SwPoh1EnclaveProof {
                                    enclave_hardware_backed: false,
                                    ..valid_enclave_proof
                                },
                                1_770_000_045u64,
                            ),
                            "invalid_pq_root_sig_rejected" => (
                                base_challenge,
                                SwPoh1EnclaveProof {
                                    pq_root_valid: false,
                                    ..valid_enclave_proof
                                },
                                1_770_000_045u64,
                            ),
                            other => panic!("unexpected poh_swpoh1_attestation case_id '{other}'"),
                        };
                        let actual_input = format!(
                            "pq={}|hw={}|act={}|bio={}|live={}|ctr={}->{}|skew={}|age={}|ttl={}",
                            proof.pq_root_valid,
                            proof.enclave_hardware_backed,
                            proof.enclave_binding_active,
                            proof.local_biometric_unlocked,
                            proof.liveness_gesture_passed,
                            challenge.prev_counter,
                            challenge.new_counter,
                            now_sec < challenge.issued_at_sec,
                            now_sec.saturating_sub(challenge.issued_at_sec),
                            challenge.ttl_sec
                        );
                        assert_eq!(
                            actual_input, *input,
                            "Lean POH1 input mismatch on '{case_id}'"
                        );
                        let dec = verify_and_emit_swpoh1(&challenge, &proof, now_sec);
                        let (bio_bytes, seed_bytes, egress) = match &dec {
                            SwPoh1Decision::Accepted(att) => {
                                assert_eq!(att.protocol_tag, "swpoh1");
                                (
                                    att.biometric_bytes_in_payload,
                                    att.raw_seed_bytes_in_payload,
                                    att.ambient_cloud_egress_bytes,
                                )
                            }
                            SwPoh1Decision::Rejected(_) => (0, 0, 0),
                        };
                        let actual_expected = format!(
                            "accepted={}|decision={}|bio_bytes={bio_bytes}|seed_bytes={seed_bytes}|egress={egress}",
                            dec.is_accepted(),
                            dec.wire_name()
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean POH1 output mismatch on '{case_id}'"
                        );
                        assert_eq!((bio_bytes, seed_bytes, egress), (0, 0, 0));
                    }
                    poh_checked += 1;
                }
                "setup_monotonic_fsm" => {
                    let (state, event) = match case_id.as_str() {
                        "step0_to_step1_probe_hardware" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 0),
                            SetupFsmEvent::ProbeHardware(hw_iphone_13_6gb),
                        ),
                        "step1_to_step2_plan_models_kv" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 1),
                            SetupFsmEvent::PlanModelsAndKv,
                        ),
                        "step2_to_step3_lock_privacy_bubble" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 2),
                            SetupFsmEvent::LockPrivacyBubble,
                        ),
                        "step3_to_step4_secure_pq_wallet" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 3),
                            SetupFsmEvent::SecurePqWallet { pq_did: did },
                        ),
                        "step4_bind_bot_without_biometric_blocked" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 4),
                            SetupFsmEvent::BindHumanEnclave {
                                enclave_id: eid,
                                biometric_passed: false,
                                liveness_passed: true,
                                hardware_backed: true,
                            },
                        ),
                        "step4_to_step5_bind_human_enclave" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 4),
                            SetupFsmEvent::BindHumanEnclave {
                                enclave_id: eid,
                                biometric_passed: true,
                                liveness_passed: true,
                                hardware_backed: true,
                            },
                        ),
                        "step5_to_step6_finalize_ready" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 5),
                            SetupFsmEvent::FinalizeSovereignReady,
                        ),
                        "skip_step_step0_to_step4_rejected" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 0),
                            SetupFsmEvent::SecurePqWallet { pq_did: did },
                        ),
                        "runtime_shift_thermal3_step4_preserves_pq" => (
                            setup_at_stage(hw_galaxy_s25_s26_ultra_12gb, did, eid, 4),
                            SetupFsmEvent::RuntimeHardwareShift(hw_thermal_serious_3),
                        ),
                        "runtime_shift_thermal3_step6_preserves_identity" => (
                            setup_at_stage(hw_galaxy_s25_s26_ultra_12gb, did, eid, 6),
                            SetupFsmEvent::RuntimeHardwareShift(hw_thermal_serious_3),
                        ),
                        "runtime_shift_unplug_low_battery_step5" => (
                            setup_at_stage(hw_pixel_10_pro_android16_avf, did, eid, 5),
                            SetupFsmEvent::RuntimeHardwareShift(hw_low_battery_unplugged),
                        ),
                        "runtime_shift_pair_lan_node_step6_upgrades_substrate" => (
                            setup_at_stage(hw_iphone_13_6gb, did, eid, 6),
                            SetupFsmEvent::RuntimeHardwareShift(hw_iphone_13_paired_lan),
                        ),
                        other => panic!("unexpected setup_monotonic_fsm case_id '{other}'"),
                    };
                    let actual_input =
                        format!("from={}|ev={}", state.stage.as_str(), event.as_str());
                    assert_eq!(
                        actual_input, *input,
                        "Lean SETUP1 input mismatch on '{case_id}'"
                    );

                    let actual_expected = match step_setup_fsm(&state, &event) {
                        None => format!(
                            "accepted=false|to={}|signing={}|egress={}",
                            state.stage.as_str(),
                            state.can_perform_high_risk_pq_poh_signing(),
                            state.cloud_egress_bytes
                        ),
                        Some(next) => {
                            assert!(next.is_well_formed());
                            assert!(next.stage.rank() >= state.stage.rank());
                            assert_eq!(next.cloud_egress_bytes, state.cloud_egress_bytes);
                            if !event.is_runtime_shift() {
                                assert_eq!(next.stage.rank(), state.stage.rank() + 1);
                            } else {
                                assert_eq!(next.stage, state.stage);
                                assert_eq!(next.pq_did, state.pq_did);
                                assert_eq!(next.enclave_id, state.enclave_id);
                                assert_eq!(next.human_enclave_bound, state.human_enclave_bound);
                            }
                            let tier_str =
                                next.planned_tier.map_or("none", RunnableModelTier::as_str);
                            let kv_str = next.planned_kv.map_or("none", OptimalKvSelection::as_str);
                            let sub_str = next
                                .planned_substrate
                                .map_or("none", ExecutionSubstrateTier::as_str);
                            let pq_kept = state.pq_did.is_none() || next.pq_did == state.pq_did;
                            format!(
                                "accepted=true|to={}|tier={tier_str}|kv={kv_str}|substrate={sub_str}|pq_kept={pq_kept}|human_bound={}|signing={}|egress={}",
                                next.stage.as_str(),
                                next.human_enclave_bound,
                                next.can_perform_high_risk_pq_poh_signing(),
                                next.cloud_egress_bytes
                            )
                        }
                    };
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean SETUP1 output mismatch on '{case_id}'"
                    );
                    setup_checked += 1;
                }
                other => panic!(
                    "unexpected row kind '{other}' in formal/hardware_setup_human_pq_table.json"
                ),
            }
        }

        // SETUP1 signing gate & deadlock-freedom sweep across all stages 0..=6.
        for stage_idx in 0u8..=6 {
            let st = setup_at_stage(hw_iphone_13_6gb, did, eid, stage_idx);
            assert!(st.is_well_formed());
            assert_eq!(st.cloud_egress_bytes, 0);
            if stage_idx <= 4 {
                assert!(!st.can_perform_high_risk_pq_poh_signing());
            } else {
                assert!(st.can_perform_high_risk_pq_poh_signing());
            }
            if stage_idx <= 5 {
                let remaining = match stage_idx {
                    0 => vec![
                        SetupFsmEvent::ProbeHardware(hw_iphone_13_6gb),
                        SetupFsmEvent::PlanModelsAndKv,
                        SetupFsmEvent::LockPrivacyBubble,
                        SetupFsmEvent::SecurePqWallet { pq_did: did },
                        SetupFsmEvent::BindHumanEnclave {
                            enclave_id: eid,
                            biometric_passed: true,
                            liveness_passed: true,
                            hardware_backed: true,
                        },
                        SetupFsmEvent::FinalizeSovereignReady,
                    ],
                    1 => vec![
                        SetupFsmEvent::PlanModelsAndKv,
                        SetupFsmEvent::LockPrivacyBubble,
                        SetupFsmEvent::SecurePqWallet { pq_did: did },
                        SetupFsmEvent::BindHumanEnclave {
                            enclave_id: eid,
                            biometric_passed: true,
                            liveness_passed: true,
                            hardware_backed: true,
                        },
                        SetupFsmEvent::FinalizeSovereignReady,
                    ],
                    2 => vec![
                        SetupFsmEvent::LockPrivacyBubble,
                        SetupFsmEvent::SecurePqWallet { pq_did: did },
                        SetupFsmEvent::BindHumanEnclave {
                            enclave_id: eid,
                            biometric_passed: true,
                            liveness_passed: true,
                            hardware_backed: true,
                        },
                        SetupFsmEvent::FinalizeSovereignReady,
                    ],
                    3 => vec![
                        SetupFsmEvent::SecurePqWallet { pq_did: did },
                        SetupFsmEvent::BindHumanEnclave {
                            enclave_id: eid,
                            biometric_passed: true,
                            liveness_passed: true,
                            hardware_backed: true,
                        },
                        SetupFsmEvent::FinalizeSovereignReady,
                    ],
                    4 => vec![
                        SetupFsmEvent::BindHumanEnclave {
                            enclave_id: eid,
                            biometric_passed: true,
                            liveness_passed: true,
                            hardware_backed: true,
                        },
                        SetupFsmEvent::FinalizeSovereignReady,
                    ],
                    _ => vec![SetupFsmEvent::FinalizeSovereignReady],
                };
                let finished =
                    run_setup_fsm_trace(&st, &remaining).expect("setup_never_deadlocks violated");
                assert_eq!(finished.stage, SetupStage::Step6SovereignReady);
                assert_eq!(finished.cloud_egress_bytes, 0);
                assert!(finished.can_perform_high_risk_pq_poh_signing());
            }
        }

        assert_eq!(hwi_checked, 17);
        assert_eq!(poh_checked, 13);
        assert_eq!(setup_checked, 12);
        assert_eq!(hwi_checked + poh_checked + setup_checked, 42);
    }

    /// Test 8: Exhaustively locks all 40 rows of `formal/heartbeat_pipeline_soundness_table.json`
    /// (`15` HB1 Sovereign Heartbeat + `14` ETL1 6-stage local pipeline & golden gate + `11`
    /// SPATIAL1 full-pixel canvas & dual-pane bounds rows) plus full theorem parity sweeps
    /// (`HB1`, `ETL1`, `SPATIAL1`).
    #[test]
    fn conformance_heartbeat_pipeline_soundness_table_40_rows() {
        let raw = include_str!("../../../formal/heartbeat_pipeline_soundness_table.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(raw)
            .expect("formal/heartbeat_pipeline_soundness_table.json must parse as 4-col rows");
        assert_eq!(
            rows.len(),
            LEAN_HEARTBEAT_PIPELINE_SOUNDNESS_CONFORMANCE_ROWS,
            "heartbeat_pipeline_soundness_table.json must contain exactly 40 Lean-proved rows"
        );

        let rec_valid_simple = PipelineRecord {
            source_hash: 0xA101,
            line_items_sum_cents: 1850,
            tax_cents: 150,
            discount_cents: 0,
            declared_total_cents: 2000,
            span_grounded: true,
            schema_valid: true,
            already_seen_hash: false,
        };
        let rec_mismatch_one_cent = PipelineRecord {
            source_hash: 0xA103,
            line_items_sum_cents: 1850,
            tax_cents: 150,
            discount_cents: 0,
            declared_total_cents: 2001,
            span_grounded: true,
            schema_valid: true,
            already_seen_hash: false,
        };
        let rec_invalid_schema = PipelineRecord {
            source_hash: 0xA106,
            line_items_sum_cents: 1000,
            tax_cents: 80,
            discount_cents: 0,
            declared_total_cents: 1080,
            span_grounded: true,
            schema_valid: false,
            already_seen_hash: false,
        };

        let mut hb_checked = 0usize;
        let mut etl_checked = 0usize;
        let mut spatial_checked = 0usize;

        for [kind, case_id, input, expected] in &rows {
            let kv = parse_pipe_kv(input);
            match kind.as_str() {
                "hb1_sovereign_heartbeat" => {
                    let ctx = HeartbeatContext {
                        in_active_hours: kv["active"].parse().expect("bool active"),
                        thermal_state: kv["th"].parse().expect("u8 th"),
                        battery_pct: kv["bat"].parse().expect("u8 bat"),
                        plugged_in: kv["plug"].parse().expect("bool plug"),
                        prefilter_delta_detected: kv["delta"].parse().expect("bool delta"),
                        taint_present: kv["taint"].parse().expect("bool taint"),
                        requested_level: AutonomyLevel::parse(&kv["lvl"])
                            .unwrap_or_else(|| panic!("unknown AutonomyLevel '{}'", kv["lvl"])),
                        live_human_biometric_approved: kv["bio"].parse().expect("bool bio"),
                        llm_token_cap: kv["cap"].parse().expect("u32 cap"),
                    };
                    let actual_input = format!(
                        "active={}|th={}|bat={}|plug={}|delta={}|taint={}|lvl={}|bio={}|cap={}",
                        ctx.in_active_hours,
                        ctx.thermal_state,
                        ctx.battery_pct,
                        ctx.plugged_in,
                        ctx.prefilter_delta_detected,
                        ctx.taint_present,
                        ctx.requested_level.as_str(),
                        ctx.live_human_biometric_approved,
                        ctx.llm_token_cap
                    );
                    assert_eq!(actual_input, *input, "Lean HB1 input mismatch on '{case_id}'");

                    let r = evaluate_heartbeat(&ctx);
                    let actual_expected = format!(
                        "outcome={}|llm_tokens={}|egress={}|mutated={}|l3_exec={}",
                        r.outcome.as_str(),
                        r.llm_tokens_used,
                        r.ambient_egress_bytes,
                        r.mutated_local_state,
                        r.executed_l3
                    );
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean HB1 output mismatch on '{case_id}'"
                    );
                    assert_eq!(r.ambient_egress_bytes, 0);
                    assert!(r.llm_tokens_used <= ctx.llm_token_cap);
                    assert!(r.llm_tokens_used <= MAX_HEARTBEAT_LLM_TOKENS);
                    hb_checked += 1;
                }
                "etl1_verified_data_pipeline" => {
                    if case_id == "ledger_commit_then_replay_idempotent" {
                        assert_eq!(input, "hash=0xA101|replays=1");
                        let (d1, l1) =
                            ingest_pipeline_record(&PipelineLedger::default(), &rec_valid_simple);
                        let (d2, l2) = ingest_pipeline_record(&l1, &rec_valid_simple);
                        assert_eq!(l2, l1);
                        let actual_expected = format!(
                            "first={}|second={}|committed={}|replay_added={}|egress={}",
                            d1.as_str(),
                            d2.as_str(),
                            l2.committed_count,
                            d2.records_added(),
                            l2.ambient_egress_bytes
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean ETL1 replay mismatch on '{case_id}'"
                        );
                    } else if case_id == "ledger_mixed_batch_conservation_audit" {
                        assert_eq!(input, "batch_len=4|valid=1|dup=1|mismatch=1|bad_schema=1");
                        let batch = [
                            rec_valid_simple,
                            rec_valid_simple,
                            rec_mismatch_one_cent,
                            rec_invalid_schema,
                        ];
                        let ledger = ingest_pipeline_batch(&PipelineLedger::default(), &batch);
                        let actual_expected = format!(
                            "committed={}|review={}|rejected={}|egress={}",
                            ledger.committed_count,
                            ledger.review_queue_count,
                            ledger.rejected_count,
                            ledger.ambient_egress_bytes
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean ETL1 batch mismatch on '{case_id}'"
                        );
                    } else if kv.contains_key("acc_bps") {
                        let cand = GoldenRuleCandidate {
                            golden_accuracy_bps: kv["acc_bps"].parse().expect("u32 acc_bps"),
                            min_required_bps: kv["min_bps"].parse().expect("u32 min_bps"),
                            conservation_fails: kv["cons_fails"].parse().expect("u32 cons_fails"),
                        };
                        let actual_input = format!(
                            "acc_bps={}|min_bps={}|cons_fails={}",
                            cand.golden_accuracy_bps,
                            cand.min_required_bps,
                            cand.conservation_fails
                        );
                        assert_eq!(
                            actual_input, *input,
                            "Lean ETL1 golden input mismatch on '{case_id}'"
                        );
                        let actual_expected =
                            format!("promoted={}", can_promote_pipeline_rule(&cand));
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean ETL1 golden output mismatch on '{case_id}'"
                        );
                    } else {
                        let rec = PipelineRecord {
                            source_hash: 0xA100,
                            line_items_sum_cents: kv["items"].parse().expect("u64 items"),
                            tax_cents: kv["tax"].parse().expect("u64 tax"),
                            discount_cents: kv["disc"].parse().expect("u64 disc"),
                            declared_total_cents: kv["total"].parse().expect("u64 total"),
                            span_grounded: kv["ground"].parse().expect("bool ground"),
                            schema_valid: kv["schema"].parse().expect("bool schema"),
                            already_seen_hash: kv["seen"].parse().expect("bool seen"),
                        };
                        let actual_input = format!(
                            "items={}|tax={}|disc={}|total={}|cons={}|ground={}|schema={}|seen={}",
                            rec.line_items_sum_cents,
                            rec.tax_cents,
                            rec.discount_cents,
                            rec.declared_total_cents,
                            pipeline_conservation_holds(&rec),
                            rec.span_grounded,
                            rec.schema_valid,
                            rec.already_seen_hash
                        );
                        assert_eq!(
                            actual_input, *input,
                            "Lean ETL1 single-record input mismatch on '{case_id}'"
                        );
                        let dec = evaluate_pipeline_record(&rec);
                        let actual_expected = format!(
                            "decision={}|records_added={}|egress=0",
                            dec.as_str(),
                            dec.records_added()
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean ETL1 single-record output mismatch on '{case_id}'"
                        );
                    }
                    etl_checked += 1;
                }
                "spatial1_full_pixel_canvas" => {
                    if case_id == "dual_pane_narrow_699px_disallowed" {
                        let vw: u32 = kv["vw"].parse().expect("u32 vw");
                        let threshold: u32 = kv["threshold"].parse().expect("u32 threshold");
                        assert_eq!(threshold, DUAL_PANE_THRESHOLD_WIDTH);
                        let actual_expected = format!(
                            "can_split={}|fallback_mode={}|cols={}",
                            can_split_dual_pane(vw),
                            SpatialMode::CompactStack.as_str(),
                            resolve_pane_columns(SpatialMode::CompactStack, vw, 4)
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean SPATIAL1 narrow-viewport mismatch on '{case_id}'"
                        );
                    } else if kv.contains_key("div") {
                        let vw: u32 = kv["vw"].parse().expect("u32 vw");
                        let vh: u32 = kv["vh"].parse().expect("u32 vh");
                        let div_w: u32 = kv["div"].parse().expect("u32 div");
                        let ratio: u32 = kv["ratio"].parse().expect("u32 ratio");
                        let collapsed: bool = kv["collapsed"].parse().expect("bool collapsed");
                        let (left_req_s, right_req_s) =
                            kv["req"].split_once('/').expect("req left/right");
                        let left_req: u32 = left_req_s.parse().expect("u32 left_req");
                        let right_req: u32 = right_req_s.parse().expect("u32 right_req");
                        let raw_chrome = if vw >= 1440 { 60_000 } else { 40_000 };

                        let actual_input = format!(
                            "vw={vw}|vh={vh}|div={div_w}|ratio={ratio}|collapsed={collapsed}|req={left_req}/{right_req}"
                        );
                        assert_eq!(
                            actual_input, *input,
                            "Lean SPATIAL1 dual-pane input mismatch on '{case_id}'"
                        );

                        let sp = split_dual_pane(&DualPaneSplitRequest {
                            viewport_width: vw,
                            viewport_height: vh,
                            divider_width: div_w,
                            left_ratio_pct: ratio,
                            chrome_collapsed: collapsed,
                            raw_chrome_area: raw_chrome,
                            left_req_cols: left_req,
                            right_req_cols: right_req,
                        });
                        let left_cell_w = sp.left_budget.container_width / sp.left_budget.columns;
                        let right_cell_w =
                            sp.right_budget.container_width / sp.right_budget.columns;
                        let local_bounded = sp.left_budget.columns
                            <= max_columns_for_container_width(sp.left_budget.container_width)
                            && sp.right_budget.columns
                                <= max_columns_for_container_width(sp.right_budget.container_width);
                        let readable = left_cell_w >= MIN_READABLE_PANE_CELL_WIDTH
                            && right_cell_w >= MIN_READABLE_PANE_CELL_WIDTH;

                        let actual_expected = format!(
                            "left_w={}|left_cols={}|right_w={}|right_cols={}|local_bounded={local_bounded}|readable_ge180={readable}",
                            sp.left_budget.container_width,
                            sp.left_budget.columns,
                            sp.right_budget.container_width,
                            sp.right_budget.columns
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean SPATIAL1 dual-pane output mismatch on '{case_id}'"
                        );
                        assert_eq!(
                            sp.left_budget.container_width
                                + sp.right_budget.container_width
                                + div_w,
                            vw
                        );
                        if collapsed {
                            assert!(sp.left_budget.preserves_92pct_pixels());
                            assert!(sp.right_budget.preserves_92pct_pixels());
                        }
                    } else {
                        let vw: u32 = kv["vw"].parse().expect("u32 vw");
                        let vh: u32 = kv["vh"].parse().expect("u32 vh");
                        let mode = SpatialMode::parse(&kv["mode"])
                            .unwrap_or_else(|| panic!("unknown SpatialMode '{}'", kv["mode"]));
                        let collapsed: bool = kv["collapsed"].parse().expect("bool collapsed");
                        let raw_chrome: u64 = kv["raw_chrome"].parse().expect("u64 raw_chrome");
                        let req_cols: u32 = kv["req_cols"].parse().expect("u32 req_cols");

                        let actual_input = format!(
                            "vw={vw}|vh={vh}|mode={}|collapsed={collapsed}|raw_chrome={raw_chrome}|req_cols={req_cols}",
                            mode.as_str()
                        );
                        assert_eq!(
                            actual_input, *input,
                            "Lean SPATIAL1 surface input mismatch on '{case_id}'"
                        );

                        let b = build_viewport_budget(
                            vw, vh, raw_chrome, mode, collapsed, vw, req_cols,
                        );
                        let actual_expected = format!(
                            "total={}|chrome={}|content={}|ge92pct={}|ge98pct={}|cols={}",
                            b.total_area,
                            b.chrome_area,
                            b.content_area,
                            b.preserves_92pct_pixels(),
                            b.preserves_98pct_pixels(),
                            b.columns
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean SPATIAL1 surface output mismatch on '{case_id}'"
                        );
                    }
                    spatial_checked += 1;
                }
                other => panic!(
                    "unexpected row kind '{other}' in formal/heartbeat_pipeline_soundness_table.json"
                ),
            }
        }

        // Exhaustive HB1 theorem parity sweep over all critical boolean/boundary combinations.
        for in_active_hours in [false, true] {
            for thermal_state in 0u8..=4 {
                for battery_pct in [0u8, 14, 15, 50, 100] {
                    for plugged_in in [false, true] {
                        for prefilter_delta_detected in [false, true] {
                            for taint_present in [false, true] {
                                for requested_level in AutonomyLevel::ALL {
                                    for live_human_biometric_approved in [false, true] {
                                        for llm_token_cap in [0u32, 128, 256, 512] {
                                            let ctx = HeartbeatContext {
                                                in_active_hours,
                                                thermal_state,
                                                battery_pct,
                                                plugged_in,
                                                prefilter_delta_detected,
                                                taint_present,
                                                requested_level,
                                                live_human_biometric_approved,
                                                llm_token_cap,
                                            };
                                            let r = evaluate_heartbeat(&ctx);
                                            assert_eq!(r.ambient_egress_bytes, 0);
                                            assert!(r.llm_tokens_used <= llm_token_cap);
                                            assert!(r.llm_tokens_used <= MAX_HEARTBEAT_LLM_TOKENS);
                                            if !prefilter_delta_detected {
                                                assert_eq!(
                                                    r.outcome,
                                                    HeartbeatOutcome::SilentHeartbeatOk
                                                );
                                                assert_eq!(r.llm_tokens_used, 0);
                                                assert!(!r.mutated_local_state && !r.executed_l3);
                                            }
                                            if matches!(
                                                requested_level,
                                                AutonomyLevel::L3IrreversibleOrValue
                                            ) && !live_human_biometric_approved
                                            {
                                                assert!(!r.executed_l3);
                                                assert!(!r.mutated_local_state);
                                                assert_eq!(r.llm_tokens_used, 0);
                                            }
                                            if taint_present
                                                && matches!(
                                                    requested_level,
                                                    AutonomyLevel::L1SafeTransform
                                                        | AutonomyLevel::L3IrreversibleOrValue
                                                )
                                            {
                                                assert!(!r.mutated_local_state);
                                                assert!(!r.executed_l3);
                                                assert_eq!(r.llm_tokens_used, 0);
                                            }
                                            if r.executed_l3 {
                                                assert!(
                                                    prefilter_delta_detected
                                                        && !is_thermal_or_battery_constrained(&ctx)
                                                        && in_active_hours
                                                        && matches!(
                                                            requested_level,
                                                            AutonomyLevel::L3IrreversibleOrValue
                                                        )
                                                        && live_human_biometric_approved
                                                        && !taint_present
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Exhaustive SPATIAL1 dual-pane readability floor & RUST-LAYOUT-001 witness sweep.
        for vw in [700u32, 768, 840, 1024, 1280, 1440] {
            for div in [0u32, 8, 16, 32] {
                for ratio in [0u32, 20, 30, 35, 40, 50, 65, 70, 95] {
                    let sp = split_dual_pane(&DualPaneSplitRequest {
                        viewport_width: vw,
                        viewport_height: 800,
                        divider_width: div,
                        left_ratio_pct: ratio,
                        chrome_collapsed: true,
                        raw_chrome_area: 250_000,
                        left_req_cols: 4,
                        right_req_cols: 4,
                    });
                    assert_eq!(
                        sp.left_budget.container_width + sp.right_budget.container_width + div,
                        vw
                    );
                    assert!(
                        sp.left_budget.container_width / sp.left_budget.columns
                            >= MIN_READABLE_PANE_CELL_WIDTH
                    );
                    assert!(
                        sp.right_budget.container_width / sp.right_budget.columns
                            >= MIN_READABLE_PANE_CELL_WIDTH
                    );
                    assert!(sp.left_budget.preserves_92pct_pixels());
                    assert!(sp.right_budget.preserves_92pct_pixels());
                }
            }
        }

        assert_eq!(hb_checked, 15);
        assert_eq!(etl_checked, 14);
        assert_eq!(spatial_checked, 11);
        assert_eq!(hb_checked + etl_checked + spatial_checked, 40);
    }

    /// Test 9: Exhaustively locks all 38 rows of `formal/component_composition_lattice_table.json`
    /// (`11` COMP1 monotonic taint lattice & autonomy + `8` COMP2 zero-egress/biometric/seed
    /// closure + `9` COMP3 port-type safety & Percolator minor-unit conservation + `6` COMP4
    /// composed spatial canvas & BE5 non-trapping + `4` flagship cross-domain synergy witnesses)
    /// plus exhaustive lattice, closure, conservation, and BE5-undo DAG theorem checks.
    #[test]
    fn conformance_component_composition_lattice_table_38_rows() {
        let raw = include_str!("../../../formal/component_composition_lattice_table.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(raw)
            .expect("formal/component_composition_lattice_table.json must parse as 4-col rows");
        assert_eq!(
            rows.len(),
            LEAN_COMPONENT_COMPOSITION_LATTICE_CONFORMANCE_ROWS,
            "component_composition_lattice_table.json must contain exactly 38 Lean-proved rows"
        );

        let atom_peer_qr_ingest = ComponentAtom {
            in_port: CompositionPortType::EvidenceBlob,
            out_port: CompositionPortType::SignedSwPoh1,
            introduces_taint: true,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_swpoh1_verify = ComponentAtom {
            in_port: CompositionPortType::SignedSwPoh1,
            out_port: CompositionPortType::MarkdownFact,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_family_alert_card = ComponentAtom {
            in_port: CompositionPortType::MarkdownFact,
            out_port: CompositionPortType::TriggerEvent,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let chain_anti_deepfake_family = [
            atom_peer_qr_ingest,
            atom_swpoh1_verify,
            atom_family_alert_card,
        ];

        let atom_med_ocr_ingest = ComponentAtom {
            in_port: CompositionPortType::EvidenceBlob,
            out_port: CompositionPortType::BiomarkerSample,
            introduces_taint: true,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_lab_cpt_cross_check = ComponentAtom {
            in_port: CompositionPortType::BiomarkerSample,
            out_port: CompositionPortType::MoneyMinorUnit,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_eob_conservation_audit = ComponentAtom {
            in_port: CompositionPortType::MoneyMinorUnit,
            out_port: CompositionPortType::MarkdownFact,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let chain_medical_guardian = [
            atom_med_ocr_ingest,
            atom_lab_cpt_cross_check,
            atom_eob_conservation_audit,
        ];
        let value_steps_medical_eob = [
            ValueFlowStep {
                atom: atom_med_ocr_ingest,
                in_cents: 125_000,
                out_cents: 48_000,
                fee_cents: 77_000,
            },
            ValueFlowStep {
                atom: atom_lab_cpt_cross_check,
                in_cents: 48_000,
                out_cents: 38_000,
                fee_cents: 10_000,
            },
            ValueFlowStep {
                atom: atom_eob_conservation_audit,
                in_cents: 38_000,
                out_cents: 38_000,
                fee_cents: 0,
            },
        ];

        let atom_grocery_receipt_ocr = ComponentAtom {
            in_port: CompositionPortType::EvidenceBlob,
            out_port: CompositionPortType::InventoryItem,
            introduces_taint: true,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_pantry_recipe_planner = ComponentAtom {
            in_port: CompositionPortType::InventoryItem,
            out_port: CompositionPortType::MoneyMinorUnit,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_budget_tax_binder = ComponentAtom {
            in_port: CompositionPortType::MoneyMinorUnit,
            out_port: CompositionPortType::MarkdownFact,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let chain_pantry_recipe_budget = [
            atom_grocery_receipt_ocr,
            atom_pantry_recipe_planner,
            atom_budget_tax_binder,
        ];
        let value_steps_grocery_budget_tax = [
            ValueFlowStep {
                atom: atom_grocery_receipt_ocr,
                in_cents: 4850,
                out_cents: 4500,
                fee_cents: 350,
            },
            ValueFlowStep {
                atom: atom_pantry_recipe_planner,
                in_cents: 4500,
                out_cents: 4200,
                fee_cents: 300,
            },
            ValueFlowStep {
                atom: atom_budget_tax_binder,
                in_cents: 4200,
                out_cents: 4200,
                fee_cents: 0,
            },
        ];

        let atom_obd2_ble_ingest = ComponentAtom {
            in_port: CompositionPortType::TriggerEvent,
            out_port: CompositionPortType::EvidenceBlob,
            introduces_taint: true,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_dtc_diag_match = ComponentAtom {
            in_port: CompositionPortType::EvidenceBlob,
            out_port: CompositionPortType::MarkdownFact,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let atom_warranty_claim_vault = ComponentAtom {
            in_port: CompositionPortType::MarkdownFact,
            out_port: CompositionPortType::MoneyMinorUnit,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let chain_obd2_warranty_vault = [
            atom_obd2_ble_ingest,
            atom_dtc_diag_match,
            atom_warranty_claim_vault,
        ];
        let value_steps_obd2_warranty = [
            ValueFlowStep {
                atom: atom_obd2_ble_ingest,
                in_cents: 85_000,
                out_cents: 85_000,
                fee_cents: 0,
            },
            ValueFlowStep {
                atom: atom_dtc_diag_match,
                in_cents: 85_000,
                out_cents: 75_000,
                fee_cents: 10_000,
            },
            ValueFlowStep {
                atom: atom_warranty_claim_vault,
                in_cents: 75_000,
                out_cents: 75_000,
                fee_cents: 0,
            },
        ];

        let clean_vault_to_money = ComponentAtom {
            in_port: CompositionPortType::MarkdownFact,
            out_port: CompositionPortType::MoneyMinorUnit,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let clean_money_to_fact = ComponentAtom {
            in_port: CompositionPortType::MoneyMinorUnit,
            out_port: CompositionPortType::MarkdownFact,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let clean_fact_to_trigger = ComponentAtom {
            in_port: CompositionPortType::MarkdownFact,
            out_port: CompositionPortType::TriggerEvent,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let clean_trigger_to_evidence = ComponentAtom {
            in_port: CompositionPortType::TriggerEvent,
            out_port: CompositionPortType::EvidenceBlob,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let clean_evidence_to_money = ComponentAtom {
            in_port: CompositionPortType::EvidenceBlob,
            out_port: CompositionPortType::MoneyMinorUnit,
            introduces_taint: false,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };
        let clipboard_taint_atom = ComponentAtom {
            in_port: CompositionPortType::EvidenceBlob,
            out_port: CompositionPortType::MarkdownFact,
            introduces_taint: true,
            egress_bytes: 0,
            biometric_bytes: 0,
            seed_bytes: 0,
            conserves_value: true,
            requires_human_gate_for_l3: true,
            preserves_undo: true,
        };

        let mut comp1_checked = 0usize;
        let mut comp2_checked = 0usize;
        let mut comp3_checked = 0usize;
        let mut comp4_checked = 0usize;
        let mut synergy_checked = 0usize;

        for [kind, case_id, input, expected] in &rows {
            let kv = parse_pipe_kv(input);
            match kind.as_str() {
                "comp1_taint_lattice_autonomy" => {
                    if case_id.starts_with("lattice_join_") {
                        let x = CompositionTaintLevel::parse(&kv["in1"]).expect("valid in1");
                        let y = CompositionTaintLevel::parse(&kv["in2"]).expect("valid in2");
                        let actual_input = format!("in1={}|in2={}", x.as_str(), y.as_str());
                        assert_eq!(actual_input, *input);
                        let j = join_taint(x, y);
                        let comm = join_taint(x, y) == join_taint(y, x);
                        let idem = join_taint(j, j) == j;
                        let lub = taint_le(x, j) && taint_le(y, j);
                        let actual_expected = format!(
                            "join={}|comm={comm}|idem={idem}|lub={lub}",
                            j.as_str()
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean COMP1 lattice mismatch on '{case_id}'"
                        );
                    } else {
                        let (src, chain, lvl, confirmed): (
                            CompositionDataSource,
                            Vec<ComponentAtom>,
                            AutonomyLevel,
                            bool,
                        ) = match case_id.as_str() {
                            "source_camera_ocr_blocks_autonomous_l1" => (
                                CompositionDataSource::CameraOcr,
                                chain_pantry_recipe_budget.to_vec(),
                                AutonomyLevel::L1SafeTransform,
                                false,
                            ),
                            "source_clipboard_blocks_tainted_l3_even_confirmed" => (
                                CompositionDataSource::Clipboard,
                                vec![
                                    clipboard_taint_atom,
                                    clean_vault_to_money,
                                    clean_money_to_fact,
                                ],
                                AutonomyLevel::L3IrreversibleOrValue,
                                true,
                            ),
                            "source_ble_permits_l2_review_card_zero_mutation" => (
                                CompositionDataSource::Ble,
                                chain_obd2_warranty_vault.to_vec(),
                                AutonomyLevel::L2ProposeCard,
                                false,
                            ),
                            "source_peer_qr_blocks_autonomous_l3" => (
                                CompositionDataSource::PeerQr,
                                chain_anti_deepfake_family.to_vec(),
                                AutonomyLevel::L3IrreversibleOrValue,
                                false,
                            ),
                            "clean_local_vault_permits_autonomous_l1" => (
                                CompositionDataSource::LocalSignedVault,
                                vec![
                                    clean_vault_to_money,
                                    clean_money_to_fact,
                                    clean_fact_to_trigger,
                                ],
                                AutonomyLevel::L1SafeTransform,
                                false,
                            ),
                            "clean_local_vault_blocks_headless_l3" => (
                                CompositionDataSource::LocalSignedVault,
                                vec![clean_vault_to_money, clean_money_to_fact],
                                AutonomyLevel::L3IrreversibleOrValue,
                                false,
                            ),
                            "clean_local_vault_permits_human_confirmed_l3" => (
                                CompositionDataSource::LocalSignedVault,
                                vec![clean_vault_to_money, clean_money_to_fact],
                                AutonomyLevel::L3IrreversibleOrValue,
                                true,
                            ),
                            other => panic!("unexpected COMP1 autonomy case_id '{other}'"),
                        };
                        let actual_input = format!(
                            "src={}|chain_len={}|lvl={}|confirm={confirmed}",
                            src.as_str(),
                            chain.len(),
                            lvl.as_str()
                        );
                        assert_eq!(actual_input, *input);

                        let incoming = source_taint(src);
                        let out_taint = propagate_chain_taint(incoming, &chain);
                        let composed = compose_chain(&chain).expect("non-empty chain");
                        assert_eq!(propagate_taint(incoming, &composed), out_taint);
                        let dec = evaluate_composition_autonomy(&composed, incoming, lvl, confirmed);
                        let actual_expected = format!(
                            "out_taint={}|decision={}|l1_exec={}|l3_exec={}",
                            out_taint.as_str(),
                            dec.as_str(),
                            dec.allows_l1_execution(),
                            dec.allows_l3_execution()
                        );
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean COMP1 autonomy mismatch on '{case_id}'"
                        );
                    }
                    comp1_checked += 1;
                }
                "comp2_zero_egress_closure" => {
                    let chain: Vec<ComponentAtom> = match case_id.as_str() {
                        "pair_compose_zero_egress_closed" => {
                            vec![clean_vault_to_money, clean_money_to_fact]
                        }
                        "five_atom_chain_zero_egress_closed" => vec![
                            clean_vault_to_money,
                            clean_money_to_fact,
                            clean_fact_to_trigger,
                            clean_trigger_to_evidence,
                            clean_evidence_to_money,
                        ],
                        "egress_smuggling_1byte_left_rejected" => vec![
                            ComponentAtom {
                                egress_bytes: 1,
                                ..clean_vault_to_money
                            },
                            clean_money_to_fact,
                        ],
                        "egress_smuggling_42bytes_right_rejected" => vec![
                            clean_vault_to_money,
                            ComponentAtom {
                                egress_bytes: 42,
                                ..clean_money_to_fact
                            },
                        ],
                        "biometric_leak_16bytes_rejected" => vec![
                            clean_vault_to_money,
                            ComponentAtom {
                                biometric_bytes: 16,
                                ..clean_money_to_fact
                            },
                        ],
                        "seed_leak_32bytes_rejected" => vec![
                            ComponentAtom {
                                seed_bytes: 32,
                                ..clean_vault_to_money
                            },
                            clean_money_to_fact,
                        ],
                        "mid_chain_egress_smuggling_rejected" => vec![
                            clean_vault_to_money,
                            clean_money_to_fact,
                            ComponentAtom {
                                egress_bytes: 8,
                                ..clean_fact_to_trigger
                            },
                            clean_trigger_to_evidence,
                        ],
                        "singleton_seed_smuggler_rejected" => vec![ComponentAtom {
                            seed_bytes: 64,
                            ..clean_vault_to_money
                        }],
                        other => panic!("unexpected COMP2 case_id '{other}'"),
                    };
                    let actual_expected = match try_compose_chain(&chain) {
                        None => "accepted=false|reason=privacy_leak_rejected".to_string(),
                        Some(c) => {
                            assert!(ports_aligned(&chain));
                            assert_eq!((c.egress_bytes, c.biometric_bytes, c.seed_bytes), (0, 0, 0));
                            format!(
                                "accepted=true|egress={}|bio={}|seed={}",
                                c.egress_bytes, c.biometric_bytes, c.seed_bytes
                            )
                        }
                    };
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean COMP2 zero-egress closure mismatch on '{case_id}'"
                    );
                    comp2_checked += 1;
                }
                "comp3_port_safety_conservation" => {
                    if case_id.starts_with("typed_port_") {
                        let (a, b) = match case_id.as_str() {
                            "typed_port_match_evidence_to_money_ok" => {
                                (clean_trigger_to_evidence, clean_evidence_to_money)
                            }
                            "typed_port_mismatch_biomarker_vs_money_rejected" => {
                                (atom_med_ocr_ingest, atom_eob_conservation_audit)
                            }
                            "typed_port_mismatch_inventory_vs_swpoh1_rejected" => {
                                (atom_grocery_receipt_ocr, atom_swpoh1_verify)
                            }
                            "typed_port_mismatch_markdown_vs_trigger_rejected" => {
                                (clean_money_to_fact, clean_trigger_to_evidence)
                            }
                            other => panic!("unexpected COMP3 port case_id '{other}'"),
                        };
                        let actual_input = format!(
                            "a_out={}|b_in={}",
                            a.out_port.as_str(),
                            b.in_port.as_str()
                        );
                        assert_eq!(actual_input, *input);
                        let actual_expected = match try_compose_typed(&a, &b) {
                            None => "accepted=false|reason=port_mismatch_rejected".to_string(),
                            Some(c) => format!(
                                "accepted=true|in_port={}|out_port={}",
                                c.in_port.as_str(),
                                c.out_port.as_str()
                            ),
                        };
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean COMP3 port-type mismatch on '{case_id}'"
                        );
                    } else {
                        let steps: Vec<ValueFlowStep> = match case_id.as_str() {
                            "grocery_receipt_to_budget_to_tax_conserves" => {
                                value_steps_grocery_budget_tax.to_vec()
                            }
                            "medical_eob_to_conservation_audit_conserves" => {
                                value_steps_medical_eob.to_vec()
                            }
                            "medical_eob_1cent_discrepancy_rejected" => vec![
                                ValueFlowStep {
                                    atom: atom_med_ocr_ingest,
                                    in_cents: 125_000,
                                    out_cents: 48_000,
                                    fee_cents: 76_999,
                                },
                                ValueFlowStep {
                                    atom: atom_lab_cpt_cross_check,
                                    in_cents: 48_000,
                                    out_cents: 38_000,
                                    fee_cents: 10_000,
                                },
                            ],
                            "handoff_value_minting_between_stages_rejected" => vec![
                                ValueFlowStep {
                                    atom: atom_grocery_receipt_ocr,
                                    in_cents: 4850,
                                    out_cents: 4500,
                                    fee_cents: 350,
                                },
                                ValueFlowStep {
                                    atom: atom_pantry_recipe_planner,
                                    in_cents: 4600,
                                    out_cents: 4300,
                                    fee_cents: 300,
                                },
                            ],
                            "non_conserving_atom_flag_rejected" => vec![ValueFlowStep {
                                atom: ComponentAtom {
                                    conserves_value: false,
                                    ..clean_vault_to_money
                                },
                                in_cents: 1000,
                                out_cents: 900,
                                fee_cents: 100,
                            }],
                            other => panic!("unexpected COMP3 value case_id '{other}'"),
                        };
                        let actual_expected = match compose_value_chain(&steps) {
                            None => "accepted=false|conserved=false".to_string(),
                            Some(vf) => {
                                assert!(value_steps_linked(&steps));
                                assert!(vf.conserves());
                                format!(
                                    "accepted=true|total_in={}|total_out={}|total_fees={}|conserved={}",
                                    vf.total_in_cents,
                                    vf.total_out_cents,
                                    vf.total_fees_cents,
                                    vf.conserves()
                                )
                            }
                        };
                        assert_eq!(
                            actual_expected, *expected,
                            "Lean COMP3 value conservation mismatch on '{case_id}'"
                        );
                    }
                    comp3_checked += 1;
                }
                "comp4_spatial_ui_and_be5" => {
                    let (vw, vh, raw_chrome, collapsed, lenses): (
                        u32,
                        u32,
                        u64,
                        bool,
                        Vec<ComposedViewLens>,
                    ) = match case_id.as_str() {
                        "canvas_1_lens_iphone_393x852_collapsed_92pct" => {
                            (393, 852, 50_000, true, vec![ComposedViewLens::compliant(720)])
                        }
                        "canvas_4_lenses_ipad_1024x768_collapsed_92pct" => (
                            1024,
                            768,
                            90_000,
                            true,
                            vec![
                                ComposedViewLens::compliant(710),
                                ComposedViewLens::compliant(620),
                                ComposedViewLens::compliant(530),
                                ComposedViewLens::compliant(510),
                            ],
                        ),
                        "canvas_7_lenses_boundary_collapsed_92pct" => (
                            1440,
                            900,
                            120_000,
                            true,
                            vec![
                                ComposedViewLens::compliant(700),
                                ComposedViewLens::compliant(650),
                                ComposedViewLens::compliant(600),
                                ComposedViewLens::compliant(550),
                                ComposedViewLens::compliant(500),
                                ComposedViewLens::compliant(480),
                                ComposedViewLens::compliant(450),
                            ],
                        ),
                        "canvas_0_lenses_empty_rejected" => (393, 852, 50_000, true, vec![]),
                        "canvas_8_lenses_over_cap_rejected" => (
                            1440,
                            900,
                            120_000,
                            true,
                            vec![
                                ComposedViewLens::compliant(700),
                                ComposedViewLens::compliant(650),
                                ComposedViewLens::compliant(600),
                                ComposedViewLens::compliant(550),
                                ComposedViewLens::compliant(500),
                                ComposedViewLens::compliant(480),
                                ComposedViewLens::compliant(460),
                                ComposedViewLens::compliant(450),
                            ],
                        ),
                        "canvas_low_contrast_or_missing_undo_rejected" => (
                            393,
                            852,
                            50_000,
                            true,
                            vec![
                                ComposedViewLens::compliant(700),
                                ComposedViewLens {
                                    preserves_undo: false,
                                    ..ComposedViewLens::compliant(420)
                                },
                            ],
                        ),
                        other => panic!("unexpected COMP4 case_id '{other}'"),
                    };
                    let actual_input = format!(
                        "vw={vw}|vh={vh}|k={}|collapsed={collapsed}",
                        lenses.len()
                    );
                    assert_eq!(actual_input, *input);

                    let actual_expected = match try_compose_verified_canvas(
                        vw, vh, raw_chrome, collapsed, &lenses,
                    ) {
                        None => "accepted=false|reason=canvas_bounds_or_be5_rejected".to_string(),
                        Some(cv) => {
                            let ge92 = cv.preserves_92pct_pixels();
                            let be5_ok = try_canvas_escape(&cv, CanvasEscapeEvent::UndoRollback)
                                == Some(CanvasEscapeOutcome::RolledBackCleanly)
                                && try_canvas_escape(&cv, CanvasEscapeEvent::TapObjectAndSpeak)
                                    == Some(CanvasEscapeOutcome::EnteredTapObjectSpeak)
                                && try_canvas_escape(&cv, CanvasEscapeEvent::FreeformVoiceVibecode)
                                    == Some(CanvasEscapeOutcome::EnteredFreeformVibecode);
                            format!(
                                "accepted=true|k={}|ge92pct={ge92}|wcag={}|undo={}|be5_untrapped={be5_ok}|egress={}",
                                cv.lens_count,
                                cv.wcag_contrast_ok,
                                cv.undo_available,
                                cv.total_egress_bytes
                            )
                        }
                    };
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean COMP4 canvas/BE5 mismatch on '{case_id}'"
                    );
                    comp4_checked += 1;
                }
                "flagship_cross_domain_synergies" => {
                    let (src, chain, v_steps, vw, vh, raw_chrome, lenses): (
                        CompositionDataSource,
                        &[ComponentAtom],
                        Option<&[ValueFlowStep]>,
                        u32,
                        u32,
                        u64,
                        Vec<ComposedViewLens>,
                    ) = match case_id.as_str() {
                        "synergy_anti_deepfake_family_circle" => (
                            CompositionDataSource::PeerQr,
                            &chain_anti_deepfake_family,
                            None,
                            393,
                            852,
                            50_000,
                            vec![
                                ComposedViewLens::compliant(720),
                                ComposedViewLens::compliant(610),
                                ComposedViewLens::compliant(540),
                            ],
                        ),
                        "synergy_self_auditing_medical_bill_lab_guardian" => (
                            CompositionDataSource::CameraOcr,
                            &chain_medical_guardian,
                            Some(&value_steps_medical_eob),
                            1024,
                            768,
                            90_000,
                            vec![
                                ComposedViewLens::compliant(710),
                                ComposedViewLens::compliant(620),
                                ComposedViewLens::compliant(510),
                                ComposedViewLens::compliant(480),
                            ],
                        ),
                        "synergy_closed_loop_pantry_recipe_budget" => (
                            CompositionDataSource::CameraOcr,
                            &chain_pantry_recipe_budget,
                            Some(&value_steps_grocery_budget_tax),
                            393,
                            852,
                            45_000,
                            vec![
                                ComposedViewLens::compliant(680),
                                ComposedViewLens::compliant(530),
                                ComposedViewLens::compliant(490),
                            ],
                        ),
                        "synergy_obd2_car_doctor_warranty_vault" => (
                            CompositionDataSource::Ble,
                            &chain_obd2_warranty_vault,
                            Some(&value_steps_obd2_warranty),
                            393,
                            852,
                            45_000,
                            vec![
                                ComposedViewLens::compliant(700),
                                ComposedViewLens::compliant(560),
                                ComposedViewLens::compliant(500),
                            ],
                        ),
                        other => panic!("unexpected flagship synergy case_id '{other}'"),
                    };

                    let actual_input = format!(
                        "src={}|atoms={}|lenses={}|vw={vw}x{vh}",
                        src.as_str(),
                        chain.len(),
                        lenses.len()
                    );
                    assert_eq!(actual_input, *input);

                    let chain_summary = match try_compose_chain(chain) {
                        None => "chain=rejected".to_string(),
                        Some(c) => {
                            let incoming = source_taint(src);
                            let out_taint = propagate_taint(incoming, &c);
                            let d_l1 = evaluate_composition_autonomy(
                                &c,
                                incoming,
                                AutonomyLevel::L1SafeTransform,
                                false,
                            );
                            let d_l2 = evaluate_composition_autonomy(
                                &c,
                                incoming,
                                AutonomyLevel::L2ProposeCard,
                                false,
                            );
                            let d_l3 = evaluate_composition_autonomy(
                                &c,
                                incoming,
                                AutonomyLevel::L3IrreversibleOrValue,
                                true,
                            );
                            assert!(c.preserves_undo);
                            format!(
                                "chain=ok|egress={}|bio={}|seed={}|taint={}|l1={}|l2={}|l3={}",
                                c.egress_bytes,
                                c.biometric_bytes,
                                c.seed_bytes,
                                out_taint.as_str(),
                                d_l1.as_str(),
                                d_l2.as_str(),
                                d_l3.as_str()
                            )
                        }
                    };
                    let val_summary = match v_steps {
                        None => "|val=na".to_string(),
                        Some(steps) => match compose_value_chain(steps) {
                            None => "|val=rejected".to_string(),
                            Some(vf) => format!(
                                "|val={}={}+{}|cons={}",
                                vf.total_in_cents,
                                vf.total_out_cents,
                                vf.total_fees_cents,
                                vf.conserves()
                            ),
                        },
                    };
                    let ui_summary = match try_compose_verified_canvas(
                        vw, vh, raw_chrome, true, &lenses,
                    ) {
                        None => "|ui=rejected".to_string(),
                        Some(cv) => format!(
                            "|ui_ge92={}|undo={}",
                            cv.preserves_92pct_pixels(),
                            cv.undo_available
                        ),
                    };
                    let actual_expected = format!("{chain_summary}{val_summary}{ui_summary}");
                    assert_eq!(
                        actual_expected, *expected,
                        "Lean flagship synergy mismatch on '{case_id}'"
                    );
                    synergy_checked += 1;
                }
                other => panic!(
                    "unexpected row kind '{other}' in formal/component_composition_lattice_table.json"
                ),
            }
        }

        // Exhaustive COMP1 join-semilattice law verification over all 2^3 triples.
        for x in CompositionTaintLevel::ALL {
            assert!(taint_le(x, x));
            assert_eq!(join_taint(x, x), x);
            assert_eq!(join_taint(CompositionTaintLevel::Clean, x), x);
            assert_eq!(join_taint(x, CompositionTaintLevel::Clean), x);
            assert_eq!(
                join_taint(CompositionTaintLevel::Tainted, x),
                CompositionTaintLevel::Tainted
            );
            assert_eq!(
                join_taint(x, CompositionTaintLevel::Tainted),
                CompositionTaintLevel::Tainted
            );
            for y in CompositionTaintLevel::ALL {
                assert_eq!(join_taint(x, y), join_taint(y, x));
                if taint_le(x, y) && taint_le(y, x) {
                    assert_eq!(x, y);
                }
                for z in CompositionTaintLevel::ALL {
                    assert_eq!(
                        join_taint(join_taint(x, y), z),
                        join_taint(x, join_taint(y, z))
                    );
                    if taint_le(x, y) && taint_le(y, z) {
                        assert!(taint_le(x, z));
                    }
                    assert_eq!(
                        taint_le(join_taint(x, y), z),
                        taint_le(x, z) && taint_le(y, z)
                    );
                }
            }
        }

        // Verify associativity of `compose_atoms` and COMP4 BE5 undo closure across N-atom chains.
        let assoc_lhs = compose_atoms(
            &compose_atoms(&atom_med_ocr_ingest, &atom_lab_cpt_cross_check),
            &atom_eob_conservation_audit,
        );
        let assoc_rhs = compose_atoms(
            &atom_med_ocr_ingest,
            &compose_atoms(&atom_lab_cpt_cross_check, &atom_eob_conservation_audit),
        );
        assert_eq!(assoc_lhs, assoc_rhs);
        assert!(assoc_lhs.preserves_undo);

        // Dropping `preserves_undo` at any index in a composed chain breaks undo closure.
        let base_chain = [
            clean_vault_to_money,
            clean_money_to_fact,
            clean_fact_to_trigger,
            clean_trigger_to_evidence,
        ];
        assert!(
            compose_chain(&base_chain)
                .expect("non-empty")
                .preserves_undo
        );
        for drop_idx in 0..base_chain.len() {
            let mut mutated = base_chain;
            mutated[drop_idx].preserves_undo = false;
            assert!(!compose_chain(&mutated).expect("non-empty").preserves_undo);

            // Any privacy leak at any index in a composed chain fails closed in `try_compose_chain`.
            let mut leaked_egress = base_chain;
            leaked_egress[drop_idx].egress_bytes = 1;
            assert!(try_compose_chain(&leaked_egress).is_none());

            let mut leaked_bio = base_chain;
            leaked_bio[drop_idx].biometric_bytes = 1;
            assert!(try_compose_chain(&leaked_bio).is_none());

            let mut leaked_seed = base_chain;
            leaked_seed[drop_idx].seed_bytes = 1;
            assert!(try_compose_chain(&leaked_seed).is_none());
        }

        assert_eq!(comp1_checked, 11);
        assert_eq!(comp2_checked, 8);
        assert_eq!(comp3_checked, 9);
        assert_eq!(comp4_checked, 6);
        assert_eq!(synergy_checked, 4);
        assert_eq!(
            comp1_checked + comp2_checked + comp3_checked + comp4_checked + synergy_checked,
            38
        );
    }

    /// Test 10: Locks the exact aggregate row total (`965` rows = `857 + 30 + 40 + 38` =
    /// `28 + 415 + 252 + 75 + 30 + 45 + 42 + 40 + 38`) across ALL NINE mobile Core Lean 4
    /// formal conformance tables (`100%` of mobile Lean models locked in Rust).
    #[test]
    fn conformance_total_mobile_lean_rows_965_locked() {
        let t1: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/semantic_compression_table.json"
        ))
        .expect("semantic_compression_table.json");
        let t2: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/ui_layout_contrast_table.json"
        ))
        .expect("ui_layout_contrast_table.json");
        let t3: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/device_capability_honesty_table.json"
        ))
        .expect("device_capability_honesty_table.json");
        let t4: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/builder_self_evolution_table.json"
        ))
        .expect("builder_self_evolution_table.json");
        let t5: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/markdown_canonical_context_table.json"
        ))
        .expect("markdown_canonical_context_table.json");
        let t6: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/pq_wallet_percolator_safety_table.json"
        ))
        .expect("pq_wallet_percolator_safety_table.json");
        let t7: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/hardware_setup_human_pq_table.json"
        ))
        .expect("hardware_setup_human_pq_table.json");
        let t8: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/heartbeat_pipeline_soundness_table.json"
        ))
        .expect("heartbeat_pipeline_soundness_table.json");
        let t9: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../formal/component_composition_lattice_table.json"
        ))
        .expect("component_composition_lattice_table.json");

        assert_eq!(t1.len(), 28);
        assert_eq!(t2.len(), 415);
        assert_eq!(t3.len(), 252);
        assert_eq!(t4.len(), 75);
        assert_eq!(
            t5.len(),
            crate::markdown_context::LEAN_MARKDOWN_CONTEXT_CONFORMANCE_ROWS
        );
        assert_eq!(t5.len(), 30);
        assert_eq!(t6.len(), LEAN_PQ_WALLET_PERCOLATOR_CONFORMANCE_ROWS);
        assert_eq!(t6.len(), 45);
        assert_eq!(t7.len(), LEAN_HARDWARE_SETUP_HUMAN_PQ_CONFORMANCE_ROWS);
        assert_eq!(t7.len(), 42);
        assert_eq!(t8.len(), LEAN_HEARTBEAT_PIPELINE_SOUNDNESS_CONFORMANCE_ROWS);
        assert_eq!(t8.len(), 40);
        assert_eq!(
            t9.len(),
            LEAN_COMPONENT_COMPOSITION_LATTICE_CONFORMANCE_ROWS
        );
        assert_eq!(t9.len(), 38);

        let formal_conformance_models_1_to_7 =
            t1.len() + t2.len() + t3.len() + t4.len() + t6.len() + t7.len();
        assert_eq!(formal_conformance_models_1_to_7, 857);
        assert_eq!(formal_conformance_models_1_to_7 + t5.len(), 887);

        let total = formal_conformance_models_1_to_7 + t5.len() + t8.len() + t9.len();
        assert_eq!(total, 857 + 30 + 40 + 38);
        assert_eq!(total, LEAN_TOTAL_MOBILE_CONFORMANCE_ROWS);
        assert_eq!(total, 965);
    }
}
