//! Lean 4 Formal Conformance Bridge, Canonical Semantic Compressor, Cross-App Gene-Splicer,
//! and 4-Gear Builder Self-Evolution FSM for `selfware-mobile`.
//!
//! This module implements the production Rust counterparts to all four core Lean 4 formal
//! specifications under `formal/` and locks `crates/selfware-mobile` row-for-row against all
//! `770` Lean-proved conformance rows (`28 + 415 + 252 + 75`):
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
        for slot in &mut self.scratch_records {
            *slot = 0;
        }
        self.scratch_records.clear();
        for slot in &mut self.scratch_prefs {
            *slot = 0;
        }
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
// 6. Embedded 770-Row Lean 4 Conformance Test Suite + Live Gene-Splice E2E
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
}
