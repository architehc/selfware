//! Small BERT-Style Discrete Masked-Diffusion Prototype (`d = 128`, `<= 512 KiB`, `0 B` egress).
//!
//! Pure-Rust, zero-new-crate companion to [`crate::jepa_predictor`] exploring non-autoregressive
//! parallel discrete denoising for mobile Speech-IDE workloads (slot filling, Micro-App AST
//! scaffold infilling, and short-clause parallel drafting):
//!
//! 1. **Compact Quantized Architecture**: 2-layer Pre-LN bidirectional BERT-style transformer
//!    (`d = 128`, `4` heads × `32` dims, `FFN = 384`, `V = 128`, `L_max = 64`, `16` time buckets)
//!    with `i8` row-quantized weights + `f32` per-row scales (`372,736` parameters, `388,416` B /
//!    `379.31 KiB`, strictly `<= 512 KiB`).
//! 2. **Cosine Masking Schedule & Confidence Top-k Unmasking**: Evaluates bidirectional logits over
//!    the active sequence length `1..=64` across `K in 1..=16` denoising steps, unmasking the
//!    highest-confidence `[MASK]` positions first per `cosine_mask_ratio(step, total_steps)`.
//! 3. **Grounded Discrete Vocabulary (`V = 128`)**: Encodes special markers, `voice_router` tool
//!    intents, `grammar`/`micro_app` `UiNode` widgets (25), `SwlAction`s (9), `SwlTrigger`s (3),
//!    `SummaryOp`s (8), `ExportFormat`s (3), `GuardrailCheck`s (6), domains, slots, and clauses.
//! 4. **Honest Prior Provenance (`AGENTS.md` Rule 3)**: Weights are initialized deterministically
//!    via `SplitMix64` and structured subspace rules (`WEIGHT_INIT_MODE`), so every
//!    [`DiffusionDenoiseResult`] and serialized JSON receipt explicitly reports
//!    `"execution_posture": "deterministic_prior_only"` and `"learned_weights_loaded": false`.

use std::mem::size_of_val;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use std::sync::LazyLock as Lazy;
use thiserror::Error;

/// Model hidden dimension `d` matching [`crate::jepa_predictor::JEPA_LATENT_DIM`].
pub const DIFFUSION_HIDDEN_DIM: usize = 128;

/// Number of bidirectional self-attention heads per transformer layer.
pub const DIFFUSION_NUM_HEADS: usize = 4;

/// Per-head attention projection dimension (`DIFFUSION_HIDDEN_DIM / DIFFUSION_NUM_HEADS`).
pub const DIFFUSION_HEAD_DIM: usize = 32;

/// Feed-forward intermediate width (`3 * DIFFUSION_HIDDEN_DIM`).
pub const DIFFUSION_FFN_DIM: usize = 384;

/// Number of Pre-LN bidirectional transformer layers.
pub const DIFFUSION_NUM_LAYERS: usize = 2;

/// Discrete vocabulary size `V` covering special tokens, tools, widgets, actions, guardrails, domains, and slots.
pub const DIFFUSION_VOCAB_SIZE: usize = 128;

/// Maximum supported token sequence length `L_max`.
pub const DIFFUSION_MAX_SEQ_LEN: usize = 64;

/// Number of discrete noise-level time buckets in `time_emb`.
pub const DIFFUSION_TIME_BUCKETS: usize = 16;

/// Maximum supported reverse-diffusion step count `K`.
pub const DIFFUSION_MAX_STEPS: usize = 16;

/// Hard weight memory footprint budget (`512 KiB = 524,288` bytes).
pub const DIFFUSION_MAX_FOOTPRINT_BYTES: usize = 512 * 1024;

/// Discrete `[MASK]` absorbing token ID.
pub const MASK_TOKEN_ID: u32 = 0;

/// Padding token ID (`[PAD]`).
pub const PAD_TOKEN_ID: u32 = 1;

/// Beginning-of-sequence token ID (`[BOS]`).
pub const BOS_TOKEN_ID: u32 = 2;

/// End-of-sequence token ID (`[EOS]`).
pub const EOS_TOKEN_ID: u32 = 3;

/// Clause separator token ID (`[SEP]`).
pub const SEP_TOKEN_ID: u32 = 4;

/// UI clause marker token ID (`[CLAUSE_UI]`).
pub const CLAUSE_UI_TOKEN_ID: u32 = 5;

/// SWL workflow clause marker token ID (`[CLAUSE_SWL]`).
pub const CLAUSE_SWL_TOKEN_ID: u32 = 6;

/// Guardrail clause marker token ID (`[CLAUSE_GUARD]`).
pub const CLAUSE_GUARD_TOKEN_ID: u32 = 7;

/// Honest provenance label describing the deterministic subspace-initialized `i8` weights.
pub const WEIGHT_INIT_MODE: &str = "deterministic_seeded_subspace_prior_i8";

/// Honest execution posture reported by [`DiffusionDenoiseResult`] (`AGENTS.md` Rule 3).
pub const DIFFUSION_EXECUTION_POSTURE: &str = "deterministic_prior_only";

/// Honest flag confirming no trained neural checkpoint weights are loaded (`SplitMix64` / subspace priors only).
pub const DIFFUSION_LEARNED_WEIGHTS_LOADED: bool = false;

fn default_diffusion_execution_posture() -> String {
    DIFFUSION_EXECUTION_POSTURE.to_string()
}

// ---------------------------------------------------------------------------
// R^128 Subspace Coordinate Map
// ---------------------------------------------------------------------------
//   0..16  : 16 Micro-App domain channels (migraine..general)
//  16..24  : 8 Voice tool intent channels
//  24..32  : Clause & structural role channels
//  32..59  : 27 Capability/Widget/Action/Guardrail/Layout/Theme target channels
//  59      : Time-step sharpening channel (higher near t -> 0)
//  60..64  : 4 Slot-phase channels (pos % 4)
//  64..70  : Sinusoidal positional channels for preceding-clause attention
//  70..96  : Secondary sinusoidal positional channels
//  96..128 : SplitMix64 zero-mean orthogonal basis
// ---------------------------------------------------------------------------

const DOM_DIM_START: usize = 0;
const TOOL_DIM_START: usize = 16;

const ROLE_UI: usize = 24;
const ROLE_SWL: usize = 25;
const ROLE_GUARD: usize = 26;
const ROLE_LAYOUT: usize = 27;
const ROLE_SLOT: usize = 28;
const ROLE_CLAUSE_MARKER: usize = 29;
const ROLE_IS_MASK: usize = 30;
const ROLE_IS_UNMASKED_CONTENT: usize = 31;

const CAP_BASE: usize = 32;
const CAP_SLIDER: usize = CAP_BASE; // 32
const CAP_LINE_CHART: usize = CAP_BASE + 1; // 33
const CAP_CHECKLIST: usize = CAP_BASE + 2; // 34
const CAP_SEGMENTED: usize = CAP_BASE + 3; // 35
const CAP_TIMER: usize = CAP_BASE + 4; // 36
const CAP_PROGRESS_BAR: usize = CAP_BASE + 5; // 37
const CAP_METRIC: usize = CAP_BASE + 6; // 38
const CAP_BAR_CHART: usize = CAP_BASE + 7; // 39
const CAP_NUMBER_INPUT: usize = CAP_BASE + 8; // 40
const CAP_SEARCH_BAR: usize = CAP_BASE + 9; // 41
const CAP_TOGGLE: usize = CAP_BASE + 10; // 42
const CAP_BUTTON: usize = CAP_BASE + 11; // 43
const CAP_LIST: usize = CAP_BASE + 12; // 44
const CAP_FORM: usize = CAP_BASE + 13; // 45
const CAP_TEXT_INPUT: usize = CAP_BASE + 14; // 46
const CAP_TAB_GROUP: usize = CAP_BASE + 15; // 47
const CAP_APPEND: usize = CAP_BASE + 16; // 48
const CAP_SUMMARY: usize = CAP_BASE + 17; // 49
const CAP_EXPORT: usize = CAP_BASE + 18; // 50
const CAP_TOGGLE_ACT: usize = CAP_BASE + 19; // 51
const CAP_SPEAK: usize = CAP_BASE + 20; // 52
const CAP_GUARD_NET: usize = CAP_BASE + 21; // 53
const CAP_GUARD_LOCAL: usize = CAP_BASE + 22; // 54
const CAP_GUARD_RANGE: usize = CAP_BASE + 23; // 55
const CAP_PRIVACY: usize = CAP_BASE + 24; // 56
const CAP_DATE_PICKER: usize = CAP_BASE + 25; // 57
const CAP_CARD: usize = CAP_BASE + 26; // 58

const TIME_SHARPEN_DIM: usize = 59;
const PHASE_BASE: usize = 60; // 60..64

const POS_COS1: usize = 64;
const POS_SIN1: usize = 65;
const POS_COS2: usize = 66;
const POS_SIN2: usize = 67;
const POS_COS_SLOPE: usize = 68;
const POS_SIN_SLOPE: usize = 69;

const ORTHO_START: usize = 96;

/// Complete 128-token discrete vocabulary grounded in `voice_router`, `grammar`, and `micro_app`.
const VOCAB_TABLE: [&str; DIFFUSION_VOCAB_SIZE] = [
    // 0..8: Special & clause markers
    "[MASK]",
    "[PAD]",
    "[BOS]",
    "[EOS]",
    "[SEP]",
    "[CLAUSE_UI]",
    "[CLAUSE_SWL]",
    "[CLAUSE_GUARD]",
    // 8..16: Voice tool intents (voice_router.rs)
    "tool:create_micro_app",
    "tool:edit_micro_app",
    "tool:run_micro_app_action",
    "tool:rollback_micro_app",
    "tool:check_privacy_ledger",
    "tool:switch_model_tier",
    "tool:pair_lan_node",
    "tool:voice_ack_clause",
    // 16..24: Layout & theme presets (grammar.rs, jepa_predictor.rs)
    "layout:dashboard_grid",
    "layout:master_detail_split",
    "layout:focus_stage",
    "layout:tracker_log",
    "layout:feed_journal",
    "layout:hardware_console",
    "theme:dark_violet",
    "theme:crisp_light",
    // 24..49: 25 UiNode widgets (grammar::ALLOWED_UI_NODE_TYPES)
    "ui:VStack",
    "ui:HStack",
    "ui:Grid",
    "ui:Card",
    "ui:Text",
    "ui:Markdown",
    "ui:Metric",
    "ui:LineChart",
    "ui:List",
    "ui:Table",
    "ui:Form",
    "ui:TextInput",
    "ui:Toggle",
    "ui:Button",
    "ui:Timer",
    "ui:VoicePromptButton",
    "ui:TabGroup",
    "ui:Slider",
    "ui:ProgressBar",
    "ui:BarChart",
    "ui:Checklist",
    "ui:NumberInput",
    "ui:SegmentedControl",
    "ui:DatePicker",
    "ui:SearchBar",
    // 49..58: 9 SwlAction types (grammar::ALLOWED_SWL_ACTION_TYPES)
    "act:AppendRecord",
    "act:UpdateRecord",
    "act:DeleteRecord",
    "act:ToggleRecordField",
    "act:IncrementField",
    "act:SetStateValue",
    "act:ComputeSummary",
    "act:SpeakText",
    "act:ExportLocalFile",
    // 58..61: 3 SwlTrigger types (grammar::ALLOWED_SWL_TRIGGER_TYPES)
    "trg:VoicePhrase",
    "trg:ButtonTap",
    "trg:DailyReminder",
    // 61..69: 8 SummaryOp variants (micro_app::SummaryOp)
    "op:count",
    "op:sum",
    "op:average",
    "op:min",
    "op:max",
    "op:latest",
    "op:streak",
    "op:percent_of_goal",
    // 69..72: 3 ExportFormat variants (grammar::ALLOWED_EXPORT_FORMATS)
    "fmt:json",
    "fmt:csv",
    "fmt:markdown",
    // 72..80: 6 GuardrailCheck types + 2 privacy tokens
    "guard:RequireNonEmptyField",
    "guard:MaxFieldLength",
    "guard:NumericRange",
    "guard:ForbidNetworkEgress",
    "guard:RequireLocalStorageOnly",
    "guard:MaxRecordsPerCollection",
    "privacy:SovereignDeviceOnly",
    "privacy:ZeroCloudEgress",
    // 80..96: 16 Micro-App domains
    "dom:migraine",
    "dom:medication",
    "dom:symptom",
    "dom:pomodoro",
    "dom:focus",
    "dom:budget",
    "dom:expense",
    "dom:hydration",
    "dom:habit",
    "dom:workout",
    "dom:journal",
    "dom:fasting",
    "dom:recovery",
    "dom:analytics",
    "dom:hardware",
    "dom:general",
    // 96..116: 20 Field / slot tokens
    "slot:severity",
    "slot:trigger",
    "slot:dosage_mg",
    "slot:timestamp",
    "slot:amount",
    "slot:category",
    "slot:merchant",
    "slot:duration_min",
    "slot:goal_target",
    "slot:streak_days",
    "slot:completed",
    "slot:note",
    "slot:water_ml",
    "slot:calories",
    "slot:mood_score",
    "slot:collection",
    "slot:query",
    "slot:version",
    "slot:endpoint_lan",
    "slot:tier_id",
    // 116..128: 12 Clause & quantifier tokens
    "clause:ack_short",
    "clause:ack_confirm",
    "clause:read_full",
    "clause:range_1_10",
    "clause:window_7d",
    "clause:interval_25m",
    "clause:interval_15m",
    "clause:daily_8pm",
    "clause:filter_local",
    "clause:two_tab_split",
    "clause:snapshot_undo",
    "clause:local_only",
];

/// Errors returned by [`MaskedDiffusionModel`] input validation.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum MaskedDiffusionError {
    /// Input token slice was empty.
    #[error("masked diffusion prompt cannot be empty")]
    EmptyInput,
    /// Input sequence length exceeded [`DIFFUSION_MAX_SEQ_LEN`].
    #[error("sequence length {len} exceeds maximum {max}")]
    SequenceTooLong {
        /// Actual provided token count.
        len: usize,
        /// Maximum allowed sequence length (`64`).
        max: usize,
    },
    /// Requested denoising step count was zero or exceeded [`DIFFUSION_MAX_STEPS`].
    #[error("invalid step count {steps} (must be in 1..={max})")]
    InvalidStepCount {
        /// Requested step count `K`.
        steps: usize,
        /// Maximum supported step count (`16`).
        max: usize,
    },
    /// Input sequence contained an out-of-vocabulary token ID.
    #[error("token id {token_id} at position {position} is outside vocab size {vocab_size}")]
    InvalidTokenId {
        /// Zero-based sequence position of the invalid token.
        position: usize,
        /// Out-of-range token identifier.
        token_id: u32,
        /// Configured vocabulary size (`128`).
        vocab_size: usize,
    },
}

/// Per-step telemetry recorded during reverse discrete masked-diffusion decoding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffusionStepTrace {
    /// One-based denoising step index (`1..=total_steps`).
    pub step_index: usize,
    /// Total number of scheduled denoising steps `K`.
    pub total_steps: usize,
    /// Cosine target mask ratio at the start of this step (`cosine_mask_ratio(step_index - 1, K)`).
    pub mask_ratio_start: f32,
    /// Cosine target mask ratio at the end of this step (`cosine_mask_ratio(step_index, K)`).
    pub mask_ratio_end: f32,
    /// Count of remaining `[MASK]` positions before this step ran.
    pub masked_before: usize,
    /// Count of `[MASK]` positions committed (unmasked) during this step.
    pub unmasked_this_step: usize,
    /// Count of remaining `[MASK]` positions after this step completed.
    pub remaining_masked: usize,
    /// Cumulative fraction of initially masked tokens unmasked through this step (`0.0..=1.0`).
    pub unmask_fraction: f32,
    /// Mean top-1 probability across tokens unmasked at this step (`1.0` when `0` unmasked).
    pub mean_unmasked_confidence: f32,
    /// Mean Shannon entropy (`-sum p * ln p`, in nats) over masked positions evaluated in this step.
    pub mean_entropy_nats: f32,
    /// Measured wall-clock latency of this step in microseconds.
    pub step_latency_us: u64,
}

/// Complete output and honest performance/convergence telemetry from [`MaskedDiffusionModel::denoise_steps`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffusionDenoiseResult {
    /// Final sequence of discrete token IDs after `K` denoising steps.
    pub tokens: Vec<u32>,
    /// Canonical string token names aligned 1:1 with `tokens`.
    pub token_names: Vec<String>,
    /// Per-position token confidence (`1.0` for unmasked prompt prefix tokens; softmax probability for denoised slots).
    pub confidences: Vec<f32>,
    /// Ordered step-by-step cosine reverse-diffusion telemetry.
    pub step_traces: Vec<DiffusionStepTrace>,
    /// Number of `[MASK]` positions present in the input prompt.
    pub initial_masked_count: usize,
    /// Mean Shannon entropy (nats) at step 1 over masked positions (`0.0` if no masks).
    pub step1_entropy_nats: f32,
    /// Mean Shannon entropy (nats) at final step `K` over masked positions (`0.0` if no masks).
    pub final_entropy_nats: f32,
    /// Entropy drop from step 1 to step `K` (`step1_entropy_nats - final_entropy_nats`).
    pub entropy_reduction_nats: f32,
    /// Measured total wall-clock denoising latency in microseconds.
    pub total_latency_us: u64,
    /// Wall-clock microseconds divided by active sequence length (`total_latency_us / tokens.len()`).
    pub us_per_token: f64,
    /// Exact measured byte size of all quantized transformer weight and scale buffers.
    pub model_footprint_bytes: usize,
    /// Exact byte size of transient forward-pass activation scratchpad buffers for this `seq_len`.
    pub activation_footprint_bytes: usize,
    /// Transformer hidden dimension (`128`).
    pub hidden_dim: usize,
    /// Discrete vocabulary size (`128`).
    pub vocab_size: usize,
    /// Weight initialization provenance tag (`deterministic_seeded_subspace_prior_i8`).
    pub weight_init_mode: String,
    /// Honest execution posture tag (`"deterministic_prior_only"` — `AGENTS.md` Rule 3; seeded subspace prior, never impersonates trained neural weights).
    #[serde(default = "default_diffusion_execution_posture")]
    pub execution_posture: String,
    /// Whether trained/learned neural checkpoint weights are loaded (`false` unconditionally for deterministic priors).
    #[serde(default)]
    pub learned_weights_loaded: bool,
}

impl DiffusionDenoiseResult {
    /// Serialize this denoising result to JSON, preserving `"execution_posture": "deterministic_prior_only"`
    /// and `"learned_weights_loaded": false`.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

struct DiffusionTransformerBlock {
    ln1_gamma: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    ln1_beta: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    wq_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM]>,
    wq_scales: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    wk_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM]>,
    wk_scales: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    wv_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM]>,
    wv_scales: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    wo_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM]>,
    wo_scales: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    ln2_gamma: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    ln2_beta: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    w1_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_FFN_DIM]>,
    w1_scales: Box<[f32; DIFFUSION_FFN_DIM]>,
    b1: Box<[f32; DIFFUSION_FFN_DIM]>,
    w2_q8: Box<[[i8; DIFFUSION_FFN_DIM]; DIFFUSION_HIDDEN_DIM]>,
    w2_scales: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
}

impl DiffusionTransformerBlock {
    fn weight_footprint_bytes(&self) -> usize {
        size_of_val(self.ln1_gamma.as_ref())
            + size_of_val(self.ln1_beta.as_ref())
            + size_of_val(self.wq_q8.as_ref())
            + size_of_val(self.wq_scales.as_ref())
            + size_of_val(self.wk_q8.as_ref())
            + size_of_val(self.wk_scales.as_ref())
            + size_of_val(self.wv_q8.as_ref())
            + size_of_val(self.wv_scales.as_ref())
            + size_of_val(self.wo_q8.as_ref())
            + size_of_val(self.wo_scales.as_ref())
            + size_of_val(self.ln2_gamma.as_ref())
            + size_of_val(self.ln2_beta.as_ref())
            + size_of_val(self.w1_q8.as_ref())
            + size_of_val(self.w1_scales.as_ref())
            + size_of_val(self.b1.as_ref())
            + size_of_val(self.w2_q8.as_ref())
            + size_of_val(self.w2_scales.as_ref())
    }

    fn parameter_count(&self) -> usize {
        self.ln1_gamma.len()
            + self.ln1_beta.len()
            + self.wq_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.wk_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.wv_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.wo_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.ln2_gamma.len()
            + self.ln2_beta.len()
            + self.w1_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.b1.len()
            + self.w2_q8.len() * DIFFUSION_FFN_DIM
    }
}

/// Small quantized `i8` bidirectional BERT-style discrete masked-diffusion model (`d = 128`, `<= 512 KiB`).
pub struct MaskedDiffusionModel {
    tok_emb_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_VOCAB_SIZE]>,
    tok_emb_scales: Box<[f32; DIFFUSION_VOCAB_SIZE]>,
    pos_emb_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_MAX_SEQ_LEN]>,
    pos_emb_scales: Box<[f32; DIFFUSION_MAX_SEQ_LEN]>,
    time_emb_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_TIME_BUCKETS]>,
    time_emb_scales: Box<[f32; DIFFUSION_TIME_BUCKETS]>,
    blocks: [DiffusionTransformerBlock; DIFFUSION_NUM_LAYERS],
    final_ln_gamma: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    final_ln_beta: Box<[f32; DIFFUSION_HIDDEN_DIM]>,
    lm_head_q8: Box<[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_VOCAB_SIZE]>,
    lm_head_scales: Box<[f32; DIFFUSION_VOCAB_SIZE]>,
    footprint_bytes: usize,
}

static GLOBAL_MASKED_DIFFUSION: Lazy<MaskedDiffusionModel> = Lazy::new(MaskedDiffusionModel::new);

impl Default for MaskedDiffusionModel {
    fn default() -> Self {
        Self::new()
    }
}

impl MaskedDiffusionModel {
    /// Return a shared reference to the global lazily initialized [`MaskedDiffusionModel`].
    pub fn global() -> &'static Self {
        &GLOBAL_MASKED_DIFFUSION
    }

    /// Construct a new deterministic quantized `i8` [`MaskedDiffusionModel`].
    pub fn new() -> Self {
        let tok_f32 = build_token_embeddings();
        let (tok_emb_q8, tok_emb_scales) =
            quantize_rows_i8::<DIFFUSION_VOCAB_SIZE, DIFFUSION_HIDDEN_DIM>(&tok_f32);

        let pos_f32 = build_position_embeddings();
        let (pos_emb_q8, pos_emb_scales) =
            quantize_rows_i8::<DIFFUSION_MAX_SEQ_LEN, DIFFUSION_HIDDEN_DIM>(&pos_f32);

        let time_f32 = build_time_embeddings();
        let (time_emb_q8, time_emb_scales) =
            quantize_rows_i8::<DIFFUSION_TIME_BUCKETS, DIFFUSION_HIDDEN_DIM>(&time_f32);

        let block0 = build_transformer_block(0);
        let block1 = build_transformer_block(1);

        let final_ln_gamma = Box::new([1.0f32; DIFFUSION_HIDDEN_DIM]);
        let final_ln_beta = Box::new([0.0f32; DIFFUSION_HIDDEN_DIM]);

        let lm_head_f32 = build_lm_head();
        let (lm_head_q8, lm_head_scales) =
            quantize_rows_i8::<DIFFUSION_VOCAB_SIZE, DIFFUSION_HIDDEN_DIM>(&lm_head_f32);

        let mut model = Self {
            tok_emb_q8,
            tok_emb_scales,
            pos_emb_q8,
            pos_emb_scales,
            time_emb_q8,
            time_emb_scales,
            blocks: [block0, block1],
            final_ln_gamma,
            final_ln_beta,
            lm_head_q8,
            lm_head_scales,
            footprint_bytes: 0,
        };
        model.footprint_bytes = model.compute_weight_footprint_bytes();
        model
    }

    fn compute_weight_footprint_bytes(&self) -> usize {
        size_of_val(self.tok_emb_q8.as_ref())
            + size_of_val(self.tok_emb_scales.as_ref())
            + size_of_val(self.pos_emb_q8.as_ref())
            + size_of_val(self.pos_emb_scales.as_ref())
            + size_of_val(self.time_emb_q8.as_ref())
            + size_of_val(self.time_emb_scales.as_ref())
            + self.blocks[0].weight_footprint_bytes()
            + self.blocks[1].weight_footprint_bytes()
            + size_of_val(self.final_ln_gamma.as_ref())
            + size_of_val(self.final_ln_beta.as_ref())
            + size_of_val(self.lm_head_q8.as_ref())
            + size_of_val(self.lm_head_scales.as_ref())
    }

    /// Return the exact dynamically measured weight + scale byte footprint (`<= 512 KiB`).
    pub fn weight_footprint_bytes(&self) -> usize {
        self.footprint_bytes
    }

    /// Return the total scalar weight + LayerNorm/bias parameter count (`372,736`).
    pub fn parameter_count(&self) -> usize {
        self.tok_emb_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.pos_emb_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.time_emb_q8.len() * DIFFUSION_HIDDEN_DIM
            + self.blocks[0].parameter_count()
            + self.blocks[1].parameter_count()
            + self.final_ln_gamma.len()
            + self.final_ln_beta.len()
            + self.lm_head_q8.len() * DIFFUSION_HIDDEN_DIM
    }

    /// Return the exact transient forward-pass activation scratchpad byte footprint for `seq_len`.
    pub fn activation_footprint_bytes(&self, seq_len: usize) -> usize {
        let len = seq_len.clamp(1, DIFFUSION_MAX_SEQ_LEN);
        let scratch = ForwardScratchpad::new(len);
        scratch.allocated_bytes()
    }

    /// Run `steps` parallel reverse-diffusion denoising passes on `prompt_tokens`.
    ///
    /// Preserves all non-`[MASK]` input tokens unchanged and unmasks `[MASK]` positions
    /// iteratively according to [`cosine_mask_ratio`] and top-1 softmax confidence.
    pub fn denoise_steps(
        &self,
        prompt_tokens: &[u32],
        steps: usize,
    ) -> Result<DiffusionDenoiseResult, MaskedDiffusionError> {
        if prompt_tokens.is_empty() {
            return Err(MaskedDiffusionError::EmptyInput);
        }
        if prompt_tokens.len() > DIFFUSION_MAX_SEQ_LEN {
            return Err(MaskedDiffusionError::SequenceTooLong {
                len: prompt_tokens.len(),
                max: DIFFUSION_MAX_SEQ_LEN,
            });
        }
        if steps == 0 || steps > DIFFUSION_MAX_STEPS {
            return Err(MaskedDiffusionError::InvalidStepCount {
                steps,
                max: DIFFUSION_MAX_STEPS,
            });
        }
        for (position, &token_id) in prompt_tokens.iter().enumerate() {
            if token_id as usize >= DIFFUSION_VOCAB_SIZE {
                return Err(MaskedDiffusionError::InvalidTokenId {
                    position,
                    token_id,
                    vocab_size: DIFFUSION_VOCAB_SIZE,
                });
            }
        }

        let total_t0 = Instant::now();
        let seq_len = prompt_tokens.len();
        let mut tokens = prompt_tokens.to_vec();
        let mut confidences: Vec<f32> = tokens
            .iter()
            .map(|&tid| if tid == MASK_TOKEN_ID { 0.0 } else { 1.0 })
            .collect();
        let initial_masked_count = tokens.iter().filter(|&&t| t == MASK_TOKEN_ID).count();
        let mut current_masked = initial_masked_count;

        let mut scratch = ForwardScratchpad::new(seq_len);
        let activation_footprint_bytes = scratch.allocated_bytes();
        let mut step_traces = Vec::with_capacity(steps);
        let mut candidates: Vec<(usize, u32, f32, f32)> = Vec::with_capacity(initial_masked_count);
        let mut step1_entropy_nats = 0.0f32;
        let mut final_entropy_nats = 0.0f32;

        for step_idx in 1..=steps {
            let step_t0 = Instant::now();
            let mask_ratio_start = cosine_mask_ratio(step_idx - 1, steps);
            let mask_ratio_end = cosine_mask_ratio(step_idx, steps);
            let masked_before = current_masked;

            let (unmasked_this_step, mean_unmasked_confidence, mean_entropy_nats) = if masked_before
                == 0
            {
                (0usize, 1.0f32, 0.0f32)
            } else {
                let t_bucket = ((mask_ratio_start * (DIFFUSION_TIME_BUCKETS - 1) as f32).round()
                    as usize)
                    .min(DIFFUSION_TIME_BUCKETS - 1);
                self.forward_logits(&tokens, t_bucket, &mut scratch);

                candidates.clear();
                let mut entropy_sum = 0.0f32;
                for (pos, &tid) in tokens.iter().enumerate() {
                    if tid != MASK_TOKEN_ID {
                        continue;
                    }
                    let logits_row = &scratch.logits
                        [pos * DIFFUSION_VOCAB_SIZE..(pos + 1) * DIFFUSION_VOCAB_SIZE];
                    let (best_tok, best_prob, entropy) = best_content_token_and_entropy(logits_row);
                    entropy_sum += entropy;
                    candidates.push((pos, best_tok, best_prob, entropy));
                }

                let mean_entropy = entropy_sum / (candidates.len().max(1) as f32);
                if step_idx == 1 {
                    step1_entropy_nats = mean_entropy;
                }
                final_entropy_nats = mean_entropy;

                let target_masked = if step_idx == steps {
                    0
                } else {
                    (((initial_masked_count as f32) * mask_ratio_end).round() as usize)
                        .min(masked_before)
                };
                let mut unmask_count = masked_before.saturating_sub(target_masked);
                if unmask_count == 0 && step_idx == steps {
                    unmask_count = masked_before;
                }

                candidates.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

                let mut conf_sum = 0.0f32;
                let commit_count = unmask_count.min(candidates.len());
                for &(pos, best_tok, best_prob, _) in candidates.iter().take(commit_count) {
                    tokens[pos] = best_tok;
                    confidences[pos] = best_prob;
                    conf_sum += best_prob;
                }
                current_masked = masked_before.saturating_sub(commit_count);

                let mean_conf = if commit_count > 0 {
                    conf_sum / (commit_count as f32)
                } else if !candidates.is_empty() {
                    candidates.iter().map(|c| c.2).sum::<f32>() / (candidates.len() as f32)
                } else {
                    1.0
                };
                (commit_count, mean_conf, mean_entropy)
            };

            let unmask_fraction = if initial_masked_count == 0 {
                1.0
            } else {
                (initial_masked_count - current_masked) as f32 / (initial_masked_count as f32)
            };

            step_traces.push(DiffusionStepTrace {
                step_index: step_idx,
                total_steps: steps,
                mask_ratio_start,
                mask_ratio_end,
                masked_before,
                unmasked_this_step,
                remaining_masked: current_masked,
                unmask_fraction,
                mean_unmasked_confidence,
                mean_entropy_nats,
                step_latency_us: step_t0.elapsed().as_micros() as u64,
            });
        }

        let total_latency_us = total_t0.elapsed().as_micros() as u64;
        let us_per_token = (total_latency_us as f64) / (seq_len as f64);
        let token_names = tokens
            .iter()
            .map(|&tid| token_name(tid).unwrap_or("[UNK]").to_string())
            .collect();

        Ok(DiffusionDenoiseResult {
            tokens,
            token_names,
            confidences,
            step_traces,
            initial_masked_count,
            step1_entropy_nats,
            final_entropy_nats,
            entropy_reduction_nats: step1_entropy_nats - final_entropy_nats,
            total_latency_us,
            us_per_token,
            model_footprint_bytes: self.footprint_bytes,
            activation_footprint_bytes,
            hidden_dim: DIFFUSION_HIDDEN_DIM,
            vocab_size: DIFFUSION_VOCAB_SIZE,
            weight_init_mode: WEIGHT_INIT_MODE.to_string(),
            execution_posture: DIFFUSION_EXECUTION_POSTURE.to_string(),
            learned_weights_loaded: DIFFUSION_LEARNED_WEIGHTS_LOADED,
        })
    }

    /// Convenience helper appending `mask_slots` `[MASK]` tokens after `prefix_tokens` and denoising.
    pub fn denoise_with_masked_slots(
        &self,
        prefix_tokens: &[u32],
        mask_slots: usize,
        steps: usize,
    ) -> Result<DiffusionDenoiseResult, MaskedDiffusionError> {
        let total_len = prefix_tokens.len().saturating_add(mask_slots);
        if total_len > DIFFUSION_MAX_SEQ_LEN {
            return Err(MaskedDiffusionError::SequenceTooLong {
                len: total_len,
                max: DIFFUSION_MAX_SEQ_LEN,
            });
        }
        let mut prompt = Vec::with_capacity(total_len);
        prompt.extend_from_slice(prefix_tokens);
        prompt.resize(total_len, MASK_TOKEN_ID);
        self.denoise_steps(&prompt, steps)
    }

    fn forward_logits(&self, tokens: &[u32], t_bucket: usize, scratch: &mut ForwardScratchpad) {
        let seq_len = tokens.len();
        let d = DIFFUSION_HIDDEN_DIM;

        for (pos, &tid) in tokens.iter().enumerate() {
            let x_row = &mut scratch.x[pos * d..(pos + 1) * d];
            x_row.fill(0.0);
            let tok_idx = tid as usize;
            add_dequant_row(
                &self.tok_emb_q8[tok_idx],
                self.tok_emb_scales[tok_idx],
                x_row,
            );
            add_dequant_row(&self.pos_emb_q8[pos], self.pos_emb_scales[pos], x_row);
            add_dequant_row(
                &self.time_emb_q8[t_bucket],
                self.time_emb_scales[t_bucket],
                x_row,
            );
        }

        for block in &self.blocks {
            // 1. Pre-LN 1
            for pos in 0..seq_len {
                layer_norm_into(
                    &scratch.x[pos * d..(pos + 1) * d],
                    block.ln1_gamma.as_ref(),
                    block.ln1_beta.as_ref(),
                    &mut scratch.h_norm[pos * d..(pos + 1) * d],
                );
            }

            // 2. Q, K, V projections
            for pos in 0..seq_len {
                let h_row = &scratch.h_norm[pos * d..(pos + 1) * d];
                matvec_i8_128(
                    &block.wq_q8,
                    &block.wq_scales,
                    h_row,
                    &mut scratch.q[pos * d..(pos + 1) * d],
                );
                matvec_i8_128(
                    &block.wk_q8,
                    &block.wk_scales,
                    h_row,
                    &mut scratch.k[pos * d..(pos + 1) * d],
                );
                matvec_i8_128(
                    &block.wv_q8,
                    &block.wv_scales,
                    h_row,
                    &mut scratch.v[pos * d..(pos + 1) * d],
                );
            }

            // 3. Bidirectional 4-head scaled dot-product attention
            scratch.attn_concat.fill(0.0);
            let inv_sqrt_hd = 1.0f32 / (DIFFUSION_HEAD_DIM as f32).sqrt();
            for head in 0..DIFFUSION_NUM_HEADS {
                let h_off = head * DIFFUSION_HEAD_DIM;
                for i in 0..seq_len {
                    let q_i = &scratch.q[i * d + h_off..i * d + h_off + DIFFUSION_HEAD_DIM];
                    let mut max_score = f32::NEG_INFINITY;
                    for j in 0..seq_len {
                        let k_j = &scratch.k[j * d + h_off..j * d + h_off + DIFFUSION_HEAD_DIM];
                        let mut dot = 0.0f32;
                        for hd in 0..DIFFUSION_HEAD_DIM {
                            dot += q_i[hd] * k_j[hd];
                        }
                        let score = dot * inv_sqrt_hd;
                        scratch.attn_probs[j] = score;
                        if score > max_score {
                            max_score = score;
                        }
                    }
                    let mut denom = 0.0f32;
                    for slot in &mut scratch.attn_probs[..seq_len] {
                        let w = (*slot - max_score).exp();
                        *slot = w;
                        denom += w;
                    }
                    let inv_denom = 1.0f32 / denom.max(1e-12);
                    let out_slice =
                        &mut scratch.attn_concat[i * d + h_off..i * d + h_off + DIFFUSION_HEAD_DIM];
                    for j in 0..seq_len {
                        let p = scratch.attn_probs[j] * inv_denom;
                        let v_j = &scratch.v[j * d + h_off..j * d + h_off + DIFFUSION_HEAD_DIM];
                        for hd in 0..DIFFUSION_HEAD_DIM {
                            out_slice[hd] += p * v_j[hd];
                        }
                    }
                }
            }

            // 4. Output projection + residual
            for pos in 0..seq_len {
                matvec_i8_128(
                    &block.wo_q8,
                    &block.wo_scales,
                    &scratch.attn_concat[pos * d..(pos + 1) * d],
                    &mut scratch.attn_out[pos * d..(pos + 1) * d],
                );
                let x_row = &mut scratch.x[pos * d..(pos + 1) * d];
                let a_row = &scratch.attn_out[pos * d..(pos + 1) * d];
                for c in 0..d {
                    x_row[c] += a_row[c];
                }
            }

            // 5. Pre-LN 2 + GELU FFN + residual
            for pos in 0..seq_len {
                layer_norm_into(
                    &scratch.x[pos * d..(pos + 1) * d],
                    block.ln2_gamma.as_ref(),
                    block.ln2_beta.as_ref(),
                    &mut scratch.h_norm[pos * d..(pos + 1) * d],
                );
                let h_row = &scratch.h_norm[pos * d..(pos + 1) * d];
                let ffn_h =
                    &mut scratch.ffn_hidden[pos * DIFFUSION_FFN_DIM..(pos + 1) * DIFFUSION_FFN_DIM];
                for (r, ffn_slot) in ffn_h.iter_mut().enumerate().take(DIFFUSION_FFN_DIM) {
                    let s = block.w1_scales[r];
                    let row = &block.w1_q8[r];
                    let mut acc = 0.0f32;
                    for c in 0..d {
                        acc += (row[c] as f32) * h_row[c];
                    }
                    *ffn_slot = gelu(acc * s + block.b1[r]);
                }

                let ffn_out = &mut scratch.ffn_out[pos * d..(pos + 1) * d];
                for (r, out_slot) in ffn_out.iter_mut().enumerate().take(d) {
                    let s = block.w2_scales[r];
                    let row = &block.w2_q8[r];
                    let mut acc = 0.0f32;
                    for c in 0..DIFFUSION_FFN_DIM {
                        acc += (row[c] as f32) * ffn_h[c];
                    }
                    *out_slot = acc * s;
                }

                let x_row = &mut scratch.x[pos * d..(pos + 1) * d];
                for c in 0..d {
                    x_row[c] += ffn_out[c];
                }
            }
        }

        // 6. Final LayerNorm + LM Head projection
        for pos in 0..seq_len {
            layer_norm_into(
                &scratch.x[pos * d..(pos + 1) * d],
                self.final_ln_gamma.as_ref(),
                self.final_ln_beta.as_ref(),
                &mut scratch.h_norm[pos * d..(pos + 1) * d],
            );
            let h_final = &scratch.h_norm[pos * d..(pos + 1) * d];
            let out_logits =
                &mut scratch.logits[pos * DIFFUSION_VOCAB_SIZE..(pos + 1) * DIFFUSION_VOCAB_SIZE];
            matvec_i8_128(&self.lm_head_q8, &self.lm_head_scales, h_final, out_logits);
        }
    }
}

struct ForwardScratchpad {
    x: Vec<f32>,
    h_norm: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_concat: Vec<f32>,
    attn_out: Vec<f32>,
    attn_probs: Vec<f32>,
    ffn_hidden: Vec<f32>,
    ffn_out: Vec<f32>,
    logits: Vec<f32>,
}

impl ForwardScratchpad {
    fn new(seq_len: usize) -> Self {
        Self {
            x: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            h_norm: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            q: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            k: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            v: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            attn_concat: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            attn_out: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            attn_probs: vec![0.0; seq_len],
            ffn_hidden: vec![0.0; seq_len * DIFFUSION_FFN_DIM],
            ffn_out: vec![0.0; seq_len * DIFFUSION_HIDDEN_DIM],
            logits: vec![0.0; seq_len * DIFFUSION_VOCAB_SIZE],
        }
    }

    fn allocated_bytes(&self) -> usize {
        size_of_val(self.x.as_slice())
            + size_of_val(self.h_norm.as_slice())
            + size_of_val(self.q.as_slice())
            + size_of_val(self.k.as_slice())
            + size_of_val(self.v.as_slice())
            + size_of_val(self.attn_concat.as_slice())
            + size_of_val(self.attn_out.as_slice())
            + size_of_val(self.attn_probs.as_slice())
            + size_of_val(self.ffn_hidden.as_slice())
            + size_of_val(self.ffn_out.as_slice())
            + size_of_val(self.logits.as_slice())
    }
}

/// Cosine noise/masking schedule returning the target fraction of tokens remaining masked.
///
/// Follows $\gamma(s, K) = \cos(\frac{\pi}{2} \cdot \frac{s}{K})$, returning `1.0` at `step == 0`
/// and `0.0` at `step >= total_steps` (or `total_steps == 0`).
pub fn cosine_mask_ratio(step: usize, total_steps: usize) -> f32 {
    if total_steps == 0 || step >= total_steps {
        return 0.0;
    }
    if step == 0 {
        return 1.0;
    }
    let ratio = (step as f32) / (total_steps as f32);
    (std::f32::consts::FRAC_PI_2 * ratio).cos().clamp(0.0, 1.0)
}

/// Look up the canonical vocabulary string for discrete token ID `token_id`.
pub fn token_name(token_id: u32) -> Option<&'static str> {
    VOCAB_TABLE.get(token_id as usize).copied()
}

/// Look up the discrete token ID for an exact vocabulary token name.
pub fn token_id_by_name(name: &str) -> Option<u32> {
    VOCAB_TABLE
        .iter()
        .position(|&entry| entry == name)
        .map(|idx| idx as u32)
}

/// Return the full 128-entry discrete vocabulary table.
pub fn vocab_tokens() -> &'static [&'static str; DIFFUSION_VOCAB_SIZE] {
    &VOCAB_TABLE
}

/// Encode a natural voice transcript and desired UI/SWL/Guardrail slot counts into a masked
/// prompt template ready for [`MaskedDiffusionModel::denoise_steps`].
pub fn encode_voice_prompt_template(
    transcript: &str,
    ui_slots: usize,
    swl_slots: usize,
    guard_slots: usize,
) -> Vec<u32> {
    let lower = transcript.to_ascii_lowercase();

    let tool_tok = if lower.contains("edit")
        || lower.contains("add ")
        || lower.contains("update")
        || lower.contains("modify")
    {
        token_id_by_name("tool:edit_micro_app").unwrap_or(8)
    } else if lower.contains("export") || lower.contains("run ") || lower.contains("log ") {
        token_id_by_name("tool:run_micro_app_action").unwrap_or(10)
    } else if lower.contains("rollback") || lower.contains("undo") || lower.contains("revert") {
        token_id_by_name("tool:rollback_micro_app").unwrap_or(11)
    } else if lower.contains("privacy") || lower.contains("ledger") || lower.contains("air-gap") {
        token_id_by_name("tool:check_privacy_ledger").unwrap_or(12)
    } else {
        token_id_by_name("tool:create_micro_app").unwrap_or(8)
    };

    let mut domain_toks = Vec::with_capacity(2);
    let domain_keywords: [(&str, &str); 15] = [
        ("migraine", "dom:migraine"),
        ("medication", "dom:medication"),
        ("symptom", "dom:symptom"),
        ("pomodoro", "dom:pomodoro"),
        ("focus", "dom:focus"),
        ("budget", "dom:budget"),
        ("expense", "dom:expense"),
        ("hydration", "dom:hydration"),
        ("water", "dom:hydration"),
        ("habit", "dom:habit"),
        ("workout", "dom:workout"),
        ("journal", "dom:journal"),
        ("fasting", "dom:fasting"),
        ("recovery", "dom:recovery"),
        ("hardware", "dom:hardware"),
    ];
    for &(kw, tok_str) in &domain_keywords {
        if lower.contains(kw) {
            if let Some(tid) = token_id_by_name(tok_str) {
                if !domain_toks.contains(&tid) {
                    domain_toks.push(tid);
                    if domain_toks.len() == 2 {
                        break;
                    }
                }
            }
        }
    }
    if domain_toks.is_empty() {
        if lower.contains("chart") || lower.contains("trend") || lower.contains("analytics") {
            domain_toks.push(token_id_by_name("dom:analytics").unwrap_or(93));
        } else {
            domain_toks.push(token_id_by_name("dom:general").unwrap_or(95));
        }
    }

    let mut out = Vec::with_capacity(16);
    out.push(BOS_TOKEN_ID);
    out.push(tool_tok);
    out.extend_from_slice(&domain_toks);

    if ui_slots > 0 && out.len() + 2 < DIFFUSION_MAX_SEQ_LEN {
        out.push(CLAUSE_UI_TOKEN_ID);
        let room = (DIFFUSION_MAX_SEQ_LEN - 1 - out.len()).min(ui_slots);
        out.resize(out.len() + room, MASK_TOKEN_ID);
    }
    if swl_slots > 0 && out.len() + 2 < DIFFUSION_MAX_SEQ_LEN {
        out.push(CLAUSE_SWL_TOKEN_ID);
        let room = (DIFFUSION_MAX_SEQ_LEN - 1 - out.len()).min(swl_slots);
        out.resize(out.len() + room, MASK_TOKEN_ID);
    }
    if guard_slots > 0 && out.len() + 2 < DIFFUSION_MAX_SEQ_LEN {
        out.push(CLAUSE_GUARD_TOKEN_ID);
        let room = (DIFFUSION_MAX_SEQ_LEN - 1 - out.len()).min(guard_slots);
        out.resize(out.len() + room, MASK_TOKEN_ID);
    }
    out.push(EOS_TOKEN_ID);
    out
}

// ---------------------------------------------------------------------------
// Subspace Initialization Helpers
// ---------------------------------------------------------------------------

fn build_token_embeddings() -> [[f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_VOCAB_SIZE] {
    let mut rows = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_VOCAB_SIZE];
    let mut rng = SplitMix64::new(0x5E1F_D1FF_2026_0001);

    for (tid, row) in rows.iter_mut().enumerate() {
        // Small zero-mean orthogonal basis on dims 96..128
        let mut ortho_sum = 0.0f32;
        for slot in row.iter_mut().take(DIFFUSION_HIDDEN_DIM).skip(ORTHO_START) {
            let v = rng.next_signed_unit() * 0.04;
            *slot = v;
            ortho_sum += v;
        }
        let ortho_mean = ortho_sum / ((DIFFUSION_HIDDEN_DIM - ORTHO_START) as f32);
        for slot in row.iter_mut().take(DIFFUSION_HIDDEN_DIM).skip(ORTHO_START) {
            *slot -= ortho_mean;
        }

        match tid as u32 {
            MASK_TOKEN_ID => {
                row[ROLE_IS_MASK] = 1.4;
            }
            PAD_TOKEN_ID | BOS_TOKEN_ID | EOS_TOKEN_ID | SEP_TOKEN_ID => {}
            CLAUSE_UI_TOKEN_ID => {
                row[ROLE_UI] = 1.2;
                row[ROLE_CLAUSE_MARKER] = 1.3;
            }
            CLAUSE_SWL_TOKEN_ID => {
                row[ROLE_SWL] = 1.2;
                row[ROLE_CLAUSE_MARKER] = 1.3;
            }
            CLAUSE_GUARD_TOKEN_ID => {
                row[ROLE_GUARD] = 1.2;
                row[ROLE_CLAUSE_MARKER] = 1.3;
            }
            8..=15 => {
                let idx = tid - 8;
                row[TOOL_DIM_START + idx] = 1.1;
                row[ROLE_IS_UNMASKED_CONTENT] = 0.4;
            }
            16..=23 => {
                row[ROLE_LAYOUT] = 1.0;
                row[ROLE_IS_UNMASKED_CONTENT] = 0.8;
            }
            24..=48 => {
                row[ROLE_UI] = 1.0;
                row[ROLE_IS_UNMASKED_CONTENT] = 1.2;
                if let Some(cap) = cap_dim_for_token(tid as u32) {
                    row[cap] = 1.3;
                }
            }
            49..=71 => {
                row[ROLE_SWL] = 1.0;
                row[ROLE_IS_UNMASKED_CONTENT] = 1.2;
                if let Some(cap) = cap_dim_for_token(tid as u32) {
                    row[cap] = 1.3;
                }
            }
            72..=79 => {
                row[ROLE_GUARD] = 1.0;
                row[ROLE_IS_UNMASKED_CONTENT] = 1.2;
                if let Some(cap) = cap_dim_for_token(tid as u32) {
                    row[cap] = 1.3;
                }
            }
            80..=95 => {
                let dom_idx = tid - 80;
                row[DOM_DIM_START + dom_idx] = 1.4;
            }
            96..=115 => {
                row[ROLE_SLOT] = 1.0;
                row[ROLE_IS_UNMASKED_CONTENT] = 0.9;
            }
            _ => {
                row[ROLE_IS_UNMASKED_CONTENT] = 0.8;
            }
        }
    }
    rows
}

fn cap_dim_for_token(tid: u32) -> Option<usize> {
    match tid {
        41 => Some(CAP_SLIDER),       // ui:Slider
        31 => Some(CAP_LINE_CHART),   // ui:LineChart
        44 => Some(CAP_CHECKLIST),    // ui:Checklist
        46 => Some(CAP_SEGMENTED),    // ui:SegmentedControl
        38 => Some(CAP_TIMER),        // ui:Timer
        42 => Some(CAP_PROGRESS_BAR), // ui:ProgressBar
        30 => Some(CAP_METRIC),       // ui:Metric
        43 => Some(CAP_BAR_CHART),    // ui:BarChart
        45 => Some(CAP_NUMBER_INPUT), // ui:NumberInput
        48 => Some(CAP_SEARCH_BAR),   // ui:SearchBar
        36 => Some(CAP_TOGGLE),       // ui:Toggle
        37 => Some(CAP_BUTTON),       // ui:Button
        32 => Some(CAP_LIST),         // ui:List
        34 => Some(CAP_FORM),         // ui:Form
        35 => Some(CAP_TEXT_INPUT),   // ui:TextInput
        40 => Some(CAP_TAB_GROUP),    // ui:TabGroup
        47 => Some(CAP_DATE_PICKER),  // ui:DatePicker
        27 => Some(CAP_CARD),         // ui:Card
        49 => Some(CAP_APPEND),       // act:AppendRecord
        55 => Some(CAP_SUMMARY),      // act:ComputeSummary
        57 => Some(CAP_EXPORT),       // act:ExportLocalFile
        52 => Some(CAP_TOGGLE_ACT),   // act:ToggleRecordField
        56 => Some(CAP_SPEAK),        // act:SpeakText
        75 => Some(CAP_GUARD_NET),    // guard:ForbidNetworkEgress
        76 => Some(CAP_GUARD_LOCAL),  // guard:RequireLocalStorageOnly
        74 => Some(CAP_GUARD_RANGE),  // guard:NumericRange
        78 => Some(CAP_PRIVACY),      // privacy:SovereignDeviceOnly
        _ => None,
    }
}

fn build_position_embeddings() -> [[f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_MAX_SEQ_LEN] {
    let mut rows = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_MAX_SEQ_LEN];
    for (pos, row) in rows.iter_mut().enumerate() {
        let theta1 = (pos as f32) * (std::f32::consts::PI / 8.0);
        let theta2 = (pos as f32) * (std::f32::consts::PI / 16.0);
        let theta_s = (pos as f32) * (std::f32::consts::PI / 32.0);
        row[POS_COS1] = theta1.cos() * 0.45;
        row[POS_SIN1] = theta1.sin() * 0.45;
        row[POS_COS2] = theta2.cos() * 0.45;
        row[POS_SIN2] = theta2.sin() * 0.45;
        row[POS_COS_SLOPE] = theta_s.cos() * 0.45;
        row[POS_SIN_SLOPE] = theta_s.sin() * 0.45;

        // Secondary positional harmonics on 70..96
        for k in 0..13 {
            let freq = (pos as f32) / (100.0f32).powf((k as f32) / 13.0);
            row[70 + 2 * k] = freq.cos() * 0.08;
            row[70 + 2 * k + 1] = freq.sin() * 0.08;
        }

        // Slot phase cycling across 4 orthogonal phase channels (60..64)
        row[PHASE_BASE + (pos % 4)] = 0.55;
    }
    rows
}

fn build_time_embeddings() -> [[f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_TIME_BUCKETS] {
    let mut rows = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_TIME_BUCKETS];
    for (bucket, row) in rows.iter_mut().enumerate() {
        // bucket = 15 is mask_ratio ~ 1.0 (early high-entropy step); bucket = 0 is mask_ratio ~ 0.0 (sharp final step).
        let noise_level = (bucket as f32) / ((DIFFUSION_TIME_BUCKETS - 1) as f32);
        let progress = 1.0 - noise_level;
        row[TIME_SHARPEN_DIM] = progress * 2.3 - 1.1;
    }
    rows
}

fn build_transformer_block(layer_idx: usize) -> DiffusionTransformerBlock {
    let mut rng = SplitMix64::new(0x5E1F_B10C_0000_0001u64 + (layer_idx as u64) * 97);

    let ln1_gamma = Box::new([1.0f32; DIFFUSION_HIDDEN_DIM]);
    let ln1_beta = Box::new([0.0f32; DIFFUSION_HIDDEN_DIM]);
    let ln2_gamma = Box::new([1.0f32; DIFFUSION_HIDDEN_DIM]);
    let ln2_beta = Box::new([0.0f32; DIFFUSION_HIDDEN_DIM]);

    let mut wq = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM];
    let mut wk = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM];
    let mut wv = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM];
    let mut wo = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM];

    // Head 0 (0..32): Global Domain & Tool Broadcaster
    wq[0][ROLE_IS_MASK] = 1.2;
    for d in 0..24 {
        wk[0][d] = 1.0;
        wv[d][d] = 1.0;
        wo[d][d] = if layer_idx == 0 { 0.85 } else { 0.45 };
    }

    // Head 1 (32..64): Immediately Preceding Clause-Marker Attention
    // Matches clause markers via ROLE_CLAUSE_MARKER and favors j in [i-4..i-1]
    // using cos((i - j - 2) * pi / 8) + 0.55 * sin((i - j) * pi / 32).
    let h1 = 32;
    let shift = 2.0 * (std::f32::consts::PI / 8.0);
    let cs = shift.cos();
    let sn = shift.sin();
    // cos((theta_i - shift) - theta_j) = cos(theta_i - shift)*cos(theta_j) + sin(theta_i - shift)*sin(theta_j)
    wq[h1][POS_COS1] = cs * 2.2;
    wq[h1][POS_SIN1] = sn * 2.2;
    wk[h1][POS_COS1] = 2.2;

    wq[h1 + 1][POS_SIN1] = cs * 2.2;
    wq[h1 + 1][POS_COS1] = -sn * 2.2;
    wk[h1 + 1][POS_SIN1] = 2.2;

    // Directional preceding-token term: sin((i - j) * pi / 32)
    wq[h1 + 2][POS_SIN_SLOPE] = 1.6;
    wk[h1 + 2][POS_COS_SLOPE] = 1.6;
    wq[h1 + 3][POS_COS_SLOPE] = -1.6;
    wk[h1 + 3][POS_SIN_SLOPE] = 1.6;

    // Strong gate requiring both Q=[MASK] and K=[CLAUSE_*]
    wq[h1 + 4][ROLE_IS_MASK] = 1.6;
    wk[h1 + 4][ROLE_CLAUSE_MARKER] = 2.2;

    // Copy ROLE_UI, ROLE_SWL, ROLE_GUARD (24..27) into head 1 outputs (32..35)
    wv[h1][ROLE_UI] = 1.0;
    wv[h1 + 1][ROLE_SWL] = 1.0;
    wv[h1 + 2][ROLE_GUARD] = 1.0;
    wo[ROLE_UI][h1] = if layer_idx == 0 { 1.35 } else { 0.65 };
    wo[ROLE_SWL][h1 + 1] = if layer_idx == 0 { 1.35 } else { 0.65 };
    wo[ROLE_GUARD][h1 + 2] = if layer_idx == 0 { 1.35 } else { 0.65 };

    // Head 2 (64..96): Anti-Duplicate Novelty Suppression
    // [MASK] queries attend to already-unmasked content tokens and subtract their CAP_* features.
    let h2 = 64;
    wq[h2][ROLE_IS_MASK] = 1.5;
    wk[h2][ROLE_IS_UNMASKED_CONTENT] = 1.8;
    for cap_off in 0..27 {
        wv[h2 + cap_off][CAP_BASE + cap_off] = 1.0;
        wo[CAP_BASE + cap_off][h2 + cap_off] = if layer_idx == 0 { -0.85 } else { -0.45 };
    }

    // Head 3 (96..128): SplitMix64 orthogonal subspace mixing (small residual gain)
    let h3 = 96;
    for r in 0..32 {
        for c in ORTHO_START..DIFFUSION_HIDDEN_DIM {
            wq[h3 + r][c] = rng.next_signed_unit() * 0.12;
            wk[h3 + r][c] = rng.next_signed_unit() * 0.12;
            wv[h3 + r][c] = rng.next_signed_unit() * 0.12;
            wo[c][h3 + r] = rng.next_signed_unit() * 0.04;
        }
    }

    // FFN (384 hidden units): conjunctive rules mapping (Domain, Role, Phase, AlreadyPresentCAP) -> CAP_*
    let mut w1 = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_FFN_DIM];
    let mut b1 = Box::new([-4.0f32; DIFFUSION_FFN_DIM]);
    let mut w2 = [[0.0f32; DIFFUSION_FFN_DIM]; DIFFUSION_HIDDEN_DIM];

    let mut rule_idx = 0usize;
    let mut add_rule =
        |doms: &[usize], role: usize, phase_opt: Option<usize>, cap: usize, gain: f32| {
            if rule_idx >= DIFFUSION_FFN_DIM {
                return;
            }
            for &d in doms {
                w1[rule_idx][DOM_DIM_START + d] = 1.60;
            }
            w1[rule_idx][role] = 0.70;
            for other_role in [ROLE_UI, ROLE_SWL, ROLE_GUARD] {
                if other_role != role {
                    w1[rule_idx][other_role] = -0.60;
                }
            }
            w1[rule_idx][ROLE_IS_MASK] = 0.35;
            // Head 2 writes negative CAP_* into masked positions when that CAP is already unmasked
            // elsewhere in the sequence, so positive weight on `cap` suppresses duplicates in Layer 0
            // and reinforces surviving winners in Layer 1!
            w1[rule_idx][cap] = 0.65;
            if let Some(p) = phase_opt {
                w1[rule_idx][PHASE_BASE + p] = 0.65;
                b1[rule_idx] = if doms.is_empty() { -1.85 } else { -3.55 };
            } else {
                b1[rule_idx] = if doms.is_empty() { -1.45 } else { -3.15 };
            }
            w2[cap][rule_idx] = if layer_idx == 0 {
                gain * 0.55
            } else {
                gain * 0.40
            };
            rule_idx += 1;
        };

    // Migraine / Symptom / Medication UI rules (phases 0..3 + backups)
    add_rule(&[0, 1, 2], ROLE_UI, Some(0), CAP_SLIDER, 1.35);
    add_rule(&[0, 1, 2], ROLE_UI, Some(1), CAP_LINE_CHART, 1.35);
    add_rule(&[0, 1, 2], ROLE_UI, Some(2), CAP_CHECKLIST, 1.35);
    add_rule(&[0, 1, 2], ROLE_UI, Some(3), CAP_SEGMENTED, 1.35);
    add_rule(&[0, 1, 2], ROLE_UI, None, CAP_LINE_CHART, 0.75);
    add_rule(&[0, 1, 2], ROLE_UI, None, CAP_CHECKLIST, 0.75);
    add_rule(&[0, 1, 2], ROLE_UI, None, CAP_SEGMENTED, 0.72);
    add_rule(&[0, 1, 2], ROLE_UI, None, CAP_SLIDER, 0.70);

    // Pomodoro / Focus UI rules
    add_rule(&[3, 4], ROLE_UI, Some(0), CAP_TIMER, 1.35);
    add_rule(&[3, 4], ROLE_UI, Some(1), CAP_PROGRESS_BAR, 1.35);
    add_rule(&[3, 4], ROLE_UI, Some(2), CAP_METRIC, 1.35);
    add_rule(&[3, 4], ROLE_UI, Some(3), CAP_BUTTON, 1.35);
    add_rule(&[3, 4], ROLE_UI, None, CAP_PROGRESS_BAR, 0.75);
    add_rule(&[3, 4], ROLE_UI, None, CAP_METRIC, 0.72);
    add_rule(&[3, 4], ROLE_UI, None, CAP_BUTTON, 0.70);
    add_rule(&[3, 4], ROLE_UI, None, CAP_TIMER, 0.68);

    // Budget / Expense UI rules
    add_rule(&[5, 6], ROLE_UI, Some(0), CAP_NUMBER_INPUT, 1.35);
    add_rule(&[5, 6], ROLE_UI, Some(1), CAP_BAR_CHART, 1.35);
    add_rule(&[5, 6], ROLE_UI, Some(2), CAP_SEARCH_BAR, 1.35);
    add_rule(&[5, 6], ROLE_UI, Some(3), CAP_LIST, 1.35);
    add_rule(&[5, 6], ROLE_UI, None, CAP_BAR_CHART, 0.75);
    add_rule(&[5, 6], ROLE_UI, None, CAP_SEARCH_BAR, 0.72);
    add_rule(&[5, 6], ROLE_UI, None, CAP_LIST, 0.70);
    add_rule(&[5, 6], ROLE_UI, None, CAP_NUMBER_INPUT, 0.68);

    // Hydration / Habit UI rules
    add_rule(&[7, 8], ROLE_UI, Some(0), CAP_PROGRESS_BAR, 1.35);
    add_rule(&[7, 8], ROLE_UI, Some(1), CAP_METRIC, 1.35);
    add_rule(&[7, 8], ROLE_UI, Some(2), CAP_TOGGLE, 1.35);
    add_rule(&[7, 8], ROLE_UI, Some(3), CAP_CHECKLIST, 1.35);
    add_rule(&[7, 8], ROLE_UI, None, CAP_METRIC, 0.75);
    add_rule(&[7, 8], ROLE_UI, None, CAP_TOGGLE, 0.72);
    add_rule(&[7, 8], ROLE_UI, None, CAP_CHECKLIST, 0.70);
    add_rule(&[7, 8], ROLE_UI, None, CAP_PROGRESS_BAR, 0.68);

    // Workout / Journal / Fasting / Recovery / Analytics / Hardware / General UI rules
    add_rule(&[9, 10, 11, 12], ROLE_UI, Some(0), CAP_FORM, 1.35);
    add_rule(&[9, 10, 11, 12], ROLE_UI, Some(1), CAP_LINE_CHART, 1.35);
    add_rule(&[9, 10, 11, 12], ROLE_UI, Some(2), CAP_METRIC, 1.35);
    add_rule(&[9, 10, 11, 12], ROLE_UI, Some(3), CAP_DATE_PICKER, 1.35);
    add_rule(&[13, 14, 15], ROLE_UI, Some(0), CAP_CARD, 1.35);
    add_rule(&[13, 14, 15], ROLE_UI, Some(1), CAP_BAR_CHART, 1.35);
    add_rule(&[13, 14, 15], ROLE_UI, Some(2), CAP_TAB_GROUP, 1.35);
    add_rule(&[13, 14, 15], ROLE_UI, Some(3), CAP_TEXT_INPUT, 1.35);

    // Domain-general SWL workflow rules (independent of specific domain dims)
    add_rule(&[], ROLE_SWL, Some(0), CAP_APPEND, 1.35);
    add_rule(&[], ROLE_SWL, Some(1), CAP_SUMMARY, 1.35);
    add_rule(&[], ROLE_SWL, Some(2), CAP_EXPORT, 1.35);
    add_rule(&[], ROLE_SWL, Some(3), CAP_SPEAK, 1.35);
    add_rule(&[], ROLE_SWL, None, CAP_SUMMARY, 0.78);
    add_rule(&[], ROLE_SWL, None, CAP_EXPORT, 0.75);
    add_rule(&[], ROLE_SWL, None, CAP_TOGGLE_ACT, 0.72);
    add_rule(&[], ROLE_SWL, None, CAP_APPEND, 0.70);

    // Domain-general Guardrail & Privacy rules (independent of specific domain dims)
    add_rule(&[], ROLE_GUARD, Some(0), CAP_GUARD_NET, 1.35);
    add_rule(&[], ROLE_GUARD, Some(1), CAP_GUARD_LOCAL, 1.35);
    add_rule(&[], ROLE_GUARD, Some(2), CAP_GUARD_RANGE, 1.35);
    add_rule(&[], ROLE_GUARD, Some(3), CAP_PRIVACY, 1.35);
    add_rule(&[], ROLE_GUARD, None, CAP_GUARD_LOCAL, 0.78);
    add_rule(&[], ROLE_GUARD, None, CAP_GUARD_NET, 0.76);
    add_rule(&[], ROLE_GUARD, None, CAP_GUARD_RANGE, 0.72);
    add_rule(&[], ROLE_GUARD, None, CAP_PRIVACY, 0.70);

    // Layer 1 time-sharpening FFN units: amplify dominant CAP_* signals as mask_ratio -> 0
    if layer_idx == 1 {
        for cap_off in 0..27 {
            if rule_idx >= DIFFUSION_FFN_DIM {
                break;
            }
            let cap = CAP_BASE + cap_off;
            w1[rule_idx][cap] = 1.40;
            w1[rule_idx][TIME_SHARPEN_DIM] = 1.85;
            w1[rule_idx][ROLE_IS_MASK] = 0.30;
            b1[rule_idx] = -1.85;
            w2[cap][rule_idx] = 2.80;
            rule_idx += 1;
        }
    }

    // Remaining FFN units: seeded SplitMix64 orthogonal mixing on dims 96..128
    while rule_idx < DIFFUSION_FFN_DIM {
        for c in ORTHO_START..DIFFUSION_HIDDEN_DIM {
            w1[rule_idx][c] = rng.next_signed_unit() * 0.10;
            w2[c][rule_idx] = rng.next_signed_unit() * 0.03;
        }
        b1[rule_idx] = -0.15;
        rule_idx += 1;
    }

    let (wq_q8, wq_scales) = quantize_rows_i8::<DIFFUSION_HIDDEN_DIM, DIFFUSION_HIDDEN_DIM>(&wq);
    let (wk_q8, wk_scales) = quantize_rows_i8::<DIFFUSION_HIDDEN_DIM, DIFFUSION_HIDDEN_DIM>(&wk);
    let (wv_q8, wv_scales) = quantize_rows_i8::<DIFFUSION_HIDDEN_DIM, DIFFUSION_HIDDEN_DIM>(&wv);
    let (wo_q8, wo_scales) = quantize_rows_i8::<DIFFUSION_HIDDEN_DIM, DIFFUSION_HIDDEN_DIM>(&wo);
    let (w1_q8, w1_scales) = quantize_rows_i8::<DIFFUSION_FFN_DIM, DIFFUSION_HIDDEN_DIM>(&w1);
    let (w2_q8, w2_scales) = quantize_rows_i8::<DIFFUSION_HIDDEN_DIM, DIFFUSION_FFN_DIM>(&w2);

    DiffusionTransformerBlock {
        ln1_gamma,
        ln1_beta,
        wq_q8,
        wq_scales,
        wk_q8,
        wk_scales,
        wv_q8,
        wv_scales,
        wo_q8,
        wo_scales,
        ln2_gamma,
        ln2_beta,
        w1_q8,
        w1_scales,
        b1,
        w2_q8,
        w2_scales,
    }
}

fn build_lm_head() -> [[f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_VOCAB_SIZE] {
    let mut rows = [[0.0f32; DIFFUSION_HIDDEN_DIM]; DIFFUSION_VOCAB_SIZE];
    let mut rng = SplitMix64::new(0x5E1F_4EAD_2026_0099);

    for (tid, row) in rows.iter_mut().enumerate() {
        for slot in row.iter_mut().take(DIFFUSION_HIDDEN_DIM).skip(ORTHO_START) {
            *slot = rng.next_signed_unit() * 0.04;
        }
        match tid as u32 {
            0..=7 => {}
            8..=15 => {
                row[TOOL_DIM_START + (tid - 8)] = 0.8;
            }
            16..=23 => {
                row[ROLE_LAYOUT] = 0.7;
            }
            24..=48 => {
                row[ROLE_UI] = 0.40;
                if let Some(cap) = cap_dim_for_token(tid as u32) {
                    row[cap] = 1.45;
                    row[TIME_SHARPEN_DIM] = 0.15;
                } else {
                    row[ROLE_UI] = 0.15;
                }
            }
            49..=71 => {
                row[ROLE_SWL] = 0.40;
                if let Some(cap) = cap_dim_for_token(tid as u32) {
                    row[cap] = 1.45;
                    row[TIME_SHARPEN_DIM] = 0.15;
                } else {
                    row[ROLE_SWL] = 0.15;
                }
            }
            72..=79 => {
                row[ROLE_GUARD] = 0.40;
                if let Some(cap) = cap_dim_for_token(tid as u32) {
                    row[cap] = 1.45;
                    row[TIME_SHARPEN_DIM] = 0.15;
                } else {
                    row[ROLE_GUARD] = 0.15;
                }
            }
            80..=95 => {
                row[DOM_DIM_START + (tid - 80)] = 0.9;
            }
            96..=115 => {
                row[ROLE_SLOT] = 0.5;
            }
            _ => {}
        }
    }
    rows
}

// ---------------------------------------------------------------------------
// Quantization, Math & PRNG Utilities
// ---------------------------------------------------------------------------

fn quantize_rows_i8<const ROWS: usize, const COLS: usize>(
    rows: &[[f32; COLS]; ROWS],
) -> (Box<[[i8; COLS]; ROWS]>, Box<[f32; ROWS]>) {
    let mut q = Box::new([[0i8; COLS]; ROWS]);
    let mut scales = Box::new([0.0f32; ROWS]);
    for (r_idx, src) in rows.iter().enumerate() {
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
fn add_dequant_row(row: &[i8; DIFFUSION_HIDDEN_DIM], scale: f32, dst: &mut [f32]) {
    if scale.abs() < 1e-9 {
        return;
    }
    for (d, &w) in dst.iter_mut().zip(row.iter()) {
        *d += (w as f32) * scale;
    }
}

#[inline]
fn matvec_i8_128(
    mat: &[[i8; DIFFUSION_HIDDEN_DIM]; DIFFUSION_HIDDEN_DIM],
    scales: &[f32; DIFFUSION_HIDDEN_DIM],
    x: &[f32],
    out: &mut [f32],
) {
    for r in 0..DIFFUSION_HIDDEN_DIM {
        let s = scales[r];
        if s.abs() < 1e-9 {
            out[r] = 0.0;
            continue;
        }
        let row = &mat[r];
        let mut acc = 0.0f32;
        for c in 0..DIFFUSION_HIDDEN_DIM {
            acc += (row[c] as f32) * x[c];
        }
        out[r] = acc * s;
    }
}

#[inline]
fn layer_norm_into(x: &[f32], gamma: &[f32], beta: &[f32], out: &mut [f32]) {
    let n = x.len() as f32;
    let mean = x.iter().sum::<f32>() / n;
    let var = x
        .iter()
        .map(|&v| {
            let d = v - mean;
            d * d
        })
        .sum::<f32>()
        / n;
    let inv_std = 1.0f32 / (var + 1e-5).sqrt();
    for i in 0..x.len() {
        out[i] = ((x[i] - mean) * inv_std) * gamma[i] + beta[i];
    }
}

#[inline]
fn gelu(x: f32) -> f32 {
    0.5 * x * (1.0 + (0.797_884_6 * (x + 0.044_715 * x * x * x)).tanh())
}

fn best_content_token_and_entropy(logits: &[f32]) -> (u32, f32, f32) {
    // Only content tokens (8..128) are eligible predictions for [MASK] slots;
    // special non-content tokens 0..8 ([MASK], [PAD], [BOS], [EOS], [SEP], [CLAUSE_*]) are suppressed.
    let mut max_logit = f32::NEG_INFINITY;
    for &l in logits.iter().skip(8) {
        if l > max_logit {
            max_logit = l;
        }
    }

    let mut probs = [0.0f32; DIFFUSION_VOCAB_SIZE];
    let mut sum_exp = 0.0f32;
    for (idx, &l) in logits.iter().enumerate().skip(8) {
        let e = (l - max_logit).exp();
        probs[idx] = e;
        sum_exp += e;
    }
    let inv_sum = 1.0f32 / sum_exp.max(1e-12);

    let mut best_tok = 8u32;
    let mut best_prob = -1.0f32;
    let mut entropy = 0.0f32;
    for (idx, p_slot) in probs.iter_mut().enumerate().skip(8) {
        let p = *p_slot * inv_sum;
        *p_slot = p;
        if p > 1e-12 {
            entropy -= p * p.ln();
        }
        if p > best_prob {
            best_prob = p;
            best_tok = idx as u32;
        }
    }
    (best_tok, best_prob, entropy)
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
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn masked_diffusion_weight_footprint_is_within_512_kib() {
        let model = MaskedDiffusionModel::new();
        let bytes = model.weight_footprint_bytes();
        assert!(
            bytes > 200 * 1024 && bytes <= DIFFUSION_MAX_FOOTPRINT_BYTES,
            "masked diffusion weights must stay > 200 KiB and <= 512 KiB, got {bytes} B"
        );
        assert_eq!(model.parameter_count(), 372_736);
        assert_eq!(bytes, 388_416);
        assert!(model.activation_footprint_bytes(16) > 0);
    }

    #[test]
    fn cosine_schedule_is_monotonically_decreasing_and_ends_at_zero() {
        for k in [1usize, 2, 4, 8, 16] {
            let mut prev = cosine_mask_ratio(0, k);
            assert!((prev - 1.0).abs() < 1e-6);
            for s in 1..=k {
                let cur = cosine_mask_ratio(s, k);
                assert!(
                    cur < prev,
                    "cosine_mask_ratio must strictly decrease for K={k}, step={s}: prev={prev}, cur={cur}"
                );
                prev = cur;
            }
            assert!((prev - 0.0).abs() < 1e-6);
        }
    }

    #[test]
    fn denoise_is_strictly_deterministic_across_runs() {
        let model = MaskedDiffusionModel::global();
        let prompt = encode_voice_prompt_template(
            "Build me a private migraine symptom and medication tracker",
            3,
            2,
            2,
        );
        for k in [4usize, 8] {
            let a = model.denoise_steps(&prompt, k).expect("run A");
            let b = model.denoise_steps(&prompt, k).expect("run B");
            assert_eq!(a.tokens, b.tokens);
            assert_eq!(a.confidences, b.confidences);
            assert_eq!(a.initial_masked_count, b.initial_masked_count);
            assert_eq!(a.step_traces.len(), b.step_traces.len());
            for (ta, tb) in a.step_traces.iter().zip(b.step_traces.iter()) {
                assert_eq!(ta.unmasked_this_step, tb.unmasked_this_step);
                assert_eq!(ta.remaining_masked, tb.remaining_masked);
                assert_eq!(ta.mean_unmasked_confidence, tb.mean_unmasked_confidence);
                assert_eq!(ta.mean_entropy_nats, tb.mean_entropy_nats);
            }
        }
    }

    #[test]
    fn denoise_converges_from_all_masked_slots_for_k_1_2_4_8() {
        let model = MaskedDiffusionModel::global();
        let migraine = encode_voice_prompt_template(
            "Create a private migraine tracker with pain slider and trend chart",
            3,
            2,
            2,
        );
        let pomodoro =
            encode_voice_prompt_template("Create a 25 minute pomodoro focus sprint timer", 3, 2, 2);
        let budget =
            encode_voice_prompt_template("Create a private budget and expense tracker", 3, 2, 2);

        for k in [1usize, 2, 4, 8] {
            let res_m = model.denoise_steps(&migraine, k).expect("migraine");
            assert_eq!(res_m.step_traces.len(), k);
            assert!(!res_m.tokens.contains(&MASK_TOKEN_ID));
            assert!(!res_m.tokens.contains(&PAD_TOKEN_ID));
            assert_eq!(res_m.step_traces.last().unwrap().remaining_masked, 0);
            assert!(
                res_m.token_names.iter().any(|t| matches!(
                    t.as_str(),
                    "ui:Slider" | "ui:LineChart" | "ui:Checklist" | "ui:SegmentedControl"
                )),
                "migraine UI tokens should align for K={k}: {:?}",
                res_m.token_names
            );
            assert!(
                res_m.token_names.iter().any(|t| t.starts_with("act:")),
                "migraine SWL tokens should include act:* for K={k}: {:?}",
                res_m.token_names
            );
            assert!(
                res_m
                    .token_names
                    .iter()
                    .any(|t| t.starts_with("guard:") || t.starts_with("privacy:")),
                "migraine guardrail tokens should align for K={k}: {:?}",
                res_m.token_names
            );

            let res_p = model.denoise_steps(&pomodoro, k).expect("pomodoro");
            assert!(!res_p.tokens.contains(&MASK_TOKEN_ID));
            assert!(
                res_p
                    .token_names
                    .iter()
                    .any(|t| matches!(t.as_str(), "ui:Timer" | "ui:ProgressBar" | "ui:Metric")),
                "pomodoro UI tokens should align for K={k}: {:?}",
                res_p.token_names
            );

            let res_b = model.denoise_steps(&budget, k).expect("budget");
            assert!(!res_b.tokens.contains(&MASK_TOKEN_ID));
            assert!(
                res_b.token_names.iter().any(|t| matches!(
                    t.as_str(),
                    "ui:NumberInput" | "ui:BarChart" | "ui:SearchBar"
                )),
                "budget UI tokens should align for K={k}: {:?}",
                res_b.token_names
            );
        }
    }

    #[test]
    fn multi_step_unmasking_suppresses_duplicates_and_respects_cosine_budget() {
        let model = MaskedDiffusionModel::global();
        let prompt = encode_voice_prompt_template(
            "Build a private migraine tracker with charts and checklists",
            4,
            2,
            2,
        );
        let res1 = model.denoise_steps(&prompt, 1).expect("K=1");
        let res4 = model.denoise_steps(&prompt, 4).expect("K=4");

        let total_unmasked: usize = res4.step_traces.iter().map(|t| t.unmasked_this_step).sum();
        assert_eq!(total_unmasked, res4.initial_masked_count);
        for w in res4.step_traces.windows(2) {
            assert!(w[0].masked_before >= w[1].masked_before);
            assert!(w[0].unmask_fraction <= w[1].unmask_fraction + 1e-6);
        }
        assert!(res4.entropy_reduction_nats >= 0.0);

        let unique_ui_1: HashSet<&str> = res1
            .token_names
            .iter()
            .filter(|t| t.starts_with("ui:"))
            .map(|s| s.as_str())
            .collect();
        let unique_ui_4: HashSet<&str> = res4
            .token_names
            .iter()
            .filter(|t| t.starts_with("ui:"))
            .map(|s| s.as_str())
            .collect();
        assert!(
            unique_ui_4.len() >= unique_ui_1.len() && unique_ui_4.len() >= 3,
            "K=4 should retain high UI diversity: K1={unique_ui_1:?}, K4={unique_ui_4:?}"
        );
    }

    #[test]
    fn unmasked_prompt_prefix_tokens_are_preserved_unchanged() {
        let model = MaskedDiffusionModel::global();
        let prompt = encode_voice_prompt_template("Create a hydration habit tracker", 3, 2, 1);
        let res = model.denoise_steps(&prompt, 4).expect("denoise");
        for (idx, &orig) in prompt.iter().enumerate() {
            if orig != MASK_TOKEN_ID {
                assert_eq!(res.tokens[idx], orig);
                assert_eq!(res.confidences[idx], 1.0);
            }
        }
    }

    #[test]
    fn telemetry_fields_are_populated_and_honest() {
        let model = MaskedDiffusionModel::global();
        let prompt = encode_voice_prompt_template("Create a private budget log", 2, 2, 2);
        let res = model.denoise_steps(&prompt, 4).expect("denoise");
        assert_eq!(res.model_footprint_bytes, model.weight_footprint_bytes());
        assert_eq!(
            res.activation_footprint_bytes,
            model.activation_footprint_bytes(prompt.len())
        );
        assert_eq!(res.hidden_dim, DIFFUSION_HIDDEN_DIM);
        assert_eq!(res.vocab_size, DIFFUSION_VOCAB_SIZE);
        assert_eq!(res.weight_init_mode, WEIGHT_INIT_MODE);
        assert!(res.us_per_token >= 0.0);
        let step_sum: u64 = res.step_traces.iter().map(|t| t.step_latency_us).sum();
        assert!(step_sum <= res.total_latency_us + 250);
    }

    #[test]
    fn edge_cases_empty_already_unmasked_invalid_token_and_bad_steps() {
        let model = MaskedDiffusionModel::global();
        assert!(matches!(
            model.denoise_steps(&[], 4),
            Err(MaskedDiffusionError::EmptyInput)
        ));

        let too_long = vec![MASK_TOKEN_ID; DIFFUSION_MAX_SEQ_LEN + 1];
        assert!(matches!(
            model.denoise_steps(&too_long, 4),
            Err(MaskedDiffusionError::SequenceTooLong { .. })
        ));

        assert!(matches!(
            model.denoise_steps(&[BOS_TOKEN_ID, MASK_TOKEN_ID], 0),
            Err(MaskedDiffusionError::InvalidStepCount { .. })
        ));
        assert!(matches!(
            model.denoise_steps(&[BOS_TOKEN_ID, MASK_TOKEN_ID], DIFFUSION_MAX_STEPS + 1),
            Err(MaskedDiffusionError::InvalidStepCount { .. })
        ));
        assert!(matches!(
            model.denoise_steps(&[BOS_TOKEN_ID, 128], 2),
            Err(MaskedDiffusionError::InvalidTokenId {
                position: 1,
                token_id: 128,
                vocab_size: 128
            })
        ));

        let unmasked = [BOS_TOKEN_ID, 8, 80, EOS_TOKEN_ID];
        let res = model
            .denoise_steps(&unmasked, 4)
            .expect("already unmasked should succeed");
        assert_eq!(res.tokens, unmasked);
        assert_eq!(res.initial_masked_count, 0);
        assert_eq!(res.step_traces.len(), 4);
        assert!(res
            .step_traces
            .iter()
            .all(|t| t.unmasked_this_step == 0 && t.remaining_masked == 0));

        let via_helper = model
            .denoise_with_masked_slots(&[BOS_TOKEN_ID, 8, 80, CLAUSE_UI_TOKEN_ID], 2, 2)
            .expect("masked slots helper");
        assert_eq!(via_helper.initial_masked_count, 2);
        assert!(!via_helper.tokens.contains(&MASK_TOKEN_ID));
    }

    #[test]
    fn vocab_roundtrip_and_prompt_encoder_coverage() {
        let vocab = vocab_tokens();
        assert_eq!(vocab.len(), DIFFUSION_VOCAB_SIZE);
        let mut seen = HashSet::new();
        for (idx, &name) in vocab.iter().enumerate() {
            assert!(!name.is_empty());
            assert!(seen.insert(name), "duplicate vocab token {name}");
            assert_eq!(token_name(idx as u32), Some(name));
            assert_eq!(token_id_by_name(name), Some(idx as u32));
        }
        assert_eq!(token_name(DIFFUSION_VOCAB_SIZE as u32), None);
        assert_eq!(token_id_by_name("nonexistent:token"), None);
    }

    #[test]
    fn diffusion_result_and_json_explicitly_tag_deterministic_prior_only_and_no_learned_weights() {
        let model = MaskedDiffusionModel::global();
        let prompt = encode_voice_prompt_template("Create a private migraine tracker", 2, 2, 2);
        let res = model.denoise_steps(&prompt, 4).expect("denoise");

        assert_eq!(res.execution_posture, "deterministic_prior_only");
        assert!(!res.learned_weights_loaded);
        assert_eq!(DIFFUSION_EXECUTION_POSTURE, "deterministic_prior_only");
        assert!(!std::hint::black_box(DIFFUSION_LEARNED_WEIGHTS_LOADED));

        let json_str = res
            .to_json_string()
            .expect("serialize DiffusionDenoiseResult JSON");
        assert!(json_str.contains("\"execution_posture\":\"deterministic_prior_only\""));
        assert!(json_str.contains("\"learned_weights_loaded\":false"));

        let val: serde_json::Value =
            serde_json::from_str(&json_str).expect("parse DiffusionDenoiseResult JSON");
        assert_eq!(
            val.get("execution_posture").and_then(|v| v.as_str()),
            Some("deterministic_prior_only")
        );
        assert_eq!(
            val.get("learned_weights_loaded").and_then(|v| v.as_bool()),
            Some(false)
        );

        let roundtrip: DiffusionDenoiseResult =
            serde_json::from_str(&json_str).expect("deserialize DiffusionDenoiseResult JSON");
        assert_eq!(roundtrip, res);

        // Regression test for repeating f64 latency quotients (e.g. 197918 / 13 = 15224.461538461539)
        // that differed by 1 ULP under serde_json's approximate float parser without `float_roundtrip`.
        let mut boundary_res = res.clone();
        boundary_res.total_latency_us = 197_918;
        boundary_res.us_per_token =
            boundary_res.total_latency_us as f64 / boundary_res.tokens.len() as f64;
        let boundary_json = boundary_res
            .to_json_string()
            .expect("serialize boundary DiffusionDenoiseResult JSON");
        let boundary_roundtrip: DiffusionDenoiseResult =
            serde_json::from_str(&boundary_json).expect("deserialize boundary JSON");
        assert_eq!(boundary_roundtrip, boundary_res);
    }
}
