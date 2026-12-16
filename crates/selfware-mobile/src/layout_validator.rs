//! Pure-Rust Visual Positioning, WCAG 2.1 Contrast & HIG / Material 3 Layout Validator.
//!
//! Provides two deterministic, zero-network, zero-external-dependency visual verification layers:
//! 1. **Static Declarative Bundle Audit ([`audit_micro_app_layout_guidelines`])**:
//!    - Exact W3C WCAG 2.1 sRGB relative luminance & contrast ratio checks ([`contrast_ratio_hex`])
//!      against canonical `dark`, `light`, `night_recovery`, and `hc_a11y` surfaces
//!      (`>= 4.5:1` body text, `>= 3.0:1` UI/accent, `>= 7.0:1` for `hc_a11y`).
//!    - Responsive [`UiNode::Grid`] breakpoint column ceilings
//!      (`compact <= 2`, `flagship <= 2`, `foldable <= 3`, `tablet <= 4`).
//!    - Mobile [`UiNode::Form`] input ergonomics, compact `HStack` wrap guards, non-empty
//!      accessible labels across all 25 native widgets, and tree depth/node bounds.
//! 2. **Live Rendered Viewport Geometry Oracle ([`audit_rendered_viewport_geometry`])**:
//!    - Zero safe-area encroachment / viewport bleed inside
//!      `[safe.leading, width - safe.trailing] x [safe.top, height - safe.bottom]`.
//!    - Zero pairwise bounding-box overlap across sibling nodes sharing `parent_id`.
//!    - Platform touch-target floors (`>= 44.0pt` iOS/Web, `>= 48.0dp` Android).
//!    - Destructive action guard spacing (`>= 8.0pt/dp` edge gap from adjacent interactive controls).
//!    - Native text overflow / truncation detection (including `font_scale >= 1.5` & RTL).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::layout::ResponsiveColumns;
pub use crate::layout::SafeAreaInsets;
use crate::micro_app::{
    MicroAppBundle, UiNode, AMBIENT_CURVE_MAX_INTENSITY, MAX_UI_NODE_COUNT, MAX_UI_TREE_DEPTH,
};

/// Minimum WCAG 2.1 AA contrast ratio for normal body text (`4.5:1`).
pub const WCAG_AA_BODY_CONTRAST_MIN: f64 = 4.5;

/// Minimum WCAG 2.1 AA contrast ratio for non-text UI components & accent chrome (`3.0:1`).
pub const WCAG_AA_UI_ACCENT_CONTRAST_MIN: f64 = 3.0;

/// Minimum WCAG 2.1 AAA contrast ratio enforced across all surfaces in `hc_a11y` mode (`7.0:1`).
pub const WCAG_AAA_HC_A11Y_CONTRAST_MIN: f64 = 7.0;

/// Minimum interactive touch-target size in logical points on iOS and Web (`44.0pt` / `44.0px`).
pub const IOS_WEB_MIN_TOUCH_TARGET: f32 = 44.0;

/// Minimum interactive touch-target size in density-independent pixels on Android Material 3 (`48.0dp`).
pub const ANDROID_MIN_TOUCH_TARGET: f32 = 48.0;

/// Minimum edge-to-edge spacing in logical pt/dp between a destructive button and adjacent interactive controls.
pub const DESTRUCTIVE_ACTION_MIN_GAP: f32 = 8.0;

/// Maximum recommended responsive `Grid` columns on compact viewports (`< 390pt`).
pub const MAX_GRID_COLS_COMPACT: u8 = 2;

/// Maximum recommended responsive `Grid` columns on flagship phone viewports (`390..600pt`).
pub const MAX_GRID_COLS_FLAGSHIP: u8 = 2;

/// Maximum recommended responsive `Grid` columns on unfolded foldable viewports (`600..840pt`).
pub const MAX_GRID_COLS_FOLDABLE: u8 = 3;

/// Maximum recommended responsive `Grid` columns on tablet viewports (`>= 840pt`).
pub const MAX_GRID_COLS_TABLET: u8 = 4;

/// Minimum ergonomic grid tile width in logical pt/dp when `min_item_width` is specified.
pub const MIN_GRID_ITEM_WIDTH: f32 = 120.0;

/// Maximum recommended ungrouped interactive inputs inside a single mobile `Form` container.
pub const MAX_UNGROUPED_FORM_INPUTS: usize = 8;

/// Maximum recommended segments in a mobile `SegmentedControl` before switching to a list/tab picker.
pub const MAX_SEGMENTED_CONTROL_OPTIONS: usize = 5;

/// Floating-point tolerance for exact IEEE-754 boundary comparisons in geometry checks.
const GEOM_EPS: f32 = 1e-4;

/// Canonical mobile UI theme polarity evaluated by [`audit_micro_app_layout_guidelines`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutAuditTheme {
    /// Studio Carbon dark theme (`#0A0C0F` canvas, `#111418` panel, `#161B22` elevated panel).
    #[default]
    Dark,
    /// Crisp Paper light theme (`#F8F9FA` canvas, `#FFFFFF` panel, `#F1F5F9` elevated panel).
    Light,
    /// Low-glare nocturnal recovery theme (`#07090D` canvas, `#0E1117` panel, `#131820` elevated panel).
    NightRecovery,
    /// High-contrast WCAG 2.1 AAA accessibility theme (`#000000` canvas, `>= 7.0:1` contrast floor).
    HcA11y,
}

impl LayoutAuditTheme {
    /// Ordered list of all 4 canonical Selfware Mobile audit themes.
    pub const ALL: [Self; 4] = [Self::Dark, Self::Light, Self::NightRecovery, Self::HcA11y];

    /// Parse a theme label string (`"dark"`, `"light"`, `"night_recovery"`, `"hc_a11y"`, `"hc"`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dark" | "studio_carbon" => Some(Self::Dark),
            "light" | "crisp_paper" => Some(Self::Light),
            "night_recovery" | "night-recovery" | "night" | "sleep" => Some(Self::NightRecovery),
            "hc_a11y" | "hc-a11y" | "hc" | "high_contrast" | "high-contrast" | "a11y" => {
                Some(Self::HcA11y)
            }
            _ => None,
        }
    }

    /// Return the canonical `snake_case` wire identifier for this theme.
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::NightRecovery => "night_recovery",
            Self::HcA11y => "hc_a11y",
        }
    }

    /// Return the exact canonical surface and foreground hex palette + WCAG thresholds for this theme.
    pub const fn palette(self) -> ThemeSurfacePalette {
        match self {
            Self::Dark => ThemeSurfacePalette {
                theme: Self::Dark,
                canvas_hex: "#0A0C0F",
                panel_hex: "#111418",
                panel_alt_hex: "#161B22",
                text_primary_hex: "#F1F5F9",
                text_muted_hex: "#94A3B8",
                default_accent_hex: "#60A5FA",
                min_body_contrast: WCAG_AA_BODY_CONTRAST_MIN,
                min_ui_accent_contrast: WCAG_AA_UI_ACCENT_CONTRAST_MIN,
            },
            Self::Light => ThemeSurfacePalette {
                theme: Self::Light,
                canvas_hex: "#F8F9FA",
                panel_hex: "#FFFFFF",
                panel_alt_hex: "#F1F5F9",
                text_primary_hex: "#0F172A",
                text_muted_hex: "#475569",
                default_accent_hex: "#3B82F6",
                min_body_contrast: WCAG_AA_BODY_CONTRAST_MIN,
                min_ui_accent_contrast: WCAG_AA_UI_ACCENT_CONTRAST_MIN,
            },
            Self::NightRecovery => ThemeSurfacePalette {
                theme: Self::NightRecovery,
                canvas_hex: "#07090D",
                panel_hex: "#0E1117",
                panel_alt_hex: "#131820",
                text_primary_hex: "#E2E8F0",
                text_muted_hex: "#94A3B8",
                default_accent_hex: "#94A3B8",
                min_body_contrast: WCAG_AA_BODY_CONTRAST_MIN,
                min_ui_accent_contrast: WCAG_AA_UI_ACCENT_CONTRAST_MIN,
            },
            Self::HcA11y => ThemeSurfacePalette {
                theme: Self::HcA11y,
                canvas_hex: "#000000",
                panel_hex: "#0A0A0A",
                panel_alt_hex: "#121212",
                text_primary_hex: "#FFFFFF",
                text_muted_hex: "#E2E8F0",
                default_accent_hex: "#93C5FD",
                min_body_contrast: WCAG_AAA_HC_A11Y_CONTRAST_MIN,
                min_ui_accent_contrast: WCAG_AAA_HC_A11Y_CONTRAST_MIN,
            },
        }
    }
}

/// Canonical theme surface tokens and required WCAG 2.1 contrast thresholds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeSurfacePalette {
    /// Theme identifier.
    pub theme: LayoutAuditTheme,
    /// Full-bleed root canvas surface hex (`#RRGGBB`).
    pub canvas_hex: &'static str,
    /// Primary card/panel surface hex (`#RRGGBB`).
    pub panel_hex: &'static str,
    /// Elevated secondary panel surface hex (`#RRGGBB`).
    pub panel_alt_hex: &'static str,
    /// Primary readable foreground text hex (`#RRGGBB`).
    pub text_primary_hex: &'static str,
    /// Secondary/muted foreground text hex (`#RRGGBB`).
    pub text_muted_hex: &'static str,
    /// Default WCAG-compliant accent hex (`#RRGGBB`) when a bundle omits `accent_hex`.
    pub default_accent_hex: &'static str,
    /// Required minimum contrast ratio for body text (`4.5` AA or `7.0` AAA).
    pub min_body_contrast: f64,
    /// Required minimum contrast ratio for UI chrome & accent colors (`3.0` AA or `7.0` AAA).
    pub min_ui_accent_contrast: f64,
}

impl ThemeSurfacePalette {
    /// Return the 3 surface tokens `(name, hex)` audited for foreground/accent readability.
    pub const fn surfaces(&self) -> [(&'static str, &'static str); 3] {
        [
            ("canvas", self.canvas_hex),
            ("panel", self.panel_hex),
            ("panel_alt", self.panel_alt_hex),
        ]
    }
}

/// Target UI platform governing touch-target floors and native geometry constraints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewportPlatform {
    /// Apple iOS / iPadOS (Human Interface Guidelines: `>= 44.0pt` minimum hit target).
    #[default]
    Ios,
    /// Android / Jetpack Compose (Material 3: `>= 48.0dp` minimum hit target).
    Android,
    /// Web / PWA (WCAG 2.5.5 / touch target floor: `>= 44.0px`).
    Web,
}

impl ViewportPlatform {
    /// Parse a platform string (`"ios"`, `"ipados"`, `"android"`, `"web"`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ios" | "ipados" | "apple" => Some(Self::Ios),
            "android" => Some(Self::Android),
            "web" | "wasm" | "pwa" => Some(Self::Web),
            _ => None,
        }
    }

    /// Return the platform minimum interactive touch-target edge length (`44.0` iOS/Web, `48.0` Android).
    pub const fn min_touch_target(self) -> f32 {
        match self {
            Self::Android => ANDROID_MIN_TOUCH_TARGET,
            Self::Ios | Self::Web => IOS_WEB_MIN_TOUCH_TARGET,
        }
    }

    /// Return the logical unit suffix for diagnostic messages (`"pt"`, `"dp"`, or `"px"`).
    pub const fn unit_label(self) -> &'static str {
        match self {
            Self::Ios => "pt",
            Self::Android => "dp",
            Self::Web => "px",
        }
    }
}

/// Measured post-layout bounding box and interaction metadata for one rendered UI node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedLayoutNode {
    /// Stable widget or accessibility node identifier.
    pub id: String,
    /// Semantic widget role (e.g., `"button"`, `"text"`, `"text_input"`, `"metric"`, `"card"`, `"backdrop"`).
    pub role: String,
    /// Left-edge X coordinate in viewport logical pt/dp/px (origin top-left).
    pub x: f32,
    /// Top-edge Y coordinate in viewport logical pt/dp/px (origin top-left).
    pub y: f32,
    /// Measured rendered bounding-box width in logical pt/dp/px.
    pub width: f32,
    /// Measured rendered bounding-box height in logical pt/dp/px.
    pub height: f32,
    /// `true` when this node handles pointer/touch input.
    #[serde(default)]
    pub interactive: bool,
    /// `true` when activating this node performs a destructive action (delete, shred, reset).
    #[serde(default)]
    pub destructive: bool,
    /// Optional parent container ID grouping sibling nodes for pairwise overlap checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// `true` when the native text layout engine detected truncation, clipping, or ellipsis overflow.
    #[serde(default)]
    pub has_text_overflow: bool,
    /// Accessible label or rendered text content.
    #[serde(default)]
    pub label: String,
}

impl RenderedLayoutNode {
    /// Right-edge X coordinate (`x + width`).
    #[inline]
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Bottom-edge Y coordinate (`y + height`).
    #[inline]
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Returns `true` when this node represents a purely decorative non-interactive backdrop.
    fn is_decorative_backdrop(&self) -> bool {
        if self.interactive {
            return false;
        }
        matches!(
            self.role.trim().to_ascii_lowercase().as_str(),
            "backdrop" | "ambient_curve" | "background" | "canvas_bg"
        )
    }

    /// Returns `true` when this node renders user-visible text or handles user interaction
    /// and therefore must never encroach into safe-area insets or bleed outside the viewport.
    fn requires_safe_area_containment(&self) -> bool {
        if self.is_decorative_backdrop() {
            return false;
        }
        if self.interactive || !self.label.trim().is_empty() {
            return true;
        }
        matches!(
            self.role.trim().to_ascii_lowercase().as_str(),
            "text"
                | "label"
                | "markdown"
                | "metric"
                | "heading"
                | "title"
                | "caption"
                | "button"
                | "text_input"
                | "number_input"
                | "toggle"
                | "slider"
                | "search_bar"
                | "date_picker"
                | "segmented_control"
                | "voice_prompt_button"
                | "checklist"
                | "tab"
                | "link"
        )
    }
}

const fn default_font_scale() -> f32 {
    1.0
}

/// Complete post-layout viewport geometry snapshot audited by [`audit_rendered_viewport_geometry`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewportLayoutSnapshot {
    /// Target UI platform (`ios`, `android`, or `web`).
    pub platform: ViewportPlatform,
    /// Full edge-to-edge logical viewport width in `pt` / `dp` / `px`.
    pub viewport_width: f32,
    /// Full edge-to-edge logical viewport height in `pt` / `dp` / `px`.
    pub viewport_height: f32,
    /// OS safe-area insets (notch, Dynamic Island, status bar, home indicator, gesture bar).
    #[serde(default)]
    pub safe_area: SafeAreaInsets,
    /// Active Dynamic Type / font scaling factor (e.g., `1.0`, `1.5`, `2.0`).
    #[serde(default = "default_font_scale")]
    pub font_scale: f32,
    /// `true` when the active locale renders Right-to-Left (e.g., Arabic, Hebrew).
    #[serde(default)]
    pub is_rtl: bool,
    /// Flat list of rendered UI nodes with measured viewport coordinates.
    #[serde(default)]
    pub nodes: Vec<RenderedLayoutNode>,
}

/// Machine-readable category of a static guideline or live viewport geometry violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutViolationKind {
    /// Foreground or accent contrast ratio fell below WCAG 2.1 AA/AAA floor.
    ContrastTooLow,
    /// Malformed hex color string could not be parsed as `#RRGGBB`.
    InvalidColorToken,
    /// Ambient backdrop wash intensity exceeded readability ceiling (`0.22`).
    AmbientBackdropTooStrong,
    /// Responsive `Grid` column count exceeded breakpoint ceiling or tile width was cramped.
    GridColumnOverflow,
    /// Horizontal stack exceeded compact safe child count without `wrap_on_compact: true`.
    CompactHorizontalSqueeze,
    /// Form or input widget violated mobile ergonomics (missing submit/inputs, invalid range, etc.).
    FormErgonomics,
    /// Bundle title or widget lacked a non-empty accessible label.
    MissingAccessibleLabel,
    /// Declarative UI tree depth exceeded [`MAX_UI_TREE_DEPTH`].
    TreeDepthExceeded,
    /// Declarative UI node count exceeded [`MAX_UI_NODE_COUNT`].
    NodeCountExceeded,
    /// Interactive or text node encroached into safe-area insets or bled outside the viewport.
    SafeAreaEncroachment,
    /// Two sibling nodes sharing `parent_id` intersected (`overlap_area > 0`).
    SiblingOverlap,
    /// Interactive node fell below platform touch-target floor (`44pt` iOS/Web, `48dp` Android).
    TouchTargetTooSmall,
    /// Destructive action button sat closer than `8pt/dp` to another interactive control.
    DestructiveActionProximity,
    /// Native text renderer flagged text clipping, truncation, or overflow.
    TextOverflow,
    /// Non-finite or negative viewport/node bounding-box geometry.
    InvalidGeometry,
}

/// Individual structured violation reported by [`LayoutAuditReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutViolation {
    /// Machine-readable violation category.
    pub kind: LayoutViolationKind,
    /// Identifier of the offending widget/node (or `"bundle"` / `"viewport"`).
    pub node_id: String,
    /// Optional peer node identifier (for sibling overlap or destructive proximity checks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_node_id: Option<String>,
    /// Measured offending scalar metric (contrast ratio, overlap area, target size, gap, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_value: Option<f64>,
    /// Required threshold value for this check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_value: Option<f64>,
    /// Human-readable explanation of the violation.
    pub message: String,
}

/// Structured HIG / Material 3 / WCAG 2.1 layout & visual positioning audit report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutAuditReport {
    /// `true` iff zero blocking guideline or geometry violations were detected.
    pub passed: bool,
    /// Minimum measured WCAG 2.1 contrast ratio across audited color pairs (`None` if no colors audited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_contrast_ratio: Option<f64>,
    /// Total number of declarative widgets or rendered viewport nodes inspected.
    pub checked_nodes: usize,
    /// Ordered list of all detected violations.
    pub violations: Vec<LayoutViolation>,
    /// Deduplicated, actionable auto-fix recommendations corresponding to detected violations.
    pub auto_fix_suggestions: Vec<String>,
}

/// Parse an RGB hex color string (`"#RRGGBB"` or `"RRGGBB"`, or 3-digit `"#RGB"` shorthand)
/// into `(r, g, b)` 8-bit channels. Returns `None` on malformed input.
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !digits.is_ascii() {
        return None;
    }
    match digits.len() {
        6 => {
            let r = u8::from_str_radix(&digits[0..2], 16).ok()?;
            let g = u8::from_str_radix(&digits[2..4], 16).ok()?;
            let b = u8::from_str_radix(&digits[4..6], 16).ok()?;
            Some((r, g, b))
        }
        3 => {
            let r = u8::from_str_radix(&digits[0..1], 16).ok()?;
            let g = u8::from_str_radix(&digits[1..2], 16).ok()?;
            let b = u8::from_str_radix(&digits[2..3], 16).ok()?;
            Some((r * 17, g * 17, b * 17))
        }
        _ => None,
    }
}

#[inline]
fn srgb_channel_to_linear(channel: u8) -> f64 {
    let s = f64::from(channel) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Compute the exact W3C WCAG 2.1 sRGB relative luminance (`0.0..=1.0`) for a hex color.
pub fn relative_luminance_hex(hex: &str) -> Option<f64> {
    let (r, g, b) = parse_hex_rgb(hex)?;
    let r_lin = srgb_channel_to_linear(r);
    let g_lin = srgb_channel_to_linear(g);
    let b_lin = srgb_channel_to_linear(b);
    Some(0.2126 * r_lin + 0.7152 * g_lin + 0.0722 * b_lin)
}

/// Compute the exact W3C WCAG 2.1 contrast ratio (`1.0..=21.0`) between two RGB hex colors.
///
/// Formula: `(L_lighter + 0.05) / (L_darker + 0.05)`.
/// Returns `None` if either color string is not a valid hex color.
pub fn contrast_ratio_hex(fg_hex: &str, bg_hex: &str) -> Option<f64> {
    let l_fg = relative_luminance_hex(fg_hex)?;
    let l_bg = relative_luminance_hex(bg_hex)?;
    let (lighter, darker) = if l_fg >= l_bg {
        (l_fg, l_bg)
    } else {
        (l_bg, l_fg)
    };
    Some((lighter + 0.05) / (darker + 0.05))
}

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn push_suggestion(seen: &mut BTreeSet<String>, out: &mut Vec<String>, suggestion: String) {
    if seen.insert(suggestion.clone()) {
        out.push(suggestion);
    }
}

fn record_contrast(min_contrast: &mut Option<f64>, ratio: f64) {
    *min_contrast = Some(match *min_contrast {
        Some(prev) => prev.min(ratio),
        None => ratio,
    });
}

struct ContrastAuditSink<'a> {
    palette: &'a ThemeSurfacePalette,
    min_contrast: &'a mut Option<f64>,
    violations: &'a mut Vec<LayoutViolation>,
    seen_fixes: &'a mut BTreeSet<String>,
    fixes: &'a mut Vec<String>,
}

fn check_color_against_surfaces(
    node_id: &str,
    color_label: &str,
    fg_hex: &str,
    min_required: f64,
    sink: &mut ContrastAuditSink<'_>,
) {
    if parse_hex_rgb(fg_hex).is_none() {
        sink.violations.push(LayoutViolation {
            kind: LayoutViolationKind::InvalidColorToken,
            node_id: node_id.to_string(),
            peer_node_id: None,
            measured_value: None,
            threshold_value: Some(min_required),
            message: format!(
                "{color_label} '{fg_hex}' on '{node_id}' is not a valid #RRGGBB hex token"
            ),
        });
        push_suggestion(
            sink.seen_fixes,
            sink.fixes,
            format!(
                "Replace invalid {color_label} on '{node_id}' with WCAG-compliant '{}' for '{}' theme",
                sink.palette.default_accent_hex,
                sink.palette.theme.wire_name()
            ),
        );
        return;
    }

    for (surface_name, surface_hex) in sink.palette.surfaces() {
        if let Some(ratio) = contrast_ratio_hex(fg_hex, surface_hex) {
            record_contrast(sink.min_contrast, ratio);
            if ratio + 1e-6 < min_required {
                sink.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::ContrastTooLow,
                    node_id: node_id.to_string(),
                    peer_node_id: None,
                    measured_value: Some(round2(ratio)),
                    threshold_value: Some(min_required),
                    message: format!(
                        "{color_label} '{fg_hex}' against '{}' {surface_name} '{surface_hex}' has contrast {:.2}:1 (minimum {:.1}:1)",
                        sink.palette.theme.wire_name(),
                        ratio,
                        min_required
                    ),
                });
                push_suggestion(
                    sink.seen_fixes,
                    sink.fixes,
                    format!(
                        "Update {color_label} on '{node_id}' from '{fg_hex}' to '{}' for >= {:.1}:1 contrast in '{}' theme",
                        sink.palette.default_accent_hex,
                        min_required,
                        sink.palette.theme.wire_name()
                    ),
                );
            }
        }
    }
}

/// Static declarative Micro-App guideline audit against WCAG 2.1 contrast, responsive `Grid`
/// column limits, mobile `Form` ergonomics, non-empty accessible labels, and tree bounds.
pub fn audit_micro_app_layout_guidelines(
    bundle: &MicroAppBundle,
    theme: LayoutAuditTheme,
) -> LayoutAuditReport {
    let palette = theme.palette();
    let mut violations = Vec::new();
    let mut fixes = Vec::new();
    let mut seen_fixes = BTreeSet::new();
    let mut min_contrast: Option<f64> = None;

    {
        let mut sink = ContrastAuditSink {
            palette: &palette,
            min_contrast: &mut min_contrast,
            violations: &mut violations,
            seen_fixes: &mut seen_fixes,
            fixes: &mut fixes,
        };

        // 1. Audit theme body & muted text tokens against all 3 theme surfaces.
        check_color_against_surfaces(
            "theme_text_primary",
            "text_primary",
            palette.text_primary_hex,
            palette.min_body_contrast,
            &mut sink,
        );
        check_color_against_surfaces(
            "theme_text_muted",
            "text_muted",
            palette.text_muted_hex,
            palette.min_body_contrast,
            &mut sink,
        );

        // 2. Audit bundle-level accent_hex (or default theme accent) against all 3 surfaces.
        let effective_accent = bundle
            .accent_hex
            .as_deref()
            .unwrap_or(palette.default_accent_hex);
        check_color_against_surfaces(
            "bundle",
            "accent_hex",
            effective_accent,
            palette.min_ui_accent_contrast,
            &mut sink,
        );
    }

    // 3. Audit optional ambient backdrop intensity cap so foreground text remains WCAG readable.
    if let Some(curve) = &bundle.ambient_curve {
        if !curve.intensity.is_finite() || curve.intensity > AMBIENT_CURVE_MAX_INTENSITY + 1e-5 {
            violations.push(LayoutViolation {
                kind: LayoutViolationKind::AmbientBackdropTooStrong,
                node_id: "bundle.ambient_curve".to_string(),
                peer_node_id: None,
                measured_value: Some(f64::from(curve.intensity)),
                threshold_value: Some(f64::from(AMBIENT_CURVE_MAX_INTENSITY)),
                message: format!(
                    "ambient_curve.intensity {:.3} exceeds maximum {:.2} readability cap",
                    curve.intensity, AMBIENT_CURVE_MAX_INTENSITY
                ),
            });
            push_suggestion(
                &mut seen_fixes,
                &mut fixes,
                format!(
                    "Clamp ambient_curve.intensity to <= {AMBIENT_CURVE_MAX_INTENSITY:.2} to preserve foreground contrast"
                ),
            );
        }
    }

    // 4. Bundle-level accessible title check.
    if bundle.title.trim().is_empty() {
        violations.push(LayoutViolation {
            kind: LayoutViolationKind::MissingAccessibleLabel,
            node_id: "bundle".to_string(),
            peer_node_id: None,
            measured_value: None,
            threshold_value: None,
            message: "Micro-App bundle title is empty; VoiceOver/TalkBack navigation bar requires a non-empty title".to_string(),
        });
        push_suggestion(
            &mut seen_fixes,
            &mut fixes,
            "Provide a concise non-empty bundle.title for navigation bar accessibility".to_string(),
        );
    }

    // 5. Recursive declarative UI tree audit (depth, node count, Grid, HStack, Form, labels, per-node accent).
    let mut ctx = StaticTreeAuditCtx {
        palette,
        checked_nodes: 0,
        max_depth_seen: 0,
        min_contrast: &mut min_contrast,
        violations: &mut violations,
        seen_fixes: &mut seen_fixes,
        fixes: &mut fixes,
    };
    audit_ui_node_recursive(&bundle.ui_tree, 1, &mut ctx);

    if ctx.max_depth_seen > MAX_UI_TREE_DEPTH {
        ctx.violations.push(LayoutViolation {
            kind: LayoutViolationKind::TreeDepthExceeded,
            node_id: bundle.ui_tree.id().to_string(),
            peer_node_id: None,
            measured_value: Some(ctx.max_depth_seen as f64),
            threshold_value: Some(MAX_UI_TREE_DEPTH as f64),
            message: format!(
                "UI tree depth {} exceeds maximum allowed depth {MAX_UI_TREE_DEPTH}",
                ctx.max_depth_seen
            ),
        });
        push_suggestion(
            ctx.seen_fixes,
            ctx.fixes,
            format!("Flatten nested containers to stay within <= {MAX_UI_TREE_DEPTH} levels"),
        );
    }

    if ctx.checked_nodes > MAX_UI_NODE_COUNT {
        ctx.violations.push(LayoutViolation {
            kind: LayoutViolationKind::NodeCountExceeded,
            node_id: bundle.ui_tree.id().to_string(),
            peer_node_id: None,
            measured_value: Some(ctx.checked_nodes as f64),
            threshold_value: Some(MAX_UI_NODE_COUNT as f64),
            message: format!(
                "UI tree node count {} exceeds maximum allowed count {MAX_UI_NODE_COUNT}",
                ctx.checked_nodes
            ),
        });
        push_suggestion(
            ctx.seen_fixes,
            ctx.fixes,
            format!("Split or simplify widgets so total node count stays <= {MAX_UI_NODE_COUNT}"),
        );
    }

    let checked_nodes = ctx.checked_nodes;
    LayoutAuditReport {
        passed: violations.is_empty(),
        min_contrast_ratio: min_contrast.map(round2),
        checked_nodes,
        violations,
        auto_fix_suggestions: fixes,
    }
}

/// Convenience wrapper for [`audit_micro_app_layout_guidelines`] accepting a theme wire name
/// (`"dark"`, `"light"`, `"night_recovery"`, `"hc_a11y"`), defaulting unknown strings to [`LayoutAuditTheme::Dark`].
pub fn audit_micro_app_layout_guidelines_for_theme_name(
    bundle: &MicroAppBundle,
    theme_name: &str,
) -> LayoutAuditReport {
    let theme = LayoutAuditTheme::parse(theme_name).unwrap_or(LayoutAuditTheme::Dark);
    audit_micro_app_layout_guidelines(bundle, theme)
}

/// Audit a [`MicroAppBundle`] across all 4 canonical themes (`dark`, `light`, `night_recovery`, `hc_a11y`).
pub fn audit_micro_app_all_themes(
    bundle: &MicroAppBundle,
) -> Vec<(LayoutAuditTheme, LayoutAuditReport)> {
    LayoutAuditTheme::ALL
        .iter()
        .map(|&t| (t, audit_micro_app_layout_guidelines(bundle, t)))
        .collect()
}

struct StaticTreeAuditCtx<'a> {
    palette: ThemeSurfacePalette,
    checked_nodes: usize,
    max_depth_seen: usize,
    min_contrast: &'a mut Option<f64>,
    violations: &'a mut Vec<LayoutViolation>,
    seen_fixes: &'a mut BTreeSet<String>,
    fixes: &'a mut Vec<String>,
}

fn require_non_empty_label(
    ctx: &mut StaticTreeAuditCtx<'_>,
    node_id: &str,
    field_name: &str,
    value: &str,
) {
    if value.trim().is_empty() {
        ctx.violations.push(LayoutViolation {
            kind: LayoutViolationKind::MissingAccessibleLabel,
            node_id: node_id.to_string(),
            peer_node_id: None,
            measured_value: None,
            threshold_value: None,
            message: format!(
                "Widget '{node_id}' has empty '{field_name}'; accessible label must be non-empty"
            ),
        });
        push_suggestion(
            ctx.seen_fixes,
            ctx.fixes,
            format!("Set a descriptive non-empty '{field_name}' on widget '{node_id}'"),
        );
    }
}

fn count_form_inputs_and_submit(children: &[UiNode]) -> (usize, bool) {
    let mut input_count = 0usize;
    let mut has_submit_button = false;
    for child in children {
        match child {
            UiNode::TextInput { .. }
            | UiNode::NumberInput { .. }
            | UiNode::Toggle { .. }
            | UiNode::Slider { .. }
            | UiNode::SegmentedControl { .. }
            | UiNode::DatePicker { .. } => {
                input_count += 1;
            }
            UiNode::Button { .. } | UiNode::VoicePromptButton { .. } => {
                has_submit_button = true;
            }
            UiNode::VStack { children, .. }
            | UiNode::HStack { children, .. }
            | UiNode::Grid { children, .. }
            | UiNode::Card { children, .. } => {
                let (sub_inputs, sub_btn) = count_form_inputs_and_submit(children);
                input_count += sub_inputs;
                has_submit_button |= sub_btn;
            }
            _ => {}
        }
    }
    (input_count, has_submit_button)
}

fn audit_grid_columns(
    ctx: &mut StaticTreeAuditCtx<'_>,
    id: &str,
    columns: Option<ResponsiveColumns>,
    min_item_width: Option<f32>,
) {
    let cols = columns.unwrap_or_default();
    let checks = [
        ("compact", cols.compact, MAX_GRID_COLS_COMPACT),
        ("flagship", cols.flagship, MAX_GRID_COLS_FLAGSHIP),
        ("foldable", cols.foldable, MAX_GRID_COLS_FOLDABLE),
        ("tablet", cols.tablet, MAX_GRID_COLS_TABLET),
    ];
    for (bp, actual, max_allowed) in checks {
        if actual > max_allowed {
            ctx.violations.push(LayoutViolation {
                kind: LayoutViolationKind::GridColumnOverflow,
                node_id: id.to_string(),
                peer_node_id: None,
                measured_value: Some(f64::from(actual)),
                threshold_value: Some(f64::from(max_allowed)),
                message: format!(
                    "Grid '{id}' configures {actual} columns on '{bp}' breakpoint (maximum {max_allowed})"
                ),
            });
            push_suggestion(
                ctx.seen_fixes,
                ctx.fixes,
                format!("Clamp Grid '{id}' {bp} columns from {actual} to <= {max_allowed}"),
            );
        }
    }

    if let Some(min_w) = min_item_width {
        if !min_w.is_finite() || min_w < MIN_GRID_ITEM_WIDTH {
            ctx.violations.push(LayoutViolation {
                kind: LayoutViolationKind::GridColumnOverflow,
                node_id: id.to_string(),
                peer_node_id: None,
                measured_value: Some(f64::from(min_w)),
                threshold_value: Some(f64::from(MIN_GRID_ITEM_WIDTH)),
                message: format!(
                    "Grid '{id}' min_item_width {min_w} is below ergonomic minimum {MIN_GRID_ITEM_WIDTH}pt"
                ),
            });
            push_suggestion(
                ctx.seen_fixes,
                ctx.fixes,
                format!("Increase Grid '{id}' min_item_width to >= {MIN_GRID_ITEM_WIDTH:.0}pt/dp"),
            );
        }
    }
}

fn audit_ui_node_recursive(node: &UiNode, depth: usize, ctx: &mut StaticTreeAuditCtx<'_>) {
    ctx.checked_nodes = ctx.checked_nodes.saturating_add(1);
    if depth > ctx.max_depth_seen {
        ctx.max_depth_seen = depth;
    }
    // Guard against pathological adversarial recursion beyond hard ceiling + 4.
    if depth > MAX_UI_TREE_DEPTH + 4 {
        return;
    }

    match node {
        UiNode::VStack { children, .. } => {
            for child in children {
                audit_ui_node_recursive(child, depth + 1, ctx);
            }
        }
        UiNode::HStack {
            id,
            wrap_on_compact,
            children,
            ..
        } => {
            if children.len() > 3 && *wrap_on_compact != Some(true) {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::CompactHorizontalSqueeze,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(children.len() as f64),
                    threshold_value: Some(3.0),
                    message: format!(
                        "HStack '{id}' places {} children horizontally without wrap_on_compact=true",
                        children.len()
                    ),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!(
                        "Enable wrap_on_compact: true on HStack '{id}' or convert to responsive Grid"
                    ),
                );
            }
            for child in children {
                audit_ui_node_recursive(child, depth + 1, ctx);
            }
        }
        UiNode::Grid {
            id,
            columns,
            min_item_width,
            children,
            ..
        } => {
            audit_grid_columns(ctx, id, *columns, *min_item_width);
            for child in children {
                audit_ui_node_recursive(child, depth + 1, ctx);
            }
        }
        UiNode::Card {
            id,
            title,
            children,
            ..
        } => {
            require_non_empty_label(ctx, id, "title", title);
            for child in children {
                audit_ui_node_recursive(child, depth + 1, ctx);
            }
        }
        UiNode::Text { id, content, .. } | UiNode::Markdown { id, content } => {
            require_non_empty_label(ctx, id, "content", content);
        }
        UiNode::Metric { id, label, .. } => {
            require_non_empty_label(ctx, id, "label", label);
        }
        UiNode::LineChart { id, title, .. }
        | UiNode::BarChart { id, title, .. }
        | UiNode::Checklist { id, title, .. } => {
            require_non_empty_label(ctx, id, "title", title);
        }
        UiNode::List { item_template, .. } => {
            audit_ui_node_recursive(item_template, depth + 1, ctx);
        }
        UiNode::Table { id, columns, .. } => {
            if columns.is_empty() {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::MissingAccessibleLabel,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(0.0),
                    threshold_value: Some(1.0),
                    message: format!("Table '{id}' declares zero columns"),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!("Add at least one labeled column to Table '{id}'"),
                );
            }
            for col in columns {
                require_non_empty_label(ctx, id, &format!("column.{}", col.key), &col.label);
            }
        }
        UiNode::Form {
            id,
            submit_action_id,
            children,
            ..
        } => {
            if submit_action_id.trim().is_empty() {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::FormErgonomics,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: None,
                    threshold_value: None,
                    message: format!("Form '{id}' is missing a non-empty submit_action_id"),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!("Bind Form '{id}' to a declared local SWL submit_action_id"),
                );
            }
            let (input_count, has_submit_btn) = count_form_inputs_and_submit(children);
            if children.is_empty() || input_count == 0 {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::FormErgonomics,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(input_count as f64),
                    threshold_value: Some(1.0),
                    message: format!(
                        "Form '{id}' contains {input_count} input controls; a mobile Form needs at least 1 input control"
                    ),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!("Add at least one labeled input control inside Form '{id}'"),
                );
            }
            if !has_submit_btn && !children.is_empty() {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::FormErgonomics,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(0.0),
                    threshold_value: Some(1.0),
                    message: format!(
                        "Form '{id}' lacks an explicit submit Button or VoicePromptButton for clear tap affordance"
                    ),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!("Include a primary submit Button inside Form '{id}'"),
                );
            }
            if input_count > MAX_UNGROUPED_FORM_INPUTS {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::FormErgonomics,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(input_count as f64),
                    threshold_value: Some(MAX_UNGROUPED_FORM_INPUTS as f64),
                    message: format!(
                        "Form '{id}' has {input_count} inputs (recommended <= {MAX_UNGROUPED_FORM_INPUTS} per form step for mobile ergonomics)"
                    ),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!(
                        "Chunk Form '{id}' into <= {MAX_UNGROUPED_FORM_INPUTS} fields per Card or TabGroup"
                    ),
                );
            }
            for child in children {
                audit_ui_node_recursive(child, depth + 1, ctx);
            }
        }
        UiNode::TextInput { id, label, .. }
        | UiNode::Toggle { id, label, .. }
        | UiNode::Button { id, label, .. }
        | UiNode::Timer { id, label, .. }
        | UiNode::VoicePromptButton { id, label, .. }
        | UiNode::NumberInput { id, label, .. }
        | UiNode::DatePicker { id, label, .. } => {
            require_non_empty_label(ctx, id, "label", label);
        }
        UiNode::Slider {
            id,
            label,
            min,
            max,
            step,
            ..
        } => {
            require_non_empty_label(ctx, id, "label", label);
            if !min.is_finite()
                || !max.is_finite()
                || !step.is_finite()
                || max <= min
                || *step <= 0.0
            {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::FormErgonomics,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(*step),
                    threshold_value: Some(0.0),
                    message: format!(
                        "Slider '{id}' has invalid bounds/step (min={min}, max={max}, step={step})"
                    ),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!("Ensure Slider '{id}' has finite min < max and step > 0"),
                );
            }
        }
        UiNode::ProgressBar {
            id,
            label,
            accent_hex,
            ..
        } => {
            require_non_empty_label(ctx, id, "label", label);
            if let Some(hex) = accent_hex.as_deref() {
                let mut sink = ContrastAuditSink {
                    palette: &ctx.palette,
                    min_contrast: ctx.min_contrast,
                    violations: ctx.violations,
                    seen_fixes: ctx.seen_fixes,
                    fixes: ctx.fixes,
                };
                check_color_against_surfaces(
                    id,
                    "progress_bar.accent_hex",
                    hex,
                    ctx.palette.min_ui_accent_contrast,
                    &mut sink,
                );
            }
        }
        UiNode::SegmentedControl {
            id, label, options, ..
        } => {
            require_non_empty_label(ctx, id, "label", label);
            if options.is_empty() || options.len() > MAX_SEGMENTED_CONTROL_OPTIONS {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::FormErgonomics,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(options.len() as f64),
                    threshold_value: Some(MAX_SEGMENTED_CONTROL_OPTIONS as f64),
                    message: format!(
                        "SegmentedControl '{id}' has {} options (HIG/Material 3 ergonomic range is 1..={MAX_SEGMENTED_CONTROL_OPTIONS})",
                        options.len()
                    ),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!(
                        "Keep SegmentedControl '{id}' to 2..={MAX_SEGMENTED_CONTROL_OPTIONS} concise options or use a List picker"
                    ),
                );
            }
        }
        UiNode::SearchBar {
            id, placeholder, ..
        } => {
            require_non_empty_label(ctx, id, "placeholder", placeholder);
        }
        UiNode::SuggestionChips {
            id,
            title,
            source_key,
            ..
        } => {
            if let Some(t) = title {
                require_non_empty_label(ctx, id, "title", t);
            } else {
                require_non_empty_label(ctx, id, "source_key", source_key);
            }
        }
        UiNode::KanbanBoard {
            id,
            title,
            collection,
            ..
        }
        | UiNode::FlashcardDeck {
            id,
            title,
            collection,
            ..
        } => {
            if let Some(t) = title {
                require_non_empty_label(ctx, id, "title", t);
            } else {
                require_non_empty_label(ctx, id, "collection", collection);
            }
        }
        UiNode::TabGroup { id, tabs, .. } => {
            if tabs.is_empty() {
                ctx.violations.push(LayoutViolation {
                    kind: LayoutViolationKind::MissingAccessibleLabel,
                    node_id: id.clone(),
                    peer_node_id: None,
                    measured_value: Some(0.0),
                    threshold_value: Some(1.0),
                    message: format!("TabGroup '{id}' contains zero tabs"),
                });
                push_suggestion(
                    ctx.seen_fixes,
                    ctx.fixes,
                    format!("Add at least one titled TabItem to TabGroup '{id}'"),
                );
            }
            for tab in tabs {
                require_non_empty_label(ctx, &tab.id, "tab.title", &tab.title);
                audit_ui_node_recursive(&tab.content, depth + 1, ctx);
            }
        }
    }
}

/// Compute the axis-aligned intersection area between two rendered rectangles (`0.0` if disjoint or touching).
fn rect_overlap_area(a: &RenderedLayoutNode, b: &RenderedLayoutNode) -> f32 {
    let overlap_w = (a.right().min(b.right()) - a.x.max(b.x)).max(0.0);
    let overlap_h = (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0.0);
    overlap_w * overlap_h
}

/// Compute the exact minimum edge-to-edge Euclidean gap between two axis-aligned rectangles (`0.0` if touching/overlapping).
fn rect_edge_gap(a: &RenderedLayoutNode, b: &RenderedLayoutNode) -> f32 {
    let dx = (a.x - b.right()).max(b.x - a.right()).max(0.0);
    let dy = (a.y - b.bottom()).max(b.y - a.bottom()).max(0.0);
    dx.hypot(dy)
}

/// Live post-layout visual positioning oracle auditing a rendered [`ViewportLayoutSnapshot`].
///
/// Enforces all 5 HIG / Material 3 visual geometry invariants:
/// 1. **Zero Safe-Area Encroachment / Viewport Bleed**: every interactive & text node lies strictly
///    inside `[safe.leading, viewport_width - safe.trailing] × [safe.top, viewport_height - safe.bottom]`.
/// 2. **Zero Sibling Overlap**: pairwise bounding-box intersection check across sibling nodes sharing
///    `parent_id` (`overlap_area == 0`).
/// 3. **Platform Touch-Target Floor**: interactive nodes `>= 44.0pt` (iOS/Web) or `>= 48.0dp` (Android)
///    in both width and height.
/// 4. **Destructive Action Guard Spacing**: any `destructive` control maintains `>= 8.0pt/dp`
///    edge-to-edge separation from adjacent interactive controls.
/// 5. **Text Overflow / Truncation Guard**: flags any node reporting `has_text_overflow == true`
///    (highlighting `font_scale >= 1.5` Dynamic Type and RTL layouts).
pub fn audit_rendered_viewport_geometry(snapshot: &ViewportLayoutSnapshot) -> LayoutAuditReport {
    let mut violations = Vec::new();
    let mut fixes = Vec::new();
    let mut seen_fixes = BTreeSet::new();
    let checked_nodes = snapshot.nodes.len();

    let unit = snapshot.platform.unit_label();
    let sa = snapshot.safe_area.sanitized();

    if !snapshot.viewport_width.is_finite()
        || !snapshot.viewport_height.is_finite()
        || snapshot.viewport_width <= 0.0
        || snapshot.viewport_height <= 0.0
    {
        violations.push(LayoutViolation {
            kind: LayoutViolationKind::InvalidGeometry,
            node_id: "viewport".to_string(),
            peer_node_id: None,
            measured_value: None,
            threshold_value: Some(1.0),
            message: format!(
                "Viewport dimensions ({} x {}) must be finite and positive",
                snapshot.viewport_width, snapshot.viewport_height
            ),
        });
        push_suggestion(
            &mut seen_fixes,
            &mut fixes,
            "Supply positive finite logical viewport dimensions before running layout audit"
                .to_string(),
        );
        return LayoutAuditReport {
            passed: false,
            min_contrast_ratio: None,
            checked_nodes,
            violations,
            auto_fix_suggestions: fixes,
        };
    }

    let safe_min_x = sa.leading;
    let safe_max_x = snapshot.viewport_width - sa.trailing;
    let safe_min_y = sa.top;
    let safe_max_y = snapshot.viewport_height - sa.bottom;
    let min_touch = snapshot.platform.min_touch_target();

    if safe_max_x <= safe_min_x || safe_max_y <= safe_min_y {
        violations.push(LayoutViolation {
            kind: LayoutViolationKind::InvalidGeometry,
            node_id: "viewport".to_string(),
            peer_node_id: None,
            measured_value: None,
            threshold_value: None,
            message: format!(
                "Safe-area insets ({sa:?}) leave zero usable area inside {}x{} viewport",
                snapshot.viewport_width, snapshot.viewport_height
            ),
        });
        push_suggestion(
            &mut seen_fixes,
            &mut fixes,
            "Verify OS safe-area inset values do not exceed viewport width/height".to_string(),
        );
    }

    // Track sibling indices grouped by parent_id (None => root sibling group).
    let mut sibling_groups: BTreeMap<Option<&str>, Vec<usize>> = BTreeMap::new();

    for (idx, node) in snapshot.nodes.iter().enumerate() {
        let valid_box = node.x.is_finite()
            && node.y.is_finite()
            && node.width.is_finite()
            && node.height.is_finite()
            && node.width >= 0.0
            && node.height >= 0.0;
        if !valid_box {
            violations.push(LayoutViolation {
                kind: LayoutViolationKind::InvalidGeometry,
                node_id: node.id.clone(),
                peer_node_id: None,
                measured_value: None,
                threshold_value: Some(0.0),
                message: format!(
                    "Node '{}' has non-finite or negative geometry (x={}, y={}, w={}, h={})",
                    node.id, node.x, node.y, node.width, node.height
                ),
            });
            push_suggestion(
                &mut seen_fixes,
                &mut fixes,
                format!(
                    "Ensure layout node '{}' emits finite non-negative bounds",
                    node.id
                ),
            );
            continue;
        }

        if !node.is_decorative_backdrop() {
            sibling_groups
                .entry(node.parent_id.as_deref())
                .or_default()
                .push(idx);
        }

        // Rule 1: Zero Safe-Area Encroachment / Viewport Bleed for interactive & text nodes.
        if node.requires_safe_area_containment() {
            let mut breached_edges: Vec<&'static str> = Vec::new();
            let mut max_encroach = 0.0f32;
            if node.x < safe_min_x - GEOM_EPS {
                breached_edges.push("leading");
                max_encroach = max_encroach.max(safe_min_x - node.x);
            }
            if node.right() > safe_max_x + GEOM_EPS {
                breached_edges.push("trailing");
                max_encroach = max_encroach.max(node.right() - safe_max_x);
            }
            if node.y < safe_min_y - GEOM_EPS {
                breached_edges.push("top");
                max_encroach = max_encroach.max(safe_min_y - node.y);
            }
            if node.bottom() > safe_max_y + GEOM_EPS {
                breached_edges.push("bottom");
                max_encroach = max_encroach.max(node.bottom() - safe_max_y);
            }
            if !breached_edges.is_empty() {
                violations.push(LayoutViolation {
                    kind: LayoutViolationKind::SafeAreaEncroachment,
                    node_id: node.id.clone(),
                    peer_node_id: None,
                    measured_value: Some(round2(f64::from(max_encroach))),
                    threshold_value: Some(0.0),
                    message: format!(
                        "Node '{}' ({}) encroaches safe-area/viewport on {:?} edge(s) by {:.2}{unit} (rect=[{:.1},{:.1}..{:.1},{:.1}], safe=[{:.1},{:.1}..{:.1},{:.1}])",
                        node.id,
                        node.role,
                        breached_edges,
                        max_encroach,
                        node.x,
                        node.y,
                        node.right(),
                        node.bottom(),
                        safe_min_x,
                        safe_min_y,
                        safe_max_x,
                        safe_max_y
                    ),
                });
                push_suggestion(
                    &mut seen_fixes,
                    &mut fixes,
                    format!(
                        "Apply safe-area padding on {:?} edge(s) so '{}' stays strictly inside [{:.0}..{:.0}] x [{:.0}..{:.0}]",
                        breached_edges, node.id, safe_min_x, safe_max_x, safe_min_y, safe_max_y
                    ),
                );
            }
        }

        // Rule 3: Platform Touch-Target Floor (>= 44pt iOS/Web, >= 48dp Android).
        if node.interactive {
            let min_dim = node.width.min(node.height);
            if min_dim < min_touch - GEOM_EPS {
                violations.push(LayoutViolation {
                    kind: LayoutViolationKind::TouchTargetTooSmall,
                    node_id: node.id.clone(),
                    peer_node_id: None,
                    measured_value: Some(round2(f64::from(min_dim))),
                    threshold_value: Some(f64::from(min_touch)),
                    message: format!(
                        "Interactive node '{}' ({}) measures {:.1}x{:.1}{unit}, below {:?} floor of {:.0}x{:.0}{unit}",
                        node.id,
                        node.role,
                        node.width,
                        node.height,
                        snapshot.platform,
                        min_touch,
                        min_touch
                    ),
                });
                push_suggestion(
                    &mut seen_fixes,
                    &mut fixes,
                    format!(
                        "Expand hit target of '{}' to at least {:.0}x{:.0}{unit} (contentShape / minimumInteractiveComponentSize)",
                        node.id, min_touch, min_touch
                    ),
                );
            }
        }

        // Rule 5: Text Overflow / Truncation Guard (especially at Dynamic Type >= 1.5x or RTL).
        if node.has_text_overflow {
            let scale = if snapshot.font_scale.is_finite() && snapshot.font_scale > 0.0 {
                snapshot.font_scale
            } else {
                1.0
            };
            let dynamic_type_note = if scale >= 1.5 {
                format!(" at Dynamic Type font_scale={scale:.2}x")
            } else {
                format!(" at font_scale={scale:.2}x")
            };
            let rtl_note = if snapshot.is_rtl { " (RTL layout)" } else { "" };
            violations.push(LayoutViolation {
                kind: LayoutViolationKind::TextOverflow,
                node_id: node.id.clone(),
                peer_node_id: None,
                measured_value: Some(round2(f64::from(scale))),
                threshold_value: Some(0.0),
                message: format!(
                    "Node '{}' ({}) reported text truncation/overflow{dynamic_type_note}{rtl_note}",
                    node.id, node.role
                ),
            });
            let fix_hint = if scale >= 1.5 {
                format!(
                    "Allow multi-line wrapping (`lineLimit(nil)` / `softWrap=true`) and flexible vertical growth on '{}' for font_scale={scale:.2}x",
                    node.id
                )
            } else if snapshot.is_rtl {
                format!(
                    "Enable natural RTL text alignment and multi-line wrapping on '{}' to prevent clipping",
                    node.id
                )
            } else {
                format!(
                    "Allow multi-line wrapping or widen container for '{}' to eliminate text truncation",
                    node.id
                )
            };
            push_suggestion(&mut seen_fixes, &mut fixes, fix_hint);
        }
    }

    // Rule 2: Zero Sibling Overlap across nodes sharing `parent_id`.
    for indices in sibling_groups.values() {
        for i in 0..indices.len() {
            let a = &snapshot.nodes[indices[i]];
            for &j_idx in &indices[(i + 1)..] {
                let b = &snapshot.nodes[j_idx];
                let area = rect_overlap_area(a, b);
                if area > GEOM_EPS {
                    violations.push(LayoutViolation {
                        kind: LayoutViolationKind::SiblingOverlap,
                        node_id: a.id.clone(),
                        peer_node_id: Some(b.id.clone()),
                        measured_value: Some(round2(f64::from(area))),
                        threshold_value: Some(0.0),
                        message: format!(
                            "Sibling nodes '{}' and '{}' overlap by {:.2} {unit}^2",
                            a.id, b.id, area
                        ),
                    });
                    push_suggestion(
                        &mut seen_fixes,
                        &mut fixes,
                        format!(
                            "Separate sibling nodes '{}' and '{}' using stack spacing or vertical wrapping so overlap_area == 0",
                            a.id, b.id
                        ),
                    );
                }
            }
        }
    }

    // Rule 4: Destructive Action Guard Spacing (>= 8.0pt/dp from adjacent interactive controls).
    let mut destructive_pairs_reported: BTreeSet<(String, String)> = BTreeSet::new();
    for (i, d) in snapshot.nodes.iter().enumerate() {
        if !d.destructive {
            continue;
        }
        if !(d.x.is_finite() && d.y.is_finite() && d.width.is_finite() && d.height.is_finite()) {
            continue;
        }
        for (j, peer) in snapshot.nodes.iter().enumerate() {
            if i == j || !peer.interactive {
                continue;
            }
            if !(peer.x.is_finite()
                && peer.y.is_finite()
                && peer.width.is_finite()
                && peer.height.is_finite())
            {
                continue;
            }
            // Ignore parent/child containment relationships (e.g., destructive button inside a clickable Card).
            if d.parent_id.as_deref() == Some(peer.id.as_str())
                || peer.parent_id.as_deref() == Some(d.id.as_str())
            {
                continue;
            }
            let gap = rect_edge_gap(d, peer);
            if gap < DESTRUCTIVE_ACTION_MIN_GAP - GEOM_EPS {
                let pair_key = if d.id <= peer.id {
                    (d.id.clone(), peer.id.clone())
                } else {
                    (peer.id.clone(), d.id.clone())
                };
                if destructive_pairs_reported.insert(pair_key) {
                    violations.push(LayoutViolation {
                        kind: LayoutViolationKind::DestructiveActionProximity,
                        node_id: d.id.clone(),
                        peer_node_id: Some(peer.id.clone()),
                        measured_value: Some(round2(f64::from(gap))),
                        threshold_value: Some(f64::from(DESTRUCTIVE_ACTION_MIN_GAP)),
                        message: format!(
                            "Destructive control '{}' is only {:.2}{unit} from interactive control '{}' (minimum {:.0}{unit} guard spacing)",
                            d.id, gap, peer.id, DESTRUCTIVE_ACTION_MIN_GAP
                        ),
                    });
                    push_suggestion(
                        &mut seen_fixes,
                        &mut fixes,
                        format!(
                            "Insert >= {:.0}{unit} spacer between destructive '{}' and adjacent interactive '{}'",
                            DESTRUCTIVE_ACTION_MIN_GAP, d.id, peer.id
                        ),
                    );
                }
            }
        }
    }

    LayoutAuditReport {
        passed: violations.is_empty(),
        min_contrast_ratio: None,
        checked_nodes,
        violations,
        auto_fix_suggestions: fixes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::micro_app::{
        AmbientCurveBackdrop, CurvePolarity, GuardrailCheck, GuardrailRule, SwlAction,
        SwlMobileWorkflow, SwlTrigger, TabItem, TableColumn,
    };

    fn sample_compliant_bundle() -> MicroAppBundle {
        MicroAppBundle {
            id: "hydration_lab".to_string(),
            title: "Hydration Tracker".to_string(),
            version: 1,
            description: "Local daily water intake tracker".to_string(),
            accent_hex: Some("#60A5FA".to_string()),
            layout_template: None,
            ambient_curve: Some(AmbientCurveBackdrop {
                normalized_points: vec![0.2, 0.5, 0.8],
                polarity: CurvePolarity::Rising,
                intensity: 0.12,
                observed_subject: Some("water_ml".to_string()),
                window_label: Some("7d".to_string()),
            }),
            swl_workflow: SwlMobileWorkflow {
                name: "hydration_wf".to_string(),
                triggers: vec![SwlTrigger::ButtonTap {
                    button_id: "btn_add".to_string(),
                    action_id: "append_water".to_string(),
                }],
                actions: vec![SwlAction::AppendRecord {
                    id: "append_water".to_string(),
                    collection: "logs".to_string(),
                    fields: vec!["ml".to_string()],
                }],
                guardrails: vec![
                    GuardrailRule {
                        id: "gr_airgap".to_string(),
                        description: "No egress".to_string(),
                        check: GuardrailCheck::ForbidNetworkEgress,
                    },
                    GuardrailRule {
                        id: "gr_local".to_string(),
                        description: "Local only".to_string(),
                        check: GuardrailCheck::RequireLocalStorageOnly,
                    },
                ],
            },
            ui_tree: UiNode::VStack {
                id: "root".to_string(),
                spacing: Some(12),
                children: vec![
                    UiNode::Grid {
                        id: "kpi_grid".to_string(),
                        columns: Some(ResponsiveColumns {
                            compact: 1,
                            flagship: 2,
                            foldable: 3,
                            tablet: 4,
                        }),
                        min_item_width: Some(150.0),
                        spacing: Some(12.0),
                        spans: None,
                        children: vec![
                            UiNode::Metric {
                                id: "m_today".to_string(),
                                label: "Today".to_string(),
                                value_key: "total_ml".to_string(),
                                unit: Some("ml".to_string()),
                                trend_key: None,
                            },
                            UiNode::ProgressBar {
                                id: "p_goal".to_string(),
                                label: "Daily Goal".to_string(),
                                value_key: "total_ml".to_string(),
                                goal: 2000.0,
                                unit: Some("ml".to_string()),
                                accent_hex: Some("#93C5FD".to_string()),
                            },
                        ],
                    },
                    UiNode::Form {
                        id: "f_log".to_string(),
                        title: Some("Log Water".to_string()),
                        submit_action_id: "append_water".to_string(),
                        children: vec![
                            UiNode::Slider {
                                id: "s_ml".to_string(),
                                label: "Amount".to_string(),
                                field: "ml".to_string(),
                                min: 50.0,
                                max: 1000.0,
                                step: 50.0,
                                value: 250.0,
                                unit: Some("ml".to_string()),
                                action_id: None,
                            },
                            UiNode::Button {
                                id: "btn_add".to_string(),
                                label: "Add Water".to_string(),
                                action_id: "append_water".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    },
                ],
            },
            created_by_model: "lfm3-1.7b-gsq-1gb".to_string(),
            kv_precision: "GsqQ4_0".to_string(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_node(
        id: &str,
        role: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        interactive: bool,
        destructive: bool,
        parent_id: Option<&str>,
    ) -> RenderedLayoutNode {
        RenderedLayoutNode {
            id: id.to_string(),
            role: role.to_string(),
            x,
            y,
            width,
            height,
            interactive,
            destructive,
            parent_id: parent_id.map(ToString::to_string),
            has_text_overflow: false,
            label: id.to_string(),
        }
    }

    #[test]
    fn wcag_2_1_srgb_contrast_ratio_matches_canonical_values() {
        let bw = contrast_ratio_hex("#FFFFFF", "#000000").expect("white on black");
        assert!((bw - 21.0).abs() < 1e-6, "expected 21.0, got {bw}");

        let same = contrast_ratio_hex("#3B82F6", "#3B82F6").expect("identical");
        assert!((same - 1.0).abs() < 1e-6);

        // #767676 on #FFFFFF is the canonical WCAG AA 4.54:1 boundary gray.
        let gray = contrast_ratio_hex("#767676", "#FFFFFF").expect("767676 on white");
        assert!((4.5..4.6).contains(&gray), "expected ~4.54, got {gray}");

        // Shorthand 3-digit hex & symmetry check.
        assert_eq!(
            contrast_ratio_hex("#FFF", "#000"),
            contrast_ratio_hex("#000000", "#FFFFFF")
        );
        assert!(contrast_ratio_hex("not-a-color", "#FFFFFF").is_none());

        // Every default Selfware Mobile theme palette must satisfy its own WCAG contrast floor.
        for theme in LayoutAuditTheme::ALL {
            let p = theme.palette();
            for (_, bg) in p.surfaces() {
                let primary_cr = contrast_ratio_hex(p.text_primary_hex, bg).unwrap();
                let muted_cr = contrast_ratio_hex(p.text_muted_hex, bg).unwrap();
                let accent_cr = contrast_ratio_hex(p.default_accent_hex, bg).unwrap();
                assert!(
                    primary_cr >= p.min_body_contrast,
                    "{theme:?} primary text {primary_cr:.2} < {}",
                    p.min_body_contrast
                );
                assert!(
                    muted_cr >= p.min_body_contrast,
                    "{theme:?} muted text {muted_cr:.2} < {}",
                    p.min_body_contrast
                );
                assert!(
                    accent_cr >= p.min_ui_accent_contrast,
                    "{theme:?} accent {accent_cr:.2} < {}",
                    p.min_ui_accent_contrast
                );
            }
        }
    }

    #[test]
    fn static_audit_passes_compliant_bundle_and_catches_contrast_grid_form_and_label_violations() {
        let good = sample_compliant_bundle();
        let dark_rep = audit_micro_app_layout_guidelines(&good, LayoutAuditTheme::Dark);
        assert!(
            dark_rep.passed,
            "expected pass, got: {:?}",
            dark_rep.violations
        );
        assert!(dark_rep.checked_nodes >= 6);
        assert!(dark_rep.min_contrast_ratio.unwrap_or(0.0) >= 3.0);

        // High-contrast theme enforces >= 7.0:1: #60A5FA on #121212 is >= 7.0:1, while #3B82F6 fails AAA!
        let mut hc_fail = good.clone();
        hc_fail.accent_hex = Some("#3B82F6".to_string());
        let hc_rep = audit_micro_app_layout_guidelines(&hc_fail, LayoutAuditTheme::HcA11y);
        assert!(!hc_rep.passed);
        assert!(hc_rep.violations.iter().any(
            |v| v.kind == LayoutViolationKind::ContrastTooLow && v.threshold_value == Some(7.0)
        ));
        assert!(!hc_rep.auto_fix_suggestions.is_empty());

        // Low-contrast accent (#1E293B on dark #161B22) must fail dark & night_recovery.
        let mut dim = good.clone();
        dim.accent_hex = Some("#1E293B".to_string());
        let dim_dark = audit_micro_app_layout_guidelines(&dim, LayoutAuditTheme::Dark);
        assert!(!dim_dark.passed);
        assert!(dim_dark
            .violations
            .iter()
            .any(|v| v.kind == LayoutViolationKind::ContrastTooLow));
        let dim_night = audit_micro_app_layout_guidelines(&dim, LayoutAuditTheme::NightRecovery);
        assert!(!dim_night.passed);

        // Light theme catches pale accent (#CBD5E1 on #FFFFFF).
        let mut pale = good.clone();
        pale.accent_hex = Some("#CBD5E1".to_string());
        let pale_light = audit_micro_app_layout_guidelines(&pale, LayoutAuditTheme::Light);
        assert!(!pale_light.passed);
        assert!(pale_light
            .violations
            .iter()
            .any(|v| v.kind == LayoutViolationKind::ContrastTooLow));

        // Grid column overflow + empty accessible labels + bad Form ergonomics + HStack squeeze.
        let mut broken = sample_compliant_bundle();
        broken.title = "   ".to_string();
        broken.ui_tree = UiNode::VStack {
            id: "root".to_string(),
            spacing: Some(8),
            children: vec![
                UiNode::Grid {
                    id: "bad_grid".to_string(),
                    columns: Some(ResponsiveColumns {
                        compact: 3,  // > 2
                        flagship: 3, // > 2
                        foldable: 4, // > 3
                        tablet: 6,   // > 4
                    }),
                    min_item_width: Some(80.0), // < 120
                    spacing: Some(8.0),
                    spans: None,
                    children: vec![UiNode::Text {
                        id: "empty_txt".to_string(),
                        content: "".to_string(),
                        style: None,
                    }],
                },
                UiNode::Form {
                    id: "empty_form".to_string(),
                    title: None,
                    submit_action_id: "".to_string(),
                    children: vec![],
                },
                UiNode::HStack {
                    id: "cramped_row".to_string(),
                    spacing: Some(4),
                    wrap_on_compact: Some(false),
                    children: vec![
                        UiNode::Button {
                            id: "b1".to_string(),
                            label: "A".to_string(),
                            action_id: "append_water".to_string(),
                            style: None,
                        },
                        UiNode::Button {
                            id: "b2".to_string(),
                            label: "B".to_string(),
                            action_id: "append_water".to_string(),
                            style: None,
                        },
                        UiNode::Button {
                            id: "b3".to_string(),
                            label: "C".to_string(),
                            action_id: "append_water".to_string(),
                            style: None,
                        },
                        UiNode::Button {
                            id: "b4".to_string(),
                            label: "D".to_string(),
                            action_id: "append_water".to_string(),
                            style: None,
                        },
                    ],
                },
                UiNode::Table {
                    id: "tbl".to_string(),
                    title: None,
                    collection_key: "logs".to_string(),
                    columns: vec![TableColumn {
                        key: "ml".to_string(),
                        label: "".to_string(),
                    }],
                },
                UiNode::TabGroup {
                    id: "tabs".to_string(),
                    tabs: vec![TabItem {
                        id: "t1".to_string(),
                        title: "".to_string(),
                        icon: None,
                        content: Box::new(UiNode::SegmentedControl {
                            id: "seg".to_string(),
                            label: "Choice".to_string(),
                            field: "c".to_string(),
                            options: vec![
                                "1".into(),
                                "2".into(),
                                "3".into(),
                                "4".into(),
                                "5".into(),
                                "6".into(),
                            ],
                            selected: None,
                            action_id: None,
                        }),
                    }],
                    active_tab_id: None,
                },
            ],
        };

        let bad_rep = audit_micro_app_layout_guidelines(&broken, LayoutAuditTheme::Dark);
        assert!(!bad_rep.passed);
        assert!(bad_rep
            .violations
            .iter()
            .any(|v| v.kind == LayoutViolationKind::GridColumnOverflow));
        assert!(bad_rep
            .violations
            .iter()
            .any(|v| v.kind == LayoutViolationKind::FormErgonomics));
        assert!(bad_rep
            .violations
            .iter()
            .any(|v| v.kind == LayoutViolationKind::CompactHorizontalSqueeze));
        assert!(bad_rep
            .violations
            .iter()
            .any(|v| v.kind == LayoutViolationKind::MissingAccessibleLabel));
    }

    #[test]
    fn static_audit_enforces_tree_depth_and_node_count_bounds() {
        let mut deep_node = UiNode::Text {
            id: "leaf".to_string(),
            content: "Deep".to_string(),
            style: None,
        };
        for i in 0..=MAX_UI_TREE_DEPTH {
            deep_node = UiNode::VStack {
                id: format!("v_{i}"),
                spacing: Some(4),
                children: vec![deep_node],
            };
        }
        let mut bundle = sample_compliant_bundle();
        bundle.ui_tree = deep_node;
        let rep = audit_micro_app_layout_guidelines(&bundle, LayoutAuditTheme::Dark);
        assert!(!rep.passed);
        assert!(rep
            .violations
            .iter()
            .any(|v| v.kind == LayoutViolationKind::TreeDepthExceeded));
    }

    #[test]
    fn live_geometry_oracle_passes_clean_ios_and_android_layouts() {
        let ios_snap = ViewportLayoutSnapshot {
            platform: ViewportPlatform::Ios,
            viewport_width: 393.0,
            viewport_height: 852.0,
            safe_area: SafeAreaInsets {
                top: 59.0,
                bottom: 34.0,
                leading: 0.0,
                trailing: 0.0,
            },
            font_scale: 1.0,
            is_rtl: false,
            nodes: vec![
                // Full-bleed decorative backdrop is exempt from safe-area/overlap checks.
                make_node(
                    "ambient_bg",
                    "ambient_curve",
                    0.0,
                    0.0,
                    393.0,
                    852.0,
                    false,
                    false,
                    None,
                ),
                make_node(
                    "title",
                    "text",
                    16.0,
                    64.0,
                    361.0,
                    32.0,
                    false,
                    false,
                    Some("root"),
                ),
                make_node(
                    "btn_save",
                    "button",
                    16.0,
                    112.0,
                    170.0,
                    44.0,
                    true,
                    false,
                    Some("actions"),
                ),
                make_node(
                    "btn_delete",
                    "button",
                    198.0,
                    112.0,
                    170.0,
                    44.0,
                    true,
                    true,
                    Some("actions"),
                ),
            ],
        };
        let ios_rep = audit_rendered_viewport_geometry(&ios_snap);
        assert!(
            ios_rep.passed,
            "expected clean iOS pass, got: {:?}",
            ios_rep.violations
        );
        assert_eq!(ios_rep.checked_nodes, 4);

        // Android requires 48dp touch target floor.
        let android_snap = ViewportLayoutSnapshot {
            platform: ViewportPlatform::Android,
            viewport_width: 412.0,
            viewport_height: 915.0,
            safe_area: SafeAreaInsets {
                top: 32.0,
                bottom: 24.0,
                leading: 0.0,
                trailing: 0.0,
            },
            font_scale: 1.25,
            is_rtl: false,
            nodes: vec![
                make_node(
                    "btn_ok",
                    "button",
                    16.0,
                    48.0,
                    180.0,
                    48.0,
                    true,
                    false,
                    Some("row"),
                ),
                make_node(
                    "btn_wipe",
                    "button",
                    208.0,
                    48.0,
                    180.0,
                    48.0,
                    true,
                    true,
                    Some("row"),
                ),
            ],
        };
        let android_rep = audit_rendered_viewport_geometry(&android_snap);
        assert!(
            android_rep.passed,
            "expected clean Android pass, got: {:?}",
            android_rep.violations
        );
    }

    #[test]
    fn live_geometry_oracle_catches_all_five_visual_defect_classes() {
        let mut overflow_node = make_node(
            "lbl_rtl_overflow",
            "text",
            16.0,
            260.0,
            220.0,
            28.0,
            false,
            false,
            Some("root"),
        );
        overflow_node.has_text_overflow = true;

        let bad_snap = ViewportLayoutSnapshot {
            platform: ViewportPlatform::Android,
            viewport_width: 390.0,
            viewport_height: 844.0,
            safe_area: SafeAreaInsets {
                top: 48.0,
                bottom: 34.0,
                leading: 12.0,
                trailing: 12.0,
            },
            font_scale: 2.0,
            is_rtl: true,
            nodes: vec![
                // 1. Safe-area encroachment (y = 20 < top 48) + bleed past trailing edge (x + w = 395 > 378).
                make_node(
                    "notch_hit",
                    "text",
                    200.0,
                    20.0,
                    195.0,
                    24.0,
                    false,
                    false,
                    Some("root"),
                ),
                // 2. Sibling overlap (card_a & card_b share parent "cards" and intersect by 40x40 = 1600).
                make_node(
                    "card_a",
                    "card",
                    16.0,
                    80.0,
                    160.0,
                    80.0,
                    false,
                    false,
                    Some("cards"),
                ),
                make_node(
                    "card_b",
                    "card",
                    136.0,
                    120.0,
                    160.0,
                    80.0,
                    false,
                    false,
                    Some("cards"),
                ),
                // 3. Touch target too small for Android (44x44 < 48dp floor!)
                // 4. AND destructive button sits only 4dp from btn_primary (< 8dp floor!)
                make_node(
                    "btn_primary",
                    "button",
                    16.0,
                    204.0,
                    120.0,
                    44.0,
                    true,
                    false,
                    Some("bar"),
                ),
                make_node(
                    "btn_shred",
                    "button",
                    140.0,
                    204.0,
                    120.0,
                    48.0,
                    true,
                    true,
                    Some("bar"),
                ),
                // 5. Text overflow at font_scale=2.0 + RTL.
                overflow_node,
            ],
        };

        let rep = audit_rendered_viewport_geometry(&bad_snap);
        assert!(!rep.passed);
        assert_eq!(rep.checked_nodes, 6);

        assert!(rep.violations.iter().any(
            |v| v.kind == LayoutViolationKind::SafeAreaEncroachment && v.node_id == "notch_hit"
        ));
        assert!(rep.violations.iter().any(|v| {
            v.kind == LayoutViolationKind::SiblingOverlap
                && v.node_id == "card_a"
                && v.peer_node_id.as_deref() == Some("card_b")
                && v.measured_value == Some(1600.0)
        }));
        assert!(rep.violations.iter().any(|v| {
            v.kind == LayoutViolationKind::TouchTargetTooSmall
                && v.node_id == "btn_primary"
                && v.threshold_value == Some(48.0)
        }));
        assert!(rep.violations.iter().any(|v| {
            v.kind == LayoutViolationKind::DestructiveActionProximity
                && v.node_id == "btn_shred"
                && v.peer_node_id.as_deref() == Some("btn_primary")
                && v.measured_value == Some(4.0)
        }));
        assert!(rep.violations.iter().any(|v| {
            v.kind == LayoutViolationKind::TextOverflow
                && v.node_id == "lbl_rtl_overflow"
                && v.message.contains("2.00x")
                && v.message.contains("RTL")
        }));
        assert!(rep.auto_fix_suggestions.len() >= 5);

        // JSON serialization roundtrip works cleanly for FFI/Swift/Kotlin bridges.
        let encoded = serde_json::to_string(&rep).expect("serialize LayoutAuditReport");
        let decoded: LayoutAuditReport =
            serde_json::from_str(&encoded).expect("deserialize LayoutAuditReport");
        assert_eq!(decoded, rep);
    }

    #[test]
    fn ios_44pt_touch_floor_passes_44_and_rejects_43_and_web_matches_44() {
        for platform in [ViewportPlatform::Ios, ViewportPlatform::Web] {
            let pass_snap = ViewportLayoutSnapshot {
                platform,
                viewport_width: 390.0,
                viewport_height: 844.0,
                safe_area: SafeAreaInsets::default(),
                font_scale: 1.0,
                is_rtl: false,
                nodes: vec![make_node(
                    "tap_44",
                    "button",
                    16.0,
                    16.0,
                    44.0,
                    44.0,
                    true,
                    false,
                    Some("root"),
                )],
            };
            assert!(audit_rendered_viewport_geometry(&pass_snap).passed);

            let fail_snap = ViewportLayoutSnapshot {
                nodes: vec![make_node(
                    "tap_43",
                    "button",
                    16.0,
                    16.0,
                    43.5,
                    44.0,
                    true,
                    false,
                    Some("root"),
                )],
                ..pass_snap
            };
            let rep = audit_rendered_viewport_geometry(&fail_snap);
            assert!(!rep.passed);
            assert!(rep
                .violations
                .iter()
                .any(|v| v.kind == LayoutViolationKind::TouchTargetTooSmall));
        }
    }
}
