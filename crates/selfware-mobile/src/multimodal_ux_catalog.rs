//! Multimodal Offline Use-Case Blueprints, Day/Night Expressive & Tinted Glass Styles,
//! Device-Adaptive Substitution Engine, and Ergonomic / Haptic Validators.
//!
//! Strictly offline (`0 B` cloud egress, [`PrivacyMode::SovereignDeviceOnly`]) pure-Rust
//! catalog and verification layer for next-generation mobile UX across iOS 26/27 and
//! Android 16/17:
//!
//! 1. **6 Measured Day & Night Visual Styles ([`list_multimodal_styles`], [`validate_style_legibility`]):**
//!    - [`MultimodalStyleId::TintedLiquidGlassDay`]: light translucent glass with enforced
//!      `glass_tint_opacity` clamped to `0.72..=0.96`, `reduce_transparency` & `increase_contrast`
//!      overrides, and `>= 5.5:1` text contrast (preventing the iOS 26 beta `1.5:1` failure).
//!    - [`MultimodalStyleId::TintedLiquidGlassNocturne`]: dark obsidian frosted glass with
//!      `surface_luminance <= 0.025`, `glass_tint_opacity >= 0.78`, and `>= 6.0:1` text contrast.
//!    - [`MultimodalStyleId::Material3ExpressiveSpringDay`] &
//!      [`MultimodalStyleId::Material3ExpressiveSpringNight`]: Android 16/17 Material 3 Expressive
//!      with spring physics tokens (`ExpressiveFast`, `ExpressiveDefault`, `StandardCalm`), bold
//!      variable-axis container hierarchy, and night surface luminance `<= 0.022`.
//!    - [`MultimodalStyleId::BedtimeGrayscaleCircadianNight`]: desaturated zero-glare sleep
//!      hygiene mode (`surface_luminance <= 0.018`, chroma saturation `<= 0.06`) with optional
//!      warm Sunrise ramp.
//!    - [`MultimodalStyleId::ArchivalEInkSunlightDay`]: high-contrast daylight paper
//!      (`surface_luminance >= 0.88`, `>= 9.0:1` contrast).
//!
//! 2. **6 High-Impact Multimodal Offline Use-Case Blueprints ([`list_multimodal_use_cases`]):**
//!    - `live_journey_glance`
//!    - `notification_triage_focus`
//!    - `offline_voice_capture_studio`
//!    - `sovereign_passkey_nfc_airlock`
//!    - `ambient_home_routines_dock`
//!    - `curb_cut_sensory_companion`
//!
//! 3. **Device-Adaptive Resolution & Fail-Closed Validators:**
//!    - [`adapt_multimodal_use_case_for_device`]: hardware-adaptive interface substitutions
//!      (`!nfc -> camera_optical_qr`, `!barometer -> manual_symptom_log`,
//!      `!haptics -> visual_pulse`, `!uwb -> bluetooth_rssi_chime`,
//!      `!gms -> sovereign_local_vault`) and form-factor layouts (`Compact` bottom thumb-arc
//!      controls vs `Tablet` split pane).
//!    - [`validate_touch_ergonomics`]: Hoober's inverted Fitts's Law (`Center >= 44.0`,
//!      `Edge >= 48.0`, `Corner >= 52.0`).
//!    - [`validate_semantic_haptic`]: blocks semantic haptic misuse (e.g. `Confirm`/`Success` on
//!      generic scroll or neutral tap).
//!    - [`validate_notification_summary_policy`]: hard-locks AI summaries off for
//!      `breaking_news`, `banking`, `medical`, and `legal` (BBC 19% AI-summary factual-error
//!      safeguard).
//!    - [`validate_haptic_envelope`]: verifies continuous haptic detent curves
//!      (`min_control_point_spacing_ms >= 20`, `min_control_points >= 16` for waveforms).

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::privacy::PrivacyMode;

// ============================================================================
// Canonical Constants
// ============================================================================

/// Exact count of canonical Day & Night multimodal visual styles (`6`).
pub const CANONICAL_MULTIMODAL_STYLE_COUNT: usize = 6;

/// Exact count of canonical multimodal offline use-case blueprints (`6`).
pub const CANONICAL_MULTIMODAL_USE_CASE_COUNT: usize = 6;

/// Global hard ceiling for relative sRGB luminance on night surfaces (`0.03`).
pub const NIGHT_SURFACE_LUMINANCE_MAX: f64 = 0.03;

/// Global hard floor for relative sRGB luminance on day surfaces (`0.80`).
pub const DAY_SURFACE_LUMINANCE_MIN: f64 = 0.80;

/// Style-specific surface luminance ceiling for `TintedLiquidGlassNocturne` (`0.025`).
pub const NOCTURNE_GLASS_LUMINANCE_MAX: f64 = 0.025;

/// Style-specific surface luminance ceiling for `Material3ExpressiveSpringNight` (`0.022`).
pub const M3_EXPRESSIVE_NIGHT_LUMINANCE_MAX: f64 = 0.022;

/// Style-specific surface luminance ceiling for `BedtimeGrayscaleCircadianNight` (`0.018`).
pub const BEDTIME_GRAYSCALE_LUMINANCE_MAX: f64 = 0.018;

/// Style-specific chroma saturation ceiling for `BedtimeGrayscaleCircadianNight` (`0.06`).
pub const BEDTIME_GRAYSCALE_CHROMA_MAX: f64 = 0.06;

/// Style-specific surface luminance floor for `ArchivalEInkSunlightDay` (`0.88`).
pub const ARCHIVAL_EINK_LUMINANCE_MIN: f64 = 0.88;

/// Global minimum WCAG 2.1 text and CTA contrast ratio (`4.5:1`).
pub const WCAG_MIN_TEXT_CTA_CONTRAST: f64 = 4.5;

/// Minimum text contrast ratio guaranteed by `TintedLiquidGlassDay` (`5.5:1`).
pub const LIQUID_GLASS_DAY_MIN_CONTRAST: f64 = 5.5;

/// Minimum text contrast ratio guaranteed by `TintedLiquidGlassNocturne` (`6.0:1`).
pub const LIQUID_GLASS_NOCTURNE_MIN_CONTRAST: f64 = 6.0;

/// Minimum text/CTA contrast ratio enforced when OS `increase_contrast` is active (`7.0:1`, WCAG AAA).
pub const INCREASE_CONTRAST_AAA_MIN: f64 = 7.0;

/// Minimum contrast ratio guaranteed by `ArchivalEInkSunlightDay` (`9.0:1`).
pub const ARCHIVAL_EINK_MIN_CONTRAST: f64 = 9.0;

/// Global minimum translucent glass tint opacity when `reduce_transparency` is off (`0.72`).
pub const LIQUID_GLASS_DAY_MIN_OPACITY: f32 = 0.72;

/// Minimum translucent glass tint opacity for `TintedLiquidGlassNocturne` (`0.78`).
pub const LIQUID_GLASS_NOCTURNE_MIN_OPACITY: f32 = 0.78;

/// Maximum translucent glass tint opacity before solid matte fallback (`0.96`).
pub const LIQUID_GLASS_MAX_OPACITY: f32 = 0.96;

/// Hoober's inverted Fitts's Law minimum touch target size in screen center (`44.0 pt/dp`).
pub const HOOBER_CENTER_MIN_DP_OR_PT: f32 = 44.0;

/// Hoober's inverted Fitts's Law minimum touch target size along screen edges (`48.0 pt/dp`).
pub const HOOBER_EDGE_MIN_DP_OR_PT: f32 = 48.0;

/// Hoober's inverted Fitts's Law minimum touch target size in screen corners (`52.0 pt/dp`).
pub const HOOBER_CORNER_MIN_DP_OR_PT: f32 = 52.0;

/// Minimum temporal spacing in milliseconds between adjacent haptic envelope control points (`20 ms`).
pub const MIN_HAPTIC_CONTROL_POINT_SPACING_MS: u32 = 20;

/// Minimum number of control points required for continuous waveform haptic envelopes (`16`).
pub const MIN_WAVEFORM_ENVELOPE_CONTROL_POINTS: usize = 16;

/// Maximum concurrent Dynamic Island / Live Activity slots supported by `live_journey_glance` (`3`).
pub const MAX_DYNAMIC_ISLAND_SLOTS: u8 = 3;

/// Hard-locked notification domains where AI summarization is unconditionally blocked
/// (enforcing the BBC 19% AI-summary factual-error safeguard).
pub const AI_SUMMARY_BLOCKED_DOMAINS: [&str; 4] = ["breaking_news", "banking", "medical", "legal"];

/// Observed BBC factual-error rate percentage motivating [`AI_SUMMARY_BLOCKED_DOMAINS`] (`19%`).
pub const BBC_AI_SUMMARY_ERROR_RATE_PCT: u8 = 19;

/// Local zero-cloud egress byte budget enforced across every multimodal blueprint (`0 B`).
pub const MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES: u64 = 0;

/// Floating-point tolerance for exact IEEE-754 luminance/contrast boundary checks.
const RATIO_EPS: f64 = 1e-6;

// ============================================================================
// Fail-Closed Error Hierarchy
// ============================================================================

/// Structured fail-closed errors returned by multimodal ergonomics, haptic, envelope, and
/// notification summary policy validators.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum MultimodalUxError {
    /// Touch target size was `NaN`, infinite, or `<= 0.0`.
    #[error("invalid touch target size {measured_dp_or_pt} in zone {zone:?}")]
    InvalidTouchTargetSize {
        /// Evaluated touch reachability zone.
        zone: TouchTargetZone,
        /// Provided logical size in `dp` or `pt`.
        measured_dp_or_pt: f32,
    },

    /// Touch target size fell below Hoober's inverted Fitts's Law floor for its screen zone.
    #[error(
        "touch target {measured_dp_or_pt:.1} in zone {zone:?} violates Hoober floor >= {required_min_dp_or_pt:.1}"
    )]
    TouchTargetTooSmall {
        /// Evaluated touch reachability zone.
        zone: TouchTargetZone,
        /// Measured target size in `dp` or `pt`.
        measured_dp_or_pt: f32,
        /// Required zone minimum (`44.0` center, `48.0` edge, `52.0` corner).
        required_min_dp_or_pt: f32,
    },

    /// Haptic token semantically contradicts the requested user or system action.
    #[error(
        "semantic haptic misuse: token {token:?} is forbidden for action {action:?} ({rationale})"
    )]
    SemanticHapticMismatch {
        /// Requested semantic action.
        action: SemanticActionKind,
        /// Rejected haptic token.
        token: HapticToken,
        /// Explanation of why the pairing violates tactile semantics.
        rationale: &'static str,
    },

    /// Notification domain string was empty or whitespace-only.
    #[error("notification summary policy rejected: empty or blank domain")]
    InvalidNotificationDomain,

    /// AI summarization was requested for a hard-locked high-stakes domain.
    #[error(
        "AI notification summary hard-blocked for domain '{domain}' (matched '{matched_blocked_domain}'; BBC {bbc_error_rate_pct}% factual-error safeguard — verbatim pass-through required)"
    )]
    AiSummaryBlockedForDomain {
        /// Normalized domain passed by the caller.
        domain: String,
        /// Canonical hard-locked domain matched from [`AI_SUMMARY_BLOCKED_DOMAINS`].
        matched_blocked_domain: &'static str,
        /// Observed factual-error safeguard threshold (`19%`).
        bbc_error_rate_pct: u8,
    },

    /// Haptic envelope contained fewer control points than required for its envelope kind.
    #[error(
        "haptic envelope '{name}' has {actual_points} control points; minimum required is {required_points}"
    )]
    HapticEnvelopeTooFewControlPoints {
        /// Envelope identifier.
        name: String,
        /// Observed control-point count.
        actual_points: usize,
        /// Minimum required control-point count (`16` for waveform, `2` for basic).
        required_points: usize,
    },

    /// Adjacent haptic envelope control points were non-monotonic or closer than `20 ms`.
    #[error(
        "haptic envelope '{name}' control point #{point_index} has invalid spacing ({delta_ms} ms; required >= {min_spacing_ms} ms)"
    )]
    HapticEnvelopeSpacingViolation {
        /// Envelope identifier.
        name: String,
        /// 1-based index of the offending control point.
        point_index: usize,
        /// Measured spacing (`0` if non-monotonic).
        delta_ms: u32,
        /// Minimum allowed spacing (`20 ms`).
        min_spacing_ms: u32,
    },

    /// Haptic envelope control point contained out-of-range or non-finite intensity/frequency.
    #[error(
        "haptic envelope '{name}' control point #{point_index} has invalid intensity={intensity} or sharpness_or_freq={sharpness_or_freq}"
    )]
    HapticEnvelopeInvalidControlPoint {
        /// Envelope identifier.
        name: String,
        /// 0-based index of the offending control point.
        point_index: usize,
        /// Intensity value (`0.0..=1.0`).
        intensity: f32,
        /// Sharpness (`0.0..=1.0`) or frequency in Hz (`>= 0.0`).
        sharpness_or_freq: f32,
    },
}

// ============================================================================
// Exact sRGB Relative Luminance, Compositing & WCAG 2.1 Contrast Math
// ============================================================================

/// Parse an `#RRGGBB` or `RRGGBB` (or 3-digit `#RGB`) sRGB hex string into 8-bit `(r, g, b)`.
pub fn parse_srgb_hex(hex: &str) -> Option<(u8, u8, u8)> {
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

/// Linearize a normalized sRGB channel (`0.0..=1.0`) per W3C WCAG 2.1 / IEC 61966-2-1.
#[inline]
pub fn linearize_srgb_channel(normalized: f64) -> f64 {
    let s = normalized.clamp(0.0, 1.0);
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Compute exact WCAG 2.1 relative luminance (`L = 0.2126*R + 0.7152*G + 0.0722*B` linearized)
/// from 8-bit sRGB channels `(r, g, b)`.
#[inline]
pub fn srgb_relative_luminance_rgb(r: u8, g: u8, b: u8) -> f64 {
    let r_lin = linearize_srgb_channel(f64::from(r) / 255.0);
    let g_lin = linearize_srgb_channel(f64::from(g) / 255.0);
    let b_lin = linearize_srgb_channel(f64::from(b) / 255.0);
    0.2126 * r_lin + 0.7152 * g_lin + 0.0722 * b_lin
}

/// Compute exact WCAG 2.1 relative luminance (`0.0..=1.0`) from a hex color string.
pub fn srgb_relative_luminance_hex(hex: &str) -> Option<f64> {
    let (r, g, b) = parse_srgb_hex(hex)?;
    Some(srgb_relative_luminance_rgb(r, g, b))
}

/// Compute exact WCAG 2.1 contrast ratio `(L1 + 0.05) / (L2 + 0.05)` (`1.0..=21.0`) from two
/// linearized relative luminance values.
#[inline]
pub fn wcag_contrast_ratio_from_luminance(l1: f64, l2: f64) -> f64 {
    let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (lighter + 0.05) / (darker + 0.05)
}

/// Compute exact WCAG 2.1 contrast ratio (`1.0..=21.0`) between two hex colors.
pub fn wcag_contrast_ratio_hex(fg_hex: &str, bg_hex: &str) -> Option<f64> {
    let l1 = srgb_relative_luminance_hex(fg_hex)?;
    let l2 = srgb_relative_luminance_hex(bg_hex)?;
    Some(wcag_contrast_ratio_from_luminance(l1, l2))
}

/// Composite a translucent sRGB glass tint `(fg_r, fg_g, fg_b)` at opacity `alpha` (`0.0..=1.0`)
/// over a backdrop `(bg_r, bg_g, bg_b)` in display-referred sRGB and return the resulting
/// linearized relative luminance.
pub fn composited_srgb_luminance(fg: (u8, u8, u8), bg: (u8, u8, u8), alpha: f64) -> f64 {
    let a = alpha.clamp(0.0, 1.0);
    let r = a * (f64::from(fg.0) / 255.0) + (1.0 - a) * (f64::from(bg.0) / 255.0);
    let g = a * (f64::from(fg.1) / 255.0) + (1.0 - a) * (f64::from(bg.1) / 255.0);
    let b = a * (f64::from(fg.2) / 255.0) + (1.0 - a) * (f64::from(bg.2) / 255.0);
    0.2126 * linearize_srgb_channel(r)
        + 0.7152 * linearize_srgb_channel(g)
        + 0.0722 * linearize_srgb_channel(b)
}

/// Compute normalized HSV chroma saturation (`0.0..=1.0`) for an 8-bit sRGB color.
///
/// Pure achromatic grayscale (`r == g == b`) yields `0.0`.
#[inline]
pub fn srgb_chroma_saturation_rgb(r: u8, g: u8, b: u8) -> f64 {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    if max_c == 0 {
        0.0
    } else {
        f64::from(max_c - min_c) / f64::from(max_c)
    }
}

/// Compute normalized HSV chroma saturation (`0.0..=1.0`) from an `#RRGGBB` hex string.
pub fn srgb_chroma_saturation_hex(hex: &str) -> Option<f64> {
    let (r, g, b) = parse_srgb_hex(hex)?;
    Some(srgb_chroma_saturation_rgb(r, g, b))
}

// ============================================================================
// 1. Six Measured Day & Night Visual Styles
// ============================================================================

/// Polarity classification for a multimodal visual style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StylePolarity {
    /// Daylight / bright-room surface polarity (`surface_luminance >= 0.80`).
    Day,
    /// Nocturnal / dark-room low-glare polarity (`surface_luminance <= 0.03`).
    Night,
}

/// Closed enum of the 6 measured Day & Night multimodal visual styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultimodalStyleId {
    /// Light translucent tinted glass (`0.72..=0.96` opacity, `>= 5.5:1` contrast, iOS 26/27 safe).
    TintedLiquidGlassDay,
    /// Dark obsidian frosted glass (`<= 0.025` luminance, `>= 0.78` opacity, `>= 6.0:1` contrast).
    TintedLiquidGlassNocturne,
    /// Android 16/17 Material 3 Expressive Daylight theme with physics spring tokens.
    Material3ExpressiveSpringDay,
    /// Android 16/17 Material 3 Expressive Night theme (`<= 0.022` luminance) with spring tokens.
    Material3ExpressiveSpringNight,
    /// Desaturated zero-glare sleep hygiene mode (`<= 0.018` luminance, `<= 0.06` chroma) + Sunrise ramp.
    BedtimeGrayscaleCircadianNight,
    /// High-contrast daylight archival paper (`>= 0.88` luminance, `>= 9.0:1` contrast).
    ArchivalEInkSunlightDay,
}

impl MultimodalStyleId {
    /// All 6 canonical multimodal visual styles in deterministic order.
    pub const ALL: [Self; CANONICAL_MULTIMODAL_STYLE_COUNT] = [
        Self::TintedLiquidGlassDay,
        Self::TintedLiquidGlassNocturne,
        Self::Material3ExpressiveSpringDay,
        Self::Material3ExpressiveSpringNight,
        Self::BedtimeGrayscaleCircadianNight,
        Self::ArchivalEInkSunlightDay,
    ];

    /// Stable `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TintedLiquidGlassDay => "tinted_liquid_glass_day",
            Self::TintedLiquidGlassNocturne => "tinted_liquid_glass_nocturne",
            Self::Material3ExpressiveSpringDay => "material3_expressive_spring_day",
            Self::Material3ExpressiveSpringNight => "material3_expressive_spring_night",
            Self::BedtimeGrayscaleCircadianNight => "bedtime_grayscale_circadian_night",
            Self::ArchivalEInkSunlightDay => "archival_e_ink_sunlight_day",
        }
    }

    /// Resolve a style ID string or short alias.
    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "tinted_liquid_glass_day" | "liquid_glass_day" | "glass_day" => {
                Some(Self::TintedLiquidGlassDay)
            }
            "tinted_liquid_glass_nocturne" | "liquid_glass_nocturne" | "glass_night" => {
                Some(Self::TintedLiquidGlassNocturne)
            }
            "material3_expressive_spring_day" | "m3_expressive_day" | "expressive_day" => {
                Some(Self::Material3ExpressiveSpringDay)
            }
            "material3_expressive_spring_night" | "m3_expressive_night" | "expressive_night" => {
                Some(Self::Material3ExpressiveSpringNight)
            }
            "bedtime_grayscale_circadian_night" | "bedtime_grayscale" | "circadian_night" => {
                Some(Self::BedtimeGrayscaleCircadianNight)
            }
            "archival_e_ink_sunlight_day" | "archival_eink" | "eink_day" | "sunlight_day" => {
                Some(Self::ArchivalEInkSunlightDay)
            }
            _ => None,
        }
    }

    /// Return the Day/Night polarity of this visual style.
    pub const fn polarity(self) -> StylePolarity {
        match self {
            Self::TintedLiquidGlassDay
            | Self::Material3ExpressiveSpringDay
            | Self::ArchivalEInkSunlightDay => StylePolarity::Day,
            Self::TintedLiquidGlassNocturne
            | Self::Material3ExpressiveSpringNight
            | Self::BedtimeGrayscaleCircadianNight => StylePolarity::Night,
        }
    }
}

/// OS accessibility overrides dynamically honored by translucent glass and expressive themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct StyleAccessibilityOverrides {
    /// Replaces translucent glass blur with solid opaque surface (`effective_opacity = 1.0`).
    pub reduce_transparency: bool,
    /// Elevates foreground/CTA contrast target to WCAG 2.1 AAA (`>= 7.0:1`).
    pub increase_contrast: bool,
}

/// Named Android 16/17 Material 3 Expressive spring physics preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Material3SpringPreset {
    /// Snappy micro-interaction spring (`stiffness: 1400.0`, `damping: 0.72`).
    ExpressiveFast,
    /// Primary layout/card transition spring (`stiffness: 800.0`, `damping: 0.80`).
    ExpressiveDefault,
    /// Calm low-overshoot navigation/sheet spring (`stiffness: 500.0`, `damping: 0.92`).
    StandardCalm,
}

/// Damped harmonic spring physics token for Material 3 Expressive motion.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpringPhysicsToken {
    /// Named Material 3 Expressive preset.
    pub preset: Material3SpringPreset,
    /// Spring stiffness constant `k`.
    pub stiffness: f32,
    /// Damping ratio `zeta` (`< 1.0` underdamped expressive bounce).
    pub damping: f32,
}

/// Variable-axis typography and expressive container hierarchy tokens for Material 3 Expressive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Material3ExpressiveTokens {
    /// Fast micro-interaction spring (`stiffness: 1400.0, damping: 0.72`).
    pub expressive_fast: SpringPhysicsToken,
    /// Default expressive transition spring (`stiffness: 800.0, damping: 0.80`).
    pub expressive_default: SpringPhysicsToken,
    /// Calm low-overshoot spring (`stiffness: 500.0, damping: 0.92`).
    pub standard_calm: SpringPhysicsToken,
    /// Variable font weight range (`wght` axis, e.g. `400..=800`).
    pub weight_axis_range: [u16; 2],
    /// Variable font optical size range (`opsz` axis, e.g. `12..=48`).
    pub optical_size_axis_range: [u16; 2],
    /// Variable font grade range (`GRAD` axis, e.g. `-25..=150`).
    pub grade_axis_range: [i16; 2],
    /// Variable font roundness range (`ROND` axis, `0..=100`).
    pub roundness_axis_range: [u16; 2],
    /// Hero container corner radius in `dp`.
    pub hero_container_corner_dp: u16,
    /// Standard card container corner radius in `dp`.
    pub card_container_corner_dp: u16,
    /// Compact chip/pill corner radius in `dp`.
    pub chip_container_corner_dp: u16,
    /// Named tonal container hierarchy tiers.
    pub container_hierarchy_tiers: Vec<String>,
}

/// Optional gradual circadian Sunrise ramp paired with [`MultimodalStyleId::BedtimeGrayscaleCircadianNight`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SunriseRampSpec {
    /// Whether the warm Sunrise wake ramp is active.
    pub enabled: bool,
    /// Total gradual ramp duration prior to wake alarm in minutes (`20..=45`).
    pub duration_minutes: u16,
    /// Starting correlated color temperature in Kelvin (deep ember amber, e.g. `1800 K`).
    pub start_kelvin: u16,
    /// Ending correlated color temperature in Kelvin (warm morning daylight, e.g. `3400 K`).
    pub end_kelvin: u16,
    /// Initial surface luminance at ramp start (`<= 0.018`).
    pub start_luminance: f64,
    /// Peak gentle wake luminance at ramp completion.
    pub end_luminance: f64,
}

/// Complete specification for one measured Day or Night multimodal visual style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultimodalStyleSpec {
    /// Closed visual style identifier.
    pub id: MultimodalStyleId,
    /// Human-readable style name.
    pub display_name: String,
    /// Concise design rationale and platform target summary.
    pub summary: String,
    /// Day or Night luminance polarity.
    pub polarity: StylePolarity,
    /// Root full-bleed background canvas `#RRGGBB`.
    pub canvas_hex: String,
    /// Elevated primary card/panel surface `#RRGGBB`.
    pub surface_hex: String,
    /// Primary foreground body/headline ink `#RRGGBB`.
    pub text_primary_hex: String,
    /// Secondary/caption foreground ink `#RRGGBB`.
    pub text_secondary_hex: String,
    /// Primary call-to-action button fill `#RRGGBB`.
    pub cta_bg_hex: String,
    /// Primary call-to-action button label `#RRGGBB`.
    pub cta_text_hex: String,
    /// Whether this style renders translucent frosted glass over live backdrops.
    pub is_translucent_glass: bool,
    /// Configured glass tint opacity (`0.72..=0.96` for Day glass, `0.78..=0.96` for Nocturne, `1.0` opaque).
    pub glass_tint_opacity: f32,
    /// Style-specific minimum allowed glass tint opacity when translucent.
    pub min_glass_tint_opacity: f32,
    /// Style-specific maximum allowed glass tint opacity when translucent.
    pub max_glass_tint_opacity: f32,
    /// Style-specific minimum surface luminance floor (if Day style tightens above `0.80`).
    pub min_surface_luminance: Option<f64>,
    /// Style-specific maximum surface luminance ceiling (if Night style tightens below `0.03`).
    pub max_surface_luminance: Option<f64>,
    /// Style-specific maximum HSV chroma saturation across all tokens (e.g. `<= 0.06` for Bedtime).
    pub max_chroma_saturation: Option<f64>,
    /// Minimum required WCAG 2.1 text contrast ratio (`>= 4.5`).
    pub min_text_contrast: f64,
    /// Minimum required WCAG 2.1 CTA contrast ratio (`>= 4.5`).
    pub min_cta_contrast: f64,
    /// Active OS accessibility overrides (`reduce_transparency`, `increase_contrast`).
    pub accessibility_overrides: StyleAccessibilityOverrides,
    /// Android 16/17 Material 3 Expressive spring physics & variable-axis hierarchy tokens.
    pub material3_expressive: Option<Material3ExpressiveTokens>,
    /// Optional warm circadian Sunrise ramp configuration.
    pub sunrise_ramp: Option<SunriseRampSpec>,
}

/// Specific machine-readable reason a style failed [`validate_style_legibility`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleLegibilityViolationKind {
    /// One or more palette fields did not parse as a valid `#RRGGBB` hex token.
    InvalidHexColor,
    /// `glass_tint_opacity` was `NaN`, infinite, or outside `0.0..=1.0`.
    InvalidGlassOpacity,
    /// Night canvas or surface exceeded `0.03` (or tighter style ceiling).
    NightSurfaceLuminanceTooHigh,
    /// Day canvas or surface fell below `0.80` (or tighter style floor).
    DaySurfaceLuminanceTooLow,
    /// Translucent glass tint opacity fell below `0.72` (or style floor) without `reduce_transparency`.
    GlassTintOpacityBelowFloor,
    /// Translucent glass tint opacity exceeded `max_glass_tint_opacity` without `reduce_transparency`.
    GlassTintOpacityAboveCeiling,
    /// Primary or secondary text contrast fell below `4.5:1` (or style/AAA floor).
    TextContrastTooLow,
    /// CTA button label or surface contrast fell below `4.5:1` (or style/AAA floor).
    CtaContrastTooLow,
    /// Translucent glass worst-case composited text contrast fell below threshold.
    WorstCaseGlassContrastTooLow,
    /// Measured HSV chroma saturation exceeded `max_chroma_saturation` (e.g. `> 0.06` bedtime cap).
    ChromaSaturationTooHigh,
}

/// One structured legibility violation reported by [`validate_style_legibility`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleLegibilityViolation {
    /// Typed violation category.
    pub kind: StyleLegibilityViolationKind,
    /// Measured metric value (if computable).
    pub measured_value: Option<f64>,
    /// Required threshold value (if applicable).
    pub threshold_value: Option<f64>,
    /// Human-readable failure explanation.
    pub message: String,
}

/// Complete deterministic audit emitted by [`validate_style_legibility`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleLegibilityAudit {
    /// Style identifier evaluated.
    pub style_id: MultimodalStyleId,
    /// Polarity evaluated.
    pub polarity: StylePolarity,
    /// `true` iff zero legibility, luminance, opacity, contrast, or chroma violations occurred.
    pub passed: bool,
    /// Measured linearized sRGB relative luminance of `canvas_hex`.
    pub canvas_luminance: Option<f64>,
    /// Measured linearized sRGB relative luminance of `surface_hex`.
    pub surface_luminance: Option<f64>,
    /// Minimum measured WCAG 2.1 contrast of `text_primary_hex` against canvas and surface.
    pub primary_text_contrast: Option<f64>,
    /// Minimum measured WCAG 2.1 contrast of `text_secondary_hex` against canvas and surface.
    pub secondary_text_contrast: Option<f64>,
    /// Measured WCAG 2.1 contrast of `cta_text_hex` against `cta_bg_hex`.
    pub cta_text_contrast: Option<f64>,
    /// Measured WCAG 2.1 contrast of `cta_bg_hex` against `surface_hex`.
    pub cta_surface_contrast: Option<f64>,
    /// Worst-case sRGB-composited text contrast for translucent glass over an opposing backdrop
    /// (`#000000` for Day glass, `#FFFFFF` for Night glass). `None` when opaque or `reduce_transparency`.
    pub worst_case_glass_text_contrast: Option<f64>,
    /// Maximum HSV chroma saturation measured across all 6 palette hex tokens.
    pub max_measured_chroma_saturation: Option<f64>,
    /// Effective glass opacity after applying `reduce_transparency` (`1.0` when reduced or non-glass).
    pub effective_glass_tint_opacity: f32,
    /// Ordered list of fail-closed violations (`empty` iff `passed == true`).
    pub violations: Vec<StyleLegibilityViolation>,
}

/// Clamp a requested translucent glass tint opacity safely for a given style.
///
/// - [`MultimodalStyleId::TintedLiquidGlassDay`]: clamped to `0.72..=0.96` (NaN defaults to `0.82`).
/// - [`MultimodalStyleId::TintedLiquidGlassNocturne`]: clamped to `0.78..=0.96` (NaN defaults to `0.86`).
/// - Non-glass styles: always returns `1.0`.
pub fn clamp_glass_tint_opacity(style: MultimodalStyleId, raw_opacity: f32) -> f32 {
    match style {
        MultimodalStyleId::TintedLiquidGlassDay => {
            if !raw_opacity.is_finite() {
                0.82
            } else {
                raw_opacity.clamp(LIQUID_GLASS_DAY_MIN_OPACITY, LIQUID_GLASS_MAX_OPACITY)
            }
        }
        MultimodalStyleId::TintedLiquidGlassNocturne => {
            if !raw_opacity.is_finite() {
                0.86
            } else {
                raw_opacity.clamp(LIQUID_GLASS_NOCTURNE_MIN_OPACITY, LIQUID_GLASS_MAX_OPACITY)
            }
        }
        MultimodalStyleId::Material3ExpressiveSpringDay
        | MultimodalStyleId::Material3ExpressiveSpringNight
        | MultimodalStyleId::BedtimeGrayscaleCircadianNight
        | MultimodalStyleId::ArchivalEInkSunlightDay => 1.0,
    }
}

/// Canonical Android 16/17 Material 3 Expressive spring physics and variable-axis tokens.
pub fn canonical_material3_expressive_tokens() -> Material3ExpressiveTokens {
    Material3ExpressiveTokens {
        expressive_fast: SpringPhysicsToken {
            preset: Material3SpringPreset::ExpressiveFast,
            stiffness: 1400.0,
            damping: 0.72,
        },
        expressive_default: SpringPhysicsToken {
            preset: Material3SpringPreset::ExpressiveDefault,
            stiffness: 800.0,
            damping: 0.80,
        },
        standard_calm: SpringPhysicsToken {
            preset: Material3SpringPreset::StandardCalm,
            stiffness: 500.0,
            damping: 0.92,
        },
        weight_axis_range: [400, 800],
        optical_size_axis_range: [12, 48],
        grade_axis_range: [-25, 150],
        roundness_axis_range: [0, 100],
        hero_container_corner_dp: 28,
        card_container_corner_dp: 20,
        chip_container_corner_dp: 16,
        container_hierarchy_tiers: vec![
            "surface_container_lowest".to_string(),
            "surface_container_low".to_string(),
            "surface_container".to_string(),
            "surface_container_high".to_string(),
            "surface_container_highest".to_string(),
        ],
    }
}

/// Build the canonical [`MultimodalStyleSpec`] for one of the 6 Day/Night visual styles.
pub fn multimodal_style_spec(id: MultimodalStyleId) -> MultimodalStyleSpec {
    match id {
        MultimodalStyleId::TintedLiquidGlassDay => MultimodalStyleSpec {
            id,
            display_name: "Tinted Liquid Glass — Day".to_string(),
            summary: "Light frosted glass with clamped 0.72..=0.96 tint opacity, OS Reduce Transparency / Increase Contrast overrides, and >= 5.5:1 worst-case text contrast.".to_string(),
            polarity: StylePolarity::Day,
            canvas_hex: "#F5F8FC".to_string(),
            surface_hex: "#ECF2F9".to_string(),
            text_primary_hex: "#0B1324".to_string(),
            text_secondary_hex: "#25344E".to_string(),
            cta_bg_hex: "#1D4ED8".to_string(),
            cta_text_hex: "#FFFFFF".to_string(),
            is_translucent_glass: true,
            glass_tint_opacity: 0.82,
            min_glass_tint_opacity: LIQUID_GLASS_DAY_MIN_OPACITY,
            max_glass_tint_opacity: LIQUID_GLASS_MAX_OPACITY,
            min_surface_luminance: Some(DAY_SURFACE_LUMINANCE_MIN),
            max_surface_luminance: None,
            max_chroma_saturation: None,
            min_text_contrast: LIQUID_GLASS_DAY_MIN_CONTRAST,
            min_cta_contrast: LIQUID_GLASS_DAY_MIN_CONTRAST,
            accessibility_overrides: StyleAccessibilityOverrides::default(),
            material3_expressive: None,
            sunrise_ramp: None,
        },
        MultimodalStyleId::TintedLiquidGlassNocturne => MultimodalStyleSpec {
            id,
            display_name: "Tinted Liquid Glass — Nocturne".to_string(),
            summary: "Dark obsidian frosted glass (luminance <= 0.025, tint opacity >= 0.78, >= 6.0:1 text contrast) eliminating night glare and translucent washout.".to_string(),
            polarity: StylePolarity::Night,
            canvas_hex: "#0A0E14".to_string(),
            surface_hex: "#111722".to_string(),
            text_primary_hex: "#F1F5F9".to_string(),
            text_secondary_hex: "#CBD5E1".to_string(),
            cta_bg_hex: "#7DD3FC".to_string(),
            cta_text_hex: "#08121E".to_string(),
            is_translucent_glass: true,
            glass_tint_opacity: 0.86,
            min_glass_tint_opacity: LIQUID_GLASS_NOCTURNE_MIN_OPACITY,
            max_glass_tint_opacity: LIQUID_GLASS_MAX_OPACITY,
            min_surface_luminance: None,
            max_surface_luminance: Some(NOCTURNE_GLASS_LUMINANCE_MAX),
            max_chroma_saturation: None,
            min_text_contrast: LIQUID_GLASS_NOCTURNE_MIN_CONTRAST,
            min_cta_contrast: LIQUID_GLASS_NOCTURNE_MIN_CONTRAST,
            accessibility_overrides: StyleAccessibilityOverrides::default(),
            material3_expressive: None,
            sunrise_ramp: None,
        },
        MultimodalStyleId::Material3ExpressiveSpringDay => MultimodalStyleSpec {
            id,
            display_name: "Material 3 Expressive Spring — Day".to_string(),
            summary: "Android 16/17 Material 3 Expressive daylight tonal hierarchy powered by ExpressiveFast, ExpressiveDefault, and StandardCalm physics springs.".to_string(),
            polarity: StylePolarity::Day,
            canvas_hex: "#FAF7F2".to_string(),
            surface_hex: "#EFEAE1".to_string(),
            text_primary_hex: "#16131D".to_string(),
            text_secondary_hex: "#3E384B".to_string(),
            cta_bg_hex: "#5B21B6".to_string(),
            cta_text_hex: "#FFFFFF".to_string(),
            is_translucent_glass: false,
            glass_tint_opacity: 1.0,
            min_glass_tint_opacity: 1.0,
            max_glass_tint_opacity: 1.0,
            min_surface_luminance: Some(DAY_SURFACE_LUMINANCE_MIN),
            max_surface_luminance: None,
            max_chroma_saturation: None,
            min_text_contrast: WCAG_MIN_TEXT_CTA_CONTRAST,
            min_cta_contrast: WCAG_MIN_TEXT_CTA_CONTRAST,
            accessibility_overrides: StyleAccessibilityOverrides::default(),
            material3_expressive: Some(canonical_material3_expressive_tokens()),
            sunrise_ramp: None,
        },
        MultimodalStyleId::Material3ExpressiveSpringNight => MultimodalStyleSpec {
            id,
            display_name: "Material 3 Expressive Spring — Night".to_string(),
            summary: "Android 16/17 Material 3 Expressive nocturnal tonal hierarchy (luminance <= 0.022) with physics spring tokens and variable-axis typography.".to_string(),
            polarity: StylePolarity::Night,
            canvas_hex: "#0A0810".to_string(),
            surface_hex: "#151220".to_string(),
            text_primary_hex: "#F5F2FA".to_string(),
            text_secondary_hex: "#CEC7DC".to_string(),
            cta_bg_hex: "#C4B5FD".to_string(),
            cta_text_hex: "#140B29".to_string(),
            is_translucent_glass: false,
            glass_tint_opacity: 1.0,
            min_glass_tint_opacity: 1.0,
            max_glass_tint_opacity: 1.0,
            min_surface_luminance: None,
            max_surface_luminance: Some(M3_EXPRESSIVE_NIGHT_LUMINANCE_MAX),
            max_chroma_saturation: None,
            min_text_contrast: WCAG_MIN_TEXT_CTA_CONTRAST,
            min_cta_contrast: WCAG_MIN_TEXT_CTA_CONTRAST,
            accessibility_overrides: StyleAccessibilityOverrides::default(),
            material3_expressive: Some(canonical_material3_expressive_tokens()),
            sunrise_ramp: None,
        },
        MultimodalStyleId::BedtimeGrayscaleCircadianNight => MultimodalStyleSpec {
            id,
            display_name: "Bedtime Grayscale Circadian — Night".to_string(),
            summary: "Desaturated zero-glare sleep hygiene theme (luminance <= 0.018, chroma saturation <= 0.06) with optional warm 1800K->3400K Sunrise ramp.".to_string(),
            polarity: StylePolarity::Night,
            canvas_hex: "#080808".to_string(),
            surface_hex: "#141414".to_string(),
            text_primary_hex: "#D6D4D0".to_string(),
            text_secondary_hex: "#A8A6A2".to_string(),
            cta_bg_hex: "#C9C6C0".to_string(),
            cta_text_hex: "#0B0B0B".to_string(),
            is_translucent_glass: false,
            glass_tint_opacity: 1.0,
            min_glass_tint_opacity: 1.0,
            max_glass_tint_opacity: 1.0,
            min_surface_luminance: None,
            max_surface_luminance: Some(BEDTIME_GRAYSCALE_LUMINANCE_MAX),
            max_chroma_saturation: Some(BEDTIME_GRAYSCALE_CHROMA_MAX),
            min_text_contrast: WCAG_MIN_TEXT_CTA_CONTRAST,
            min_cta_contrast: WCAG_MIN_TEXT_CTA_CONTRAST,
            accessibility_overrides: StyleAccessibilityOverrides::default(),
            material3_expressive: None,
            sunrise_ramp: Some(SunriseRampSpec {
                enabled: true,
                duration_minutes: 30,
                start_kelvin: 1800,
                end_kelvin: 3400,
                start_luminance: 0.003,
                end_luminance: 0.35,
            }),
        },
        MultimodalStyleId::ArchivalEInkSunlightDay => MultimodalStyleSpec {
            id,
            display_name: "Archival E-Ink Sunlight — Day".to_string(),
            summary: "High-contrast daylight archival paper (luminance >= 0.88, >= 9.0:1 contrast) engineered for outdoor sunlight and zero visual fatigue.".to_string(),
            polarity: StylePolarity::Day,
            canvas_hex: "#FAF8F4".to_string(),
            surface_hex: "#F5F3EE".to_string(),
            text_primary_hex: "#0A0A0A".to_string(),
            text_secondary_hex: "#242424".to_string(),
            cta_bg_hex: "#111111".to_string(),
            cta_text_hex: "#FFFFFF".to_string(),
            is_translucent_glass: false,
            glass_tint_opacity: 1.0,
            min_glass_tint_opacity: 1.0,
            max_glass_tint_opacity: 1.0,
            min_surface_luminance: Some(ARCHIVAL_EINK_LUMINANCE_MIN),
            max_surface_luminance: None,
            max_chroma_saturation: None,
            min_text_contrast: ARCHIVAL_EINK_MIN_CONTRAST,
            min_cta_contrast: ARCHIVAL_EINK_MIN_CONTRAST,
            accessibility_overrides: StyleAccessibilityOverrides::default(),
            material3_expressive: None,
            sunrise_ramp: None,
        },
    }
}

/// Return all 6 canonical Day & Night multimodal visual styles.
pub fn list_multimodal_styles() -> Vec<MultimodalStyleSpec> {
    MultimodalStyleId::ALL
        .iter()
        .map(|&id| multimodal_style_spec(id))
        .collect()
}

/// Apply OS `reduce_transparency` and `increase_contrast` accessibility overrides to a style
/// specification while preserving its polarity, luminance bounds, and circadian invariants.
pub fn apply_style_accessibility_overrides(
    spec: &MultimodalStyleSpec,
    reduce_transparency: bool,
    increase_contrast: bool,
) -> MultimodalStyleSpec {
    let mut out = spec.clone();
    out.accessibility_overrides = StyleAccessibilityOverrides {
        reduce_transparency,
        increase_contrast,
    };

    if reduce_transparency && out.is_translucent_glass {
        out.glass_tint_opacity = 1.0;
    }

    if increase_contrast {
        match out.id {
            MultimodalStyleId::TintedLiquidGlassDay => {
                out.canvas_hex = "#FFFFFF".to_string();
                out.surface_hex = "#F8FAFC".to_string();
                out.text_primary_hex = "#020617".to_string();
                out.text_secondary_hex = "#0F172A".to_string();
                out.cta_bg_hex = "#1E3A8A".to_string();
                out.cta_text_hex = "#FFFFFF".to_string();
                if !reduce_transparency {
                    out.glass_tint_opacity =
                        out.glass_tint_opacity.clamp(0.92, LIQUID_GLASS_MAX_OPACITY);
                }
            }
            MultimodalStyleId::TintedLiquidGlassNocturne => {
                out.canvas_hex = "#05070B".to_string();
                out.surface_hex = "#0C1119".to_string();
                out.text_primary_hex = "#FFFFFF".to_string();
                out.text_secondary_hex = "#E2E8F0".to_string();
                out.cta_bg_hex = "#BAE6FD".to_string();
                out.cta_text_hex = "#040B14".to_string();
                if !reduce_transparency {
                    out.glass_tint_opacity =
                        out.glass_tint_opacity.clamp(0.92, LIQUID_GLASS_MAX_OPACITY);
                }
            }
            MultimodalStyleId::Material3ExpressiveSpringDay => {
                out.canvas_hex = "#FFFFFF".to_string();
                out.surface_hex = "#F5F2EC".to_string();
                out.text_primary_hex = "#09070D".to_string();
                out.text_secondary_hex = "#211C2B".to_string();
                out.cta_bg_hex = "#3B0764".to_string();
                out.cta_text_hex = "#FFFFFF".to_string();
            }
            MultimodalStyleId::Material3ExpressiveSpringNight => {
                out.canvas_hex = "#050409".to_string();
                out.surface_hex = "#100D18".to_string();
                out.text_primary_hex = "#FFFFFF".to_string();
                out.text_secondary_hex = "#E9E3F5".to_string();
                out.cta_bg_hex = "#DDD6FE".to_string();
                out.cta_text_hex = "#0D061C".to_string();
            }
            MultimodalStyleId::BedtimeGrayscaleCircadianNight => {
                out.canvas_hex = "#050505".to_string();
                out.surface_hex = "#101010".to_string();
                out.text_primary_hex = "#F2F2F2".to_string();
                out.text_secondary_hex = "#D4D4D4".to_string();
                out.cta_bg_hex = "#E6E6E6".to_string();
                out.cta_text_hex = "#050505".to_string();
            }
            MultimodalStyleId::ArchivalEInkSunlightDay => {
                out.canvas_hex = "#FFFFFF".to_string();
                out.surface_hex = "#F8F7F4".to_string();
                out.text_primary_hex = "#000000".to_string();
                out.text_secondary_hex = "#141414".to_string();
                out.cta_bg_hex = "#000000".to_string();
                out.cta_text_hex = "#FFFFFF".to_string();
            }
        }
    }

    out
}

/// Fail-closed legibility, luminance, glass opacity, WCAG contrast, and circadian chroma
/// validator for any [`MultimodalStyleSpec`].
///
/// Fails closed if:
/// - Any palette hex color is malformed;
/// - Any Night surface/canvas has relative sRGB luminance `> 0.03` (or tighter style ceiling);
/// - Any Day surface/canvas has relative sRGB luminance `< 0.80` (or tighter style floor);
/// - Primary text, secondary text, CTA label, CTA surface, or worst-case translucent glass
///   contrast falls below `4.5:1` (or tighter style / AAA `increase_contrast` floor);
/// - Translucent `glass_tint_opacity` is `< 0.72` (or style floor) when `reduce_transparency`
///   is `false`, or is `NaN`/out-of-range;
/// - Desaturated sleep-hygiene styles exceed `max_chroma_saturation` (e.g. `> 0.06`).
pub fn validate_style_legibility(spec: &MultimodalStyleSpec) -> StyleLegibilityAudit {
    let mut violations = Vec::new();

    let parsed_canvas = parse_srgb_hex(&spec.canvas_hex);
    let parsed_surface = parse_srgb_hex(&spec.surface_hex);
    let parsed_text_primary = parse_srgb_hex(&spec.text_primary_hex);
    let parsed_text_secondary = parse_srgb_hex(&spec.text_secondary_hex);
    let parsed_cta_bg = parse_srgb_hex(&spec.cta_bg_hex);
    let parsed_cta_text = parse_srgb_hex(&spec.cta_text_hex);

    for (label, raw, parsed) in [
        ("canvas_hex", &spec.canvas_hex, parsed_canvas),
        ("surface_hex", &spec.surface_hex, parsed_surface),
        (
            "text_primary_hex",
            &spec.text_primary_hex,
            parsed_text_primary,
        ),
        (
            "text_secondary_hex",
            &spec.text_secondary_hex,
            parsed_text_secondary,
        ),
        ("cta_bg_hex", &spec.cta_bg_hex, parsed_cta_bg),
        ("cta_text_hex", &spec.cta_text_hex, parsed_cta_text),
    ] {
        if parsed.is_none() {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::InvalidHexColor,
                measured_value: None,
                threshold_value: None,
                message: format!("{label} '{raw}' is not a valid #RRGGBB sRGB color"),
            });
        }
    }

    let canvas_luminance = parsed_canvas.map(|(r, g, b)| srgb_relative_luminance_rgb(r, g, b));
    let surface_luminance = parsed_surface.map(|(r, g, b)| srgb_relative_luminance_rgb(r, g, b));

    // 1. Validate glass_tint_opacity finiteness and translucent bounds.
    let opacity_valid =
        spec.glass_tint_opacity.is_finite() && (0.0..=1.0).contains(&spec.glass_tint_opacity);
    if !opacity_valid {
        violations.push(StyleLegibilityViolation {
            kind: StyleLegibilityViolationKind::InvalidGlassOpacity,
            measured_value: if spec.glass_tint_opacity.is_finite() {
                Some(f64::from(spec.glass_tint_opacity))
            } else {
                None
            },
            threshold_value: Some(f64::from(LIQUID_GLASS_DAY_MIN_OPACITY)),
            message: format!(
                "glass_tint_opacity '{}' must be finite and within 0.0..=1.0",
                spec.glass_tint_opacity
            ),
        });
    }

    let effective_glass_tint_opacity =
        if !spec.is_translucent_glass || spec.accessibility_overrides.reduce_transparency {
            1.0
        } else {
            spec.glass_tint_opacity
        };

    if spec.is_translucent_glass
        && !spec.accessibility_overrides.reduce_transparency
        && opacity_valid
    {
        let required_floor = LIQUID_GLASS_DAY_MIN_OPACITY.max(spec.min_glass_tint_opacity);
        if spec.glass_tint_opacity + 1e-6 < required_floor {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::GlassTintOpacityBelowFloor,
                measured_value: Some(f64::from(spec.glass_tint_opacity)),
                threshold_value: Some(f64::from(required_floor)),
                message: format!(
                    "translucent glass_tint_opacity {:.3} is below required floor {:.2} without reduce_transparency",
                    spec.glass_tint_opacity, required_floor
                ),
            });
        }
        let allowed_ceiling = spec.max_glass_tint_opacity.clamp(required_floor, 1.0);
        if spec.glass_tint_opacity > allowed_ceiling + 1e-6 {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::GlassTintOpacityAboveCeiling,
                measured_value: Some(f64::from(spec.glass_tint_opacity)),
                threshold_value: Some(f64::from(allowed_ceiling)),
                message: format!(
                    "translucent glass_tint_opacity {:.3} exceeds ceiling {:.2}",
                    spec.glass_tint_opacity, allowed_ceiling
                ),
            });
        }
    }

    // 2. Polarity & per-style luminance bounds.
    match spec.polarity {
        StylePolarity::Night => {
            let ceiling = spec
                .max_surface_luminance
                .map_or(NIGHT_SURFACE_LUMINANCE_MAX, |cap| {
                    cap.min(NIGHT_SURFACE_LUMINANCE_MAX)
                });
            for (name, lum) in [("canvas", canvas_luminance), ("surface", surface_luminance)] {
                if let Some(l) = lum {
                    if l > ceiling + RATIO_EPS {
                        violations.push(StyleLegibilityViolation {
                            kind: StyleLegibilityViolationKind::NightSurfaceLuminanceTooHigh,
                            measured_value: Some(l),
                            threshold_value: Some(ceiling),
                            message: format!(
                                "night {name} relative luminance {l:.4} exceeds maximum {ceiling:.4}"
                            ),
                        });
                    }
                }
            }
        }
        StylePolarity::Day => {
            let floor = spec
                .min_surface_luminance
                .map_or(DAY_SURFACE_LUMINANCE_MIN, |min_l| {
                    min_l.max(DAY_SURFACE_LUMINANCE_MIN)
                });
            for (name, lum) in [("canvas", canvas_luminance), ("surface", surface_luminance)] {
                if let Some(l) = lum {
                    if l + RATIO_EPS < floor {
                        violations.push(StyleLegibilityViolation {
                            kind: StyleLegibilityViolationKind::DaySurfaceLuminanceTooLow,
                            measured_value: Some(l),
                            threshold_value: Some(floor),
                            message: format!(
                                "day {name} relative luminance {l:.4} is below minimum {floor:.4}"
                            ),
                        });
                    }
                }
            }
        }
    }

    // 3. Exact WCAG 2.1 text, CTA, and worst-case translucent glass contrast checks.
    let mut required_text_contrast = WCAG_MIN_TEXT_CTA_CONTRAST.max(spec.min_text_contrast);
    let mut required_cta_contrast = WCAG_MIN_TEXT_CTA_CONTRAST.max(spec.min_cta_contrast);
    if spec.accessibility_overrides.increase_contrast {
        required_text_contrast = required_text_contrast.max(INCREASE_CONTRAST_AAA_MIN);
        required_cta_contrast = required_cta_contrast.max(INCREASE_CONTRAST_AAA_MIN);
    }

    let primary_text_contrast = match (parsed_text_primary, canvas_luminance, surface_luminance) {
        (Some((r, g, b)), Some(l_canvas), Some(l_surface)) => {
            let l_fg = srgb_relative_luminance_rgb(r, g, b);
            Some(
                wcag_contrast_ratio_from_luminance(l_fg, l_canvas)
                    .min(wcag_contrast_ratio_from_luminance(l_fg, l_surface)),
            )
        }
        _ => None,
    };

    let secondary_text_contrast = match (parsed_text_secondary, canvas_luminance, surface_luminance)
    {
        (Some((r, g, b)), Some(l_canvas), Some(l_surface)) => {
            let l_fg = srgb_relative_luminance_rgb(r, g, b);
            Some(
                wcag_contrast_ratio_from_luminance(l_fg, l_canvas)
                    .min(wcag_contrast_ratio_from_luminance(l_fg, l_surface)),
            )
        }
        _ => None,
    };

    let cta_text_contrast = match (parsed_cta_text, parsed_cta_bg) {
        (Some((tr, tg, tb)), Some((br, bg, bb))) => Some(wcag_contrast_ratio_from_luminance(
            srgb_relative_luminance_rgb(tr, tg, tb),
            srgb_relative_luminance_rgb(br, bg, bb),
        )),
        _ => None,
    };

    let cta_surface_contrast = match (parsed_cta_bg, surface_luminance) {
        (Some((br, bg, bb)), Some(l_surface)) => Some(wcag_contrast_ratio_from_luminance(
            srgb_relative_luminance_rgb(br, bg, bb),
            l_surface,
        )),
        _ => None,
    };

    if let Some(ratio) = primary_text_contrast {
        if ratio + RATIO_EPS < required_text_contrast {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::TextContrastTooLow,
                measured_value: Some(ratio),
                threshold_value: Some(required_text_contrast),
                message: format!(
                    "primary text contrast {ratio:.2}:1 is below required {required_text_contrast:.2}:1"
                ),
            });
        }
    }

    if let Some(ratio) = secondary_text_contrast {
        if ratio + RATIO_EPS < required_text_contrast {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::TextContrastTooLow,
                measured_value: Some(ratio),
                threshold_value: Some(required_text_contrast),
                message: format!(
                    "secondary text contrast {ratio:.2}:1 is below required {required_text_contrast:.2}:1"
                ),
            });
        }
    }

    if let Some(ratio) = cta_text_contrast {
        if ratio + RATIO_EPS < required_cta_contrast {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::CtaContrastTooLow,
                measured_value: Some(ratio),
                threshold_value: Some(required_cta_contrast),
                message: format!(
                    "CTA text-on-button contrast {ratio:.2}:1 is below required {required_cta_contrast:.2}:1"
                ),
            });
        }
    }

    if let Some(ratio) = cta_surface_contrast {
        if ratio + RATIO_EPS < required_cta_contrast {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::CtaContrastTooLow,
                measured_value: Some(ratio),
                threshold_value: Some(required_cta_contrast),
                message: format!(
                    "CTA button-on-surface contrast {ratio:.2}:1 is below required {required_cta_contrast:.2}:1"
                ),
            });
        }
    }

    // Worst-case translucent glass compositing over opposing backdrop (#000000 for Day, #FFFFFF for Night).
    let worst_case_glass_text_contrast = if spec.is_translucent_glass
        && !spec.accessibility_overrides.reduce_transparency
        && opacity_valid
    {
        match (parsed_surface, parsed_text_primary) {
            (Some(surf_rgb), Some((tr, tg, tb))) => {
                let opposing_backdrop = match spec.polarity {
                    StylePolarity::Day => (0_u8, 0_u8, 0_u8),
                    StylePolarity::Night => (255_u8, 255_u8, 255_u8),
                };
                let l_comp = composited_srgb_luminance(
                    surf_rgb,
                    opposing_backdrop,
                    f64::from(effective_glass_tint_opacity),
                );
                let l_text = srgb_relative_luminance_rgb(tr, tg, tb);
                let ratio = wcag_contrast_ratio_from_luminance(l_text, l_comp);
                if ratio + RATIO_EPS < required_text_contrast {
                    violations.push(StyleLegibilityViolation {
                        kind: StyleLegibilityViolationKind::WorstCaseGlassContrastTooLow,
                        measured_value: Some(ratio),
                        threshold_value: Some(required_text_contrast),
                        message: format!(
                            "worst-case translucent glass contrast {ratio:.2}:1 at opacity {:.2} is below required {required_text_contrast:.2}:1",
                            effective_glass_tint_opacity
                        ),
                    });
                }
                Some(ratio)
            }
            _ => None,
        }
    } else {
        None
    };

    // 4. Chroma saturation ceiling check (e.g. BedtimeGrayscaleCircadianNight <= 0.06).
    let max_measured_chroma_saturation = [
        parsed_canvas,
        parsed_surface,
        parsed_text_primary,
        parsed_text_secondary,
        parsed_cta_bg,
        parsed_cta_text,
    ]
    .into_iter()
    .flatten()
    .map(|(r, g, b)| srgb_chroma_saturation_rgb(r, g, b))
    .reduce(f64::max);

    if let (Some(max_sat), Some(measured_sat)) =
        (spec.max_chroma_saturation, max_measured_chroma_saturation)
    {
        if measured_sat > max_sat + RATIO_EPS {
            violations.push(StyleLegibilityViolation {
                kind: StyleLegibilityViolationKind::ChromaSaturationTooHigh,
                measured_value: Some(measured_sat),
                threshold_value: Some(max_sat),
                message: format!(
                    "measured palette chroma saturation {measured_sat:.4} exceeds bedtime ceiling {max_sat:.4}"
                ),
            });
        }
    }

    StyleLegibilityAudit {
        style_id: spec.id,
        polarity: spec.polarity,
        passed: violations.is_empty(),
        canvas_luminance,
        surface_luminance,
        primary_text_contrast,
        secondary_text_contrast,
        cta_text_contrast,
        cta_surface_contrast,
        worst_case_glass_text_contrast,
        max_measured_chroma_saturation,
        effective_glass_tint_opacity,
        violations,
    }
}

// ============================================================================
// 2. Ergonomics (Hoober Inverted Fitts's Law), Semantic Haptics & Envelopes
// ============================================================================

/// Screen reachability zone governed by Steven Hoober's inverted Fitts's Law for touchscreens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchTargetZone {
    /// Central thumb-comfort zone (`>= 44.0 dp/pt`).
    Center,
    /// Perimeter screen edge (`>= 48.0 dp/pt`).
    Edge,
    /// Extreme screen corner / bezel intersection (`>= 52.0 dp/pt`).
    Corner,
}

impl TouchTargetZone {
    /// Return Hoober's minimum ergonomic touch-target size in `dp` or `pt` for this zone.
    pub const fn min_size_dp_or_pt(self) -> f32 {
        match self {
            Self::Center => HOOBER_CENTER_MIN_DP_OR_PT,
            Self::Edge => HOOBER_EDGE_MIN_DP_OR_PT,
            Self::Corner => HOOBER_CORNER_MIN_DP_OR_PT,
        }
    }
}

/// Verified ergonomic touch-target verdict returned by [`validate_touch_ergonomics`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TouchErgonomicsVerdict {
    /// Evaluated screen zone.
    pub zone: TouchTargetZone,
    /// Measured target edge size in `dp` or `pt`.
    pub measured_dp_or_pt: f32,
    /// Enforced Hoober minimum for `zone`.
    pub required_min_dp_or_pt: f32,
    /// Headroom above minimum (`measured - required >= 0.0`).
    pub margin_dp_or_pt: f32,
}

/// Validate a touch target against Steven Hoober's inverted Fitts's Law
/// (`Center >= 44.0`, `Edge >= 48.0`, `Corner >= 52.0`), failing closed on under-sized,
/// negative, zero, or non-finite values.
pub fn validate_touch_ergonomics(
    zone: TouchTargetZone,
    size_dp_or_pt: f32,
) -> Result<TouchErgonomicsVerdict, MultimodalUxError> {
    if !size_dp_or_pt.is_finite() || size_dp_or_pt <= 0.0 {
        return Err(MultimodalUxError::InvalidTouchTargetSize {
            zone,
            measured_dp_or_pt: size_dp_or_pt,
        });
    }
    let required = zone.min_size_dp_or_pt();
    if size_dp_or_pt < required {
        return Err(MultimodalUxError::TouchTargetTooSmall {
            zone,
            measured_dp_or_pt: size_dp_or_pt,
            required_min_dp_or_pt: required,
        });
    }
    Ok(TouchErgonomicsVerdict {
        zone,
        measured_dp_or_pt: size_dp_or_pt,
        required_min_dp_or_pt: required,
        margin_dp_or_pt: size_dp_or_pt - required,
    })
}

/// Semantic user or system action requesting tactile feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticActionKind {
    /// Passive inertial scrolling or list browsing (must never fire `Confirm`/`Success`/`Reject`).
    GenericScroll,
    /// Neutral UI tap, tab switch, or focus step without commitment.
    NeutralTap,
    /// Continuous swipe-to-dim or rotary picker detent crossing.
    DetentScrub,
    /// Biometric passkey or transaction confirmation.
    BiometricConfirm,
    /// Explicit positive task completion or recording saved.
    TaskCompleted,
    /// Biometric denial, validation block, or security refusal.
    BiometricReject,
    /// Urgent safety sound alert or priority guardrail warning.
    SafetyWarning,
    /// Directional left-turn wearable cue (`2x3 taps`).
    NavigationTurnLeft,
    /// Directional right-turn wearable cue (`12 steady taps`).
    NavigationTurnRight,
    /// Destination arrival cue (`1 long pulse`).
    NavigationArrived,
    /// Background Live Activity / Live Update ETA update (`set_only_alert_once = true`).
    SilentProgressUpdate,
}

/// Semantic haptic feedback token mapped to iOS Core Haptics and Android `HapticFeedbackConstants`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HapticToken {
    /// Silent / no actuation (used for `set_only_alert_once` progress refreshes).
    None,
    /// Subtle selection feedback (`UISelectionFeedbackGenerator` / `SEGMENT_FREQUENT_TICK`).
    SubtleSelection,
    /// Single light mechanical tick (`UIImpactFeedbackGenerator(.light)` / `CLOCK_TICK`).
    Tick,
    /// Continuous detent curve (`BasicEnvelopeBuilder` / `CHHapticParameterCurve`).
    DetentEnvelope,
    /// Positive commitment confirmation (`CONFIRM` / `.success`).
    Confirm,
    /// Positive milestone success (`CONFIRM` / `.success`).
    Success,
    /// Sharp denial/rejection (`REJECT` / `.error`).
    Reject,
    /// Cautionary warning pulse (`.warning`).
    Warning,
    /// Apple Watch / companion left-turn cue (`2x3 taps`).
    DirectionalLeft2x3,
    /// Apple Watch / companion right-turn cue (`12 steady taps`).
    DirectionalRight12Steady,
    /// Arrival sustained haptic pulse (`1 long pulse`).
    ArrivalLongPulse,
}

/// Verified semantic haptic pairing returned by [`validate_semantic_haptic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticHapticVerdict {
    /// Evaluated semantic action.
    pub action: SemanticActionKind,
    /// Approved haptic token.
    pub token: HapticToken,
    /// Platform mapping hint across iOS Core Haptics and Android `HapticFeedbackConstants`.
    pub platform_mapping: &'static str,
}

/// Enforce tactile semantic integrity so high-salience tokens (like [`HapticToken::Confirm`],
/// [`HapticToken::Success`], [`HapticToken::Reject`], or [`HapticToken::Warning`]) cannot be
/// misused on generic scroll, neutral tap, or silent progress updates.
pub fn validate_semantic_haptic(
    action: SemanticActionKind,
    token: HapticToken,
) -> Result<SemanticHapticVerdict, MultimodalUxError> {
    let mapping = match (action, token) {
        (SemanticActionKind::GenericScroll, HapticToken::None) => "silent_scroll",
        (SemanticActionKind::GenericScroll, HapticToken::SubtleSelection) => {
            "iOS:UISelectionFeedbackGenerator | Android:SEGMENT_FREQUENT_TICK"
        }
        (SemanticActionKind::GenericScroll, HapticToken::Tick) => {
            "iOS:UIImpact(.light) | Android:CLOCK_TICK"
        }
        (SemanticActionKind::GenericScroll, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "generic scroll must never fire high-salience Confirm, Success, Reject, Warning, or navigation tokens",
            });
        }

        (SemanticActionKind::NeutralTap, HapticToken::None) => "silent_tap",
        (SemanticActionKind::NeutralTap, HapticToken::SubtleSelection) => {
            "iOS:UISelectionFeedbackGenerator | Android:CONTEXT_CLICK"
        }
        (SemanticActionKind::NeutralTap, HapticToken::Tick) => {
            "iOS:UIImpact(.light) | Android:KEYBOARD_TAP"
        }
        (SemanticActionKind::NeutralTap, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "neutral tap must never fire Confirm, Success, Reject, Warning, or navigation tokens",
            });
        }

        (SemanticActionKind::DetentScrub, HapticToken::None) => "visual_detent_only",
        (SemanticActionKind::DetentScrub, HapticToken::SubtleSelection) => {
            "iOS:UISelectionFeedbackGenerator | Android:SEGMENT_FREQUENT_TICK"
        }
        (SemanticActionKind::DetentScrub, HapticToken::Tick) => {
            "iOS:UIImpact(.rigid) | Android:SEGMENT_TICK"
        }
        (SemanticActionKind::DetentScrub, HapticToken::DetentEnvelope) => {
            "iOS:CHHapticParameterCurve | Android:BasicEnvelopeBuilder/WaveformEnvelopeBuilder"
        }
        (SemanticActionKind::DetentScrub, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale:
                    "detent scrubbing permits only Tick, SubtleSelection, DetentEnvelope, or None",
            });
        }

        (SemanticActionKind::BiometricConfirm, HapticToken::Confirm | HapticToken::Success) => {
            "iOS:UINotification(.success) | Android:HapticFeedbackConstants.CONFIRM"
        }
        (SemanticActionKind::BiometricConfirm, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "biometric confirmation requires distinct Confirm or Success feedback",
            });
        }

        (SemanticActionKind::TaskCompleted, HapticToken::Confirm | HapticToken::Success) => {
            "iOS:UINotification(.success) | Android:HapticFeedbackConstants.CONFIRM"
        }
        (SemanticActionKind::TaskCompleted, HapticToken::Tick) => {
            "iOS:UIImpact(.medium) | Android:CONFIRM_LIGHT"
        }
        (SemanticActionKind::TaskCompleted, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "task completion requires Confirm, Success, or light Tick feedback",
            });
        }

        (SemanticActionKind::BiometricReject, HapticToken::Reject) => {
            "iOS:UINotification(.error) | Android:HapticFeedbackConstants.REJECT"
        }
        (SemanticActionKind::BiometricReject, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "biometric rejection strictly requires Reject to preserve unambiguous CONFIRM/REJECT tactile contrast",
            });
        }

        (SemanticActionKind::SafetyWarning, HapticToken::Warning) => {
            "iOS:UINotification(.warning) | Android:GestureThresholdWarning"
        }
        (SemanticActionKind::SafetyWarning, HapticToken::Reject) => {
            "iOS:UINotification(.error) | Android:HapticFeedbackConstants.REJECT"
        }
        (SemanticActionKind::SafetyWarning, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "safety warning requires Warning or Reject tactile salience",
            });
        }

        (SemanticActionKind::NavigationTurnLeft, HapticToken::DirectionalLeft2x3) => {
            "watchOS:2x3_left_taps | WearOS:2x3_left_taps"
        }
        (SemanticActionKind::NavigationTurnLeft, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "left turn navigation strictly maps to DirectionalLeft2x3 (2x3 taps)",
            });
        }

        (SemanticActionKind::NavigationTurnRight, HapticToken::DirectionalRight12Steady) => {
            "watchOS:12_steady_right_taps | WearOS:12_steady_right_taps"
        }
        (SemanticActionKind::NavigationTurnRight, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "right turn navigation strictly maps to DirectionalRight12Steady (12 steady taps)",
            });
        }

        (SemanticActionKind::NavigationArrived, HapticToken::ArrivalLongPulse) => {
            "watchOS:1_long_arrival_pulse | WearOS:1_long_arrival_pulse"
        }
        (SemanticActionKind::NavigationArrived, HapticToken::Confirm | HapticToken::Success) => {
            "iOS:UINotification(.success) | Android:HapticFeedbackConstants.CONFIRM"
        }
        (SemanticActionKind::NavigationArrived, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale:
                    "arrival navigation requires ArrivalLongPulse (1 long pulse) or Confirm/Success",
            });
        }

        (SemanticActionKind::SilentProgressUpdate, HapticToken::None) => {
            "Android:setOnlyAlertOnce(true) | iOS:LiveActivitySilentUpdate"
        }
        (SemanticActionKind::SilentProgressUpdate, _) => {
            return Err(MultimodalUxError::SemanticHapticMismatch {
                action,
                token,
                rationale: "silent progress updates enforce set_only_alert_once=true and require HapticToken::None",
            });
        }
    };

    Ok(SemanticHapticVerdict {
        action,
        token,
        platform_mapping: mapping,
    })
}

/// Kind of continuous haptic detent curve (`BasicEnvelopeBuilder` vs `WaveformEnvelopeBuilder`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HapticEnvelopeKind {
    /// Android 16 `BasicEnvelopeBuilder` / iOS Core Haptics simple parameter curve (`>= 2` points).
    BasicEnvelope,
    /// Android 16 `WaveformEnvelopeBuilder` / Core Haptics high-resolution detent curve (`>= 16` points).
    WaveformEnvelope,
}

/// Single control point on a continuous haptic detent curve.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HapticEnvelopeControlPoint {
    /// Timestamp offset from start of envelope in milliseconds (strictly monotonic, `>= 20 ms` steps).
    pub timestamp_ms: u32,
    /// Normalized vibration intensity (`0.0..=1.0`).
    pub intensity: f32,
    /// Normalized sharpness (`0.0..=1.0` on Core Haptics) or target frequency in Hz (`>= 0.0`).
    pub sharpness_or_freq: f32,
}

/// Continuous haptic envelope specification for tactile controls like Matter/Thread swipe-to-dim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HapticEnvelopeSpec {
    /// Stable envelope identifier.
    pub name: String,
    /// Envelope builder tier (`BasicEnvelope` vs `WaveformEnvelope`).
    pub kind: HapticEnvelopeKind,
    /// Minimum required control point spacing in milliseconds (`>= 20`).
    pub min_control_point_spacing_ms: u32,
    /// Minimum required control point count (`>= 16` for waveform envelopes).
    pub min_control_points: usize,
    /// Ordered control points defining the haptic curve.
    pub control_points: Vec<HapticEnvelopeControlPoint>,
}

/// Verified haptic envelope audit returned by [`validate_haptic_envelope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HapticEnvelopeAudit {
    /// Envelope identifier.
    pub name: String,
    /// Total control points verified.
    pub control_point_count: usize,
    /// Minimum observed spacing in milliseconds across all adjacent control points.
    pub observed_min_spacing_ms: u32,
    /// Total envelope duration in milliseconds (`last - first`).
    pub total_duration_ms: u32,
}

/// Fail-closed validator for continuous Android 16 `BasicEnvelopeBuilder` / `WaveformEnvelopeBuilder`
/// and iOS Core Haptics detent curves (`min_control_point_spacing_ms >= 20`,
/// `min_control_points >= 16` for waveform envelopes).
pub fn validate_haptic_envelope(
    spec: &HapticEnvelopeSpec,
) -> Result<HapticEnvelopeAudit, MultimodalUxError> {
    let required_points = match spec.kind {
        HapticEnvelopeKind::BasicEnvelope => spec.min_control_points.max(2),
        HapticEnvelopeKind::WaveformEnvelope => spec
            .min_control_points
            .max(MIN_WAVEFORM_ENVELOPE_CONTROL_POINTS),
    };
    if spec.control_points.len() < required_points {
        return Err(MultimodalUxError::HapticEnvelopeTooFewControlPoints {
            name: spec.name.clone(),
            actual_points: spec.control_points.len(),
            required_points,
        });
    }

    let min_spacing = spec
        .min_control_point_spacing_ms
        .max(MIN_HAPTIC_CONTROL_POINT_SPACING_MS);

    let mut observed_min_spacing = u32::MAX;
    for (idx, pt) in spec.control_points.iter().enumerate() {
        if !pt.intensity.is_finite()
            || !(0.0..=1.0).contains(&pt.intensity)
            || !pt.sharpness_or_freq.is_finite()
            || pt.sharpness_or_freq < 0.0
        {
            return Err(MultimodalUxError::HapticEnvelopeInvalidControlPoint {
                name: spec.name.clone(),
                point_index: idx,
                intensity: pt.intensity,
                sharpness_or_freq: pt.sharpness_or_freq,
            });
        }
        if idx > 0 {
            let prev = spec.control_points[idx - 1];
            if pt.timestamp_ms <= prev.timestamp_ms {
                return Err(MultimodalUxError::HapticEnvelopeSpacingViolation {
                    name: spec.name.clone(),
                    point_index: idx,
                    delta_ms: 0,
                    min_spacing_ms: min_spacing,
                });
            }
            let delta = pt.timestamp_ms - prev.timestamp_ms;
            if delta < min_spacing {
                return Err(MultimodalUxError::HapticEnvelopeSpacingViolation {
                    name: spec.name.clone(),
                    point_index: idx,
                    delta_ms: delta,
                    min_spacing_ms: min_spacing,
                });
            }
            observed_min_spacing = observed_min_spacing.min(delta);
        }
    }

    let first_ms = spec.control_points.first().map_or(0, |p| p.timestamp_ms);
    let last_ms = spec.control_points.last().map_or(0, |p| p.timestamp_ms);

    Ok(HapticEnvelopeAudit {
        name: spec.name.clone(),
        control_point_count: spec.control_points.len(),
        observed_min_spacing_ms: if observed_min_spacing == u32::MAX {
            0
        } else {
            observed_min_spacing
        },
        total_duration_ms: last_ms.saturating_sub(first_ms),
    })
}

// ============================================================================
// 3. Notification AI-Summary Safeguard Policy (BBC 19% Factual-Error Guard)
// ============================================================================

/// Outcome returned when a notification summary request complies with safety policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationSummaryDecision {
    /// Normalized domain name evaluated.
    pub normalized_domain: String,
    /// `true` iff local on-device AI summarization is permitted for this domain.
    pub ai_summary_allowed: bool,
    /// `true` iff raw verbatim notification text must be displayed unmodified.
    pub verbatim_passthrough_required: bool,
    /// Human-readable audit note explaining the policy decision.
    pub reason: String,
}

fn match_blocked_summary_domain(normalized: &str) -> Option<&'static str> {
    AI_SUMMARY_BLOCKED_DOMAINS.iter().copied().find(|&blocked| {
        normalized == blocked
            || normalized.strip_prefix(blocked).is_some_and(|rest| {
                matches!(rest.as_bytes().first(), Some(b'_' | b':' | b'.' | b'/'))
            })
    })
}

/// Fail-closed validator enforcing the hard-locked AI notification summary blocklist
/// (`breaking_news`, `banking`, `medical`, `legal`) motivated by the BBC 19% AI-summary
/// factual-error safeguard.
///
/// - Rejects empty/blank domains unconditionally.
/// - Fails closed (`Err(MultimodalUxError::AiSummaryBlockedForDomain)`) whenever
///   `ai_summary_requested == true` on a blocked domain (including case, hyphen, whitespace,
///   and scoped sub-domain variants such as `"Breaking-News"` or `"medical:lab"`).
/// - Permits verbatim pass-through (`ai_summary_requested == false`) on blocked domains with
///   `ai_summary_allowed = false` and `verbatim_passthrough_required = true`.
pub fn validate_notification_summary_policy(
    domain: &str,
    ai_summary_requested: bool,
) -> Result<NotificationSummaryDecision, MultimodalUxError> {
    let normalized = domain.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    if normalized.is_empty() {
        return Err(MultimodalUxError::InvalidNotificationDomain);
    }

    if let Some(matched) = match_blocked_summary_domain(&normalized) {
        if ai_summary_requested {
            return Err(MultimodalUxError::AiSummaryBlockedForDomain {
                domain: normalized,
                matched_blocked_domain: matched,
                bbc_error_rate_pct: BBC_AI_SUMMARY_ERROR_RATE_PCT,
            });
        }
        return Ok(NotificationSummaryDecision {
            normalized_domain: normalized,
            ai_summary_allowed: false,
            verbatim_passthrough_required: true,
            reason: format!(
                "Domain matched hard-locked '{matched}'; AI summary disabled and verbatim pass-through enforced (BBC {BBC_AI_SUMMARY_ERROR_RATE_PCT}% factual-error safeguard)."
            ),
        });
    }

    Ok(NotificationSummaryDecision {
        normalized_domain: normalized,
        ai_summary_allowed: ai_summary_requested,
        verbatim_passthrough_required: !ai_summary_requested,
        reason: if ai_summary_requested {
            "On-device local summary permitted for non-restricted notification domain (0 B cloud egress).".to_string()
        } else {
            "Verbatim pass-through selected by caller.".to_string()
        },
    })
}

// ============================================================================
// 4. Six High-Impact Multimodal Offline Use-Case Blueprints
// ============================================================================

/// Closed enum of the 6 high-impact strictly-offline (`0 B` egress) multimodal use cases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultimodalUseCaseId {
    /// Zero-launch Live Activity / Dynamic Island (up to 3 slots) & Android 16/17 Live Updates.
    LiveJourneyGlance,
    /// Priority channels, 3x/day temporal batching, burst dampening & AI-summary domain lock.
    NotificationTriageFocus,
    /// Local 18-hr lecture/meeting transcription with Expressive Captions & waveform trim.
    OfflineVoiceCaptureStudio,
    /// FIDO Passkeys, NFC HCE / Express Mode Power Reserve (or QR fallback), UWB & Private Space.
    SovereignPasskeyNfcAirlock,
    /// Lock-screen / Quick Settings Matter & Thread swipe-to-dim with continuous haptic envelopes.
    AmbientHomeRoutinesDock,
    /// Expressive Captions, Vehicle Motion Cues, Sound/Name Recognition, Watch turns & Bedtime.
    CurbCutSensoryCompanion,
}

impl MultimodalUseCaseId {
    /// All 6 canonical multimodal use-case blueprints in deterministic order.
    pub const ALL: [Self; CANONICAL_MULTIMODAL_USE_CASE_COUNT] = [
        Self::LiveJourneyGlance,
        Self::NotificationTriageFocus,
        Self::OfflineVoiceCaptureStudio,
        Self::SovereignPasskeyNfcAirlock,
        Self::AmbientHomeRoutinesDock,
        Self::CurbCutSensoryCompanion,
    ];

    /// Stable `snake_case` blueprint identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LiveJourneyGlance => "live_journey_glance",
            Self::NotificationTriageFocus => "notification_triage_focus",
            Self::OfflineVoiceCaptureStudio => "offline_voice_capture_studio",
            Self::SovereignPasskeyNfcAirlock => "sovereign_passkey_nfc_airlock",
            Self::AmbientHomeRoutinesDock => "ambient_home_routines_dock",
            Self::CurbCutSensoryCompanion => "curb_cut_sensory_companion",
        }
    }

    /// Parse a blueprint identifier string.
    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "live_journey_glance" | "live_journey" | "journey_glance" => {
                Some(Self::LiveJourneyGlance)
            }
            "notification_triage_focus" | "notification_triage" | "focus_triage" => {
                Some(Self::NotificationTriageFocus)
            }
            "offline_voice_capture_studio" | "voice_capture_studio" | "voice_studio" => {
                Some(Self::OfflineVoiceCaptureStudio)
            }
            "sovereign_passkey_nfc_airlock" | "passkey_nfc_airlock" | "passkey_airlock" => {
                Some(Self::SovereignPasskeyNfcAirlock)
            }
            "ambient_home_routines_dock" | "ambient_home_dock" | "home_routines" => {
                Some(Self::AmbientHomeRoutinesDock)
            }
            "curb_cut_sensory_companion" | "curb_cut" | "sensory_companion" => {
                Some(Self::CurbCutSensoryCompanion)
            }
            _ => None,
        }
    }
}

/// Hardware or platform interface referenced by a multimodal blueprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareInterfaceKind {
    /// Near-Field Communication NDEF / Host Card Emulation / Express Mode.
    Nfc,
    /// Local barometric pressure sensor.
    Barometer,
    /// Linear resonant / Taptic haptic actuator.
    Haptics,
    /// Ultra-Wideband (UWB) or Bluetooth 6.0 Channel Sounding precision ranging.
    Uwb,
    /// Google Mobile Services / platform cloud services (substituted with `sovereign_local_vault` when absent).
    Gms,
    /// Optical camera sensor (including local QR scanning).
    Camera,
    /// On-device microphone capture.
    Microphone,
    /// Bluetooth Low Energy / local Thread-BLE provisioning.
    Bluetooth,
    /// Hardware-backed biometric authentication (Face ID / Touch ID / StrongBox).
    Biometric,
}

impl HardwareInterfaceKind {
    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nfc => "nfc",
            Self::Barometer => "barometer",
            Self::Haptics => "haptics",
            Self::Uwb => "uwb",
            Self::Gms => "gms",
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Bluetooth => "bluetooth",
            Self::Biometric => "biometric",
        }
    }
}

/// Ergonomic interactive control placement audited against Hoober's inverted Fitts's Law.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErgonomicControlSpec {
    /// Stable control identifier.
    pub control_id: String,
    /// Accessible label.
    pub label: String,
    /// Screen reachability zone (`Center >= 44`, `Edge >= 48`, `Corner >= 52`).
    pub zone: TouchTargetZone,
    /// Control hit-target edge size in `dp` or `pt`.
    pub target_size_dp_or_pt: f32,
}

/// Semantic haptic binding audited against [`validate_semantic_haptic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticHapticBinding {
    /// User or system action triggering tactile feedback.
    pub action: SemanticActionKind,
    /// Semantic haptic token mapped onto iOS/Android/watchOS/WearOS.
    pub token: HapticToken,
}

/// Expressive Captions capability descriptor shared by voice studio & sensory companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpressiveCaptionsSpec {
    /// Visual capitalization / emphasis scaling reflecting vocal volume intensity.
    pub volume_caps: bool,
    /// Inline emotional prosody tags (e.g. `[excited]`, `[whispering]`, `[sighs]`).
    pub emotion_tags: bool,
    /// Non-speech ambient acoustic cues (e.g. `[applause]`, `[doorbell]`, `[siren]`).
    pub ambient_cues: bool,
}

/// Domain-specific blueprint parameters for `live_journey_glance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveJourneyGlanceSpec {
    /// Maximum concurrent iOS Live Activity / Dynamic Island slots (`3`).
    pub max_concurrent_island_slots: u8,
    /// Android 16/17 Live Update template styles (`ProgressStyle`, `Metric Style`).
    pub android_live_update_styles: Vec<String>,
    /// Supported real-time local journey domains (`flight`, `rideshare`, `delivery`, `workout`).
    pub supported_journey_domains: Vec<String>,
    /// Enforces Android `Notification.Builder.setOnlyAlertOnce(true)` & silent Live Activity refresh.
    pub set_only_alert_once: bool,
    /// Zero-launch lock-screen glance without cold-starting the full app UI.
    pub zero_launch_lock_screen: bool,
}

/// Domain-specific blueprint parameters for `notification_triage_focus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationTriageSpec {
    /// Priority notification channels in descending urgency order.
    pub priority_channels: Vec<String>,
    /// Number of scheduled temporal digest batches per day (`3`).
    pub temporal_batches_per_day: u8,
    /// Scheduled local batch delivery times (`HH:MM`).
    pub batch_schedule_local_times: Vec<String>,
    /// Burst alert count within `burst_window_secs` that engages dampening.
    pub burst_threshold_count: u8,
    /// Rolling burst detection window in seconds.
    pub burst_window_secs: u16,
    /// Cooldown dampening duration in seconds once burst mode triggers.
    pub burst_cooldown_secs: u16,
    /// Hard-locked domains forbidden from AI summarization (`["breaking_news", "banking", "medical", "legal"]`).
    pub ai_summary_blocked_domains: Vec<String>,
    /// Reference factual-error rate percentage (`19%`, BBC study).
    pub bbc_factual_error_safeguard_pct: u8,
}

/// Domain-specific blueprint parameters for `offline_voice_capture_studio`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfflineVoiceCaptureSpec {
    /// Maximum continuous offline lecture/meeting transcription duration in hours (`18`).
    pub max_local_session_hours: u16,
    /// Expressive Captions (`volume_caps`, `emotion_tags`, `ambient_cues`).
    pub expressive_captions: ExpressiveCaptionsSpec,
    /// Minimum voice-first capture speedup multiplier vs mobile typing (`1.5x`).
    pub capture_speed_multiplier_min: f32,
    /// Maximum voice-first capture speedup multiplier vs mobile typing (`3.0x`).
    pub capture_speed_multiplier_max: f32,
    /// Non-destructive local waveform highlight & trim editor enabled.
    pub waveform_highlight_trim: bool,
}

/// Domain-specific blueprint parameters for `sovereign_passkey_nfc_airlock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SovereignPasskeyNfcSpec {
    /// Local FIDO2/WebAuthn passkey ceremonies with biometric CONFIRM/REJECT contrast.
    pub fido_passkeys_enabled: bool,
    /// Explicit biometric CONFIRM tactile token (`HapticToken::Confirm`).
    pub biometric_confirm_token: HapticToken,
    /// Explicit biometric REJECT tactile token (`HapticToken::Reject`).
    pub biometric_reject_token: HapticToken,
    /// NFC Host Card Emulation / Apple Express Mode Power Reserve support.
    pub nfc_hce_express_power_reserve: bool,
    /// Automatic non-NFC optical QR fallback identifier (`camera_optical_qr`).
    pub non_nfc_fallback_channel: String,
    /// UWB / Bluetooth 6.0 Channel Sounding precision proximity finder.
    pub uwb_bt6_channel_sounding: bool,
    /// Android Private Space / iOS Locked & Hidden zero-leakage vault isolation.
    pub private_space_zero_leakage_lock: bool,
}

/// Domain-specific blueprint parameters for `ambient_home_routines_dock`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AmbientHomeDockSpec {
    /// Lock-screen & Quick Settings surface availability.
    pub lock_screen_quick_settings: bool,
    /// Strictly local smart-home mesh protocols (`matter_local`, `thread_local`).
    pub local_mesh_protocols: Vec<String>,
    /// Continuous tactile swipe-to-dim control enabled.
    pub swipe_to_dim_enabled: bool,
    /// Verified continuous haptic detent envelope (`>= 20 ms` spacing, `>= 16` points).
    pub detent_envelope: HapticEnvelopeSpec,
    /// Local zero-cloud automation trigger sources (`wifi`, `bluetooth`, `nfc`, `bedtime`).
    pub local_triggers: Vec<String>,
}

/// Apple Watch / Wear OS eyes-free directional turn haptic cue pattern.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectionalTurnCueSpec {
    /// Human-readable cue label (`"2x3 taps"`, `"12 steady taps"`, `"1 long pulse"`).
    pub pattern_label: String,
    /// Number of rhythmic pulse groups.
    pub groups: u8,
    /// Taps emitted per group.
    pub taps_per_group: u8,
    /// Whether the cue uses a single sustained pulse instead of discrete taps.
    pub sustained_pulse: bool,
    /// Associated semantic haptic token.
    pub token: HapticToken,
}

/// Domain-specific blueprint parameters for `curb_cut_sensory_companion`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurbCutSensorySpec {
    /// Expressive Captions (`volume_caps`, `emotion_tags`, `ambient_cues`).
    pub expressive_captions: ExpressiveCaptionsSpec,
    /// Peripheral Vehicle Motion Cues dots counteracting passenger motion sickness.
    pub vehicle_motion_cues_peripheral_dots: bool,
    /// Offline on-device Sound & Name Recognition alerts.
    pub sound_and_name_recognition_alerts: bool,
    /// Left-turn directional wearable cue (`2x3 taps`).
    pub turn_left_haptic: DirectionalTurnCueSpec,
    /// Right-turn directional wearable cue (`12 steady taps`).
    pub turn_right_haptic: DirectionalTurnCueSpec,
    /// Destination arrival wearable cue (`1 long pulse`).
    pub arrived_haptic: DirectionalTurnCueSpec,
    /// Bedtime Grayscale circadian sleep hygiene mode enabled.
    pub bedtime_grayscale_enabled: bool,
    /// Gradual warm Sunrise wake alarm enabled.
    pub sunrise_alarm_enabled: bool,
}

/// Typed payload capturing the rich domain specification of each multimodal use case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MultimodalUseCaseDetail {
    /// `live_journey_glance` specification.
    LiveJourneyGlance(LiveJourneyGlanceSpec),
    /// `notification_triage_focus` specification.
    NotificationTriageFocus(NotificationTriageSpec),
    /// `offline_voice_capture_studio` specification.
    OfflineVoiceCaptureStudio(OfflineVoiceCaptureSpec),
    /// `sovereign_passkey_nfc_airlock` specification.
    SovereignPasskeyNfcAirlock(SovereignPasskeyNfcSpec),
    /// `ambient_home_routines_dock` specification.
    AmbientHomeRoutinesDock(AmbientHomeDockSpec),
    /// `curb_cut_sensory_companion` specification.
    CurbCutSensoryCompanion(CurbCutSensorySpec),
}

/// Complete strictly-offline (`0 B` cloud egress) multimodal use-case blueprint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultimodalUseCaseBlueprint {
    /// Closed blueprint identifier.
    pub id: MultimodalUseCaseId,
    /// Stable `snake_case` wire identifier.
    pub blueprint_id: String,
    /// Human-readable title.
    pub title: String,
    /// Concise value proposition.
    pub summary: String,
    /// Enforced privacy mode (always [`PrivacyMode::SovereignDeviceOnly`]).
    pub privacy_mode: PrivacyMode,
    /// Enforced cloud egress byte count (always `0 B`).
    pub cloud_egress_bytes: u64,
    /// Recommended Day visual style paired with this use case.
    pub recommended_day_style: MultimodalStyleId,
    /// Recommended Night visual style paired with this use case.
    pub recommended_night_style: MultimodalStyleId,
    /// Hardware & platform interfaces leveraged locally (automatically substituted when absent).
    pub interfaces: Vec<HardwareInterfaceKind>,
    /// Interactive controls audited against Hoober's inverted Fitts's Law.
    pub ergonomic_controls: Vec<ErgonomicControlSpec>,
    /// Semantic haptic bindings audited against [`validate_semantic_haptic`].
    pub haptic_bindings: Vec<SemanticHapticBinding>,
    /// Domain-specific multimodal blueprint specification.
    pub detail: MultimodalUseCaseDetail,
}

fn build_ambient_dimmer_waveform_envelope() -> HapticEnvelopeSpec {
    // 16 smooth detent control points spaced 25 ms apart (>= 20 ms spacing, >= 16 points).
    let control_points = (0..16_u32)
        .map(|i| {
            let intensity = (15 + i * 5) as f32 / 100.0;
            let sharpness_or_freq = (80 + i * 10) as f32;
            HapticEnvelopeControlPoint {
                timestamp_ms: i * 25,
                intensity,
                sharpness_or_freq,
            }
        })
        .collect();

    HapticEnvelopeSpec {
        name: "matter_thread_swipe_to_dim_detents".to_string(),
        kind: HapticEnvelopeKind::WaveformEnvelope,
        min_control_point_spacing_ms: MIN_HAPTIC_CONTROL_POINT_SPACING_MS,
        min_control_points: MIN_WAVEFORM_ENVELOPE_CONTROL_POINTS,
        control_points,
    }
}

/// Build the canonical strictly-offline [`MultimodalUseCaseBlueprint`] for one of the 6 use cases.
pub fn multimodal_use_case_blueprint(id: MultimodalUseCaseId) -> MultimodalUseCaseBlueprint {
    match id {
        MultimodalUseCaseId::LiveJourneyGlance => MultimodalUseCaseBlueprint {
            id,
            blueprint_id: id.as_str().to_string(),
            title: "Live Journey Glance".to_string(),
            summary: "Zero-launch Live Activity / Dynamic Island (up to 3 slots) and Android 16/17 ProgressStyle & Metric Style Live Updates for flights, rideshares, deliveries, and workouts with set_only_alert_once=true.".to_string(),
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
            cloud_egress_bytes: MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES,
            recommended_day_style: MultimodalStyleId::TintedLiquidGlassDay,
            recommended_night_style: MultimodalStyleId::TintedLiquidGlassNocturne,
            interfaces: vec![
                HardwareInterfaceKind::Barometer,
                HardwareInterfaceKind::Haptics,
                HardwareInterfaceKind::Uwb,
                HardwareInterfaceKind::Bluetooth,
                HardwareInterfaceKind::Gms,
            ],
            ergonomic_controls: vec![
                ErgonomicControlSpec {
                    control_id: "island_slot_switch".to_string(),
                    label: "Switch Active Journey Slot".to_string(),
                    zone: TouchTargetZone::Center,
                    target_size_dp_or_pt: 46.0,
                },
                ErgonomicControlSpec {
                    control_id: "eta_refresh_edge".to_string(),
                    label: "Pin ETA Metric Card".to_string(),
                    zone: TouchTargetZone::Edge,
                    target_size_dp_or_pt: 48.0,
                },
                ErgonomicControlSpec {
                    control_id: "end_journey_corner".to_string(),
                    label: "End Live Journey".to_string(),
                    zone: TouchTargetZone::Corner,
                    target_size_dp_or_pt: 54.0,
                },
            ],
            haptic_bindings: vec![
                SemanticHapticBinding {
                    action: SemanticActionKind::SilentProgressUpdate,
                    token: HapticToken::None,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::NavigationArrived,
                    token: HapticToken::ArrivalLongPulse,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::NeutralTap,
                    token: HapticToken::SubtleSelection,
                },
            ],
            detail: MultimodalUseCaseDetail::LiveJourneyGlance(LiveJourneyGlanceSpec {
                max_concurrent_island_slots: MAX_DYNAMIC_ISLAND_SLOTS,
                android_live_update_styles: vec![
                    "ProgressStyle".to_string(),
                    "Metric Style".to_string(),
                ],
                supported_journey_domains: vec![
                    "flight".to_string(),
                    "rideshare".to_string(),
                    "delivery".to_string(),
                    "workout".to_string(),
                ],
                set_only_alert_once: true,
                zero_launch_lock_screen: true,
            }),
        },
        MultimodalUseCaseId::NotificationTriageFocus => MultimodalUseCaseBlueprint {
            id,
            blueprint_id: id.as_str().to_string(),
            title: "Notification Triage & Calm Focus".to_string(),
            summary: "Priority channels, 3x/day temporal batching, burst cooldown dampening, and hard-locked AI-summary blocklist on breaking_news, banking, medical, and legal.".to_string(),
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
            cloud_egress_bytes: MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES,
            recommended_day_style: MultimodalStyleId::Material3ExpressiveSpringDay,
            recommended_night_style: MultimodalStyleId::Material3ExpressiveSpringNight,
            interfaces: vec![
                HardwareInterfaceKind::Haptics,
                HardwareInterfaceKind::Biometric,
                HardwareInterfaceKind::Gms,
            ],
            ergonomic_controls: vec![
                ErgonomicControlSpec {
                    control_id: "open_digest_card".to_string(),
                    label: "Expand Batched Digest".to_string(),
                    zone: TouchTargetZone::Center,
                    target_size_dp_or_pt: 46.0,
                },
                ErgonomicControlSpec {
                    control_id: "snooze_channel_edge".to_string(),
                    label: "Cooldown Burst Channel".to_string(),
                    zone: TouchTargetZone::Edge,
                    target_size_dp_or_pt: 50.0,
                },
                ErgonomicControlSpec {
                    control_id: "clear_batch_corner".to_string(),
                    label: "Archive Batch".to_string(),
                    zone: TouchTargetZone::Corner,
                    target_size_dp_or_pt: 54.0,
                },
            ],
            haptic_bindings: vec![
                SemanticHapticBinding {
                    action: SemanticActionKind::SafetyWarning,
                    token: HapticToken::Warning,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::GenericScroll,
                    token: HapticToken::SubtleSelection,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::TaskCompleted,
                    token: HapticToken::Tick,
                },
            ],
            detail: MultimodalUseCaseDetail::NotificationTriageFocus(NotificationTriageSpec {
                priority_channels: vec![
                    "vip_human".to_string(),
                    "time_sensitive_local".to_string(),
                    "batched_digest".to_string(),
                    "silent_archive".to_string(),
                ],
                temporal_batches_per_day: 3,
                batch_schedule_local_times: vec![
                    "08:30".to_string(),
                    "13:00".to_string(),
                    "18:30".to_string(),
                ],
                burst_threshold_count: 3,
                burst_window_secs: 60,
                burst_cooldown_secs: 300,
                ai_summary_blocked_domains: AI_SUMMARY_BLOCKED_DOMAINS
                    .iter()
                    .map(|&s| s.to_string())
                    .collect(),
                bbc_factual_error_safeguard_pct: BBC_AI_SUMMARY_ERROR_RATE_PCT,
            }),
        },
        MultimodalUseCaseId::OfflineVoiceCaptureStudio => MultimodalUseCaseBlueprint {
            id,
            blueprint_id: id.as_str().to_string(),
            title: "Offline Voice Capture Studio".to_string(),
            summary: "Local 18-hour lecture and meeting transcription studio with Expressive Captions (volume_caps, emotion_tags, ambient_cues), 1.5-3x voice-first speed, and waveform highlight trim.".to_string(),
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
            cloud_egress_bytes: MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES,
            recommended_day_style: MultimodalStyleId::ArchivalEInkSunlightDay,
            recommended_night_style: MultimodalStyleId::Material3ExpressiveSpringNight,
            interfaces: vec![
                HardwareInterfaceKind::Microphone,
                HardwareInterfaceKind::Haptics,
                HardwareInterfaceKind::Biometric,
                HardwareInterfaceKind::Gms,
            ],
            ergonomic_controls: vec![
                ErgonomicControlSpec {
                    control_id: "waveform_scrub_center".to_string(),
                    label: "Scrub & Highlight Waveform".to_string(),
                    zone: TouchTargetZone::Center,
                    target_size_dp_or_pt: 48.0,
                },
                ErgonomicControlSpec {
                    control_id: "bookmark_moment_edge".to_string(),
                    label: "Drop Chapter Highlight".to_string(),
                    zone: TouchTargetZone::Edge,
                    target_size_dp_or_pt: 50.0,
                },
                ErgonomicControlSpec {
                    control_id: "record_toggle_corner".to_string(),
                    label: "Start / Stop Local Capture".to_string(),
                    zone: TouchTargetZone::Corner,
                    target_size_dp_or_pt: 56.0,
                },
            ],
            haptic_bindings: vec![
                SemanticHapticBinding {
                    action: SemanticActionKind::TaskCompleted,
                    token: HapticToken::Confirm,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::DetentScrub,
                    token: HapticToken::Tick,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::NeutralTap,
                    token: HapticToken::SubtleSelection,
                },
            ],
            detail: MultimodalUseCaseDetail::OfflineVoiceCaptureStudio(OfflineVoiceCaptureSpec {
                max_local_session_hours: 18,
                expressive_captions: ExpressiveCaptionsSpec {
                    volume_caps: true,
                    emotion_tags: true,
                    ambient_cues: true,
                },
                capture_speed_multiplier_min: 1.5,
                capture_speed_multiplier_max: 3.0,
                waveform_highlight_trim: true,
            }),
        },
        MultimodalUseCaseId::SovereignPasskeyNfcAirlock => MultimodalUseCaseBlueprint {
            id,
            blueprint_id: id.as_str().to_string(),
            title: "Sovereign Passkey & NFC Airlock".to_string(),
            summary: "FIDO Passkeys with biometric CONFIRM/REJECT contrast, NFC HCE / Express Mode Power Reserve (optical QR fallback on non-NFC tablets), UWB/BT 6.0 Channel Sounding precision finder, and Private Space zero-leakage lock.".to_string(),
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
            cloud_egress_bytes: MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES,
            recommended_day_style: MultimodalStyleId::TintedLiquidGlassDay,
            recommended_night_style: MultimodalStyleId::TintedLiquidGlassNocturne,
            interfaces: vec![
                HardwareInterfaceKind::Biometric,
                HardwareInterfaceKind::Nfc,
                HardwareInterfaceKind::Uwb,
                HardwareInterfaceKind::Camera,
                HardwareInterfaceKind::Bluetooth,
                HardwareInterfaceKind::Haptics,
                HardwareInterfaceKind::Gms,
            ],
            ergonomic_controls: vec![
                ErgonomicControlSpec {
                    control_id: "passkey_verify_center".to_string(),
                    label: "Inspect Passkey Challenge".to_string(),
                    zone: TouchTargetZone::Center,
                    target_size_dp_or_pt: 48.0,
                },
                ErgonomicControlSpec {
                    control_id: "biometric_approve_edge".to_string(),
                    label: "Biometric Confirm".to_string(),
                    zone: TouchTargetZone::Edge,
                    target_size_dp_or_pt: 52.0,
                },
                ErgonomicControlSpec {
                    control_id: "private_space_panic_corner".to_string(),
                    label: "Lock Private Space".to_string(),
                    zone: TouchTargetZone::Corner,
                    target_size_dp_or_pt: 56.0,
                },
            ],
            haptic_bindings: vec![
                SemanticHapticBinding {
                    action: SemanticActionKind::BiometricConfirm,
                    token: HapticToken::Confirm,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::BiometricReject,
                    token: HapticToken::Reject,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::SafetyWarning,
                    token: HapticToken::Warning,
                },
            ],
            detail: MultimodalUseCaseDetail::SovereignPasskeyNfcAirlock(SovereignPasskeyNfcSpec {
                fido_passkeys_enabled: true,
                biometric_confirm_token: HapticToken::Confirm,
                biometric_reject_token: HapticToken::Reject,
                nfc_hce_express_power_reserve: true,
                non_nfc_fallback_channel: "camera_optical_qr".to_string(),
                uwb_bt6_channel_sounding: true,
                private_space_zero_leakage_lock: true,
            }),
        },
        MultimodalUseCaseId::AmbientHomeRoutinesDock => MultimodalUseCaseBlueprint {
            id,
            blueprint_id: id.as_str().to_string(),
            title: "Ambient Home Routines Dock".to_string(),
            summary: "Lock-screen & Quick Settings local Matter/Thread swipe-to-dim controls with continuous BasicEnvelopeBuilder / Core Haptics detent curves (>= 20 ms spacing, >= 16 points) and Wi-Fi/BT/NFC/Bedtime triggers.".to_string(),
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
            cloud_egress_bytes: MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES,
            recommended_day_style: MultimodalStyleId::TintedLiquidGlassDay,
            recommended_night_style: MultimodalStyleId::TintedLiquidGlassNocturne,
            interfaces: vec![
                HardwareInterfaceKind::Bluetooth,
                HardwareInterfaceKind::Nfc,
                HardwareInterfaceKind::Haptics,
                HardwareInterfaceKind::Gms,
            ],
            ergonomic_controls: vec![
                ErgonomicControlSpec {
                    control_id: "dimmer_slider_center".to_string(),
                    label: "Swipe-to-Dim Matter Light".to_string(),
                    zone: TouchTargetZone::Center,
                    target_size_dp_or_pt: 48.0,
                },
                ErgonomicControlSpec {
                    control_id: "scene_preset_edge".to_string(),
                    label: "Toggle Thread Scene".to_string(),
                    zone: TouchTargetZone::Edge,
                    target_size_dp_or_pt: 50.0,
                },
                ErgonomicControlSpec {
                    control_id: "all_off_bedtime_corner".to_string(),
                    label: "Trigger Bedtime All-Off".to_string(),
                    zone: TouchTargetZone::Corner,
                    target_size_dp_or_pt: 54.0,
                },
            ],
            haptic_bindings: vec![
                SemanticHapticBinding {
                    action: SemanticActionKind::DetentScrub,
                    token: HapticToken::DetentEnvelope,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::TaskCompleted,
                    token: HapticToken::Confirm,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::NeutralTap,
                    token: HapticToken::Tick,
                },
            ],
            detail: MultimodalUseCaseDetail::AmbientHomeRoutinesDock(AmbientHomeDockSpec {
                lock_screen_quick_settings: true,
                local_mesh_protocols: vec!["matter_local".to_string(), "thread_local".to_string()],
                swipe_to_dim_enabled: true,
                detent_envelope: build_ambient_dimmer_waveform_envelope(),
                local_triggers: vec![
                    "wifi".to_string(),
                    "bluetooth".to_string(),
                    "nfc".to_string(),
                    "bedtime".to_string(),
                ],
            }),
        },
        MultimodalUseCaseId::CurbCutSensoryCompanion => MultimodalUseCaseBlueprint {
            id,
            blueprint_id: id.as_str().to_string(),
            title: "Curb-Cut Sensory Companion".to_string(),
            summary: "Expressive Captions, Vehicle Motion Cues peripheral dots, offline Sound & Name Recognition alerts, Apple Watch directional turn haptics (Left=2x3 taps, Right=12 steady taps, Arrived=1 long pulse), and Bedtime Grayscale + Sunrise alarm.".to_string(),
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
            cloud_egress_bytes: MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES,
            recommended_day_style: MultimodalStyleId::ArchivalEInkSunlightDay,
            recommended_night_style: MultimodalStyleId::BedtimeGrayscaleCircadianNight,
            interfaces: vec![
                HardwareInterfaceKind::Microphone,
                HardwareInterfaceKind::Barometer,
                HardwareInterfaceKind::Haptics,
                HardwareInterfaceKind::Bluetooth,
                HardwareInterfaceKind::Gms,
            ],
            ergonomic_controls: vec![
                ErgonomicControlSpec {
                    control_id: "captions_overlay_center".to_string(),
                    label: "Toggle Expressive Captions".to_string(),
                    zone: TouchTargetZone::Center,
                    target_size_dp_or_pt: 48.0,
                },
                ErgonomicControlSpec {
                    control_id: "motion_cues_edge".to_string(),
                    label: "Vehicle Motion Cues".to_string(),
                    zone: TouchTargetZone::Edge,
                    target_size_dp_or_pt: 50.0,
                },
                ErgonomicControlSpec {
                    control_id: "bedtime_sunrise_corner".to_string(),
                    label: "Arm Bedtime & Sunrise".to_string(),
                    zone: TouchTargetZone::Corner,
                    target_size_dp_or_pt: 56.0,
                },
            ],
            haptic_bindings: vec![
                SemanticHapticBinding {
                    action: SemanticActionKind::NavigationTurnLeft,
                    token: HapticToken::DirectionalLeft2x3,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::NavigationTurnRight,
                    token: HapticToken::DirectionalRight12Steady,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::NavigationArrived,
                    token: HapticToken::ArrivalLongPulse,
                },
                SemanticHapticBinding {
                    action: SemanticActionKind::SafetyWarning,
                    token: HapticToken::Warning,
                },
            ],
            detail: MultimodalUseCaseDetail::CurbCutSensoryCompanion(CurbCutSensorySpec {
                expressive_captions: ExpressiveCaptionsSpec {
                    volume_caps: true,
                    emotion_tags: true,
                    ambient_cues: true,
                },
                vehicle_motion_cues_peripheral_dots: true,
                sound_and_name_recognition_alerts: true,
                turn_left_haptic: DirectionalTurnCueSpec {
                    pattern_label: "2x3 taps".to_string(),
                    groups: 2,
                    taps_per_group: 3,
                    sustained_pulse: false,
                    token: HapticToken::DirectionalLeft2x3,
                },
                turn_right_haptic: DirectionalTurnCueSpec {
                    pattern_label: "12 steady taps".to_string(),
                    groups: 1,
                    taps_per_group: 12,
                    sustained_pulse: false,
                    token: HapticToken::DirectionalRight12Steady,
                },
                arrived_haptic: DirectionalTurnCueSpec {
                    pattern_label: "1 long pulse".to_string(),
                    groups: 1,
                    taps_per_group: 1,
                    sustained_pulse: true,
                    token: HapticToken::ArrivalLongPulse,
                },
                bedtime_grayscale_enabled: true,
                sunrise_alarm_enabled: true,
            }),
        },
    }
}

/// Return all 6 canonical multimodal offline use-case blueprints.
pub fn list_multimodal_use_cases() -> Vec<MultimodalUseCaseBlueprint> {
    MultimodalUseCaseId::ALL
        .iter()
        .map(|&id| multimodal_use_case_blueprint(id))
        .collect()
}

// ============================================================================
// 5. Device-Adaptive Interface Substitution & Form-Factor Layout Resolution
// ============================================================================

/// Physical device form factor determining thumb-arc bottom controls vs split-pane layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceFormFactor {
    /// One-handed compact or flagship phone (`< 600 dp/pt`): bottom thumb-arc primary controls.
    #[default]
    Compact,
    /// Unfolded foldable (`600..840 dp/pt`): adaptive dual-column layout with bottom dock.
    Foldable,
    /// Tablet / iPad (`>= 840 dp/pt` or iPadOS): persistent split-pane master/detail layout.
    Tablet,
}

/// Snapshot of local hardware interfaces and OS accessibility toggles on the host device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceInterfaceSnapshot {
    /// Physical form factor (`compact`, `foldable`, `tablet`).
    pub form_factor: DeviceFormFactor,
    /// NFC NDEF/HCE hardware present.
    pub nfc: bool,
    /// Barometric pressure sensor present.
    pub barometer: bool,
    /// Linear resonant / Taptic haptic actuator present.
    pub haptics: bool,
    /// Ultra-Wideband (UWB) or Bluetooth 6.0 Channel Sounding present.
    pub uwb: bool,
    /// Google Mobile Services / platform cloud stack present (`false` on de-Googled Android & iOS).
    pub gms: bool,
    /// Optical camera present.
    pub camera: bool,
    /// Microphone present.
    pub microphone: bool,
    /// Bluetooth radio present.
    pub bluetooth: bool,
    /// Hardware biometric authenticator present.
    pub biometric: bool,
    /// OS Reduce Transparency accessibility setting enabled.
    pub reduce_transparency: bool,
    /// OS Increase Contrast accessibility setting enabled.
    pub increase_contrast: bool,
}

impl DeviceInterfaceSnapshot {
    /// Flagship compact Android phone with full sensor array and GMS present.
    pub const fn flagship_android_compact() -> Self {
        Self {
            form_factor: DeviceFormFactor::Compact,
            nfc: true,
            barometer: true,
            haptics: true,
            uwb: true,
            gms: true,
            camera: true,
            microphone: true,
            bluetooth: true,
            biometric: true,
            reduce_transparency: false,
            increase_contrast: false,
        }
    }

    /// Non-NFC iPadOS tablet lacking NFC, haptics, UWB, and GMS.
    pub const fn ipad_non_nfc_tablet() -> Self {
        Self {
            form_factor: DeviceFormFactor::Tablet,
            nfc: false,
            barometer: true,
            haptics: false,
            uwb: false,
            gms: false,
            camera: true,
            microphone: true,
            bluetooth: true,
            biometric: true,
            reduce_transparency: false,
            increase_contrast: false,
        }
    }

    /// De-Googled compact phone (e.g. GrapheneOS) without GMS, barometer, or UWB.
    pub const fn degoogled_compact() -> Self {
        Self {
            form_factor: DeviceFormFactor::Compact,
            nfc: true,
            barometer: false,
            haptics: true,
            uwb: false,
            gms: false,
            camera: true,
            microphone: true,
            bluetooth: true,
            biometric: true,
            reduce_transparency: false,
            increase_contrast: false,
        }
    }
}

/// Record of one deterministic hardware/platform interface substitution applied for a host device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareSubstitution {
    /// Absent hardware/platform interface (`nfc`, `barometer`, `haptics`, `uwb`, `gms`).
    pub missing_interface: String,
    /// Offline substitute activated (`camera_optical_qr`, `manual_symptom_log`, `visual_pulse`,
    /// `bluetooth_rssi_chime`, `sovereign_local_vault`).
    pub substitute_interface: String,
    /// Concise UX rationale for the automatic fallback.
    pub rationale: String,
}

/// Resolved form-factor layout posture for an adapted multimodal blueprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdaptedLayoutMode {
    /// One-handed compact phone layout placing primary actions inside the bottom thumb arc.
    CompactThumbArcBottomControls,
    /// Unfolded foldable layout pairing dual panes with a thumb-accessible bottom dock.
    FoldableDualColumnDock,
    /// Tablet split-pane master/detail workspace with persistent sidebar and detail canvas.
    TabletSplitPane,
}

/// Result of [`adapt_multimodal_use_case_for_device`] combining hardware-adaptive substitutions,
/// form-factor ergonomics, and verified Day/Night style audits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdaptedMultimodalBlueprint {
    /// Source multimodal use-case blueprint.
    pub blueprint: MultimodalUseCaseBlueprint,
    /// Target device form factor.
    pub form_factor: DeviceFormFactor,
    /// Resolved form-factor layout posture.
    pub layout_mode: AdaptedLayoutMode,
    /// `true` when primary controls are anchored to the bottom thumb arc (`Compact` / `Foldable`).
    pub thumb_arc_bottom_controls: bool,
    /// `true` when persistent split-pane master/detail presentation is active (`Tablet` / `Foldable`).
    pub split_pane_enabled: bool,
    /// Effective local interface names after applying all hardware substitutions.
    pub effective_interfaces: Vec<String>,
    /// Automatic hardware/platform substitutions applied for absent capabilities.
    pub substitutions: Vec<HardwareSubstitution>,
    /// Adapted Day visual style with device accessibility overrides applied.
    pub resolved_day_style: MultimodalStyleSpec,
    /// Verified legibility audit for `resolved_day_style`.
    pub day_style_audit: StyleLegibilityAudit,
    /// Adapted Night visual style with device accessibility overrides applied.
    pub resolved_night_style: MultimodalStyleSpec,
    /// Verified legibility audit for `resolved_night_style`.
    pub night_style_audit: StyleLegibilityAudit,
    /// Guaranteed zero-cloud egress byte count (`0 B`).
    pub cloud_egress_bytes: u64,
}

/// Resolve a multimodal use-case blueprint against a concrete [`DeviceInterfaceSnapshot`].
///
/// Automatically substitutes absent interfaces with strictly-offline local equivalents:
/// - `!nfc -> camera_optical_qr`
/// - `!barometer -> manual_symptom_log`
/// - `!haptics -> visual_pulse`
/// - `!uwb -> bluetooth_rssi_chime`
/// - `!gms -> sovereign_local_vault`
///
/// Also adapts layout posture to [`DeviceFormFactor`] (`Compact` bottom thumb-arc controls vs
/// `Tablet` split pane) and applies OS `reduce_transparency` & `increase_contrast` overrides
/// to the paired Day and Night visual styles.
pub fn adapt_multimodal_use_case_for_device(
    use_case_id: MultimodalUseCaseId,
    device: &DeviceInterfaceSnapshot,
) -> AdaptedMultimodalBlueprint {
    let blueprint = multimodal_use_case_blueprint(use_case_id);
    let mut effective_interfaces = Vec::with_capacity(blueprint.interfaces.len());
    let mut substitutions = Vec::new();

    for &iface in &blueprint.interfaces {
        match iface {
            HardwareInterfaceKind::Nfc if !device.nfc => {
                effective_interfaces.push("camera_optical_qr".to_string());
                substitutions.push(HardwareSubstitution {
                    missing_interface: "nfc".to_string(),
                    substitute_interface: "camera_optical_qr".to_string(),
                    rationale: "Device lacks NFC hardware (e.g. iPad); substituting local optical QR scan/present flow.".to_string(),
                });
            }
            HardwareInterfaceKind::Barometer if !device.barometer => {
                effective_interfaces.push("manual_symptom_log".to_string());
                substitutions.push(HardwareSubstitution {
                    missing_interface: "barometer".to_string(),
                    substitute_interface: "manual_symptom_log".to_string(),
                    rationale: "Device lacks barometric pressure sensor; substituting offline manual symptom & elevation check-in.".to_string(),
                });
            }
            HardwareInterfaceKind::Haptics if !device.haptics => {
                effective_interfaces.push("visual_pulse".to_string());
                substitutions.push(HardwareSubstitution {
                    missing_interface: "haptics".to_string(),
                    substitute_interface: "visual_pulse".to_string(),
                    rationale: "Device lacks haptic actuator; substituting high-contrast peripheral visual pulse feedback.".to_string(),
                });
            }
            HardwareInterfaceKind::Uwb if !device.uwb => {
                effective_interfaces.push("bluetooth_rssi_chime".to_string());
                substitutions.push(HardwareSubstitution {
                    missing_interface: "uwb".to_string(),
                    substitute_interface: "bluetooth_rssi_chime".to_string(),
                    rationale: "Device lacks UWB / BT 6.0 Channel Sounding; substituting local BLE RSSI proximity chime.".to_string(),
                });
            }
            HardwareInterfaceKind::Gms if !device.gms => {
                effective_interfaces.push("sovereign_local_vault".to_string());
                substitutions.push(HardwareSubstitution {
                    missing_interface: "gms".to_string(),
                    substitute_interface: "sovereign_local_vault".to_string(),
                    rationale: "Device runs without GMS; routing credential, digest, and notification state strictly through sovereign_local_vault.".to_string(),
                });
            }
            other => {
                effective_interfaces.push(other.as_str().to_string());
            }
        }
    }

    let (layout_mode, thumb_arc_bottom_controls, split_pane_enabled) = match device.form_factor {
        DeviceFormFactor::Compact => (
            AdaptedLayoutMode::CompactThumbArcBottomControls,
            true,
            false,
        ),
        DeviceFormFactor::Foldable => (AdaptedLayoutMode::FoldableDualColumnDock, true, true),
        DeviceFormFactor::Tablet => (AdaptedLayoutMode::TabletSplitPane, false, true),
    };

    let resolved_day_style = apply_style_accessibility_overrides(
        &multimodal_style_spec(blueprint.recommended_day_style),
        device.reduce_transparency,
        device.increase_contrast,
    );
    let day_style_audit = validate_style_legibility(&resolved_day_style);

    let resolved_night_style = apply_style_accessibility_overrides(
        &multimodal_style_spec(blueprint.recommended_night_style),
        device.reduce_transparency,
        device.increase_contrast,
    );
    let night_style_audit = validate_style_legibility(&resolved_night_style);

    AdaptedMultimodalBlueprint {
        blueprint,
        form_factor: device.form_factor,
        layout_mode,
        thumb_arc_bottom_controls,
        split_pane_enabled,
        effective_interfaces,
        substitutions,
        resolved_day_style,
        day_style_audit,
        resolved_night_style,
        night_style_audit,
        cloud_egress_bytes: MULTIMODAL_ZERO_CLOUD_EGRESS_BYTES,
    }
}

/// Resolve a multimodal use-case blueprint by `snake_case` ID string against a host device snapshot.
pub fn adapt_multimodal_use_case_by_id(
    use_case_id: &str,
    device: &DeviceInterfaceSnapshot,
) -> Option<AdaptedMultimodalBlueprint> {
    let id = MultimodalUseCaseId::from_str_id(use_case_id)?;
    Some(adapt_multimodal_use_case_for_device(id, device))
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_srgb_luminance_and_wcag_contrast_vectors() {
        assert!((srgb_relative_luminance_hex("#000000").unwrap() - 0.0).abs() < 1e-12);
        assert!((srgb_relative_luminance_hex("#FFFFFF").unwrap() - 1.0).abs() < 1e-12);
        let bw = wcag_contrast_ratio_hex("#FFFFFF", "#000000").unwrap();
        assert!((bw - 21.0).abs() < 1e-9);
        assert_eq!(srgb_chroma_saturation_hex("#141414").unwrap(), 0.0);
        assert!(parse_srgb_hex("#ZZZZZZ").is_none());
    }

    #[test]
    fn all_six_styles_pass_legibility_and_strict_bounds() {
        let styles = list_multimodal_styles();
        assert_eq!(styles.len(), CANONICAL_MULTIMODAL_STYLE_COUNT);

        for spec in &styles {
            let audit = validate_style_legibility(spec);
            assert!(
                audit.passed,
                "style {:?} failed legibility: {:?}",
                spec.id, audit.violations
            );

            let surf_lum = audit.surface_luminance.unwrap();
            let primary_c = audit.primary_text_contrast.unwrap();
            let cta_c = audit.cta_text_contrast.unwrap();

            match spec.id {
                MultimodalStyleId::TintedLiquidGlassDay => {
                    assert!((0.72..=0.96).contains(&spec.glass_tint_opacity));
                    assert!(surf_lum >= 0.80);
                    assert!(primary_c >= 5.5);
                    assert!(audit.worst_case_glass_text_contrast.unwrap() >= 5.5);
                }
                MultimodalStyleId::TintedLiquidGlassNocturne => {
                    assert!(surf_lum <= 0.025);
                    assert!(spec.glass_tint_opacity >= 0.78);
                    assert!(primary_c >= 6.0);
                    assert!(audit.worst_case_glass_text_contrast.unwrap() >= 6.0);
                }
                MultimodalStyleId::Material3ExpressiveSpringDay => {
                    assert!(surf_lum >= 0.80);
                    let m3 = spec.material3_expressive.as_ref().unwrap();
                    assert_eq!(m3.expressive_fast.stiffness, 1400.0);
                    assert_eq!(m3.expressive_fast.damping, 0.72);
                    assert_eq!(m3.expressive_default.stiffness, 800.0);
                    assert_eq!(m3.expressive_default.damping, 0.80);
                    assert_eq!(m3.standard_calm.stiffness, 500.0);
                    assert_eq!(m3.standard_calm.damping, 0.92);
                }
                MultimodalStyleId::Material3ExpressiveSpringNight => {
                    assert!(surf_lum <= 0.022);
                    assert!(spec.material3_expressive.is_some());
                }
                MultimodalStyleId::BedtimeGrayscaleCircadianNight => {
                    assert!(surf_lum <= 0.018);
                    assert!(audit.max_measured_chroma_saturation.unwrap() <= 0.06);
                    let sunrise = spec.sunrise_ramp.unwrap();
                    assert!(sunrise.enabled);
                    assert!(sunrise.start_kelvin < sunrise.end_kelvin);
                }
                MultimodalStyleId::ArchivalEInkSunlightDay => {
                    assert!(surf_lum >= 0.88);
                    assert!(primary_c >= 9.0);
                    assert!(cta_c >= 9.0);
                }
            }
        }
    }

    #[test]
    fn all_six_styles_pass_all_accessibility_override_combinations() {
        for spec in list_multimodal_styles() {
            for reduce_transparency in [false, true] {
                for increase_contrast in [false, true] {
                    let overridden = apply_style_accessibility_overrides(
                        &spec,
                        reduce_transparency,
                        increase_contrast,
                    );
                    let audit = validate_style_legibility(&overridden);
                    assert!(
                        audit.passed,
                        "style {:?} failed with reduce_transparency={reduce_transparency} increase_contrast={increase_contrast}: {:?}",
                        spec.id, audit.violations
                    );
                    if increase_contrast {
                        assert!(audit.primary_text_contrast.unwrap() >= 7.0);
                        assert!(audit.cta_text_contrast.unwrap() >= 7.0);
                    }
                    if reduce_transparency {
                        assert_eq!(audit.effective_glass_tint_opacity, 1.0);
                    }
                }
            }
        }
    }

    #[test]
    fn validate_style_legibility_fails_closed_on_every_violation_class() {
        // 1. Night surface luminance > 0.03 fails closed.
        let mut bad_night =
            multimodal_style_spec(MultimodalStyleId::Material3ExpressiveSpringNight);
        bad_night.surface_hex = "#3A3A3A".to_string(); // L ~= 0.042 > 0.03
        let audit = validate_style_legibility(&bad_night);
        assert!(!audit.passed);
        assert!(audit
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::NightSurfaceLuminanceTooHigh));

        // 2. Day surface luminance < 0.80 fails closed.
        let mut bad_day = multimodal_style_spec(MultimodalStyleId::Material3ExpressiveSpringDay);
        bad_day.surface_hex = "#CCCCCC".to_string(); // L ~= 0.604 < 0.80
        let audit = validate_style_legibility(&bad_day);
        assert!(!audit.passed);
        assert!(audit
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::DaySurfaceLuminanceTooLow));

        // 3. Text contrast < 4.5 fails closed.
        let mut bad_text = multimodal_style_spec(MultimodalStyleId::Material3ExpressiveSpringDay);
        bad_text.text_primary_hex = "#B0A99F".to_string();
        let audit = validate_style_legibility(&bad_text);
        assert!(!audit.passed);
        assert!(audit
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::TextContrastTooLow));

        // 4. CTA contrast < 4.5 fails closed.
        let mut bad_cta = multimodal_style_spec(MultimodalStyleId::Material3ExpressiveSpringDay);
        bad_cta.cta_bg_hex = "#CBD5E1".to_string();
        bad_cta.cta_text_hex = "#FFFFFF".to_string();
        let audit = validate_style_legibility(&bad_cta);
        assert!(!audit.passed);
        assert!(audit
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::CtaContrastTooLow));

        // 5. Glass tint opacity < 0.72 without reduce_transparency fails closed (iOS 26 beta guard).
        let mut ios26_beta_glass = multimodal_style_spec(MultimodalStyleId::TintedLiquidGlassDay);
        ios26_beta_glass.glass_tint_opacity = 0.35;
        let audit = validate_style_legibility(&ios26_beta_glass);
        assert!(!audit.passed);
        assert!(audit
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::GlassTintOpacityBelowFloor));
        assert!(audit
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::WorstCaseGlassContrastTooLow));

        // 5b. With reduce_transparency = true, low opacity is overridden to solid 1.0 and passes.
        ios26_beta_glass.accessibility_overrides.reduce_transparency = true;
        let audit_rt = validate_style_legibility(&ios26_beta_glass);
        assert!(audit_rt.passed, "{:?}", audit_rt.violations);
        assert_eq!(audit_rt.effective_glass_tint_opacity, 1.0);

        // 6. Nocturne glass requires >= 0.78 opacity.
        let mut weak_nocturne = multimodal_style_spec(MultimodalStyleId::TintedLiquidGlassNocturne);
        weak_nocturne.glass_tint_opacity = 0.74;
        let audit_noc = validate_style_legibility(&weak_nocturne);
        assert!(!audit_noc.passed);
        assert!(audit_noc
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::GlassTintOpacityBelowFloor));

        // 7. Bedtime grayscale rejects saturated chroma (> 0.06).
        let mut vivid_bedtime =
            multimodal_style_spec(MultimodalStyleId::BedtimeGrayscaleCircadianNight);
        vivid_bedtime.cta_bg_hex = "#38BDF8".to_string();
        let audit_bed = validate_style_legibility(&vivid_bedtime);
        assert!(!audit_bed.passed);
        assert!(audit_bed
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::ChromaSaturationTooHigh));

        // 8. NaN opacity and malformed hex fail closed.
        let mut corrupt = multimodal_style_spec(MultimodalStyleId::TintedLiquidGlassDay);
        corrupt.glass_tint_opacity = f32::NAN;
        corrupt.canvas_hex = "not-a-color".to_string();
        let audit_corrupt = validate_style_legibility(&corrupt);
        assert!(!audit_corrupt.passed);
        assert!(audit_corrupt
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::InvalidGlassOpacity));
        assert!(audit_corrupt
            .violations
            .iter()
            .any(|v| v.kind == StyleLegibilityViolationKind::InvalidHexColor));
    }

    #[test]
    fn glass_tint_opacity_clamp_respects_day_and_nocturne_bounds() {
        assert_eq!(
            clamp_glass_tint_opacity(MultimodalStyleId::TintedLiquidGlassDay, 0.20),
            0.72
        );
        assert_eq!(
            clamp_glass_tint_opacity(MultimodalStyleId::TintedLiquidGlassDay, 0.99),
            0.96
        );
        assert_eq!(
            clamp_glass_tint_opacity(MultimodalStyleId::TintedLiquidGlassDay, f32::NAN),
            0.82
        );
        assert_eq!(
            clamp_glass_tint_opacity(MultimodalStyleId::TintedLiquidGlassNocturne, 0.50),
            0.78
        );
        assert_eq!(
            clamp_glass_tint_opacity(MultimodalStyleId::ArchivalEInkSunlightDay, 0.50),
            1.0
        );
    }

    #[test]
    fn all_six_blueprints_verify_zero_egress_ergonomics_haptics_and_domain_contracts() {
        let blueprints = list_multimodal_use_cases();
        assert_eq!(blueprints.len(), CANONICAL_MULTIMODAL_USE_CASE_COUNT);

        for bp in &blueprints {
            assert_eq!(bp.privacy_mode, PrivacyMode::SovereignDeviceOnly);
            assert_eq!(bp.cloud_egress_bytes, 0);
            assert_eq!(
                MultimodalUseCaseId::from_str_id(&bp.blueprint_id),
                Some(bp.id)
            );

            for ctrl in &bp.ergonomic_controls {
                assert!(
                    validate_touch_ergonomics(ctrl.zone, ctrl.target_size_dp_or_pt).is_ok(),
                    "blueprint {} control {} failed ergonomics",
                    bp.blueprint_id,
                    ctrl.control_id
                );
            }
            for binding in &bp.haptic_bindings {
                assert!(
                    validate_semantic_haptic(binding.action, binding.token).is_ok(),
                    "blueprint {} haptic {:?}->{:?} failed validation",
                    bp.blueprint_id,
                    binding.action,
                    binding.token
                );
            }

            match &bp.detail {
                MultimodalUseCaseDetail::LiveJourneyGlance(d) => {
                    assert_eq!(d.max_concurrent_island_slots, 3);
                    assert!(d.set_only_alert_once);
                    assert!(d
                        .android_live_update_styles
                        .iter()
                        .any(|s| s == "ProgressStyle"));
                    assert!(d
                        .android_live_update_styles
                        .iter()
                        .any(|s| s == "Metric Style"));
                    assert_eq!(d.supported_journey_domains.len(), 4);
                }
                MultimodalUseCaseDetail::NotificationTriageFocus(d) => {
                    assert_eq!(d.temporal_batches_per_day, 3);
                    assert_eq!(
                        d.ai_summary_blocked_domains,
                        vec!["breaking_news", "banking", "medical", "legal"]
                    );
                    assert_eq!(d.bbc_factual_error_safeguard_pct, 19);
                }
                MultimodalUseCaseDetail::OfflineVoiceCaptureStudio(d) => {
                    assert_eq!(d.max_local_session_hours, 18);
                    assert!(d.expressive_captions.volume_caps);
                    assert!(d.expressive_captions.emotion_tags);
                    assert!(d.expressive_captions.ambient_cues);
                    assert_eq!(d.capture_speed_multiplier_min, 1.5);
                    assert_eq!(d.capture_speed_multiplier_max, 3.0);
                    assert!(d.waveform_highlight_trim);
                }
                MultimodalUseCaseDetail::SovereignPasskeyNfcAirlock(d) => {
                    assert!(d.fido_passkeys_enabled);
                    assert_eq!(d.biometric_confirm_token, HapticToken::Confirm);
                    assert_eq!(d.biometric_reject_token, HapticToken::Reject);
                    assert!(d.nfc_hce_express_power_reserve);
                    assert_eq!(d.non_nfc_fallback_channel, "camera_optical_qr");
                    assert!(d.uwb_bt6_channel_sounding);
                    assert!(d.private_space_zero_leakage_lock);
                }
                MultimodalUseCaseDetail::AmbientHomeRoutinesDock(d) => {
                    assert!(d.lock_screen_quick_settings);
                    assert!(d.swipe_to_dim_enabled);
                    let env_audit = validate_haptic_envelope(&d.detent_envelope).unwrap();
                    assert!(env_audit.control_point_count >= 16);
                    assert!(env_audit.observed_min_spacing_ms >= 20);
                    assert_eq!(
                        d.local_triggers,
                        vec!["wifi", "bluetooth", "nfc", "bedtime"]
                    );
                }
                MultimodalUseCaseDetail::CurbCutSensoryCompanion(d) => {
                    assert!(d.expressive_captions.volume_caps);
                    assert!(d.expressive_captions.emotion_tags);
                    assert!(d.expressive_captions.ambient_cues);
                    assert!(d.vehicle_motion_cues_peripheral_dots);
                    assert!(d.sound_and_name_recognition_alerts);
                    assert_eq!(d.turn_left_haptic.pattern_label, "2x3 taps");
                    assert_eq!(
                        (d.turn_left_haptic.groups, d.turn_left_haptic.taps_per_group),
                        (2, 3)
                    );
                    assert_eq!(d.turn_right_haptic.pattern_label, "12 steady taps");
                    assert_eq!(
                        (
                            d.turn_right_haptic.groups,
                            d.turn_right_haptic.taps_per_group
                        ),
                        (1, 12)
                    );
                    assert_eq!(d.arrived_haptic.pattern_label, "1 long pulse");
                    assert!(d.arrived_haptic.sustained_pulse);
                    assert!(d.bedtime_grayscale_enabled);
                    assert!(d.sunrise_alarm_enabled);
                }
            }
        }
    }

    #[test]
    fn device_adaptation_substitutes_all_missing_interfaces_and_respects_form_factor() {
        // Non-NFC iPad tablet on passkey/NFC airlock: !nfc -> camera_optical_qr, !haptics -> visual_pulse,
        // !uwb -> bluetooth_rssi_chime, !gms -> sovereign_local_vault, Tablet -> split pane.
        let ipad = DeviceInterfaceSnapshot::ipad_non_nfc_tablet();
        let adapted_airlock = adapt_multimodal_use_case_for_device(
            MultimodalUseCaseId::SovereignPasskeyNfcAirlock,
            &ipad,
        );
        assert_eq!(
            adapted_airlock.layout_mode,
            AdaptedLayoutMode::TabletSplitPane
        );
        assert!(adapted_airlock.split_pane_enabled);
        assert!(!adapted_airlock.thumb_arc_bottom_controls);
        assert_eq!(adapted_airlock.cloud_egress_bytes, 0);
        assert!(adapted_airlock.day_style_audit.passed);
        assert!(adapted_airlock.night_style_audit.passed);

        let pairs: Vec<(&str, &str)> = adapted_airlock
            .substitutions
            .iter()
            .map(|s| {
                (
                    s.missing_interface.as_str(),
                    s.substitute_interface.as_str(),
                )
            })
            .collect();
        assert!(pairs.contains(&("nfc", "camera_optical_qr")));
        assert!(pairs.contains(&("haptics", "visual_pulse")));
        assert!(pairs.contains(&("uwb", "bluetooth_rssi_chime")));
        assert!(pairs.contains(&("gms", "sovereign_local_vault")));

        // De-Googled compact phone without barometer/uwb/gms on curb-cut companion.
        let compact = DeviceInterfaceSnapshot::degoogled_compact();
        let adapted_curb = adapt_multimodal_use_case_for_device(
            MultimodalUseCaseId::CurbCutSensoryCompanion,
            &compact,
        );
        assert_eq!(
            adapted_curb.layout_mode,
            AdaptedLayoutMode::CompactThumbArcBottomControls
        );
        assert!(adapted_curb.thumb_arc_bottom_controls);
        assert!(!adapted_curb.split_pane_enabled);
        let curb_pairs: Vec<(&str, &str)> = adapted_curb
            .substitutions
            .iter()
            .map(|s| {
                (
                    s.missing_interface.as_str(),
                    s.substitute_interface.as_str(),
                )
            })
            .collect();
        assert!(curb_pairs.contains(&("barometer", "manual_symptom_log")));
        assert!(curb_pairs.contains(&("gms", "sovereign_local_vault")));

        // String-ID lookup wrapper works cleanly.
        assert!(adapt_multimodal_use_case_by_id("live_journey_glance", &compact).is_some());
        assert!(adapt_multimodal_use_case_by_id("unknown_id", &compact).is_none());
    }

    #[test]
    fn hoober_inverted_fitts_touch_ergonomics_validator() {
        assert!(validate_touch_ergonomics(TouchTargetZone::Center, 44.0).is_ok());
        assert!(validate_touch_ergonomics(TouchTargetZone::Center, 43.9).is_err());

        assert!(validate_touch_ergonomics(TouchTargetZone::Edge, 48.0).is_ok());
        assert!(validate_touch_ergonomics(TouchTargetZone::Edge, 47.9).is_err());

        assert!(validate_touch_ergonomics(TouchTargetZone::Corner, 52.0).is_ok());
        assert!(validate_touch_ergonomics(TouchTargetZone::Corner, 51.9).is_err());

        assert!(validate_touch_ergonomics(TouchTargetZone::Center, f32::NAN).is_err());
        assert!(validate_touch_ergonomics(TouchTargetZone::Center, -10.0).is_err());
        assert!(validate_touch_ergonomics(TouchTargetZone::Corner, f32::INFINITY).is_err());
    }

    #[test]
    fn semantic_haptic_validator_rejects_misuse_and_accepts_valid_bindings() {
        // Reject Confirm/Success on generic scroll or neutral tap.
        assert!(
            validate_semantic_haptic(SemanticActionKind::GenericScroll, HapticToken::Confirm)
                .is_err()
        );
        assert!(
            validate_semantic_haptic(SemanticActionKind::GenericScroll, HapticToken::Success)
                .is_err()
        );
        assert!(
            validate_semantic_haptic(SemanticActionKind::NeutralTap, HapticToken::Confirm).is_err()
        );
        assert!(
            validate_semantic_haptic(SemanticActionKind::NeutralTap, HapticToken::Success).is_err()
        );
        // Reject swapped biometric confirm/reject tokens.
        assert!(validate_semantic_haptic(
            SemanticActionKind::BiometricReject,
            HapticToken::Confirm
        )
        .is_err());
        assert!(validate_semantic_haptic(
            SemanticActionKind::SilentProgressUpdate,
            HapticToken::Tick
        )
        .is_err());
        assert!(validate_semantic_haptic(
            SemanticActionKind::NavigationTurnLeft,
            HapticToken::DirectionalRight12Steady
        )
        .is_err());

        // Accept semantically valid bindings.
        assert!(validate_semantic_haptic(
            SemanticActionKind::GenericScroll,
            HapticToken::SubtleSelection
        )
        .is_ok());
        assert!(validate_semantic_haptic(
            SemanticActionKind::BiometricConfirm,
            HapticToken::Confirm
        )
        .is_ok());
        assert!(
            validate_semantic_haptic(SemanticActionKind::BiometricReject, HapticToken::Reject)
                .is_ok()
        );
        assert!(validate_semantic_haptic(
            SemanticActionKind::DetentScrub,
            HapticToken::DetentEnvelope
        )
        .is_ok());
    }

    #[test]
    fn notification_summary_policy_fails_closed_on_hard_locked_domains() {
        for domain in [
            "breaking_news",
            "Breaking-News",
            "banking",
            "  BANKING  ",
            "medical",
            "medical:lab_results",
            "legal",
            "legal_notice",
        ] {
            let blocked = validate_notification_summary_policy(domain, true);
            assert!(
                matches!(
                    blocked,
                    Err(MultimodalUxError::AiSummaryBlockedForDomain {
                        bbc_error_rate_pct: 19,
                        ..
                    })
                ),
                "expected fail-closed block for '{domain}', got {blocked:?}"
            );

            // Verbatim pass-through without AI summary is permitted with explicit flags.
            let passthrough = validate_notification_summary_policy(domain, false).unwrap();
            assert!(!passthrough.ai_summary_allowed);
            assert!(passthrough.verbatim_passthrough_required);
        }

        // Empty domain fails closed regardless of ai_summary_requested.
        assert!(validate_notification_summary_policy("   ", false).is_err());
        assert!(validate_notification_summary_policy("", true).is_err());

        // Non-restricted domain permits local on-device AI summary.
        let safe = validate_notification_summary_policy("shopping_delivery", true).unwrap();
        assert!(safe.ai_summary_allowed);
        assert!(!safe.verbatim_passthrough_required);
    }

    #[test]
    fn haptic_envelope_validator_enforces_spacing_and_control_point_floors() {
        let mut env = build_ambient_dimmer_waveform_envelope();
        assert!(validate_haptic_envelope(&env).is_ok());

        // Spacing < 20 ms fails closed.
        env.control_points[1].timestamp_ms = 10;
        assert!(matches!(
            validate_haptic_envelope(&env),
            Err(MultimodalUxError::HapticEnvelopeSpacingViolation { delta_ms: 10, .. })
        ));

        // Waveform envelope with < 16 control points fails closed.
        let mut short_env = build_ambient_dimmer_waveform_envelope();
        short_env.control_points.truncate(12);
        assert!(matches!(
            validate_haptic_envelope(&short_env),
            Err(MultimodalUxError::HapticEnvelopeTooFewControlPoints {
                actual_points: 12,
                required_points: 16,
                ..
            })
        ));
    }

    #[test]
    fn serde_json_roundtrip_styles_and_adapted_blueprints() {
        let ipad = DeviceInterfaceSnapshot::ipad_non_nfc_tablet();
        let adapted = adapt_multimodal_use_case_for_device(
            MultimodalUseCaseId::AmbientHomeRoutinesDock,
            &ipad,
        );
        let json = serde_json::to_string(&adapted).unwrap();
        let roundtrip: AdaptedMultimodalBlueprint = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip.blueprint, adapted.blueprint);
        assert_eq!(roundtrip.form_factor, adapted.form_factor);
        assert_eq!(roundtrip.layout_mode, adapted.layout_mode);
        assert_eq!(roundtrip.effective_interfaces, adapted.effective_interfaces);
        assert_eq!(roundtrip.substitutions, adapted.substitutions);
        assert_eq!(roundtrip.resolved_day_style, adapted.resolved_day_style);
        assert_eq!(roundtrip.resolved_night_style, adapted.resolved_night_style);
        assert_eq!(
            roundtrip.day_style_audit.passed,
            adapted.day_style_audit.passed
        );
        assert_eq!(
            roundtrip.night_style_audit.passed,
            adapted.night_style_audit.passed
        );
        assert!(
            (roundtrip
                .night_style_audit
                .worst_case_glass_text_contrast
                .unwrap()
                - adapted
                    .night_style_audit
                    .worst_case_glass_text_contrast
                    .unwrap())
            .abs()
                < 1e-12
        );
        assert_eq!(roundtrip.cloud_egress_bytes, 0);
    }
}
