//! Pure-Rust Responsive Layout, Breakpoints, Templates & Floating Phi Orb Geometry.
//!
//! Provides canonical viewport breakpoint classification, safe-area inset arithmetic,
//! responsive grid column and span resolution, reusable [`AppLayoutTemplate`] presets,
//! and pure-Rust [`OrbSnapGeometry`] for the fullscreen AssistiveTouch-style Floating Phi Orb
//! and its 6-action Radial Command Ring.
//!
//! Zero external crate dependencies; `#![deny(missing_docs)]` compliant.

use std::f64::consts::{FRAC_PI_2, PI};

use serde::{Deserialize, Deserializer, Serialize};

/// Canonical viewport width breakpoint classification shared across Rust, iOS, and Android.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewportClass {
    /// Compact phones (`width < 390.0`, e.g., `360dp` Android / `375pt` iPhone).
    Compact,
    /// Flagship phones (`390.0 <= width < 600.0`, e.g., `402pt` iPhone 17 Pro / `412dp` Pixel/Galaxy).
    Flagship,
    /// Unfolded foldables (`600.0 <= width < 840.0`, e.g., `680pt`/`680dp`).
    Foldable,
    /// Tablets (`width >= 840.0`, e.g., iPad Pro 13", Galaxy Tab S12 Plus, Galaxy Tab A9 Plus).
    Tablet,
}

impl ViewportClass {
    /// Classify a logical viewport width (in `pt` or `dp`) into its canonical breakpoint.
    pub fn from_width(width: f32) -> Self {
        if !width.is_finite() || width < 390.0 {
            Self::Compact
        } else if width < 600.0 {
            Self::Flagship
        } else if width < 840.0 {
            Self::Foldable
        } else {
            Self::Tablet
        }
    }

    /// Return the default grid column count for this viewport class (`1`/`2`/`3`/`4`).
    pub const fn default_grid_columns(self) -> u8 {
        match self {
            Self::Compact => 1,
            Self::Flagship => 2,
            Self::Foldable => 3,
            Self::Tablet => 4,
        }
    }

    /// Return the canonical `snake_case` wire identifier for this viewport class.
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Flagship => "flagship",
            Self::Foldable => "foldable",
            Self::Tablet => "tablet",
        }
    }
}

/// Hardware cutout, status bar, and gesture-bar safe-area insets in logical points/dp.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SafeAreaInsets {
    /// Top inset (status bar, notch, or Dynamic Island) in logical pt/dp.
    #[serde(default)]
    pub top: f32,
    /// Bottom inset (home indicator or navigation gesture bar) in logical pt/dp.
    #[serde(default)]
    pub bottom: f32,
    /// Leading (left in LTR) inset in logical pt/dp.
    #[serde(default)]
    pub leading: f32,
    /// Trailing (right in LTR) inset in logical pt/dp.
    #[serde(default)]
    pub trailing: f32,
}

impl SafeAreaInsets {
    /// Return a sanitized copy with non-finite or negative insets clamped to `0.0`.
    pub fn sanitized(self) -> Self {
        Self {
            top: if self.top.is_finite() && self.top > 0.0 {
                self.top
            } else {
                0.0
            },
            bottom: if self.bottom.is_finite() && self.bottom > 0.0 {
                self.bottom
            } else {
                0.0
            },
            leading: if self.leading.is_finite() && self.leading > 0.0 {
                self.leading
            } else {
                0.0
            },
            trailing: if self.trailing.is_finite() && self.trailing > 0.0 {
                self.trailing
            } else {
                0.0
            },
        }
    }
}

/// Full viewport dimensions and OS safe-area insets for deterministic layout geometry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportMetrics {
    /// Full edge-to-edge logical viewport width (`pt` or `dp`).
    pub width: f32,
    /// Full edge-to-edge logical viewport height (`pt` or `dp`).
    pub height: f32,
    /// Safe-area insets inside the edge-to-edge canvas.
    #[serde(default)]
    pub safe_area: SafeAreaInsets,
}

impl ViewportMetrics {
    /// Classify this viewport's [`ViewportClass`] from its logical width.
    pub fn viewport_class(&self) -> ViewportClass {
        ViewportClass::from_width(self.width)
    }

    /// Return the horizontal content span inside leading/trailing safe-area insets.
    pub fn safe_content_width(&self) -> f32 {
        let sa = self.safe_area.sanitized();
        let w = if self.width.is_finite() && self.width > 0.0 {
            self.width
        } else {
            0.0
        };
        (w - sa.leading - sa.trailing).max(0.0)
    }

    /// Return the vertical content span inside top/bottom safe-area insets.
    pub fn safe_content_height(&self) -> f32 {
        let sa = self.safe_area.sanitized();
        let h = if self.height.is_finite() && self.height > 0.0 {
            self.height
        } else {
            0.0
        };
        (h - sa.top - sa.bottom).max(0.0)
    }
}

/// Declarative per-breakpoint column counts (`1..=12`) for [`crate::micro_app::UiNode::Grid`].
///
/// Deserializes tolerantly from:
/// - a single integer shorthand (e.g., `2`),
/// - a partial breakpoint object (e.g., `{"compact": 1, "tablet": 4}`), or
/// - a full 4-field breakpoint object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResponsiveColumns {
    /// Column count on [`ViewportClass::Compact`] (`< 390`).
    pub compact: u8,
    /// Column count on [`ViewportClass::Flagship`] (`390..599.999`).
    pub flagship: u8,
    /// Column count on [`ViewportClass::Foldable`] (`600..839.999`).
    pub foldable: u8,
    /// Column count on [`ViewportClass::Tablet`] (`>= 840`).
    pub tablet: u8,
}

impl Default for ResponsiveColumns {
    fn default() -> Self {
        Self {
            compact: 1,
            flagship: 2,
            foldable: 3,
            tablet: 4,
        }
    }
}

impl ResponsiveColumns {
    /// Construct a fixed column configuration across all four breakpoints, clamped to `1..=12`.
    pub fn fixed(cols: u8) -> Self {
        let c = cols.clamp(1, 12);
        Self {
            compact: c,
            flagship: c,
            foldable: c,
            tablet: c,
        }
    }

    /// Return the clamped (`1..=12`) column count configured for `class`.
    pub fn for_class(self, class: ViewportClass) -> u8 {
        match class {
            ViewportClass::Compact => self.compact.clamp(1, 12),
            ViewportClass::Flagship => self.flagship.clamp(1, 12),
            ViewportClass::Foldable => self.foldable.clamp(1, 12),
            ViewportClass::Tablet => self.tablet.clamp(1, 12),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponsivePartialFields {
    compact: Option<u16>,
    flagship: Option<u16>,
    foldable: Option<u16>,
    tablet: Option<u16>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ResponsiveColumnsWire {
    Fixed(u16),
    Partial(ResponsivePartialFields),
}

impl<'de> Deserialize<'de> for ResponsiveColumns {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match ResponsiveColumnsWire::deserialize(deserializer)? {
            ResponsiveColumnsWire::Fixed(n) => Ok(Self::fixed(n.clamp(1, 12) as u8)),
            ResponsiveColumnsWire::Partial(ResponsivePartialFields {
                compact,
                flagship,
                foldable,
                tablet,
            }) => Ok(Self {
                compact: compact.unwrap_or(1).clamp(1, 12) as u8,
                flagship: flagship.unwrap_or(2).clamp(1, 12) as u8,
                foldable: foldable.unwrap_or(3).clamp(1, 12) as u8,
                tablet: tablet.unwrap_or(4).clamp(1, 12) as u8,
            }),
        }
    }
}

/// Declarative per-breakpoint child column span (`1..=12`) inside a [`crate::micro_app::UiNode::Grid`].
///
/// Deserializes tolerantly from an integer shorthand (`2`), a partial breakpoint object
/// (omitted wider tiers cascade from narrower tiers), or a full 4-field object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResponsiveSpan {
    /// Column span on [`ViewportClass::Compact`].
    pub compact: u8,
    /// Column span on [`ViewportClass::Flagship`].
    pub flagship: u8,
    /// Column span on [`ViewportClass::Foldable`].
    pub foldable: u8,
    /// Column span on [`ViewportClass::Tablet`].
    pub tablet: u8,
}

impl Default for ResponsiveSpan {
    fn default() -> Self {
        Self::fixed(1)
    }
}

impl ResponsiveSpan {
    /// Construct a fixed span across all four breakpoints, clamped to `1..=12`.
    pub fn fixed(span: u8) -> Self {
        let s = span.clamp(1, 12);
        Self {
            compact: s,
            flagship: s,
            foldable: s,
            tablet: s,
        }
    }

    /// Return the clamped (`1..=12`) span configured for `class`.
    pub fn for_class(self, class: ViewportClass) -> u8 {
        match class {
            ViewportClass::Compact => self.compact.clamp(1, 12),
            ViewportClass::Flagship => self.flagship.clamp(1, 12),
            ViewportClass::Foldable => self.foldable.clamp(1, 12),
            ViewportClass::Tablet => self.tablet.clamp(1, 12),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ResponsiveSpanWire {
    Fixed(u16),
    Partial(ResponsivePartialFields),
}

impl<'de> Deserialize<'de> for ResponsiveSpan {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match ResponsiveSpanWire::deserialize(deserializer)? {
            ResponsiveSpanWire::Fixed(n) => Ok(Self::fixed(n.clamp(1, 12) as u8)),
            ResponsiveSpanWire::Partial(ResponsivePartialFields {
                compact,
                flagship,
                foldable,
                tablet,
            }) => {
                let c = compact.unwrap_or(1).clamp(1, 12) as u8;
                let fl = flagship.map_or(c, |v| v.clamp(1, 12) as u8);
                let fo = foldable.map_or(fl, |v| v.clamp(1, 12) as u8);
                let t = tablet.map_or(fo, |v| v.clamp(1, 12) as u8);
                Ok(Self {
                    compact: c,
                    flagship: fl,
                    foldable: fo,
                    tablet: t,
                })
            }
        }
    }
}

/// Deterministically resolve effective grid column count (`1..=12`) for a viewport.
///
/// Honors explicit [`ResponsiveColumns`] while capping columns so each track maintains at
/// least `min_item_width` (when specified) inside `viewport.safe_content_width() - horizontal_padding`.
pub fn resolve_grid_columns(
    columns: Option<&ResponsiveColumns>,
    min_item_width: Option<f32>,
    spacing: f32,
    viewport: &ViewportMetrics,
    horizontal_padding: f32,
) -> u8 {
    let class = viewport.viewport_class();
    let base = columns
        .copied()
        .unwrap_or_default()
        .for_class(class)
        .clamp(1, 12);
    let pad = if horizontal_padding.is_finite() && horizontal_padding > 0.0 {
        horizontal_padding
    } else {
        0.0
    };
    let avail = (viewport.safe_content_width() - pad).max(0.0);
    let gap = if spacing.is_finite() && spacing >= 0.0 {
        spacing
    } else {
        12.0
    };

    if let Some(min_w) = min_item_width {
        if min_w.is_finite() && min_w > 0.0 {
            let fit = ((avail + gap) / (min_w + gap)).floor().clamp(1.0, 12.0) as u8;
            return base.min(fit).clamp(1, 12);
        }
    }
    base
}

/// Deterministically resolve a child node's effective column span (`1..=resolved_columns`).
pub fn resolve_node_span(
    span: Option<&ResponsiveSpan>,
    class: ViewportClass,
    resolved_columns: u8,
) -> u8 {
    let max_cols = resolved_columns.clamp(1, 12);
    span.map_or(1, |s| s.for_class(class)).clamp(1, max_cols)
}

/// Reusable declarative app layout template presets guiding adaptive multi-viewport layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppLayoutTemplate {
    /// Multi-column KPI/chart/card dashboard grid (`"dashboard_grid"`).
    DashboardGrid,
    /// Two-pane master/detail split on foldable/tablet viewports (`"master_detail_split"`).
    MasterDetailSplit,
    /// Centered single-focus stage (timers, coaches, meditation) (`"focus_stage"`).
    FocusStage,
    /// Chronological tracker + quick-entry form + metric header (`"tracker_log"`).
    TrackerLog,
    /// Journal / stream feed with search and entry cards (`"feed_journal"`).
    FeedJournal,
    /// Peripheral & hardware sensor console grid (`"hardware_console"`).
    HardwareConsole,
}

impl AppLayoutTemplate {
    /// Canonical ordered list of all 6 [`AppLayoutTemplate`] presets.
    pub const ALL: [Self; 6] = [
        Self::DashboardGrid,
        Self::MasterDetailSplit,
        Self::FocusStage,
        Self::TrackerLog,
        Self::FeedJournal,
        Self::HardwareConsole,
    ];

    /// Return the canonical `snake_case` wire identifier for this template.
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::DashboardGrid => "dashboard_grid",
            Self::MasterDetailSplit => "master_detail_split",
            Self::FocusStage => "focus_stage",
            Self::TrackerLog => "tracker_log",
            Self::FeedJournal => "feed_journal",
            Self::HardwareConsole => "hardware_console",
        }
    }

    /// Return a concise human-readable template display title.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::DashboardGrid => "Dashboard Grid",
            Self::MasterDetailSplit => "Master-Detail Split",
            Self::FocusStage => "Focus Stage",
            Self::TrackerLog => "Tracker Log",
            Self::FeedJournal => "Feed Journal",
            Self::HardwareConsole => "Hardware Console",
        }
    }

    /// Resolve concrete responsive grid/spacing/split metrics for `class`.
    pub fn resolve_spec(self, class: ViewportClass) -> LayoutTemplateSpec {
        let (columns, spacing, split_detail_ratio, hero_span, max_content_width) = match self {
            Self::DashboardGrid => (
                ResponsiveColumns {
                    compact: 1,
                    flagship: 2,
                    foldable: 3,
                    tablet: 4,
                },
                12.0,
                None,
                ResponsiveSpan {
                    compact: 1,
                    flagship: 2,
                    foldable: 2,
                    tablet: 2,
                },
                None,
            ),
            Self::MasterDetailSplit => (
                ResponsiveColumns {
                    compact: 1,
                    flagship: 1,
                    foldable: 2,
                    tablet: 2,
                },
                16.0,
                match class {
                    ViewportClass::Foldable | ViewportClass::Tablet => Some(0.38),
                    ViewportClass::Compact | ViewportClass::Flagship => None,
                },
                ResponsiveSpan::fixed(1),
                None,
            ),
            Self::FocusStage => (
                ResponsiveColumns {
                    compact: 1,
                    flagship: 1,
                    foldable: 2,
                    tablet: 2,
                },
                16.0,
                None,
                ResponsiveSpan {
                    compact: 1,
                    flagship: 1,
                    foldable: 2,
                    tablet: 2,
                },
                Some(720.0),
            ),
            Self::TrackerLog => (
                ResponsiveColumns {
                    compact: 1,
                    flagship: 2,
                    foldable: 2,
                    tablet: 3,
                },
                12.0,
                None,
                ResponsiveSpan {
                    compact: 1,
                    flagship: 2,
                    foldable: 2,
                    tablet: 3,
                },
                Some(1040.0),
            ),
            Self::FeedJournal => (
                ResponsiveColumns {
                    compact: 1,
                    flagship: 1,
                    foldable: 2,
                    tablet: 2,
                },
                12.0,
                None,
                ResponsiveSpan {
                    compact: 1,
                    flagship: 1,
                    foldable: 2,
                    tablet: 2,
                },
                Some(820.0),
            ),
            Self::HardwareConsole => (
                ResponsiveColumns {
                    compact: 1,
                    flagship: 2,
                    foldable: 3,
                    tablet: 4,
                },
                12.0,
                None,
                ResponsiveSpan {
                    compact: 1,
                    flagship: 2,
                    foldable: 3,
                    tablet: 4,
                },
                None,
            ),
        };
        LayoutTemplateSpec {
            template: self,
            wire_name: self.wire_name(),
            display_name: self.display_name(),
            columns,
            resolved_columns: columns.for_class(class),
            spacing,
            split_detail_ratio,
            hero_span,
            max_content_width,
        }
    }
}

/// Resolved preset metrics for an [`AppLayoutTemplate`] at a specific [`ViewportClass`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LayoutTemplateSpec {
    /// Source layout template enum variant.
    pub template: AppLayoutTemplate,
    /// Canonical `snake_case` wire identifier.
    pub wire_name: &'static str,
    /// Human-readable template name.
    pub display_name: &'static str,
    /// Per-breakpoint grid column counts.
    pub columns: ResponsiveColumns,
    /// Resolved column count for the requested [`ViewportClass`].
    pub resolved_columns: u8,
    /// Recommended inter-item spacing in logical pt/dp.
    pub spacing: f32,
    /// Optional primary/master pane ratio (`0.0..1.0`) when split view is active.
    pub split_detail_ratio: Option<f32>,
    /// Recommended column span for hero/summary cards.
    pub hero_span: ResponsiveSpan,
    /// Optional readable maximum content width on large displays.
    pub max_content_width: Option<f32>,
}

/// Six canonical control actions surfaced in the Floating Phi Orb's Radial Command Ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadialCommandAction {
    /// Trigger on-device voice capture / dictation (`"voice"`).
    Voice,
    /// Open transient Morph / Type prompt sheet (`"morph_type"`).
    MorphType,
    /// Roll back the active Micro-App to its previous vault snapshot (`"undo"`).
    Undo,
    /// Open transient Micro-App switcher sheet (`"switch_app"`).
    SwitchApp,
    /// Open transient Privacy Ledger & Peripherals sheet (`"privacy_peripherals"`).
    PrivacyPeripherals,
    /// Open transient On-Device Models & Runtime sheet (`"models"`).
    Models,
}

impl RadialCommandAction {
    /// Canonical ordered list of all 6 Radial Command Ring actions.
    pub const ALL: [Self; 6] = [
        Self::Voice,
        Self::MorphType,
        Self::Undo,
        Self::SwitchApp,
        Self::PrivacyPeripherals,
        Self::Models,
    ];

    /// Return the canonical `snake_case` wire ID for this radial action.
    pub const fn wire_id(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::MorphType => "morph_type",
            Self::Undo => "undo",
            Self::SwitchApp => "switch_app",
            Self::PrivacyPeripherals => "privacy_peripherals",
            Self::Models => "models",
        }
    }

    /// Return the canonical user-visible label for this radial action.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Voice => "Voice",
            Self::MorphType => "Morph / Type",
            Self::Undo => "Undo",
            Self::SwitchApp => "Switch App",
            Self::PrivacyPeripherals => "Privacy & Peripherals",
            Self::Models => "Models",
        }
    }
}

/// Vertical screen edge to which the Floating Phi Orb magnetically snaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbEdge {
    /// Leading (left in LTR) vertical safe-area edge.
    Leading,
    /// Trailing (right in LTR) vertical safe-area edge.
    Trailing,
}

/// AssistiveTouch-style lifecycle state of the Translucent Floating Phi Orb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbActivityState {
    /// Full opacity, snapped to edge, ready for drag or tap.
    Active,
    /// Translucent idle state after short inactivity timeout.
    AutoDimmed,
    /// Partially tucked into snapped edge after extended inactivity timeout.
    EdgeTucked,
    /// Radial Command Ring expanded around the orb.
    RingOpen,
}

impl OrbActivityState {
    /// Transition to [`OrbActivityState::AutoDimmed`] after the short idle timeout.
    pub const fn on_idle_dim(self) -> Self {
        match self {
            Self::Active => Self::AutoDimmed,
            Self::AutoDimmed | Self::EdgeTucked | Self::RingOpen => self,
        }
    }

    /// Transition to [`OrbActivityState::EdgeTucked`] after the extended idle timeout.
    pub const fn on_idle_tuck(self) -> Self {
        match self {
            Self::Active | Self::AutoDimmed => Self::EdgeTucked,
            Self::EdgeTucked | Self::RingOpen => self,
        }
    }

    /// Wake from dimmed/tucked state back to [`OrbActivityState::Active`].
    pub const fn on_wake(self) -> Self {
        match self {
            Self::AutoDimmed | Self::EdgeTucked => Self::Active,
            Self::Active | Self::RingOpen => self,
        }
    }

    /// Toggle the Radial Command Ring open or closed.
    pub const fn on_toggle_ring(self) -> Self {
        match self {
            Self::RingOpen => Self::Active,
            Self::Active | Self::AutoDimmed | Self::EdgeTucked => Self::RingOpen,
        }
    }

    /// Transition immediately to [`OrbActivityState::Active`] when dragging begins.
    pub const fn on_drag_start(self) -> Self {
        Self::Active
    }

    /// Collapse the ring and return to [`OrbActivityState::Active`] after selecting an action.
    pub const fn on_action_selected(self) -> Self {
        Self::Active
    }
}

/// Snapped center coordinates and edge side for the Floating Phi Orb.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OrbPosition {
    /// Horizontal center coordinate in logical pt/dp from the viewport leading edge.
    pub x: f32,
    /// Vertical center coordinate in logical pt/dp from the viewport top edge.
    pub y: f32,
    /// Snapped vertical edge (`leading` or `trailing`).
    pub edge: OrbEdge,
}

/// Resolved safe-area center coordinates and tap-target diameter for one radial ring button.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RadialRingTarget {
    /// Canonical radial action bound to this button.
    pub action: RadialCommandAction,
    /// Resolved angle in radians from the orb center (`0` = `+x`, `PI/2` = `+y`).
    pub angle_radians: f32,
    /// Safe-area-clamped horizontal center in logical pt/dp.
    pub x: f32,
    /// Safe-area-clamped vertical center in logical pt/dp.
    pub y: f32,
    /// Tap-target diameter in logical pt/dp (`>= 44.0`).
    pub diameter: f32,
}

/// Axis-aligned safe bounding box `[min_x..max_x] x [min_y..max_y]` for radial ring target centers.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SafeBox {
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
}

impl SafeBox {
    fn width(self) -> f32 {
        (self.max_x - self.min_x).max(0.0)
    }

    fn height(self) -> f32 {
        (self.max_y - self.min_y).max(0.0)
    }

    fn clamp(self, x: f32, y: f32) -> (f32, f32) {
        let cx = if x.is_finite() {
            x.clamp(self.min_x, self.max_x)
        } else {
            (self.min_x as f64 + (self.max_x as f64 - self.min_x as f64) * 0.5) as f32
        };
        let cy = if y.is_finite() {
            y.clamp(self.min_y, self.max_y)
        } else {
            (self.min_y as f64 + (self.max_y as f64 - self.min_y as f64) * 0.5) as f32
        };
        (cx, cy)
    }
}

/// Pure-Rust geometry solver for safe-area magnetic edge snapping, edge tucking, and
/// overlap-free Radial Command Ring arc clamping across all viewport sizes and 4 corners.
#[derive(Debug, Clone, Copy, Default)]
pub struct OrbSnapGeometry;

impl OrbSnapGeometry {
    /// Default Floating Phi Orb diameter (`56pt` / `56dp`).
    pub const DEFAULT_ORB_DIAMETER: f32 = 56.0;
    /// Minimum Radial Command Ring tap-target diameter (`48.0`, satisfying `>= 44pt` iOS & `48dp` Android).
    pub const MIN_RADIAL_TARGET_DIAMETER: f32 = 48.0;
    /// Default horizontal/vertical inset margin inside OS safe areas (`12pt` / `12dp`).
    pub const DEFAULT_EDGE_MARGIN: f32 = 12.0;
    /// Default Radial Command Ring orbit radius (`112pt` / `112dp`).
    pub const DEFAULT_RING_RADIUS: f32 = 112.0;
    /// Fraction of orb diameter tucked toward the snapped edge in [`OrbActivityState::EdgeTucked`].
    pub const DEFAULT_TUCK_FRACTION: f32 = 0.42;

    /// Resolve safe `[min, max]` center bounds along a single axis for a circular control of
    /// `radius` with `inset_start`/`inset_end` safe areas and `margin`.
    ///
    /// Returns `(min, max, has_room)`:
    /// - Tier 1: safe bounds with `margin` fit (`raw_min <= raw_max`).
    /// - Tier 2: safe bounds without `margin` fit (`tight_min <= tight_max`, i.e., `safe_span >= 2 * radius`).
    /// - Tier 3: pathological or narrow axis (`safe_span < 2 * radius`, inverted, or overflow) collapses
    ///   to the bounded viewport midpoint `(mid, mid, false)`.
    fn resolve_safe_axis_bounds(
        span: f32,
        inset_start: f32,
        inset_end: f32,
        radius: f32,
        margin: f32,
    ) -> (f32, f32, bool) {
        if !span.is_finite() || span <= 0.0 {
            return (0.0, 0.0, false);
        }
        let raw_min = inset_start + margin + radius;
        let raw_max = span - inset_end - margin - radius;
        if raw_min.is_finite() && raw_max.is_finite() && raw_min <= raw_max {
            return (raw_min.clamp(0.0, span), raw_max.clamp(0.0, span), true);
        }
        let tight_min = inset_start + radius;
        let tight_max = span - inset_end - radius;
        if tight_min.is_finite() && tight_max.is_finite() && tight_min <= tight_max {
            return (tight_min.clamp(0.0, span), tight_max.clamp(0.0, span), true);
        }
        let mid = (span * 0.5).clamp(0.0, span);
        (mid, mid, false)
    }

    /// Snap a raw `(raw_x, raw_y)` drag point to the nearest vertical safe-area edge (`Leading` or `Trailing`),
    /// guaranteeing the full orb circle stays clear of notches, Dynamic Island, status bar, and gesture bar.
    ///
    /// When safe insets or viewport dimensions are narrow or inverted (`safe_span < orb_diameter`),
    /// falls back cleanly to the bounded viewport midpoint within `[0..width] x [0..height]` without NaN or overflow.
    pub fn snap_to_safe_edge(
        raw_x: f32,
        raw_y: f32,
        viewport: &ViewportMetrics,
        orb_diameter: f32,
        edge_margin: f32,
    ) -> OrbPosition {
        let d = if orb_diameter.is_finite() {
            orb_diameter.max(44.0)
        } else {
            Self::DEFAULT_ORB_DIAMETER
        };
        let r = d * 0.5;
        let m = if edge_margin.is_finite() && edge_margin >= 0.0 {
            edge_margin
        } else {
            0.0
        };
        let sa = viewport.safe_area.sanitized();
        let w = if viewport.width.is_finite() && viewport.width > 0.0 {
            viewport.width
        } else {
            0.0
        };
        let h = if viewport.height.is_finite() && viewport.height > 0.0 {
            viewport.height
        } else {
            0.0
        };

        let (min_x, max_x, has_x_room) =
            Self::resolve_safe_axis_bounds(w, sa.leading, sa.trailing, r, m);
        let mid_x = min_x + (max_x - min_x) * 0.5;
        let edge = if !raw_x.is_finite() || raw_x <= mid_x {
            OrbEdge::Leading
        } else {
            OrbEdge::Trailing
        };
        let x = if !has_x_room {
            mid_x
        } else if edge == OrbEdge::Leading {
            min_x
        } else {
            max_x
        };

        let (min_y, max_y, has_y_room) = Self::resolve_safe_axis_bounds(h, sa.top, sa.bottom, r, m);
        let y = if !has_y_room {
            min_y
        } else if !raw_y.is_finite() {
            min_y + (max_y - min_y) * 0.5
        } else {
            raw_y.clamp(min_y, max_y)
        };

        OrbPosition { x, y, edge }
    }

    /// Compute the horizontal center `x` when the orb transitions to [`OrbActivityState::EdgeTucked`],
    /// preserving a minimum `28pt` visible tap strip inside the safe-area edge.
    ///
    /// When the horizontal safe span cannot accommodate the orb (`safe_w < orb_diameter`) or the
    /// visible strip overlaps opposing insets, falls back to the bounded viewport horizontal midpoint.
    pub fn tucked_center_x(
        pos: &OrbPosition,
        orb_diameter: f32,
        viewport: &ViewportMetrics,
        _edge_margin: f32,
    ) -> f32 {
        let d = if orb_diameter.is_finite() {
            orb_diameter.max(44.0)
        } else {
            Self::DEFAULT_ORB_DIAMETER
        };
        let r = d * 0.5;
        let sa = viewport.safe_area.sanitized();
        let w = if viewport.width.is_finite() && viewport.width > 0.0 {
            viewport.width
        } else {
            0.0
        };
        let shift = d * Self::DEFAULT_TUCK_FRACTION;
        let min_visible_strip = 28.0_f32.min(d);
        let safe_w = (w - sa.leading - sa.trailing).max(0.0);
        if safe_w < d || (sa.leading + min_visible_strip > w - sa.trailing) {
            return (w * 0.5).clamp(0.0, w);
        }
        let min_center = sa.leading + r;
        let max_center = w - sa.trailing - r;
        let base_x = if pos.x.is_finite() {
            if min_center <= max_center {
                pos.x.clamp(min_center, max_center)
            } else {
                (w * 0.5).clamp(0.0, w)
            }
        } else {
            w * 0.5
        };
        match pos.edge {
            OrbEdge::Leading => {
                // Center stays at least (min_visible_strip - r) past sa.leading so >= 28pt remains visible.
                let min_tucked = sa.leading + min_visible_strip - r;
                (base_x - shift).max(min_tucked).clamp(0.0, w)
            }
            OrbEdge::Trailing => {
                let max_tucked = w - sa.trailing - min_visible_strip + r;
                (base_x + shift).min(max_tucked).clamp(0.0, w)
            }
        }
    }

    /// Distribute `count` targets along a constrained 1D strip (`[safe_min, safe_max]`) centered
    /// around `center`, clearing `[center - min_orb_dist, center + min_orb_dist]` and staggering
    /// across `[cross_min, cross_max]` when longitudinal spacing falls below `min_pair_dist`.
    #[allow(clippy::too_many_arguments)]
    fn distribute_strip_targets(
        center: f32,
        safe_min: f32,
        safe_max: f32,
        cross_center: f32,
        cross_min: f32,
        cross_max: f32,
        min_orb_dist: f32,
        min_pair_dist: f32,
        count: usize,
    ) -> Vec<(f32, f32)> {
        let clamp_axis = |v: f32| -> f32 {
            if v.is_finite() {
                v.clamp(safe_min, safe_max)
            } else if v.is_sign_negative() {
                safe_min
            } else {
                safe_max
            }
        };
        let cross_base = if cross_center.is_finite() {
            cross_center.clamp(cross_min, cross_max)
        } else {
            (cross_min as f64 + (cross_max as f64 - cross_min as f64) * 0.5) as f32
        };
        let cross_span = (cross_max - cross_min).max(0.0);
        let mut out = Vec::with_capacity(count);
        if count == 0 {
            return out;
        }

        let max_fit = count as f32;
        let fit_before = if center.is_finite()
            && safe_min.is_finite()
            && min_orb_dist.is_finite()
            && min_pair_dist.is_finite()
            && min_pair_dist > 0.0
            && center - min_orb_dist >= safe_min
        {
            let q = ((center - min_orb_dist - safe_min) / min_pair_dist).floor();
            let extra = if q.is_finite() {
                q.clamp(0.0, max_fit) as usize
            } else if q.is_sign_positive() && q.is_infinite() {
                count
            } else {
                0
            };
            1usize.saturating_add(extra)
        } else {
            0
        };
        let fit_after = if center.is_finite()
            && safe_max.is_finite()
            && min_orb_dist.is_finite()
            && min_pair_dist.is_finite()
            && min_pair_dist > 0.0
            && center + min_orb_dist <= safe_max
        {
            let q = ((safe_max - (center + min_orb_dist)) / min_pair_dist).floor();
            let extra = if q.is_finite() {
                q.clamp(0.0, max_fit) as usize
            } else if q.is_sign_positive() && q.is_infinite() {
                count
            } else {
                0
            };
            1usize.saturating_add(extra)
        } else {
            0
        };

        let half = count / 2;
        let mut n_before = half.min(fit_before);
        let mut n_after = (count - n_before).min(fit_after);
        if n_before + n_after < count {
            let extra_before =
                (count - n_before - n_after).min(fit_before.saturating_sub(n_before));
            n_before += extra_before;
            n_after = (count - n_before).min(fit_after);
        }

        if n_before + n_after == count {
            for k in (0..n_before).rev() {
                let pos = clamp_axis(center - min_orb_dist - (k as f32) * min_pair_dist);
                out.push((pos, cross_base));
            }
            for k in 0..n_after {
                let pos = clamp_axis(center + min_orb_dist + (k as f32) * min_pair_dist);
                out.push((pos, cross_base));
            }
            return out;
        }

        // Tight strip: distribute cleanly across whichever orb-clear intervals exist,
        // staggering across the cross axis when spacing is compressed and cross room exists.
        let before_hi = (center - min_orb_dist).min(safe_max);
        let before_usable = before_hi >= safe_min;
        let before_span = if before_usable {
            (before_hi - safe_min).max(0.0)
        } else {
            0.0
        };

        let after_lo = (center + min_orb_dist).max(safe_min);
        let after_usable = after_lo <= safe_max;
        let after_span = if after_usable {
            (safe_max - after_lo).max(0.0)
        } else {
            0.0
        };

        if !before_usable && !after_usable {
            let span = (safe_max - safe_min).max(0.0);
            let denom = count.saturating_sub(1).max(1) as f32;
            let step = if span.is_finite() { span / denom } else { 0.0 };
            let stagger = step < min_pair_dist && cross_span > 0.0;
            for i in 0..count {
                let pos = clamp_axis(safe_min + step * (i as f32));
                let cross = if stagger {
                    if i % 2 == 0 {
                        cross_min
                    } else {
                        cross_max
                    }
                } else {
                    cross_base
                };
                out.push((pos, cross));
            }
            return out;
        }

        let (k_before, k_after) = if !before_usable {
            (0, count)
        } else if !after_usable {
            (count, 0)
        } else {
            let interval_min_pair = |k: usize, span: f32| -> f32 {
                if k <= 1 {
                    f32::INFINITY
                } else {
                    let step = span / (k - 1) as f32;
                    if step < min_pair_dist && cross_span > 0.0 {
                        step.hypot(cross_span).min(2.0 * step)
                    } else {
                        step
                    }
                }
            };
            let mut best_kb = 1;
            let mut best_score = -1.0_f32;
            for kb in 1..count {
                let ka = count - kb;
                let score =
                    interval_min_pair(kb, before_span).min(interval_min_pair(ka, after_span));
                if score > best_score {
                    best_score = score;
                    best_kb = kb;
                }
            }
            (best_kb, count - best_kb)
        };

        if k_before == 1 {
            out.push((clamp_axis(before_hi), cross_base));
        } else if k_before > 1 {
            let step = if before_span.is_finite() {
                before_span / (k_before - 1) as f32
            } else {
                0.0
            };
            let stagger = step < min_pair_dist && cross_span > 0.0;
            for idx in 0..k_before {
                let pos = clamp_axis(safe_min + step * (idx as f32));
                let cross = if stagger {
                    if idx % 2 == 0 {
                        cross_min
                    } else {
                        cross_max
                    }
                } else {
                    cross_base
                };
                out.push((pos, cross));
            }
        }

        if k_after == 1 {
            out.push((clamp_axis(after_lo), cross_base));
        } else if k_after > 1 {
            let step = if after_span.is_finite() {
                after_span / (k_after - 1) as f32
            } else {
                0.0
            };
            let stagger = step < min_pair_dist && cross_span > 0.0;
            for idx in 0..k_after {
                let pos = clamp_axis(after_lo + step * (idx as f32));
                let cross = if stagger {
                    if idx % 2 == 0 {
                        cross_min
                    } else {
                        cross_max
                    }
                } else {
                    cross_base
                };
                out.push((pos, cross));
            }
        }

        out
    }

    /// Compute minimum clearance gap (`min(orb_gap, pair_gap)`) in `f64` using `.hypot()`.
    fn layout_clearance_score(
        coords: &[(f32, f32)],
        ox: f64,
        oy: f64,
        strict_orb: f64,
        strict_pair: f64,
    ) -> f64 {
        let mut min_orb_gap = f64::INFINITY;
        let mut min_pair_gap = f64::INFINITY;
        for (i, &(x, y)) in coords.iter().enumerate() {
            let orb_d = (x as f64 - ox).hypot(y as f64 - oy);
            min_orb_gap = min_orb_gap.min(orb_d - strict_orb);
            for &(nx, ny) in coords.iter().skip(i + 1) {
                let pair_d = (x as f64 - nx as f64).hypot(y as f64 - ny as f64);
                min_pair_gap = min_pair_gap.min(pair_d - strict_pair);
            }
        }
        min_orb_gap.min(min_pair_gap)
    }

    /// Compute minimum orb-to-target clearance gap in `f64` for tie-breaking.
    fn layout_orb_min_gap(coords: &[(f32, f32)], ox: f64, oy: f64, strict_orb: f64) -> f64 {
        let mut min_orb_gap = f64::INFINITY;
        for &(x, y) in coords {
            let orb_d = (x as f64 - ox).hypot(y as f64 - oy);
            min_orb_gap = min_orb_gap.min(orb_d - strict_orb);
        }
        min_orb_gap
    }

    /// Return `true` when all targets clear both the orb and every sibling within `1e-3` pt.
    fn has_no_overlap(
        coords: &[(f32, f32)],
        ox: f64,
        oy: f64,
        min_orb_dist: f64,
        min_pair_dist: f64,
    ) -> bool {
        Self::layout_clearance_score(coords, ox, oy, min_orb_dist, min_pair_dist) >= -1e-3
    }

    /// Project a single target outside `min_orb_dist` within `safe_box`, solving exact
    /// circle-wall intersections in `f64` whenever clamping to a box wall reduces clearance.
    fn push_orb_clear(
        px: f32,
        py: f32,
        safe_box: SafeBox,
        ox: f64,
        oy: f64,
        min_orb_dist: f64,
        orb_edge: OrbEdge,
    ) -> (f32, f32) {
        let dx = px as f64 - ox;
        let dy = py as f64 - oy;
        let dist = dx.hypot(dy);
        if dist >= min_orb_dist - 1e-3 {
            return safe_box.clamp(px, py);
        }
        let (ux, uy) = if dist > 1e-3 {
            (dx / dist, dy / dist)
        } else {
            match orb_edge {
                OrbEdge::Leading => (1.0, 0.0),
                OrbEdge::Trailing => (-1.0, 0.0),
            }
        };
        let (cx, cy) = safe_box.clamp(
            (ox + ux * min_orb_dist) as f32,
            (oy + uy * min_orb_dist) as f32,
        );
        let c_dist = (cx as f64 - ox).hypot(cy as f64 - oy);
        if c_dist >= min_orb_dist - 1e-3 {
            return (cx, cy);
        }

        let mut best = (cx, cy);
        let mut best_move_d2 = (cx as f64 - px as f64).powi(2) + (cy as f64 - py as f64).powi(2);
        let mut best_orb_dist = c_dist;

        let mut consider = |cand_x: f64, cand_y: f64| {
            let (sx, sy) = safe_box.clamp(cand_x as f32, cand_y as f32);
            let od = (sx as f64 - ox).hypot(sy as f64 - oy);
            let md2 = (sx as f64 - px as f64).powi(2) + (sy as f64 - py as f64).powi(2);
            if od >= min_orb_dist - 1e-2 {
                if best_orb_dist < min_orb_dist - 1e-2 || md2 < best_move_d2 {
                    best = (sx, sy);
                    best_move_d2 = md2;
                    best_orb_dist = od;
                }
            } else if od > best_orb_dist {
                best = (sx, sy);
                best_move_d2 = md2;
                best_orb_dist = od;
            }
        };

        let r2 = min_orb_dist * min_orb_dist;
        for wall_x in [safe_box.min_x as f64, safe_box.max_x as f64] {
            let rem = r2 - (wall_x - ox).powi(2);
            if rem >= 0.0 {
                let root = rem.sqrt();
                for cand_y in [oy - root, oy + root] {
                    if cand_y >= safe_box.min_y as f64 - 1e-3
                        && cand_y <= safe_box.max_y as f64 + 1e-3
                    {
                        consider(wall_x, cand_y);
                    }
                }
            }
        }
        for wall_y in [safe_box.min_y as f64, safe_box.max_y as f64] {
            let rem = r2 - (wall_y - oy).powi(2);
            if rem >= 0.0 {
                let root = rem.sqrt();
                for cand_x in [ox - root, ox + root] {
                    if cand_x >= safe_box.min_x as f64 - 1e-3
                        && cand_x <= safe_box.max_x as f64 + 1e-3
                    {
                        consider(cand_x, wall_y);
                    }
                }
            }
        }

        best
    }

    /// Run up to 16 passes of deterministic pairwise repulsion (first) and exact
    /// orb-clearance projection (last) within `safe_box`, stopping early once settled.
    fn relax_positions(
        coords: &mut [(f32, f32)],
        safe_box: SafeBox,
        ox: f64,
        oy: f64,
        min_orb_dist: f64,
        min_pair_dist: f64,
        orb_edge: OrbEdge,
    ) {
        let count = coords.len();
        let tie_dir = if safe_box.height() >= safe_box.width() {
            (0.0_f64, 1.0_f64)
        } else {
            match orb_edge {
                OrbEdge::Leading => (1.0_f64, 0.0_f64),
                OrbEdge::Trailing => (-1.0_f64, 0.0_f64),
            }
        };

        for _ in 0..16 {
            let mut max_move = 0.0_f64;

            // Pairwise repulsion FIRST with asymmetric weight when one target sits near the orb.
            for i in 0..count {
                for j in (i + 1)..count {
                    let dx = coords[j].0 as f64 - coords[i].0 as f64;
                    let dy = coords[j].1 as f64 - coords[i].1 as f64;
                    let dist = dx.hypot(dy);
                    if dist < min_pair_dist - 1e-3 {
                        let (ux, uy) = if dist > 1e-3 {
                            (dx / dist, dy / dist)
                        } else {
                            tie_dir
                        };
                        let di = (coords[i].0 as f64 - ox).hypot(coords[i].1 as f64 - oy);
                        let dj = (coords[j].0 as f64 - ox).hypot(coords[j].1 as f64 - oy);
                        let (wi, wj) = if di < min_orb_dist + 1.0 && dj > di + 2.0 {
                            (0.15, 0.85)
                        } else if dj < min_orb_dist + 1.0 && di > dj + 2.0 {
                            (0.85, 0.15)
                        } else {
                            (0.5, 0.5)
                        };
                        let push = min_pair_dist - dist;
                        let old_i = coords[i];
                        let old_j = coords[j];
                        coords[i] = safe_box.clamp(
                            (old_i.0 as f64 - ux * push * wi) as f32,
                            (old_i.1 as f64 - uy * push * wi) as f32,
                        );
                        coords[j] = safe_box.clamp(
                            (old_j.0 as f64 + ux * push * wj) as f32,
                            (old_j.1 as f64 + uy * push * wj) as f32,
                        );
                        max_move = max_move
                            .max(
                                (coords[i].0 as f64 - old_i.0 as f64)
                                    .hypot(coords[i].1 as f64 - old_i.1 as f64),
                            )
                            .max(
                                (coords[j].0 as f64 - old_j.0 as f64)
                                    .hypot(coords[j].1 as f64 - old_j.1 as f64),
                            );
                    }
                }
            }

            // Orb repulsion LAST in every pass so pairwise forces never push targets onto the orb.
            for pt in coords.iter_mut() {
                let old = *pt;
                let pushed =
                    Self::push_orb_clear(old.0, old.1, safe_box, ox, oy, min_orb_dist, orb_edge);
                *pt = pushed;
                max_move = max_move
                    .max((pushed.0 as f64 - old.0 as f64).hypot(pushed.1 as f64 - old.1 as f64));
            }

            if max_move <= 1e-4 {
                break;
            }
        }
    }

    /// Generate 2D radial arc candidate coordinates inside `safe_box`, allowing corner arcs up to `FRAC_PI_2`.
    #[allow(clippy::too_many_arguments)]
    fn radial_2d_candidates(
        safe_box: SafeBox,
        ox: f64,
        oy: f64,
        orb_edge: OrbEdge,
        base_r: f64,
        d: f64,
        tr: f64,
        orb_r: f64,
        count: usize,
    ) -> Vec<(f32, f32)> {
        let up_clear = (oy - safe_box.min_y as f64).max(0.0);
        let down_clear = (safe_box.max_y as f64 - oy).max(0.0);
        let inward_clear = match orb_edge {
            OrbEdge::Leading => (safe_box.max_x as f64 - ox).max(0.0),
            OrbEdge::Trailing => (ox - safe_box.min_x as f64).max(0.0),
        };
        let max_fit_r = inward_clear
            .min(up_clear.max(down_clear).max(d * 1.25))
            .max(d);
        let mut r = base_r.min(max_fit_r);

        // Three-pass adaptive radius & angular span solve so 6 targets keep >= (d + 4) chord clearance
        // even when the orb sits directly in a top/bottom corner.
        for _ in 0..3 {
            let up_lim = if up_clear >= r {
                FRAC_PI_2
            } else {
                (up_clear / r.max(1.0)).clamp(0.0, 1.0).asin()
            };
            let down_lim = if down_clear >= r {
                FRAC_PI_2
            } else {
                (down_clear / r.max(1.0)).clamp(0.0, 1.0).asin()
            };
            let span = (up_lim + down_lim).max(0.45);
            let step = span / 5.0;
            let min_r_chord = (d + 4.0) / (2.0 * (step * 0.5).sin().max(0.05));
            let orb_clear_r = orb_r + tr + 8.0;
            let target_r = base_r.max(min_r_chord).max(orb_clear_r);
            r = target_r.min(max_fit_r);
        }

        let up_lim = if up_clear >= r {
            FRAC_PI_2
        } else {
            (up_clear / r.max(1.0)).clamp(0.0, 1.0).asin()
        };
        let down_lim = if down_clear >= r {
            FRAC_PI_2
        } else {
            (down_clear / r.max(1.0)).clamp(0.0, 1.0).asin()
        };

        let start_local = -up_lim;
        let end_local = down_lim;
        let denom = count.saturating_sub(1).max(1) as f64;
        let mut coords = Vec::with_capacity(count);
        for i in 0..count {
            let t = i as f64 / denom;
            let local_angle = start_local + (end_local - start_local) * t;
            let world_angle = match orb_edge {
                OrbEdge::Leading => local_angle,
                OrbEdge::Trailing => PI - local_angle,
            };
            let tx = (ox + r * world_angle.cos()) as f32;
            let ty = (oy + r * world_angle.sin()) as f32;
            coords.push(safe_box.clamp(tx, ty));
        }
        coords
    }

    fn strip_h_candidates(
        safe_box: SafeBox,
        ox: f32,
        oy: f32,
        min_orb_dist: f32,
        min_pair_dist: f32,
        count: usize,
    ) -> Vec<(f32, f32)> {
        Self::distribute_strip_targets(
            ox,
            safe_box.min_x,
            safe_box.max_x,
            oy,
            safe_box.min_y,
            safe_box.max_y,
            min_orb_dist,
            min_pair_dist,
            count,
        )
    }

    fn strip_v_candidates(
        safe_box: SafeBox,
        ox: f32,
        oy: f32,
        min_orb_dist: f32,
        min_pair_dist: f32,
        count: usize,
    ) -> Vec<(f32, f32)> {
        Self::distribute_strip_targets(
            oy,
            safe_box.min_y,
            safe_box.max_y,
            ox,
            safe_box.min_x,
            safe_box.max_x,
            min_orb_dist,
            min_pair_dist,
            count,
        )
        .into_iter()
        .map(|(y, x)| (x, y))
        .collect()
    }

    /// Deterministic 2D safe-box farthest-point packing (`<= 441` lattice + 8 orb-tangency anchors),
    /// preferring higher orb clearance when feasible, followed by orb-last relaxation and angular sort.
    #[allow(clippy::too_many_arguments)]
    fn pack_2d_safe_box(
        safe_box: SafeBox,
        ox: f64,
        oy: f64,
        orb_edge: OrbEdge,
        strict_orb: f64,
        min_orb_dist: f64,
        min_pair_dist: f64,
        d: f64,
        count: usize,
    ) -> Vec<(f32, f32)> {
        let sx = safe_box.width() as f64;
        let sy = safe_box.height() as f64;
        let thresh = min_pair_dist * 1.25;
        let nx = if sx < 1e-3 {
            1
        } else if sx < thresh {
            9
        } else {
            21
        };
        let ny = if sy < 1e-3 {
            1
        } else if sy < thresh {
            9
        } else {
            21
        };

        let mut grid = Vec::with_capacity(nx * ny + 8);
        for iy in 0..ny {
            let fy = if ny == 1 {
                0.5
            } else {
                iy as f64 / (ny - 1) as f64
            };
            let y = (safe_box.min_y as f64 + sy * fy) as f32;
            for ix in 0..nx {
                let fx = if nx == 1 {
                    0.5
                } else {
                    ix as f64 / (nx - 1) as f64
                };
                let x = (safe_box.min_x as f64 + sx * fx) as f32;
                grid.push(safe_box.clamp(x, y));
            }
        }

        // Append 8 orb-tangency axis anchors so narrow boxes capture exact orb-boundary slots.
        for rad in [min_orb_dist, strict_orb] {
            grid.push(safe_box.clamp(ox as f32, (oy - rad) as f32));
            grid.push(safe_box.clamp(ox as f32, (oy + rad) as f32));
            grid.push(safe_box.clamp((ox - rad) as f32, oy as f32));
            grid.push(safe_box.clamp((ox + rad) as f32, oy as f32));
        }

        let select_and_relax =
            |pool: &[(f32, f32)], relax_orb: f64, relax_pair: f64| -> Vec<(f32, f32)> {
                let mut chosen = Vec::with_capacity(count);
                if pool.is_empty() || count == 0 {
                    return chosen;
                }
                let mut best_idx = 0usize;
                let mut best_d2 = -1.0_f64;
                for (idx, &(px, py)) in pool.iter().enumerate() {
                    let dx = px as f64 - ox;
                    let dy = py as f64 - oy;
                    let d2 = dx * dx + dy * dy;
                    if d2 > best_d2 {
                        best_d2 = d2;
                        best_idx = idx;
                    }
                }
                chosen.push(pool[best_idx]);

                while chosen.len() < count {
                    let mut next_idx = 0usize;
                    let mut next_min_d2 = -1.0_f64;
                    for (idx, &(px, py)) in pool.iter().enumerate() {
                        let mut min_d2 = f64::INFINITY;
                        for &(cx, cy) in &chosen {
                            let dx = px as f64 - cx as f64;
                            let dy = py as f64 - cy as f64;
                            min_d2 = min_d2.min(dx * dx + dy * dy);
                        }
                        if min_d2 > next_min_d2 {
                            next_min_d2 = min_d2;
                            next_idx = idx;
                        }
                    }
                    chosen.push(pool[next_idx]);
                }

                Self::relax_positions(
                    &mut chosen,
                    safe_box,
                    ox,
                    oy,
                    relax_orb,
                    relax_pair,
                    orb_edge,
                );
                chosen
            };

        let pref_orb = strict_orb + 8.0;
        let mut final_coords: Option<Vec<(f32, f32)>> = None;
        for (filter_orb, relax_orb, relax_pair, accept_orb, accept_pair) in [
            (pref_orb, pref_orb, min_pair_dist, pref_orb, d),
            (pref_orb, pref_orb, d, pref_orb, d),
            (min_orb_dist, min_orb_dist, min_pair_dist, strict_orb, d),
            (strict_orb, strict_orb, d, strict_orb, d),
        ] {
            let pool: Vec<(f32, f32)> = grid
                .iter()
                .copied()
                .filter(|&(x, y)| (x as f64 - ox).hypot(y as f64 - oy) >= filter_orb - 1e-3)
                .collect();
            if pool.len() >= count {
                let cand = select_and_relax(&pool, relax_orb, relax_pair);
                if Self::has_no_overlap(&cand, ox, oy, accept_orb, accept_pair) {
                    final_coords = Some(cand);
                    break;
                }
            }
        }

        let mut coords =
            final_coords.unwrap_or_else(|| select_and_relax(&grid, min_orb_dist, min_pair_dist));
        coords.sort_by(|&(ax, ay), &(bx, by)| {
            let ang_a = match orb_edge {
                OrbEdge::Leading => (ay as f64 - oy).atan2(ax as f64 - ox),
                OrbEdge::Trailing => (ay as f64 - oy).atan2(ox - ax as f64),
            };
            let ang_b = match orb_edge {
                OrbEdge::Leading => (by as f64 - oy).atan2(bx as f64 - ox),
                OrbEdge::Trailing => (by as f64 - oy).atan2(ox - bx as f64),
            };
            ang_a.total_cmp(&ang_b)
        });
        coords
    }

    /// Compute safe-area-clamped, non-overlapping positions for all 6 [`RadialCommandAction`] targets.
    ///
    /// Guarantees every target has diameter `>= 44.0`, stays inside OS safe-area bounds + `edge_margin`
    /// when room exists (and falls back cleanly within `[0..width] x [0..height]` when safe areas are
    /// narrow or inverted), adapts arc span and radius smoothly in all 4 screen corners (or along a
    /// balanced horizontal/vertical strip when one safe axis is narrow or collapsed), widens Tier-1
    /// margins to Tier-2 (`margin = 0.0`, still outside cutouts) or 2D safe-box packing when needed,
    /// and avoids overlapping sibling targets or the Floating Phi Orb itself.
    pub fn clamp_radial_ring_positions(
        orb: &OrbPosition,
        viewport: &ViewportMetrics,
        ring_radius: f32,
        target_diameter: f32,
        edge_margin: f32,
    ) -> Vec<RadialRingTarget> {
        let d = if target_diameter.is_finite() {
            target_diameter.max(44.0)
        } else {
            Self::MIN_RADIAL_TARGET_DIAMETER
        };
        let tr = d * 0.5;
        let m = if edge_margin.is_finite() && edge_margin >= 0.0 {
            edge_margin
        } else {
            0.0
        };
        let sa = viewport.safe_area.sanitized();
        let w = if viewport.width.is_finite() && viewport.width > 0.0 {
            viewport.width
        } else {
            0.0
        };
        let h = if viewport.height.is_finite() && viewport.height > 0.0 {
            viewport.height
        } else {
            0.0
        };

        let (t1_min_x, t1_max_x, _) =
            Self::resolve_safe_axis_bounds(w, sa.leading, sa.trailing, tr, m);
        let (t1_min_y, t1_max_y, _) = Self::resolve_safe_axis_bounds(h, sa.top, sa.bottom, tr, m);
        let box_t1 = SafeBox {
            min_x: t1_min_x,
            max_x: t1_max_x,
            min_y: t1_min_y,
            max_y: t1_max_y,
        };

        let (t2_min_x, t2_max_x, _) =
            Self::resolve_safe_axis_bounds(w, sa.leading, sa.trailing, tr, 0.0);
        let (t2_min_y, t2_max_y, _) = Self::resolve_safe_axis_bounds(h, sa.top, sa.bottom, tr, 0.0);
        let box_t2 = SafeBox {
            min_x: t2_min_x,
            max_x: t2_max_x,
            min_y: t2_min_y,
            max_y: t2_max_y,
        };

        let orb_min_x = sa.leading;
        let orb_max_x = w - sa.trailing;
        let ox = if !orb.x.is_finite() || orb_max_x < orb_min_x {
            (w * 0.5).clamp(0.0, w)
        } else {
            orb.x.clamp(orb_min_x, orb_max_x).clamp(0.0, w)
        };
        let orb_min_y = sa.top;
        let orb_max_y = h - sa.bottom;
        let oy = if !orb.y.is_finite() || orb_max_y < orb_min_y {
            (h * 0.5).clamp(0.0, h)
        } else {
            orb.y.clamp(orb_min_y, orb_max_y).clamp(0.0, h)
        };

        let d64 = d as f64;
        let tr64 = d64 * 0.5;
        let ox64 = ox as f64;
        let oy64 = oy as f64;
        let orb_r64 = (Self::DEFAULT_ORB_DIAMETER as f64) * 0.5;
        let strict_orb64 = orb_r64 + tr64;
        let min_orb_dist64 = strict_orb64 + 4.0;
        let pref_orb64 = strict_orb64 + 8.0;
        let min_pair_dist64 = d64 + 2.0;
        let base_r64 = if ring_radius.is_finite() {
            (ring_radius as f64).max(d64 + 36.0)
        } else {
            Self::DEFAULT_RING_RADIUS as f64
        };

        let quarter_chord_r = min_pair_dist64 / (2.0 * (FRAC_PI_2 / 10.0).sin());
        let min_radial_span =
            (min_orb_dist64 * 3.0).max(quarter_chord_r + (orb_r64 - tr64).abs() + 4.0);
        let min_strip_span = min_orb_dist64 * 2.0 + min_pair_dist64;

        let sw1 = box_t1.width() as f64;
        let sh1 = box_t1.height() as f64;
        let use_horizontal_strip = sw1 > 0.0
            && (sh1 <= 0.0 || (sh1 < min_radial_span && sw1 > sh1 && sw1 >= min_strip_span));
        let use_vertical_strip = !use_horizontal_strip
            && sh1 > 0.0
            && (sw1 <= 0.0 || (sw1 < min_radial_span && sh1 > sw1 && sh1 >= min_strip_span));

        let count = RadialCommandAction::ALL.len();
        let mut best_coords: Option<Vec<(f32, f32)>> = None;
        let mut best_score = f64::NEG_INFINITY;
        let mut best_orb_gap = f64::NEG_INFINITY;
        let mut fallback_strict_t1: Option<Vec<(f32, f32)>> = None;

        let mut evaluate = |cand: Vec<(f32, f32)>,
                            prefer_orb: bool,
                            strict_t1_slot: &mut Option<Vec<(f32, f32)>>|
         -> Option<Vec<(f32, f32)>> {
            if prefer_orb {
                if Self::has_no_overlap(&cand, ox64, oy64, pref_orb64, d64) {
                    return Some(cand);
                }
                if Self::has_no_overlap(&cand, ox64, oy64, strict_orb64, d64) {
                    if strict_t1_slot.is_none() {
                        *strict_t1_slot = Some(cand);
                    }
                    return None;
                }
            } else if Self::has_no_overlap(&cand, ox64, oy64, strict_orb64, d64) {
                return Some(cand);
            }
            let score = Self::layout_clearance_score(&cand, ox64, oy64, strict_orb64, d64);
            let orb_gap = Self::layout_orb_min_gap(&cand, ox64, oy64, strict_orb64);
            if best_coords.is_none()
                || score > best_score + 1e-6
                || ((score - best_score).abs() <= 1e-6 && orb_gap > best_orb_gap)
            {
                best_score = score;
                best_orb_gap = orb_gap;
                best_coords = Some(cand);
            }
            None
        };

        let run_strip_h = |sb: SafeBox, orb_dist: f64, pair_dist: f64| -> Vec<(f32, f32)> {
            let orb_dist_f32 = orb_dist.min((f32::MAX as f64) * 0.25) as f32;
            let pair_dist_f32 = pair_dist.min((f32::MAX as f64) * 0.25) as f32;
            let mut pts = Self::strip_h_candidates(sb, ox, oy, orb_dist_f32, pair_dist_f32, count);
            Self::relax_positions(&mut pts, sb, ox64, oy64, orb_dist, pair_dist, orb.edge);
            pts
        };
        let run_strip_v = |sb: SafeBox, orb_dist: f64, pair_dist: f64| -> Vec<(f32, f32)> {
            let orb_dist_f32 = orb_dist.min((f32::MAX as f64) * 0.25) as f32;
            let pair_dist_f32 = pair_dist.min((f32::MAX as f64) * 0.25) as f32;
            let mut pts = Self::strip_v_candidates(sb, ox, oy, orb_dist_f32, pair_dist_f32, count);
            Self::relax_positions(&mut pts, sb, ox64, oy64, orb_dist, pair_dist, orb.edge);
            pts
        };
        let run_radial = |sb: SafeBox| -> Vec<(f32, f32)> {
            let mut pts = Self::radial_2d_candidates(
                sb, ox64, oy64, orb.edge, base_r64, d64, tr64, orb_r64, count,
            );
            Self::relax_positions(
                &mut pts,
                sb,
                ox64,
                oy64,
                min_orb_dist64,
                min_pair_dist64,
                orb.edge,
            );
            pts
        };

        // 1. Primary in box_t1 + relax_positions (trying higher pref_orb on strips first,
        //    then standard min_orb_dist/min_pair_dist, then strict_orb/d).
        let mut resolved = if use_horizontal_strip {
            evaluate(
                run_strip_h(box_t1, pref_orb64, min_pair_dist64),
                true,
                &mut fallback_strict_t1,
            )
            .or_else(|| {
                evaluate(
                    run_strip_h(box_t1, min_orb_dist64, min_pair_dist64),
                    true,
                    &mut fallback_strict_t1,
                )
            })
            .or_else(|| {
                evaluate(
                    run_strip_h(box_t1, strict_orb64, d64),
                    true,
                    &mut fallback_strict_t1,
                )
            })
        } else if use_vertical_strip {
            evaluate(
                run_strip_v(box_t1, pref_orb64, min_pair_dist64),
                true,
                &mut fallback_strict_t1,
            )
            .or_else(|| {
                evaluate(
                    run_strip_v(box_t1, min_orb_dist64, min_pair_dist64),
                    true,
                    &mut fallback_strict_t1,
                )
            })
            .or_else(|| {
                evaluate(
                    run_strip_v(box_t1, strict_orb64, d64),
                    true,
                    &mut fallback_strict_t1,
                )
            })
        } else {
            evaluate(run_radial(box_t1), true, &mut fallback_strict_t1)
        };

        // 2. If primary was radial_2d: alternate strip_v / strip_h in box_t1 + relax_positions.
        if resolved.is_none() && !use_horizontal_strip && !use_vertical_strip {
            let prefer_v = sh1 >= sw1;
            if prefer_v {
                if sh1 > 0.0 {
                    resolved = evaluate(
                        run_strip_v(box_t1, pref_orb64, min_pair_dist64),
                        true,
                        &mut fallback_strict_t1,
                    )
                    .or_else(|| {
                        evaluate(
                            run_strip_v(box_t1, min_orb_dist64, min_pair_dist64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    })
                    .or_else(|| {
                        evaluate(
                            run_strip_v(box_t1, strict_orb64, d64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    });
                }
                if resolved.is_none() && sw1 > 0.0 {
                    resolved = evaluate(
                        run_strip_h(box_t1, pref_orb64, min_pair_dist64),
                        true,
                        &mut fallback_strict_t1,
                    )
                    .or_else(|| {
                        evaluate(
                            run_strip_h(box_t1, min_orb_dist64, min_pair_dist64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    })
                    .or_else(|| {
                        evaluate(
                            run_strip_h(box_t1, strict_orb64, d64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    });
                }
            } else {
                if sw1 > 0.0 {
                    resolved = evaluate(
                        run_strip_h(box_t1, pref_orb64, min_pair_dist64),
                        true,
                        &mut fallback_strict_t1,
                    )
                    .or_else(|| {
                        evaluate(
                            run_strip_h(box_t1, min_orb_dist64, min_pair_dist64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    })
                    .or_else(|| {
                        evaluate(
                            run_strip_h(box_t1, strict_orb64, d64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    });
                }
                if resolved.is_none() && sh1 > 0.0 {
                    resolved = evaluate(
                        run_strip_v(box_t1, pref_orb64, min_pair_dist64),
                        true,
                        &mut fallback_strict_t1,
                    )
                    .or_else(|| {
                        evaluate(
                            run_strip_v(box_t1, min_orb_dist64, min_pair_dist64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    })
                    .or_else(|| {
                        evaluate(
                            run_strip_v(box_t1, strict_orb64, d64),
                            true,
                            &mut fallback_strict_t1,
                        )
                    });
                }
            }
        }

        // 3. pack_2d_safe_box(box_t1), falling back to any strict Tier-1 candidate if pack_2d
        //    did not upgrade orb clearance to pref_orb.
        if resolved.is_none() {
            let packed_t1 = Self::pack_2d_safe_box(
                box_t1,
                ox64,
                oy64,
                orb.edge,
                strict_orb64,
                min_orb_dist64,
                min_pair_dist64,
                d64,
                count,
            );
            resolved = evaluate(packed_t1, true, &mut fallback_strict_t1).or(fallback_strict_t1);
        }

        // 4 & 5. Half-Tier-2 boxes (narrower Tier-1 axis relaxed first) then Full-Tier-2 box.
        if resolved.is_none() {
            let mut unused_slot = None;
            let box_t2x_t1y = SafeBox {
                min_x: box_t2.min_x,
                max_x: box_t2.max_x,
                min_y: box_t1.min_y,
                max_y: box_t1.max_y,
            };
            let box_t1x_t2y = SafeBox {
                min_x: box_t1.min_x,
                max_x: box_t1.max_x,
                min_y: box_t2.min_y,
                max_y: box_t2.max_y,
            };
            let tier2_boxes = if sw1 <= sh1 {
                [box_t2x_t1y, box_t1x_t2y, box_t2]
            } else {
                [box_t1x_t2y, box_t2x_t1y, box_t2]
            };

            let mut seen = [box_t1, box_t1, box_t1, box_t1];
            let mut seen_len = 1usize;

            for cand_box in tier2_boxes {
                if seen[..seen_len].contains(&cand_box) {
                    continue;
                }
                seen[seen_len] = cand_box;
                seen_len += 1;

                let bw = cand_box.width();
                let bh = cand_box.height();
                if bh >= bw {
                    if bh > 0.0 {
                        resolved = evaluate(
                            run_strip_v(cand_box, pref_orb64, min_pair_dist64),
                            false,
                            &mut unused_slot,
                        )
                        .or_else(|| {
                            evaluate(
                                run_strip_v(cand_box, min_orb_dist64, min_pair_dist64),
                                false,
                                &mut unused_slot,
                            )
                        })
                        .or_else(|| {
                            evaluate(
                                run_strip_v(cand_box, strict_orb64, d64),
                                false,
                                &mut unused_slot,
                            )
                        });
                    }
                    if resolved.is_none() && bw > 0.0 {
                        resolved = evaluate(
                            run_strip_h(cand_box, pref_orb64, min_pair_dist64),
                            false,
                            &mut unused_slot,
                        )
                        .or_else(|| {
                            evaluate(
                                run_strip_h(cand_box, min_orb_dist64, min_pair_dist64),
                                false,
                                &mut unused_slot,
                            )
                        })
                        .or_else(|| {
                            evaluate(
                                run_strip_h(cand_box, strict_orb64, d64),
                                false,
                                &mut unused_slot,
                            )
                        });
                    }
                } else {
                    if bw > 0.0 {
                        resolved = evaluate(
                            run_strip_h(cand_box, pref_orb64, min_pair_dist64),
                            false,
                            &mut unused_slot,
                        )
                        .or_else(|| {
                            evaluate(
                                run_strip_h(cand_box, min_orb_dist64, min_pair_dist64),
                                false,
                                &mut unused_slot,
                            )
                        })
                        .or_else(|| {
                            evaluate(
                                run_strip_h(cand_box, strict_orb64, d64),
                                false,
                                &mut unused_slot,
                            )
                        });
                    }
                    if resolved.is_none() && bh > 0.0 {
                        resolved = evaluate(
                            run_strip_v(cand_box, pref_orb64, min_pair_dist64),
                            false,
                            &mut unused_slot,
                        )
                        .or_else(|| {
                            evaluate(
                                run_strip_v(cand_box, min_orb_dist64, min_pair_dist64),
                                false,
                                &mut unused_slot,
                            )
                        })
                        .or_else(|| {
                            evaluate(
                                run_strip_v(cand_box, strict_orb64, d64),
                                false,
                                &mut unused_slot,
                            )
                        });
                    }
                }
                if resolved.is_some() {
                    break;
                }
                resolved = evaluate(
                    Self::pack_2d_safe_box(
                        cand_box,
                        ox64,
                        oy64,
                        orb.edge,
                        strict_orb64,
                        min_orb_dist64,
                        min_pair_dist64,
                        d64,
                        count,
                    ),
                    false,
                    &mut unused_slot,
                );
                if resolved.is_some() {
                    break;
                }
            }
        }

        // 6. Best-effort fallback when viewport is physically impossible.
        let coords = resolved
            .or(best_coords)
            .unwrap_or_else(|| vec![(ox, oy); count]);

        RadialCommandAction::ALL
            .iter()
            .enumerate()
            .map(|(i, &action)| {
                let (x, y) = coords[i];
                let raw_angle = (y - oy).atan2(x - ox);
                let angle_radians = if raw_angle.is_finite() {
                    raw_angle
                } else {
                    0.0
                };
                RadialRingTarget {
                    action,
                    angle_radians,
                    x,
                    y,
                    diameter: d,
                }
            })
            .collect()
    }

    /// Return the resolved finite angle (in radians) from `orb` to each of the 6 clamped radial targets.
    pub fn clamp_radial_ring_angles(
        orb: &OrbPosition,
        viewport: &ViewportMetrics,
        ring_radius: f32,
        target_diameter: f32,
        edge_margin: f32,
    ) -> [f32; 6] {
        let targets = Self::clamp_radial_ring_positions(
            orb,
            viewport,
            ring_radius,
            target_diameter,
            edge_margin,
        );
        [
            targets[0].angle_radians,
            targets[1].angle_radians,
            targets[2].angle_radians,
            targets[3].angle_radians,
            targets[4].angle_radians,
            targets[5].angle_radians,
        ]
    }
}

/// Snap a raw `(raw_x, raw_y)` coordinate to the nearest safe vertical edge (`Leading` or `Trailing`),
/// falling back cleanly within `[0..width] x [0..height]` when safe areas are narrow or inverted.
pub fn snap_to_safe_edge(
    raw_x: f32,
    raw_y: f32,
    viewport: &ViewportMetrics,
    orb_diameter: f32,
    edge_margin: f32,
) -> OrbPosition {
    OrbSnapGeometry::snap_to_safe_edge(raw_x, raw_y, viewport, orb_diameter, edge_margin)
}

/// Compute safe-area-clamped, non-overlapping [`RadialRingTarget`] coordinates for all 6 actions,
/// falling back cleanly within `[0..width] x [0..height]` on narrow or inverted safe areas.
pub fn clamp_radial_ring_positions(
    orb: &OrbPosition,
    viewport: &ViewportMetrics,
    ring_radius: f32,
    target_diameter: f32,
    edge_margin: f32,
) -> Vec<RadialRingTarget> {
    OrbSnapGeometry::clamp_radial_ring_positions(
        orb,
        viewport,
        ring_radius,
        target_diameter,
        edge_margin,
    )
}

/// Compute resolved finite radians from `orb` to each of the 6 safe-area-clamped radial targets.
pub fn clamp_radial_ring_angles(
    orb: &OrbPosition,
    viewport: &ViewportMetrics,
    ring_radius: f32,
    target_diameter: f32,
    edge_margin: f32,
) -> [f32; 6] {
    OrbSnapGeometry::clamp_radial_ring_angles(
        orb,
        viewport,
        ring_radius,
        target_diameter,
        edge_margin,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone_compact_ios() -> ViewportMetrics {
        ViewportMetrics {
            width: 375.0,
            height: 812.0,
            safe_area: SafeAreaInsets {
                top: 59.0,
                bottom: 34.0,
                leading: 0.0,
                trailing: 0.0,
            },
        }
    }

    fn phone_compact_android() -> ViewportMetrics {
        ViewportMetrics {
            width: 360.0,
            height: 760.0,
            safe_area: SafeAreaInsets {
                top: 32.0,
                bottom: 24.0,
                leading: 0.0,
                trailing: 0.0,
            },
        }
    }

    fn phone_flagship() -> ViewportMetrics {
        ViewportMetrics {
            width: 402.0,
            height: 874.0,
            safe_area: SafeAreaInsets {
                top: 62.0,
                bottom: 34.0,
                leading: 0.0,
                trailing: 0.0,
            },
        }
    }

    fn foldable_unfolded() -> ViewportMetrics {
        ViewportMetrics {
            width: 680.0,
            height: 820.0,
            safe_area: SafeAreaInsets {
                top: 24.0,
                bottom: 20.0,
                leading: 0.0,
                trailing: 0.0,
            },
        }
    }

    fn tablet_ipad() -> ViewportMetrics {
        ViewportMetrics {
            width: 1024.0,
            height: 1366.0,
            safe_area: SafeAreaInsets {
                top: 24.0,
                bottom: 20.0,
                leading: 0.0,
                trailing: 0.0,
            },
        }
    }

    #[test]
    fn viewport_class_boundaries_and_safe_content_dimensions() {
        assert_eq!(ViewportClass::from_width(f32::NAN), ViewportClass::Compact);
        assert_eq!(ViewportClass::from_width(360.0), ViewportClass::Compact);
        assert_eq!(ViewportClass::from_width(389.9), ViewportClass::Compact);
        assert_eq!(ViewportClass::from_width(390.0), ViewportClass::Flagship);
        assert_eq!(ViewportClass::from_width(599.9), ViewportClass::Flagship);
        assert_eq!(ViewportClass::from_width(600.0), ViewportClass::Foldable);
        assert_eq!(ViewportClass::from_width(839.9), ViewportClass::Foldable);
        assert_eq!(ViewportClass::from_width(840.0), ViewportClass::Tablet);
        assert_eq!(ViewportClass::from_width(1366.0), ViewportClass::Tablet);

        let vp = ViewportMetrics {
            width: 402.0,
            height: 874.0,
            safe_area: SafeAreaInsets {
                top: 62.0,
                bottom: 34.0,
                leading: -10.0,
                trailing: f32::NAN,
            },
        };
        assert_eq!(vp.viewport_class(), ViewportClass::Flagship);
        assert_eq!(vp.safe_content_width(), 402.0);
        assert_eq!(vp.safe_content_height(), 778.0);
    }

    #[test]
    fn responsive_columns_and_spans_support_integer_partial_and_full_json() {
        let shorthand: ResponsiveColumns = serde_json::from_str("3").unwrap();
        assert_eq!(shorthand, ResponsiveColumns::fixed(3));

        let clamped_shorthand: ResponsiveColumns = serde_json::from_str("99").unwrap();
        assert_eq!(clamped_shorthand, ResponsiveColumns::fixed(12));

        let partial: ResponsiveColumns =
            serde_json::from_str(r#"{"compact": 1, "tablet": 6}"#).unwrap();
        assert_eq!(
            partial,
            ResponsiveColumns {
                compact: 1,
                flagship: 2,
                foldable: 3,
                tablet: 6,
            }
        );

        let full: ResponsiveColumns =
            serde_json::from_str(r#"{"compact":0,"flagship":2,"foldable":3,"tablet":15}"#).unwrap();
        assert_eq!(full.for_class(ViewportClass::Compact), 1);
        assert_eq!(full.for_class(ViewportClass::Tablet), 12);

        let span_short: ResponsiveSpan = serde_json::from_str("2").unwrap();
        assert_eq!(span_short, ResponsiveSpan::fixed(2));

        let span_partial: ResponsiveSpan =
            serde_json::from_str(r#"{"compact": 1, "foldable": 3}"#).unwrap();
        assert_eq!(
            span_partial,
            ResponsiveSpan {
                compact: 1,
                flagship: 1,
                foldable: 3,
                tablet: 3,
            }
        );
    }

    #[test]
    fn resolve_grid_columns_and_node_span_respect_min_item_width_and_clamping() {
        let cols = ResponsiveColumns {
            compact: 2,
            flagship: 2,
            foldable: 3,
            tablet: 4,
        };
        // On 360dp compact with 32dp padding, avail=328dp; min_item_width=180dp fits only 1 column.
        assert_eq!(
            resolve_grid_columns(
                Some(&cols),
                Some(180.0),
                12.0,
                &phone_compact_android(),
                32.0
            ),
            1
        );
        // On 402pt flagship with 32pt padding, avail=370pt; min_item_width=170pt fits 2 columns.
        assert_eq!(
            resolve_grid_columns(Some(&cols), Some(170.0), 12.0, &phone_flagship(), 32.0),
            2
        );
        // On 1024pt tablet with 48pt padding, avail=976pt; min_item_width=170pt fits 4 columns.
        assert_eq!(
            resolve_grid_columns(Some(&cols), Some(170.0), 12.0, &tablet_ipad(), 48.0),
            4
        );

        let span = ResponsiveSpan {
            compact: 4,
            flagship: 2,
            foldable: 3,
            tablet: 2,
        };
        assert_eq!(resolve_node_span(Some(&span), ViewportClass::Compact, 1), 1);
        assert_eq!(
            resolve_node_span(Some(&span), ViewportClass::Flagship, 2),
            2
        );
        assert_eq!(resolve_node_span(Some(&span), ViewportClass::Tablet, 4), 2);
    }

    #[test]
    fn app_layout_templates_cover_all_six_presets_across_viewports() {
        assert_eq!(AppLayoutTemplate::ALL.len(), 6);
        let expected = [
            ("dashboard_grid", 4),
            ("master_detail_split", 2),
            ("focus_stage", 2),
            ("tracker_log", 3),
            ("feed_journal", 2),
            ("hardware_console", 4),
        ];
        for (tpl, (wire, tablet_cols)) in AppLayoutTemplate::ALL.iter().zip(expected.iter()) {
            assert_eq!(tpl.wire_name(), *wire);
            let roundtrip: AppLayoutTemplate =
                serde_json::from_str(&format!("\"{wire}\"")).unwrap();
            assert_eq!(roundtrip, *tpl);

            let spec_compact = tpl.resolve_spec(ViewportClass::Compact);
            let spec_tablet = tpl.resolve_spec(ViewportClass::Tablet);
            assert_eq!(spec_compact.resolved_columns, 1);
            assert_eq!(spec_tablet.resolved_columns, *tablet_cols);
        }
        assert_eq!(
            AppLayoutTemplate::MasterDetailSplit
                .resolve_spec(ViewportClass::Compact)
                .split_detail_ratio,
            None
        );
        assert!(AppLayoutTemplate::MasterDetailSplit
            .resolve_spec(ViewportClass::Tablet)
            .split_detail_ratio
            .is_some());
    }

    #[test]
    fn orb_activity_state_transitions_and_edge_tuck_behave_deterministically() {
        let mut state = OrbActivityState::Active;
        state = state.on_idle_dim();
        assert_eq!(state, OrbActivityState::AutoDimmed);
        state = state.on_idle_tuck();
        assert_eq!(state, OrbActivityState::EdgeTucked);
        state = state.on_wake();
        assert_eq!(state, OrbActivityState::Active);
        state = state.on_toggle_ring();
        assert_eq!(state, OrbActivityState::RingOpen);
        // Idle dim/tuck must not collapse an open ring.
        assert_eq!(state.on_idle_dim(), OrbActivityState::RingOpen);
        assert_eq!(state.on_idle_tuck(), OrbActivityState::RingOpen);
        state = state.on_action_selected();
        assert_eq!(state, OrbActivityState::Active);

        let vp = phone_compact_ios();
        let leading = snap_to_safe_edge(10.0, 400.0, &vp, 56.0, 12.0);
        assert_eq!(leading.edge, OrbEdge::Leading);
        assert_eq!(leading.x, 40.0);
        let tucked_l = OrbSnapGeometry::tucked_center_x(&leading, 56.0, &vp, 12.0);
        assert!(tucked_l < leading.x);
        assert!(tucked_l + 28.0 >= 28.0);

        let trailing = snap_to_safe_edge(360.0, 400.0, &vp, 56.0, 12.0);
        assert_eq!(trailing.edge, OrbEdge::Trailing);
        assert_eq!(trailing.x, 375.0 - 12.0 - 28.0);
        let tucked_r = OrbSnapGeometry::tucked_center_x(&trailing, 56.0, &vp, 12.0);
        assert!(tucked_r > trailing.x);
        assert!(vp.width - (tucked_r - 28.0) >= 28.0);
    }

    #[test]
    fn radial_ring_geometry_stays_inside_safe_area_and_non_overlapping_in_all_four_corners() {
        assert_eq!(RadialCommandAction::ALL.len(), 6);
        let viewports = [
            phone_compact_android(),
            phone_compact_ios(),
            phone_flagship(),
            foldable_unfolded(),
            tablet_ipad(),
        ];

        for vp in &viewports {
            let sa = vp.safe_area.sanitized();
            let orb_d = OrbSnapGeometry::DEFAULT_ORB_DIAMETER;
            let orb_r = orb_d * 0.5;
            let margin = OrbSnapGeometry::DEFAULT_EDGE_MARGIN;
            let corners = [
                (0.0, 0.0),             // top-leading
                (vp.width, 0.0),        // top-trailing
                (0.0, vp.height),       // bottom-leading
                (vp.width, vp.height),  // bottom-trailing
                (0.0, vp.height * 0.5), // mid-leading
                (vp.width, vp.height * 0.5),
            ];

            for &(rx, ry) in &corners {
                let orb = snap_to_safe_edge(rx, ry, vp, orb_d, margin);
                assert!(
                    orb.x - orb_r >= sa.leading + margin - 0.01
                        && orb.x + orb_r <= vp.width - sa.trailing - margin + 0.01
                        && orb.y - orb_r >= sa.top + margin - 0.01
                        && orb.y + orb_r <= vp.height - sa.bottom - margin + 0.01,
                    "orb out of safe bounds at ({rx},{ry}) on {}x{}: {orb:?}",
                    vp.width,
                    vp.height
                );

                let targets = clamp_radial_ring_positions(
                    &orb,
                    vp,
                    OrbSnapGeometry::DEFAULT_RING_RADIUS,
                    OrbSnapGeometry::MIN_RADIAL_TARGET_DIAMETER,
                    margin,
                );
                assert_eq!(targets.len(), 6);
                let angles = clamp_radial_ring_angles(
                    &orb,
                    vp,
                    OrbSnapGeometry::DEFAULT_RING_RADIUS,
                    OrbSnapGeometry::MIN_RADIAL_TARGET_DIAMETER,
                    margin,
                );
                assert_eq!(angles.len(), 6);

                for (i, t) in targets.iter().enumerate() {
                    assert!(t.diameter >= 44.0);
                    let tr = t.diameter * 0.5;
                    assert!(
                        t.x - tr >= sa.leading + margin - 0.01
                            && t.x + tr <= vp.width - sa.trailing - margin + 0.01
                            && t.y - tr >= sa.top + margin - 0.01
                            && t.y + tr <= vp.height - sa.bottom - margin + 0.01,
                        "target {:?} clipped on {}x{} corner ({rx},{ry}): {t:?}",
                        t.action,
                        vp.width,
                        vp.height
                    );
                    let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                    assert!(
                        orb_dist >= orb_r + tr - 0.5,
                        "target {:?} overlaps orb on {}x{} corner ({rx},{ry}): dist={orb_dist}",
                        t.action,
                        vp.width,
                        vp.height
                    );
                    for other in targets.iter().skip(i + 1) {
                        let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                        assert!(
                            pair_dist >= t.diameter - 0.5,
                            "targets {:?} and {:?} overlap on {}x{} corner ({rx},{ry}): dist={pair_dist}",
                            t.action,
                            other.action,
                            vp.width,
                            vp.height
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn degenerate_viewport_with_oversized_safe_area_never_panics() {
        let vp = ViewportMetrics {
            width: 40.0,
            height: 50.0,
            safe_area: SafeAreaInsets {
                top: 40.0,
                bottom: 30.0,
                leading: 35.0,
                trailing: 25.0,
            },
        };
        let orb = OrbPosition {
            x: 10.0,
            y: 10.0,
            edge: OrbEdge::Leading,
        };
        let targets = clamp_radial_ring_positions(
            &orb,
            &vp,
            OrbSnapGeometry::DEFAULT_RING_RADIUS,
            OrbSnapGeometry::MIN_RADIAL_TARGET_DIAMETER,
            OrbSnapGeometry::DEFAULT_EDGE_MARGIN,
        );
        assert_eq!(targets.len(), 6);
        for t in &targets {
            assert!(t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite());
            assert!((0.0..=40.0).contains(&t.x) && (0.0..=50.0).contains(&t.y));
        }

        let snapped = snap_to_safe_edge(10.0, 10.0, &vp, 56.0, 12.0);
        assert_eq!(snapped.x, 20.0);
        assert_eq!(snapped.y, 25.0);
        assert_eq!(
            OrbSnapGeometry::tucked_center_x(&snapped, 56.0, &vp, 12.0),
            20.0
        );
    }

    #[test]
    fn pathological_80x90_safe_area_falls_back_to_viewport_midpoint() {
        let vp = ViewportMetrics {
            width: 80.0,
            height: 90.0,
            safe_area: SafeAreaInsets {
                top: 60.0,
                bottom: 50.0,
                leading: 50.0,
                trailing: 40.0,
            },
        };
        let orb = snap_to_safe_edge(25.0, 30.0, &vp, 56.0, 12.0);
        assert_eq!(orb.x, 40.0);
        assert_eq!(orb.y, 45.0);
        assert_eq!(orb.edge, OrbEdge::Leading);

        let tucked_l = OrbSnapGeometry::tucked_center_x(&orb, 56.0, &vp, 12.0);
        let orb_r = OrbPosition {
            x: 40.0,
            y: 45.0,
            edge: OrbEdge::Trailing,
        };
        let tucked_r = OrbSnapGeometry::tucked_center_x(&orb_r, 56.0, &vp, 12.0);
        assert_eq!(tucked_l, 40.0);
        assert_eq!(tucked_r, 40.0);

        let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
        assert_eq!(targets.len(), 6);
        for t in &targets {
            assert!(t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite());
            assert_eq!(t.x, 40.0);
            assert_eq!(t.y, 45.0);
        }
        let angles = clamp_radial_ring_angles(&orb, &vp, 112.0, 48.0, 12.0);
        for a in angles {
            assert!(a.is_finite());
            assert_eq!(a, 0.0);
        }
    }

    #[test]
    fn narrow_safe_width_120x800_centers_horizontally_and_clamps_vertically() {
        let vp = ViewportMetrics {
            width: 120.0,
            height: 800.0,
            safe_area: SafeAreaInsets {
                top: 40.0,
                bottom: 30.0,
                leading: 50.0,
                trailing: 40.0,
            },
        };
        let orb = snap_to_safe_edge(30.0, 200.0, &vp, 56.0, 12.0);
        assert_eq!(orb.x, 60.0);
        assert!((80.0..=730.0).contains(&orb.y));
        assert_eq!(
            OrbSnapGeometry::tucked_center_x(&orb, 56.0, &vp, 12.0),
            60.0
        );
        let orb_trailing = OrbPosition {
            edge: OrbEdge::Trailing,
            ..orb
        };
        assert_eq!(
            OrbSnapGeometry::tucked_center_x(&orb_trailing, 56.0, &vp, 12.0),
            60.0
        );

        let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
        assert_eq!(targets.len(), 6);
        for (i, t) in targets.iter().enumerate() {
            assert!(t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite());
            assert_eq!(t.x, 60.0);
            assert!((76.0..=734.0).contains(&t.y));
            let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
            assert!(orb_dist >= 28.0 + 24.0 - 0.5, "orb overlap: {orb_dist}");
            for other in targets.iter().skip(i + 1) {
                let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                assert!(pair_dist >= t.diameter - 0.5, "pair overlap: {pair_dist}");
            }
        }
    }

    #[test]
    fn narrow_safe_height_800x120_centers_vertically_and_spreads_horizontally() {
        let vp = ViewportMetrics {
            width: 800.0,
            height: 120.0,
            safe_area: SafeAreaInsets {
                top: 50.0,
                bottom: 40.0,
                leading: 0.0,
                trailing: 0.0,
            },
        };
        for raw_x in [20.0_f32, 780.0_f32] {
            let orb = snap_to_safe_edge(raw_x, 10.0, &vp, 56.0, 12.0);
            assert_eq!(orb.y, 60.0);
            let expected_x = if raw_x < 400.0 { 40.0 } else { 760.0 };
            assert_eq!(orb.x, expected_x);

            let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
            assert_eq!(targets.len(), 6);
            for (i, t) in targets.iter().enumerate() {
                assert!(t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite());
                assert_eq!(t.y, 60.0);
                assert!((36.0..=764.0).contains(&t.x));
                let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                assert!(orb_dist >= 28.0 + 24.0 - 0.5, "orb overlap: {orb_dist}");
                for other in targets.iter().skip(i + 1) {
                    let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                    assert!(pair_dist >= t.diameter - 0.5, "pair overlap: {pair_dist}");
                }
            }
        }
    }

    #[test]
    fn zero_viewport_0x0_and_non_finite_inputs_stay_within_bounds() {
        let zero_vp = ViewportMetrics {
            width: 0.0,
            height: 0.0,
            safe_area: SafeAreaInsets {
                top: 10.0,
                bottom: 20.0,
                leading: 30.0,
                trailing: 40.0,
            },
        };
        let zero_orb = snap_to_safe_edge(10.0, 10.0, &zero_vp, 56.0, 12.0);
        assert_eq!(zero_orb.x, 0.0);
        assert_eq!(zero_orb.y, 0.0);
        assert_eq!(
            OrbSnapGeometry::tucked_center_x(&zero_orb, 56.0, &zero_vp, 12.0),
            0.0
        );
        let zero_targets = clamp_radial_ring_positions(&zero_orb, &zero_vp, 112.0, 48.0, 12.0);
        assert_eq!(zero_targets.len(), 6);
        for t in &zero_targets {
            assert_eq!(t.x, 0.0);
            assert_eq!(t.y, 0.0);
            assert!(t.angle_radians.is_finite());
        }
        for a in clamp_radial_ring_angles(&zero_orb, &zero_vp, 112.0, 48.0, 12.0) {
            assert!(a.is_finite());
        }

        let vp = phone_flagship();
        let nan_orb = snap_to_safe_edge(f32::NAN, f32::INFINITY, &vp, f32::NAN, f32::NEG_INFINITY);
        assert!(nan_orb.x.is_finite() && nan_orb.y.is_finite());
        assert!((0.0..=vp.width).contains(&nan_orb.x) && (0.0..=vp.height).contains(&nan_orb.y));

        let bad_pos = OrbPosition {
            x: f32::INFINITY,
            y: f32::NEG_INFINITY,
            edge: OrbEdge::Leading,
        };
        let tucked_inf = OrbSnapGeometry::tucked_center_x(&bad_pos, 56.0, &vp, 12.0);
        assert!(tucked_inf.is_finite() && (0.0..=vp.width).contains(&tucked_inf));
        let bad_targets =
            clamp_radial_ring_positions(&bad_pos, &vp, f32::NAN, f32::INFINITY, f32::NAN);
        assert_eq!(bad_targets.len(), 6);
        for t in &bad_targets {
            assert!(t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite());
            assert!((0.0..=vp.width).contains(&t.x) && (0.0..=vp.height).contains(&t.y));
        }
    }

    #[test]
    fn tight_safe_area_without_margin_room_stays_clear_of_cutouts() {
        // safe_w = 190 - 120 = 70 >= 56, but with margin=12 raw_min_x=160 > raw_max_x=150.
        let vp = ViewportMetrics {
            width: 190.0,
            height: 400.0,
            safe_area: SafeAreaInsets {
                top: 0.0,
                bottom: 0.0,
                leading: 120.0,
                trailing: 0.0,
            },
        };
        let orb_l = snap_to_safe_edge(0.0, 200.0, &vp, 56.0, 12.0);
        assert_eq!(orb_l.edge, OrbEdge::Leading);
        assert_eq!(orb_l.x, 148.0);
        assert!(orb_l.x - 28.0 >= 120.0 - 1e-3);

        let orb_r = snap_to_safe_edge(190.0, 200.0, &vp, 56.0, 12.0);
        assert_eq!(orb_r.edge, OrbEdge::Trailing);
        assert_eq!(orb_r.x, 162.0);
        assert!(orb_r.x + 28.0 <= 190.0 + 1e-3);

        for ry in [0.0_f32, 90.0, 121.0, 174.0, 200.0, 400.0] {
            for rx in [0.0_f32, 190.0] {
                let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
                assert_eq!(targets.len(), 6);
                for (i, t) in targets.iter().enumerate() {
                    let tr = t.diameter * 0.5;
                    assert!(t.x - tr >= 120.0 - 0.01 && t.x + tr <= 190.0 + 0.01);
                    assert!(t.y - tr >= 12.0 - 0.01 && t.y + tr <= 400.0 - 12.0 + 0.01);
                    let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                    assert!(
                        orb_dist >= 28.0 + tr - 0.5,
                        "190x400 orb overlap at ({rx},{ry}): {orb_dist}"
                    );
                    for other in targets.iter().skip(i + 1) {
                        let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                        assert!(
                            pair_dist >= t.diameter - 0.5,
                            "190x400 pair overlap at ({rx},{ry}): {pair_dist}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn tier2_narrow_safe_bands_120x800_and_800x120_stay_clear_and_non_overlapping() {
        let vp_vert = ViewportMetrics {
            width: 120.0,
            height: 800.0,
            safe_area: SafeAreaInsets {
                top: 40.0,
                bottom: 30.0,
                leading: 30.0,
                trailing: 30.0,
            },
        };
        for ry in [0.0_f32, 80.0, 400.0, 800.0] {
            for rx in [0.0_f32, 120.0] {
                let orb = snap_to_safe_edge(rx, ry, &vp_vert, 56.0, 12.0);
                let targets = clamp_radial_ring_positions(&orb, &vp_vert, 112.0, 48.0, 12.0);
                assert_eq!(targets.len(), 6);
                for (i, t) in targets.iter().enumerate() {
                    let tr = t.diameter * 0.5;
                    assert!(t.x - tr >= 30.0 - 0.01 && t.x + tr <= 90.0 + 0.01);
                    assert!(t.y - tr >= 52.0 - 0.01 && t.y + tr <= 758.0 + 0.01);
                    let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                    assert!(
                        orb_dist >= 28.0 + tr - 0.5,
                        "120x800 orb overlap: {orb_dist}"
                    );
                    for other in targets.iter().skip(i + 1) {
                        let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                        assert!(
                            pair_dist >= t.diameter - 0.5,
                            "120x800 pair overlap: {pair_dist}"
                        );
                    }
                }
            }
        }

        let vp_horiz = ViewportMetrics {
            width: 800.0,
            height: 120.0,
            safe_area: SafeAreaInsets {
                top: 30.0,
                bottom: 30.0,
                leading: 0.0,
                trailing: 0.0,
            },
        };
        for rx in [0.0_f32, 200.0, 400.0, 800.0] {
            for ry in [0.0_f32, 120.0] {
                let orb = snap_to_safe_edge(rx, ry, &vp_horiz, 56.0, 12.0);
                let targets = clamp_radial_ring_positions(&orb, &vp_horiz, 112.0, 48.0, 12.0);
                assert_eq!(targets.len(), 6);
                for (i, t) in targets.iter().enumerate() {
                    let tr = t.diameter * 0.5;
                    assert!(t.x - tr >= 12.0 - 0.01 && t.x + tr <= 788.0 + 0.01);
                    assert!(t.y - tr >= 30.0 - 0.01 && t.y + tr <= 90.0 + 0.01);
                    let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                    assert!(
                        orb_dist >= 28.0 + tr - 0.5,
                        "800x120 orb overlap: {orb_dist}"
                    );
                    for other in targets.iter().skip(i + 1) {
                        let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                        assert!(
                            pair_dist >= t.diameter - 0.5,
                            "800x120 pair overlap: {pair_dist}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_strip_sweeps_and_opposite_edge_horizontal_orbs_stay_non_overlapping() {
        // Vertical strip viewports (w = 80..=220, including 200x800).
        for w in [80_u16, 120, 160, 200, 220] {
            let vp = ViewportMetrics {
                width: f32::from(w),
                height: 800.0,
                safe_area: SafeAreaInsets {
                    top: 40.0,
                    bottom: 30.0,
                    leading: 0.0,
                    trailing: 0.0,
                },
            };
            for ry in [0.0_f32, 120.0, 400.0, 800.0] {
                for rx in [0.0_f32, f32::from(w)] {
                    let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                    let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
                    assert_eq!(targets.len(), 6);
                    for (i, t) in targets.iter().enumerate() {
                        let tr = t.diameter * 0.5;
                        assert!(t.x - tr >= 12.0 - 0.01 && t.x + tr <= f32::from(w) - 12.0 + 0.01);
                        assert!(t.y - tr >= 52.0 - 0.01 && t.y + tr <= 758.0 + 0.01);
                        let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                        assert!(
                            orb_dist >= 28.0 + tr - 0.5,
                            "{w}x800 orb overlap: {orb_dist}"
                        );
                        for other in targets.iter().skip(i + 1) {
                            let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                            assert!(
                                pair_dist >= t.diameter - 0.5,
                                "{w}x800 pair overlap: {pair_dist}"
                            );
                        }
                    }
                }
            }
        }

        // Horizontal strip viewports (h = 80..=220, including 800x200).
        for h in [80_u16, 120, 160, 200, 220] {
            let vp = ViewportMetrics {
                width: 800.0,
                height: f32::from(h),
                safe_area: SafeAreaInsets::default(),
            };
            for rx in [0.0_f32, 200.0, 400.0, 800.0] {
                for ry in [0.0_f32, f32::from(h)] {
                    let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                    let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
                    assert_eq!(targets.len(), 6);
                    for (i, t) in targets.iter().enumerate() {
                        let tr = t.diameter * 0.5;
                        assert!(t.x - tr >= 12.0 - 0.01 && t.x + tr <= 788.0 + 0.01);
                        assert!(t.y - tr >= 12.0 - 0.01 && t.y + tr <= f32::from(h) - 12.0 + 0.01);
                        let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                        assert!(
                            orb_dist >= 28.0 + tr - 0.5,
                            "800x{h} orb overlap: {orb_dist}"
                        );
                        for other in targets.iter().skip(i + 1) {
                            let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                            assert!(
                                pair_dist >= t.diameter - 0.5,
                                "800x{h} pair overlap: {pair_dist}"
                            );
                        }
                    }
                }
            }
        }

        // Bilateral horizontal balancing when orb sits near the opposite edge on 800x120.
        let vp_800x120 = ViewportMetrics {
            width: 800.0,
            height: 120.0,
            safe_area: SafeAreaInsets {
                top: 50.0,
                bottom: 40.0,
                leading: 0.0,
                trailing: 0.0,
            },
        };
        for orb in [
            OrbPosition {
                x: 100.0,
                y: 60.0,
                edge: OrbEdge::Trailing,
            },
            OrbPosition {
                x: 700.0,
                y: 60.0,
                edge: OrbEdge::Leading,
            },
            OrbPosition {
                x: 400.0,
                y: 60.0,
                edge: OrbEdge::Leading,
            },
        ] {
            let targets = clamp_radial_ring_positions(&orb, &vp_800x120, 112.0, 48.0, 12.0);
            assert_eq!(targets.len(), 6);
            for (i, t) in targets.iter().enumerate() {
                assert_eq!(t.y, 60.0);
                assert!((36.0..=764.0).contains(&t.x));
                let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                assert!(
                    orb_dist >= 28.0 + 24.0 - 0.5,
                    "bilateral orb overlap: {orb_dist}"
                );
                for other in targets.iter().skip(i + 1) {
                    let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                    assert!(
                        pair_dist >= t.diameter - 0.5,
                        "bilateral pair overlap: {pair_dist}"
                    );
                }
            }
        }

        // Verify compact 320x480 through tablet 1366x1024 retain 2D radial arc geometry (not collapsed to 1D).
        for (w, h, top, bottom) in [
            (320.0_f32, 480.0_f32, 20.0_f32, 16.0_f32),
            (360.0, 760.0, 32.0, 24.0),
            (375.0, 812.0, 59.0, 34.0),
            (402.0, 874.0, 62.0, 34.0),
            (680.0, 820.0, 24.0, 20.0),
            (1366.0, 1024.0, 24.0, 20.0),
        ] {
            let vp = ViewportMetrics {
                width: w,
                height: h,
                safe_area: SafeAreaInsets {
                    top,
                    bottom,
                    leading: 0.0,
                    trailing: 0.0,
                },
            };
            for step in 0..=10 {
                let ry = h * (step as f32 / 10.0);
                for rx in [0.0_f32, w] {
                    let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                    let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
                    assert_eq!(targets.len(), 6);
                    // 2D radial arc must span both X and Y (non-collinear).
                    let min_x = targets.iter().map(|t| t.x).fold(f32::INFINITY, f32::min);
                    let max_x = targets
                        .iter()
                        .map(|t| t.x)
                        .fold(f32::NEG_INFINITY, f32::max);
                    let min_y = targets.iter().map(|t| t.y).fold(f32::INFINITY, f32::min);
                    let max_y = targets
                        .iter()
                        .map(|t| t.y)
                        .fold(f32::NEG_INFINITY, f32::max);
                    assert!(
                        max_x - min_x > 1.0 && max_y - min_y > 1.0,
                        "{w}x{h} collapsed to 1D"
                    );
                    for (i, t) in targets.iter().enumerate() {
                        let tr = t.diameter * 0.5;
                        assert!(t.x - tr >= 12.0 - 0.01 && t.x + tr <= w - 12.0 + 0.01);
                        assert!(
                            t.y - tr >= top + 12.0 - 0.01 && t.y + tr <= h - bottom - 12.0 + 0.01
                        );
                        let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
                        assert!(
                            orb_dist >= 28.0 + tr - 0.5,
                            "{w}x{h} orb overlap: {orb_dist}"
                        );
                        for other in targets.iter().skip(i + 1) {
                            let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                            assert!(
                                pair_dist >= t.diameter - 0.5,
                                "{w}x{h} pair overlap: {pair_dist}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn responsive_columns_and_spans_reject_unknown_keys() {
        assert!(serde_json::from_str::<ResponsiveColumns>(r#"{"phone": 2}"#).is_err());
        assert!(
            serde_json::from_str::<ResponsiveColumns>(r#"{"compact": 1, "desktop": 4}"#).is_err()
        );
        assert!(serde_json::from_str::<ResponsiveSpan>(r#"{"mobile": 2}"#).is_err());
        assert!(serde_json::from_str::<ResponsiveSpan>(r#"{"compact": 1, "desktop": 4}"#).is_err());

        assert_eq!(
            serde_json::from_str::<ResponsiveColumns>("{}").unwrap(),
            ResponsiveColumns::default()
        );
        assert_eq!(
            serde_json::from_str::<ResponsiveSpan>("{}").unwrap(),
            ResponsiveSpan::default()
        );
        assert_eq!(
            serde_json::from_str::<ResponsiveColumns>("2").unwrap(),
            ResponsiveColumns::fixed(2)
        );
        assert_eq!(
            serde_json::from_str::<ResponsiveSpan>("3").unwrap(),
            ResponsiveSpan::fixed(3)
        );
        assert_eq!(
            serde_json::from_str::<ResponsiveColumns>(
                r#"{"compact":1,"flagship":2,"foldable":3,"tablet":4}"#
            )
            .unwrap(),
            ResponsiveColumns::default()
        );
    }

    fn assert_ring_clear_of_cutouts_and_overlaps(
        orb: &OrbPosition,
        vp: &ViewportMetrics,
        targets: &[RadialRingTarget],
        orb_diameter: f32,
        enforce_y_margin: f32,
        enforce_x_margin: f32,
        label: &str,
    ) {
        assert_eq!(targets.len(), 6, "{label}: expected 6 targets");
        let sa = vp.safe_area.sanitized();
        let orb_r = orb_diameter.max(44.0) * 0.5;
        for (i, t) in targets.iter().enumerate() {
            assert!(
                t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite(),
                "{label}: non-finite target {t:?}"
            );
            assert!(t.diameter >= 44.0, "{label}: diameter < 44: {}", t.diameter);
            let tr = t.diameter * 0.5;
            assert!(
                t.x - tr >= sa.leading + enforce_x_margin - 0.01
                    && t.x + tr <= vp.width - sa.trailing - enforce_x_margin + 0.01
                    && t.y - tr >= sa.top + enforce_y_margin - 0.01
                    && t.y + tr <= vp.height - sa.bottom - enforce_y_margin + 0.01,
                "{label}: target {:?} out of bounds on {}x{}: {t:?}",
                t.action,
                vp.width,
                vp.height
            );
            let orb_dist = (t.x - orb.x).hypot(t.y - orb.y);
            assert!(
                orb_dist >= orb_r + tr - 0.5,
                "{label}: orb overlap {orb_dist} < {}",
                orb_r + tr - 0.5
            );
            for other in targets.iter().skip(i + 1) {
                let pair_dist = (t.x - other.x).hypot(t.y - other.y);
                assert!(
                    pair_dist >= t.diameter - 0.5,
                    "{label}: pair overlap {pair_dist} < {}",
                    t.diameter - 0.5
                );
            }
        }
    }

    #[test]
    fn chord_scaled_strips_260_to_300_at_56_and_64_stay_non_overlapping() {
        for td in [56.0_f32, 64.0_f32] {
            for w in (260_u16..=300).step_by(2) {
                let vp = ViewportMetrics {
                    width: f32::from(w),
                    height: 800.0,
                    safe_area: SafeAreaInsets {
                        top: 40.0,
                        bottom: 30.0,
                        leading: 0.0,
                        trailing: 0.0,
                    },
                };
                for ry in [0.0_f32, 160.0, 400.0, 800.0] {
                    for rx in [0.0_f32, f32::from(w)] {
                        let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                        let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, td, 12.0);
                        assert_ring_clear_of_cutouts_and_overlaps(
                            &orb,
                            &vp,
                            &targets,
                            56.0,
                            12.0,
                            12.0,
                            &format!("{w}x800 td={td} ({rx},{ry})"),
                        );
                    }
                }
            }

            for h in (260_u16..=300).step_by(2) {
                let vp = ViewportMetrics {
                    width: 800.0,
                    height: f32::from(h),
                    safe_area: SafeAreaInsets::default(),
                };
                for rx in [0.0_f32, 200.0, 400.0, 800.0] {
                    for ry in [0.0_f32, f32::from(h)] {
                        let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                        let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, td, 12.0);
                        assert_ring_clear_of_cutouts_and_overlaps(
                            &orb,
                            &vp,
                            &targets,
                            56.0,
                            12.0,
                            12.0,
                            &format!("800x{h} td={td} ({rx},{ry})"),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn tight_strips_and_half_tier2_widening_180x240_220x270_200_210x400_stay_non_overlapping() {
        for (w, h) in [(180.0_f32, 240.0_f32), (220.0, 270.0)] {
            let vp = ViewportMetrics {
                width: w,
                height: h,
                safe_area: SafeAreaInsets::default(),
            };
            let mut ry = 0.0_f32;
            while ry <= h {
                for rx in [0.0_f32, w] {
                    let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                    let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
                    assert_ring_clear_of_cutouts_and_overlaps(
                        &orb,
                        &vp,
                        &targets,
                        56.0,
                        12.0,
                        12.0,
                        &format!("{w}x{h} ({rx},{ry})"),
                    );
                }
                ry += 6.0;
            }
        }

        for w in [200.0_f32, 210.0_f32] {
            let vp = ViewportMetrics {
                width: w,
                height: 400.0,
                safe_area: SafeAreaInsets {
                    top: 0.0,
                    bottom: 0.0,
                    leading: 120.0,
                    trailing: 0.0,
                },
            };
            for step in 0..=80 {
                let ry = (step as f32) * 5.0;
                for rx in [0.0_f32, w] {
                    let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                    let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
                    assert_ring_clear_of_cutouts_and_overlaps(
                        &orb,
                        &vp,
                        &targets,
                        56.0,
                        12.0,
                        0.0,
                        &format!("{w}x400 lead=120 ({rx},{ry})"),
                    );
                }
            }
        }
    }

    #[test]
    fn near_threshold_2d_pockets_190_230_and_120x240_stay_non_overlapping() {
        for (w, h, mx) in [
            (190.0_f32, 230.0_f32, 12.0_f32),
            (230.0, 190.0, 12.0),
            (230.0, 230.0, 12.0),
            (120.0, 240.0, 0.0),
        ] {
            let vp = ViewportMetrics {
                width: w,
                height: h,
                safe_area: SafeAreaInsets::default(),
            };
            let mut ry = 0.0_f32;
            while ry <= h {
                for rx in [0.0_f32, w] {
                    let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
                    let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, 48.0, 12.0);
                    assert_ring_clear_of_cutouts_and_overlaps(
                        &orb,
                        &vp,
                        &targets,
                        56.0,
                        12.0,
                        mx,
                        &format!("{w}x{h} ({rx},{ry})"),
                    );
                }
                ry += 5.0;
            }
        }
    }

    #[test]
    fn large_target_100_orb_diameters_and_extreme_target_diameters() {
        let vp_320 = ViewportMetrics {
            width: 320.0,
            height: 480.0,
            safe_area: SafeAreaInsets {
                top: 20.0,
                bottom: 16.0,
                leading: 0.0,
                trailing: 0.0,
            },
        };
        for orb_d in [44.0_f32, 56.0, 72.0] {
            for ry in [0.0_f32, 240.0, 480.0] {
                for rx in [0.0_f32, 320.0] {
                    let orb = snap_to_safe_edge(rx, ry, &vp_320, orb_d, 12.0);
                    let targets = clamp_radial_ring_positions(&orb, &vp_320, 112.0, 100.0, 12.0);
                    assert_ring_clear_of_cutouts_and_overlaps(
                        &orb,
                        &vp_320,
                        &targets,
                        orb_d.max(56.0),
                        12.0,
                        12.0,
                        &format!("320x480 td=100 orb_d={orb_d} ({rx},{ry})"),
                    );
                }
            }
        }

        let vp_80 = ViewportMetrics {
            width: 80.0,
            height: 90.0,
            safe_area: SafeAreaInsets {
                top: 60.0,
                bottom: 50.0,
                leading: 50.0,
                trailing: 40.0,
            },
        };
        for vp in [phone_compact_ios(), vp_80] {
            let orb = snap_to_safe_edge(0.0, vp.height * 0.5, &vp, 56.0, 12.0);
            for td in [0.0_f32, f32::MAX, f32::NAN] {
                let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, td, 12.0);
                assert_eq!(targets.len(), 6);
                for t in &targets {
                    assert!(t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite());
                    assert!(t.diameter >= 44.0);
                    assert!(
                        (0.0..=vp.width).contains(&t.x) && (0.0..=vp.height).contains(&t.y),
                        "td={td} out of viewport on {}x{}: {t:?}",
                        vp.width,
                        vp.height
                    );
                }
            }
        }
    }

    #[test]
    fn extreme_strip_and_f32_max_viewports_never_overflow_or_produce_non_finite() {
        let cases = [
            (
                "f32max_x_100_leading",
                ViewportMetrics {
                    width: f32::MAX,
                    height: 100.0,
                    safe_area: SafeAreaInsets::default(),
                },
                0.0_f32,
                50.0_f32,
                48.0_f32,
            ),
            (
                "f32max_x_100_trailing",
                ViewportMetrics {
                    width: f32::MAX,
                    height: 100.0,
                    safe_area: SafeAreaInsets::default(),
                },
                f32::MAX,
                50.0_f32,
                48.0_f32,
            ),
            (
                "100_x_f32max_leading",
                ViewportMetrics {
                    width: 100.0,
                    height: f32::MAX,
                    safe_area: SafeAreaInsets::default(),
                },
                0.0_f32,
                0.0_f32,
                48.0_f32,
            ),
            (
                "100_x_f32max_trailing",
                ViewportMetrics {
                    width: 100.0,
                    height: f32::MAX,
                    safe_area: SafeAreaInsets::default(),
                },
                100.0_f32,
                f32::MAX,
                48.0_f32,
            ),
            (
                "1e22_x_100_leading",
                ViewportMetrics {
                    width: 1.0e22_f32,
                    height: 100.0,
                    safe_area: SafeAreaInsets::default(),
                },
                0.0_f32,
                50.0_f32,
                48.0_f32,
            ),
            (
                "1e22_x_120_trailing",
                ViewportMetrics {
                    width: 1.0e22_f32,
                    height: 120.0,
                    safe_area: SafeAreaInsets::default(),
                },
                1.0e22_f32,
                60.0_f32,
                48.0_f32,
            ),
            (
                "f32max_x_f32max_raw_y_f32max",
                ViewportMetrics {
                    width: f32::MAX,
                    height: f32::MAX,
                    safe_area: SafeAreaInsets {
                        top: 50.0,
                        bottom: 50.0,
                        leading: 50.0,
                        trailing: 50.0,
                    },
                },
                0.0_f32,
                f32::MAX,
                48.0_f32,
            ),
            (
                "f32max_x_f32max_trailing_sa_f32max",
                ViewportMetrics {
                    width: f32::MAX,
                    height: f32::MAX,
                    safe_area: SafeAreaInsets {
                        top: 0.0,
                        bottom: 0.0,
                        leading: 0.0,
                        trailing: f32::MAX,
                    },
                },
                0.0_f32,
                50.0_f32,
                48.0_f32,
            ),
            (
                "f32max_x_100_td_f32max",
                ViewportMetrics {
                    width: f32::MAX,
                    height: 100.0,
                    safe_area: SafeAreaInsets::default(),
                },
                0.0_f32,
                50.0_f32,
                f32::MAX,
            ),
        ];

        for (label, vp, rx, ry, td) in cases {
            let orb = snap_to_safe_edge(rx, ry, &vp, 56.0, 12.0);
            assert!(
                orb.x.is_finite()
                    && orb.y.is_finite()
                    && (0.0..=vp.width).contains(&orb.x)
                    && (0.0..=vp.height).contains(&orb.y),
                "{label}: invalid orb {orb:?}"
            );
            let tucked = OrbSnapGeometry::tucked_center_x(&orb, 56.0, &vp, 12.0);
            assert!(
                tucked.is_finite() && (0.0..=vp.width).contains(&tucked),
                "{label}: invalid tucked_center_x {tucked}"
            );

            let targets = clamp_radial_ring_positions(&orb, &vp, 112.0, td, 12.0);
            assert_eq!(targets.len(), 6, "{label}: expected 6 targets");
            let angles = clamp_radial_ring_angles(&orb, &vp, 112.0, td, 12.0);
            for (idx, t) in targets.iter().enumerate() {
                assert!(
                    t.x.is_finite() && t.y.is_finite() && t.angle_radians.is_finite(),
                    "{label}: non-finite target {t:?}"
                );
                assert!(t.diameter >= 44.0, "{label}: diameter < 44: {}", t.diameter);
                assert!(
                    (0.0..=vp.width).contains(&t.x) && (0.0..=vp.height).contains(&t.y),
                    "{label}: target out of viewport [0..{}]x[0..{}]: {t:?}",
                    vp.width,
                    vp.height
                );
                assert!(angles[idx].is_finite(), "{label}: non-finite angle");
                assert_eq!(angles[idx], t.angle_radians);
            }
        }
    }
}
