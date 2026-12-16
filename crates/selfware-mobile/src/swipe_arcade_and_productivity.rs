//! Sovereign `60/120 Hz` Tactile Engine for 8 Famous Swipe-to-Avoid Arcade Micro-Games & Iconic
//! 1-Gesture Productivity Micro-Apps (`0 B` Cloud Egress).
//!
//! Provides a deterministic, air-gapped pure-Rust runtime covering four classic 1-thumb
//! swipe-to-avoid / merge tactile arcade micro-games and four iconic 1-gesture productivity
//! micro-apps, engineered under Kaleido Archival Day (`#F4EFE4`) and Nocturne Intaglio Night
//! (`#101210`) sharp-edge (`0..=2 px`) design tokens:
//!
//! ## 4 Famous Swipe-to-Avoid / Tactile Arcade Micro-Games ([`SwipeAppCategory::SwipeArcadeGame`])
//! 1. [`FamousSwipeAppId::FoxLaneDodgeRunner`] (`"fox_lane_dodge_runner"`): 3-lane swipe-to-avoid
//!    obstacle runner ([`FoxLaneDodgeEngine`]) with seeded [`SplitMix64Rng`] obstacle waves
//!    (`BarrierLow` -> Jump, `ArchHigh` -> Duck, `PillarFull` -> Left/Right lane dodge,
//!    `WaxSealToken` -> collect bonus + shield charge), near-miss combo multiplier (`1x..=8x`),
//!    `prefers-reduced-motion` discrete turn-step mode, and `>= 48 dp / 44 pt` button parity.
//! 2. [`FamousSwipeAppId::OrbitalMeteorShieldSwipe`] (`"orbital_meteor_shield_swipe"`): 6-sector
//!    horological astrolabe radial ring dodger ([`OrbitalMeteorShieldEngine`]) with CW / CCW /
//!    Phase-Flip vector deflection.
//! 3. [`FamousSwipeAppId::Vellum2048TilePress`] (`"vellum_2048_tile_press"`): `4x4` archival
//!    number-press merge puzzle ([`Vellum2048Engine`]) with exact single-merge-per-line mechanics,
//!    seeded deterministic tile spawns, 1-tap `undo()` history stack, and zero pay-to-continue
//!    dark patterns.
//! 4. [`FamousSwipeAppId::IntaglioBrickZenBreaker`] (`"intaglio_brick_zen_breaker"`): 1-thumb
//!    horizontal paddle deflector ([`IntaglioBrickZenEngine`]) capped to a calm `120 s`
//!    focus-reset micro-break so it never hijacks user attention.
//!
//! ## 4 Famous Iconic 1-Gesture Productivity Micro-Apps ([`SwipeAppCategory::SwipeProductivityApp`])
//! 5. [`FamousSwipeAppId::InboxZeroSwipeTriage`] (`"inbox_zero_swipe_triage"`): 4-way swipe triage
//!    deck ([`InboxSwipeTriageEngine`]: Right = Done, Left = Smart Snooze, Up = Local
//!    `FunctionGemma-270M-v7 -> Qwen3.5-0.8B-Q4_K_M` / `Ouro-1.4B-Q4_K_M` Draft Queue, Down =
//!    Encrypted Vault Archive) with instant 1-tap `undo_last_triage()`.
//! 6. [`FamousSwipeAppId::TimeblockRibbonSlider`] (`"timeblock_ribbon_slider"`): visual day-ribbon
//!    chronometer ([`TimeblockRibbonEngine`]) with `25 m` deep-work blocks, `<= 75 dBA` acoustic
//!    masker safety gate, guilt-free defer/split, and 1-tap `undo()`.
//! 7. [`FamousSwipeAppId::FsrsSwipeFlashcardAnvil`] (`"fsrs_swipe_flashcard_anvil"`): 1-thumb
//!    FSRS-5-inspired spaced-repetition scheduler ([`FsrsFlashcardSwipeEngine`]: Left = Again `1m`,
//!    Down = Hard `10m`, Right = Good `1..30d`, Up = Easy `4..90d`) with monotonic stability
//!    updates, local `Silero-VAD-v5 -> Whisper-Tiny-Q5_0 -> Qwen3.5-0.8B-Q4_K_M` voice card
//!    capture, and 1-tap `undo()`.
//! 8. [`FamousSwipeAppId::HabitPressStreakGrid`] (`"habit_press_streak_grid"`): wax-stamp habit
//!    contribution grid and quick swipe split-tally ([`HabitPressStreakEngine`]) with grace-day
//!    protection and zero streak-shaming penalties.
//!
//! ## Sovereign Anti-Dark-Pattern & Kaleido UI Conformance
//! [`verify_swipe_app_sovereign_compliance`] enforces `cloud_egress_bytes == 0`,
//! `ads_and_lootboxes == 0`, `corner_radius_px <= 2`, `min_button_fallback_dp >= 48`,
//! `min_button_fallback_pt >= 44`, `supports_reduced_motion == true`, mandatory 1-tap undo on
//! stateful apps, WCAG AAA contrast (`>= 7.0`), `<= 75 dBA` acoustic safety, and verified local
//! shipped model-mix identifiers.

use std::collections::VecDeque;
use std::fmt;

use serde::{Deserialize, Serialize};

// ============================================================================
// Design Tokens, Accessibility Thresholds & Shipped Local Model-Mix Constants
// ============================================================================

/// Kaleido Archival Day warm vellum background hex (`#F4EFE4`).
pub const KALEIDO_ARCHIVAL_DAY_BG_HEX: &str = "#F4EFE4";

/// Kaleido Archival Day deep carbon intaglio ink hex (`#181A18`).
pub const KALEIDO_ARCHIVAL_DAY_INK_HEX: &str = "#181A18";

/// Kaleido Archival Day vermilion wax-seal accent hex (`#9E2A2B`).
pub const KALEIDO_ARCHIVAL_DAY_ACCENT_HEX: &str = "#9E2A2B";

/// Nocturne Intaglio Night obsidian paper background hex (`#101210`).
pub const NOCTURNE_INTAGLIO_NIGHT_BG_HEX: &str = "#101210";

/// Nocturne Intaglio Night silverpoint vellum ink hex (`#EDE7DA`).
pub const NOCTURNE_INTAGLIO_NIGHT_INK_HEX: &str = "#EDE7DA";

/// Nocturne Intaglio Night horological brass accent hex (`#E09F3E`).
pub const NOCTURNE_INTAGLIO_NIGHT_ACCENT_HEX: &str = "#E09F3E";

/// Maximum permitted Kaleido sharp-edge corner radius in pixels (`2 px`; rejects rounded slop).
pub const MAX_KALEIDO_CORNER_RADIUS_PX: u8 = 2;

/// Minimum accessible button fallback touch target size in Android density-independent pixels (`48 dp`).
pub const MIN_BUTTON_FALLBACK_DP: u16 = 48;

/// Minimum accessible button fallback touch target size in iOS points (`44 pt`).
pub const MIN_BUTTON_FALLBACK_PT: u16 = 44;

/// Minimum WCAG 2.1 Level AAA contrast ratio enforced for Kaleido Day and Nocturne Night text (`7.0`).
pub const MIN_KALEIDO_WCAG_AAA_CONTRAST: f64 = 7.0;

/// Hard safety ceiling on optional focus acoustic masker loudness (`75 dBA`).
pub const MAX_SAFE_ACOUSTIC_MASKER_DBA: u8 = 75;

/// Bounded focus-reset micro-break session duration cap for [`IntaglioBrickZenEngine`] (`120 s`).
pub const MAX_ZEN_BREAKER_SESSION_SECS: u32 = 120;

/// Number of lanes in [`FoxLaneDodgeEngine`] (`3`: left `0`, center `1`, right `2`).
pub const FOX_LANE_COUNT: usize = 3;

/// Number of visible forward rows in [`FoxLaneDodgeEngine`] (`8`: row `0` is player contact row).
pub const FOX_GRID_ROWS: usize = 8;

/// Maximum near-miss / skill combo multiplier in [`FoxLaneDodgeEngine`] (`8x`).
pub const FOX_MAX_COMBO_MULTIPLIER: u8 = 8;

/// Maximum stored shield charges in [`FoxLaneDodgeEngine`] (`2`).
pub const FOX_MAX_SHIELD_CHARGES: u8 = 2;

/// Number of sectors on the [`OrbitalMeteorShieldEngine`] horological astrolabe ring (`6`).
pub const ORBITAL_RING_SECTORS: u8 = 6;

/// Maximum undo stack depth retained by [`Vellum2048Engine`] (`256` turns).
pub const MAX_VELLUM_2048_UNDO_DEPTH: usize = 256;

/// Tier-1 deterministic local intent & gesture router model identifier.
pub const MODEL_ROUTER_FUNCTION_GEMMA_270M_V7: &str = "FunctionGemma-270M-v7";

/// Tier-2 compact on-device micro-drafter & flashcard synthesizer model identifier.
pub const MODEL_DRAFTER_QWEN35_08B_Q4KM: &str = "Qwen3.5-0.8B-Q4_K_M";

/// Tier-2 multi-step local action-plan & timeblock reasoning model identifier.
pub const MODEL_BUILDER_OURO_14B_Q4KM: &str = "Ouro-1.4B-Q4_K_M";

/// Sub-millisecond local voice activity detector model identifier.
pub const MODEL_VOICE_SILERO_VAD_V5: &str = "Silero-VAD-v5";

/// Quantized local speech-to-text model identifier for voice flashcard capture.
pub const MODEL_VOICE_WHISPER_TINY_Q5_0: &str = "Whisper-Tiny-Q5_0";

/// Ultra-low-latency streaming local ASR model identifier for quick voice capture.
pub const MODEL_VOICE_MOONSHINE_TINY_INT8: &str = "Moonshine-Tiny-INT8";

/// On-device visual layout & sharp-edge hit-target verifier model identifier.
pub const MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M: &str = "Mirage-UI-51M";

/// Canonical allowlist of local shipped on-device model-mix identifiers (`0 B` cloud egress).
pub const SHIPPED_LOCAL_MODEL_MIX_IDS: [&str; 7] = [
    MODEL_ROUTER_FUNCTION_GEMMA_270M_V7,
    MODEL_DRAFTER_QWEN35_08B_Q4KM,
    MODEL_BUILDER_OURO_14B_Q4KM,
    MODEL_VOICE_SILERO_VAD_V5,
    MODEL_VOICE_WHISPER_TINY_Q5_0,
    MODEL_VOICE_MOONSHINE_TINY_INT8,
    MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M,
];

// ============================================================================
// Core Enums, Seeded SplitMix64 PRNG & Error Types
// ============================================================================

/// High-level functional family for the 8 canonical swipe micro-apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwipeAppCategory {
    /// Tactile `60/120 Hz` 1-thumb swipe-to-avoid or swipe-to-merge arcade micro-game.
    SwipeArcadeGame,
    /// Iconic 1-gesture sovereign productivity micro-app with 1-tap undo.
    SwipeProductivityApp,
}

/// Canonical identifier for the 8 famous swipe arcade micro-games and 1-gesture productivity apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FamousSwipeAppId {
    /// 3-lane 1-thumb swipe-to-avoid obstacle runner (`"fox_lane_dodge_runner"`).
    FoxLaneDodgeRunner,
    /// 6-sector horological astrolabe radial meteor shield dodger (`"orbital_meteor_shield_swipe"`).
    OrbitalMeteorShieldSwipe,
    /// `4x4` archival vellum swipe-to-merge number press (`"vellum_2048_tile_press"`).
    Vellum2048TilePress,
    /// 1-thumb horizontal paddle deflector with `120 s` calm session cap (`"intaglio_brick_zen_breaker"`).
    IntaglioBrickZenBreaker,
    /// 4-way swipe triage deck with local `Qwen3.5-0.8B` / `Ouro-1.4B` draft delegation (`"inbox_zero_swipe_triage"`).
    InboxZeroSwipeTriage,
    /// Visual vertical day-ribbon & `25 m` focus chronometer (`"timeblock_ribbon_slider"`).
    TimeblockRibbonSlider,
    /// 1-thumb FSRS spaced-repetition swipe anvil with local voice card capture (`"fsrs_swipe_flashcard_anvil"`).
    FsrsSwipeFlashcardAnvil,
    /// Wax-stamp habit streak grid & quick swipe split-tally with grace days (`"habit_press_streak_grid"`).
    HabitPressStreakGrid,
}

impl FamousSwipeAppId {
    /// Ordered array of all 8 canonical swipe apps (4 arcade micro-games + 4 productivity apps).
    pub const ALL: [Self; 8] = [
        Self::FoxLaneDodgeRunner,
        Self::OrbitalMeteorShieldSwipe,
        Self::Vellum2048TilePress,
        Self::IntaglioBrickZenBreaker,
        Self::InboxZeroSwipeTriage,
        Self::TimeblockRibbonSlider,
        Self::FsrsSwipeFlashcardAnvil,
        Self::HabitPressStreakGrid,
    ];

    /// Stable snake_case slug for routing, vault keys, and FFI serialization.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FoxLaneDodgeRunner => "fox_lane_dodge_runner",
            Self::OrbitalMeteorShieldSwipe => "orbital_meteor_shield_swipe",
            Self::Vellum2048TilePress => "vellum_2048_tile_press",
            Self::IntaglioBrickZenBreaker => "intaglio_brick_zen_breaker",
            Self::InboxZeroSwipeTriage => "inbox_zero_swipe_triage",
            Self::TimeblockRibbonSlider => "timeblock_ribbon_slider",
            Self::FsrsSwipeFlashcardAnvil => "fsrs_swipe_flashcard_anvil",
            Self::HabitPressStreakGrid => "habit_press_streak_grid",
        }
    }

    /// Resolves a snake_case slug to its [`FamousSwipeAppId`], returning `None` if unknown.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        let normalized = slug.trim();
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == normalized)
    }

    /// Functional category ([`SwipeAppCategory::SwipeArcadeGame`] vs [`SwipeAppCategory::SwipeProductivityApp`]).
    #[must_use]
    pub const fn category(self) -> SwipeAppCategory {
        match self {
            Self::FoxLaneDodgeRunner
            | Self::OrbitalMeteorShieldSwipe
            | Self::Vellum2048TilePress
            | Self::IntaglioBrickZenBreaker => SwipeAppCategory::SwipeArcadeGame,
            Self::InboxZeroSwipeTriage
            | Self::TimeblockRibbonSlider
            | Self::FsrsSwipeFlashcardAnvil
            | Self::HabitPressStreakGrid => SwipeAppCategory::SwipeProductivityApp,
        }
    }

    /// Returns `true` when sovereign anti-dark-pattern rules mandate 1-tap undo support.
    #[must_use]
    pub const fn requires_stateful_one_tap_undo(self) -> bool {
        matches!(
            self,
            Self::Vellum2048TilePress
                | Self::InboxZeroSwipeTriage
                | Self::TimeblockRibbonSlider
                | Self::FsrsSwipeFlashcardAnvil
                | Self::HabitPressStreakGrid
        )
    }
}

/// Cardinal 1-thumb swipe direction shared across all arcade and productivity engines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwipeDirection {
    /// Horizontal swipe toward the left edge.
    SwipeLeft,
    /// Horizontal swipe toward the right edge.
    SwipeRight,
    /// Vertical swipe toward the top edge.
    SwipeUp,
    /// Vertical swipe toward the bottom edge.
    SwipeDown,
}

/// Deterministic cross-platform `SplitMix64` pseudo-random generator for reproducible games.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitMix64Rng {
    /// Current 64-bit internal state word.
    state: u64,
}

impl SplitMix64Rng {
    /// Creates a deterministic `SplitMix64Rng` seeded from `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Inspects the raw 64-bit internal RNG state for snapshot persistence or undo restoration.
    #[must_use]
    pub const fn state(&self) -> u64 {
        self.state
    }

    /// Advances the generator and returns the next deterministic `u64`.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Returns a deterministic integer in `0..bound` (returns `0` if `bound <= 1`).
    pub fn next_bounded(&mut self, bound: u64) -> u64 {
        if bound <= 1 {
            return 0;
        }
        self.next_u64() % bound
    }
}

/// Typed runtime errors returned by swipe micro-app engines.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwipeEngineError {
    /// Attempted to swipe or triage an empty card deck.
    EmptyDeck,
    /// Provided coordinate or lane index fell outside the valid board bounds.
    OutOfBounds {
        /// Human-readable description of the invalid coordinate.
        detail: String,
    },
    /// Requested acoustic focus masker exceeded [`MAX_SAFE_ACOUSTIC_MASKER_DBA`] (`75 dBA`).
    UnsafeAcousticMaskerDba {
        /// Requested loudness in dBA.
        requested_dba: u8,
        /// Enforced safety maximum in dBA (`75`).
        max_safe_dba: u8,
    },
    /// Voice-to-flashcard transcript was empty after trimming whitespace.
    EmptyVoiceTranscript,
}

impl fmt::Display for SwipeEngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDeck => write!(f, "no active card remaining in swipe deck"),
            Self::OutOfBounds { detail } => write!(f, "coordinate out of bounds: {detail}"),
            Self::UnsafeAcousticMaskerDba {
                requested_dba,
                max_safe_dba,
            } => write!(
                f,
                "requested acoustic masker {requested_dba} dBA exceeds safe ceiling {max_safe_dba} dBA"
            ),
            Self::EmptyVoiceTranscript => {
                write!(f, "cannot synthesize flashcard from empty voice transcript")
            }
        }
    }
}

impl std::error::Error for SwipeEngineError {}

// ============================================================================
// Kaleido Theme Tokens, Local Model-Mix Bindings & 8-App Canonical Catalog
// ============================================================================

/// Kaleido Archival Day & Nocturne Intaglio Night theme specification (`0..=2 px` sharp edges).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KaleidoThemePalette {
    /// Warm archival day vellum background hex (`#F4EFE4`).
    pub day_bg_hex: String,
    /// Deep carbon intaglio day ink hex (`#181A18`).
    pub day_ink_hex: String,
    /// Archival day accent hex (`#9E2A2B`).
    pub day_accent_hex: String,
    /// Nocturne intaglio night background hex (`#101210`).
    pub night_bg_hex: String,
    /// Silverpoint vellum night ink hex (`#EDE7DA`).
    pub night_ink_hex: String,
    /// Horological brass night accent hex (`#E09F3E`).
    pub night_accent_hex: String,
    /// Sharp-edge corner radius in pixels (`0..=2 px`).
    pub corner_radius_px: u8,
    /// Hairline intaglio frame border width in pixels (`1 px`).
    pub border_hairline_px: u8,
}

impl Default for KaleidoThemePalette {
    fn default() -> Self {
        Self {
            day_bg_hex: KALEIDO_ARCHIVAL_DAY_BG_HEX.to_owned(),
            day_ink_hex: KALEIDO_ARCHIVAL_DAY_INK_HEX.to_owned(),
            day_accent_hex: KALEIDO_ARCHIVAL_DAY_ACCENT_HEX.to_owned(),
            night_bg_hex: NOCTURNE_INTAGLIO_NIGHT_BG_HEX.to_owned(),
            night_ink_hex: NOCTURNE_INTAGLIO_NIGHT_INK_HEX.to_owned(),
            night_accent_hex: NOCTURNE_INTAGLIO_NIGHT_ACCENT_HEX.to_owned(),
            corner_radius_px: 2,
            border_hairline_px: 1,
        }
    }
}

/// Explicit binding of an app's AI routing, drafting, voice capture, and UI verification models.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModelMixBinding {
    /// Tier-1 local intent & swipe action router (`"FunctionGemma-270M-v7"`).
    pub router_model_id: String,
    /// Optional Tier-2 local text drafter or planner (`"Qwen3.5-0.8B-Q4_K_M"` or `"Ouro-1.4B-Q4_K_M"`).
    pub builder_or_drafter_model_id: Option<String>,
    /// Optional sub-millisecond voice activity detector (`"Silero-VAD-v5"`).
    pub voice_vad_model_id: Option<String>,
    /// Optional on-device speech-to-text model (`"Whisper-Tiny-Q5_0"` or `"Moonshine-Tiny-INT8"`).
    pub voice_asr_model_id: Option<String>,
    /// Local layout & touch-target visual verifier (`"Mirage-UI-51M"`).
    pub layout_verifier_model_id: String,
    /// Human-readable deterministic local pipeline summary.
    pub pipeline_summary: String,
}

/// Complete specification for one of the 8 famous swipe arcade or productivity micro-apps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamousSwipeAppSpec {
    /// Canonical enum identifier.
    pub app_id: FamousSwipeAppId,
    /// Stable snake_case identifier slug.
    pub slug: String,
    /// Editorial display title.
    pub title: String,
    /// Arcade micro-game vs 1-gesture productivity category.
    pub category: SwipeAppCategory,
    /// Classic mechanics & UX inspiration lineage.
    pub inspiration_lineage: String,
    /// Primary 1-thumb swipe gestures supported.
    pub primary_gestures: Vec<String>,
    /// Accessible `>= 48 dp / 44 pt` 1-tap button fallbacks paired 1:1 with swipe gestures.
    pub button_fallbacks: Vec<String>,
    /// Minimum button fallback touch target size in Android `dp` (`>= 48`).
    pub min_button_fallback_dp: u16,
    /// Minimum button fallback touch target size in iOS `pt` (`>= 44`).
    pub min_button_fallback_pt: u16,
    /// Supported frame rates in Hz (`[60, 120]`).
    pub target_refresh_hz: Vec<u16>,
    /// Supports `prefers-reduced-motion` discrete turn-step / instant card-snap execution.
    pub supports_reduced_motion: bool,
    /// Exposes instant 1-tap undo for state mutations.
    pub supports_one_tap_undo: bool,
    /// Whether sovereign UX policy requires 1-tap undo on this app's stateful mutations.
    pub requires_one_tap_undo: bool,
    /// Optional calm session cap in seconds preventing compulsive endless play (`Some(120)` for Zen Breaker).
    pub bounded_session_cap_secs: Option<u32>,
    /// Optional acoustic focus masker loudness ceiling in `dBA` (`<= 75`).
    pub max_acoustic_masker_dba: Option<u8>,
    /// Cloud telemetry & remote inference egress bytes (`0`).
    pub cloud_egress_bytes: u64,
    /// Count of ads, lootboxes, or variable-ratio monetization hooks (`0`).
    pub ads_and_lootboxes: u32,
    /// Count of infinite-scroll doomscrolling feeds (`0`).
    pub infinite_scroll_feeds: u32,
    /// Count of punitive streak-shaming notifications or loss traps (`0`).
    pub streak_shaming_penalties: u32,
    /// Count of pay-to-continue timers or energy bars (`0`).
    pub pay_to_continue_prompts: u32,
    /// Kaleido Archival Day & Nocturne Intaglio Night tokens.
    pub theme: KaleidoThemePalette,
    /// Explicit local shipped model-mix routing binding.
    pub model_mix: LocalModelMixBinding,
}

/// Returns the canonical specification for a single [`FamousSwipeAppId`].
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn get_famous_swipe_app_spec(app_id: FamousSwipeAppId) -> FamousSwipeAppSpec {
    let sharp_zero_theme = KaleidoThemePalette {
        corner_radius_px: 0,
        ..KaleidoThemePalette::default()
    };
    let sharp_two_theme = KaleidoThemePalette {
        corner_radius_px: 2,
        ..KaleidoThemePalette::default()
    };

    match app_id {
        FamousSwipeAppId::FoxLaneDodgeRunner => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "Fox Lane Dodge Runner".to_owned(),
            category: SwipeAppCategory::SwipeArcadeGame,
            inspiration_lineage:
                "Subway Surfers / Crossy Road 1-thumb 3-lane swipe-to-avoid runner".to_owned(),
            primary_gestures: vec![
                "swipe_left".to_owned(),
                "swipe_right".to_owned(),
                "swipe_up_jump".to_owned(),
                "swipe_down_duck".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_left_48dp".to_owned(),
                "btn_stay_48dp".to_owned(),
                "btn_right_48dp".to_owned(),
                "btn_jump_48dp".to_owned(),
                "btn_duck_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: false,
            requires_one_tap_undo: false,
            bounded_session_cap_secs: Some(300),
            max_acoustic_masker_dba: None,
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: sharp_two_theme,
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: Some(MODEL_DRAFTER_QWEN35_08B_Q4KM.to_owned()),
                voice_vad_model_id: None,
                voice_asr_model_id: None,
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary:
                    "FunctionGemma-270M-v7 -> Qwen3.5-0.8B-Q4_K_M + Mirage-UI-51M".to_owned(),
            },
        },
        FamousSwipeAppId::OrbitalMeteorShieldSwipe => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "Orbital Meteor Shield Swipe".to_owned(),
            category: SwipeAppCategory::SwipeArcadeGame,
            inspiration_lineage:
                "Super Hexagon / Duet 6-sector horological astrolabe vector ring dodge".to_owned(),
            primary_gestures: vec![
                "swipe_right_cw".to_owned(),
                "swipe_left_ccw".to_owned(),
                "swipe_up_phase_flip".to_owned(),
                "swipe_down_phase_flip".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_rotate_ccw_48dp".to_owned(),
                "btn_rotate_cw_48dp".to_owned(),
                "btn_phase_flip_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: false,
            requires_one_tap_undo: false,
            bounded_session_cap_secs: Some(180),
            max_acoustic_masker_dba: None,
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: sharp_zero_theme,
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: None,
                voice_vad_model_id: None,
                voice_asr_model_id: None,
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary: "FunctionGemma-270M-v7 + Mirage-UI-51M".to_owned(),
            },
        },
        FamousSwipeAppId::Vellum2048TilePress => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "Vellum 2048 Tile Press".to_owned(),
            category: SwipeAppCategory::SwipeArcadeGame,
            inspiration_lineage:
                "2048 / Threes 4x4 archival letterpress swipe-to-merge puzzle with 1-tap undo"
                    .to_owned(),
            primary_gestures: vec![
                "swipe_left".to_owned(),
                "swipe_right".to_owned(),
                "swipe_up".to_owned(),
                "swipe_down".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_merge_left_48dp".to_owned(),
                "btn_merge_right_48dp".to_owned(),
                "btn_merge_up_48dp".to_owned(),
                "btn_merge_down_48dp".to_owned(),
                "btn_undo_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: true,
            requires_one_tap_undo: true,
            bounded_session_cap_secs: None,
            max_acoustic_masker_dba: None,
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: sharp_two_theme,
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: None,
                voice_vad_model_id: None,
                voice_asr_model_id: None,
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary: "FunctionGemma-270M-v7 + Mirage-UI-51M".to_owned(),
            },
        },
        FamousSwipeAppId::IntaglioBrickZenBreaker => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "Intaglio Brick Zen Breaker".to_owned(),
            category: SwipeAppCategory::SwipeArcadeGame,
            inspiration_lineage:
                "Breakout / Pong calm 2-minute focus-reset horizontal paddle deflector".to_owned(),
            primary_gestures: vec![
                "swipe_left_paddle".to_owned(),
                "swipe_right_paddle".to_owned(),
                "swipe_up_launch".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_paddle_left_48dp".to_owned(),
                "btn_paddle_right_48dp".to_owned(),
                "btn_launch_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: false,
            requires_one_tap_undo: false,
            bounded_session_cap_secs: Some(MAX_ZEN_BREAKER_SESSION_SECS),
            max_acoustic_masker_dba: None,
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: KaleidoThemePalette {
                corner_radius_px: 1,
                ..KaleidoThemePalette::default()
            },
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: None,
                voice_vad_model_id: None,
                voice_asr_model_id: None,
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary: "FunctionGemma-270M-v7 + Mirage-UI-51M".to_owned(),
            },
        },
        FamousSwipeAppId::InboxZeroSwipeTriage => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "Inbox Zero Swipe Triage".to_owned(),
            category: SwipeAppCategory::SwipeProductivityApp,
            inspiration_lineage:
                "Superhuman / Things 3 4-way swipe triage deck with local on-device AI draft queue"
                    .to_owned(),
            primary_gestures: vec![
                "swipe_right_done".to_owned(),
                "swipe_left_snooze".to_owned(),
                "swipe_up_delegate_local_ai".to_owned(),
                "swipe_down_archive_vault".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_done_48dp".to_owned(),
                "btn_snooze_48dp".to_owned(),
                "btn_ai_draft_48dp".to_owned(),
                "btn_archive_48dp".to_owned(),
                "btn_undo_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: true,
            requires_one_tap_undo: true,
            bounded_session_cap_secs: None,
            max_acoustic_masker_dba: None,
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: KaleidoThemePalette::default(),
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: Some(MODEL_DRAFTER_QWEN35_08B_Q4KM.to_owned()),
                voice_vad_model_id: Some(MODEL_VOICE_SILERO_VAD_V5.to_owned()),
                voice_asr_model_id: Some(MODEL_VOICE_MOONSHINE_TINY_INT8.to_owned()),
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary:
                    "FunctionGemma-270M-v7 -> Qwen3.5-0.8B-Q4_K_M / Ouro-1.4B-Q4_K_M + Moonshine-Tiny-INT8 + Mirage-UI-51M"
                        .to_owned(),
            },
        },
        FamousSwipeAppId::TimeblockRibbonSlider => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "Timeblock Ribbon Slider".to_owned(),
            category: SwipeAppCategory::SwipeProductivityApp,
            inspiration_lineage:
                "Structured / Tiimo vertical day-ribbon & 25m swipe focus chronometer".to_owned(),
            primary_gestures: vec![
                "swipe_right_start_focus_25m".to_owned(),
                "swipe_left_defer_or_split".to_owned(),
                "swipe_down_next_block".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_start_25m_48dp".to_owned(),
                "btn_defer_split_48dp".to_owned(),
                "btn_next_block_48dp".to_owned(),
                "btn_undo_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: true,
            requires_one_tap_undo: true,
            bounded_session_cap_secs: None,
            max_acoustic_masker_dba: Some(MAX_SAFE_ACOUSTIC_MASKER_DBA),
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: KaleidoThemePalette::default(),
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: Some(MODEL_BUILDER_OURO_14B_Q4KM.to_owned()),
                voice_vad_model_id: None,
                voice_asr_model_id: None,
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary:
                    "FunctionGemma-270M-v7 -> Ouro-1.4B-Q4_K_M + Mirage-UI-51M".to_owned(),
            },
        },
        FamousSwipeAppId::FsrsSwipeFlashcardAnvil => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "FSRS Swipe Flashcard Anvil".to_owned(),
            category: SwipeAppCategory::SwipeProductivityApp,
            inspiration_lineage:
                "Anki / FSRS-5 1-thumb 4-way spaced-repetition deck with local voice card forge"
                    .to_owned(),
            primary_gestures: vec![
                "swipe_left_again_1m".to_owned(),
                "swipe_down_hard_10m".to_owned(),
                "swipe_right_good_1_30d".to_owned(),
                "swipe_up_easy_4_90d".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_again_48dp".to_owned(),
                "btn_hard_48dp".to_owned(),
                "btn_good_48dp".to_owned(),
                "btn_easy_48dp".to_owned(),
                "btn_undo_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: true,
            requires_one_tap_undo: true,
            bounded_session_cap_secs: None,
            max_acoustic_masker_dba: None,
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: KaleidoThemePalette::default(),
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: Some(MODEL_DRAFTER_QWEN35_08B_Q4KM.to_owned()),
                voice_vad_model_id: Some(MODEL_VOICE_SILERO_VAD_V5.to_owned()),
                voice_asr_model_id: Some(MODEL_VOICE_WHISPER_TINY_Q5_0.to_owned()),
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary:
                    "Silero-VAD-v5 -> Whisper-Tiny-Q5_0 -> Qwen3.5-0.8B-Q4_K_M + FunctionGemma-270M-v7 + Mirage-UI-51M"
                        .to_owned(),
            },
        },
        FamousSwipeAppId::HabitPressStreakGrid => FamousSwipeAppSpec {
            app_id,
            slug: app_id.as_str().to_owned(),
            title: "Habit Press Streak Grid".to_owned(),
            category: SwipeAppCategory::SwipeProductivityApp,
            inspiration_lineage:
                "Streaks / GitHub contribution wax-stamp grid & quick swipe split-tally".to_owned(),
            primary_gestures: vec![
                "swipe_right_wax_stamp".to_owned(),
                "swipe_left_grace_day".to_owned(),
                "swipe_up_split_mine".to_owned(),
                "swipe_down_split_shared".to_owned(),
            ],
            button_fallbacks: vec![
                "btn_stamp_habit_48dp".to_owned(),
                "btn_grace_day_48dp".to_owned(),
                "btn_split_mine_48dp".to_owned(),
                "btn_split_shared_48dp".to_owned(),
                "btn_undo_48dp".to_owned(),
            ],
            min_button_fallback_dp: 48,
            min_button_fallback_pt: 44,
            target_refresh_hz: vec![60, 120],
            supports_reduced_motion: true,
            supports_one_tap_undo: true,
            requires_one_tap_undo: true,
            bounded_session_cap_secs: None,
            max_acoustic_masker_dba: None,
            cloud_egress_bytes: 0,
            ads_and_lootboxes: 0,
            infinite_scroll_feeds: 0,
            streak_shaming_penalties: 0,
            pay_to_continue_prompts: 0,
            theme: KaleidoThemePalette {
                corner_radius_px: 0,
                ..KaleidoThemePalette::default()
            },
            model_mix: LocalModelMixBinding {
                router_model_id: MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                builder_or_drafter_model_id: Some(MODEL_DRAFTER_QWEN35_08B_Q4KM.to_owned()),
                voice_vad_model_id: None,
                voice_asr_model_id: None,
                layout_verifier_model_id: MODEL_LAYOUT_VERIFIER_MIRAGE_UI_51M.to_owned(),
                pipeline_summary:
                    "FunctionGemma-270M-v7 -> Qwen3.5-0.8B-Q4_K_M + Mirage-UI-51M".to_owned(),
            },
        },
    }
}

/// Lists all 8 canonical swipe arcade micro-games and 1-gesture productivity app specifications.
#[must_use]
pub fn list_famous_swipe_app_specs() -> Vec<FamousSwipeAppSpec> {
    FamousSwipeAppId::ALL
        .into_iter()
        .map(get_famous_swipe_app_spec)
        .collect()
}

/// Looks up one of the 8 canonical swipe app specifications by its snake_case `slug`.
#[must_use]
pub fn get_famous_swipe_app_spec_by_slug(slug: &str) -> Option<FamousSwipeAppSpec> {
    FamousSwipeAppId::from_slug(slug).map(get_famous_swipe_app_spec)
}

// ============================================================================
// WCAG 2.1 Contrast & Sovereign Anti-Dark-Pattern / Kaleido Compliance Verifier
// ============================================================================

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim().strip_prefix('#')?;
    if trimmed.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
    let g = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
    let b = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
    Some((r, g, b))
}

fn srgb_channel_to_linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Computes the WCAG 2.1 contrast ratio (`1.0..=21.0`) between two `#RRGGBB` hex colors.
#[must_use]
pub fn compute_wcag_contrast_ratio_hex(fg_hex: &str, bg_hex: &str) -> Option<f64> {
    let (fr, fg, fb) = parse_hex_rgb(fg_hex)?;
    let (br, bg, bb) = parse_hex_rgb(bg_hex)?;
    let l_fg = 0.2126 * srgb_channel_to_linear(fr)
        + 0.7152 * srgb_channel_to_linear(fg)
        + 0.0722 * srgb_channel_to_linear(fb);
    let l_bg = 0.2126 * srgb_channel_to_linear(br)
        + 0.7152 * srgb_channel_to_linear(bg)
        + 0.0722 * srgb_channel_to_linear(bb);
    let (lighter, darker) = if l_fg >= l_bg {
        (l_fg, l_bg)
    } else {
        (l_bg, l_fg)
    };
    Some((lighter + 0.05) / (darker + 0.05))
}

/// Specific sovereign anti-dark-pattern, accessibility, or Kaleido design-system violation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwipeComplianceViolation {
    /// App specification attempted non-zero cloud egress (`cloud_egress_bytes > 0`).
    NonZeroCloudEgress {
        /// Observed cloud egress bytes.
        bytes: u64,
    },
    /// App included ads or lootbox monetization hooks.
    LootboxOrAdDarkPattern {
        /// Count of ad/lootbox hooks detected.
        count: u32,
    },
    /// App included infinite-scroll doomscrolling feeds.
    InfiniteScrollDarkPattern {
        /// Count of infinite-scroll feeds detected.
        count: u32,
    },
    /// App included punitive streak-shaming notifications or loss traps.
    StreakShamingDarkPattern {
        /// Count of streak-shaming hooks detected.
        count: u32,
    },
    /// App included pay-to-continue prompts or artificial wait timers.
    PayToContinueDarkPattern {
        /// Count of pay-to-continue hooks detected.
        count: u32,
    },
    /// Corner radius exceeded Kaleido `0..=2 px` sharp-edge ceiling (rounded UI slop).
    RoundedSlopCornerRadius {
        /// Observed corner radius in pixels.
        corner_radius_px: u8,
    },
    /// Accessible button fallback targets were missing or smaller than `48 dp / 44 pt`.
    InsufficientButtonFallbackTarget {
        /// Observed minimum `dp`.
        min_dp: u16,
        /// Observed minimum `pt`.
        min_pt: u16,
        /// Count of fallback buttons declared.
        fallback_count: usize,
    },
    /// `prefers-reduced-motion` turn-step / instant-snap mode was not supported.
    MissingReducedMotionSupport,
    /// Stateful productivity or merge-puzzle app omitted mandatory 1-tap undo.
    MissingRequiredOneTapUndo,
    /// Kaleido Day or Nocturne Night ink/background pair fell below WCAG AAA (`7.0`) or invalid hex.
    InsufficientThemeContrast {
        /// Computed Day contrast ratio (`0.0` if invalid hex).
        day_ratio: f64,
        /// Computed Night contrast ratio (`0.0` if invalid hex).
        night_ratio: f64,
    },
    /// Optional acoustic focus masker exceeded safe `75 dBA` ceiling.
    UnsafeAcousticMaskerLevel {
        /// Configured ceiling in dBA.
        configured_dba: u8,
    },
    /// Model-mix referenced an unverified or cloud-hosted model ID outside [`SHIPPED_LOCAL_MODEL_MIX_IDS`].
    UnverifiedModelMixId {
        /// Offending model identifier string.
        model_id: String,
    },
}

/// Verified sovereign compliance certificate emitted by [`verify_swipe_app_sovereign_compliance`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SovereignSwipeComplianceReport {
    /// Verified app identifier.
    pub app_id: FamousSwipeAppId,
    /// Verified app slug.
    pub slug: String,
    /// Computed WCAG 2.1 contrast ratio for Kaleido Archival Day (`#F4EFE4` surface).
    pub day_contrast_ratio: f64,
    /// Computed WCAG 2.1 contrast ratio for Nocturne Intaglio Night (`#101210` surface).
    pub night_contrast_ratio: f64,
    /// Confirmed `0 B` cloud egress.
    pub zero_cloud_egress_verified: bool,
    /// Confirmed all referenced model IDs belong to [`SHIPPED_LOCAL_MODEL_MIX_IDS`].
    pub local_model_mix_verified: bool,
}

/// Structured compliance rejection listing every failed invariant on a [`FamousSwipeAppSpec`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwipeComplianceError {
    /// App identifier that failed verification.
    pub app_id: FamousSwipeAppId,
    /// Non-empty list of all detected violations.
    pub violations: Vec<SwipeComplianceViolation>,
}

impl fmt::Display for SwipeComplianceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "swipe app '{}' failed sovereign compliance with {} violation(s): {:?}",
            self.app_id.as_str(),
            self.violations.len(),
            self.violations
        )
    }
}

impl std::error::Error for SwipeComplianceError {}

fn is_shipped_local_model_id(model_id: &str) -> bool {
    SHIPPED_LOCAL_MODEL_MIX_IDS.contains(&model_id)
}

/// Verifies a [`FamousSwipeAppSpec`] against all Sovereign Privacy, Anti-Dark-Pattern,
/// Accessibility (`>= 48 dp / 44 pt`, reduced motion, 1-tap undo), Kaleido `0..=2 px` sharp-edge,
/// WCAG AAA contrast, and local shipped model-mix invariants.
///
/// # Errors
/// Returns [`SwipeComplianceError`] containing all detected [`SwipeComplianceViolation`] entries
/// if any invariant fails.
pub fn verify_swipe_app_sovereign_compliance(
    spec: &FamousSwipeAppSpec,
) -> Result<SovereignSwipeComplianceReport, SwipeComplianceError> {
    let mut violations = Vec::new();

    if spec.cloud_egress_bytes != 0 {
        violations.push(SwipeComplianceViolation::NonZeroCloudEgress {
            bytes: spec.cloud_egress_bytes,
        });
    }
    if spec.ads_and_lootboxes != 0 {
        violations.push(SwipeComplianceViolation::LootboxOrAdDarkPattern {
            count: spec.ads_and_lootboxes,
        });
    }
    if spec.infinite_scroll_feeds != 0 {
        violations.push(SwipeComplianceViolation::InfiniteScrollDarkPattern {
            count: spec.infinite_scroll_feeds,
        });
    }
    if spec.streak_shaming_penalties != 0 {
        violations.push(SwipeComplianceViolation::StreakShamingDarkPattern {
            count: spec.streak_shaming_penalties,
        });
    }
    if spec.pay_to_continue_prompts != 0 {
        violations.push(SwipeComplianceViolation::PayToContinueDarkPattern {
            count: spec.pay_to_continue_prompts,
        });
    }
    if spec.theme.corner_radius_px > MAX_KALEIDO_CORNER_RADIUS_PX {
        violations.push(SwipeComplianceViolation::RoundedSlopCornerRadius {
            corner_radius_px: spec.theme.corner_radius_px,
        });
    }
    if spec.min_button_fallback_dp < MIN_BUTTON_FALLBACK_DP
        || spec.min_button_fallback_pt < MIN_BUTTON_FALLBACK_PT
        || spec.button_fallbacks.is_empty()
    {
        violations.push(SwipeComplianceViolation::InsufficientButtonFallbackTarget {
            min_dp: spec.min_button_fallback_dp,
            min_pt: spec.min_button_fallback_pt,
            fallback_count: spec.button_fallbacks.len(),
        });
    }
    if !spec.supports_reduced_motion {
        violations.push(SwipeComplianceViolation::MissingReducedMotionSupport);
    }
    if (spec.requires_one_tap_undo || spec.app_id.requires_stateful_one_tap_undo())
        && !spec.supports_one_tap_undo
    {
        violations.push(SwipeComplianceViolation::MissingRequiredOneTapUndo);
    }

    let day_ratio =
        compute_wcag_contrast_ratio_hex(&spec.theme.day_ink_hex, &spec.theme.day_bg_hex)
            .unwrap_or(0.0);
    let night_ratio =
        compute_wcag_contrast_ratio_hex(&spec.theme.night_ink_hex, &spec.theme.night_bg_hex)
            .unwrap_or(0.0);
    if day_ratio < MIN_KALEIDO_WCAG_AAA_CONTRAST || night_ratio < MIN_KALEIDO_WCAG_AAA_CONTRAST {
        violations.push(SwipeComplianceViolation::InsufficientThemeContrast {
            day_ratio,
            night_ratio,
        });
    }

    if let Some(dba) = spec.max_acoustic_masker_dba {
        if dba > MAX_SAFE_ACOUSTIC_MASKER_DBA {
            violations.push(SwipeComplianceViolation::UnsafeAcousticMaskerLevel {
                configured_dba: dba,
            });
        }
    }

    let mut candidate_models: Vec<&str> = vec![
        spec.model_mix.router_model_id.as_str(),
        spec.model_mix.layout_verifier_model_id.as_str(),
    ];
    if let Some(ref m) = spec.model_mix.builder_or_drafter_model_id {
        candidate_models.push(m.as_str());
    }
    if let Some(ref m) = spec.model_mix.voice_vad_model_id {
        candidate_models.push(m.as_str());
    }
    if let Some(ref m) = spec.model_mix.voice_asr_model_id {
        candidate_models.push(m.as_str());
    }

    for model_id in candidate_models {
        if !is_shipped_local_model_id(model_id) {
            violations.push(SwipeComplianceViolation::UnverifiedModelMixId {
                model_id: model_id.to_owned(),
            });
        }
    }

    if !violations.is_empty() {
        return Err(SwipeComplianceError {
            app_id: spec.app_id,
            violations,
        });
    }

    Ok(SovereignSwipeComplianceReport {
        app_id: spec.app_id,
        slug: spec.slug.clone(),
        day_contrast_ratio: day_ratio,
        night_contrast_ratio: night_ratio,
        zero_cloud_egress_verified: true,
        local_model_mix_verified: true,
    })
}

// ============================================================================
// Engine 1: FoxLaneDodgeEngine (3-Lane Swipe-to-Avoid Obstacle Runner)
// ============================================================================

/// Cell occupant on the `8 x 3` [`FoxLaneDodgeEngine`] track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoxTrackCell {
    /// Open archival track cell.
    #[default]
    Empty,
    /// Low hurdle barrier: cleared by [`FoxRunnerGesture::SwipeUp`] (Jump); collides otherwise.
    BarrierLow,
    /// High stone arch: cleared by [`FoxRunnerGesture::SwipeDown`] (Duck); collides otherwise.
    ArchHigh,
    /// Full-height intaglio pillar: must be dodged laterally via Left/Right lane shift.
    PillarFull,
    /// Collectible vermilion wax-seal token: awards bonus points and charges shield.
    WaxSealToken,
}

/// Active vertical clearance posture of the runner during the current tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoxPosture {
    /// Standard upright stride (collides with `BarrierLow`, `ArchHigh`, and `PillarFull`).
    #[default]
    Running,
    /// Airborne leap (clears `BarrierLow`; collides with `ArchHigh` and `PillarFull`).
    Jumping,
    /// Low tuck slide (clears `ArchHigh`; collides with `BarrierLow` and `PillarFull`).
    Ducking,
}

/// Unified 1-thumb swipe or `>= 48 dp / 44 pt` accessible button action for [`FoxLaneDodgeEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoxRunnerGesture {
    /// Swipe left (or `>= 48 dp / 44 pt` Left button): shift one lane left (`lane - 1`).
    SwipeLeft,
    /// Swipe right (or `>= 48 dp / 44 pt` Right button): shift one lane right (`lane + 1`).
    SwipeRight,
    /// Swipe up (or `>= 48 dp / 44 pt` Jump button): jump over [`FoxTrackCell::BarrierLow`].
    SwipeUp,
    /// Swipe down (or `>= 48 dp / 44 pt` Duck button): duck under [`FoxTrackCell::ArchHigh`].
    SwipeDown,
    /// Accessible `>= 48 dp / 44 pt` Stay button: hold current lane and advance turn step.
    StepStay,
}

impl From<SwipeDirection> for FoxRunnerGesture {
    fn from(direction: SwipeDirection) -> Self {
        match direction {
            SwipeDirection::SwipeLeft => Self::SwipeLeft,
            SwipeDirection::SwipeRight => Self::SwipeRight,
            SwipeDirection::SwipeUp => Self::SwipeUp,
            SwipeDirection::SwipeDown => Self::SwipeDown,
        }
    }
}

/// Accessible `>= 48 dp / 44 pt` button fallback controls for [`FoxLaneDodgeEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoxButtonFallback {
    /// Shift left one lane (`48 dp` Left button).
    Left,
    /// Hold current lane (`48 dp` Stay button).
    Stay,
    /// Shift right one lane (`48 dp` Right button).
    Right,
    /// Leap over low barrier (`48 dp` Jump button).
    Jump,
    /// Duck under high arch (`48 dp` Duck button).
    Duck,
}

impl From<FoxButtonFallback> for FoxRunnerGesture {
    fn from(button: FoxButtonFallback) -> Self {
        match button {
            FoxButtonFallback::Left => Self::SwipeLeft,
            FoxButtonFallback::Stay => Self::StepStay,
            FoxButtonFallback::Right => Self::SwipeRight,
            FoxButtonFallback::Jump => Self::SwipeUp,
            FoxButtonFallback::Duck => Self::SwipeDown,
        }
    }
}

/// Physics outcome emitted when [`FoxLaneDodgeEngine`] resolves a tick at contact row `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoxTickOutcome {
    /// Open lane traversal without adjacent hazard.
    ClearRun,
    /// Dodged a lane adjacent to an active obstacle at row `0`, boosting combo multiplier.
    NearMissCombo,
    /// Jumped cleanly over [`FoxTrackCell::BarrierLow`], boosting combo multiplier.
    JumpedBarrierLow,
    /// Ducked cleanly under [`FoxTrackCell::ArchHigh`], boosting combo multiplier.
    DuckedArchHigh,
    /// Collected [`FoxTrackCell::WaxSealToken`], awarding bonus score and shield progress.
    CollectedWaxSeal,
    /// Impacted an obstacle while carrying a shield charge; shield absorbed the hit.
    ShieldAbsorbedHit,
    /// Unshielded obstacle collision: combo multiplier resets to `1x` and streak resets to `0`.
    CollisionReset,
}

/// Result of a single [`FoxLaneDodgeEngine::advance_tick`] or reduced-motion turn step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoxTickReport {
    /// Monotonic tick counter after resolving this step.
    pub tick: u64,
    /// Player lane (`0..=2`) during contact resolution.
    pub lane: usize,
    /// Player posture during contact resolution.
    pub resolved_posture: FoxPosture,
    /// Contact cell encountered at `(row = 0, lane)`.
    pub encountered_cell: FoxTrackCell,
    /// Physics outcome for this tick.
    pub outcome: FoxTickOutcome,
    /// Updated cumulative score.
    pub score: u64,
    /// Updated combo multiplier (`1..=8`).
    pub combo_multiplier: u8,
    /// Current unbroken safe-tick streak.
    pub current_streak: u32,
    /// All-time best safe-tick streak in this session.
    pub best_streak: u32,
    /// Remaining shield charges (`0..=2`).
    pub shield_charges: u8,
}

/// Serializable state snapshot exported by [`FoxLaneDodgeEngine::export_snapshot`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoxLaneSnapshot {
    /// Current tick counter.
    pub tick: u64,
    /// Active runner lane (`0..=2`).
    pub lane: usize,
    /// Active runner posture before the next tick resolves.
    pub posture: FoxPosture,
    /// Full `8 x 3` track grid (`row 0` = contact row, `row 7` = far horizon).
    pub grid: [[FoxTrackCell; FOX_LANE_COUNT]; FOX_GRID_ROWS],
    /// Cumulative score.
    pub score: u64,
    /// Active near-miss / skill combo multiplier (`1..=8`).
    pub combo_multiplier: u8,
    /// Current unbroken safe-tick streak.
    pub current_streak: u32,
    /// Best safe-tick streak achieved.
    pub best_streak: u32,
    /// Total near-miss + jump/duck clearances recorded.
    pub near_misses: u32,
    /// Total wax-seal tokens collected.
    pub tokens_collected: u32,
    /// Active shield charges (`0..=2`).
    pub shield_charges: u8,
    /// Total unshielded collisions experienced.
    pub collisions: u32,
    /// Whether `prefers-reduced-motion` discrete turn-step mode is active.
    pub reduced_motion_step_mode: bool,
}

/// Deterministic 3-lane, 8-row swipe-to-avoid obstacle runner engine (`"fox_lane_dodge_runner"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoxLaneDodgeEngine {
    rng: SplitMix64Rng,
    tick: u64,
    lane: usize,
    posture: FoxPosture,
    grid: [[FoxTrackCell; FOX_LANE_COUNT]; FOX_GRID_ROWS],
    score: u64,
    combo_multiplier: u8,
    current_streak: u32,
    best_streak: u32,
    near_misses: u32,
    tokens_collected: u32,
    shield_charges: u8,
    collisions: u32,
    reduced_motion_step_mode: bool,
}

impl FoxLaneDodgeEngine {
    /// Creates a new seeded 3-lane runner starting in center lane `1` with rows `0..=2` clear
    /// and deterministic obstacle waves pre-populated in rows `3..=7`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut engine = Self {
            rng: SplitMix64Rng::new(seed),
            tick: 0,
            lane: 1,
            posture: FoxPosture::Running,
            grid: [[FoxTrackCell::Empty; FOX_LANE_COUNT]; FOX_GRID_ROWS],
            score: 0,
            combo_multiplier: 1,
            current_streak: 0,
            best_streak: 0,
            near_misses: 0,
            tokens_collected: 0,
            shield_charges: 0,
            collisions: 0,
            reduced_motion_step_mode: false,
        };
        for row in 3..FOX_GRID_ROWS {
            engine.grid[row] = engine.generate_solvable_wave_row();
        }
        engine
    }

    /// Creates a new seeded runner with an empty initial grid (waves still spawn at horizon row `7`
    /// as ticks advance), convenient for deterministic obstacle choreography and unit tests.
    #[must_use]
    pub const fn new_clear_track(seed: u64) -> Self {
        Self {
            rng: SplitMix64Rng::new(seed),
            tick: 0,
            lane: 1,
            posture: FoxPosture::Running,
            grid: [[FoxTrackCell::Empty; FOX_LANE_COUNT]; FOX_GRID_ROWS],
            score: 0,
            combo_multiplier: 1,
            current_streak: 0,
            best_streak: 0,
            near_misses: 0,
            tokens_collected: 0,
            shield_charges: 0,
            collisions: 0,
            reduced_motion_step_mode: false,
        }
    }

    /// Toggles `prefers-reduced-motion` discrete turn-step mode.
    ///
    /// When enabled, [`Self::apply_gesture`] immediately resolves one discrete world tick so the
    /// player plays turn-by-turn without continuous `60/120 Hz` scrolling motion.
    pub fn set_reduced_motion(&mut self, enabled: bool) {
        self.reduced_motion_step_mode = enabled;
    }

    /// Returns `true` when `prefers-reduced-motion` discrete turn-step mode is active.
    #[must_use]
    pub const fn reduced_motion(&self) -> bool {
        self.reduced_motion_step_mode
    }

    /// Grants up to [`FOX_MAX_SHIELD_CHARGES`] protective wax-seal shield charges.
    pub fn grant_shield_charges(&mut self, charges: u8) {
        self.shield_charges = self
            .shield_charges
            .saturating_add(charges)
            .min(FOX_MAX_SHIELD_CHARGES);
    }

    /// Places a specific [`FoxTrackCell`] at `(row, lane)` for deterministic level authoring.
    ///
    /// # Errors
    /// Returns [`SwipeEngineError::OutOfBounds`] if `row >= 8` or `lane >= 3`.
    pub fn set_grid_cell(
        &mut self,
        row: usize,
        lane: usize,
        cell: FoxTrackCell,
    ) -> Result<(), SwipeEngineError> {
        if row >= FOX_GRID_ROWS || lane >= FOX_LANE_COUNT {
            return Err(SwipeEngineError::OutOfBounds {
                detail: format!("row={row} (max 7), lane={lane} (max 2)"),
            });
        }
        self.grid[row][lane] = cell;
        Ok(())
    }

    /// Applies a 1-thumb swipe or `>= 48 dp / 44 pt` button gesture.
    ///
    /// - In continuous `60/120 Hz` arcade mode (`reduced_motion == false`), updates `lane` /
    ///   `posture` immediately and returns `None` until the frame clock calls [`Self::advance_tick`].
    /// - In `prefers-reduced-motion` turn-step mode (`reduced_motion == true`), atomically updates
    ///   `lane` / `posture` AND resolves one discrete turn tick, returning `Some(FoxTickReport)`.
    pub fn apply_gesture(&mut self, gesture: FoxRunnerGesture) -> Option<FoxTickReport> {
        match gesture {
            FoxRunnerGesture::SwipeLeft => {
                self.lane = self.lane.saturating_sub(1);
            }
            FoxRunnerGesture::SwipeRight => {
                if self.lane + 1 < FOX_LANE_COUNT {
                    self.lane += 1;
                }
            }
            FoxRunnerGesture::SwipeUp => {
                self.posture = FoxPosture::Jumping;
            }
            FoxRunnerGesture::SwipeDown => {
                self.posture = FoxPosture::Ducking;
            }
            FoxRunnerGesture::StepStay => {}
        }

        if self.reduced_motion_step_mode {
            Some(self.advance_tick())
        } else {
            None
        }
    }

    /// Applies an accessible `>= 48 dp / 44 pt` button fallback control.
    pub fn apply_button_fallback(&mut self, button: FoxButtonFallback) -> Option<FoxTickReport> {
        self.apply_gesture(FoxRunnerGesture::from(button))
    }

    /// Advances the world by one deterministic tick: resolves contact at `row 0`, updates score,
    /// combo multiplier, shield & streak, shifts rows `1..=7` down, spawns a solvable horizon wave
    /// at `row 7`, and resets transient jump/duck posture back to [`FoxPosture::Running`].
    pub fn advance_tick(&mut self) -> FoxTickReport {
        self.tick += 1;
        let resolved_posture = self.posture;
        let contact_row = self.grid[0];
        let encountered_cell = contact_row[self.lane];

        let adjacent_hazard = (self.lane > 0 && is_hazard_cell(contact_row[self.lane - 1]))
            || (self.lane + 1 < FOX_LANE_COUNT && is_hazard_cell(contact_row[self.lane + 1]));

        let outcome = match encountered_cell {
            FoxTrackCell::Empty => {
                if adjacent_hazard {
                    self.near_misses += 1;
                    self.bump_combo();
                    self.record_safe_tick(15);
                    FoxTickOutcome::NearMissCombo
                } else {
                    self.record_safe_tick(10);
                    FoxTickOutcome::ClearRun
                }
            }
            FoxTrackCell::WaxSealToken => {
                self.tokens_collected += 1;
                if self.tokens_collected.is_multiple_of(3) {
                    self.grant_shield_charges(1);
                }
                self.bump_combo();
                self.record_safe_tick(50);
                FoxTickOutcome::CollectedWaxSeal
            }
            FoxTrackCell::BarrierLow => {
                if resolved_posture == FoxPosture::Jumping {
                    self.near_misses += 1;
                    self.bump_combo();
                    self.record_safe_tick(25);
                    FoxTickOutcome::JumpedBarrierLow
                } else {
                    self.resolve_impact()
                }
            }
            FoxTrackCell::ArchHigh => {
                if resolved_posture == FoxPosture::Ducking {
                    self.near_misses += 1;
                    self.bump_combo();
                    self.record_safe_tick(25);
                    FoxTickOutcome::DuckedArchHigh
                } else {
                    self.resolve_impact()
                }
            }
            FoxTrackCell::PillarFull => self.resolve_impact(),
        };

        // Scroll track forward by 1 row and spawn a fresh solvable wave at horizon row 7.
        for r in 0..(FOX_GRID_ROWS - 1) {
            self.grid[r] = self.grid[r + 1];
        }
        self.grid[FOX_GRID_ROWS - 1] = self.generate_solvable_wave_row();
        self.posture = FoxPosture::Running;

        FoxTickReport {
            tick: self.tick,
            lane: self.lane,
            resolved_posture,
            encountered_cell,
            outcome,
            score: self.score,
            combo_multiplier: self.combo_multiplier,
            current_streak: self.current_streak,
            best_streak: self.best_streak,
            shield_charges: self.shield_charges,
        }
    }

    /// Exports an immutable serializable snapshot of the runner state.
    #[must_use]
    pub const fn export_snapshot(&self) -> FoxLaneSnapshot {
        FoxLaneSnapshot {
            tick: self.tick,
            lane: self.lane,
            posture: self.posture,
            grid: self.grid,
            score: self.score,
            combo_multiplier: self.combo_multiplier,
            current_streak: self.current_streak,
            best_streak: self.best_streak,
            near_misses: self.near_misses,
            tokens_collected: self.tokens_collected,
            shield_charges: self.shield_charges,
            collisions: self.collisions,
            reduced_motion_step_mode: self.reduced_motion_step_mode,
        }
    }

    fn bump_combo(&mut self) {
        self.combo_multiplier = (self.combo_multiplier + 1).min(FOX_MAX_COMBO_MULTIPLIER);
    }

    fn record_safe_tick(&mut self, base_points: u64) {
        self.current_streak += 1;
        if self.current_streak > self.best_streak {
            self.best_streak = self.current_streak;
        }
        self.score += base_points * u64::from(self.combo_multiplier);
    }

    fn resolve_impact(&mut self) -> FoxTickOutcome {
        if self.shield_charges > 0 {
            self.shield_charges -= 1;
            self.record_safe_tick(5);
            FoxTickOutcome::ShieldAbsorbedHit
        } else {
            self.collisions += 1;
            self.combo_multiplier = 1;
            self.current_streak = 0;
            FoxTickOutcome::CollisionReset
        }
    }

    fn generate_solvable_wave_row(&mut self) -> [FoxTrackCell; FOX_LANE_COUNT] {
        // Guarantee at least one guaranteed-open or jump/duck-clearable safe lane so waves are never impossible.
        let safe_lane = usize::try_from(self.rng.next_bounded(FOX_LANE_COUNT as u64)).unwrap_or(1);
        let mut row = [FoxTrackCell::Empty; FOX_LANE_COUNT];
        for (lane_idx, slot) in row.iter_mut().enumerate() {
            if lane_idx == safe_lane {
                if self.rng.next_bounded(5) == 0 {
                    *slot = FoxTrackCell::WaxSealToken;
                }
                continue;
            }
            *slot = match self.rng.next_bounded(7) {
                0..=2 => FoxTrackCell::Empty,
                3 => FoxTrackCell::BarrierLow,
                4 => FoxTrackCell::ArchHigh,
                5 => FoxTrackCell::PillarFull,
                _ => FoxTrackCell::WaxSealToken,
            };
        }
        row
    }
}

const fn is_hazard_cell(cell: FoxTrackCell) -> bool {
    matches!(
        cell,
        FoxTrackCell::BarrierLow | FoxTrackCell::ArchHigh | FoxTrackCell::PillarFull
    )
}

// ============================================================================
// Engine 2: OrbitalMeteorShieldEngine (6-Sector Astrolabe Ring Dodge)
// ============================================================================

/// Orbital shield phase polarity for [`OrbitalMeteorShieldEngine`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbitalRingPhase {
    /// Outer brass astrolabe track.
    #[default]
    OuterArc,
    /// Inner silverpoint astrolabe track.
    InnerArc,
}

impl OrbitalRingPhase {
    /// Toggles between [`Self::OuterArc`] and [`Self::InnerArc`].
    #[must_use]
    pub const fn flipped(self) -> Self {
        match self {
            Self::OuterArc => Self::InnerArc,
            Self::InnerArc => Self::OuterArc,
        }
    }
}

/// Deterministic 6-sector radial swipe-to-avoid / deflect engine (`"orbital_meteor_shield_swipe"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrbitalMeteorShieldEngine {
    rng: SplitMix64Rng,
    /// Current shield sector (`0..6`).
    pub shield_sector: u8,
    /// Active orbital ring polarity.
    pub phase: OrbitalRingPhase,
    /// Next incoming meteor sector (`0..6`).
    pub incoming_meteor_sector: u8,
    /// Incoming meteor ring polarity.
    pub incoming_meteor_phase: OrbitalRingPhase,
    /// Cumulative deflected score.
    pub score: u64,
    /// Consecutive clean deflections / dodges.
    pub streak: u32,
    /// Total meteor impacts suffered.
    pub hits_taken: u32,
}

impl OrbitalMeteorShieldEngine {
    /// Creates a new 6-sector horological astrolabe shield game seeded from `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut rng = SplitMix64Rng::new(seed);
        let incoming_meteor_sector =
            u8::try_from(rng.next_bounded(u64::from(ORBITAL_RING_SECTORS))).unwrap_or(0);
        let incoming_meteor_phase = if rng.next_bounded(2) == 0 {
            OrbitalRingPhase::OuterArc
        } else {
            OrbitalRingPhase::InnerArc
        };
        Self {
            rng,
            shield_sector: 0,
            phase: OrbitalRingPhase::OuterArc,
            incoming_meteor_sector,
            incoming_meteor_phase,
            score: 0,
            streak: 0,
            hits_taken: 0,
        }
    }

    /// Applies a 1-thumb swipe (`SwipeRight` = CW, `SwipeLeft` = CCW, `SwipeUp`/`SwipeDown` = Phase-Flip).
    pub fn apply_swipe(&mut self, dir: SwipeDirection) {
        match dir {
            SwipeDirection::SwipeRight => {
                self.shield_sector = (self.shield_sector + 1) % ORBITAL_RING_SECTORS;
            }
            SwipeDirection::SwipeLeft => {
                self.shield_sector =
                    (self.shield_sector + ORBITAL_RING_SECTORS - 1) % ORBITAL_RING_SECTORS;
            }
            SwipeDirection::SwipeUp | SwipeDirection::SwipeDown => {
                self.phase = self.phase.flipped();
            }
        }
    }

    /// Resolves the incoming meteor wave: aligned shield sector + matching phase deflects for `+30`;
    /// different phase evades cleanly for `+15`; same phase without shield alignment records a hit.
    pub fn resolve_wave(&mut self) -> bool {
        let clean = if self.phase != self.incoming_meteor_phase {
            self.streak += 1;
            self.score += 15;
            true
        } else if self.shield_sector == self.incoming_meteor_sector {
            self.streak += 1;
            self.score += 30;
            true
        } else {
            self.hits_taken += 1;
            self.streak = 0;
            false
        };

        self.incoming_meteor_sector =
            u8::try_from(self.rng.next_bounded(u64::from(ORBITAL_RING_SECTORS))).unwrap_or(0);
        self.incoming_meteor_phase = if self.rng.next_bounded(2) == 0 {
            OrbitalRingPhase::OuterArc
        } else {
            OrbitalRingPhase::InnerArc
        };
        clean
    }
}

// ============================================================================
// Engine 3: Vellum2048Engine (4x4 Swipe-to-Merge Archival Number Press)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Vellum2048UndoFrame {
    board: [[u32; 4]; 4],
    score: u64,
    move_count: u32,
    rng_state: u64,
}

/// Outcome report returned by [`Vellum2048Engine::swipe`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vellum2048SwipeReport {
    /// Whether at least one tile slid or merged (`false` means no-op swipe and zero tile spawn).
    pub moved: bool,
    /// Points earned strictly during this swipe from merged pairs.
    pub score_delta: u64,
    /// Updated cumulative score.
    pub total_score: u64,
    /// Highest tile currently pressed on the `4x4` board.
    pub max_tile: u32,
    /// Coordinates `(row, col)` and value of the newly spawned tile (`None` on no-op swipe).
    pub spawned_tile: Option<(usize, usize, u32)>,
    /// Whether at least one legal move remains after this swipe.
    pub has_valid_moves: bool,
}

/// Deterministic `4x4` swipe-to-merge archival number press (`"vellum_2048_tile_press"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vellum2048Engine {
    board: [[u32; 4]; 4],
    score: u64,
    move_count: u32,
    rng: SplitMix64Rng,
    undo_stack: VecDeque<Vellum2048UndoFrame>,
}

impl Vellum2048Engine {
    /// Creates a new `4x4` board seeded with `seed` and two deterministic opening tiles.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut engine = Self {
            board: [[0; 4]; 4],
            score: 0,
            move_count: 0,
            rng: SplitMix64Rng::new(seed),
            undo_stack: VecDeque::new(),
        };
        let _ = engine.spawn_random_tile();
        let _ = engine.spawn_random_tile();
        engine
    }

    /// Creates an engine from an explicit `4x4` board state, `score`, and `seed` (ideal for saved
    /// vault hydration and exact merge verification).
    #[must_use]
    pub fn from_board(board: [[u32; 4]; 4], score: u64, seed: u64) -> Self {
        Self {
            board,
            score,
            move_count: 0,
            rng: SplitMix64Rng::new(seed),
            undo_stack: VecDeque::new(),
        }
    }

    /// Inspects the current `4x4` tile matrix.
    #[must_use]
    pub const fn board(&self) -> &[[u32; 4]; 4] {
        &self.board
    }

    /// Current cumulative merge score.
    #[must_use]
    pub const fn score(&self) -> u64 {
        self.score
    }

    /// Number of state-changing swipes executed (decremented on [`Self::undo`]).
    #[must_use]
    pub const fn move_count(&self) -> u32 {
        self.move_count
    }

    /// Number of stored 1-tap undo snapshots currently available.
    #[must_use]
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// Highest tile value currently present on the `4x4` grid.
    #[must_use]
    pub fn max_tile(&self) -> u32 {
        self.board
            .iter()
            .flat_map(|row| row.iter().copied())
            .max()
            .unwrap_or(0)
    }

    /// Returns `true` if any empty (`0`) cell exists or any orthogonal neighbor pair matches.
    #[must_use]
    pub fn has_valid_moves(&self) -> bool {
        for r in 0..4 {
            for c in 0..4 {
                let val = self.board[r][c];
                if val == 0 {
                    return true;
                }
                if c + 1 < 4 && self.board[r][c + 1] == val {
                    return true;
                }
                if r + 1 < 4 && self.board[r + 1][c] == val {
                    return true;
                }
            }
        }
        false
    }

    /// Executes a 4-way swipe using the canonical single-merge-per-line rule
    /// (e.g. `[2, 2, 2, 2] -> [4, 4, 0, 0]`, `[2, 2, 4, 0] -> [4, 4, 0, 0]`).
    ///
    /// If no tile moves or merges, neither the undo stack nor tile spawning is triggered.
    pub fn swipe(&mut self, direction: SwipeDirection) -> Vellum2048SwipeReport {
        let prev_frame = Vellum2048UndoFrame {
            board: self.board,
            score: self.score,
            move_count: self.move_count,
            rng_state: self.rng.state(),
        };

        let mut next_board = self.board;
        let mut score_delta: u64 = 0;

        match direction {
            SwipeDirection::SwipeLeft => {
                for row in &mut next_board {
                    let (merged_line, gained) = slide_and_merge_line(*row);
                    *row = merged_line;
                    score_delta += gained;
                }
            }
            SwipeDirection::SwipeRight => {
                for row in &mut next_board {
                    let mut rev = *row;
                    rev.reverse();
                    let (mut merged_line, gained) = slide_and_merge_line(rev);
                    merged_line.reverse();
                    *row = merged_line;
                    score_delta += gained;
                }
            }
            SwipeDirection::SwipeUp => {
                let mut transposed = transpose_4x4(next_board);
                for row in &mut transposed {
                    let (merged_line, gained) = slide_and_merge_line(*row);
                    *row = merged_line;
                    score_delta += gained;
                }
                next_board = transpose_4x4(transposed);
            }
            SwipeDirection::SwipeDown => {
                let mut transposed = transpose_4x4(next_board);
                for row in &mut transposed {
                    row.reverse();
                    let (mut merged_line, gained) = slide_and_merge_line(*row);
                    merged_line.reverse();
                    *row = merged_line;
                    score_delta += gained;
                }
                next_board = transpose_4x4(transposed);
            }
        }

        if next_board == self.board {
            return Vellum2048SwipeReport {
                moved: false,
                score_delta: 0,
                total_score: self.score,
                max_tile: self.max_tile(),
                spawned_tile: None,
                has_valid_moves: self.has_valid_moves(),
            };
        }

        if self.undo_stack.len() >= MAX_VELLUM_2048_UNDO_DEPTH {
            let _ = self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(prev_frame);

        self.board = next_board;
        self.score += score_delta;
        self.move_count += 1;
        let spawned_tile = self.spawn_random_tile();

        Vellum2048SwipeReport {
            moved: true,
            score_delta,
            total_score: self.score,
            max_tile: self.max_tile(),
            spawned_tile,
            has_valid_moves: self.has_valid_moves(),
        }
    }

    /// Restores the exact board, score, move count, and deterministic RNG state prior to the last
    /// state-changing swipe (`true` if restored, `false` if undo stack is empty).
    pub fn undo(&mut self) -> bool {
        let Some(frame) = self.undo_stack.pop_back() else {
            return false;
        };
        self.board = frame.board;
        self.score = frame.score;
        self.move_count = frame.move_count;
        self.rng = SplitMix64Rng::new(frame.rng_state);
        true
    }

    fn spawn_random_tile(&mut self) -> Option<(usize, usize, u32)> {
        let mut empties = [(0_usize, 0_usize); 16];
        let mut count = 0_usize;
        for (r, row) in self.board.iter().enumerate() {
            for (c, &val) in row.iter().enumerate() {
                if val == 0 {
                    empties[count] = (r, c);
                    count += 1;
                }
            }
        }
        if count == 0 {
            return None;
        }
        let pick = usize::try_from(self.rng.next_bounded(count as u64)).unwrap_or(0);
        let (r, c) = empties[pick];
        let value = if self.rng.next_bounded(10) == 0 { 4 } else { 2 };
        self.board[r][c] = value;
        Some((r, c, value))
    }
}

fn transpose_4x4(board: [[u32; 4]; 4]) -> [[u32; 4]; 4] {
    std::array::from_fn(|col| std::array::from_fn(|row| board[row][col]))
}

fn slide_and_merge_line(line: [u32; 4]) -> ([u32; 4], u64) {
    let mut compact = [0_u32; 4];
    let mut len = 0_usize;
    for val in line {
        if val != 0 {
            compact[len] = val;
            len += 1;
        }
    }

    let mut out = [0_u32; 4];
    let mut out_idx = 0_usize;
    let mut read_idx = 0_usize;
    let mut gained: u64 = 0;

    while read_idx < len {
        if read_idx + 1 < len && compact[read_idx] == compact[read_idx + 1] {
            let merged = compact[read_idx] * 2;
            out[out_idx] = merged;
            gained += u64::from(merged);
            out_idx += 1;
            read_idx += 2;
        } else {
            out[out_idx] = compact[read_idx];
            out_idx += 1;
            read_idx += 1;
        }
    }

    (out, gained)
}

// ============================================================================
// Engine 4: IntaglioBrickZenEngine (2-Minute Bounded Focus-Reset Breaker)
// ============================================================================

/// Deterministic 1-thumb horizontal paddle deflector capped to `120 s` (`"intaglio_brick_zen_breaker"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntaglioBrickZenEngine {
    /// Paddle center X coordinate on a `0..=100` integer rail.
    pub paddle_x: i32,
    /// Ball X coordinate (`0..=100`).
    pub ball_x: i32,
    /// Ball Y coordinate (`0..=100`, paddle sits at `y = 0`, bricks near `y = 80..=100`).
    pub ball_y: i32,
    /// Ball horizontal velocity per tick.
    pub ball_vx: i32,
    /// Ball vertical velocity per tick.
    pub ball_vy: i32,
    /// Remaining archival intaglio bricks.
    pub bricks_remaining: u32,
    /// Elapsed focus-break seconds (`0..=120`).
    pub elapsed_secs: u32,
    /// True once all bricks clear or the calm `120 s` micro-break cap completes gracefully.
    pub focus_reset_complete: bool,
}

impl Default for IntaglioBrickZenEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl IntaglioBrickZenEngine {
    /// Creates a new calm 2-minute focus-reset brick breaker session (`24` bricks, `0 s` elapsed).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            paddle_x: 50,
            ball_x: 50,
            ball_y: 10,
            ball_vx: 5,
            ball_vy: 10,
            bricks_remaining: 24,
            elapsed_secs: 0,
            focus_reset_complete: false,
        }
    }

    /// Slides the paddle horizontally (`SwipeLeft` = `-12`, `SwipeRight` = `+12`) clamped to `10..=90`.
    pub fn apply_swipe(&mut self, dir: SwipeDirection) {
        if self.focus_reset_complete {
            return;
        }
        match dir {
            SwipeDirection::SwipeLeft => {
                self.paddle_x = (self.paddle_x - 12).clamp(10, 90);
            }
            SwipeDirection::SwipeRight => {
                self.paddle_x = (self.paddle_x + 12).clamp(10, 90);
            }
            SwipeDirection::SwipeUp | SwipeDirection::SwipeDown => {}
        }
    }

    /// Steps physics by `delta_secs` while strictly enforcing [`MAX_ZEN_BREAKER_SESSION_SECS`] (`120 s`).
    pub fn step_seconds(&mut self, delta_secs: u32) {
        if self.focus_reset_complete {
            return;
        }
        self.elapsed_secs = self
            .elapsed_secs
            .saturating_add(delta_secs)
            .min(MAX_ZEN_BREAKER_SESSION_SECS);

        self.ball_x = (self.ball_x + self.ball_vx).clamp(0, 100);
        if self.ball_x == 0 || self.ball_x == 100 {
            self.ball_vx = -self.ball_vx;
        }

        self.ball_y = (self.ball_y + self.ball_vy).clamp(0, 100);
        if self.ball_y >= 80 && self.bricks_remaining > 0 {
            self.bricks_remaining -= 1;
            self.ball_vy = -self.ball_vy.abs();
        } else if self.ball_y == 100 {
            self.ball_vy = -self.ball_vy.abs();
        } else if self.ball_y == 0 {
            if (self.ball_x - self.paddle_x).abs() <= 16 {
                self.ball_vy = self.ball_vy.abs();
            } else {
                // Calm zen bounce reset without punitive "Game Over / Watch Ad" trap.
                self.ball_x = self.paddle_x;
                self.ball_y = 10;
                self.ball_vy = self.ball_vy.abs();
            }
        }

        if self.bricks_remaining == 0 || self.elapsed_secs >= MAX_ZEN_BREAKER_SESSION_SECS {
            self.focus_reset_complete = true;
        }
    }
}

// ============================================================================
// Engine 5: InboxSwipeTriageEngine (4-Way Triage Deck + Local AI Draft Queue)
// ============================================================================

/// Single actionable message or task card inside [`InboxSwipeTriageEngine`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriageCard {
    /// Stable local card identifier.
    pub card_id: String,
    /// Sender or origin label.
    pub sender: String,
    /// Concise subject or task headline.
    pub subject: String,
    /// Body snippet or context summary.
    pub summary: String,
    /// Estimated completion effort in minutes.
    pub estimated_minutes: u16,
    /// Priority marker influencing smart snooze & Tier-2 model selection.
    pub urgent: bool,
}

/// 4-way disposition assigned to a [`TriageCard`] via 1-thumb swipe or `48 dp` fallback button.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriageDisposition {
    /// `SwipeRight`: stamped complete (`Done`).
    Done,
    /// `SwipeLeft`: deferred cleanly to a deterministic local snooze anchor.
    Snoozed {
        /// Deterministic local snooze anchor label.
        anchor_label: String,
    },
    /// `SwipeUp`: queued for local Tier-2 `Qwen3.5-0.8B-Q4_K_M` / `Ouro-1.4B-Q4_K_M` drafting.
    LocalAiDraftQueued,
    /// `SwipeDown`: sealed into the local AES-256-GCM encrypted vault archive.
    Archived,
}

/// Receipt emitted after triaging a [`TriageCard`] in [`InboxSwipeTriageEngine`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriagedCardRecord {
    /// Original triaged card.
    pub card: TriageCard,
    /// Applied 4-way disposition.
    pub disposition: TriageDisposition,
    /// Deterministic local Tier-2 draft preview when `disposition == LocalAiDraftQueued`.
    pub local_ai_draft_preview: Option<String>,
    /// Shipped on-device model chain invoked (`"FunctionGemma-270M-v7 -> Qwen3.5-0.8B-Q4_K_M"`, etc.).
    pub routed_model_chain: String,
    /// Guaranteed `0 B` cloud egress.
    pub cloud_egress_bytes: u64,
}

/// Live Inbox-Zero progress metrics computed by [`InboxSwipeTriageEngine::progress`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxZeroProgress {
    /// Total cards across remaining deck and triaged history.
    pub total_cards: usize,
    /// Cards remaining in the active deck.
    pub remaining_cards: usize,
    /// Cards stamped [`TriageDisposition::Done`].
    pub done_count: usize,
    /// Cards deferred via [`TriageDisposition::Snoozed`].
    pub snoozed_count: usize,
    /// Cards queued for local Tier-2 AI drafting ([`TriageDisposition::LocalAiDraftQueued`]).
    pub local_ai_drafts_queued: usize,
    /// Cards archived to local vault ([`TriageDisposition::Archived`]).
    pub archived_count: usize,
    /// Completion ratio in basis points (`0..=10_000`).
    pub completion_ratio_bps: u16,
    /// `true` once `remaining_cards == 0`.
    pub inbox_zero_reached: bool,
}

/// Deterministic 4-way swipe triage deck with local `Qwen3.5-0.8B` / `Ouro-1.4B` draft queue
/// and instant 1-tap undo (`"inbox_zero_swipe_triage"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxSwipeTriageEngine {
    deck: VecDeque<TriageCard>,
    history: Vec<TriagedCardRecord>,
}

impl InboxSwipeTriageEngine {
    /// Creates a triage engine initialized with `cards` (front of `cards` is top of deck).
    #[must_use]
    pub fn new(cards: Vec<TriageCard>) -> Self {
        Self {
            deck: VecDeque::from(cards),
            history: Vec::new(),
        }
    }

    /// Peeks the top [`TriageCard`] currently awaiting swipe triage.
    #[must_use]
    pub fn active_card(&self) -> Option<&TriageCard> {
        self.deck.front()
    }

    /// Inspects all triaged card records in chronological order.
    #[must_use]
    pub fn triaged_history(&self) -> &[TriagedCardRecord] {
        &self.history
    }

    /// Lists all active local AI draft records currently queued via `SwipeUp`.
    #[must_use]
    pub fn queued_local_ai_drafts(&self) -> Vec<&TriagedCardRecord> {
        self.history
            .iter()
            .filter(|rec| rec.disposition == TriageDisposition::LocalAiDraftQueued)
            .collect()
    }

    /// Swipes the top card using the canonical 4-way mapping:
    /// - `SwipeRight` -> [`TriageDisposition::Done`]
    /// - `SwipeLeft` -> [`TriageDisposition::Snoozed`]
    /// - `SwipeUp` -> [`TriageDisposition::LocalAiDraftQueued`] (`FunctionGemma-270M-v7 -> Qwen3.5-0.8B-Q4_K_M` or `Ouro-1.4B-Q4_K_M`)
    /// - `SwipeDown` -> [`TriageDisposition::Archived`]
    ///
    /// # Errors
    /// Returns [`SwipeEngineError::EmptyDeck`] if no cards remain.
    pub fn swipe_active_card(
        &mut self,
        direction: SwipeDirection,
    ) -> Result<TriagedCardRecord, SwipeEngineError> {
        let Some(card) = self.deck.pop_front() else {
            return Err(SwipeEngineError::EmptyDeck);
        };

        let (disposition, local_ai_draft_preview, routed_model_chain) = match direction {
            SwipeDirection::SwipeRight => (
                TriageDisposition::Done,
                None,
                MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
            ),
            SwipeDirection::SwipeLeft => {
                let anchor_label = if card.urgent {
                    "Today +2h Focus Anchor".to_owned()
                } else {
                    "Tomorrow 09:00 Morning Ledger".to_owned()
                };
                (
                    TriageDisposition::Snoozed { anchor_label },
                    None,
                    MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
                )
            }
            SwipeDirection::SwipeUp => {
                let tier2_model = if card.estimated_minutes >= 20 {
                    MODEL_BUILDER_OURO_14B_Q4KM
                } else {
                    MODEL_DRAFTER_QWEN35_08B_Q4KM
                };
                let chain = format!("{MODEL_ROUTER_FUNCTION_GEMMA_270M_V7} -> {tier2_model}");
                let draft = format!(
                    "[Local {tier2_model} Draft | 0B Egress] Re: {} — Hi {}, prepared concise action plan covering '{}' ({}m est.). Ready for 1-tap review.",
                    card.subject, card.sender, card.summary, card.estimated_minutes
                );
                (TriageDisposition::LocalAiDraftQueued, Some(draft), chain)
            }
            SwipeDirection::SwipeDown => (
                TriageDisposition::Archived,
                None,
                MODEL_ROUTER_FUNCTION_GEMMA_270M_V7.to_owned(),
            ),
        };

        let record = TriagedCardRecord {
            card,
            disposition,
            local_ai_draft_preview,
            routed_model_chain,
            cloud_egress_bytes: 0,
        };
        self.history.push(record.clone());
        Ok(record)
    }

    /// Undoes the most recent triage swipe in 1 tap, pushing the card back to the top of the deck
    /// and retracting any queued local AI draft.
    pub fn undo_last_triage(&mut self) -> Option<TriageCard> {
        let record = self.history.pop()?;
        let restored = record.card;
        self.deck.push_front(restored.clone());
        Some(restored)
    }

    /// Convenience alias for [`Self::undo_last_triage`].
    pub fn undo(&mut self) -> Option<TriageCard> {
        self.undo_last_triage()
    }

    /// Computes live [`InboxZeroProgress`] metrics across the deck and triaged history.
    #[must_use]
    pub fn progress(&self) -> InboxZeroProgress {
        let remaining_cards = self.deck.len();
        let triaged_count = self.history.len();
        let total_cards = remaining_cards + triaged_count;

        let mut done_count = 0_usize;
        let mut snoozed_count = 0_usize;
        let mut local_ai_drafts_queued = 0_usize;
        let mut archived_count = 0_usize;

        for rec in &self.history {
            match rec.disposition {
                TriageDisposition::Done => done_count += 1,
                TriageDisposition::Snoozed { .. } => snoozed_count += 1,
                TriageDisposition::LocalAiDraftQueued => local_ai_drafts_queued += 1,
                TriageDisposition::Archived => archived_count += 1,
            }
        }

        let completion_ratio_bps = (triaged_count * 10_000)
            .checked_div(total_cards)
            .and_then(|ratio| u16::try_from(ratio).ok())
            .unwrap_or(10_000);

        InboxZeroProgress {
            total_cards,
            remaining_cards,
            done_count,
            snoozed_count,
            local_ai_drafts_queued,
            archived_count,
            completion_ratio_bps,
            inbox_zero_reached: remaining_cards == 0,
        }
    }
}

// ============================================================================
// Engine 6: TimeblockRibbonEngine (Visual Day-Ribbon & 25m Focus Chronometer)
// ============================================================================

/// Status of a scheduled block on [`TimeblockRibbonEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeblockStatus {
    /// Queued on the day ribbon.
    Planned,
    /// Active `25 m` deep-work chronometer running.
    ActiveFocus {
        /// Optional acoustic brown/pink-noise masker level (`<= 75 dBA`).
        acoustic_masker_dba: Option<u8>,
    },
    /// Deferred / split cleanly without guilt notifications.
    DeferredSplit,
}

/// Single timeblock entry on the [`TimeblockRibbonEngine`] vertical day ribbon.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeblockSlot {
    /// Block identifier.
    pub block_id: String,
    /// Task title.
    pub title: String,
    /// Planned duration in minutes (default `25`).
    pub duration_minutes: u16,
    /// Current ribbon status.
    pub status: TimeblockStatus,
}

/// Visual day-ribbon & swipe focus chronometer (`"timeblock_ribbon_slider"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeblockRibbonEngine {
    slots: Vec<TimeblockSlot>,
    cursor: usize,
    undo_snapshots: Vec<(Vec<TimeblockSlot>, usize)>,
}

impl TimeblockRibbonEngine {
    /// Creates a new vertical day-ribbon from `slots`.
    #[must_use]
    pub fn new(slots: Vec<TimeblockSlot>) -> Self {
        Self {
            slots,
            cursor: 0,
            undo_snapshots: Vec::new(),
        }
    }

    /// Inspects all current ribbon slots.
    #[must_use]
    pub fn slots(&self) -> &[TimeblockSlot] {
        &self.slots
    }

    /// Applies a ribbon swipe on the active cursor block (`SwipeRight` starts `25 m` deep-work block
    /// with optional `<= 75 dBA` acoustic masker; `SwipeLeft` defers & splits cleanly into two halves).
    ///
    /// # Errors
    /// Returns [`SwipeEngineError::EmptyDeck`] if ribbon is empty or
    /// [`SwipeEngineError::UnsafeAcousticMaskerDba`] if `acoustic_masker_dba > 75`.
    pub fn apply_swipe(
        &mut self,
        direction: SwipeDirection,
        acoustic_masker_dba: Option<u8>,
    ) -> Result<(), SwipeEngineError> {
        if self.slots.is_empty() || self.cursor >= self.slots.len() {
            return Err(SwipeEngineError::EmptyDeck);
        }
        if let Some(dba) = acoustic_masker_dba {
            if dba > MAX_SAFE_ACOUSTIC_MASKER_DBA {
                return Err(SwipeEngineError::UnsafeAcousticMaskerDba {
                    requested_dba: dba,
                    max_safe_dba: MAX_SAFE_ACOUSTIC_MASKER_DBA,
                });
            }
        }

        self.undo_snapshots.push((self.slots.clone(), self.cursor));

        match direction {
            SwipeDirection::SwipeRight => {
                self.slots[self.cursor].duration_minutes = 25;
                self.slots[self.cursor].status = TimeblockStatus::ActiveFocus {
                    acoustic_masker_dba,
                };
            }
            SwipeDirection::SwipeLeft => {
                let total = self.slots[self.cursor].duration_minutes.max(10);
                let first_half = total / 2;
                let second_half = total - first_half;
                let base_id = self.slots[self.cursor].block_id.clone();
                let base_title = self.slots[self.cursor].title.clone();
                self.slots[self.cursor].duration_minutes = first_half;
                self.slots[self.cursor].status = TimeblockStatus::DeferredSplit;
                self.slots.insert(
                    self.cursor + 1,
                    TimeblockSlot {
                        block_id: format!("{base_id}_part2"),
                        title: format!("{base_title} (Part 2)"),
                        duration_minutes: second_half,
                        status: TimeblockStatus::Planned,
                    },
                );
            }
            SwipeDirection::SwipeDown => {
                if self.cursor + 1 < self.slots.len() {
                    self.cursor += 1;
                }
            }
            SwipeDirection::SwipeUp => {
                self.cursor = self.cursor.saturating_sub(1);
            }
        }
        Ok(())
    }

    /// Restores the ribbon prior to the last swipe action.
    pub fn undo(&mut self) -> bool {
        let Some((prev_slots, prev_cursor)) = self.undo_snapshots.pop() else {
            return false;
        };
        self.slots = prev_slots;
        self.cursor = prev_cursor;
        true
    }
}

// ============================================================================
// Engine 7: FsrsFlashcardSwipeEngine (FSRS-5 Spaced Repetition + Voice Forge)
// ============================================================================

/// Spaced-repetition flashcard scheduled by [`FsrsFlashcardSwipeEngine`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FsrsFlashcard {
    /// Stable card identifier.
    pub card_id: String,
    /// Prompt / front side of the card.
    pub front_prompt: String,
    /// Answer / back side of the card.
    pub back_answer: String,
    /// Memory stability `S` in days (`>= 0.05`).
    pub stability_days: f64,
    /// Item difficulty `D` clamped to `1.0..=10.0`.
    pub difficulty_1_to_10: f64,
    /// Total completed reviews.
    pub review_count: u32,
    /// Total `Again` lapses recorded.
    pub lapse_count: u32,
    /// Most recently scheduled next-review interval in days.
    pub next_interval_days: f64,
}

impl FsrsFlashcard {
    /// Creates a fresh flashcard with balanced FSRS starting stability (`1.0 d`) and difficulty (`5.0`).
    #[must_use]
    pub fn new(card_id: &str, front_prompt: &str, back_answer: &str) -> Self {
        Self {
            card_id: card_id.to_owned(),
            front_prompt: front_prompt.to_owned(),
            back_answer: back_answer.to_owned(),
            stability_days: 1.0,
            difficulty_1_to_10: 5.0,
            review_count: 0,
            lapse_count: 0,
            next_interval_days: 0.0,
        }
    }
}

/// 4-way FSRS swipe rating mapped 1:1 from [`SwipeDirection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FsrsSwipeRating {
    /// `SwipeLeft`: forgot card (`1m` = `1 / 1440` day relearning step).
    Again,
    /// `SwipeDown`: recalled with friction (`10m`..conservative short interval).
    Hard,
    /// `SwipeRight`: solid recall (`1..30+` days scaling with stability).
    Good,
    /// `SwipeUp`: effortless recall (`4..90+` days with easy stability bonus).
    Easy,
}

impl From<SwipeDirection> for FsrsSwipeRating {
    fn from(direction: SwipeDirection) -> Self {
        match direction {
            SwipeDirection::SwipeLeft => Self::Again,
            SwipeDirection::SwipeDown => Self::Hard,
            SwipeDirection::SwipeRight => Self::Good,
            SwipeDirection::SwipeUp => Self::Easy,
        }
    }
}

/// Scheduling outcome emitted after swiping a card in [`FsrsFlashcardSwipeEngine`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FsrsReviewOutcome {
    /// Reviewed card identifier.
    pub card_id: String,
    /// Rating selected via swipe or `48 dp` fallback button.
    pub rating: FsrsSwipeRating,
    /// Updated FSRS stability in days.
    pub updated_stability_days: f64,
    /// Updated FSRS difficulty (`1.0..=10.0`).
    pub updated_difficulty_1_to_10: f64,
    /// Computed deterministic next review interval in days.
    pub next_interval_days: f64,
}

/// Receipt emitted when forging a new flashcard from local voice input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceFlashcardCaptureReceipt {
    /// Newly synthesized flashcard appended to the deck.
    pub card: FsrsFlashcard,
    /// Local voice-to-card model pipeline used (`"Silero-VAD-v5 -> Whisper-Tiny-Q5_0 -> Qwen3.5-0.8B-Q4_K_M"`).
    pub voice_model_pipeline: String,
    /// Guaranteed `0 B` cloud egress.
    pub cloud_egress_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct FsrsUndoEntry {
    card_index: usize,
    previous_card: FsrsFlashcard,
    previous_cursor: usize,
}

/// Pure deterministic FSRS-5-inspired update computing `(stability_days, difficulty_1_to_10, next_interval_days)`
/// while guaranteeing strict interval & stability monotonicity (`Again < Hard < Good < Easy`) for any card.
#[must_use]
pub fn preview_fsrs_schedule(card: &FsrsFlashcard, rating: FsrsSwipeRating) -> (f64, f64, f64) {
    let s = card.stability_days.clamp(0.05, 3650.0);
    let d = card.difficulty_1_to_10.clamp(1.0, 10.0);

    let again_stability = (s * 0.35).clamp(0.05, 365.0);
    let again_interval = 1.0 / 1440.0; // 1 minute in days

    let hard_stability = (s * 1.15).clamp(0.10, 1200.0).max(again_stability + 0.05);
    let good_growth = 1.25 + (11.0 - d) * 0.16;
    let good_stability = (s * good_growth)
        .clamp(1.0, 2400.0)
        .max(hard_stability + 0.35);
    let easy_growth = 1.65 + (11.0 - d) * 0.28;
    let easy_stability = (s * easy_growth + 2.0)
        .clamp(4.0, 3650.0)
        .max(good_stability * 1.25 + 1.0);

    let good_interval = good_stability.clamp(1.0, 365.0);
    let hard_raw = if card.review_count == 0 {
        10.0 / 1440.0 // 10 minutes on first exposure
    } else {
        (s * 0.55).clamp(10.0 / 1440.0, 30.0)
    };
    let hard_interval = hard_raw.max(again_interval * 5.0).min(good_interval * 0.5);
    let easy_interval = (easy_stability * 1.25)
        .clamp(4.0, 730.0)
        .max(good_interval * 1.5 + 2.0);

    match rating {
        FsrsSwipeRating::Again => {
            let next_d = (d + 0.80).clamp(1.0, 10.0);
            (again_stability, next_d, again_interval)
        }
        FsrsSwipeRating::Hard => {
            let next_d = (d + 0.25).clamp(1.0, 10.0);
            (hard_stability, next_d, hard_interval)
        }
        FsrsSwipeRating::Good => {
            let next_d = (d - 0.10).clamp(1.0, 10.0);
            (good_stability, next_d, good_interval)
        }
        FsrsSwipeRating::Easy => {
            let next_d = (d - 0.45).clamp(1.0, 10.0);
            (easy_stability, next_d, easy_interval)
        }
    }
}

/// Playable FSRS-inspired 1-thumb swipe spaced-repetition scheduler (`"fsrs_swipe_flashcard_anvil"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FsrsFlashcardSwipeEngine {
    cards: Vec<FsrsFlashcard>,
    cursor: usize,
    undo_stack: Vec<FsrsUndoEntry>,
}

impl FsrsFlashcardSwipeEngine {
    /// Creates an FSRS flashcard engine from `cards`.
    #[must_use]
    pub fn new(cards: Vec<FsrsFlashcard>) -> Self {
        Self {
            cards,
            cursor: 0,
            undo_stack: Vec::new(),
        }
    }

    /// Peeks the active card currently due at the cursor.
    #[must_use]
    pub fn active_card(&self) -> Option<&FsrsFlashcard> {
        self.cards.get(self.cursor)
    }

    /// Inspects all cards in the deck.
    #[must_use]
    pub fn cards(&self) -> &[FsrsFlashcard] {
        &self.cards
    }

    /// Reviews the active card via 4-way [`SwipeDirection`] (`Left`=Again, `Down`=Hard, `Right`=Good, `Up`=Easy).
    ///
    /// # Errors
    /// Returns [`SwipeEngineError::EmptyDeck`] when all cards in the session have been reviewed.
    pub fn swipe_review(
        &mut self,
        direction: SwipeDirection,
    ) -> Result<FsrsReviewOutcome, SwipeEngineError> {
        self.rate_active_card(FsrsSwipeRating::from(direction))
    }

    /// Reviews the active card using an explicit [`FsrsSwipeRating`] (for `>= 48 dp / 44 pt` button parity).
    ///
    /// # Errors
    /// Returns [`SwipeEngineError::EmptyDeck`] when no active card remains at the cursor.
    pub fn rate_active_card(
        &mut self,
        rating: FsrsSwipeRating,
    ) -> Result<FsrsReviewOutcome, SwipeEngineError> {
        let Some(existing) = self.cards.get(self.cursor).cloned() else {
            return Err(SwipeEngineError::EmptyDeck);
        };

        let (new_s, new_d, next_interval) = preview_fsrs_schedule(&existing, rating);
        let prev_cursor = self.cursor;

        self.undo_stack.push(FsrsUndoEntry {
            card_index: prev_cursor,
            previous_card: existing.clone(),
            previous_cursor: prev_cursor,
        });

        let card = &mut self.cards[prev_cursor];
        card.stability_days = new_s;
        card.difficulty_1_to_10 = new_d;
        card.next_interval_days = next_interval;
        card.review_count += 1;
        if rating == FsrsSwipeRating::Again {
            card.lapse_count += 1;
        }

        self.cursor += 1;

        Ok(FsrsReviewOutcome {
            card_id: existing.card_id,
            rating,
            updated_stability_days: new_s,
            updated_difficulty_1_to_10: new_d,
            next_interval_days: next_interval,
        })
    }

    /// Forges a new flashcard locally from a `Whisper-Tiny-Q5_0` transcript (`"front :: back"` or `"Q? A"`),
    /// binding `Silero-VAD-v5 -> Whisper-Tiny-Q5_0 -> Qwen3.5-0.8B-Q4_K_M` with `0 B` cloud egress.
    ///
    /// # Errors
    /// Returns [`SwipeEngineError::EmptyVoiceTranscript`] if `raw_transcript` is blank.
    pub fn capture_voice_flashcard(
        &mut self,
        card_id: &str,
        raw_transcript: &str,
    ) -> Result<VoiceFlashcardCaptureReceipt, SwipeEngineError> {
        let cleaned = raw_transcript.trim();
        if cleaned.is_empty() {
            return Err(SwipeEngineError::EmptyVoiceTranscript);
        }

        let (front, back) = if let Some((lhs, rhs)) = cleaned.split_once("::") {
            (lhs.trim().to_owned(), rhs.trim().to_owned())
        } else if let Some((lhs, rhs)) = cleaned.split_once('?') {
            let q = format!("{}?", lhs.trim());
            let a = rhs.trim();
            let answer = if a.is_empty() {
                "Synthesized local recall note".to_owned()
            } else {
                a.to_owned()
            };
            (q, answer)
        } else {
            (format!("Recall concept: {cleaned}"), cleaned.to_owned())
        };

        let card = FsrsFlashcard::new(card_id, &front, &back);
        self.cards.push(card.clone());

        Ok(VoiceFlashcardCaptureReceipt {
            card,
            voice_model_pipeline: format!(
                "{MODEL_VOICE_SILERO_VAD_V5} -> {MODEL_VOICE_WHISPER_TINY_Q5_0} -> {MODEL_DRAFTER_QWEN35_08B_Q4KM}"
            ),
            cloud_egress_bytes: 0,
        })
    }

    /// Undoes the most recent review in 1 tap, restoring exact stability, difficulty, and deck cursor.
    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop() else {
            return false;
        };
        if let Some(slot) = self.cards.get_mut(entry.card_index) {
            *slot = entry.previous_card;
        }
        self.cursor = entry.previous_cursor;
        true
    }
}

// ============================================================================
// Engine 8: HabitPressStreakEngine (Wax-Stamp Grid & Quick Swipe Split-Tally)
// ============================================================================

/// Wax-stamp habit press & quick swipe split-tally engine (`"habit_press_streak_grid"`).
///
/// Includes built-in grace-day protection and `0` punitive streak-shaming decay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HabitPressStreakEngine {
    /// Active wax-stamped habit streak days.
    pub active_streak_days: u32,
    /// Remaining protected grace days that preserve streaks through rest/illness without shame.
    pub grace_days_remaining: u8,
    /// Personal expense tally in integer cents (`SwipeUp`).
    pub personal_tally_cents: i64,
    /// Shared split-expense tally in integer cents (`SwipeDown`).
    pub shared_split_tally_cents: i64,
    undo_history: Vec<(u32, u8, i64, i64)>,
}

impl Default for HabitPressStreakEngine {
    fn default() -> Self {
        Self::new(2)
    }
}

impl HabitPressStreakEngine {
    /// Creates a new habit press & split-tally engine with `initial_grace_days` protection tokens.
    #[must_use]
    pub const fn new(initial_grace_days: u8) -> Self {
        Self {
            active_streak_days: 0,
            grace_days_remaining: initial_grace_days,
            personal_tally_cents: 0,
            shared_split_tally_cents: 0,
            undo_history: Vec::new(),
        }
    }

    /// Applies a 4-way swipe:
    /// - `SwipeRight`: press daily vermilion wax stamp (`active_streak_days += 1`)
    /// - `SwipeLeft`: log a compassionate grace day (preserves `active_streak_days`, zero decay!)
    /// - `SwipeUp`: add `amount_cents` to personal tally
    /// - `SwipeDown`: add `amount_cents` to shared split-tally
    pub fn apply_swipe(&mut self, direction: SwipeDirection, amount_cents: i64) {
        self.undo_history.push((
            self.active_streak_days,
            self.grace_days_remaining,
            self.personal_tally_cents,
            self.shared_split_tally_cents,
        ));
        match direction {
            SwipeDirection::SwipeRight => {
                self.active_streak_days += 1;
            }
            SwipeDirection::SwipeLeft => {
                if self.grace_days_remaining > 0 {
                    self.grace_days_remaining -= 1;
                }
                // Sovereign compassionate habit invariant: never resets active_streak_days to 0 for resting.
            }
            SwipeDirection::SwipeUp => {
                self.personal_tally_cents = self.personal_tally_cents.saturating_add(amount_cents);
            }
            SwipeDirection::SwipeDown => {
                self.shared_split_tally_cents =
                    self.shared_split_tally_cents.saturating_add(amount_cents);
            }
        }
    }

    /// Undoes the last wax-stamp or split-tally swipe in 1 tap.
    pub fn undo(&mut self) -> bool {
        let Some((streak, grace, personal, shared)) = self.undo_history.pop() else {
            return false;
        };
        self.active_streak_days = streak;
        self.grace_days_remaining = grace;
        self.personal_tally_cents = personal;
        self.shared_split_tally_cents = shared;
        true
    }
}

// ============================================================================
// Unit Tests (>= 32 Comprehensive Deterministic Tests)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_triage_deck() -> Vec<TriageCard> {
        vec![
            TriageCard {
                card_id: "msg_01".to_owned(),
                sender: "Mira".to_owned(),
                subject: "Q3 Architecture Sign-Off".to_owned(),
                summary: "Confirm sharp-edge 2px token freeze".to_owned(),
                estimated_minutes: 10,
                urgent: true,
            },
            TriageCard {
                card_id: "msg_02".to_owned(),
                sender: "Devon".to_owned(),
                subject: "Hardware Benchmark Plan".to_owned(),
                summary: "Draft 4GB RAM residency matrix".to_owned(),
                estimated_minutes: 30,
                urgent: false,
            },
            TriageCard {
                card_id: "msg_03".to_owned(),
                sender: "ArchiveBot".to_owned(),
                subject: "Monthly Receipt Bundle".to_owned(),
                summary: "Store encrypted ledger receipt".to_owned(),
                estimated_minutes: 2,
                urgent: false,
            },
            TriageCard {
                card_id: "msg_04".to_owned(),
                sender: "Sable".to_owned(),
                subject: "Quick Stamp".to_owned(),
                summary: "Approve release tag".to_owned(),
                estimated_minutes: 1,
                urgent: false,
            },
        ]
    }

    #[test]
    fn catalog_contains_exactly_eight_canonical_apps_split_four_and_four() {
        let specs = list_famous_swipe_app_specs();
        assert_eq!(specs.len(), 8);

        let arcade_count = specs
            .iter()
            .filter(|s| s.category == SwipeAppCategory::SwipeArcadeGame)
            .count();
        let prod_count = specs
            .iter()
            .filter(|s| s.category == SwipeAppCategory::SwipeProductivityApp)
            .count();
        assert_eq!(arcade_count, 4);
        assert_eq!(prod_count, 4);
    }

    #[test]
    fn all_eight_app_slugs_roundtrip_cleanly() {
        let expected_slugs = [
            "fox_lane_dodge_runner",
            "orbital_meteor_shield_swipe",
            "vellum_2048_tile_press",
            "intaglio_brick_zen_breaker",
            "inbox_zero_swipe_triage",
            "timeblock_ribbon_slider",
            "fsrs_swipe_flashcard_anvil",
            "habit_press_streak_grid",
        ];
        for slug in expected_slugs {
            let resolved = FamousSwipeAppId::from_slug(slug).expect("valid canonical slug");
            assert_eq!(resolved.as_str(), slug);
            let spec = get_famous_swipe_app_spec_by_slug(slug).expect("spec exists");
            assert_eq!(spec.app_id, resolved);
        }
        assert!(FamousSwipeAppId::from_slug("unknown_flappy_lootbox").is_none());
    }

    #[test]
    fn all_eight_canonical_apps_pass_sovereign_compliance_and_zero_egress() {
        for spec in list_famous_swipe_app_specs() {
            let report = verify_swipe_app_sovereign_compliance(&spec)
                .expect("every canonical app must pass sovereign compliance");
            assert_eq!(spec.cloud_egress_bytes, 0);
            assert!(report.zero_cloud_egress_verified);
            assert!(report.local_model_mix_verified);
            assert!(report.day_contrast_ratio >= 14.0);
            assert!(report.night_contrast_ratio >= 14.0);
            assert!(spec.theme.corner_radius_px <= 2);
            assert!(spec.min_button_fallback_dp >= 48);
            assert!(spec.min_button_fallback_pt >= 44);
            assert_eq!(spec.target_refresh_hz, vec![60, 120]);
        }
    }

    #[test]
    fn kaleido_day_and_nocturne_night_tokens_achieve_wcag_aaa_contrast() {
        let day_contrast = compute_wcag_contrast_ratio_hex(
            KALEIDO_ARCHIVAL_DAY_INK_HEX,
            KALEIDO_ARCHIVAL_DAY_BG_HEX,
        )
        .expect("valid hex");
        let night_contrast = compute_wcag_contrast_ratio_hex(
            NOCTURNE_INTAGLIO_NIGHT_INK_HEX,
            NOCTURNE_INTAGLIO_NIGHT_BG_HEX,
        )
        .expect("valid hex");
        assert!(
            day_contrast > 15.0,
            "expected >15:1 AAA contrast on #F4EFE4, got {day_contrast}"
        );
        assert!(
            night_contrast > 15.0,
            "expected >15:1 AAA contrast on #101210, got {night_contrast}"
        );
        assert!(compute_wcag_contrast_ratio_hex("invalid", "#101210").is_none());
    }

    #[test]
    fn verifier_rejects_cloud_egress_lootboxes_infinite_scroll_and_streak_shaming() {
        let mut corrupted = get_famous_swipe_app_spec(FamousSwipeAppId::FoxLaneDodgeRunner);
        corrupted.cloud_egress_bytes = 512;
        corrupted.ads_and_lootboxes = 1;
        corrupted.infinite_scroll_feeds = 1;
        corrupted.streak_shaming_penalties = 2;
        corrupted.pay_to_continue_prompts = 1;

        let err = verify_swipe_app_sovereign_compliance(&corrupted)
            .expect_err("must reject dark patterns");
        assert_eq!(err.violations.len(), 5);
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::NonZeroCloudEgress { bytes: 512 }));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::LootboxOrAdDarkPattern { count: 1 }));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::InfiniteScrollDarkPattern { count: 1 }));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::StreakShamingDarkPattern { count: 2 }));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::PayToContinueDarkPattern { count: 1 }));
    }

    #[test]
    fn verifier_rejects_rounded_slop_small_touch_targets_missing_undo_and_cloud_models() {
        let mut corrupted = get_famous_swipe_app_spec(FamousSwipeAppId::InboxZeroSwipeTriage);
        corrupted.theme.corner_radius_px = 16; // rounded UI slop > 2px
        corrupted.min_button_fallback_dp = 32; // < 48dp
        corrupted.supports_reduced_motion = false;
        corrupted.supports_one_tap_undo = false;
        corrupted.model_mix.builder_or_drafter_model_id = Some("gpt-4o-cloud-remote".to_owned());

        let err = verify_swipe_app_sovereign_compliance(&corrupted)
            .expect_err("must reject Kaleido and model-mix violations");
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::RoundedSlopCornerRadius {
                corner_radius_px: 16
            }));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::MissingReducedMotionSupport));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::MissingRequiredOneTapUndo));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::UnverifiedModelMixId {
                model_id: "gpt-4o-cloud-remote".to_owned()
            }));
    }

    #[test]
    fn verifier_rejects_low_contrast_and_unsafe_acoustic_masker_above_75_dba() {
        let mut corrupted = get_famous_swipe_app_spec(FamousSwipeAppId::TimeblockRibbonSlider);
        corrupted.theme.day_ink_hex = "#EBE5D8".to_owned();
        corrupted.max_acoustic_masker_dba = Some(88);

        let err = verify_swipe_app_sovereign_compliance(&corrupted)
            .expect_err("must reject low contrast and >75 dBA masker");
        assert!(err.violations.iter().any(|v| matches!(
            v,
            SwipeComplianceViolation::InsufficientThemeContrast { .. }
        )));
        assert!(err
            .violations
            .contains(&SwipeComplianceViolation::UnsafeAcousticMaskerLevel { configured_dba: 88 }));
    }

    #[test]
    fn splitmix64_is_strictly_deterministic_across_instances() {
        let mut a = SplitMix64Rng::new(0xCAFE_BABE_1234_5678);
        let mut b = SplitMix64Rng::new(0xCAFE_BABE_1234_5678);
        for _ in 0..32 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        assert_eq!(a.next_bounded(1), 0);
    }

    #[test]
    fn fox_lane_dodge_lateral_swipes_clamp_to_three_lanes_and_avoid_full_pillar() {
        let mut engine = FoxLaneDodgeEngine::new_clear_track(42);
        engine
            .set_grid_cell(0, 1, FoxTrackCell::PillarFull)
            .expect("valid cell");

        // Swipe left from center lane 1 -> lane 0 (adjacent to PillarFull at lane 1 => NearMissCombo!).
        assert!(engine.apply_gesture(FoxRunnerGesture::SwipeLeft).is_none());
        // Extra left swipe clamps safely at lane 0.
        let _ = engine.apply_gesture(FoxRunnerGesture::SwipeLeft);
        let report = engine.advance_tick();
        assert_eq!(report.lane, 0);
        assert_eq!(report.outcome, FoxTickOutcome::NearMissCombo);
        assert_eq!(report.combo_multiplier, 2);
        assert!(report.score > 0);
    }

    #[test]
    fn fox_lane_dodge_jump_clears_barrier_low_and_duck_clears_arch_high() {
        let mut engine = FoxLaneDodgeEngine::new_clear_track(77);
        engine
            .set_grid_cell(0, 1, FoxTrackCell::BarrierLow)
            .expect("row 0 barrier");
        engine
            .set_grid_cell(1, 1, FoxTrackCell::ArchHigh)
            .expect("row 1 arch");

        // Tick 1: Jump over BarrierLow.
        let _ = engine.apply_gesture(FoxRunnerGesture::from(SwipeDirection::SwipeUp));
        let r1 = engine.advance_tick();
        assert_eq!(r1.outcome, FoxTickOutcome::JumpedBarrierLow);
        assert_eq!(r1.combo_multiplier, 2);

        // Posture auto-resets to Running; now Duck under ArchHigh (which scrolled from row 1 -> row 0).
        assert_eq!(engine.export_snapshot().posture, FoxPosture::Running);
        let _ = engine.apply_button_fallback(FoxButtonFallback::Duck);
        let r2 = engine.advance_tick();
        assert_eq!(r2.outcome, FoxTickOutcome::DuckedArchHigh);
        assert_eq!(r2.combo_multiplier, 3);
        assert_eq!(r2.current_streak, 2);
    }

    #[test]
    fn fox_lane_dodge_wrong_posture_triggers_collision_reset_while_preserving_best_streak() {
        let mut engine = FoxLaneDodgeEngine::new_clear_track(99);
        engine
            .set_grid_cell(0, 1, FoxTrackCell::BarrierLow)
            .expect("barrier");
        engine
            .set_grid_cell(1, 1, FoxTrackCell::BarrierLow)
            .expect("second barrier");

        // Clear first barrier properly via Jump.
        let _ = engine.apply_gesture(FoxRunnerGesture::SwipeUp);
        let r1 = engine.advance_tick();
        assert_eq!(r1.outcome, FoxTickOutcome::JumpedBarrierLow);
        assert_eq!(r1.best_streak, 1);
        assert_eq!(r1.combo_multiplier, 2);

        // Ducking into a BarrierLow must collide and reset combo to 1x and current_streak to 0!
        let _ = engine.apply_gesture(FoxRunnerGesture::SwipeDown);
        let r2 = engine.advance_tick();
        assert_eq!(r2.outcome, FoxTickOutcome::CollisionReset);
        assert_eq!(r2.combo_multiplier, 1);
        assert_eq!(r2.current_streak, 0);
        assert_eq!(r2.best_streak, 1);
        assert_eq!(engine.export_snapshot().collisions, 1);
    }

    #[test]
    fn fox_lane_dodge_wax_seal_tokens_charge_shield_and_absorb_impact() {
        let mut engine = FoxLaneDodgeEngine::new_clear_track(123);
        for row in 0..3 {
            engine
                .set_grid_cell(row, 1, FoxTrackCell::WaxSealToken)
                .expect("wax seal");
        }
        engine
            .set_grid_cell(3, 1, FoxTrackCell::PillarFull)
            .expect("pillar");

        for _ in 0..3 {
            let rep = engine.advance_tick();
            assert_eq!(rep.outcome, FoxTickOutcome::CollectedWaxSeal);
        }
        assert_eq!(engine.export_snapshot().shield_charges, 1);

        // Row 3 PillarFull has now scrolled to row 0; shield absorbs the hit without resetting streak!
        let absorbed = engine.advance_tick();
        assert_eq!(absorbed.outcome, FoxTickOutcome::ShieldAbsorbedHit);
        assert_eq!(absorbed.shield_charges, 0);
        assert_eq!(absorbed.current_streak, 4);
        assert_eq!(engine.export_snapshot().collisions, 0);
    }

    #[test]
    fn fox_lane_dodge_reduced_motion_mode_steps_discretely_on_each_gesture() {
        let mut engine = FoxLaneDodgeEngine::new_clear_track(314);
        engine.set_reduced_motion(true);
        assert!(engine.reduced_motion());
        engine
            .set_grid_cell(0, 2, FoxTrackCell::WaxSealToken)
            .expect("token in right lane");

        let step = engine
            .apply_button_fallback(FoxButtonFallback::Right)
            .expect("reduced-motion mode resolves tick immediately");
        assert_eq!(step.tick, 1);
        assert_eq!(step.lane, 2);
        assert_eq!(step.outcome, FoxTickOutcome::CollectedWaxSeal);

        let stay_step = engine
            .apply_button_fallback(FoxButtonFallback::Stay)
            .expect("stay button advances discrete turn");
        assert_eq!(stay_step.tick, 2);
    }

    #[test]
    fn fox_lane_dodge_rejects_out_of_bounds_cell_coordinates() {
        let mut engine = FoxLaneDodgeEngine::new(1);
        assert!(matches!(
            engine.set_grid_cell(8, 0, FoxTrackCell::Empty),
            Err(SwipeEngineError::OutOfBounds { .. })
        ));
        assert!(matches!(
            engine.set_grid_cell(0, 3, FoxTrackCell::Empty),
            Err(SwipeEngineError::OutOfBounds { .. })
        ));
    }

    #[test]
    fn vellum_2048_enforces_single_merge_per_line_for_four_twos() {
        let board = [[2, 2, 2, 2], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]];
        let mut engine = Vellum2048Engine::from_board(board, 0, 101);
        let report = engine.swipe(SwipeDirection::SwipeLeft);

        assert!(report.moved);
        assert_eq!(report.score_delta, 8);
        assert_eq!(engine.board()[0][0], 4);
        assert_eq!(engine.board()[0][1], 4);
    }

    #[test]
    fn vellum_2048_does_not_chain_merge_two_two_four_into_eight() {
        let board = [[2, 2, 4, 0], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]];
        let mut engine = Vellum2048Engine::from_board(board, 0, 202);
        let report = engine.swipe(SwipeDirection::SwipeLeft);

        assert!(report.moved);
        assert_eq!(report.score_delta, 4);
        // Must produce [4, 4, _, _], NEVER [8, 0, _, _]!
        assert_eq!(engine.board()[0][0], 4);
        assert_eq!(engine.board()[0][1], 4);
        assert_ne!(report.max_tile, 8);
    }

    #[test]
    fn vellum_2048_noop_swipe_does_not_spawn_tile_or_push_undo() {
        let board = [[2, 4, 8, 16], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]];
        let mut engine = Vellum2048Engine::from_board(board, 100, 303);

        // Swiping Up when only row 0 has distinct tiles cannot move anything.
        let report = engine.swipe(SwipeDirection::SwipeUp);
        assert!(!report.moved);
        assert_eq!(report.score_delta, 0);
        assert!(report.spawned_tile.is_none());
        assert_eq!(*engine.board(), board);
        assert_eq!(engine.undo_depth(), 0);
        assert_eq!(engine.move_count(), 0);
    }

    #[test]
    fn vellum_2048_undo_restores_exact_board_score_and_rng_determinism() {
        let mut engine = Vellum2048Engine::new(9001);
        let initial_board = *engine.board();
        assert_eq!(engine.score(), 0);

        let r1 = engine.swipe(SwipeDirection::SwipeLeft);
        if !r1.moved {
            let _ = engine.swipe(SwipeDirection::SwipeDown);
        }
        let post_first_board = *engine.board();
        let post_first_score = engine.score();
        assert_eq!(engine.move_count(), 1);

        assert!(engine.undo());
        assert_eq!(*engine.board(), initial_board);
        assert_eq!(engine.score(), 0);
        assert_eq!(engine.move_count(), 0);
        assert!(!engine.undo());

        // Replaying the exact same swipe after undo must produce the exact same spawned tile!
        if r1.moved {
            let _ = engine.swipe(SwipeDirection::SwipeLeft);
        } else {
            let _ = engine.swipe(SwipeDirection::SwipeDown);
        }
        assert_eq!(*engine.board(), post_first_board);
        assert_eq!(engine.score(), post_first_score);
    }

    #[test]
    fn vellum_2048_detects_full_deadlocked_board_vs_mergeable_full_board() {
        let deadlocked = [[2, 4, 2, 4], [4, 2, 4, 2], [2, 4, 2, 4], [4, 2, 4, 2]];
        let engine_dead = Vellum2048Engine::from_board(deadlocked, 500, 1);
        assert!(!engine_dead.has_valid_moves());
        assert_eq!(engine_dead.max_tile(), 4);

        let mut mergeable = deadlocked;
        mergeable[3][3] = 4; // matches mergeable[3][2] == 4
        let engine_alive = Vellum2048Engine::from_board(mergeable, 500, 1);
        assert!(engine_alive.has_valid_moves());
    }

    #[test]
    fn vellum_2048_supports_all_four_cardinal_merge_directions() {
        let board = [[2, 0, 0, 2], [0, 4, 0, 0], [0, 4, 0, 0], [0, 0, 0, 0]];
        let mut right_engine = Vellum2048Engine::from_board(board, 0, 55);
        let rep_r = right_engine.swipe(SwipeDirection::SwipeRight);
        assert!(rep_r.moved);
        assert_eq!(right_engine.board()[0][3], 4);

        let mut down_engine = Vellum2048Engine::from_board(board, 0, 55);
        let rep_d = down_engine.swipe(SwipeDirection::SwipeDown);
        assert!(rep_d.moved);
        assert_eq!(down_engine.board()[3][1], 8);
    }

    #[test]
    fn inbox_triage_four_way_swipe_routes_local_ai_drafts_and_reaches_inbox_zero() {
        let mut engine = InboxSwipeTriageEngine::new(sample_triage_deck());
        assert_eq!(engine.progress().total_cards, 4);
        assert!(!engine.progress().inbox_zero_reached);

        // 1. SwipeLeft on urgent msg_01 -> Snoozed
        let r1 = engine
            .swipe_active_card(SwipeDirection::SwipeLeft)
            .expect("card 1");
        assert!(matches!(r1.disposition, TriageDisposition::Snoozed { .. }));
        assert_eq!(r1.cloud_egress_bytes, 0);

        // 2. SwipeUp on 30-min msg_02 -> LocalAiDraftQueued with Ouro-1.4B-Q4_K_M
        let r2 = engine
            .swipe_active_card(SwipeDirection::SwipeUp)
            .expect("card 2");
        assert_eq!(r2.disposition, TriageDisposition::LocalAiDraftQueued);
        assert!(r2
            .routed_model_chain
            .contains(MODEL_ROUTER_FUNCTION_GEMMA_270M_V7));
        assert!(r2.routed_model_chain.contains(MODEL_BUILDER_OURO_14B_Q4KM));
        assert!(r2
            .local_ai_draft_preview
            .as_deref()
            .unwrap_or_default()
            .contains("0B Egress"));

        // 3. SwipeDown on msg_03 -> Archived
        let r3 = engine
            .swipe_active_card(SwipeDirection::SwipeDown)
            .expect("card 3");
        assert_eq!(r3.disposition, TriageDisposition::Archived);

        // 4. SwipeRight on msg_04 -> Done
        let r4 = engine
            .swipe_active_card(SwipeDirection::SwipeRight)
            .expect("card 4");
        assert_eq!(r4.disposition, TriageDisposition::Done);

        let prog = engine.progress();
        assert!(prog.inbox_zero_reached);
        assert_eq!(prog.completion_ratio_bps, 10_000);
        assert_eq!(prog.done_count, 1);
        assert_eq!(prog.snoozed_count, 1);
        assert_eq!(prog.local_ai_drafts_queued, 1);
        assert_eq!(prog.archived_count, 1);
        assert_eq!(
            engine.swipe_active_card(SwipeDirection::SwipeRight),
            Err(SwipeEngineError::EmptyDeck)
        );
    }

    #[test]
    fn inbox_triage_short_task_routes_to_qwen35_08b_and_undo_retracts_draft() {
        let mut engine = InboxSwipeTriageEngine::new(sample_triage_deck());
        // Top card msg_01 has estimated_minutes == 10 (< 20) => routes to Qwen3.5-0.8B-Q4_K_M!
        let drafted = engine
            .swipe_active_card(SwipeDirection::SwipeUp)
            .expect("draft card 1");
        assert!(drafted
            .routed_model_chain
            .contains(MODEL_DRAFTER_QWEN35_08B_Q4KM));
        assert_eq!(engine.queued_local_ai_drafts().len(), 1);

        let restored = engine.undo_last_triage().expect("undo succeeds");
        assert_eq!(restored.card_id, "msg_01");
        assert!(engine.queued_local_ai_drafts().is_empty());
        assert_eq!(
            engine.active_card().map(|c| c.card_id.as_str()),
            Some("msg_01")
        );
    }

    #[test]
    fn fsrs_schedule_enforces_strict_interval_and_stability_monotonicity() {
        for &stability in &[0.1, 1.0, 4.5, 22.0, 120.0] {
            for &difficulty in &[1.0, 3.5, 5.0, 8.0, 10.0] {
                let mut card = FsrsFlashcard::new("c1", "Prompt", "Answer");
                card.stability_days = stability;
                card.difficulty_1_to_10 = difficulty;
                card.review_count = 2;

                let (s_again, d_again, i_again) =
                    preview_fsrs_schedule(&card, FsrsSwipeRating::Again);
                let (s_hard, d_hard, i_hard) = preview_fsrs_schedule(&card, FsrsSwipeRating::Hard);
                let (s_good, d_good, i_good) = preview_fsrs_schedule(&card, FsrsSwipeRating::Good);
                let (s_easy, d_easy, i_easy) = preview_fsrs_schedule(&card, FsrsSwipeRating::Easy);

                assert!(
                    i_again < i_hard && i_hard < i_good && i_good < i_easy,
                    "interval monotonicity violated for S={stability}, D={difficulty}: {i_again} < {i_hard} < {i_good} < {i_easy}"
                );
                assert!(
                    s_again < s_hard && s_hard < s_good && s_good < s_easy,
                    "stability monotonicity violated for S={stability}, D={difficulty}: {s_again} < {s_hard} < {s_good} < {s_easy}"
                );
                assert!(d_again >= d_hard && d_hard >= d_good && d_good >= d_easy);
            }
        }
    }

    #[test]
    fn fsrs_flashcard_engine_reviews_four_directions_and_undoes_exact_state() {
        let cards = vec![
            FsrsFlashcard::new("fc_1", "What is Kaleido Day hex?", "#F4EFE4"),
            FsrsFlashcard::new("fc_2", "Max Kaleido corner radius?", "2px"),
        ];
        let mut engine = FsrsFlashcardSwipeEngine::new(cards);
        let original_first = engine.active_card().cloned().expect("first card");

        // SwipeRight -> Good
        let out1 = engine
            .swipe_review(SwipeDirection::SwipeRight)
            .expect("review 1");
        assert_eq!(out1.rating, FsrsSwipeRating::Good);
        assert!(out1.next_interval_days >= 1.0);
        assert_eq!(
            engine.active_card().map(|c| c.card_id.as_str()),
            Some("fc_2")
        );

        // Undo restores fc_1 back to exact initial stability/difficulty and cursor 0!
        assert!(engine.undo());
        assert_eq!(engine.active_card(), Some(&original_first));

        // SwipeLeft -> Again increments lapse_count
        let out_again = engine
            .swipe_review(SwipeDirection::SwipeLeft)
            .expect("again review");
        assert_eq!(out_again.rating, FsrsSwipeRating::Again);
        assert_eq!(engine.cards()[0].lapse_count, 1);
    }

    #[test]
    fn fsrs_voice_flashcard_forge_parses_transcript_with_local_silero_whisper_qwen_chain() {
        let mut engine = FsrsFlashcardSwipeEngine::new(Vec::new());
        assert_eq!(
            engine.capture_voice_flashcard("v0", "   "),
            Err(SwipeEngineError::EmptyVoiceTranscript)
        );

        let receipt = engine
            .capture_voice_flashcard("v1", "Nocturne Intaglio Night hex :: #101210")
            .expect("voice card synthesized");
        assert_eq!(receipt.cloud_egress_bytes, 0);
        assert!(receipt
            .voice_model_pipeline
            .contains(MODEL_VOICE_SILERO_VAD_V5));
        assert!(receipt
            .voice_model_pipeline
            .contains(MODEL_VOICE_WHISPER_TINY_Q5_0));
        assert!(receipt
            .voice_model_pipeline
            .contains(MODEL_DRAFTER_QWEN35_08B_Q4KM));
        assert_eq!(receipt.card.front_prompt, "Nocturne Intaglio Night hex");
        assert_eq!(receipt.card.back_answer, "#101210");
        assert_eq!(engine.cards().len(), 1);
    }

    #[test]
    fn orbital_meteor_shield_rotates_and_flips_phase_deterministically() {
        let mut engine = OrbitalMeteorShieldEngine::new(2026);
        let target_sector = engine.incoming_meteor_sector;
        let target_phase = engine.incoming_meteor_phase;

        while engine.shield_sector != target_sector {
            engine.apply_swipe(SwipeDirection::SwipeRight);
        }
        if engine.phase != target_phase {
            engine.apply_swipe(SwipeDirection::SwipeUp);
        }

        assert!(engine.resolve_wave());
        assert_eq!(engine.score, 30);
        assert_eq!(engine.streak, 1);
        assert_eq!(engine.hits_taken, 0);
    }

    #[test]
    fn intaglio_brick_zen_breaker_enforces_120_second_calm_session_cap() {
        let mut engine = IntaglioBrickZenEngine::new();
        engine.apply_swipe(SwipeDirection::SwipeLeft);
        assert_eq!(engine.paddle_x, 38);

        engine.step_seconds(60);
        assert!(!engine.focus_reset_complete);
        engine.step_seconds(90); // clamps at 120s and completes focus reset cleanly!
        assert_eq!(engine.elapsed_secs, MAX_ZEN_BREAKER_SESSION_SECS);
        assert!(engine.focus_reset_complete);
    }

    #[test]
    fn timeblock_ribbon_enforces_75_dba_acoustic_safety_and_splits_without_guilt() {
        let slots = vec![TimeblockSlot {
            block_id: "tb_1".to_owned(),
            title: "Deep Rust Verification".to_owned(),
            duration_minutes: 25,
            status: TimeblockStatus::Planned,
        }];
        let mut engine = TimeblockRibbonEngine::new(slots);

        // >75 dBA fails closed!
        assert_eq!(
            engine.apply_swipe(SwipeDirection::SwipeRight, Some(82)),
            Err(SwipeEngineError::UnsafeAcousticMaskerDba {
                requested_dba: 82,
                max_safe_dba: 75,
            })
        );

        // <=75 dBA starts 25m focus block.
        engine
            .apply_swipe(SwipeDirection::SwipeRight, Some(62))
            .expect("safe 62 dBA masker");
        assert_eq!(
            engine.slots()[0].status,
            TimeblockStatus::ActiveFocus {
                acoustic_masker_dba: Some(62)
            }
        );

        // Undo + SwipeLeft splits 25m block into 12m + 13m cleanly.
        assert!(engine.undo());
        engine
            .apply_swipe(SwipeDirection::SwipeLeft, None)
            .expect("split block");
        assert_eq!(engine.slots().len(), 2);
        assert_eq!(
            engine.slots()[0].duration_minutes + engine.slots()[1].duration_minutes,
            25
        );
    }

    #[test]
    fn habit_press_streak_grid_protects_grace_days_with_zero_streak_shaming_and_undoes() {
        let mut engine = HabitPressStreakEngine::new(2);
        engine.apply_swipe(SwipeDirection::SwipeRight, 0);
        engine.apply_swipe(SwipeDirection::SwipeRight, 0);
        assert_eq!(engine.active_streak_days, 2);

        // Resting via grace day preserves active_streak_days == 2 (zero punitive reset!).
        engine.apply_swipe(SwipeDirection::SwipeLeft, 0);
        assert_eq!(engine.active_streak_days, 2);
        assert_eq!(engine.grace_days_remaining, 1);

        // Expense split tallies via SwipeUp / SwipeDown + 1-tap undo.
        engine.apply_swipe(SwipeDirection::SwipeUp, 1450);
        engine.apply_swipe(SwipeDirection::SwipeDown, 3200);
        assert_eq!(engine.personal_tally_cents, 1450);
        assert_eq!(engine.shared_split_tally_cents, 3200);

        assert!(engine.undo());
        assert_eq!(engine.shared_split_tally_cents, 0);
    }

    #[test]
    fn fox_lane_seeded_waves_are_always_traversable_over_hundred_ticks() {
        let mut engine = FoxLaneDodgeEngine::new(20_261_216);
        for _ in 0..100 {
            let snap = engine.export_snapshot();
            // Every generated horizon row must contain at least one non-PillarFull cell!
            assert!(snap.grid[FOX_GRID_ROWS - 1]
                .iter()
                .any(|&cell| cell != FoxTrackCell::PillarFull));
            let _ = engine.advance_tick();
        }
    }

    #[test]
    fn fox_lane_combo_multiplier_caps_cleanly_at_eight_x() {
        let mut engine = FoxLaneDodgeEngine::new_clear_track(888);
        for _ in 0..12 {
            engine
                .set_grid_cell(0, 1, FoxTrackCell::WaxSealToken)
                .expect("wax seal");
            let report = engine.advance_tick();
            assert!(report.combo_multiplier <= FOX_MAX_COMBO_MULTIPLIER);
        }
        assert_eq!(
            engine.export_snapshot().combo_multiplier,
            FOX_MAX_COMBO_MULTIPLIER
        );
    }

    #[test]
    fn fsrs_empty_deck_and_question_mark_voice_capture_edge_cases() {
        let mut engine = FsrsFlashcardSwipeEngine::new(Vec::new());
        assert!(!engine.undo());
        assert_eq!(
            engine.swipe_review(SwipeDirection::SwipeUp),
            Err(SwipeEngineError::EmptyDeck)
        );

        let q_card = engine
            .capture_voice_flashcard("vq1", "What bounds Zen Breaker? 120 seconds")
            .expect("question mark split");
        assert_eq!(q_card.card.front_prompt, "What bounds Zen Breaker?");
        assert_eq!(q_card.card.back_answer, "120 seconds");

        let plain_card = engine
            .capture_voice_flashcard("vq2", "SplitMix64 deterministic wave seeding")
            .expect("plain concept synthesis");
        assert!(plain_card.card.front_prompt.starts_with("Recall concept:"));
    }

    #[test]
    fn orbital_meteor_shield_evades_on_opposite_phase_and_records_unaligned_hit() {
        let mut engine = OrbitalMeteorShieldEngine::new(17);
        engine.shield_sector = (engine.incoming_meteor_sector + 1) % ORBITAL_RING_SECTORS;
        engine.phase = engine.incoming_meteor_phase;
        // Same phase, unaligned sector => hit!
        assert!(!engine.resolve_wave());
        assert_eq!(engine.hits_taken, 1);
        assert_eq!(engine.streak, 0);

        // Opposite phase => clean phase-evasion even when sector differs!
        engine.shield_sector = (engine.incoming_meteor_sector + 2) % ORBITAL_RING_SECTORS;
        engine.phase = engine.incoming_meteor_phase.flipped();
        assert!(engine.resolve_wave());
        assert_eq!(engine.streak, 1);
    }

    #[test]
    fn serde_roundtrip_works_for_catalog_specs_and_snapshots() {
        let spec = get_famous_swipe_app_spec(FamousSwipeAppId::FoxLaneDodgeRunner);
        let json = serde_json::to_string(&spec).expect("serialize spec");
        let decoded: FamousSwipeAppSpec = serde_json::from_str(&json).expect("deserialize spec");
        assert_eq!(decoded, spec);

        let engine = FoxLaneDodgeEngine::new(7);
        let snap = engine.export_snapshot();
        let snap_json = serde_json::to_string(&snap).expect("serialize snapshot");
        let snap_decoded: FoxLaneSnapshot =
            serde_json::from_str(&snap_json).expect("deserialize snapshot");
        assert_eq!(snap_decoded, snap);

        let err_msg = SwipeEngineError::EmptyDeck.to_string();
        assert!(err_msg.contains("no active card"));
    }
}
