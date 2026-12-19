//! Ultra-Small Encoder-Only JEPA (Joint Embedding Predictive Architecture) Next-Step
//! Predictor and Natural Low-Latency Voice Prosody Planner.
//!
//! Designed strictly for on-device mobile responsiveness with **zero autoregressive
//! decode tokens** (`generated_tokens == 0`), **sub-millisecond latency** (`< 100 µs`
//! release / `< 2 ms` debug), and a **compact weight footprint under 128 KB**:
//!
//! 1. [`JepaContextEncoder`] (`d = 128`): Single deterministic encoder forward pass
//!    fusing user voice transcript (hashed character/word trigrams + semantic concept
//!    projections via int8 `W_text`), active Micro-App widget/action AST & theme state
//!    (via int8 `W_ast`), and optional resident neural hidden state (`h_neural ∈ R^640`
//!    from FunctionGemma-270M projected via packed 4-bit `W_neural` with zero extra
//!    decode steps) into an L2-normalized latent state `z_ctx ∈ S^127`.
//! 2. [`JepaNextStepPredictor`]: Pre-encodes 24 composable mobile Micro-App next-step
//!    targets (`z_tgt ∈ S^127`), predicts the next latent state
//!    `z_hat = normalize(z_ctx + W_pred · z_ctx - novelty_suppress(existing_state))`,
//!    scores every candidate via cosine energy `energy = 1.0 - dot(z_hat, z_tgt)`,
//!    suppresses redundant widgets/actions/themes, and emits an immediate
//!    prosody-planned conversational acknowledgment (`NaturalVoicePlan`) so iOS/Android
//!    can begin speaking in `< 250 ms` TTFA while Tier-2 streams.
//! 3. [`plan_natural_voice_clauses`]: Segments arbitrary spoken replies into natural
//!    breath clauses with warm opening pitch (`1.04`), calm confirmation pitch (`0.98`),
//!    crisp inter-clause pauses (`60–140 ms`), and Preston Blair viseme hints.
//! 4. **Honest Prior Provenance (`AGENTS.md` Rule 3)**: Weights are deterministic
//!    `SplitMix64` / lexical-hash / AST subspace priors (`learned_weights_loaded == false`),
//!    so every [`JepaPredictionReport`] and JSON receipt explicitly reports
//!    `"execution_posture": "deterministic_prior_only"` and `"learned_weights_loaded": false`.

use std::collections::HashSet;
use std::mem::size_of_val;
use std::sync::LazyLock as Lazy;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::micro_app::{MicroAppBundle, SwlAction, SwlTrigger, UiNode};

/// Latent embedding dimension `d` shared by the JEPA context encoder, predictor, and target bank.
pub const JEPA_LATENT_DIM: usize = 128;

/// Expected hidden dimension of the optional FunctionGemma-270M neural hidden state (`h_neural ∈ R^640`).
pub const JEPA_NEURAL_HIDDEN_DIM: usize = 640;

/// Number of pre-encoded composable mobile Micro-App next-step targets in the JEPA target bank.
pub const JEPA_TARGET_BANK_SIZE: usize = 24;

/// Hard memory footprint budget for the compact JEPA predictor weights (128 KiB).
pub const JEPA_MAX_FOOTPRINT_BYTES: usize = 128 * 1024;

/// Honest execution posture reported by [`JepaPredictionReport`] (`AGENTS.md` Rule 3).
pub const JEPA_EXECUTION_POSTURE: &str = "deterministic_prior_only";

/// Honest flag confirming no trained neural checkpoint weights are loaded (`SplitMix64` / lexical priors only).
pub const JEPA_LEARNED_WEIGHTS_LOADED: bool = false;

/// Honest provenance label describing the deterministic `SplitMix64` + lexical/AST `i8`/`q4` prior tensors.
pub const JEPA_WEIGHT_INIT_MODE: &str = "deterministic_splitmix64_lexical_prior_i8_q4";

fn default_jepa_execution_posture() -> String {
    JEPA_EXECUTION_POSTURE.to_string()
}

/// Number of hashed text feature rows in `W_text` (`160` lexical trigram buckets + `32` semantic channels).
const TEXT_FEATURE_ROWS: usize = 192;

/// Number of lexical trigram/unigram hash buckets (rows `0..160` of `W_text`).
const LEXICAL_HASH_BUCKETS: usize = 160;

/// Number of semantic domain concept channels (rows `160..192` of `W_text`).
const SEMANTIC_CONCEPT_START: usize = 160;

/// Number of structured AST, action, trigger, record, and theme feature rows in `W_ast`.
const AST_FEATURE_ROWS: usize = 48;

// ---------------------------------------------------------------------------
// Latent subspace coordinates (d = 128):
//   0..32  : Domain & intent manifold (health/migraine, med, focus, budget, hydration, analytics, theme, export/starter)
//  32..56  : 24 declarative UiNode widget basis coordinates
//  56..64  : 8 structural canvas & capability progression coordinates
//  64..76  : 9 SwlAction + 3 SwlTrigger coordinates
//  76..84  : Record maturity & bundle versioning coordinates
//  84..96  : Theme polarity & chromaticity coordinates
//  96..128 : Distributed hashed character/word trigram + neural fusion manifold
// ---------------------------------------------------------------------------

// Domain channels (0..32)
const DOM_MIGRAINE: usize = 0;
const DOM_PAIN: usize = 1;
const DOM_SYMPTOM: usize = 2;
const DOM_TRIGGER: usize = 3;
const DOM_MEDICATION: usize = 4;
const DOM_DOSE: usize = 5;
const DOM_HEALTH_GEN: usize = 6;
const DOM_RECOVERY: usize = 7;
const DOM_POMODORO: usize = 8;
const DOM_FOCUS: usize = 9;
const DOM_TIMER: usize = 10;
const DOM_WORKFLOW: usize = 11;
const DOM_BUDGET: usize = 12;
const DOM_EXPENSE: usize = 13;
const DOM_SPENDING: usize = 14;
const DOM_FINANCE: usize = 15;
const DOM_HYDRATION: usize = 16;
const DOM_HABIT: usize = 17;
const DOM_STREAK: usize = 18;
const DOM_GOAL: usize = 19;
const DOM_TREND_CHART: usize = 20;
const DOM_BAR_CHART: usize = 21;
const DOM_SEARCH_FILTER: usize = 22;
const DOM_ORGANIZATION: usize = 23;
const DOM_DARK_VIOLET: usize = 24;
const DOM_CRISP_LIGHT: usize = 25;
const DOM_REMINDER: usize = 26;
const DOM_TIMESTAMP: usize = 27;
const DOM_EXPORT_CSV: usize = 28;
const DOM_EXPORT_JSON: usize = 29;
const DOM_ROLLBACK: usize = 30;
const DOM_STARTER_CANVAS: usize = 31;

// Widget AST coordinates (32..56) — 1:1 with the 24 native UiNode variants
const WID_BASE: usize = 32;
const WID_METRIC: usize = 37;
const WID_LINE_CHART: usize = 38;
const WID_FORM: usize = 41;
const WID_TOGGLE: usize = 43;
const WID_TIMER: usize = 45;
const WID_TAB_GROUP: usize = 47;
const WID_SLIDER: usize = 48;
const WID_PROGRESS_BAR: usize = 49;
const WID_BAR_CHART: usize = 50;
const WID_CHECKLIST: usize = 51;
const WID_NUMBER_INPUT: usize = 52;
const WID_SEGMENTED: usize = 53;
const WID_DATE_PICKER: usize = 54;
const WID_SEARCH_BAR: usize = 55;

// Structural canvas state coordinates (56..64)
const CTX_HAS_ACTIVE_APP: usize = 56;
const CTX_EMPTY_CANVAS: usize = 57;
const CTX_HAS_INPUT_CAPTURE: usize = 58;
const CTX_HAS_VISUAL_CHART: usize = 59;
const CTX_HAS_CHECKLIST_OR_TOGGLE: usize = 60;
const CTX_HAS_TIMER_WIDGET: usize = 61;
const CTX_HAS_NAV_OR_FILTER: usize = 62;
const CTX_READY_FOR_ENHANCE: usize = 63;

// Action & trigger coordinates (64..76)
const ACT_BASE: usize = 64;
const ACT_APPEND: usize = 64;
const ACT_TOGGLE_FIELD: usize = 67;
const ACT_COMPUTE_SUMMARY: usize = 70;
const ACT_SPEAK_TEXT: usize = 71;
const ACT_EXPORT_LOCAL: usize = 72;
const TRG_DAILY_REMINDER: usize = 75;

// Record maturity coordinates (76..84)
const REC_ZERO: usize = 76;
const REC_FEW: usize = 77;
const REC_MODERATE: usize = 78;
const REC_MANY: usize = 79;
const REC_EXPORT_READY: usize = 80;
const REC_FILTER_READY: usize = 81;
const REC_TREND_READY: usize = 82;
const REC_ROLLBACK_READY: usize = 83;

// Theme coordinates (84..96)
const THM_IS_DARK: usize = 84;
const THM_IS_VIOLET: usize = 85;
const THM_IS_LIGHT: usize = 86;
const THM_IS_TEAL: usize = 87;
const THM_IS_WARM: usize = 88;
const THM_UNSET: usize = 89;
const THM_R_NORM: usize = 90;
const THM_G_NORM: usize = 91;
const THM_B_NORM: usize = 92;
const THM_LUMA: usize = 93;
const THM_WANTS_DARK: usize = 94;
const THM_WANTS_LIGHT: usize = 95;

// Distributed lexical/neural coordinates (96..128)
const LEX_START: usize = 96;

/// Theme polarity classification used for chromatic novelty suppression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePolarity {
    /// Deep dark violet / nocturnal theme family (e.g., `#6D28D9`, `#4C1D95`).
    DarkViolet,
    /// Crisp daylight / bright sky-teal theme family (e.g., `#0284C7`, `#F8FAFC`).
    CrispLight,
    /// Other custom accent color.
    Neutral,
}

/// A single prosody-annotated spoken clause for low-latency on-device TTS playback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpokenClause {
    /// Clean spoken clause text with natural trailing punctuation preserved.
    pub text: String,
    /// Relative vocal pitch multiplier (`1.04` warm opening, `0.98` calm confirmation).
    pub pitch_multiplier: f32,
    /// Relative speaking rate multiplier (`1.03` responsive opening, `0.97` grounded closing).
    pub rate_multiplier: f32,
    /// Natural breath pause in milliseconds inserted after this clause (`60..=140` inter-clause, `0` on final).
    pub pause_after_ms: u32,
    /// Opening Preston Blair viseme hint matching iOS `PhiViseme` (`rest`, `mbp`, `fv`, `lTh`, `wq`, `ai`, `e`, `o`, `u`, `etc`).
    pub viseme_hint: String,
}

/// Complete low-latency conversational voice playback plan segmented into natural breath clauses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NaturalVoicePlan {
    /// Full unsplit spoken confirmation or acknowledgment.
    pub full_text: String,
    /// Ordered prosody-modulated breath clauses ready for incremental streaming TTS.
    pub clauses: Vec<SpokenClause>,
    /// Estimated total playback duration across all clauses and pauses in milliseconds.
    pub estimated_total_ms: u32,
    /// Measured wall-clock microseconds spent planning the first spoken clause.
    pub planning_latency_us: u64,
}

/// Single next-step Micro-App chip predicted by [`JepaNextStepPredictor`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JepaNextStepSuggestion {
    /// Stable target identifier (e.g., `"add_trend_line_chart"`).
    pub id: String,
    /// Concise 1-tap chip label rendered inside the mobile voice sheet.
    pub chip_label: String,
    /// Ready-to-dispatch natural voice instruction when the user taps the chip.
    pub voice_prompt: String,
    /// Human-readable explanation of why JEPA ranked this next step highly.
    pub rationale: String,
    /// Calibrated confidence score in `(0.0, 1.0)`, strictly monotonic with lower JEPA energy.
    pub confidence: f32,
    /// JEPA cosine energy `1.0 - dot(z_hat, z_tgt)` (lower is better; `0.0` = exact latent match).
    pub energy_score: f32,
}

/// Complete honest telemetry and next-step output returned by [`JepaNextStepPredictor::predict`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JepaPredictionReport {
    /// Ranked top next-step suggestions (typically 3–4 non-redundant chips).
    pub suggestions: Vec<JepaNextStepSuggestion>,
    /// Immediate prosody-planned conversational acknowledgment ready for `< 250 ms` TTFA TTS.
    pub speculative_voice_ack: NaturalVoicePlan,
    /// Measured wall-clock encoder + predictor + energy scoring latency in microseconds.
    pub encoder_latency_us: u64,
    /// Autoregressive decode tokens generated (strictly `0` — honest encoder-only JEPA).
    pub generated_tokens: usize,
    /// Exact measured byte size of all JEPA encoder, predictor, and target-bank weight tensors.
    pub model_footprint_bytes: usize,
    /// Whether an external neural hidden state (`h_neural`) was fused into `z_ctx`.
    pub neural_fusion_used: bool,
    /// Latent space dimensionality (`128`).
    pub latent_dim: usize,
    /// Honest execution posture tag (`"deterministic_prior_only"` — `AGENTS.md` Rule 3; heuristic `SplitMix64`/lexical prior, never impersonates trained neural weights).
    #[serde(default = "default_jepa_execution_posture")]
    pub execution_posture: String,
    /// Whether learned/trained neural checkpoint weights are loaded (`false` unconditionally for deterministic priors).
    #[serde(default)]
    pub learned_weights_loaded: bool,
}

impl JepaPredictionReport {
    /// Serialize this prediction report to JSON, preserving `"execution_posture": "deterministic_prior_only"`
    /// and `"learned_weights_loaded": false`.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

/// Structured context snapshot passed to [`JepaContextEncoder::encode`] and [`JepaNextStepPredictor::predict`].
#[derive(Debug, Clone, Copy)]
pub struct JepaContextInput<'a> {
    /// Latest user voice transcript (may be empty when opening the voice sheet).
    pub user_transcript: &'a str,
    /// Declarative `UiNode` widget kinds already present in the active Micro-App (empty on blank canvas).
    pub existing_widget_kinds: &'a [&'a str],
    /// Declarative `SwlAction` / `SwlTrigger` kinds already present in the active Micro-App.
    pub existing_action_kinds: &'a [&'a str],
    /// Number of encrypted private records stored in the active Micro-App's vault.
    pub record_count: usize,
    /// Optional active `#RRGGBB` accent hex color of the current Micro-App.
    pub active_theme_hex: Option<&'a str>,
    /// Optional resident neural encoder/early-layer hidden state (`h_neural ∈ R^640` from FunctionGemma-270M).
    pub neural_hidden_state: Option<&'a [f32]>,
}

/// Static specification of one composable mobile Micro-App target in the 24-entry JEPA bank.
#[derive(Debug, Clone, Copy)]
struct TargetSpec {
    id: &'static str,
    chip_label: &'static str,
    voice_prompt: &'static str,
    rationale: &'static str,
    lexical_seed: &'static str,
    is_starter: bool,
    requires_active_app: bool,
    min_records_hint: usize,
    primary_domains: &'static [(usize, f32)],
    target_widgets: &'static [(usize, f32)],
    target_actions: &'static [(usize, f32)],
    suppressed_by_widgets: &'static [&'static str],
    suppressed_by_actions: &'static [&'static str],
    suppressed_by_theme: Option<ThemePolarity>,
    theme_channel: Option<usize>,
}

/// Compact quantized-friendly Latent Context Encoder (`d = 128`).
///
/// Combines:
/// - `w_text_q8`: `[192 × 128]` int8 matrix projecting hashed character/word trigrams
///   and semantic concept channels into `R^128`.
/// - `w_ast_q8`: `[48 × 128]` int8 matrix projecting declarative widget AST, actions,
///   triggers, record maturity, and theme chromaticity into `R^128`.
/// - `w_neural_q4`: `[640 × 128]` packed 4-bit signed matrix linearly projecting a
///   resident FunctionGemma-270M hidden vector `h_neural ∈ R^640` into `R^128` with
///   zero autoregressive decode steps.
#[derive(Debug, Clone)]
pub struct JepaContextEncoder {
    w_text_q8: Box<[[i8; JEPA_LATENT_DIM]; TEXT_FEATURE_ROWS]>,
    w_text_scales: Box<[f32; TEXT_FEATURE_ROWS]>,
    w_ast_q8: Box<[[i8; JEPA_LATENT_DIM]; AST_FEATURE_ROWS]>,
    w_ast_scales: Box<[f32; AST_FEATURE_ROWS]>,
    w_neural_q4: Box<[[u8; JEPA_LATENT_DIM / 2]; JEPA_NEURAL_HIDDEN_DIM]>,
    w_neural_scales: Box<[f32; JEPA_LATENT_DIM]>,
}

/// Encoder-Only JEPA Next-Step Predictor (`0` decode tokens, `< 100 µs` release, `< 128 KB`).
#[derive(Debug, Clone)]
pub struct JepaNextStepPredictor {
    encoder: JepaContextEncoder,
    w_pred_q8: Box<[[i8; JEPA_LATENT_DIM]; JEPA_LATENT_DIM]>,
    w_pred_scales: Box<[f32; JEPA_LATENT_DIM]>,
    target_embeddings: Box<[[f32; JEPA_LATENT_DIM]; JEPA_TARGET_BANK_SIZE]>,
    footprint_bytes: usize,
}

static GLOBAL_JEPA_PREDICTOR: Lazy<JepaNextStepPredictor> = Lazy::new(JepaNextStepPredictor::new);

/// All 24 composable mobile Micro-App next-step targets pre-encoded into the JEPA latent bank.
const TARGET_SPECS: [TargetSpec; JEPA_TARGET_BANK_SIZE] = [
    // 1..4: Starter Micro-App archetypes (active on empty canvas)
    TargetSpec {
        id: "create_migraine_tracker",
        chip_label: "Migraine tracker",
        voice_prompt: "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart",
        rationale: "Start a private on-device migraine log with tactile pain slider and trigger insights.",
        lexical_seed: "migraine headache pain tracker slider trigger symptom health private",
        is_starter: true,
        requires_active_app: false,
        min_records_hint: 0,
        primary_domains: &[(DOM_MIGRAINE, 1.35), (DOM_PAIN, 1.0), (DOM_HEALTH_GEN, 0.8), (DOM_STARTER_CANVAS, 1.6)],
        target_widgets: &[(WID_SLIDER, 0.7), (WID_SEGMENTED, 0.6), (WID_LINE_CHART, 0.5)],
        target_actions: &[(ACT_APPEND, 0.6), (ACT_COMPUTE_SUMMARY, 0.4)],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "create_pomodoro_coach",
        chip_label: "Pomodoro focus coach",
        voice_prompt: "Become a Pomodoro focus coach with a 25 minute timer, session counter, and daily goal progress",
        rationale: "Launch an offline Pomodoro focus coach with countdown timer and streak progress.",
        lexical_seed: "pomodoro focus timer work sprint study productivity countdown session",
        is_starter: true,
        requires_active_app: false,
        min_records_hint: 0,
        primary_domains: &[(DOM_POMODORO, 1.35), (DOM_FOCUS, 1.0), (DOM_TIMER, 0.85), (DOM_STARTER_CANVAS, 1.55)],
        target_widgets: &[(WID_TIMER, 0.8), (WID_PROGRESS_BAR, 0.5), (WID_METRIC, 0.5)],
        target_actions: &[(ACT_APPEND, 0.5), (ACT_COMPUTE_SUMMARY, 0.5)],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "create_budget_tracker",
        chip_label: "Private budget tracker",
        voice_prompt: "Become a private budget and expense tracker with category breakdown bar chart",
        rationale: "Track expenses privately on-device with category totals and zero cloud sync.",
        lexical_seed: "budget expense spending money finance receipt tracker category chart",
        is_starter: true,
        requires_active_app: false,
        min_records_hint: 0,
        primary_domains: &[(DOM_BUDGET, 1.35), (DOM_EXPENSE, 1.0), (DOM_FINANCE, 0.85), (DOM_STARTER_CANVAS, 1.5)],
        target_widgets: &[(WID_NUMBER_INPUT, 0.7), (WID_BAR_CHART, 0.6), (WID_FORM, 0.5)],
        target_actions: &[(ACT_APPEND, 0.6), (ACT_COMPUTE_SUMMARY, 0.5)],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "create_hydration_habit",
        chip_label: "Hydration & habit streak",
        voice_prompt: "Become a daily hydration and habit streak tracker with goal progress bar",
        rationale: "Build a tactile daily water intake and habit streak tracker with live goal progress.",
        lexical_seed: "hydration water drink habit streak daily goal progress wellness",
        is_starter: true,
        requires_active_app: false,
        min_records_hint: 0,
        primary_domains: &[(DOM_HYDRATION, 1.35), (DOM_HABIT, 1.0), (DOM_STREAK, 0.85), (DOM_STARTER_CANVAS, 1.48)],
        target_widgets: &[(WID_PROGRESS_BAR, 0.8), (WID_METRIC, 0.6), (WID_TOGGLE, 0.5)],
        target_actions: &[(ACT_APPEND, 0.5), (ACT_COMPUTE_SUMMARY, 0.6)],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    // 5..9: Health / Migraine / Symptom composable upgrades
    TargetSpec {
        id: "add_pain_slider",
        chip_label: "Pain slider 1–10",
        voice_prompt: "Add a tactile pain severity slider from 1 to 10",
        rationale: "Capture symptom intensity cleanly with a 1-to-10 haptic slider.",
        lexical_seed: "pain severity intensity slider 1 to 10 migraine symptom rating",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_MIGRAINE, 1.15), (DOM_PAIN, 1.35), (DOM_SYMPTOM, 0.9)],
        target_widgets: &[(WID_SLIDER, 1.65)],
        target_actions: &[(ACT_APPEND, 0.4)],
        suppressed_by_widgets: &["Slider"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_trigger_picker",
        chip_label: "Trigger picker",
        voice_prompt: "Add a migraine trigger picker segmented control for stress, sleep, weather, and food",
        rationale: "Tag likely triggers in one tap to correlate flare-ups over time.",
        lexical_seed: "trigger picker segmented control stress sleep food aura migraine",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_MIGRAINE, 1.1), (DOM_TRIGGER, 1.35), (DOM_SYMPTOM, 0.85)],
        target_widgets: &[(WID_SEGMENTED, 1.65)],
        target_actions: &[(ACT_APPEND, 0.35)],
        suppressed_by_widgets: &["SegmentedControl"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_medication_checklist",
        chip_label: "Medication checklist",
        voice_prompt: "Add a daily medication and relief checklist",
        rationale: "Track acute relief and preventive doses alongside symptom logs.",
        lexical_seed: "medication checklist pill dose relief sumatriptan migraine health daily",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_MIGRAINE, 1.2), (DOM_MEDICATION, 1.45), (DOM_DOSE, 1.0), (DOM_HEALTH_GEN, 0.9)],
        target_widgets: &[(WID_CHECKLIST, 1.55)],
        target_actions: &[(ACT_TOGGLE_FIELD, 0.7)],
        suppressed_by_widgets: &["Checklist"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_trend_line_chart",
        chip_label: "7-day trend chart",
        voice_prompt: "Add a 7-day trend line chart to visualize recent patterns",
        rationale: "Visualize severity, hydration, or focus trajectories across the past 7 days.",
        lexical_seed: "7 day trend line chart graph pattern history migraine health habit analytics",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_TREND_CHART, 1.45), (DOM_MIGRAINE, 1.15), (DOM_HEALTH_GEN, 0.85), (DOM_HYDRATION, 0.6)],
        target_widgets: &[(WID_LINE_CHART, 1.6)],
        target_actions: &[(ACT_COMPUTE_SUMMARY, 0.45)],
        suppressed_by_widgets: &["LineChart"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_symptom_date_picker",
        chip_label: "Episode timestamp",
        voice_prompt: "Add a date and time picker for logging exact episode timestamps",
        rationale: "Record exact onset dates and times for accurate clinical timelines.",
        lexical_seed: "date time picker timestamp onset calendar log history",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_TIMESTAMP, 1.35), (DOM_SYMPTOM, 0.75), (DOM_MIGRAINE, 0.65)],
        target_widgets: &[(WID_DATE_PICKER, 1.6)],
        target_actions: &[(ACT_APPEND, 0.3)],
        suppressed_by_widgets: &["DatePicker"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    // 10..12: Focus / Pomodoro / Rest / Goal widgets
    TargetSpec {
        id: "add_pomodoro_timer",
        chip_label: "25-min focus timer",
        voice_prompt: "Add a 25 minute Pomodoro countdown focus timer",
        rationale: "Add structured 25-minute deep-work intervals with automatic session logging.",
        lexical_seed: "25 minute pomodoro focus countdown timer sprint work interval",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_POMODORO, 1.3), (DOM_FOCUS, 1.25), (DOM_TIMER, 1.35)],
        target_widgets: &[(WID_TIMER, 1.65)],
        target_actions: &[(ACT_SPEAK_TEXT, 0.4)],
        suppressed_by_widgets: &["Timer"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_rest_break_timer",
        chip_label: "15-min rest timer",
        voice_prompt: "Add a 15 minute quiet recovery rest timer",
        rationale: "Time dark-room recovery breaks or short Pomodoro rests locally.",
        lexical_seed: "15 minute rest break recovery quiet timer dark room pause",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_RECOVERY, 1.35), (DOM_TIMER, 0.9), (DOM_MIGRAINE, 0.55)],
        target_widgets: &[(WID_TIMER, 1.55)],
        target_actions: &[(ACT_SPEAK_TEXT, 0.45)],
        suppressed_by_widgets: &["Timer"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_goal_progress_bar",
        chip_label: "Daily goal progress",
        voice_prompt: "Add a daily goal progress bar with live percentage completion",
        rationale: "Show instant visual progress toward your daily focus, budget, or hydration goal.",
        lexical_seed: "daily goal progress bar completion target cap hydration focus budget",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_GOAL, 1.4), (DOM_POMODORO, 1.15), (DOM_HYDRATION, 1.15), (DOM_BUDGET, 1.1)],
        target_widgets: &[(WID_PROGRESS_BAR, 1.6)],
        target_actions: &[(ACT_COMPUTE_SUMMARY, 0.55)],
        suppressed_by_widgets: &["ProgressBar"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    // 13..16: Budget / Expense / Habit / Streak widgets
    TargetSpec {
        id: "add_expense_bar_chart",
        chip_label: "Category expense chart",
        voice_prompt: "Add a category breakdown bar chart for spending",
        rationale: "Compare spending or session volume across categories at a glance.",
        lexical_seed: "category expense spending bar chart breakdown budget finance totals",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_BAR_CHART, 1.45), (DOM_BUDGET, 1.3), (DOM_EXPENSE, 1.25), (DOM_SPENDING, 1.0)],
        target_widgets: &[(WID_BAR_CHART, 1.65)],
        target_actions: &[(ACT_COMPUTE_SUMMARY, 0.5)],
        suppressed_by_widgets: &["BarChart"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_budget_number_input",
        chip_label: "Amount stepper",
        voice_prompt: "Add a numeric amount input with budget range guardrail",
        rationale: "Enter exact amounts quickly with validated numeric guardrails.",
        lexical_seed: "amount numeric number input stepper price budget expense cost",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_BUDGET, 1.15), (DOM_EXPENSE, 1.1), (DOM_FINANCE, 1.0)],
        target_widgets: &[(WID_NUMBER_INPUT, 1.65)],
        target_actions: &[(ACT_APPEND, 0.4)],
        suppressed_by_widgets: &["NumberInput"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_habit_streak_metric",
        chip_label: "Streak KPI badge",
        voice_prompt: "Add a daily streak metric card to highlight consecutive completed days",
        rationale: "Reinforce momentum with a live streak KPI computed strictly on-device.",
        lexical_seed: "streak kpi metric badge consecutive days focus habit hydration score",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_STREAK, 1.45), (DOM_HABIT, 1.2), (DOM_POMODORO, 1.15), (DOM_HYDRATION, 1.1)],
        target_widgets: &[(WID_METRIC, 1.6)],
        target_actions: &[(ACT_COMPUTE_SUMMARY, 0.65)],
        suppressed_by_widgets: &["Metric"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_completion_toggle",
        chip_label: "Daily done switch",
        voice_prompt: "Add a quick daily completed toggle switch",
        rationale: "Flip a single tactile switch to mark today's check-in complete.",
        lexical_seed: "daily done completed toggle switch check in habit medication",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_HABIT, 1.25), (DOM_HYDRATION, 0.9), (DOM_MEDICATION, 0.75)],
        target_widgets: &[(WID_TOGGLE, 1.6)],
        target_actions: &[(ACT_TOGGLE_FIELD, 0.55)],
        suppressed_by_widgets: &["Toggle"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    // 17..19: Search / Organization / Local Reminders
    TargetSpec {
        id: "add_search_filter",
        chip_label: "Search & filter log",
        voice_prompt: "Add a live search bar to filter saved entries locally",
        rationale: "Filter merchants, triggers, or past notes instantaneously inside your encrypted vault.",
        lexical_seed: "search filter find query saved entries log history merchant trigger",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 3,
        primary_domains: &[(DOM_SEARCH_FILTER, 1.45), (DOM_BUDGET, 0.95), (DOM_EXPENSE, 0.8)],
        target_widgets: &[(WID_SEARCH_BAR, 1.6)],
        target_actions: &[],
        suppressed_by_widgets: &["SearchBar"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_tabbed_overview",
        chip_label: "Summary & log tabs",
        voice_prompt: "Organize summary charts and entry history into a clean two-tab layout",
        rationale: "Keep input controls uncluttered by splitting charts and history into native tabs.",
        lexical_seed: "tab group layout organize summary history view clean navigation",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 2,
        primary_domains: &[(DOM_ORGANIZATION, 1.35), (DOM_WORKFLOW, 0.7)],
        target_widgets: &[(WID_TAB_GROUP, 1.6)],
        target_actions: &[],
        suppressed_by_widgets: &["TabGroup"],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "add_daily_reminder",
        chip_label: "Daily local reminder",
        voice_prompt: "Add an on-device daily reminder trigger at 8 PM",
        rationale: "Schedule a private local notification check-in with zero push servers.",
        lexical_seed: "daily reminder local notification alarm schedule evening check in",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_REMINDER, 1.4), (DOM_POMODORO, 0.9), (DOM_HYDRATION, 0.95), (DOM_HABIT, 0.9)],
        target_widgets: &[],
        target_actions: &[(TRG_DAILY_REMINDER, 1.65)],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &["DailyReminder"],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    // 20..21: Theme Morphs (Dark Violet & Crisp Daylight)
    TargetSpec {
        id: "morph_theme_dark_violet",
        chip_label: "Dark violet theme",
        voice_prompt: "Switch the theme to calm dark violet (#6D28D9)",
        rationale: "Reduce glare with a calm low-light dark violet palette suited for sensitive eyes.",
        lexical_seed: "dark violet purple night calm theme glare migraine focus aesthetic",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_DARK_VIOLET, 1.5), (DOM_MIGRAINE, 1.05), (DOM_FOCUS, 0.7)],
        target_widgets: &[],
        target_actions: &[],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &[],
        suppressed_by_theme: Some(ThemePolarity::DarkViolet),
        theme_channel: Some(THM_WANTS_DARK),
    },
    TargetSpec {
        id: "morph_theme_crisp_light",
        chip_label: "Crisp daylight theme",
        voice_prompt: "Switch the theme to crisp daylight teal (#0284C7)",
        rationale: "Refresh the workspace with a high-contrast daylight teal palette.",
        lexical_seed: "crisp light daylight bright teal blue theme refresh clean",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_CRISP_LIGHT, 1.5), (DOM_POMODORO, 0.8), (DOM_BUDGET, 0.75), (DOM_HYDRATION, 0.75)],
        target_widgets: &[],
        target_actions: &[],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &[],
        suppressed_by_theme: Some(ThemePolarity::CrispLight),
        theme_channel: Some(THM_WANTS_LIGHT),
    },
    // 22..24: Local Encrypted Export & Atomic Version Rollback
    TargetSpec {
        id: "export_encrypted_csv",
        chip_label: "Export encrypted CSV",
        voice_prompt: "Add encrypted local CSV export so I can share a clean report from Files",
        rationale: "Export your vault records locally as CSV for doctors or spreadsheets with zero cloud upload.",
        lexical_seed: "export encrypted csv spreadsheet report local files private doctor share",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 0,
        primary_domains: &[(DOM_EXPORT_CSV, 1.5), (DOM_BUDGET, 0.95), (DOM_MIGRAINE, 0.95)],
        target_widgets: &[],
        target_actions: &[(ACT_EXPORT_LOCAL, 1.55)],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &["ExportLocalFile"],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "export_encrypted_json",
        chip_label: "Export JSON backup",
        voice_prompt: "Export all local vault records to a private JSON backup file",
        rationale: "Create a structured offline JSON snapshot inside the local device sandbox.",
        lexical_seed: "export json backup snapshot local archive vault records",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 2,
        primary_domains: &[(DOM_EXPORT_JSON, 1.45), (DOM_FINANCE, 0.6)],
        target_widgets: &[],
        target_actions: &[(ACT_EXPORT_LOCAL, 1.4)],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &["ExportLocalFile"],
        suppressed_by_theme: None,
        theme_channel: None,
    },
    TargetSpec {
        id: "rollback_previous_version",
        chip_label: "Undo / rollback version",
        voice_prompt: "Roll back this Micro-App to the previous immutable snapshot",
        rationale: "Restore the prior verified app revision atomically while preserving encrypted records.",
        lexical_seed: "undo rollback revert restore previous snapshot version safety",
        is_starter: false,
        requires_active_app: true,
        min_records_hint: 1,
        primary_domains: &[(DOM_ROLLBACK, 1.5)],
        target_widgets: &[],
        target_actions: &[],
        suppressed_by_widgets: &[],
        suppressed_by_actions: &[],
        suppressed_by_theme: None,
        theme_channel: None,
    },
];

impl JepaContextEncoder {
    /// Construct the deterministic compact JEPA context encoder (`d = 128`).
    pub fn new() -> Self {
        let mut w_text_f = vec![[0.0f32; JEPA_LATENT_DIM]; TEXT_FEATURE_ROWS];
        let mut w_ast_f = vec![[0.0f32; JEPA_LATENT_DIM]; AST_FEATURE_ROWS];

        // 1. Lexical trigram/word hash buckets (0..160) -> distributed orthogonal-like
        //    Johnson-Lindenstrauss projections into dims 96..128 (with subtle spill).
        for (bucket, row) in w_text_f.iter_mut().enumerate().take(LEXICAL_HASH_BUCKETS) {
            let mut rng =
                SplitMix64::new(0x5E1F_AA7E_0001_u64 ^ (bucket as u64).wrapping_mul(0x9E37_79B9));
            let mut norm_sq = 0.0f32;
            for slot in row.iter_mut().take(JEPA_LATENT_DIM).skip(LEX_START) {
                let v = rng.next_signed_unit();
                *slot = v;
                norm_sq += v * v;
            }
            let inv = if norm_sq > 1e-12 {
                1.0 / norm_sq.sqrt()
            } else {
                0.0
            };
            for slot in row.iter_mut().skip(LEX_START) {
                *slot *= inv;
            }
        }

        // 2. Semantic concept channels (rows 160..192) -> clean 1:1 domain manifold (0..32)
        //    plus light domain-coupling projections.
        for concept in 0..32 {
            let row = &mut w_text_f[SEMANTIC_CONCEPT_START + concept];
            row[concept] = 1.0;
        }
        // Cross-domain affinity couplings inside W_text
        w_text_f[SEMANTIC_CONCEPT_START + DOM_MIGRAINE][DOM_PAIN] = 0.55;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_MIGRAINE][DOM_HEALTH_GEN] = 0.45;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_PAIN][DOM_MIGRAINE] = 0.50;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_POMODORO][DOM_FOCUS] = 0.60;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_POMODORO][DOM_TIMER] = 0.45;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_BUDGET][DOM_EXPENSE] = 0.65;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_BUDGET][DOM_FINANCE] = 0.50;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_EXPENSE][DOM_BUDGET] = 0.60;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_HYDRATION][DOM_HABIT] = 0.55;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_HYDRATION][DOM_GOAL] = 0.50;
        w_text_f[SEMANTIC_CONCEPT_START + DOM_HABIT][DOM_STREAK] = 0.55;

        // 3. Structured AST/Action/Record/Theme projections in W_ast (48 rows).
        //    Rows 0..24: UiNode widgets -> WID_BASE + i + soft domain signals.
        for w in 0..24 {
            w_ast_f[w][WID_BASE + w] = 1.0;
            w_ast_f[w][CTX_HAS_ACTIVE_APP] = 0.25;
        }
        // Widget -> macro capability & domain priors
        w_ast_f[WID_SLIDER - WID_BASE][CTX_HAS_INPUT_CAPTURE] = 0.55;
        w_ast_f[WID_SLIDER - WID_BASE][DOM_PAIN] = 0.40;
        w_ast_f[WID_SLIDER - WID_BASE][DOM_MIGRAINE] = 0.35;
        w_ast_f[WID_SEGMENTED - WID_BASE][CTX_HAS_INPUT_CAPTURE] = 0.55;
        w_ast_f[WID_SEGMENTED - WID_BASE][DOM_TRIGGER] = 0.35;
        w_ast_f[WID_FORM - WID_BASE][CTX_HAS_INPUT_CAPTURE] = 0.45;
        w_ast_f[WID_NUMBER_INPUT - WID_BASE][CTX_HAS_INPUT_CAPTURE] = 0.55;
        w_ast_f[WID_NUMBER_INPUT - WID_BASE][DOM_BUDGET] = 0.45;
        w_ast_f[WID_NUMBER_INPUT - WID_BASE][DOM_EXPENSE] = 0.40;
        w_ast_f[WID_TIMER - WID_BASE][CTX_HAS_TIMER_WIDGET] = 0.85;
        w_ast_f[WID_TIMER - WID_BASE][DOM_POMODORO] = 0.50;
        w_ast_f[WID_TIMER - WID_BASE][DOM_FOCUS] = 0.45;
        w_ast_f[WID_LINE_CHART - WID_BASE][CTX_HAS_VISUAL_CHART] = 0.80;
        w_ast_f[WID_BAR_CHART - WID_BASE][CTX_HAS_VISUAL_CHART] = 0.80;
        w_ast_f[WID_CHECKLIST - WID_BASE][CTX_HAS_CHECKLIST_OR_TOGGLE] = 0.80;
        w_ast_f[WID_TOGGLE - WID_BASE][CTX_HAS_CHECKLIST_OR_TOGGLE] = 0.65;
        w_ast_f[WID_PROGRESS_BAR - WID_BASE][DOM_GOAL] = 0.45;
        w_ast_f[WID_SEARCH_BAR - WID_BASE][CTX_HAS_NAV_OR_FILTER] = 0.80;
        w_ast_f[WID_TAB_GROUP - WID_BASE][CTX_HAS_NAV_OR_FILTER] = 0.80;

        //    Rows 24..36: 9 SwlActions + 3 SwlTriggers -> ACT_BASE + j
        for a in 0..12 {
            w_ast_f[24 + a][ACT_BASE + a] = 1.0;
        }

        //    Rows 36..48: Context/record/theme state slots
        w_ast_f[36][CTX_EMPTY_CANVAS] = 1.25;
        w_ast_f[36][DOM_STARTER_CANVAS] = 0.90;
        w_ast_f[37][CTX_HAS_ACTIVE_APP] = 1.0;
        w_ast_f[37][CTX_READY_FOR_ENHANCE] = 0.85;
        w_ast_f[38][REC_ZERO] = 0.70;
        w_ast_f[39][REC_FEW] = 0.85;
        w_ast_f[39][REC_TREND_READY] = 0.60;
        w_ast_f[39][REC_EXPORT_READY] = 0.55;
        w_ast_f[40][REC_MODERATE] = 0.95;
        w_ast_f[40][REC_TREND_READY] = 0.85;
        w_ast_f[40][REC_FILTER_READY] = 0.80;
        w_ast_f[40][REC_EXPORT_READY] = 0.85;
        w_ast_f[41][REC_MANY] = 1.0;
        w_ast_f[41][REC_FILTER_READY] = 0.95;
        w_ast_f[41][REC_EXPORT_READY] = 0.95;
        w_ast_f[41][REC_ROLLBACK_READY] = 0.60;
        w_ast_f[42][THM_IS_DARK] = 1.0;
        w_ast_f[42][THM_IS_VIOLET] = 0.95;
        w_ast_f[43][THM_IS_LIGHT] = 1.0;
        w_ast_f[43][THM_IS_TEAL] = 0.90;
        w_ast_f[44][THM_IS_WARM] = 0.90;
        w_ast_f[45][THM_UNSET] = 0.80;
        w_ast_f[46][THM_R_NORM] = 0.60;
        w_ast_f[46][THM_G_NORM] = 0.60;
        w_ast_f[46][THM_B_NORM] = 0.60;
        w_ast_f[47][THM_LUMA] = 0.80;

        let (w_text_q8, w_text_scales) = quantize_rows_i8::<TEXT_FEATURE_ROWS>(&w_text_f);
        let (w_ast_q8, w_ast_scales) = quantize_rows_i8::<AST_FEATURE_ROWS>(&w_ast_f);

        // 4. Packed 4-bit linear projection W_neural (640 -> 128) for FunctionGemma-270M hidden fusion.
        let (w_neural_q4, w_neural_scales) = build_packed_q4_neural_projection();

        Self {
            w_text_q8,
            w_text_scales,
            w_ast_q8,
            w_ast_scales,
            w_neural_q4,
            w_neural_scales,
        }
    }

    /// Exact measured weight tensor footprint of the context encoder in bytes.
    pub fn weight_footprint_bytes(&self) -> usize {
        size_of_val(self.w_text_q8.as_ref())
            + size_of_val(self.w_text_scales.as_ref())
            + size_of_val(self.w_ast_q8.as_ref())
            + size_of_val(self.w_ast_scales.as_ref())
            + size_of_val(self.w_neural_q4.as_ref())
            + size_of_val(self.w_neural_scales.as_ref())
    }

    /// Run a single deterministic encoder forward pass producing an L2-normalized
    /// latent context vector `z_ctx ∈ S^127` with zero decode steps.
    pub fn encode(&self, input: &JepaContextInput<'_>) -> [f32; JEPA_LATENT_DIM] {
        let mut accum = [0.0f32; JEPA_LATENT_DIM];

        // 1. Encode user transcript via hashed character/word trigrams + semantic concept stems.
        self.accumulate_text_features(input.user_transcript, 1.0, &mut accum);

        // 2. Encode widget AST, action/trigger kinds, record count, and active theme hex.
        self.accumulate_ast_features(
            input.existing_widget_kinds,
            input.existing_action_kinds,
            input.record_count,
            input.active_theme_hex,
            &mut accum,
        );

        // 3. Optional fusion with resident FunctionGemma-270M hidden vector (h_neural ∈ R^640).
        if let Some(h_neural) = input.neural_hidden_state {
            if let Some(z_neural) = self.project_neural_hidden_state(h_neural) {
                // Blend smoothly: preserve structural AST/domain geometry while fusing neural semantics.
                for (dim, (dst, &n_val)) in accum.iter_mut().zip(z_neural.iter()).enumerate() {
                    let gain = if dim >= LEX_START { 0.45 } else { 0.18 };
                    *dst += gain * n_val;
                }
            }
        }

        l2_normalize_in_place(&mut accum);
        accum
    }

    /// Project an optional resident FunctionGemma-270M hidden state (`h_neural ∈ R^640`)
    /// through packed signed 4-bit weights `W_neural` into an L2-normalized vector in `R^128`.
    pub fn project_neural_hidden_state(&self, h_neural: &[f32]) -> Option<[f32; JEPA_LATENT_DIM]> {
        if h_neural.is_empty() {
            return None;
        }
        let rows = h_neural.len().min(JEPA_NEURAL_HIDDEN_DIM);
        let mut out = [0.0f32; JEPA_LATENT_DIM];
        let mut any_finite = false;

        for (row_idx, &h_val) in h_neural.iter().take(rows).enumerate() {
            if !h_val.is_finite() || h_val.abs() < 1e-7 {
                continue;
            }
            any_finite = true;
            let packed = &self.w_neural_q4[row_idx];
            for (byte_idx, &byte) in packed.iter().enumerate() {
                let lo = unpack_i4(byte & 0x0F) as f32;
                let hi = unpack_i4(byte >> 4) as f32;
                let col = byte_idx * 2;
                out[col] += h_val * lo;
                out[col + 1] += h_val * hi;
            }
        }
        if !any_finite {
            return None;
        }
        for (dst, &scale) in out.iter_mut().zip(self.w_neural_scales.iter()) {
            *dst *= scale;
        }
        l2_normalize_in_place(&mut out);
        Some(out)
    }

    fn accumulate_text_features(
        &self,
        transcript: &str,
        weight: f32,
        accum: &mut [f32; JEPA_LATENT_DIM],
    ) {
        let lower = transcript.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return;
        }

        // 1. Hashed character trigrams + word unigrams into rows 0..160.
        let bytes = lower.as_bytes();
        let mut bucket_counts = [0.0f32; LEXICAL_HASH_BUCKETS];
        let mut total_hits = 0.0f32;

        if bytes.len() >= 3 {
            for win in bytes.windows(3) {
                let b = (fnv1a_hash(win) as usize) % LEXICAL_HASH_BUCKETS;
                bucket_counts[b] += 1.0;
                total_hits += 1.0;
            }
        }
        for token in lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| t.len() >= 2)
        {
            let b = (fnv1a_hash(token.as_bytes()).wrapping_mul(0x9E37_79B9) as usize)
                % LEXICAL_HASH_BUCKETS;
            bucket_counts[b] += 2.25;
            total_hits += 2.25;
        }

        if total_hits > 0.0 {
            let norm = (weight * 0.55) / total_hits.sqrt();
            for (bucket, &cnt) in bucket_counts.iter().enumerate() {
                if cnt > 0.0 {
                    add_scaled_i8_row(
                        &self.w_text_q8[bucket],
                        self.w_text_scales[bucket] * cnt * norm,
                        accum,
                    );
                }
            }
        }

        // 2. Semantic concept channel matches (rows 160..192).
        for &(concept_idx, stems, boost) in SEMANTIC_CONCEPT_LEXICON {
            let mut matched = 0.0f32;
            for &stem in stems {
                if lower.contains(stem) {
                    matched += 1.0;
                }
            }
            if matched > 0.0 {
                let row_idx = SEMANTIC_CONCEPT_START + concept_idx;
                let gain = weight * boost * (1.0 + 0.35 * (matched - 1.0).min(3.0));
                add_scaled_i8_row(
                    &self.w_text_q8[row_idx],
                    self.w_text_scales[row_idx] * gain,
                    accum,
                );
            }
        }
    }

    fn accumulate_ast_features(
        &self,
        existing_widget_kinds: &[&str],
        existing_action_kinds: &[&str],
        record_count: usize,
        active_theme_hex: Option<&str>,
        accum: &mut [f32; JEPA_LATENT_DIM],
    ) {
        let has_active_app = !existing_widget_kinds.is_empty()
            || !existing_action_kinds.is_empty()
            || record_count > 0
            || active_theme_hex.is_some();

        if !has_active_app {
            add_scaled_i8_row(&self.w_ast_q8[36], self.w_ast_scales[36] * 1.45, accum);
            return;
        }

        add_scaled_i8_row(&self.w_ast_q8[37], self.w_ast_scales[37] * 0.95, accum);

        for &kind in existing_widget_kinds {
            if let Some(w_idx) = widget_kind_to_row(kind) {
                add_scaled_i8_row(
                    &self.w_ast_q8[w_idx],
                    self.w_ast_scales[w_idx] * 0.85,
                    accum,
                );
            }
        }
        for &act in existing_action_kinds {
            if let Some(a_idx) = action_or_trigger_to_row(act) {
                add_scaled_i8_row(
                    &self.w_ast_q8[24 + a_idx],
                    self.w_ast_scales[24 + a_idx] * 0.85,
                    accum,
                );
            }
        }

        // Record maturity bucket
        let rec_row = match record_count {
            0 => 38,
            1..=3 => 39,
            4..=12 => 40,
            _ => 41,
        };
        add_scaled_i8_row(
            &self.w_ast_q8[rec_row],
            self.w_ast_scales[rec_row] * 0.95,
            accum,
        );

        // Theme chromaticity & polarity
        match active_theme_hex.and_then(parse_hex_rgb) {
            Some((r, g, b)) => {
                let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
                match classify_theme_polarity(r, g, b) {
                    ThemePolarity::DarkViolet => {
                        add_scaled_i8_row(&self.w_ast_q8[42], self.w_ast_scales[42] * 1.0, accum);
                    }
                    ThemePolarity::CrispLight => {
                        add_scaled_i8_row(&self.w_ast_q8[43], self.w_ast_scales[43] * 1.0, accum);
                    }
                    ThemePolarity::Neutral => {
                        add_scaled_i8_row(&self.w_ast_q8[44], self.w_ast_scales[44] * 0.8, accum);
                    }
                }
                accum[THM_R_NORM] += (r / 255.0) * 0.45;
                accum[THM_G_NORM] += (g / 255.0) * 0.45;
                accum[THM_B_NORM] += (b / 255.0) * 0.45;
                accum[THM_LUMA] += luma * 0.65;
            }
            None => {
                add_scaled_i8_row(&self.w_ast_q8[45], self.w_ast_scales[45] * 0.75, accum);
            }
        }
    }
}

impl Default for JepaContextEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl JepaNextStepPredictor {
    /// Access the process-wide cached JEPA predictor (initialized once, reused across calls).
    pub fn global() -> &'static Self {
        &GLOBAL_JEPA_PREDICTOR
    }

    /// Construct a fresh compact encoder-only JEPA next-step predictor and pre-encode all 24 targets.
    pub fn new() -> Self {
        let encoder = JepaContextEncoder::new();
        let (w_pred_q8, w_pred_scales) = build_predictor_transition_matrix();

        let mut target_embeddings = Box::new([[0.0f32; JEPA_LATENT_DIM]; JEPA_TARGET_BANK_SIZE]);
        for (idx, spec) in TARGET_SPECS.iter().enumerate() {
            let mut z_tgt = [0.0f32; JEPA_LATENT_DIM];
            encoder.accumulate_text_features(spec.lexical_seed, 0.75, &mut z_tgt);
            for &(d, w) in spec.primary_domains {
                z_tgt[d] += w;
            }
            for &(w_dim, w) in spec.target_widgets {
                z_tgt[w_dim] += w;
            }
            for &(a_dim, w) in spec.target_actions {
                z_tgt[a_dim] += w;
            }
            if let Some(t_ch) = spec.theme_channel {
                z_tgt[t_ch] += 1.35;
            }
            if spec.is_starter {
                z_tgt[CTX_EMPTY_CANVAS] += 1.65;
            } else {
                z_tgt[CTX_HAS_ACTIVE_APP] += 0.90;
                z_tgt[CTX_READY_FOR_ENHANCE] += 0.75;
            }
            l2_normalize_in_place(&mut z_tgt);
            target_embeddings[idx] = z_tgt;
        }

        let footprint_bytes = encoder.weight_footprint_bytes()
            + size_of_val(w_pred_q8.as_ref())
            + size_of_val(w_pred_scales.as_ref())
            + size_of_val(target_embeddings.as_ref());

        Self {
            encoder,
            w_pred_q8,
            w_pred_scales,
            target_embeddings,
            footprint_bytes,
        }
    }

    /// Exact measured byte footprint of all encoder, predictor, and target-bank weights (`< 128 KiB`).
    pub fn weight_footprint_bytes(&self) -> usize {
        self.footprint_bytes
    }

    /// Predict the top `top_k` non-redundant next-step Micro-App chips and immediate
    /// natural conversational voice acknowledgment in a single encoder-only pass (`0` decode tokens).
    pub fn predict(&self, input: &JepaContextInput<'_>, top_k: usize) -> JepaPredictionReport {
        let t0 = Instant::now();
        let clamped_k = top_k.clamp(1, JEPA_TARGET_BANK_SIZE);
        let neural_fusion_used = input
            .neural_hidden_state
            .is_some_and(|h| h.iter().any(|v| v.is_finite() && v.abs() >= 1e-7));

        // 1. Encode context z_ctx ∈ S^127.
        let z_ctx = self.encoder.encode(input);

        // 2. Latent JEPA forward transition: z_hat = z_ctx + W_pred · z_ctx - novelty_suppress(state).
        let mut z_hat = z_ctx;
        for (row_idx, &x) in z_ctx.iter().enumerate() {
            if x.abs() < 1e-6 {
                continue;
            }
            add_scaled_i8_row(
                &self.w_pred_q8[row_idx],
                self.w_pred_scales[row_idx] * x,
                &mut z_hat,
            );
        }

        // Novelty suppression in latent space: dampen coordinates already satisfied on screen.
        let existing_widgets: HashSet<String> = input
            .existing_widget_kinds
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
        let existing_actions: HashSet<String> = input
            .existing_action_kinds
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
        let active_polarity = input
            .active_theme_hex
            .and_then(parse_hex_rgb)
            .map(|(r, g, b)| classify_theme_polarity(r, g, b));

        for &kind in input.existing_widget_kinds {
            if let Some(w_idx) = widget_kind_to_row(kind) {
                z_hat[WID_BASE + w_idx] -= 1.15;
            }
        }
        for &act in input.existing_action_kinds {
            if let Some(a_idx) = action_or_trigger_to_row(act) {
                z_hat[ACT_BASE + a_idx] -= 1.15;
            }
        }
        match active_polarity {
            Some(ThemePolarity::DarkViolet) => {
                z_hat[THM_WANTS_DARK] -= 1.25;
                z_hat[THM_WANTS_LIGHT] += 0.45;
            }
            Some(ThemePolarity::CrispLight) => {
                z_hat[THM_WANTS_LIGHT] -= 1.25;
                z_hat[THM_WANTS_DARK] += 0.50;
            }
            _ => {
                if !existing_widgets.is_empty() {
                    z_hat[THM_WANTS_DARK] += 0.30;
                }
            }
        }
        l2_normalize_in_place(&mut z_hat);

        let has_active_app = !existing_widgets.is_empty()
            || !existing_actions.is_empty()
            || input.record_count > 0
            || input.active_theme_hex.is_some();

        // 3. Cosine energy scoring over all 24 pre-encoded targets (`energy = 1 - dot(z_hat, z_tgt)`).
        let mut scored: Vec<(usize, f32)> = Vec::with_capacity(JEPA_TARGET_BANK_SIZE);
        for (idx, spec) in TARGET_SPECS.iter().enumerate() {
            if has_active_app && spec.is_starter {
                continue;
            }
            if !has_active_app && spec.requires_active_app {
                continue;
            }
            if spec
                .suppressed_by_widgets
                .iter()
                .any(|w| existing_widgets.contains(&w.to_ascii_lowercase()))
            {
                continue;
            }
            if spec
                .suppressed_by_actions
                .iter()
                .any(|a| existing_actions.contains(&a.to_ascii_lowercase()))
            {
                continue;
            }
            if let (Some(sup_pol), Some(cur_pol)) = (spec.suppressed_by_theme, active_polarity) {
                if sup_pol == cur_pol {
                    continue;
                }
            }

            let cos_sim = dot_128(&z_hat, &self.target_embeddings[idx]).clamp(-1.0, 1.0);
            let mut energy = (1.0 - cos_sim).clamp(0.0, 2.0);

            // Mild structural readiness nudge for record-maturity targets (e.g., search/export after >=3 logs).
            if input.record_count < spec.min_records_hint {
                energy = (energy + 0.14).min(2.0);
            } else if spec.min_records_hint > 0 && input.record_count >= spec.min_records_hint {
                energy = (energy - 0.08).max(0.0);
            }
            scored.push((idx, energy));
        }

        scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

        let suggestions: Vec<JepaNextStepSuggestion> = scored
            .into_iter()
            .take(clamped_k)
            .map(|(idx, energy)| {
                let spec = TARGET_SPECS[idx];
                // Strictly monotonic calibrated confidence in (0.0, 1.0) from cosine energy.
                let confidence = (1.0 / (1.0 + (2.6 * (energy - 0.72)).exp())).clamp(0.05, 0.99);
                JepaNextStepSuggestion {
                    id: spec.id.to_string(),
                    chip_label: spec.chip_label.to_string(),
                    voice_prompt: spec.voice_prompt.to_string(),
                    rationale: spec.rationale.to_string(),
                    confidence,
                    energy_score: energy,
                }
            })
            .collect();

        let ack_text =
            build_speculative_voice_ack(input.user_transcript, suggestions.first(), has_active_app);
        let speculative_voice_ack = plan_natural_voice_clauses(&ack_text);
        let encoder_latency_us = t0.elapsed().as_micros() as u64;

        JepaPredictionReport {
            suggestions,
            speculative_voice_ack,
            encoder_latency_us,
            generated_tokens: 0,
            model_footprint_bytes: self.footprint_bytes,
            neural_fusion_used,
            latent_dim: JEPA_LATENT_DIM,
            execution_posture: JEPA_EXECUTION_POSTURE.to_string(),
            learned_weights_loaded: JEPA_LEARNED_WEIGHTS_LOADED,
        }
    }

    /// Convenience helper extracting widget/action kinds and theme directly from a [`MicroAppBundle`].
    pub fn predict_for_bundle(
        &self,
        user_transcript: &str,
        bundle: Option<&MicroAppBundle>,
        record_count: usize,
        neural_hidden_state: Option<&[f32]>,
        top_k: usize,
    ) -> JepaPredictionReport {
        let mut widgets: Vec<&'static str> = Vec::new();
        let mut actions: Vec<&'static str> = Vec::new();
        let mut theme_hex: Option<&str> = None;

        if let Some(b) = bundle {
            collect_ui_node_kinds(&b.ui_tree, &mut widgets);
            for act in &b.swl_workflow.actions {
                actions.push(swl_action_kind_name(act));
            }
            for trg in &b.swl_workflow.triggers {
                actions.push(swl_trigger_kind_name(trg));
            }
            theme_hex = b.accent_hex.as_deref();
        }

        self.predict(
            &JepaContextInput {
                user_transcript,
                existing_widget_kinds: &widgets,
                existing_action_kinds: &actions,
                record_count,
                active_theme_hex: theme_hex,
                neural_hidden_state,
            },
            top_k,
        )
    }
}

impl Default for JepaNextStepPredictor {
    fn default() -> Self {
        Self::new()
    }
}

/// Segment an arbitrary on-device spoken reply into natural breath-paced clauses with
/// conversational prosody (`1.04` warm opening pitch, `0.98` grounded closing pitch,
/// `60..=140 ms` inter-clause pauses, and Preston Blair opening viseme hints).
pub fn plan_natural_voice_clauses(text: &str) -> NaturalVoicePlan {
    let t0 = Instant::now();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return NaturalVoicePlan {
            full_text: String::new(),
            clauses: Vec::new(),
            estimated_total_ms: 0,
            planning_latency_us: t0.elapsed().as_micros() as u64,
        };
    }

    let mut raw_clauses: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in trimmed.chars() {
        current.push(ch);
        let boundary = matches!(ch, '.' | '!' | '?' | ';' | '—')
            || (ch == ',' && current.chars().count() >= 24);
        if boundary {
            let piece = current.trim();
            if !piece.is_empty() {
                raw_clauses.push(piece.to_string());
            }
            current.clear();
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        if let Some(last) = raw_clauses.last_mut() {
            if tail.chars().count() < 10 {
                last.push(' ');
                last.push_str(tail);
            } else {
                raw_clauses.push(tail.to_string());
            }
        } else {
            raw_clauses.push(tail.to_string());
        }
    }
    if raw_clauses.is_empty() {
        raw_clauses.push(trimmed.to_string());
    }

    let count = raw_clauses.len();
    let mut clauses = Vec::with_capacity(count);
    let mut estimated_total_ms: u32 = 0;

    for (idx, clause_text) in raw_clauses.into_iter().enumerate() {
        let is_first = idx == 0;
        let is_last = idx + 1 == count;
        let pitch_multiplier = if is_first {
            1.04
        } else if is_last {
            0.98
        } else {
            1.01
        };
        let rate_multiplier = if is_first {
            1.03
        } else if is_last {
            0.97
        } else {
            1.00
        };
        let pause_after_ms = if is_last {
            0
        } else if clause_text.ends_with(['.', '!', '?']) {
            125
        } else if clause_text.ends_with([';', '—']) {
            95
        } else {
            70
        };
        let word_count = clause_text.split_whitespace().count().max(1) as u32;
        let spoken_ms = ((word_count as f32 * 335.0) / rate_multiplier).round() as u32;
        estimated_total_ms = estimated_total_ms
            .saturating_add(spoken_ms)
            .saturating_add(pause_after_ms);

        let viseme_hint = leading_preston_blair_viseme(&clause_text).to_string();
        clauses.push(SpokenClause {
            text: clause_text,
            pitch_multiplier,
            rate_multiplier,
            pause_after_ms,
            viseme_hint,
        });
    }

    NaturalVoicePlan {
        full_text: trimmed.to_string(),
        clauses,
        estimated_total_ms,
        planning_latency_us: t0.elapsed().as_micros() as u64,
    }
}

fn build_speculative_voice_ack(
    transcript: &str,
    top_suggestion: Option<&JepaNextStepSuggestion>,
    has_active_app: bool,
) -> String {
    let lower = transcript.trim().to_ascii_lowercase();
    if lower.contains("theme")
        || lower.contains("dark")
        || lower.contains("violet")
        || lower.contains("light")
        || lower.contains("color")
    {
        return "Got it — restyling your app now, keeping every private record intact.".to_string();
    }
    if lower.contains("medication") || lower.contains("checklist") || lower.contains("pill") {
        return "On it — adding your interactive medication checklist locally.".to_string();
    }
    if lower.contains("migraine") || lower.contains("pain") || lower.contains("headache") {
        return "Got it — shaping your private migraine tracker right on-device.".to_string();
    }
    if lower.contains("pomodoro") || lower.contains("focus") || lower.contains("timer") {
        return "On it — building your offline focus timer right now.".to_string();
    }
    if lower.contains("budget") || lower.contains("expense") || lower.contains("spending") {
        return "Got it — setting up your encrypted expense tracker locally.".to_string();
    }
    if lower.contains("export") || lower.contains("csv") || lower.contains("json") {
        return "On it — preparing your private local file export.".to_string();
    }
    if !has_active_app {
        if let Some(top) = top_suggestion {
            return format!(
                "Ready whenever you are — try saying \"{}\" to morph this canvas.",
                top.chip_label
            );
        }
        return "Ready on-device — tell me what private app you want me to become.".to_string();
    }
    if let Some(top) = top_suggestion {
        return format!(
            "Got it — updating your app locally. Next up, I can add {}.",
            top.chip_label.to_ascii_lowercase()
        );
    }
    "On it — updating your private app on-device.".to_string()
}

fn leading_preston_blair_viseme(clause: &str) -> &'static str {
    let first_alpha = clause
        .chars()
        .find(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase());
    match first_alpha {
        Some('b' | 'm' | 'p') => "mbp",
        Some('f' | 'v') => "fv",
        Some('l') => "lTh",
        Some('w' | 'q') => "wq",
        Some('a') => "ai",
        Some('e' | 'i' | 'y') => "e",
        Some('o') => "o",
        Some('u') => "u",
        Some('a'..='z') => "etc",
        _ => "rest",
    }
}

// ---------------------------------------------------------------------------
// Semantic lexicon, AST helpers & deterministic quantized weight construction
// ---------------------------------------------------------------------------

const SEMANTIC_CONCEPT_LEXICON: &[(usize, &[&str], f32)] = &[
    (
        DOM_MIGRAINE,
        &["migraine", "headache", "aura", "throbbing", "cluster"],
        1.35,
    ),
    (
        DOM_PAIN,
        &["pain", "severity", "intensity", "ache", "flare", "hurt"],
        1.15,
    ),
    (
        DOM_SYMPTOM,
        &["symptom", "nausea", "photophobia", "episode", "log"],
        0.95,
    ),
    (
        DOM_TRIGGER,
        &["trigger", "stress", "weather", "caffeine", "sleep", "food"],
        1.15,
    ),
    (
        DOM_MEDICATION,
        &[
            "medication",
            "medicine",
            "pill",
            "triptan",
            "relief",
            "checklist",
        ],
        1.30,
    ),
    (
        DOM_DOSE,
        &["dose", "dosage", "mg", "tablet", "preventive", "acute"],
        1.05,
    ),
    (
        DOM_HEALTH_GEN,
        &["health", "doctor", "clinical", "wellness", "journal"],
        0.90,
    ),
    (
        DOM_RECOVERY,
        &["recovery", "rest", "quiet", "dark room", "break", "calm"],
        1.05,
    ),
    (
        DOM_POMODORO,
        &["pomodoro", "sprint", "deep work", "study"],
        1.35,
    ),
    (
        DOM_FOCUS,
        &["focus", "concentrate", "session", "flow", "work"],
        1.10,
    ),
    (
        DOM_TIMER,
        &["timer", "countdown", "minute", "clock", "alarm"],
        1.15,
    ),
    (
        DOM_WORKFLOW,
        &["tab", "organize", "workflow", "clean", "section"],
        0.90,
    ),
    (
        DOM_BUDGET,
        &["budget", "finance", "money", "monthly", "allowance"],
        1.35,
    ),
    (
        DOM_EXPENSE,
        &[
            "expense", "spend", "spending", "receipt", "purchase", "cost",
        ],
        1.25,
    ),
    (
        DOM_SPENDING,
        &["category", "groceries", "merchant", "bills", "breakdown"],
        1.05,
    ),
    (
        DOM_FINANCE,
        &["dollar", "euro", "cash", "total", "balance", "ledger"],
        0.95,
    ),
    (
        DOM_HYDRATION,
        &[
            "hydration",
            "water",
            "drink",
            "glass",
            "oz",
            "ml",
            "hydrate",
        ],
        1.35,
    ),
    (
        DOM_HABIT,
        &["habit", "routine", "daily", "check-in", "checkin", "done"],
        1.15,
    ),
    (
        DOM_STREAK,
        &["streak", "consecutive", "days in a row", "kpi", "score"],
        1.15,
    ),
    (
        DOM_GOAL,
        &["goal", "target", "progress", "cap", "milestone"],
        1.10,
    ),
    (
        DOM_TREND_CHART,
        &[
            "trend",
            "7-day",
            "7 day",
            "weekly",
            "line chart",
            "graph",
            "pattern",
        ],
        1.25,
    ),
    (
        DOM_BAR_CHART,
        &[
            "bar chart",
            "breakdown",
            "compare",
            "categories",
            "distribution",
        ],
        1.25,
    ),
    (
        DOM_SEARCH_FILTER,
        &["search", "filter", "find", "lookup", "query"],
        1.25,
    ),
    (
        DOM_ORGANIZATION,
        &["tabs", "overview", "history tab", "split view", "organize"],
        1.15,
    ),
    (
        DOM_DARK_VIOLET,
        &[
            "dark",
            "violet",
            "purple",
            "night",
            "nocturnal",
            "dim",
            "glare",
        ],
        1.35,
    ),
    (
        DOM_CRISP_LIGHT,
        &[
            "light",
            "daylight",
            "bright",
            "crisp",
            "teal",
            "clean theme",
        ],
        1.35,
    ),
    (
        DOM_REMINDER,
        &[
            "reminder",
            "notify",
            "notification",
            "8 pm",
            "schedule",
            "nudge",
        ],
        1.25,
    ),
    (
        DOM_TIMESTAMP,
        &["date", "time", "timestamp", "onset", "calendar", "when"],
        1.20,
    ),
    (
        DOM_EXPORT_CSV,
        &[
            "csv",
            "spreadsheet",
            "excel",
            "export",
            "doctor report",
            "share",
        ],
        1.30,
    ),
    (
        DOM_EXPORT_JSON,
        &["json", "backup", "archive", "snapshot"],
        1.25,
    ),
    (
        DOM_ROLLBACK,
        &["undo", "rollback", "revert", "previous version", "restore"],
        1.35,
    ),
    (
        DOM_STARTER_CANVAS,
        &["become", "create", "build", "new app", "start"],
        0.85,
    ),
];

fn widget_kind_to_row(kind: &str) -> Option<usize> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "vstack" => Some(0),
        "hstack" => Some(1),
        "card" => Some(2),
        "text" => Some(3),
        "markdown" => Some(4),
        "metric" => Some(5),
        "linechart" | "line_chart" => Some(6),
        "list" => Some(7),
        "table" => Some(8),
        "form" => Some(9),
        "textinput" | "text_input" => Some(10),
        "toggle" => Some(11),
        "button" => Some(12),
        "timer" => Some(13),
        "voicepromptbutton" | "voice_prompt_button" => Some(14),
        "tabgroup" | "tab_group" => Some(15),
        "slider" => Some(16),
        "progressbar" | "progress_bar" => Some(17),
        "barchart" | "bar_chart" => Some(18),
        "checklist" => Some(19),
        "numberinput" | "number_input" => Some(20),
        "segmentedcontrol" | "segmented_control" => Some(21),
        "datepicker" | "date_picker" => Some(22),
        "searchbar" | "search_bar" => Some(23),
        // Rows 0..24 in w_ast_q8 are fixed for the 24-row JEPA target bank (AST_FEATURE_ROWS = 48).
        "suggestionchips" | "suggestion_chips" | "kanbanboard" | "kanban_board"
        | "flashcarddeck" | "flashcard_deck" => None,
        _ => None,
    }
}

fn action_or_trigger_to_row(kind: &str) -> Option<usize> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "appendrecord" | "append_record" => Some(0),
        "updaterecord" | "update_record" => Some(1),
        "deleterecord" | "delete_record" => Some(2),
        "togglerecordfield" | "toggle_record_field" => Some(3),
        "incrementfield" | "increment_field" => Some(4),
        "setstatevalue" | "set_state_value" => Some(5),
        "computesummary" | "compute_summary" => Some(6),
        "speaktext" | "speak_text" => Some(7),
        "exportlocalfile" | "export_local_file" => Some(8),
        "voicephrase" | "voice_phrase" => Some(9),
        "buttontap" | "button_tap" => Some(10),
        "dailyreminder" | "daily_reminder" => Some(11),
        _ => None,
    }
}

fn collect_ui_node_kinds(node: &UiNode, out: &mut Vec<&'static str>) {
    match node {
        UiNode::VStack { children, .. } => {
            out.push("VStack");
            for c in children {
                collect_ui_node_kinds(c, out);
            }
        }
        UiNode::HStack { children, .. } => {
            out.push("HStack");
            for c in children {
                collect_ui_node_kinds(c, out);
            }
        }
        UiNode::Grid { children, .. } => {
            out.push("Grid");
            for c in children {
                collect_ui_node_kinds(c, out);
            }
        }
        UiNode::Card { children, .. } => {
            out.push("Card");
            for c in children {
                collect_ui_node_kinds(c, out);
            }
        }
        UiNode::Form { children, .. } => {
            out.push("Form");
            for c in children {
                collect_ui_node_kinds(c, out);
            }
        }
        UiNode::TabGroup { tabs, .. } => {
            out.push("TabGroup");
            for tab in tabs {
                collect_ui_node_kinds(&tab.content, out);
            }
        }
        UiNode::Text { .. } => out.push("Text"),
        UiNode::Markdown { .. } => out.push("Markdown"),
        UiNode::Metric { .. } => out.push("Metric"),
        UiNode::LineChart { .. } => out.push("LineChart"),
        UiNode::List { .. } => out.push("List"),
        UiNode::Table { .. } => out.push("Table"),
        UiNode::TextInput { .. } => out.push("TextInput"),
        UiNode::Toggle { .. } => out.push("Toggle"),
        UiNode::Button { .. } => out.push("Button"),
        UiNode::Timer { .. } => out.push("Timer"),
        UiNode::VoicePromptButton { .. } => out.push("VoicePromptButton"),
        UiNode::Slider { .. } => out.push("Slider"),
        UiNode::ProgressBar { .. } => out.push("ProgressBar"),
        UiNode::BarChart { .. } => out.push("BarChart"),
        UiNode::Checklist { .. } => out.push("Checklist"),
        UiNode::NumberInput { .. } => out.push("NumberInput"),
        UiNode::SegmentedControl { .. } => out.push("SegmentedControl"),
        UiNode::DatePicker { .. } => out.push("DatePicker"),
        UiNode::SearchBar { .. } => out.push("SearchBar"),
        UiNode::SuggestionChips { .. } => out.push("SuggestionChips"),
        UiNode::KanbanBoard { .. } => out.push("KanbanBoard"),
        UiNode::FlashcardDeck { .. } => out.push("FlashcardDeck"),
    }
}

fn swl_action_kind_name(act: &SwlAction) -> &'static str {
    match act {
        SwlAction::AppendRecord { .. } => "AppendRecord",
        SwlAction::UpdateRecord { .. } => "UpdateRecord",
        SwlAction::DeleteRecord { .. } => "DeleteRecord",
        SwlAction::ToggleRecordField { .. } => "ToggleRecordField",
        SwlAction::IncrementField { .. } => "IncrementField",
        SwlAction::SetStateValue { .. } => "SetStateValue",
        SwlAction::ComputeSummary { .. } => "ComputeSummary",
        SwlAction::SpeakText { .. } => "SpeakText",
        SwlAction::ExportLocalFile { .. } => "ExportLocalFile",
        SwlAction::InvokePeripheral { .. } => "InvokePeripheral",
    }
}

fn swl_trigger_kind_name(trg: &SwlTrigger) -> &'static str {
    match trg {
        SwlTrigger::VoicePhrase { .. } => "VoicePhrase",
        SwlTrigger::ButtonTap { .. } => "ButtonTap",
        SwlTrigger::DailyReminder { .. } => "DailyReminder",
    }
}

fn parse_hex_rgb(hex: &str) -> Option<(f32, f32, f32)> {
    let clean = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if clean.len() != 6 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()? as f32;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()? as f32;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()? as f32;
    Some((r, g, b))
}

fn classify_theme_polarity(r: f32, g: f32, b: f32) -> ThemePolarity {
    let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
    let is_violet = b > g + 35.0 && r > g * 0.85 && luma < 0.58;
    if is_violet || luma < 0.28 {
        ThemePolarity::DarkViolet
    } else if luma > 0.62 || (b > r + 40.0 && g > r + 25.0) {
        ThemePolarity::CrispLight
    } else {
        ThemePolarity::Neutral
    }
}

fn build_predictor_transition_matrix() -> (
    Box<[[i8; JEPA_LATENT_DIM]; JEPA_LATENT_DIM]>,
    Box<[f32; JEPA_LATENT_DIM]>,
) {
    let mut w = vec![[0.0f32; JEPA_LATENT_DIM]; JEPA_LATENT_DIM];

    // Migraine / pain app progression -> medication checklist, 7-day trend chart, dark violet, CSV export
    w[DOM_MIGRAINE][WID_CHECKLIST] = 0.85;
    w[DOM_MIGRAINE][WID_LINE_CHART] = 0.90;
    w[DOM_MIGRAINE][DOM_TREND_CHART] = 0.80;
    w[DOM_MIGRAINE][DOM_MEDICATION] = 0.85;
    w[DOM_MIGRAINE][DOM_DARK_VIOLET] = 0.65;
    w[DOM_MIGRAINE][THM_WANTS_DARK] = 0.65;
    w[DOM_MIGRAINE][DOM_EXPORT_CSV] = 0.50;
    w[DOM_PAIN][WID_LINE_CHART] = 0.70;
    w[DOM_PAIN][WID_CHECKLIST] = 0.65;

    // Pomodoro / focus progression -> daily goal progress bar, streak KPI badge, rest timer, daily reminder
    w[DOM_POMODORO][WID_PROGRESS_BAR] = 0.85;
    w[DOM_POMODORO][DOM_GOAL] = 0.80;
    w[DOM_POMODORO][WID_METRIC] = 0.80;
    w[DOM_POMODORO][DOM_STREAK] = 0.75;
    w[DOM_POMODORO][TRG_DAILY_REMINDER] = 0.65;
    w[DOM_POMODORO][DOM_REMINDER] = 0.60;
    w[DOM_FOCUS][WID_PROGRESS_BAR] = 0.75;
    w[DOM_FOCUS][DOM_STREAK] = 0.70;

    // Budget / expense progression -> category bar chart, search filter, CSV export, daily cap progress
    w[DOM_BUDGET][WID_BAR_CHART] = 0.90;
    w[DOM_BUDGET][DOM_BAR_CHART] = 0.85;
    w[DOM_BUDGET][WID_SEARCH_BAR] = 0.80;
    w[DOM_BUDGET][DOM_SEARCH_FILTER] = 0.75;
    w[DOM_BUDGET][DOM_EXPORT_CSV] = 0.75;
    w[DOM_BUDGET][ACT_EXPORT_LOCAL] = 0.70;
    w[DOM_EXPENSE][WID_BAR_CHART] = 0.85;
    w[DOM_EXPENSE][WID_SEARCH_BAR] = 0.75;

    // Hydration / habit progression -> daily goal progress, streak metric, daily reminder, toggle
    w[DOM_HYDRATION][WID_PROGRESS_BAR] = 0.85;
    w[DOM_HYDRATION][WID_METRIC] = 0.80;
    w[DOM_HYDRATION][DOM_STREAK] = 0.80;
    w[DOM_HYDRATION][TRG_DAILY_REMINDER] = 0.75;
    w[DOM_HABIT][WID_METRIC] = 0.75;
    w[DOM_HABIT][TRG_DAILY_REMINDER] = 0.75;

    // Structural progressions from existing widgets / record maturity
    w[CTX_HAS_INPUT_CAPTURE][WID_LINE_CHART] = 0.55;
    w[CTX_HAS_INPUT_CAPTURE][WID_CHECKLIST] = 0.50;
    w[CTX_HAS_INPUT_CAPTURE][ACT_EXPORT_LOCAL] = 0.45;
    w[CTX_HAS_TIMER_WIDGET][WID_PROGRESS_BAR] = 0.75;
    w[CTX_HAS_TIMER_WIDGET][WID_METRIC] = 0.70;
    w[CTX_HAS_TIMER_WIDGET][TRG_DAILY_REMINDER] = 0.65;
    w[REC_TREND_READY][WID_LINE_CHART] = 0.65;
    w[REC_TREND_READY][WID_BAR_CHART] = 0.60;
    w[REC_FILTER_READY][WID_SEARCH_BAR] = 0.85;
    w[REC_FILTER_READY][DOM_SEARCH_FILTER] = 0.80;
    w[REC_FILTER_READY][WID_TAB_GROUP] = 0.65;
    w[REC_EXPORT_READY][ACT_EXPORT_LOCAL] = 0.85;
    w[REC_EXPORT_READY][DOM_EXPORT_CSV] = 0.80;
    w[REC_ROLLBACK_READY][DOM_ROLLBACK] = 0.45;

    // Empty canvas -> starter archetypes
    w[CTX_EMPTY_CANVAS][DOM_STARTER_CANVAS] = 1.10;
    w[CTX_EMPTY_CANVAS][CTX_EMPTY_CANVAS] = 0.85;

    quantize_rows_i8::<JEPA_LATENT_DIM>(&w)
}

fn build_packed_q4_neural_projection() -> (
    Box<[[u8; JEPA_LATENT_DIM / 2]; JEPA_NEURAL_HIDDEN_DIM]>,
    Box<[f32; JEPA_LATENT_DIM]>,
) {
    let mut packed = Box::new([[0u8; JEPA_LATENT_DIM / 2]; JEPA_NEURAL_HIDDEN_DIM]);
    let mut scales = Box::new([0.0f32; JEPA_LATENT_DIM]);
    let mut rng = SplitMix64::new(0x5E1F_4E0A_270B_1280_u64);

    for row in packed.iter_mut() {
        for slot in row.iter_mut() {
            // Deterministic signed 4-bit projection weights in [-7, +7] (Johnson-Lindenstrauss).
            let lo = rng.next_i4_q();
            let hi = rng.next_i4_q();
            *slot = pack_i4(lo) | (pack_i4(hi) << 4);
        }
    }
    let col_scale = 1.0 / ((JEPA_NEURAL_HIDDEN_DIM as f32) * 16.0).sqrt();
    for s in scales.iter_mut() {
        *s = col_scale;
    }
    (packed, scales)
}

fn quantize_rows_i8<const ROWS: usize>(
    rows: &[[f32; JEPA_LATENT_DIM]],
) -> (Box<[[i8; JEPA_LATENT_DIM]; ROWS]>, Box<[f32; ROWS]>) {
    let mut q = Box::new([[0i8; JEPA_LATENT_DIM]; ROWS]);
    let mut scales = Box::new([0.0f32; ROWS]);
    for (r_idx, src) in rows.iter().take(ROWS).enumerate() {
        let max_abs = src.iter().fold(0.0f32, |acc, &v| acc.max(v.abs()));
        if max_abs < 1e-8 {
            continue;
        }
        let scale = max_abs / 127.0;
        let inv = 127.0 / max_abs;
        scales[r_idx] = scale;
        for (c_idx, &v) in src.iter().enumerate() {
            q[r_idx][c_idx] = (v * inv).round().clamp(-127.0, 127.0) as i8;
        }
    }
    (q, scales)
}

#[inline]
fn add_scaled_i8_row(row: &[i8; JEPA_LATENT_DIM], scale: f32, accum: &mut [f32; JEPA_LATENT_DIM]) {
    if scale.abs() < 1e-9 {
        return;
    }
    for (dst, &w) in accum.iter_mut().zip(row.iter()) {
        *dst += (w as f32) * scale;
    }
}

#[inline]
fn pack_i4(v: i8) -> u8 {
    (v.clamp(-8, 7) as u8) & 0x0F
}

#[inline]
fn unpack_i4(nibble: u8) -> i8 {
    let n = (nibble & 0x0F) as i8;
    if n >= 8 {
        n - 16
    } else {
        n
    }
}

#[inline]
fn dot_128(a: &[f32; JEPA_LATENT_DIM], b: &[f32; JEPA_LATENT_DIM]) -> f32 {
    let mut sum = 0.0f32;
    for i in 0..JEPA_LATENT_DIM {
        sum += a[i] * b[i];
    }
    sum
}

#[inline]
fn l2_normalize_in_place(v: &mut [f32; JEPA_LATENT_DIM]) {
    let norm_sq: f32 = v.iter().map(|&x| x * x).sum();
    if norm_sq > 1e-12 {
        let inv = 1.0 / norm_sq.sqrt();
        for x in v.iter_mut() {
            *x *= inv;
        }
    }
}

#[inline]
fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_signed_unit(&mut self) -> f32 {
        let u = (self.next_u64() >> 40) as f32 / ((1u32 << 24) as f32);
        u * 2.0 - 1.0
    }

    fn next_i4_q(&mut self) -> i8 {
        let bucket = (self.next_u64() % 15) as i8;
        bucket - 7
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jepa_weight_footprint_is_strictly_under_128_kib() {
        let predictor = JepaNextStepPredictor::new();
        let bytes = predictor.weight_footprint_bytes();
        assert!(
            bytes > 32 * 1024 && bytes < JEPA_MAX_FOOTPRINT_BYTES,
            "JEPA weight footprint must be compact and strictly < 128 KiB, got {bytes} B"
        );
    }

    #[test]
    fn jepa_blank_canvas_suggests_starters_with_zero_decode_tokens() {
        let predictor = JepaNextStepPredictor::global();
        let report = predictor.predict(
            &JepaContextInput {
                user_transcript: "",
                existing_widget_kinds: &[],
                existing_action_kinds: &[],
                record_count: 0,
                active_theme_hex: None,
                neural_hidden_state: None,
            },
            4,
        );
        assert_eq!(report.generated_tokens, 0);
        assert_eq!(report.latent_dim, JEPA_LATENT_DIM);
        assert_eq!(report.suggestions.len(), 4);
        assert!(report
            .suggestions
            .iter()
            .all(|s| s.id.starts_with("create_")));
        assert!(!report.speculative_voice_ack.clauses.is_empty());
        for pair in report.suggestions.windows(2) {
            assert!(pair[0].energy_score <= pair[1].energy_score + 1e-6);
            assert!(pair[0].confidence >= pair[1].confidence - 1e-6);
        }
    }

    #[test]
    fn jepa_migraine_tracker_ranks_medication_trend_and_suppresses_existing_widgets() {
        let predictor = JepaNextStepPredictor::global();
        let report = predictor.predict(
            &JepaContextInput {
                user_transcript: "Become a private migraine tracker",
                existing_widget_kinds: &["VStack", "Slider", "SegmentedControl", "Form"],
                existing_action_kinds: &["AppendRecord"],
                record_count: 2,
                active_theme_hex: Some("#F59E0B"),
                neural_hidden_state: None,
            },
            4,
        );
        assert_eq!(report.generated_tokens, 0);
        assert!(!report.suggestions.iter().any(|s| s.id == "add_pain_slider"));
        assert!(!report
            .suggestions
            .iter()
            .any(|s| s.id == "add_trigger_picker"));
        assert!(
            report
                .suggestions
                .iter()
                .any(|s| s.id == "add_medication_checklist" || s.id == "add_trend_line_chart"),
            "Expected migraine next steps (medication checklist / trend chart), got {:?}",
            report.suggestions.iter().map(|s| &s.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn jepa_suppresses_already_dark_violet_theme_and_supports_neural_hidden_fusion() {
        let predictor = JepaNextStepPredictor::global();
        let fake_h = vec![0.25f32; JEPA_NEURAL_HIDDEN_DIM];
        let report = predictor.predict(
            &JepaContextInput {
                user_transcript: "track my migraine relief",
                existing_widget_kinds: &["VStack", "Slider", "Checklist", "LineChart"],
                existing_action_kinds: &["AppendRecord", "ToggleRecordField"],
                record_count: 6,
                active_theme_hex: Some("#6D28D9"),
                neural_hidden_state: Some(&fake_h),
            },
            4,
        );
        assert!(report.neural_fusion_used);
        assert!(!report
            .suggestions
            .iter()
            .any(|s| s.id == "morph_theme_dark_violet"));
        assert!(!report
            .suggestions
            .iter()
            .any(|s| s.id == "add_medication_checklist"));
        assert!(!report
            .suggestions
            .iter()
            .any(|s| s.id == "add_trend_line_chart"));
        assert_eq!(report.generated_tokens, 0);
    }

    #[test]
    fn natural_voice_prosody_planner_produces_breath_clauses_and_visemes() {
        let plan = plan_natural_voice_clauses(
            "Migraine tracker is ready! Your entries stay encrypted locally; tap to log an episode.",
        );
        assert_eq!(plan.clauses.len(), 3);
        assert!(plan.clauses[0].pitch_multiplier > 1.0);
        assert!(plan.clauses[0].pause_after_ms >= 60);
        assert!(plan.clauses[2].pitch_multiplier < 1.0);
        assert_eq!(plan.clauses[2].pause_after_ms, 0);
        assert_eq!(plan.clauses[0].viseme_hint, "mbp");
        assert!(plan.estimated_total_ms > 1_000);
    }

    #[test]
    fn jepa_report_and_json_explicitly_tag_deterministic_prior_only_and_no_learned_weights() {
        let predictor = JepaNextStepPredictor::global();
        let report = predictor.predict(
            &JepaContextInput {
                user_transcript: "Become a private budget tracker",
                existing_widget_kinds: &[],
                existing_action_kinds: &[],
                record_count: 0,
                active_theme_hex: None,
                neural_hidden_state: None,
            },
            3,
        );
        assert_eq!(report.execution_posture, "deterministic_prior_only");
        assert!(!report.learned_weights_loaded);
        assert_eq!(JEPA_EXECUTION_POSTURE, "deterministic_prior_only");
        assert!(!std::hint::black_box(JEPA_LEARNED_WEIGHTS_LOADED));

        let json_str = report.to_json_string().expect("serialize JEPA report JSON");
        assert!(json_str.contains("\"execution_posture\":\"deterministic_prior_only\""));
        assert!(json_str.contains("\"learned_weights_loaded\":false"));

        let val: serde_json::Value =
            serde_json::from_str(&json_str).expect("parse JEPA report JSON");
        assert_eq!(
            val.get("execution_posture").and_then(|v| v.as_str()),
            Some("deterministic_prior_only")
        );
        assert_eq!(
            val.get("learned_weights_loaded").and_then(|v| v.as_bool()),
            Some(false)
        );

        let roundtrip: JepaPredictionReport =
            serde_json::from_str(&json_str).expect("deserialize JEPA report JSON");
        assert_eq!(roundtrip, report);
    }
}
