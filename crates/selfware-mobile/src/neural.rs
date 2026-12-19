//! Live On-Device Dual-Tier Neural Engine Orchestrator (`FunctionGemma 270M` + `LFM3-1.7B GSQ-RCO`).
//!
//! Coordinates the real pure-Rust GGUF engines compiled inside [`crate::engine`]
//! with strict privacy verification, honest inference-mode reporting
//! (`AGENTS.md` Rule 3), RAM-aware residency policies (`SingleResidentSwap` on
//! `<= 4 GB` phones vs `DualResident` on `>= 6 GB` devices), 4-bit
//! `RotatedQ4_0` KV caching, bounded 1-retry JSON self-repair, and real OS
//! lifecycle hooks wired directly to [`crate::engine::gpu_metal`] and
//! `advise_release_weight_pages()`.

#[cfg(any(not(unix), target_os = "linux", target_os = "android", test))]
use std::fs;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tracing::{info, warn};

use crate::engine::gguf_preflight::{inspect_gguf_reader, KvCacheDtype};
use crate::engine::{
    assess_medgemma_e4b_capability, format_chat_prompt_for_arch, inspect_gguf_file,
    is_gpu_backgrounded, medgemma_e4b_fits_budget, pause_gpu_for_background,
    resume_gpu_from_background, EngineKind, Gemma4GenerationOutput, Gemma4MultimodalInput,
    GgufModelFile, GgufPreflight, HardwareProfile, KvPrecision, MedGemmaE4bCapability,
    MedGemmaE4bResidencyTier, MetalLifecycleGuard, MobileThermalLevel, NativeBonsaiEngine,
    NativeCausalModel, NativeChatMessage, NativeGemma3Engine, NativeGemma4Engine,
    NativeInferenceError, NativeInkling2Engine, NativeLfm3Engine, NativeStreamResult,
};
use crate::grammar::{
    normalize_lfm3_bundle_json, GrammarMaskStats, MicroAppGrammarMask, MicroAppGrammarVocab,
};
use crate::micro_app::{validate_micro_app_bundle, MicroAppBundle};
use crate::privacy::{
    find_pinned_model, is_desktop_only_model, open_and_verify_bundled_functiongemma_fd,
    open_and_verify_model_file_against_digest, open_and_verify_pinned_model_fd,
    read_and_verify_model_fd_immutable, relocate_and_reverify_model_file,
    verify_functiongemma_onnx_gqa_dir, write_and_verify_model_artifact_capped, EgressPurpose,
    PrivacyError, PrivacyLedger, PrivacyMode, VerifiedModelBadge, FUNCTIONGEMMA_BUNDLED_MODEL_ID,
    FUNCTIONGEMMA_ONNX_GQA_MODEL_ID, MEDGEMMA_E4B_MODEL_ID, PINNED_FUNCTIONGEMMA_BUNDLED_VARIANTS,
};
use crate::voice_router::{
    build_promptless_v4_4_router_prompt, build_promptless_v4_5_router_prompt,
    classify_device_group_id, extract_first_json_object, is_zero_tool_safety_abstention,
    mobile_kv_precision_label as canonical_kv_precision_label, parse_functiongemma_call_chain,
    plan_mobile_runtime, recommend_mobile_builder_kv_precision,
    recommend_mobile_router_kv_precision, route_voice_intent_deterministic_with_active,
    validate_mobile_tool_call, MobileDeviceProfile, MobileToolName, ModelTier,
    ParsedFunctionGemmaCall, PqIdentityContextTag, RoutedSubstrateCommand, RoutedVoiceCommand,
    SystemTelemetryTag, ThermalState, UserPreferenceTag, UxContextSnapshot, VisionContextDigest,
    COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT, FUNCTIONGEMMA_MOBILE_TOOLS, MOBILE_KV_PRECISION,
    TIER1_ROUTER_MODEL_ID, TIER2_BUILDER_MODEL_ID, TIER2_SLQ_BUILDER_MODEL_ID,
};

/// Pinned GGUF filename for Tier 1 FunctionGemma 270M IT router.
pub const ROUTER_GGUF_FILENAME: &str = "functiongemma-270m-it-UD-Q6_K_XL.gguf";

/// Pre-bundled surgical ONNX-GQA GGUF filename staged inside iOS `.app/Models/` or Android `assets/models/`.
pub const ROUTER_BUNDLED_GGUF_FILENAME: &str = "functiongemma-270m-it-bundled.gguf";

/// Pinned ONNX-GQA filename for `onnx-community/functiongemma-270m-it-ONNX-GQA` (`model_q4f16.onnx`).
pub const ROUTER_ONNX_GQA_FILENAME: &str = "model_q4f16.onnx";

/// Pinned GGUF filename for default Tier 2 LFM3-1.7B GSQ-RCO (954 MiB) builder.
pub const BUILDER_1GB_GGUF_FILENAME: &str = "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf";

/// Pinned GGUF filename for flagship Tier 2 LFM3-1.7B GSQ+SLQ (1.59 GB) builder.
pub const BUILDER_SLQ_GGUF_FILENAME: &str = "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf";

/// Canonical model identifier for Tier 3 Ternary-Bonsai-2.5-27B (`PTQ1_0`, 5.58 GiB).
pub const BONSAI_27B_MODEL_ID: &str = "ternary-bonsai-2.5-27b-ptq1";

/// Pinned GGUF filename for Tier 3 Ternary-Bonsai-2.5-27B (`PTQ1_0`, 5.58 GiB).
pub const BONSAI_27B_GGUF_FILENAME: &str = "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf";

/// Exact pinned GGUF byte size for Ternary-Bonsai-2.5-27B (`PTQ1_0`).
pub const BONSAI_27B_SIZE_BYTES: u64 = 5_993_834_848;

/// Canonical model identifier for Tier 4 Inkling-2-Mini GSQ-RCO (`Q2_K_XL`, 9.12 GiB).
pub const INKLING_2_MINI_MODEL_ID: &str = "inkling-2-mini-gsq-rco-q2k-xl";

/// Pinned GGUF filename for Tier 4 Inkling-2-Mini GSQ-RCO (`Q2_K_XL`, 9.12 GiB).
pub const INKLING_2_MINI_GGUF_FILENAME: &str = "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf";

/// Exact pinned GGUF byte size for Inkling-2-Mini GSQ-RCO (`Q2_K_XL`).
pub const INKLING_2_MINI_SIZE_BYTES: u64 = 9_792_516_224;

/// Minimum allowed explicit `max_context` override (`P1 #7`).
pub const MIN_MAX_CONTEXT_OVERRIDE: usize = 128;

fn truncate_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if max_bytes >= s.len() {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Construct a bounded LFM3 self-repair prompt whose measured token count fits within
/// `max_prompt_tokens` (`effective_ctx - min_decode_tokens`), truncating `out1` and `first_err`
/// on UTF-8 boundaries when necessary (`P1/P2 #8`, `AGENTS.md` Rule 4).
pub(crate) fn build_fitted_lfm3_repair_prompt(
    system_content: &str,
    user_content: &str,
    out1: &str,
    first_err: &str,
    prime: &str,
    max_prompt_tokens: usize,
    encode_len: impl Fn(&str) -> usize,
) -> (String, usize) {
    let format_candidate = |cand_out1: &str, cand_err: &str| -> String {
        let repair_messages = vec![
            NativeChatMessage::new("system", system_content.to_string()),
            NativeChatMessage::new("user", user_content.to_string()),
            NativeChatMessage::new("assistant", cand_out1.to_string()),
            NativeChatMessage::new(
                "user",
                format!(
                    "Your previous JSON failed strict validation with error:\n{cand_err}\n\
                     Output ONLY the corrected, complete MicroAppBundle JSON object with no prose or markdown fences."
                ),
            ),
        ];
        let mut p = format_chat_prompt_for_arch("lfm3", &repair_messages, None);
        p.push_str(prime);
        p
    };

    let full = format_candidate(out1, first_err);
    let full_tokens = encode_len(&full);
    if full_tokens <= max_prompt_tokens {
        return (full, full_tokens);
    }

    // 1. Check whether truncating `out1` alone (while keeping a concise `first_err` up to 512 B) fits.
    let concise_err = if first_err.len() > 512 {
        format!("{}...[truncated]", truncate_utf8_prefix(first_err, 512))
    } else {
        first_err.to_string()
    };
    let min_out1_prompt = format_candidate("", &concise_err);
    let min_out1_tokens = encode_len(&min_out1_prompt);
    if min_out1_tokens <= max_prompt_tokens {
        let mut lo = 0usize;
        let mut hi = out1.len();
        let mut best_prompt = min_out1_prompt;
        let mut best_tokens = min_out1_tokens;
        while lo + 8 < hi {
            let mid = lo + (hi - lo) / 2;
            let prefix = truncate_utf8_prefix(out1, mid);
            let cand_out1 = if prefix.len() < out1.len() {
                format!("{prefix}...[truncated]")
            } else {
                prefix.to_string()
            };
            let cand_prompt = format_candidate(&cand_out1, &concise_err);
            let cand_tokens = encode_len(&cand_prompt);
            if cand_tokens <= max_prompt_tokens {
                lo = mid;
                best_prompt = cand_prompt;
                best_tokens = cand_tokens;
            } else {
                hi = mid;
            }
        }
        return (best_prompt, best_tokens);
    }

    // 2. `out1 = ""` still exceeded budget; binary-search `first_err` truncation down to `""`.
    let bare_prompt = format_candidate("", "");
    let bare_tokens = encode_len(&bare_prompt);
    if bare_tokens > max_prompt_tokens {
        return (bare_prompt, bare_tokens);
    }
    let mut lo = 0usize;
    let mut hi = concise_err.len();
    let mut best_prompt = bare_prompt;
    let mut best_tokens = bare_tokens;
    while lo + 4 < hi {
        let mid = lo + (hi - lo) / 2;
        let prefix = truncate_utf8_prefix(&concise_err, mid);
        let cand_prompt = format_candidate("", prefix);
        let cand_tokens = encode_len(&cand_prompt);
        if cand_tokens <= max_prompt_tokens {
            lo = mid;
            best_prompt = cand_prompt;
            best_tokens = cand_tokens;
        } else {
            hi = mid;
        }
    }
    (best_prompt, best_tokens)
}

/// Exact pinned SHA-256 hex digest for Inkling-2-Mini GSQ-RCO (`Q2_K_XL`).
pub const INKLING_2_MINI_SHA256: &str =
    "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0";

/// OS/Jetsam/LMK safety reserve (MiB) kept free above GGUF model + KV + scratch footprints.
pub const MOBILE_SAFETY_RESERVE_MB: u64 = 384;

/// Default maximum KV context window for the FunctionGemma 270M IT router.
const ROUTER_MAX_CONTEXT: usize = 4_096;

/// Maximum completion token budget for a single FunctionGemma 270M IT router tool call.
///
/// Streaming terminates immediately on `<end_function_call>`, `<end_of_turn>`, or `<eos>`
/// (typically 18–35 tokens), so 192 tokens provides ample headroom for verbose multi-field
/// `create_micro_app` / `run_micro_app_action` payloads without adding latency.
pub const ROUTER_MAX_TOKENS: usize = 192;

/// Maximum completion token budget for a Promptless v4.4+ bounded multi-step chain (2–3 calls).
pub const ROUTER_CHAIN_MAX_TOKENS: usize = 256;

/// Hard upper bound on sequential tool calls permitted in a single voice utterance.
pub const MAX_CHAIN_STEPS: usize = 3;

/// Default minimum decode token headroom reserved for LFM3 Micro-App JSON synthesis (`P2 #10a`, `AGENTS.md` Rule 4).
pub const DEFAULT_SYNTHESIS_DECODE_RESERVE_TOKENS: usize = 256;

/// Minimum decode token headroom reserved for FunctionGemma 270M voice tool routing (`P2 #10a`, `AGENTS.md` Rule 4).
pub const DEFAULT_ROUTER_DECODE_RESERVE_TOKENS: usize = 32;

/// Minimum decode token headroom reserved for MedGemma 2 E4B clinical triage/overview generation (`P2 #10a`, `AGENTS.md` Rule 4).
pub const DEFAULT_MEDGEMMA_DECODE_RESERVE_TOKENS: usize = 64;

/// KV-cache precision for the Tier 1 FunctionGemma 270M IT router (`n_head_kv = 1`).
///
/// FunctionGemma-270M is a single-KV-head MQA model whose entire `Q8_0` KV cache
/// at `ROUTER_MAX_CONTEXT` is only ~11 MiB (5.2 MiB at 2K context, 3.76x smaller
/// than F32) and maps cleanly to `F16` on Apple Metal Single-CB. Using 8-bit `Q8_0`
/// avoids the 10-18 logit 4-bit MQA quantization drift observed with `RotatedQ4_0`
/// on 270M single-head attention while keeping the 1.7B LFM3 builder (`n_head_kv = 8`,
/// up to 32K context) on GSQ 4-bit (`GsqQ4_0`) or `TurboQuantK3V2`.
pub const ROUTER_KV_PRECISION: KvPrecision = KvPrecision::Q8_0;

/// Format a [`KvPrecision`] as its canonical lowercase CLI/wire label (`"gsq_q4_0"`,
/// `"turboquant_k3v2"`, `"rotated_q4_0"`, `"rotated_q4k2v"`, `"rotated_q2_0"`, `"q8_0"`,
/// `"f16"`, `"f32"`).
pub const fn mobile_kv_precision_label(precision: KvPrecision) -> &'static str {
    match precision {
        KvPrecision::F32 => "f32",
        KvPrecision::F16 => "f16",
        KvPrecision::Q8_0 => "q8_0",
        KvPrecision::GsqQ4_0 => "gsq_q4_0",
        KvPrecision::RotatedQ4_0 => "rotated_q4_0",
        KvPrecision::RotatedQ4K2V => "rotated_q4k2v",
        KvPrecision::TurboQuantK3V2 => "turboquant_k3v2",
        KvPrecision::RotatedQ2_0 => "rotated_q2_0",
    }
}

/// Parse a user- or wire-supplied mobile KV-cache precision string into a [`KvPrecision`].
///
/// Accepts GSQ 4-bit aliases (`"gsq"`, `"gsq_q4_0"`, `"gsq4"`, `"gsqq4_0"`, `"gsq-q4-0"`,
/// `"gsq_q4"`, `"q4_gsq"`, `"q4_salient"`), TurboQuant (`"turboquant_k3v2"`,
/// `"turboquantk3v2"`, `"turboquant"`), FWHT 4-bit (`"rotated_q4_0"`, `"rotatedq4_0"`),
/// and all standard [`KvPrecision::from_cli_str`] forms (case-insensitive).
pub fn parse_mobile_kv_precision(raw: &str) -> Option<KvPrecision> {
    let norm = raw.trim().to_ascii_lowercase();
    match norm.as_str() {
        "gsq" | "gsq_q4_0" | "gsq4" | "gsqq4_0" | "gsq-q4-0" | "gsq_q4" | "gsq-q4" | "q4_gsq"
        | "q4_salient" => Some(KvPrecision::GsqQ4_0),
        "turboquant_k3v2" | "turboquantk3v2" | "turboquant" => Some(KvPrecision::TurboQuantK3V2),
        "rotated_q4_0" | "rotatedq4_0" => Some(KvPrecision::RotatedQ4_0),
        "rotated_q4k2v" | "rotatedq4k2v" => Some(KvPrecision::RotatedQ4K2V),
        "rotated_q2_0" | "rotatedq2_0" => Some(KvPrecision::RotatedQ2_0),
        "q8_0" | "q8" => Some(KvPrecision::Q8_0),
        "f16" | "fp16" => Some(KvPrecision::F16),
        "f32" | "fp32" => Some(KvPrecision::F32),
        _ => KvPrecision::from_cli_str(&norm),
    }
}

/// Enforce that LFM3 auto/default KV-cache paths never fall back to slow `Q8_0`
/// (or uncompressed `F16`/`F32`), coercing them to [`KvPrecision::GsqQ4_0`]
/// (top-2 FP16 salient channels + FWHT 4-bit: `64.1 tok/s` Metal / `17.18 MiB` at 4K).
pub const fn sanitize_lfm3_auto_kv_precision(precision: KvPrecision) -> KvPrecision {
    match precision {
        KvPrecision::Q8_0 | KvPrecision::F16 | KvPrecision::F32 => KvPrecision::GsqQ4_0,
        compressed => compressed,
    }
}

/// Compact schema-valid JSON example appended to the builder system prompt so a
/// 1.7B on-device model consistently matches exact `MicroAppBundle` field names.
const COMPACT_BUILDER_EXAMPLE_JSON: &str = r##"{"id":"water_log","title":"Water Tracker","version":1,"description":"Private daily water tracker","accent_hex":"#0284C7","swl_workflow":{"name":"water_workflow","triggers":[{"type":"ButtonTap","button_id":"btn_save","action_id":"append_entry"}],"actions":[{"type":"AppendRecord","id":"append_entry","collection":"logs","fields":["date","ml","note"]},{"type":"ComputeSummary","id":"compute_summary","source_collection":"logs","target_metric":"total_ml","operation":"sum"},{"type":"SpeakText","id":"speak_ok","template":"Logged {{ml}} ml. Total {{total_ml}} ml."}],"guardrails":[{"id":"gr_airgap","description":"No egress","check":{"type":"ForbidNetworkEgress"}},{"id":"gr_local","description":"Local only","check":{"type":"RequireLocalStorageOnly"}}]},"ui_tree":{"type":"VStack","id":"root","spacing":12,"children":[{"type":"Metric","id":"m_total","label":"Today","value_key":"total_ml","unit":"ml"},{"type":"ProgressBar","id":"p_goal","label":"Daily Goal","value_key":"total_ml","goal":2000.0,"unit":"ml","accent_hex":"#0284C7"},{"type":"Form","id":"f_log","title":"Add Water","submit_action_id":"append_entry","children":[{"type":"Slider","id":"s_ml","label":"Amount","field":"ml","min":50.0,"max":1000.0,"step":50.0,"value":250.0,"unit":"ml"},{"type":"Button","id":"btn_save","label":"Save","action_id":"append_entry","style":"primary"}]}]},"created_by_model":"lfm3-1.7b-gsq-1gb","kv_precision":"RotatedQ4_0"}"##;

/// Minimum live available RAM / Jetsam ceiling (MiB) required for Track 4B `DualResident`
/// co-residency (FunctionGemma 270M pinned alongside the Tier 2 local coder).
pub const TRACK4B_DUAL_RESIDENT_MIN_RAM_MB: u64 = 2_800;

/// Minimum live available RAM / Jetsam ceiling (MiB) required to run the Track 4B local
/// coder in `SingleResidentSwap` mode (after evicting FunctionGemma 270M).
pub const TRACK4B_SWAP_MIN_RAM_MB: u64 = 1_750;

/// Minimum live available RAM / Jetsam ceiling (MiB) required to select the `1.59 GB`
/// `Q6_K_SLQ` builder artifact over the `954 MiB` `IQ4_XS_RCO` artifact.
pub const TRACK4B_SLQ_MIN_RAM_MB: u64 = 3_800;

/// Minimum unplugged battery percentage permitted for local Track 4B coder execution.
pub const TRACK4B_MIN_UNPLUGGED_BATTERY_PCT: u8 = 15;

/// Memory residency strategy chosen from the host device's RAM profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResidencyPolicy {
    /// `< 2,800 MiB` live headroom (or `<= 4 GB` total RAM / serious thermal / low-power):
    /// keep verified paths on disk and swap router/builder engines cleanly with
    /// `advise_release_weight_pages()` between phases.
    SingleResidentSwap,
    /// `>= 2,800 MiB` live available RAM / Jetsam ceiling (`> 4 GB` total RAM, nominal/fair
    /// thermals): keep FunctionGemma 270M loaded (`4096` ctx, `Q8_0` KV) and lazily
    /// load/retain Tier 2 builder/coder weights (`RotatedQ4_0` KV).
    DualResident,
}

/// Residency tier decision emitted by [`MobileNeuralRuntime::classify_track4b_coder_residency`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Track4bResidencyTier {
    /// `>= 2,800 MiB` available RAM, `ThermalState <= Fair`, and adequate power:
    /// hold FunctionGemma 270M and the Track 4B local coder co-resident (`0 ms` swap).
    DualResident,
    /// `1,750..=2,799 MiB` available RAM (or `ThermalState::Serious` with `>= 1,750 MiB`):
    /// evict FunctionGemma 270M via [`MobileNeuralRuntime::evict_router_for_coder_swap`]
    /// before executing the bounded Track 4B local coder loop.
    SingleResidentSwap,
    /// `< 1,750 MiB` available RAM, `ThermalState::Critical`, or unplugged battery `< 15%`:
    /// refuse local Track 4B execution and remain router-only (offer `paired_lan`).
    RouterOnly,
}

/// Typed Track 4B residency gate decision with recommended context/KV budget and rationale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track4bResidencyDecision {
    /// Selected residency tier (`dual_resident`, `single_resident_swap`, or `router_only`).
    pub tier: Track4bResidencyTier,
    /// `true` iff local on-device Track 4B execution is permitted under current headroom.
    pub allow_local_coder: bool,
    /// `true` iff the Tier 1 FunctionGemma router must be evicted before running Track 4B.
    pub requires_router_eviction: bool,
    /// Recommended maximum KV context length for Track 4B (`0` when refused).
    pub recommended_context_tokens: usize,
    /// Recommended KV-cache precision label (`"RotatedQ4_0"`, `"TurboQuantK3V2"`, or `"none"`).
    pub recommended_kv_precision: String,
    /// Machine-readable refusal reason when `allow_local_coder` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_reason: Option<String>,
    /// Measured rationale explaining why this residency tier was chosen.
    pub rationale: String,
}

/// Honest classification of how a voice route or Micro-App synthesis executed (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceMode {
    /// Real SHA-256-verified on-device GGUF weights executed neural inference.
    NeuralLive,
    /// Deterministic local engine ran because neural weights were absent, backgrounded,
    /// or produced unparseable/invalid output.
    DeterministicFallback,
}

/// Honest readiness gate classification for `Neural Live` execution (`P1 #8`, `AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeuralLiveReadiness {
    /// FunctionGemma router passed FD-bound SHA-256 verification and runtime is foregrounded and uncancelled.
    Ready,
    /// No FunctionGemma router weights or verified descriptor are present.
    RouterAbsent,
    /// Router engine is present without FD-bound SHA-256 verification (`Neural Live` forbidden).
    RouterUnverified,
    /// Metal/GPU lifecycle is currently paused while the app is backgrounded.
    Backgrounded,
    /// Cooperative cancellation token is currently asserted.
    Cancelled,
}

/// Active thermal and context ceiling applied to [`MobileNeuralRuntime`] (`P1 #5`, `P0 #4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedEngineClamp {
    /// Active maximum KV context window enforced across router and builder engines.
    pub max_context_tokens: usize,
    /// Active maximum completion decode token budget per generation call.
    pub max_decode_tokens: usize,
    /// Active maximum agentic/self-repair/tool-chain loop depth (`1..=4`).
    pub max_loop_depth: u8,
    /// When `true` (`ThermalState::Critical` / `thermal_code >= 3`), Tier 2 builder and
    /// MedGemma engines are evicted and barred from reloading or executing (`P0 #4`).
    #[serde(default)]
    pub evict_tier2_builder: bool,
}

/// Alias matching [`ThermalInferenceClamp::for_state`] across policy documentation (`P1 #5`).
pub type ThermalInferenceClamp = AppliedEngineClamp;

impl AppliedEngineClamp {
    /// Deterministic thermal inference clamp for a [`ThermalState`] (`P1 #5`).
    pub const fn for_state(state: ThermalState) -> Self {
        match state {
            ThermalState::Nominal => Self {
                max_context_tokens: 32_768,
                max_decode_tokens: 2_048,
                max_loop_depth: 4,
                evict_tier2_builder: false,
            },
            ThermalState::Fair => Self {
                max_context_tokens: 16_384,
                max_decode_tokens: 1_400,
                max_loop_depth: 3,
                evict_tier2_builder: false,
            },
            ThermalState::Serious => Self {
                max_context_tokens: 2_048,
                max_decode_tokens: 512,
                max_loop_depth: 2,
                evict_tier2_builder: false,
            },
            ThermalState::Critical => Self {
                max_context_tokens: 1_024,
                max_decode_tokens: 128,
                max_loop_depth: 1,
                evict_tier2_builder: true,
            },
        }
    }
}

impl Default for AppliedEngineClamp {
    fn default() -> Self {
        Self {
            max_context_tokens: 32_768,
            max_decode_tokens: 2_048,
            max_loop_depth: 4,
            evict_tier2_builder: false,
        }
    }
}

/// Typed errors returned by [`MobileNeuralRuntime`].
#[derive(Debug, Error)]
pub enum NeuralError {
    /// Models directory does not exist or is unreadable.
    #[error("models directory '{path}' is unavailable: {reason}")]
    ModelsDirUnavailable {
        /// Target models directory path.
        path: String,
        /// Failure detail.
        reason: String,
    },
    /// Pinned SHA-256 or symlink verification rejected a model file.
    #[error("model integrity check failed: {0}")]
    Privacy(#[from] PrivacyError),
    /// GGUF engine failed to load or execute.
    #[error("on-device neural engine error: {0}")]
    Engine(String),
    /// Builder model is not loaded or available on this device/state.
    #[error("on-device builder model unavailable: {0}")]
    BuilderUnavailable(String),
    /// Cooperative prefill or decode cancellation triggered via `cancel_token`.
    #[error("neural inference cancelled during {phase} after {completed_tokens} token(s)")]
    Cancelled {
        /// Execution phase where cancellation fired (`"prefill"` or `"decode"`).
        phase: &'static str,
        /// Number of completion tokens emitted prior to cancellation.
        completed_tokens: usize,
    },
    /// Requested model-tier switch violated device RAM, thermal, background, privacy, or mobile-platform constraints.
    #[error("model tier switch rejected: {reason}")]
    TierSwitchRejected {
        /// Human-readable reason the tier switch was denied.
        reason: String,
    },
    /// Measured tokenized prompt plus minimum generation headroom exceeds `builder_max_context` (`P2 #9`, `AGENTS.md` Rule 4).
    #[error(
        "measured prompt tokens ({measured_prompt_tokens}) + {min_decode_tokens} minimum decode budget exceeds builder_max_context ({builder_max_context})"
    )]
    ContextOverflow {
        /// Exact prompt token count measured via `engine.tokenizer().encode(...)`.
        measured_prompt_tokens: usize,
        /// Minimum decode token headroom required (`64`).
        min_decode_tokens: usize,
        /// Active `builder_max_context` ceiling.
        builder_max_context: usize,
    },
    /// Builder output still failed strict schema/Air-Gap validation after bounded repair.
    #[error("builder JSON failed strict validation after {attempts} attempt(s): {last_error}")]
    ValidationFailed {
        /// Number of generation attempts performed (`<= 2`).
        attempts: u8,
        /// Exact typed validation/decode error from the final attempt.
        last_error: String,
        /// Raw final output emitted by the model.
        raw_output: String,
        /// Retained measured neural telemetry from the failed generation (`AGENTS.md` Rule 3).
        telemetry: Box<NeuralTelemetry>,
    },
}

/// Summary report returned by [`MobileNeuralRuntime::load_models_from_dir`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedModelsReport {
    /// Scanned models directory path.
    pub models_dir: String,
    /// Selected RAM residency policy (`single_resident_swap` or `dual_resident`).
    pub residency_policy: ResidencyPolicy,
    /// Whether the FunctionGemma 270M IT router is loaded in RAM.
    pub router_loaded: bool,
    /// Verified router model ID if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_model_id: Option<String>,
    /// Verified router quantization / fine-tune variant tag (e.g. `SELFWARE-V4-PROMPTLESS-Q4_0-EMBQ4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_quant_format: Option<String>,
    /// Active router prompt protocol (`promptless_v4`, `full_schema_v3_unprimed`, or `full_schema_primed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_prompt_mode: Option<String>,
    /// Empirically grounded device group ID passed in compact promptless v4 headers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_device_group_id: Option<String>,
    /// Active compute backend executing the router (`apple-metal`, `cpu-simd`, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_backend: Option<String>,
    /// Whether a verified Tier 2 LFM3-1.7B builder GGUF is available on disk.
    pub builder_available: bool,
    /// Whether the Tier 2 LFM3-1.7B builder is currently loaded in RAM.
    pub builder_loaded: bool,
    /// Verified builder model ID if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder_model_id: Option<String>,
    /// Active compute backend executing the builder (once loaded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder_backend: Option<String>,
    /// Active mobile KV-cache precision (`RotatedQ4_0`).
    pub kv_precision: String,
    /// Configured maximum context window for the Tier 2 builder.
    pub builder_max_context: usize,
    /// Whether the Tier 1 FunctionGemma router was loaded from a pinned, SHA-256-verified open FD (`P1 #6` / `P1 #7`).
    #[serde(default)]
    pub router_fd_verified: bool,
    /// Whether the Tier 2 LFM3-1.7B builder was verified via a pinned open FD (`P1 #6`).
    #[serde(default)]
    pub builder_fd_verified: bool,
    /// Honest `NeuralLive` readiness gate (`true` strictly when `router_fd_verified == true` and not backgrounded; `P1 #7`).
    #[serde(default)]
    pub neural_live_ready: bool,
    /// Cryptographically verified badges registered into [`PrivacyLedger`].
    pub verified_badges: Vec<VerifiedModelBadge>,
    /// Non-fatal diagnostic warnings (e.g., missing optional builder weights).
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Point-in-time battery, current/energy, thermal, and RAM headroom snapshot (`0 B` cloud egress invariant).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnergyThermalSnapshot {
    /// Battery state-of-charge percentage (`0..=100`), when exposed by the OS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_percent: Option<i32>,
    /// Whether external charging power is currently connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_charging: Option<bool>,
    /// Battery temperature in degrees Celsius, when exposed by the OS.
    #[serde(
        default,
        alias = "battery_temperature_c",
        skip_serializing_if = "Option::is_none"
    )]
    pub battery_temp_c: Option<f32>,
    /// Normalized thermal pressure tier (`nominal`, `light`, `moderate`, `severe`, `critical`, etc.).
    #[serde(default = "default_thermal_status")]
    pub thermal_status: String,
    /// Instantaneous battery current in microamperes (`uA`), when exposed by kernel fuel gauge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_now_ua: Option<i64>,
    /// Average battery current in microamperes (`uA`), when exposed by kernel fuel gauge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_avg_ua: Option<i64>,
    /// Remaining battery charge counter in microampere-hours (`uAh`), when exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_counter_uah: Option<i64>,
    /// Remaining battery energy counter in nanowatt-hours (`nWh`), when exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_counter_nwh: Option<i64>,
    /// Battery voltage in millivolts (`mV`), when exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_mv: Option<i32>,
    /// Power source label (`usb`, `ac`, `wireless`, `dock`, `battery`, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charging_source: Option<String>,
    /// Honest caveat explaining USB-tethered charging or platform sensor restrictions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_measurement_note: Option<String>,
    /// Available system RAM in MiB (`/proc/meminfo` `MemAvailable` or OS equivalent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_ram_mb: Option<u64>,
    /// Physical iOS Jetsam per-process available memory in MiB (`os_proc_available_memory()`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jetsam_available_ram_mb: Option<u64>,
    /// Whether this snapshot originated from an emulator/simulator rather than physical hardware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_simulator: Option<bool>,
    /// Total bytes sent to external cloud hosts during inference (`0` invariant).
    #[serde(default)]
    pub cloud_egress_bytes: u64,
}

fn default_thermal_status() -> String {
    "unknown".to_string()
}

impl Default for EnergyThermalSnapshot {
    fn default() -> Self {
        Self {
            battery_percent: None,
            is_charging: None,
            battery_temp_c: None,
            thermal_status: default_thermal_status(),
            current_now_ua: None,
            current_avg_ua: None,
            charge_counter_uah: None,
            energy_counter_nwh: None,
            voltage_mv: None,
            charging_source: None,
            energy_measurement_note: None,
            available_ram_mb: None,
            jetsam_available_ram_mb: None,
            is_simulator: None,
            cloud_egress_bytes: 0,
        }
    }
}

impl EnergyThermalSnapshot {
    /// Enforce the `0 B` post-download cloud egress invariant on this snapshot.
    pub fn sanitized(mut self) -> Self {
        self.cloud_egress_bytes = 0;
        self
    }

    /// Capture a host-side baseline snapshot when OS battery/fuel-gauge APIs live in Kotlin/Swift.
    pub fn host_baseline(platform: &str) -> Self {
        let is_sim = platform.eq_ignore_ascii_case("ios_simulator") || is_runtime_ios_simulator();
        let jetsam_mb = if platform.eq_ignore_ascii_case("ios") && !is_sim {
            crate::engine::ios_available_memory_mb()
        } else {
            None
        };
        let avail_ram = if is_sim {
            None
        } else {
            jetsam_mb.or_else(read_host_available_ram_mb)
        };
        Self {
            thermal_status: "nominal".to_string(),
            available_ram_mb: avail_ram,
            jetsam_available_ram_mb: jetsam_mb,
            is_simulator: Some(is_sim),
            cloud_egress_bytes: 0,
            ..Self::default()
        }
    }
}

/// Honest outcome status for a local or remote model benchmark (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelBenchmarkStatus {
    /// Real GGUF weights executed locally and throughput was directly measured.
    Measured,
    /// Refused before download or model load because RAM/Jetsam/LMK headroom is insufficient.
    OomPreflightRefused,
    /// Platform, simulator environment, or missing artifact cannot honestly measure this model.
    Unsupported,
}

/// Honest pre-download or header-inspected feasibility status for a model on a target device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelFeasibilityStatus {
    /// Device meets measured RAM/Jetsam/LMK headroom thresholds for this model.
    Fits,
    /// Preflight refused because required memory exceeds device RAM/Jetsam/LMK headroom.
    OomPreflightRefused,
    /// Device or simulator target cannot run Jetsam/LMK feasibility honestly (e.g. `ios_simulator`).
    Unsupported,
}

/// Machine-readable feasibility decision produced by [`evaluate_model_feasibility`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFeasibilityReport {
    /// Canonical model identifier.
    pub model_id: String,
    /// Pinned artifact size in bytes.
    pub size_bytes: u64,
    /// Target device model name.
    pub device_model: String,
    /// Target runtime platform (`android`, `android_emulator`, `ios`, `ios_simulator`, `macos`, `linux`).
    pub platform: String,
    /// Honest feasibility classification (`fits`, `oom_preflight_refused`, or `unsupported`).
    pub status: ModelFeasibilityStatus,
    /// Convenience boolean (`true` ONLY when `status == ModelFeasibilityStatus::Fits`).
    pub fits: bool,
    /// Estimated total required RAM in MiB (weights + KV + scratch + OS safety reserve).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_ram_mb: Option<u64>,
    /// Measured or device-reported available RAM headroom in MiB (`None` on `ios_simulator`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_ram_mb: Option<u64>,
    /// Total physical RAM reported by device (`0` when gated out on `ios_simulator`).
    pub total_ram_mb: u64,
    /// Whether `gguf_preflight::inspect_gguf_file` inspected a real on-disk GGUF header.
    pub gguf_inspected: bool,
    /// Target mobile KV-cache precision (`Q8_0` or `RotatedQ4_0`).
    pub kv_precision: String,
    /// Explicit refusal or unsupported explanation whenever `status != ModelFeasibilityStatus::Fits`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_reason: Option<String>,
}

/// Machine-readable per-model benchmark record (`PROJECT.md` M4 contract).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelBenchmarkRecord {
    /// Canonical model identifier.
    pub model_id: String,
    /// Artifact byte size (`0` only if unknown).
    pub size_bytes: u64,
    /// Device model name (`Seeker`, `Pixel 11 Pro`, `iPhone 17 Pro`, etc.).
    pub device_model: String,
    /// Platform label (`android`, `android_emulator`, `ios`, `ios_simulator`, `macos`, `linux`).
    pub platform: String,
    /// Honest execution outcome (`measured`, `oom_preflight_refused`, or `unsupported`).
    pub status: ModelBenchmarkStatus,
    /// Measured prompt prefill throughput in tok/s (`None` whenever `status != Measured`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefill_tps: Option<f64>,
    /// Measured decode throughput in tok/s (`None` whenever `status != Measured`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decode_tps: Option<f64>,
    /// Peak process RSS in MiB observed during the benchmark (`VmHWM` or `ru_maxrss`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_rss_mb: Option<u64>,
    /// Energy/thermal/RAM snapshot captured immediately before model evaluation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_energy: Option<EnergyThermalSnapshot>,
    /// Energy/thermal/RAM snapshot captured immediately after model evaluation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_energy: Option<EnergyThermalSnapshot>,
    /// Total cloud egress bytes during local inference (`0` invariant).
    #[serde(default)]
    pub cloud_egress_bytes: u64,
    /// Explicit refusal or unsupported explanation when `status != Measured`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_reason: Option<String>,
    /// Estimated required RAM in MiB from GGUF preflight or catalog lower bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_ram_mb: Option<u64>,
    /// Available RAM/Jetsam headroom in MiB evaluated by preflight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_ram_mb: Option<u64>,
    /// Active compute backend (`apple-metal`, `cpu-simd`, etc.) when measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_backend: Option<String>,
    /// KV-cache precision (`Q8_0`, `RotatedQ4_0`, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_precision: Option<String>,
}

impl ModelBenchmarkRecord {
    /// Enforce strict `AGENTS.md` Rule 3 invariants:
    /// - `cloud_egress_bytes` is always `0`.
    /// - Whenever `status != Measured`, `prefill_tps` and `decode_tps` MUST be `None`.
    pub fn sanitized(mut self) -> Self {
        self.cloud_egress_bytes = 0;
        if self.status != ModelBenchmarkStatus::Measured {
            self.prefill_tps = None;
            self.decode_tps = None;
        }
        if let Some(pre) = self.pre_energy.take() {
            self.pre_energy = Some(pre.sanitized());
        }
        if let Some(post) = self.post_energy.take() {
            self.post_energy = Some(post.sanitized());
        }
        self
    }
}

/// Honest measured telemetry attached to neural routing and synthesis results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeuralTelemetry {
    /// Honest execution mode (`neural_live` ONLY when real GGUF weights ran).
    pub inference_mode: InferenceMode,
    /// Model identifier that produced the output.
    pub model_id: String,
    /// Compute backend that executed inference (`apple-metal`, `cpu-simd`, or `deterministic`).
    pub compute_backend: String,
    /// KV-cache precision (`RotatedQ4_0` or `none`).
    pub kv_precision: String,
    /// Prompt tokens evaluated.
    pub prompt_tokens: usize,
    /// Prompt prefix tokens reused losslessly from warm KV cache.
    pub reused_prefix_tokens: usize,
    /// Completion tokens generated.
    pub generated_tokens: usize,
    /// Measured prompt prefill latency in milliseconds.
    pub prefill_ms: f64,
    /// Measured decode latency in milliseconds.
    pub decode_ms: f64,
    /// Measured prompt prefill throughput (tok/s).
    pub prompt_tps: f64,
    /// Measured completion decode throughput (tok/s).
    pub decode_tps: f64,
    /// Number of bounded JSON self-repair turns executed (`0` or `1`).
    pub repair_attempts: u8,
    /// Explicit fallback explanation when `inference_mode == DeterministicFallback`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    /// Peak process RSS in MiB observed from the OS (`VmHWM` or `getrusage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_rss_mb: Option<u64>,
    /// Optional pre-inference energy/thermal snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_energy: Option<EnergyThermalSnapshot>,
    /// Optional post-inference energy/thermal snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_energy: Option<EnergyThermalSnapshot>,
    /// Total cloud egress bytes during local inference (`0` invariant).
    #[serde(default)]
    pub cloud_egress_bytes: u64,
}

impl NeuralTelemetry {
    /// Construct a deterministic-fallback [`NeuralTelemetry`] record with zero cloud egress.
    pub fn deterministic_fallback(model_id: impl Into<String>, reason: String) -> Self {
        Self {
            inference_mode: InferenceMode::DeterministicFallback,
            model_id: model_id.into(),
            compute_backend: "deterministic".to_string(),
            kv_precision: "none".to_string(),
            prompt_tokens: 0,
            reused_prefix_tokens: 0,
            generated_tokens: 0,
            prefill_ms: 0.0,
            decode_ms: 0.0,
            prompt_tps: 0.0,
            decode_tps: 0.0,
            repair_attempts: 0,
            fallback_reason: Some(reason),
            peak_rss_mb: read_process_peak_rss_mb(),
            pre_energy: None,
            post_energy: None,
            cloud_egress_bytes: 0,
        }
    }
}

/// Result returned by [`MobileNeuralRuntime::route_voice_with_functiongemma`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeuralRouteOutcome {
    /// Parsed and validated Core 8 voice command (or read-only placeholder when `abstained_reason`
    /// or `substrate_command` is populated).
    pub command: RoutedVoiceCommand,
    /// Optional Promptless v4 substrate command when FunctionGemma routed to one of the
    /// substrate / inference / coding / HAL / PQ / clarification functions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub substrate_command: Option<RoutedSubstrateCommand>,
    /// Bounded 1..=3 sequential parsed tool calls emitted by Promptless v4.4+ routers
    /// (empty for single-call legacy/fallback routes or zero-tool safety abstentions).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chained_calls: Vec<ParsedFunctionGemmaCall>,
    /// When an unprimed fine-tuned FunctionGemma model intentionally abstained from calling
    /// any tool (zero-tool safety refusal on prompt injection or `layout_lock` clinical
    /// mutation), holds the model's refusal message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstained_reason: Option<String>,
    /// Raw model text emitted by FunctionGemma (when neural inference ran).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
    /// Honest measured neural/fallback telemetry.
    pub telemetry: NeuralTelemetry,
}

impl NeuralRouteOutcome {
    /// Returns `true` when FunctionGemma intentionally abstained with zero tool execution (`P0-3`).
    pub fn is_zero_tool_abstention(&self) -> bool {
        self.abstained_reason.is_some()
    }

    /// Returns `true` when routed to a Promptless v4+ substrate tool rather than a Core 8 tool (`P0-3`).
    pub fn is_substrate_tool_route(&self) -> bool {
        self.substrate_command.is_some()
    }

    /// Returns the genuine Core 8 [`MobileToolName`] ONLY when neither zero-tool abstention nor a
    /// substrate tool route occurred (preventing callers from misreading the backwards-compatible
    /// `CheckPrivacyLedger` placeholder field as an actual ledger tool invocation).
    pub fn effective_core_tool(&self) -> Option<MobileToolName> {
        if self.abstained_reason.is_some() || self.substrate_command.is_some() {
            None
        } else {
            Some(self.command.tool)
        }
    }
}

/// Result returned by [`MobileNeuralRuntime::synthesize_micro_app_with_lfm3`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeuralBuildOutcome {
    /// Schema- and Air-Gap-validated [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Raw final output emitted by LFM3-1.7B.
    pub raw_output: String,
    /// Honest measured neural telemetry.
    pub telemetry: NeuralTelemetry,
    /// Measured schema-guided logit mask statistics for this synthesis turn.
    #[serde(default)]
    pub grammar_stats: GrammarMaskStats,
}

/// Measured output returned by [`MobileNeuralRuntime::generate_delegate_coder_patch_with_lfm3`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeuralCodePatchOutput {
    /// Raw UTF-8 text generated by the on-device Tier 2 LFM3-1.7B engine.
    pub raw_text: String,
    /// Canonical model identifier that produced the patch proposal.
    pub model_id: String,
    /// Compute backend that executed inference (`apple-metal`, `vulkan-gpu`, `cpu-simd`, etc.).
    pub compute_backend: String,
    /// Active KV-cache precision label (`TurboQuantK3V2`, `RotatedQ4_0`, `RotatedQ4K2V`, etc.).
    pub kv_precision: String,
    /// Number of prompt tokens evaluated.
    pub prompt_tokens: usize,
    /// Number of completion tokens generated.
    pub generated_tokens: usize,
    /// Measured prompt prefill latency in milliseconds.
    pub prefill_ms: f64,
    /// Measured completion decode latency in milliseconds.
    pub decode_ms: f64,
    /// Measured completion decode throughput in tokens/second.
    pub decode_tps: f64,
    /// Peak process RSS in MiB observed from the OS (`VmHWM` or `getrusage`), if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_rss_mb: Option<u64>,
}

/// Snapshot of lifecycle actions performed on loaded neural engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeuralLifecycleReport {
    /// Whether Metal GPU submissions are currently paused for backgrounding.
    pub gpu_backgrounded: bool,
    /// Whether `advise_release_weight_pages()` ran on at least one loaded engine.
    pub weight_pages_released: bool,
    /// Whether the heavy Tier 2 builder engine was evicted from RAM.
    pub builder_evicted: bool,
    /// Whether the Tier 1 router KV cache was reset.
    pub router_kv_reset: bool,
}

/// Result returned by [`MobileNeuralRuntime::switch_model_tier`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelTierSwitchReport {
    /// Active mobile model tier after the transition.
    pub active_tier: ModelTier,
    /// Previous mobile model tier before the transition.
    pub previous_tier: ModelTier,
    /// Whether the Tier 1 FunctionGemma 270M router is currently loaded in RAM.
    pub router_loaded: bool,
    /// Whether a Tier 2 builder engine is currently loaded in RAM.
    pub builder_loaded: bool,
    /// Active Tier 2 builder model identifier (if applicable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder_model_id: Option<String>,
    /// KV-cache precision enforced on the Tier 1 router (`Q8_0`).
    pub router_kv_precision: String,
    /// KV-cache precision configured for the Tier 2 builder (`RotatedQ4_0`).
    pub builder_kv_precision: String,
    /// Active maximum context window for the Tier 2 builder.
    pub builder_max_context: usize,
    /// Diagnostic explanation of the transition.
    pub notes: String,
}

/// Process-wide model writer/relocator mutex serializing concurrent model staging, relocation,
/// and registration operations (`P1/P2 #8`).
static MODEL_WRITER_MUTEX: Mutex<()> = Mutex::new(());

/// Acquire the process-wide model writer lock (poison-resilient).
pub fn acquire_model_writer_lock() -> std::sync::MutexGuard<'static, ()> {
    MODEL_WRITER_MUTEX.lock().unwrap_or_else(|e| e.into_inner())
}

/// Mobile memory ceiling (`512 MiB`) up to which SHA-256-verified model files are retained in an
/// immutable `Arc<[u8]>` across `SingleResidentSwap` evictions so post-hash same-inode disk writes
/// can never mutate resident or reloaded weights.
const IMMUTABLE_MODEL_RETENTION_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Live on-device Dual-Tier Neural Engine Orchestrator.
pub struct MobileNeuralRuntime {
    privacy_mode: PrivacyMode,
    residency_policy: ResidencyPolicy,
    active_tier: ModelTier,
    router_path: Option<PathBuf>,
    router_verified_file: Option<File>,
    router_verified_bytes: Option<Arc<[u8]>>,
    router_expected_sha256: Option<String>,
    router_verified_size: Option<u64>,
    router_fd_sha256_verified: bool,
    router_max_context: usize,
    router_model_id: Option<String>,
    router_quant_format: Option<String>,
    router_device_group_id: String,
    builder_path: Option<PathBuf>,
    builder_verified_file: Option<File>,
    builder_verified_bytes: Option<Arc<[u8]>>,
    builder_expected_sha256: Option<String>,
    builder_verified_size: Option<u64>,
    builder_fd_sha256_verified: bool,
    builder_1gb_path: Option<PathBuf>,
    builder_slq_path: Option<PathBuf>,
    builder_model_id: Option<String>,
    builder_max_context: usize,
    requested_max_context_override: Option<usize>,
    router_kv_precision: KvPrecision,
    builder_kv_precision: KvPrecision,
    builder_kv_precision_override: Option<KvPrecision>,
    router_engine: Option<NativeGemma3Engine>,
    builder_engine: Option<NativeLfm3Engine>,
    health_path: Option<PathBuf>,
    health_verified_file: Option<File>,
    health_verified_bytes: Option<Arc<[u8]>>,
    health_expected_sha256: Option<String>,
    health_verified_size: Option<u64>,
    health_fd_sha256_verified: bool,
    health_model_id: Option<String>,
    health_engine: Option<NativeGemma4Engine>,
    health_capability: Option<MedGemmaE4bCapability>,
    health_ephemeral_active: bool,
    builder_grammar_vocab: Option<Arc<MicroAppGrammarVocab>>,
    last_grammar_stats: GrammarMaskStats,
    cumulative_grammar_stats: GrammarMaskStats,
    isolated_gpu_guard: Option<Arc<MetalLifecycleGuard>>,
    gpu_backgrounded: bool,
    cancel_token: Arc<AtomicBool>,
    thermal_code: u8,
    authenticated_lan_session: bool,
    authenticated_lan_executions: u64,
    applied_thermal_clamp: AppliedEngineClamp,
    device_ram_gate: Option<(bool, u64, u64)>,
}

impl std::fmt::Debug for MobileNeuralRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileNeuralRuntime")
            .field("privacy_mode", &self.privacy_mode)
            .field("residency_policy", &self.residency_policy)
            .field("active_tier", &self.active_tier)
            .field("router_loaded", &self.router_engine.is_some())
            .field("router_fd_sha256_verified", &self.router_fd_sha256_verified)
            .field("router_max_context", &self.router_max_context)
            .field("router_quant_format", &self.router_quant_format)
            .field("router_device_group_id", &self.router_device_group_id)
            .field("builder_loaded", &self.builder_engine.is_some())
            .field(
                "builder_available",
                &(self.builder_path.is_some() || self.builder_verified_file.is_some()),
            )
            .field("health_loaded", &self.health_engine.is_some())
            .field(
                "health_available",
                &(self.health_path.is_some() || self.health_verified_file.is_some()),
            )
            .field("health_ephemeral_active", &self.health_ephemeral_active)
            .field("builder_max_context", &self.builder_max_context)
            .field(
                "requested_max_context_override",
                &self.requested_max_context_override,
            )
            .field(
                "grammar_vocab_cached",
                &self.builder_grammar_vocab.is_some(),
            )
            .field("last_grammar_stats", &self.last_grammar_stats)
            .field("gpu_backgrounded", &self.gpu_backgrounded)
            .field("cancelled", &self.cancel_token.load(Ordering::Acquire))
            .field("thermal_code", &self.thermal_code)
            .field("authenticated_lan_session", &self.authenticated_lan_session)
            .field(
                "authenticated_lan_executions",
                &self.authenticated_lan_executions,
            )
            .field("applied_thermal_clamp", &self.applied_thermal_clamp)
            .finish()
    }
}

impl MobileNeuralRuntime {
    /// Create a fresh standby runtime with no weights loaded yet.
    pub fn new(privacy_mode: PrivacyMode) -> Self {
        Self {
            privacy_mode,
            residency_policy: ResidencyPolicy::DualResident,
            active_tier: ModelTier::Tier1RouterOnly,
            router_path: None,
            router_verified_file: None,
            router_verified_bytes: None,
            router_expected_sha256: None,
            router_verified_size: None,
            router_fd_sha256_verified: false,
            router_max_context: ROUTER_MAX_CONTEXT,
            router_model_id: None,
            router_quant_format: None,
            router_device_group_id: "dg3_ios_flagship_sme2".to_string(),
            builder_path: None,
            builder_verified_file: None,
            builder_verified_bytes: None,
            builder_expected_sha256: None,
            builder_verified_size: None,
            builder_fd_sha256_verified: false,
            builder_1gb_path: None,
            builder_slq_path: None,
            builder_model_id: None,
            builder_max_context: 8_192,
            requested_max_context_override: None,
            router_kv_precision: KvPrecision::RotatedQ4_0,
            builder_kv_precision: KvPrecision::GsqQ4_0,
            builder_kv_precision_override: None,
            router_engine: None,
            builder_engine: None,
            health_path: None,
            health_verified_file: None,
            health_verified_bytes: None,
            health_expected_sha256: None,
            health_verified_size: None,
            health_fd_sha256_verified: false,
            health_model_id: None,
            health_engine: None,
            health_capability: None,
            health_ephemeral_active: false,
            builder_grammar_vocab: None,
            last_grammar_stats: GrammarMaskStats::default(),
            cumulative_grammar_stats: GrammarMaskStats::default(),
            isolated_gpu_guard: None,
            gpu_backgrounded: false,
            cancel_token: Arc::new(AtomicBool::new(false)),
            thermal_code: 0,
            authenticated_lan_session: false,
            authenticated_lan_executions: 0,
            applied_thermal_clamp: AppliedEngineClamp::default(),
            device_ram_gate: None,
        }
    }

    /// Create a runtime backed by an isolated [`MetalLifecycleGuard`] (prevents
    /// backgrounding tests from interfering with concurrent Metal tests).
    pub fn with_isolated_gpu_guard(privacy_mode: PrivacyMode) -> Self {
        let mut rt = Self::new(privacy_mode);
        rt.isolated_gpu_guard = Some(Arc::new(MetalLifecycleGuard::new()));
        rt
    }

    /// Return a shared handle to this runtime's isolated [`MetalLifecycleGuard`], if configured,
    /// allowing lock-free urgent OS backgrounding/foregrounding from FFI (`P1 #5`).
    pub fn isolated_gpu_guard(&self) -> Option<Arc<MetalLifecycleGuard>> {
        self.isolated_gpu_guard.as_ref().map(Arc::clone)
    }

    /// Construct a runtime pre-populated with already-loaded synthetic or test engines
    /// (useful for deterministic unit tests exercising residency & lifecycle hooks).
    ///
    /// Note (`P1 #8`): Because pre-supplied engines bypass FD-bound SHA-256 verification,
    /// `router_fd_sha256_verified` remains `false` (`NeuralLiveReadiness::RouterUnverified`)
    /// until an FD-verified router artifact is registered.
    pub fn from_loaded_engines(
        privacy_mode: PrivacyMode,
        residency_policy: ResidencyPolicy,
        router_engine: Option<NativeGemma3Engine>,
        builder_engine: Option<NativeLfm3Engine>,
    ) -> Self {
        let router_model_id = router_engine.as_ref().map(|e| e.model_id().to_string());
        let router_max_context = router_engine
            .as_ref()
            .map(NativeCausalModel::max_context)
            .unwrap_or(ROUTER_MAX_CONTEXT);
        let builder_model_id = builder_engine
            .as_ref()
            .map(|e| NativeCausalModel::model_id(e).to_string());
        let active_tier = match builder_model_id.as_deref() {
            Some(id) if id == TIER2_SLQ_BUILDER_MODEL_ID => ModelTier::Tier2BuilderSlq1_6Gb,
            Some(_) => ModelTier::Tier2Builder1Gb,
            None => ModelTier::Tier1RouterOnly,
        };
        let builder_max_context = builder_engine
            .as_ref()
            .map(NativeCausalModel::max_context)
            .unwrap_or(8_192);
        let builder_grammar_vocab = builder_engine
            .as_ref()
            .map(|e| Arc::new(MicroAppGrammarVocab::from_tokenizer(e.tokenizer())));
        Self {
            privacy_mode,
            residency_policy,
            active_tier,
            router_path: None,
            router_verified_file: None,
            router_verified_bytes: None,
            router_expected_sha256: None,
            router_verified_size: None,
            router_fd_sha256_verified: false,
            router_max_context,
            router_model_id,
            router_quant_format: None,
            router_device_group_id: "dg3_ios_flagship_sme2".to_string(),
            builder_path: None,
            builder_verified_file: None,
            builder_verified_bytes: None,
            builder_expected_sha256: None,
            builder_verified_size: None,
            builder_fd_sha256_verified: false,
            builder_1gb_path: None,
            builder_slq_path: None,
            builder_model_id,
            builder_max_context,
            requested_max_context_override: None,
            router_kv_precision: router_engine
                .as_ref()
                .map(|e| e.kv_stats().precision)
                .unwrap_or(KvPrecision::RotatedQ4_0),
            builder_kv_precision: builder_engine
                .as_ref()
                .map(|e| NativeCausalModel::kv_stats(e).precision)
                .unwrap_or(KvPrecision::GsqQ4_0),
            builder_kv_precision_override: None,
            router_engine,
            builder_engine,
            health_path: None,
            health_verified_file: None,
            health_verified_bytes: None,
            health_expected_sha256: None,
            health_verified_size: None,
            health_fd_sha256_verified: false,
            health_model_id: None,
            health_engine: None,
            health_capability: None,
            health_ephemeral_active: false,
            builder_grammar_vocab,
            last_grammar_stats: GrammarMaskStats::default(),
            cumulative_grammar_stats: GrammarMaskStats::default(),
            isolated_gpu_guard: Some(Arc::new(MetalLifecycleGuard::new())),
            gpu_backgrounded: false,
            cancel_token: Arc::new(AtomicBool::new(false)),
            thermal_code: 0,
            authenticated_lan_session: false,
            authenticated_lan_executions: 0,
            applied_thermal_clamp: AppliedEngineClamp {
                max_context_tokens: builder_max_context.max(32_768),
                ..AppliedEngineClamp::default()
            },
            device_ram_gate: None,
        }
    }

    /// Synchronize measured device RAM gates `(ram_measured, total_ram_mb, available_ram_mb)`
    /// into this neural runtime and immediately downgrade/evict any builder tier violating
    /// `device.ram_measured` or its RAM floor (`P1 #4`).
    pub fn sync_device_ram_gate(&mut self, device: &MobileDeviceProfile) {
        self.device_ram_gate = Some((
            device.ram_measured,
            device.total_ram_mb,
            device.available_ram_mb,
        ));
        if !self.is_active_builder_tier_ram_eligible()
            && matches!(
                self.active_tier,
                ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
            )
        {
            let _ = self.evict_builder_after_coder_swap();
            self.active_tier = ModelTier::Tier1RouterOnly;
        }
    }

    fn is_active_builder_tier_ram_eligible(&self) -> bool {
        let Some((measured, total, avail)) = self.device_ram_gate else {
            return true;
        };
        if !measured {
            return false;
        }
        match self.active_tier {
            ModelTier::Tier2Builder1Gb => total > 4_096 && avail >= 2_048,
            ModelTier::Tier2BuilderSlq1_6Gb => total > 6_144 && avail >= 3_072,
            _ => false,
        }
    }

    /// Force `active_tier` down to [`ModelTier::Tier1RouterOnly`] and evict resident builder/health engines.
    pub fn force_tier1_router_only(&mut self) {
        let _ = self.evict_builder_after_coder_swap();
        let _ = self.evict_health_engine();
        self.active_tier = ModelTier::Tier1RouterOnly;
    }

    /// Return a clone of the cooperative atomic prefill/decode cancellation token (`P1 #5`).
    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel_token)
    }

    /// Bind an external cooperative atomic cancellation token (`P1 #5`).
    pub fn set_cancel_token(&mut self, token: Arc<AtomicBool>) {
        self.cancel_token = token;
    }

    /// Assert cooperative cancellation for any in-flight or upcoming prefill/decode loop.
    pub fn request_cancel(&self) {
        self.cancel_token.store(true, Ordering::Release);
    }

    /// Clear the cooperative cancellation flag prior to a fresh inference turn.
    pub fn reset_cancel(&self) {
        self.cancel_token.store(false, Ordering::Release);
    }

    /// Returns `true` when cooperative cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancel_token.load(Ordering::Acquire)
    }

    /// Return the currently applied thermal and context clamp (`P1 #5`).
    pub const fn applied_thermal_clamp(&self) -> AppliedEngineClamp {
        self.applied_thermal_clamp
    }

    /// Return the last measured OS thermal code (`0 = Nominal`, `1 = Fair`, `2 = Serious`, `>= 3 = Critical`).
    pub const fn thermal_code(&self) -> u8 {
        self.thermal_code
    }

    /// Alias returning the active measured OS thermal code (`0 = Nominal`, `1 = Fair`, `2 = Serious`, `>= 3 = Critical`).
    pub const fn current_thermal_code(&self) -> u8 {
        self.thermal_code
    }

    /// Update whether an active desktop-acknowledged (`desktop_ack_verified == true`)
    /// paired LAN session is currently authenticated (`P0 #4`).
    pub fn set_authenticated_lan_session(&mut self, active: bool) {
        if !active {
            self.authenticated_lan_executions = 0;
        }
        self.authenticated_lan_session = active;
    }

    /// Returns `true` iff an authenticated paired LAN session (`desktop_ack_verified == true`) is active.
    pub const fn has_authenticated_lan_session(&self) -> bool {
        self.authenticated_lan_session
    }

    /// Record a cryptographically verified remote inference execution receipt on the active paired LAN session.
    pub fn record_authenticated_lan_execution(&mut self) {
        if self.authenticated_lan_session {
            self.authenticated_lan_executions = self.authenticated_lan_executions.saturating_add(1);
        }
    }

    /// Number of cryptographically verified remote inference calls executed on the active paired LAN session.
    pub const fn authenticated_lan_executions(&self) -> u64 {
        self.authenticated_lan_executions
    }

    /// Return the honest LAN offload execution posture (`"disabled"`, `"staged_unauthenticated"`,
    /// `"authenticated_ready"`, or `"authenticated_executed"`) (`P0 #4`, `P1 #4`, `AGENTS.md` Rule 3).
    pub const fn lan_offload_posture(&self, has_staged_pairing: bool) -> &'static str {
        let _ = has_staged_pairing;
        if !matches!(self.privacy_mode, PrivacyMode::AllowPrivateLanPairing) {
            return "disabled";
        }
        if self.authenticated_lan_session {
            if self.authenticated_lan_executions > 0 {
                "authenticated_executed"
            } else {
                "authenticated_ready"
            }
        } else {
            "staged_unauthenticated"
        }
    }

    /// Apply measured OS thermal state (`0 = Nominal`, `1 = Fair`, `2 = Serious`, `>= 3 = Critical`)
    /// and requested context ceiling directly to the runtime's active engines (`P1 #5`).
    ///
    /// Enforces:
    /// - `Serious` (`2`): `max_context_tokens <= 2048`, `max_loop_depth <= 2`, `max_decode_tokens <= 512`,
    ///   and steps residency down to [`ResidencyPolicy::SingleResidentSwap`].
    /// - `Critical` (`>= 3`): `max_context_tokens <= 1024`, `max_loop_depth = 1`,
    ///   `max_decode_tokens <= 128`, steps residency down to [`ResidencyPolicy::SingleResidentSwap`],
    ///   and immediately evicts resident Tier 2 / MedGemma engines.
    /// - Evicts any resident router or builder whose allocated `max_context()` exceeds the
    ///   newly clamped context ceiling so subsequent turns reload at the clamped KV ceiling.
    pub fn apply_measured_thermal_and_context_settings(
        &mut self,
        thermal_code: u8,
        requested_max_context: usize,
    ) -> AppliedEngineClamp {
        let safe_requested = if requested_max_context == 0 {
            self.builder_max_context.max(512)
        } else {
            requested_max_context.max(64)
        };
        let mut clamp = match thermal_code {
            0 => AppliedEngineClamp {
                max_context_tokens: safe_requested.min(32_768),
                max_decode_tokens: 2_048,
                max_loop_depth: 4,
                evict_tier2_builder: false,
            },
            1 => AppliedEngineClamp {
                max_context_tokens: safe_requested.min(16_384),
                max_decode_tokens: 1_400,
                max_loop_depth: 3,
                evict_tier2_builder: false,
            },
            2 => AppliedEngineClamp {
                max_context_tokens: safe_requested.min(2_048),
                max_decode_tokens: 512,
                max_loop_depth: 2,
                evict_tier2_builder: false,
            },
            _ => AppliedEngineClamp {
                max_context_tokens: safe_requested.min(1_024),
                max_decode_tokens: 128,
                max_loop_depth: 1,
                evict_tier2_builder: true,
            },
        };
        if let Some(ov) = self.requested_max_context_override {
            clamp.max_context_tokens = clamp
                .max_context_tokens
                .min(ov.max(MIN_MAX_CONTEXT_OVERRIDE));
        }

        self.thermal_code = thermal_code;
        self.applied_thermal_clamp = clamp;
        self.builder_max_context = clamp.max_context_tokens;
        self.router_max_context = ROUTER_MAX_CONTEXT.min(clamp.max_context_tokens);

        if thermal_code >= 2 {
            self.residency_policy = ResidencyPolicy::SingleResidentSwap;
            self.builder_kv_precision = KvPrecision::TurboQuantK3V2;
        }

        if thermal_code >= 3 {
            let _ = self.evict_builder_after_coder_swap();
            if let Some(mut health) = self.health_engine.take() {
                health.burn_ephemeral_session();
                health.set_ephemeral_cpu_only(false);
                let _ = health.advise_release_weight_pages();
                self.health_ephemeral_active = false;
            }
            if matches!(
                self.active_tier,
                ModelTier::Tier2Builder1Gb
                    | ModelTier::Tier2BuilderSlq1_6Gb
                    | ModelTier::MedGemma2E4b
            ) {
                self.active_tier = ModelTier::Tier1RouterOnly;
            }
        } else if self
            .builder_engine
            .as_ref()
            .is_some_and(|e| NativeCausalModel::max_context(e) > clamp.max_context_tokens)
        {
            let _ = self.evict_builder_after_coder_swap();
        }

        if self
            .router_engine
            .as_ref()
            .is_some_and(|e| NativeCausalModel::max_context(e) > self.router_max_context)
        {
            if self.router_verified_file.is_some() || self.router_path.is_some() {
                if let Some(router) = self.router_engine.take() {
                    let _ = router.advise_release_weight_pages();
                }
            } else if let Some(router) = self.router_engine.as_mut() {
                router.reset_kv();
            }
        }

        clamp
    }

    /// Returns `true` iff the active FunctionGemma router artifact passed FD-bound SHA-256 verification.
    pub const fn is_router_fd_verified(&self) -> bool {
        self.router_fd_sha256_verified
    }

    /// Returns `true` iff the active Tier 2 LFM3-1.7B builder artifact passed FD-bound SHA-256 verification.
    pub const fn is_builder_fd_verified(&self) -> bool {
        self.builder_fd_sha256_verified
    }

    /// Returns `true` iff the active MedGemma 2 E4B health artifact passed FD-bound SHA-256 verification.
    pub const fn is_health_fd_verified(&self) -> bool {
        self.health_fd_sha256_verified
    }

    /// Current configured maximum context window for the Tier 1 router.
    pub const fn router_max_context(&self) -> usize {
        self.router_max_context
    }

    /// Current configured maximum decode token budget for the Tier 2 builder.
    pub const fn builder_max_decode_tokens(&self) -> usize {
        self.applied_thermal_clamp.max_decode_tokens
    }

    /// Explicitly clamp decode token budget on the runtime's thermal/decode clamp (`P1 #5`).
    pub fn set_decode_token_clamps(
        &mut self,
        _router_max_decode: usize,
        builder_max_decode: usize,
    ) {
        self.applied_thermal_clamp.max_decode_tokens = builder_max_decode.clamp(128, 2_048);
    }

    /// Return the honest [`NeuralLiveReadiness`] classification (`P1 #8`).
    ///
    /// Never reports [`NeuralLiveReadiness::Ready`] when the router artifact has not
    /// passed FD-bound SHA-256 verification.
    pub fn neural_live_readiness(&self) -> NeuralLiveReadiness {
        if self.is_cancelled() {
            return NeuralLiveReadiness::Cancelled;
        }
        if self.is_backgrounded() {
            return NeuralLiveReadiness::Backgrounded;
        }
        if !self.has_router() {
            return NeuralLiveReadiness::RouterAbsent;
        }
        if !self.router_fd_sha256_verified {
            return NeuralLiveReadiness::RouterUnverified;
        }
        NeuralLiveReadiness::Ready
    }

    /// Returns `true` **iff** [`Self::neural_live_readiness`] is [`NeuralLiveReadiness::Ready`] (`P1 #8`).
    pub fn is_neural_live_ready(&self) -> bool {
        matches!(self.neural_live_readiness(), NeuralLiveReadiness::Ready)
    }

    /// Open `path` once with `O_NOFOLLOW | O_CLOEXEC`, cryptographically verify its pinned
    /// size and SHA-256 digest over that exact descriptor, register its badge in `ledger`,
    /// and retain the open verified [`File`] descriptor for zero-TOCTOU GGUF loading (`P1 #7`).
    pub fn register_verified_model(
        &mut self,
        model_id: &str,
        path: &Path,
        ledger: &mut PrivacyLedger,
    ) -> Result<VerifiedModelBadge, NeuralError> {
        let _writer_guard = acquire_model_writer_lock();
        let (mut file, badge, expected_sha) = if model_id == FUNCTIONGEMMA_BUNDLED_MODEL_ID {
            let (f, b) = open_and_verify_bundled_functiongemma_fd(path)?;
            let sha = PINNED_FUNCTIONGEMMA_BUNDLED_VARIANTS
                .iter()
                .find(|v| v.quant_format == b.quant_format && v.size_bytes == b.size_bytes)
                .map(|v| v.sha256.to_string())
                .ok_or_else(|| {
                    NeuralError::Privacy(PrivacyError::UnknownPinnedModel {
                        model_id: model_id.to_string(),
                    })
                })?;
            (f, b, sha)
        } else {
            let spec = find_pinned_model(model_id).ok_or_else(|| {
                NeuralError::Privacy(PrivacyError::UnknownPinnedModel {
                    model_id: model_id.to_string(),
                })
            })?;
            let (f, b) = open_and_verify_pinned_model_fd(model_id, path)?;
            (f, b, spec.sha256.to_string())
        };
        let immutable_bytes = if badge.size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
            let (arc_bytes, _) = read_and_verify_model_fd_immutable(
                &badge.model_id,
                &badge.quant_format,
                &badge.kv_precision,
                &mut file,
                &expected_sha,
                badge.size_bytes,
            )?;
            Some(arc_bytes)
        } else {
            None
        };
        let is_router = model_id == TIER1_ROUTER_MODEL_ID
            || model_id == FUNCTIONGEMMA_BUNDLED_MODEL_ID
            || badge.model_id == TIER1_ROUTER_MODEL_ID
            || badge.model_id == FUNCTIONGEMMA_BUNDLED_MODEL_ID;
        self.install_verified_model_fd(
            file,
            immutable_bytes,
            Some(expected_sha),
            &badge,
            path,
            is_router,
            ledger,
        );
        Ok(badge)
    }

    /// Open `path` once with `O_NOFOLLOW | O_CLOEXEC`, stream-verify its exact size and
    /// expected SHA-256 digest over that open [`File`], read into an immutable `Arc<[u8]>`
    /// (verifying exact byte count and SHA-256 over the immutable buffer itself), register its
    /// badge in `ledger`, and bind into the router (`is_router = true`) or builder (`false`) slot.
    #[allow(clippy::too_many_arguments)]
    pub fn register_verified_model_against_digest(
        &mut self,
        model_id: &str,
        quant_format: &str,
        kv_precision: &str,
        path: &Path,
        expected_sha256: &str,
        expected_size_bytes: u64,
        is_router: bool,
        ledger: &mut PrivacyLedger,
    ) -> Result<VerifiedModelBadge, NeuralError> {
        let _writer_guard = acquire_model_writer_lock();
        let (mut file, badge) = open_and_verify_model_file_against_digest(
            model_id,
            quant_format,
            kv_precision,
            path,
            expected_sha256,
            expected_size_bytes,
        )?;
        let immutable_bytes = if expected_size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
            let (arc_bytes, _) = read_and_verify_model_fd_immutable(
                model_id,
                quant_format,
                kv_precision,
                &mut file,
                expected_sha256,
                expected_size_bytes,
            )?;
            Some(arc_bytes)
        } else {
            None
        };
        self.install_verified_model_fd(
            file,
            immutable_bytes,
            Some(expected_sha256.to_string()),
            &badge,
            path,
            is_router,
            ledger,
        );
        Ok(badge)
    }

    /// Serialize model staging/relocation under `MODEL_WRITER_MUTEX`, enforce exact
    /// `expected_size_bytes` + `expected_sha256` BOTH before relocation AND by rehashing after
    /// relocation, load verified weights into an immutable `Arc<[u8]>`, and register in `ledger`.
    #[allow(clippy::too_many_arguments)]
    pub fn relocate_and_register_verified_model_against_digest(
        &mut self,
        model_id: &str,
        quant_format: &str,
        kv_precision: &str,
        staged_path: &Path,
        final_path: &Path,
        expected_sha256: &str,
        expected_size_bytes: u64,
        is_router: bool,
        ledger: &mut PrivacyLedger,
    ) -> Result<VerifiedModelBadge, NeuralError> {
        let _writer_guard = acquire_model_writer_lock();
        let (mut file, badge) = relocate_and_reverify_model_file(
            model_id,
            quant_format,
            kv_precision,
            staged_path,
            final_path,
            expected_sha256,
            expected_size_bytes,
        )?;
        let immutable_bytes = if expected_size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
            let (arc_bytes, _) = read_and_verify_model_fd_immutable(
                model_id,
                quant_format,
                kv_precision,
                &mut file,
                expected_sha256,
                expected_size_bytes,
            )?;
            Some(arc_bytes)
        } else {
            None
        };
        self.install_verified_model_fd(
            file,
            immutable_bytes,
            Some(expected_sha256.to_string()),
            &badge,
            final_path,
            is_router,
            ledger,
        );
        Ok(badge)
    }

    /// Serialize streaming model writes under `MODEL_WRITER_MUTEX`, enforce exact
    /// `expected_size_bytes` ceiling during writes, re-verify SHA-256 after atomic rename,
    /// retain immutable `Arc<[u8]>`, and register in `ledger`.
    #[allow(clippy::too_many_arguments)]
    pub fn write_and_register_verified_model_against_digest<R: Read>(
        &mut self,
        model_id: &str,
        quant_format: &str,
        kv_precision: &str,
        reader: R,
        dest_path: &Path,
        expected_sha256: &str,
        expected_size_bytes: u64,
        is_router: bool,
        ledger: &mut PrivacyLedger,
    ) -> Result<VerifiedModelBadge, NeuralError> {
        let _writer_guard = acquire_model_writer_lock();
        let (mut file, badge) = write_and_verify_model_artifact_capped(
            model_id,
            quant_format,
            kv_precision,
            reader,
            dest_path,
            expected_sha256,
            expected_size_bytes,
        )?;
        let immutable_bytes = if expected_size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
            let (arc_bytes, _) = read_and_verify_model_fd_immutable(
                model_id,
                quant_format,
                kv_precision,
                &mut file,
                expected_sha256,
                expected_size_bytes,
            )?;
            Some(arc_bytes)
        } else {
            None
        };
        self.install_verified_model_fd(
            file,
            immutable_bytes,
            Some(expected_sha256.to_string()),
            &badge,
            dest_path,
            is_router,
            ledger,
        );
        Ok(badge)
    }

    #[allow(clippy::too_many_arguments)]
    fn install_verified_model_fd(
        &mut self,
        file: File,
        immutable_bytes: Option<Arc<[u8]>>,
        expected_sha256: Option<String>,
        badge: &VerifiedModelBadge,
        path: &Path,
        is_router: bool,
        ledger: &mut PrivacyLedger,
    ) {
        ledger.register_verified_model(badge.clone());
        if is_router {
            if let Some(prev) = self.router_engine.take() {
                let _ = prev.advise_release_weight_pages();
            }
            self.router_quant_format = Some(badge.quant_format.clone());
            self.router_path = Some(path.to_path_buf());
            self.router_verified_file = Some(file);
            self.router_verified_bytes = immutable_bytes;
            self.router_expected_sha256 = expected_sha256;
            self.router_verified_size = Some(badge.size_bytes);
            self.router_fd_sha256_verified = badge.sha256_verified;
            self.router_model_id = Some(badge.model_id.clone());
        } else {
            let _ = self.evict_builder_after_coder_swap();
            self.builder_path = Some(path.to_path_buf());
            self.builder_verified_file = Some(file);
            self.builder_verified_bytes = immutable_bytes;
            self.builder_expected_sha256 = expected_sha256;
            self.builder_verified_size = Some(badge.size_bytes);
            self.builder_fd_sha256_verified = badge.sha256_verified;
            self.builder_model_id = Some(badge.model_id.clone());
        }
    }

    /// Update the active router quantization/variant tag and/or empirical v4 device group ID.
    pub fn set_router_metadata(
        &mut self,
        quant_format: Option<String>,
        device_group_id: Option<String>,
    ) {
        if let Some(q) = quant_format {
            self.router_quant_format = Some(q);
        }
        if let Some(g) = device_group_id.filter(|s| !s.trim().is_empty()) {
            self.router_device_group_id = g;
        }
    }

    /// Return the active verified router quantization/variant tag, if known.
    pub fn router_quant_format(&self) -> Option<&str> {
        self.router_quant_format.as_deref()
    }

    /// Return the empirical Promptless v4 device group ID active for this host.
    pub fn router_device_group_id(&self) -> &str {
        &self.router_device_group_id
    }

    /// Returns `true` when the active router is a Selfware Promptless v4 model
    /// (`SELFWARE-V4-PROMPTLESS-*`) that takes ~41-token zero-schema prompts.
    pub fn is_promptless_v4_router(&self) -> bool {
        self.router_quant_format.as_deref().is_some_and(|q| {
            q.starts_with("SELFWARE-V4-PROMPTLESS")
                || q.starts_with("SELFWARE-V4_")
                || q.starts_with("SELFWARE-V5")
        })
    }

    /// Returns `true` when the active router supports v4.4+ bounded multi-step
    /// tool chaining (2–3 sequential calls inside `ROUTER_CHAIN_MAX_TOKENS = 256`).
    pub fn is_promptless_v4_4_chain_router(&self) -> bool {
        self.router_quant_format.as_deref().is_some_and(|q| {
            q.starts_with("SELFWARE-V4_4")
                || q.starts_with("SELFWARE-V4_5")
                || q.starts_with("SELFWARE-V5")
        })
    }

    /// Returns `true` when the active router is a v4.5+ Frontier model using compact
    /// `pref=<units>,<CUR>,<theme>,<iso>` headers (`build_promptless_v4_5_router_prompt`).
    pub fn is_promptless_v4_5_frontier_router(&self) -> bool {
        self.router_quant_format
            .as_deref()
            .is_some_and(|q| q.starts_with("SELFWARE-V4_5") || q.starts_with("SELFWARE-V5"))
    }

    /// Returns `true` when the active router is a fine-tuned Selfware FunctionGemma
    /// model (`SELFWARE-V3-*`, `SELFWARE-V4-*`, or `SELFWARE-V5-*`) that MUST NOT
    /// be forced with `FG_PRIME` so zero-tool safety abstention works natively on-device.
    pub fn is_finetuned_selfware_router(&self) -> bool {
        let quant_ft = self.router_quant_format.as_deref().is_some_and(|q| {
            let up = q.trim().to_ascii_uppercase();
            up.starts_with("SELFWARE-V3")
                || up.starts_with("SELFWARE-V4")
                || up.starts_with("SELFWARE-V5")
                || up.starts_with("SELFWARE-V6")
                || up.starts_with("SELFWARE-V7")
                || up.contains("AWQ-RCO")
                || up.contains("Q8L-EMBQ8")
                || up.contains("B08")
                || up.contains("CALM-LAUNCH")
        });
        let id_ft = self.router_model_id.as_deref().is_some_and(|id| {
            let low = id.trim().to_ascii_lowercase().replace('_', "-");
            low.contains("-v3")
                || low.contains("-v4")
                || low.contains("-v5")
                || low.contains("-v6")
                || low.contains("-v7")
                || low.contains("b08")
                || low.contains("calm-launch")
                || low.contains("boot-assistant-ft")
        });
        quant_ft || id_ft
    }

    /// Return the active router prompt protocol label (`promptless_v4`,
    /// `full_schema_v3_unprimed`, or `full_schema_primed`).
    pub fn router_prompt_mode(&self) -> &'static str {
        if self.is_promptless_v4_router() {
            "promptless_v4"
        } else if self.is_finetuned_selfware_router() {
            "full_schema_v3_unprimed"
        } else {
            "full_schema_primed"
        }
    }

    /// Attach a pre-loaded [`NativeGemma4Engine`] (e.g., from synthetic GGUF bytes in tests).
    pub fn with_health_engine(
        mut self,
        engine: NativeGemma4Engine,
        capability: Option<MedGemmaE4bCapability>,
    ) -> Self {
        self.set_health_engine(Some(engine), capability);
        self
    }

    /// Replace or clear the resident [`NativeGemma4Engine`] slot.
    pub fn set_health_engine(
        &mut self,
        engine: Option<NativeGemma4Engine>,
        capability: Option<MedGemmaE4bCapability>,
    ) {
        if let Some(mut prev) = self.health_engine.take() {
            prev.burn_ephemeral_session();
            let _ = prev.advise_release_weight_pages();
        }
        self.health_model_id = engine.as_ref().map(|e| e.model_id().to_string());
        if engine.is_none() {
            self.health_fd_sha256_verified = false;
        }
        self.health_engine = engine;
        self.health_capability = capability;
        self.health_ephemeral_active = false;
    }

    /// Returns `true` when MedGemma 2 E4B is loaded in RAM or has a verified GGUF path/descriptor ready.
    pub fn has_health_engine(&self) -> bool {
        self.health_engine.is_some()
            || self.health_verified_file.is_some()
            || self.health_path.is_some()
    }

    /// Returns `true` when the MedGemma 2 E4B engine is currently resident in RAM.
    pub fn is_health_engine_loaded(&self) -> bool {
        self.health_engine.is_some()
    }

    /// Return the cached [`MedGemmaE4bCapability`] assessment if MedGemma was probed or loaded.
    pub fn health_capability(&self) -> Option<&MedGemmaE4bCapability> {
        self.health_capability.as_ref()
    }

    /// Returns `true` when this runtime's Metal lifecycle guard is currently backgrounded.
    pub fn is_backgrounded(&self) -> bool {
        if let Some(guard) = &self.isolated_gpu_guard {
            self.gpu_backgrounded || guard.is_gpu_backgrounded()
        } else {
            self.gpu_backgrounded || is_gpu_backgrounded()
        }
    }

    /// Active router (FunctionGemma 270M) KV-cache precision (`builder_kv_precision_override`
    /// if explicitly set, otherwise the RAM/thermal-adaptive compressed KV precision).
    pub const fn active_router_kv_precision(&self) -> KvPrecision {
        match self.builder_kv_precision_override {
            Some(prec) => prec,
            None => self.router_kv_precision,
        }
    }

    /// Active builder (LFM3-1.7B) KV-cache precision (`builder_kv_precision_override` if
    /// explicitly set, otherwise the RAM/thermal-adaptive compressed KV precision with a
    /// hard guard preventing auto/default paths from ever falling back to slow `Q8_0`).
    pub const fn active_builder_kv_precision(&self) -> KvPrecision {
        match self.builder_kv_precision_override {
            Some(prec) => prec,
            None => sanitize_lfm3_auto_kv_precision(self.builder_kv_precision),
        }
    }

    /// Return any explicit KV-cache precision override (`None` = Auto).
    pub const fn kv_precision_override(&self) -> Option<KvPrecision> {
        self.builder_kv_precision_override
    }

    /// Synchronize the adaptive (Auto) router & builder KV-cache precisions from `device`
    /// without clobbering an explicit caller override.
    pub fn sync_default_builder_kv_precision(&mut self, device: &MobileDeviceProfile) {
        self.router_kv_precision = recommend_mobile_router_kv_precision(device);
        self.builder_kv_precision =
            sanitize_lfm3_auto_kv_precision(recommend_mobile_builder_kv_precision(device));
    }

    /// Set or clear an explicit mobile KV-cache precision override (`None` = Auto)
    /// for BOTH Tier 1 FunctionGemma (4-bit GSQ / TurboQuant / FWHT / Q8 / F16) and
    /// Tier 2 LFM3 Builder.
    ///
    /// If either engine is currently loaded with a different KV precision, evicts it
    /// cleanly (`advise_release_weight_pages()`) so the next turn reloads with the new
    /// precision. Returns the active canonical precision label.
    pub fn set_kv_precision_override(&mut self, precision: Option<KvPrecision>) -> &'static str {
        let prev_builder = self.active_builder_kv_precision();
        let prev_router = self.active_router_kv_precision();
        self.builder_kv_precision_override = precision;
        let next_builder = self.active_builder_kv_precision();
        let next_router = self.active_router_kv_precision();
        if prev_builder != next_builder {
            if let Some(builder) = self.builder_engine.take() {
                let _ = builder.advise_release_weight_pages();
            }
            self.builder_grammar_vocab = None;
        }
        if prev_router != next_router {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
        }
        canonical_kv_precision_label(next_builder)
    }

    /// Update active privacy policy used during Micro-App validation.
    pub fn set_privacy_mode(&mut self, mode: PrivacyMode) {
        self.privacy_mode = mode;
    }

    /// Returns `true` when FunctionGemma 270M IT is loaded or has a verified path/descriptor ready to swap in.
    pub fn has_router(&self) -> bool {
        self.router_engine.is_some()
            || self.router_verified_bytes.is_some()
            || self.router_verified_file.is_some()
            || self.router_path.is_some()
    }

    /// Returns `true` when LFM3-1.7B GSQ-RCO is loaded or has a verified path/descriptor ready to load.
    pub fn has_builder(&self) -> bool {
        self.builder_engine.is_some()
            || self.builder_verified_bytes.is_some()
            || self.builder_verified_file.is_some()
            || self.builder_path.is_some()
    }

    /// Returns `true` when the Tier 1 FunctionGemma engine is currently resident in RAM.
    pub fn is_router_loaded(&self) -> bool {
        self.router_engine.is_some()
    }

    /// Returns `true` when the Tier 2 LFM3-1.7B builder engine is currently resident in RAM.
    pub fn is_builder_loaded(&self) -> bool {
        self.builder_engine.is_some()
    }

    /// Returns `true` when the Tier 2 LFM3-1.7B builder/coder is either resident in RAM
    /// or has a verified on-disk GGUF path ready to load, and GPU execution is not backgrounded.
    pub fn builder_is_ready(&self) -> bool {
        !self.is_backgrounded() && self.has_builder()
    }

    /// Returns `true` **iff** local Tier 2 LFM3-1.7B builder execution is permitted under
    /// foreground lifecycle, FD-bound SHA-256 verification, active model tier (`Tier2Builder*`),
    /// measured RAM floor eligibility, and non-Critical thermal posture (`P0 #4`, `P1 #4`, `P1 #5`).
    pub fn is_builder_execution_permitted(&self) -> bool {
        !self.is_backgrounded()
            && self.has_builder()
            && self.builder_fd_sha256_verified
            && matches!(
                self.active_tier,
                ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
            )
            && self.is_active_builder_tier_ram_eligible()
            && self.current_thermal_code() < 3
            && !self.applied_thermal_clamp.evict_tier2_builder
    }

    /// Returns `true` **iff** local MedGemma 2 E4B execution is permitted under foreground
    /// lifecycle, FD-bound SHA-256 verification, `active_tier == ModelTier::MedGemma2E4b`,
    /// and non-Critical thermal posture (`P1 #5`).
    pub fn is_medgemma_execution_permitted(&self) -> bool {
        !self.is_backgrounded()
            && self.has_health_engine()
            && self.health_fd_sha256_verified
            && self.active_tier == ModelTier::MedGemma2E4b
            && self.current_thermal_code() < 3
            && !self.applied_thermal_clamp.evict_tier2_builder
    }

    /// Zeroize any ephemeral session, release weight pages, and evict `self.health_engine = None` (`P1 #5`).
    pub fn evict_health_engine(&mut self) -> bool {
        self.health_ephemeral_active = false;
        if let Some(mut health) = self.health_engine.take() {
            health.burn_ephemeral_session();
            health.set_ephemeral_cpu_only(false);
            let _ = health.advise_release_weight_pages();
            drop(health);
            true
        } else {
            false
        }
    }

    /// Current RAM residency policy.
    pub const fn residency_policy(&self) -> ResidencyPolicy {
        self.residency_policy
    }

    /// Evict the resident Tier 1 FunctionGemma router cleanly for a Track 4B
    /// `SingleResidentSwap` coder handoff.
    ///
    /// Calls `advise_release_weight_pages()` (`madvise(MADV_DONTNEED)`) and drops
    /// `self.router_engine` so `~250–350 MiB` of weight/KV/Metal scratch memory is
    /// reclaimed before loading the Track 4B coder. Returns `true` if a resident
    /// router engine was evicted, or `false` if none was currently loaded.
    pub fn evict_router_for_coder_swap(&mut self) -> bool {
        if let Some(router) = self.router_engine.take() {
            let _ = router.advise_release_weight_pages();
            drop(router);
            true
        } else {
            false
        }
    }

    /// Symmetric Track 4B post-swap teardown: evict any resident Tier 2 builder/coder
    /// engine cleanly via `advise_release_weight_pages()` and clear its cached grammar vocab.
    ///
    /// Returns `true` if a resident builder engine was evicted, or `false` otherwise.
    pub fn evict_builder_after_coder_swap(&mut self) -> bool {
        self.builder_grammar_vocab = None;
        if let Some(builder) = self.builder_engine.take() {
            let _ = builder.advise_release_weight_pages();
            drop(builder);
            true
        } else {
            false
        }
    }

    /// Classify Track 4B on-device coder residency from live available RAM / Jetsam
    /// headroom, thermal state, battery level, and external charging status.
    ///
    /// Exact hardened thresholds (71-device fleet verified):
    /// - `available_ram_mb >= 2_800` & `ThermalState <= Fair` & `(plugged_in || battery_pct >= 15)`
    ///   -> [`Track4bResidencyTier::DualResident`]
    /// - `1_750..=2_799 MiB` (or `ThermalState::Serious` with `>= 1_750 MiB`) & adequate battery
    ///   -> [`Track4bResidencyTier::SingleResidentSwap`] (requires router eviction)
    /// - `< 1_750 MiB`, `ThermalState::Critical`, or unplugged `battery_pct < 15`
    ///   -> [`Track4bResidencyTier::RouterOnly`] (hard refusal; offer `paired_lan`)
    pub fn classify_track4b_coder_residency(
        &self,
        available_ram_mb: u64,
        thermal: ThermalState,
        battery_pct: u8,
        plugged_in: bool,
    ) -> Track4bResidencyDecision {
        if thermal == ThermalState::Critical {
            return Track4bResidencyDecision {
                tier: Track4bResidencyTier::RouterOnly,
                allow_local_coder: false,
                requires_router_eviction: false,
                recommended_context_tokens: 0,
                recommended_kv_precision: "none".to_string(),
                refusal_reason: Some("thermal_critical".to_string()),
                rationale: format!(
                    "ThermalState::Critical refuses local Track 4B coder (avail={available_ram_mb} MiB); escalate to paired_lan"
                ),
            };
        }

        if !plugged_in && battery_pct < TRACK4B_MIN_UNPLUGGED_BATTERY_PCT {
            return Track4bResidencyDecision {
                tier: Track4bResidencyTier::RouterOnly,
                allow_local_coder: false,
                requires_router_eviction: false,
                recommended_context_tokens: 0,
                recommended_kv_precision: "none".to_string(),
                refusal_reason: Some("unplugged_low_battery".to_string()),
                rationale: format!(
                    "Unplugged battery {battery_pct}% is below {TRACK4B_MIN_UNPLUGGED_BATTERY_PCT}% floor for local Track 4B coder; connect power or escalate to paired_lan"
                ),
            };
        }

        if available_ram_mb < TRACK4B_SWAP_MIN_RAM_MB {
            return Track4bResidencyDecision {
                tier: Track4bResidencyTier::RouterOnly,
                allow_local_coder: false,
                requires_router_eviction: false,
                recommended_context_tokens: 0,
                recommended_kv_precision: "none".to_string(),
                refusal_reason: Some("insufficient_ram_headroom".to_string()),
                rationale: format!(
                    "Available RAM {available_ram_mb} MiB is below {TRACK4B_SWAP_MIN_RAM_MB} MiB SingleResidentSwap floor; keep router-only and offer paired_lan"
                ),
            };
        }

        if available_ram_mb < TRACK4B_DUAL_RESIDENT_MIN_RAM_MB || thermal == ThermalState::Serious {
            let ctx = if available_ram_mb < 1_900 {
                2_048
            } else {
                4_096
            };
            return Track4bResidencyDecision {
                tier: Track4bResidencyTier::SingleResidentSwap,
                allow_local_coder: true,
                requires_router_eviction: true,
                recommended_context_tokens: ctx,
                recommended_kv_precision: "TurboQuantK3V2".to_string(),
                refusal_reason: None,
                rationale: format!(
                    "SingleResidentSwap active (avail={available_ram_mb} MiB, thermal={thermal:?}, ctx={ctx}, kv=TurboQuantK3V2): evict router before Track 4B load"
                ),
            };
        }

        let ctx = if available_ram_mb >= 4_400 {
            16_384
        } else if available_ram_mb >= 3_400 {
            8_192
        } else {
            4_096
        };
        Track4bResidencyDecision {
            tier: Track4bResidencyTier::DualResident,
            allow_local_coder: true,
            requires_router_eviction: false,
            recommended_context_tokens: ctx,
            recommended_kv_precision: "GsqQ4_0".to_string(),
            refusal_reason: None,
            rationale: format!(
                "DualResident active (avail={available_ram_mb} MiB >= {TRACK4B_DUAL_RESIDENT_MIN_RAM_MB} MiB, thermal={thermal:?}, ctx={ctx}, kv=GsqQ4_0)"
            ),
        }
    }

    /// Current active model tier.
    pub const fn active_tier(&self) -> ModelTier {
        self.active_tier
    }

    /// Downgrade `active_tier` from [`ModelTier::PairedLanOffload`] back to
    /// [`ModelTier::Tier1RouterOnly`] whenever no live authenticated paired LAN session
    /// is verified, evicting any resident builder on non-builder tiers (`P1 #4`, `P0 #4`).
    pub fn downgrade_from_unauthenticated_lan_offload(&mut self) -> bool {
        self.authenticated_lan_session = false;
        self.authenticated_lan_executions = 0;
        if !matches!(
            self.active_tier,
            ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
        ) {
            let _ = self.evict_builder_after_coder_swap();
        }
        if self.active_tier == ModelTier::PairedLanOffload {
            let _ = self.evict_builder_after_coder_swap();
            self.active_tier = ModelTier::Tier1RouterOnly;
            true
        } else {
            false
        }
    }

    /// Evict any resident router, builder, or health engine lacking FD-bound SHA-256 verification
    /// so unverified weights can never execute as `InferenceMode::NeuralLive` (`P1 #7` / `P1 #8`).
    pub fn evict_unverified_engines(&mut self) -> bool {
        let mut evicted = false;
        if self.router_engine.is_some() && !self.router_fd_sha256_verified {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
            evicted = true;
        }
        if self.builder_engine.is_some() && !self.builder_fd_sha256_verified {
            let _ = self.evict_builder_after_coder_swap();
            if matches!(
                self.active_tier,
                ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
            ) {
                self.active_tier = ModelTier::Tier1RouterOnly;
            }
            evicted = true;
        }
        if self.health_engine.is_some() && !self.health_fd_sha256_verified {
            if let Some(mut health) = self.health_engine.take() {
                if self.health_ephemeral_active {
                    health.burn_ephemeral_session();
                    health.set_ephemeral_cpu_only(false);
                    self.health_ephemeral_active = false;
                }
                let _ = health.advise_release_weight_pages();
            }
            evicted = true;
        }
        evicted
    }

    /// Current configured maximum context window for the Tier 2 builder.
    pub const fn builder_max_context(&self) -> usize {
        self.builder_max_context
    }

    /// Optional explicit user/caller `max_context` override (`>= 128`, `P1 #7`).
    pub const fn requested_max_context_override(&self) -> Option<usize> {
        self.requested_max_context_override
    }

    /// Set or clear (`None`) the user-requested `max_context` override (`>= 128`, `P1 #7`),
    /// always clamped to `min(override, thermal_device_cap)`.
    pub fn set_requested_max_context_override(
        &mut self,
        override_ctx: Option<usize>,
    ) -> Result<usize, String> {
        if let Some(ctx) = override_ctx {
            if ctx < MIN_MAX_CONTEXT_OVERRIDE {
                return Err(format!(
                    "max_context ({ctx}) must be >= {MIN_MAX_CONTEXT_OVERRIDE}"
                ));
            }
        }
        self.requested_max_context_override = override_ctx.map(|c| c.min(32_768));
        if let Some(ov) = self.requested_max_context_override {
            let thermal_cap = self.applied_thermal_clamp.max_context_tokens.max(64);
            let effective = ov.min(thermal_cap).max(64);
            self.builder_max_context = effective;
            self.router_max_context = ROUTER_MAX_CONTEXT.min(effective);
            if self
                .builder_engine
                .as_ref()
                .is_some_and(|e| NativeCausalModel::max_context(e) > effective)
            {
                let _ = self.evict_builder_after_coder_swap();
            }
            if self
                .router_engine
                .as_ref()
                .is_some_and(|e| NativeCausalModel::max_context(e) > self.router_max_context)
            {
                let _ = self.evict_router_for_coder_swap();
            }
        }
        Ok(self.builder_max_context)
    }

    /// Update the configured Tier 2 builder context window (clamped to safe mobile bounds AND
    /// active thermal clamp / override so reloads can never bypass `applied_thermal_clamp`).
    pub fn set_builder_max_context(&mut self, ctx_size: usize) {
        let thermal_cap = self.applied_thermal_clamp.max_context_tokens.max(64);
        let override_cap = self
            .requested_max_context_override
            .map_or(usize::MAX, |ov| ov.max(MIN_MAX_CONTEXT_OVERRIDE));
        let clamped = ctx_size
            .clamp(64, 32_768)
            .min(thermal_cap)
            .min(override_cap);
        self.builder_max_context = clamped;
        if self
            .builder_engine
            .as_ref()
            .is_some_and(|e| NativeCausalModel::max_context(e) > clamped)
        {
            let _ = self.evict_builder_after_coder_swap();
        }
    }

    /// Current verified Tier 1 router model identifier, if discovered or loaded.
    pub fn router_model_id(&self) -> Option<&str> {
        self.router_model_id.as_deref()
    }

    /// Current verified Tier 2 builder model identifier, if discovered or loaded.
    pub fn builder_model_id(&self) -> Option<&str> {
        self.builder_model_id.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn set_active_model_ids_for_test(
        &mut self,
        router_model_id: Option<&str>,
        builder_model_id: Option<&str>,
    ) {
        self.router_model_id = router_model_id.map(str::to_string);
        self.builder_model_id = builder_model_id.map(str::to_string);
    }

    /// Grammar constraint telemetry recorded on the most recent LFM3 synthesis turn.
    pub const fn last_grammar_stats(&self) -> GrammarMaskStats {
        self.last_grammar_stats
    }

    /// Cumulative grammar constraint telemetry across all LFM3 synthesis turns.
    pub const fn cumulative_grammar_stats(&self) -> GrammarMaskStats {
        self.cumulative_grammar_stats
    }

    /// Scan `models_dir` for exact pinned mobile GGUF weights, cryptographically verify
    /// SHA-256 digests (rejecting tampered/symlinked files), register verified badges
    /// in `ledger`, and load engines according to the device RAM residency policy.
    pub fn load_models_from_dir(
        &mut self,
        models_dir: &Path,
        ledger: &mut PrivacyLedger,
        device: &MobileDeviceProfile,
    ) -> Result<LoadedModelsReport, NeuralError> {
        if !models_dir.exists() || !models_dir.is_dir() {
            return Err(NeuralError::ModelsDirUnavailable {
                path: models_dir.display().to_string(),
                reason: "directory does not exist or is not a directory".to_string(),
            });
        }

        let plan = plan_mobile_runtime(device);
        self.device_ram_gate = Some((
            device.ram_measured,
            device.total_ram_mb,
            device.available_ram_mb,
        ));
        // Gate residency off measured `available_ram_mb` (Darwin `os_proc_available_memory()` Jetsam
        // ceiling on iOS, `/proc/meminfo` `MemAvailable` on Android) + thermal/low-power posture
        // instead of raw `total_ram_mb` so unmeasured or mid-tier phones stay in SingleResidentSwap
        // and never breach Jetsam/LMKD limits.
        self.residency_policy = if !device.ram_measured
            || device.total_ram_mb <= 4_096
            || device.available_ram_mb < TRACK4B_DUAL_RESIDENT_MIN_RAM_MB
            || matches!(
                device.thermal_state,
                ThermalState::Serious | ThermalState::Critical
            )
            || device.low_power_mode
        {
            ResidencyPolicy::SingleResidentSwap
        } else {
            ResidencyPolicy::DualResident
        };
        let base_planned_ctx = plan.max_context_tokens.clamp(4_096, 32_768);
        let planned_ctx = match self.requested_max_context_override {
            Some(ov) => ov.max(MIN_MAX_CONTEXT_OVERRIDE).min(base_planned_ctx),
            None => base_planned_ctx,
        };
        self.router_kv_precision = recommend_mobile_router_kv_precision(device);
        self.builder_kv_precision =
            sanitize_lfm3_auto_kv_precision(recommend_mobile_builder_kv_precision(device));
        self.privacy_mode = ledger.privacy_mode;
        self.router_device_group_id = classify_device_group_id(device).to_string();

        // Release any previously loaded engines before switching directories.
        self.unload_all();

        let thermal_code = match device.thermal_state {
            ThermalState::Nominal => 0,
            ThermalState::Fair => 1,
            ThermalState::Serious => 2,
            ThermalState::Critical => 3,
        };
        let clamp = self.apply_measured_thermal_and_context_settings(thermal_code, planned_ctx);
        self.builder_max_context = clamp.max_context_tokens;

        let mut verified_badges = Vec::new();
        let mut warnings = Vec::new();

        // 1. Discover & FD-bound SHA-256-verify Tier 1 Router across:
        //    (a) pinned Unsloth GGUF (`functiongemma-270m-it-UD-Q6_K_XL.gguf`),
        //    (b) pre-bundled surgical ONNX-GQA / Selfware v3 / Promptless v4 GGUF
        //        (`functiongemma-270m-it-bundled.gguf`), or
        //    (c) raw `onnx-community/functiongemma-270m-it-ONNX-GQA` quartet (`model_q4f16.onnx`).
        let router_gguf_candidate = models_dir.join(ROUTER_GGUF_FILENAME);
        let router_bundled_candidate = models_dir.join(ROUTER_BUNDLED_GGUF_FILENAME);
        let router_onnx_candidate = models_dir.join(ROUTER_ONNX_GQA_FILENAME);
        if router_gguf_candidate.exists() || router_gguf_candidate.symlink_metadata().is_ok() {
            let (mut router_file, badge) =
                open_and_verify_pinned_model_fd(TIER1_ROUTER_MODEL_ID, &router_gguf_candidate)?;
            let expected_sha = find_pinned_model(TIER1_ROUTER_MODEL_ID)
                .map(|s| s.sha256.to_string())
                .unwrap_or_default();
            let arc_bytes = if badge.size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
                let (ab, _) = read_and_verify_model_fd_immutable(
                    &badge.model_id,
                    &badge.quant_format,
                    &badge.kv_precision,
                    &mut router_file,
                    &expected_sha,
                    badge.size_bytes,
                )?;
                Some(ab)
            } else {
                None
            };
            self.router_quant_format = Some(badge.quant_format.clone());
            self.router_verified_file = Some(router_file);
            self.router_verified_bytes = arc_bytes;
            self.router_expected_sha256 = Some(expected_sha);
            self.router_verified_size = Some(badge.size_bytes);
            self.router_fd_sha256_verified = badge.sha256_verified;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.router_path = Some(router_gguf_candidate);
            self.router_model_id = Some(TIER1_ROUTER_MODEL_ID.to_string());
        } else if router_bundled_candidate.exists()
            || router_bundled_candidate.symlink_metadata().is_ok()
        {
            let (mut router_file, badge) =
                open_and_verify_bundled_functiongemma_fd(&router_bundled_candidate)?;
            let expected_sha = PINNED_FUNCTIONGEMMA_BUNDLED_VARIANTS
                .iter()
                .find(|v| v.quant_format == badge.quant_format && v.size_bytes == badge.size_bytes)
                .map(|v| v.sha256.to_string())
                .unwrap_or_default();
            let arc_bytes = if badge.size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
                let (ab, _) = read_and_verify_model_fd_immutable(
                    &badge.model_id,
                    &badge.quant_format,
                    &badge.kv_precision,
                    &mut router_file,
                    &expected_sha,
                    badge.size_bytes,
                )?;
                Some(ab)
            } else {
                None
            };
            self.router_quant_format = Some(badge.quant_format.clone());
            self.router_verified_file = Some(router_file);
            self.router_verified_bytes = arc_bytes;
            self.router_expected_sha256 = Some(expected_sha);
            self.router_verified_size = Some(badge.size_bytes);
            self.router_fd_sha256_verified = badge.sha256_verified;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.router_path = Some(router_bundled_candidate);
            self.router_model_id = Some(FUNCTIONGEMMA_BUNDLED_MODEL_ID.to_string());
        } else if router_onnx_candidate.exists() || router_onnx_candidate.symlink_metadata().is_ok()
        {
            let badge = verify_functiongemma_onnx_gqa_dir(models_dir)?;
            self.router_quant_format = Some(badge.quant_format.clone());
            self.router_fd_sha256_verified = badge.sha256_verified;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.router_path = Some(router_onnx_candidate);
            self.router_model_id = Some(FUNCTIONGEMMA_ONNX_GQA_MODEL_ID.to_string());
        } else {
            warnings.push(format!(
                "Tier 1 router ('{ROUTER_GGUF_FILENAME}', '{ROUTER_BUNDLED_GGUF_FILENAME}', or '{ROUTER_ONNX_GQA_FILENAME}') not found in {}",
                models_dir.display()
            ));
        }

        // 2. Discover & FD-bound SHA-256-verify Tier 2 Builder (prefer Q6_K_SLQ only when live
        //    available RAM / Jetsam ceiling >= 3,800 MiB and thermals are nominal/fair, and
        //    also verify any secondary builder variant present so `switch_model_tier` can switch).
        let slq_candidate = models_dir.join(BUILDER_SLQ_GGUF_FILENAME);
        let gsq_1gb_candidate = models_dir.join(BUILDER_1GB_GGUF_FILENAME);
        let has_slq_file = slq_candidate.exists() || slq_candidate.symlink_metadata().is_ok();
        let has_1gb_file =
            gsq_1gb_candidate.exists() || gsq_1gb_candidate.symlink_metadata().is_ok();

        let can_run_1gb =
            device.ram_measured && device.total_ram_mb > 4_096 && device.available_ram_mb >= 2_048;
        let can_run_slq =
            device.ram_measured && device.total_ram_mb > 6_144 && device.available_ram_mb >= 3_072;
        let prefer_slq = can_run_slq
            && device.total_ram_mb >= 8_192
            && device.available_ram_mb >= TRACK4B_SLQ_MIN_RAM_MB
            && !matches!(
                device.thermal_state,
                ThermalState::Serious | ThermalState::Critical
            )
            && !device.low_power_mode;

        let chosen_builder = if prefer_slq && has_slq_file {
            Some((
                TIER2_SLQ_BUILDER_MODEL_ID,
                slq_candidate.clone(),
                ModelTier::Tier2BuilderSlq1_6Gb,
                true,
            ))
        } else if has_1gb_file {
            Some((
                TIER2_BUILDER_MODEL_ID,
                gsq_1gb_candidate.clone(),
                ModelTier::Tier2Builder1Gb,
                can_run_1gb,
            ))
        } else if has_slq_file {
            Some((
                TIER2_SLQ_BUILDER_MODEL_ID,
                slq_candidate.clone(),
                ModelTier::Tier2BuilderSlq1_6Gb,
                can_run_slq,
            ))
        } else {
            None
        };

        if let Some((builder_id, builder_path, tier, tier_ram_eligible)) = chosen_builder {
            let (mut builder_file, badge) =
                open_and_verify_pinned_model_fd(builder_id, &builder_path)?;
            let expected_sha = find_pinned_model(builder_id)
                .map(|s| s.sha256.to_string())
                .unwrap_or_default();
            let arc_bytes =
                if tier_ram_eligible && badge.size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
                    let (ab, _) = read_and_verify_model_fd_immutable(
                        &badge.model_id,
                        &badge.quant_format,
                        &badge.kv_precision,
                        &mut builder_file,
                        &expected_sha,
                        badge.size_bytes,
                    )?;
                    Some(ab)
                } else {
                    None
                };
            if tier_ram_eligible {
                self.builder_verified_file = Some(builder_file);
                self.builder_verified_bytes = arc_bytes;
                self.builder_expected_sha256 = Some(expected_sha);
                self.builder_verified_size = Some(badge.size_bytes);
                self.builder_fd_sha256_verified = badge.sha256_verified;
            }
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            if builder_id == TIER2_SLQ_BUILDER_MODEL_ID {
                self.builder_slq_path = Some(builder_path.clone());
                if has_1gb_file {
                    let (_alt_file, alt_badge) = open_and_verify_pinned_model_fd(
                        TIER2_BUILDER_MODEL_ID,
                        &gsq_1gb_candidate,
                    )?;
                    ledger.register_verified_model(alt_badge.clone());
                    verified_badges.push(alt_badge);
                    self.builder_1gb_path = Some(gsq_1gb_candidate);
                }
            } else {
                self.builder_1gb_path = Some(builder_path.clone());
                if has_slq_file {
                    let (_alt_file, alt_badge) = open_and_verify_pinned_model_fd(
                        TIER2_SLQ_BUILDER_MODEL_ID,
                        &slq_candidate,
                    )?;
                    ledger.register_verified_model(alt_badge.clone());
                    verified_badges.push(alt_badge);
                    self.builder_slq_path = Some(slq_candidate);
                }
            }
            if tier_ram_eligible
                && self.thermal_code < 3
                && !self.applied_thermal_clamp.evict_tier2_builder
            {
                self.builder_path = Some(builder_path);
                self.builder_model_id = Some(builder_id.to_string());
                self.active_tier = tier;
            } else {
                if tier_ram_eligible {
                    self.builder_path = Some(builder_path);
                    self.builder_model_id = Some(builder_id.to_string());
                } else {
                    warnings.push(format!(
                        "Tier 2 builder '{builder_id}' verified on disk but deactivated: measured RAM floor not met (ram_measured={}, total={} MiB, available={} MiB)",
                        device.ram_measured, device.total_ram_mb, device.available_ram_mb
                    ));
                }
                self.active_tier = ModelTier::Tier1RouterOnly;
            }
        } else {
            self.active_tier = ModelTier::Tier1RouterOnly;
            warnings.push(format!(
                "Tier 2 builder GGUF ('{BUILDER_1GB_GGUF_FILENAME}' or '{BUILDER_SLQ_GGUF_FILENAME}') not found in {}",
                models_dir.display()
            ));
        }

        // 3. Eagerly load FunctionGemma 270M IT in DualResident mode from the verified open FD.
        if self.residency_policy == ResidencyPolicy::DualResident && self.has_router() {
            self.ensure_router_loaded()?;
        }

        let router_backend = self
            .router_engine
            .as_ref()
            .map(|e| e.compute_backend().as_str().to_string());
        let builder_backend = self
            .builder_engine
            .as_ref()
            .map(|e| NativeCausalModel::compute_backend(e).as_str().to_string());

        Ok(LoadedModelsReport {
            models_dir: models_dir.display().to_string(),
            residency_policy: self.residency_policy,
            router_loaded: self.router_engine.is_some(),
            router_model_id: self.router_model_id.clone(),
            router_quant_format: self.router_quant_format.clone(),
            router_prompt_mode: Some(self.router_prompt_mode().to_string()),
            router_device_group_id: Some(self.router_device_group_id.clone()),
            router_backend,
            builder_available: self.builder_path.is_some() || self.builder_engine.is_some(),
            builder_loaded: self.builder_engine.is_some(),
            builder_model_id: self.builder_model_id.clone(),
            builder_backend,
            kv_precision: canonical_kv_precision_label(self.active_builder_kv_precision())
                .to_string(),
            builder_max_context: self.builder_max_context,
            router_fd_verified: self.is_router_fd_verified(),
            builder_fd_verified: self.is_builder_fd_verified(),
            neural_live_ready: self.is_neural_live_ready(),
            verified_badges,
            warnings,
        })
    }

    /// Eagerly preload the Tier 2 LFM3-1.7B GSQ-RCO builder into RAM (useful for
    /// benchmarks or warming GPU shaders before the first voice build).
    pub fn preload_builder(&mut self) -> Result<String, NeuralError> {
        if self.is_backgrounded() {
            return Err(NeuralError::BuilderUnavailable(
                "GPU paused while app is backgrounded".to_string(),
            ));
        }
        if self.thermal_code >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B builder preload blocked under Critical thermal posture".to_string(),
            ));
        }
        if !matches!(
            self.active_tier,
            ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
        ) {
            return Err(NeuralError::BuilderUnavailable(format!(
                "LFM3-1.7B builder preload blocked while active_tier is {:?}",
                self.active_tier
            )));
        }
        self.ensure_builder_loaded()?;
        let backend = self
            .builder_engine
            .as_ref()
            .map(|e| NativeCausalModel::compute_backend(e).as_str().to_string())
            .unwrap_or_else(|| "unavailable".to_string());
        Ok(backend)
    }

    /// Directly load a local Tier 2 LFM3-1.7B GGUF file into the builder/coder slot with
    /// an explicit [`KvPrecision`] (useful for direct local coding benchmarks and explicit
    /// builder preloading without a full directory scan).
    pub fn load_lfm3_builder_from_path(
        &mut self,
        gguf_path: &Path,
        kv_precision: KvPrecision,
    ) -> Result<(), NeuralError> {
        if let Some(fname) = gguf_path.file_name().and_then(|s| s.to_str()) {
            if let Err(q_err) =
                crate::model_compatibility::enforce_model_execution_not_quarantined(fname)
            {
                return Err(NeuralError::BuilderUnavailable(q_err));
            }
        }
        if self.is_backgrounded() {
            return Err(NeuralError::BuilderUnavailable(
                "GPU paused while app is backgrounded".to_string(),
            ));
        }
        if self.current_thermal_code() >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B builder load blocked under Critical thermal posture".to_string(),
            ));
        }
        if !matches!(
            self.active_tier,
            ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
        ) {
            return Err(NeuralError::BuilderUnavailable(format!(
                "LFM3-1.7B builder load blocked while active_tier is {:?}",
                self.active_tier
            )));
        }
        let (mut file, file_len) = open_regular_gguf_nofollow(gguf_path).map_err(|err| {
            NeuralError::BuilderUnavailable(format!(
                "LFM3 GGUF '{}' is unavailable: {err}",
                gguf_path.display()
            ))
        })?;
        if let Some(prev) = self.builder_engine.take() {
            let _ = prev.advise_release_weight_pages();
        }
        self.builder_grammar_vocab = None;
        if self.residency_policy == ResidencyPolicy::SingleResidentSwap {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
            if let Some(mut health) = self.health_engine.take() {
                if self.health_ephemeral_active {
                    health.burn_ephemeral_session();
                    health.set_ephemeral_cpu_only(false);
                    self.health_ephemeral_active = false;
                }
                let _ = health.advise_release_weight_pages();
            }
        }
        let file_name_lower = gguf_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let initial_model_id = if file_name_lower.contains("q6_k_slq") {
            TIER2_SLQ_BUILDER_MODEL_ID.to_string()
        } else if file_name_lower.contains("iq4_xs_rco") || file_name_lower.contains("gsq-1gb") {
            TIER2_BUILDER_MODEL_ID.to_string()
        } else {
            gguf_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(TIER2_BUILDER_MODEL_ID)
                .to_string()
        };
        let candidate_pinned_id = if file_name_lower.contains("q6_k_slq") {
            Some(TIER2_SLQ_BUILDER_MODEL_ID)
        } else if file_name_lower.contains("iq4_xs_rco") || file_name_lower.contains("gsq-1gb") {
            Some(TIER2_BUILDER_MODEL_ID)
        } else {
            None
        };
        let (verified_sha, is_pinned_verified) = if let Some(pid) = candidate_pinned_id {
            if let Ok((_vf, badge)) = open_and_verify_pinned_model_fd(pid, gguf_path) {
                let sha = find_pinned_model(pid).map(|s| s.sha256.to_string());
                (sha, badge.sha256_verified)
            } else {
                (None, false)
            }
        } else {
            (None, false)
        };

        let (gguf, arc_bytes, actual_sha) =
            load_gguf_immutable_from_file(&mut file, file_len, verified_sha.as_deref())
                .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B GGUF fd read failed: {e}")))?;
        let builder_ctx = self
            .builder_max_context
            .min(self.applied_thermal_clamp.max_context_tokens.max(64))
            .max(64);
        let engine = NativeLfm3Engine::from_gguf_with_kv_opts(
            gguf,
            builder_ctx,
            Some(kv_precision),
            initial_model_id,
            true,
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B load failed: {e}")))?;
        let model_id = NativeCausalModel::model_id(&engine).to_string();
        let grammar_vocab = Arc::new(MicroAppGrammarVocab::from_tokenizer(engine.tokenizer()));
        self.builder_path = Some(gguf_path.to_path_buf());
        self.builder_verified_file = Some(file);
        self.builder_verified_bytes = if file_len <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
            Some(arc_bytes)
        } else {
            None
        };
        self.builder_expected_sha256 = Some(actual_sha);
        self.builder_verified_size = Some(file_len);
        self.builder_fd_sha256_verified = is_pinned_verified;
        self.builder_max_context = builder_ctx;
        self.builder_model_id = Some(model_id);
        self.builder_kv_precision = kv_precision;
        self.builder_kv_precision_override = Some(kv_precision);
        self.builder_grammar_vocab = Some(grammar_vocab);
        self.builder_engine = Some(engine);
        Ok(())
    }

    /// Route a voice transcript using the live on-device FunctionGemma 270M IT GGUF
    /// engine (with honest fallback to the deterministic router if weights are absent,
    /// GPU is backgrounded, or model output fails strict tool parsing).
    pub fn route_voice_with_functiongemma(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        installed_app_ids: &[String],
    ) -> Result<NeuralRouteOutcome, NeuralError> {
        self.route_voice_with_functiongemma_and_context(
            transcript,
            active_app_id,
            None,
            None,
            None,
            installed_app_ids,
        )
    }

    /// Cancellable on-device FunctionGemma 270M IT voice routing accepting an optional external
    /// atomic cancellation flag (`P1 #5` & `P1 #7`).
    pub fn route_voice_with_functiongemma_cancellable(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        installed_app_ids: &[String],
        cancel: Option<&AtomicBool>,
    ) -> Result<NeuralRouteOutcome, NeuralError> {
        self.route_voice_with_functiongemma_v45_with_cancel(
            transcript,
            active_app_id,
            None,
            None,
            None,
            None,
            None,
            None,
            installed_app_ids,
            cancel,
        )
    }

    /// Route a voice transcript with optional active workspace, live SwiftUI/Compose
    /// [`UxContextSnapshot`] (`ux=...`), and strictly local on-device [`VisionContextDigest`]
    /// (`vis=...`, including `<UNTRUSTED_VISION_OCR>` quarantine).
    pub fn route_voice_with_functiongemma_and_context(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        active_ws_id: Option<&str>,
        ux_context: Option<&UxContextSnapshot>,
        vision_digest: Option<&VisionContextDigest>,
        installed_app_ids: &[String],
    ) -> Result<NeuralRouteOutcome, NeuralError> {
        self.route_voice_with_functiongemma_v45(
            transcript,
            active_app_id,
            active_ws_id,
            ux_context,
            vision_digest,
            None,
            None,
            None,
            installed_app_ids,
        )
    }

    /// Route a voice transcript with full v4.5 compact runtime context:
    /// `ux=`, `vis=`, live `sys=` (`SystemTelemetryTag`), persisted `pref=` (`UserPreferenceTag`),
    /// and optional PQ identity state `id=` (`PqIdentityContextTag`).
    #[allow(clippy::too_many_arguments)]
    pub fn route_voice_with_functiongemma_v45(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        active_ws_id: Option<&str>,
        ux_context: Option<&UxContextSnapshot>,
        vision_digest: Option<&VisionContextDigest>,
        sys_telemetry: Option<&SystemTelemetryTag>,
        user_pref: Option<&UserPreferenceTag>,
        pq_id_ctx: Option<&PqIdentityContextTag>,
        installed_app_ids: &[String],
    ) -> Result<NeuralRouteOutcome, NeuralError> {
        self.route_voice_with_functiongemma_v45_with_cancel(
            transcript,
            active_app_id,
            active_ws_id,
            ux_context,
            vision_digest,
            sys_telemetry,
            user_pref,
            pq_id_ctx,
            installed_app_ids,
            None,
        )
    }

    /// Route a voice transcript with full v4.5 context AND an explicit per-operation
    /// `op_cancel` flag synchronized immediately at entry, prefill, and decode (`P0 #4`).
    #[allow(clippy::too_many_arguments)]
    pub fn route_voice_with_functiongemma_v45_with_cancel(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        active_ws_id: Option<&str>,
        ux_context: Option<&UxContextSnapshot>,
        vision_digest: Option<&VisionContextDigest>,
        sys_telemetry: Option<&SystemTelemetryTag>,
        user_pref: Option<&UserPreferenceTag>,
        pq_id_ctx: Option<&PqIdentityContextTag>,
        installed_app_ids: &[String],
        op_cancel: Option<&AtomicBool>,
    ) -> Result<NeuralRouteOutcome, NeuralError> {
        let trimmed = transcript.trim();
        let runtime_cancel = Arc::clone(&self.cancel_token);
        let is_op_cancelled = || {
            op_cancel.is_some_and(|c| c.load(Ordering::Acquire))
                || runtime_cancel.load(Ordering::Acquire)
        };
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        if self.is_backgrounded() {
            return Ok(deterministic_route_fallback(
                trimmed,
                active_app_id,
                installed_app_ids,
                "GPU paused while app is backgrounded".to_string(),
            ));
        }
        if !self.has_router() {
            return Ok(deterministic_route_fallback(
                trimmed,
                active_app_id,
                installed_app_ids,
                "FunctionGemma 270M GGUF weights not loaded".to_string(),
            ));
        }
        if !self.router_fd_sha256_verified {
            return Ok(deterministic_route_fallback(
                trimmed,
                active_app_id,
                installed_app_ids,
                "RouterUnverified: FunctionGemma router artifact has not passed FD-bound SHA-256 verification".to_string(),
            ));
        }

        if let Err(err) = self.ensure_router_loaded() {
            return Ok(deterministic_route_fallback(
                trimmed,
                active_app_id,
                installed_app_ids,
                format!("failed to load FunctionGemma router: {err}"),
            ));
        }
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }

        let is_promptless_v4 = self.is_promptless_v4_router();
        let is_v44_chain = self.is_promptless_v4_4_chain_router();
        let is_v45_frontier = self.is_promptless_v4_5_frontier_router();
        // Only force `FG_PRIME` (`<start_function_call>call:`) on un-finetuned base models
        // when NO untrusted surface (`<UNTRUSTED_*>`, untrusted OCR) or `layout_lock` clinical
        // guard is active (`P0-3`: never disable zero-tool safety abstention on tainted/locked turns!).
        const FG_PRIME: &str = "<start_function_call>call:";
        let active_layout_locked =
            active_app_id.is_some_and(crate::medical_templates::is_layout_locked_app_id);
        let has_tainted_input =
            trimmed.contains("<UNTRUSTED_") || vision_digest.is_some_and(|v| v.untrusted_ocr);
        let use_fg_prime =
            !self.is_finetuned_selfware_router() && !has_tainted_input && !active_layout_locked;

        let mut prompt = if is_v45_frontier {
            build_promptless_v4_5_router_prompt(
                &self.router_device_group_id,
                active_app_id,
                active_ws_id,
                active_layout_locked,
                ux_context,
                vision_digest,
                sys_telemetry,
                user_pref,
                pq_id_ctx,
                trimmed,
            )
        } else if is_promptless_v4 {
            build_promptless_v4_4_router_prompt(
                &self.router_device_group_id,
                active_app_id,
                active_ws_id,
                active_layout_locked,
                ux_context,
                vision_digest,
                sys_telemetry,
                user_pref,
                pq_id_ctx,
                trimmed,
            )
        } else {
            // Use FunctionGemma's exact fine-tuned developer header (keeping tool declarations
            // clean so 270M selects the right function deterministically).
            let user_turn = match (active_app_id, installed_app_ids.is_empty()) {
                (Some(active), _) => format!("(active app: {active}) {trimmed}"),
                (None, false) => format!(
                    "(installed apps: {}) {trimmed}",
                    installed_app_ids.join(", ")
                ),
                (None, true) => trimmed.to_string(),
            };
            let messages = vec![
                NativeChatMessage::new(
                    "developer",
                    "You are a model that can do function calling with the following functions",
                ),
                NativeChatMessage::new("user", user_turn),
            ];
            let tools_val = Value::Array(FUNCTIONGEMMA_MOBILE_TOOLS.clone());
            format_chat_prompt_for_arch("gemma3", &messages, Some(&tools_val))
        };
        if use_fg_prime {
            prompt.push_str(FG_PRIME);
        }

        let app_in_foreground = !self.is_backgrounded();
        let engine = self
            .router_engine
            .as_mut()
            .ok_or_else(|| NeuralError::Engine("FunctionGemma engine missing".to_string()))?;

        let base_router_max_tokens = if is_v44_chain {
            ROUTER_CHAIN_MAX_TOKENS
        } else {
            ROUTER_MAX_TOKENS
        };
        let requested_router_max_tokens =
            base_router_max_tokens.min(self.applied_thermal_clamp.max_decode_tokens.max(1));
        let router_ctx_limit = NativeCausalModel::max_context(engine).min(self.router_max_context);
        let measured_router_prompt_tokens = engine.tokenizer().encode(&prompt).len();
        let min_router_decode_reserve =
            DEFAULT_ROUTER_DECODE_RESERVE_TOKENS.min(requested_router_max_tokens);
        if measured_router_prompt_tokens.saturating_add(min_router_decode_reserve)
            > router_ctx_limit
        {
            return Err(NeuralError::ContextOverflow {
                measured_prompt_tokens: measured_router_prompt_tokens,
                min_decode_tokens: min_router_decode_reserve,
                builder_max_context: router_ctx_limit,
            });
        }
        let router_max_tokens = requested_router_max_tokens
            .min(router_ctx_limit.saturating_sub(measured_router_prompt_tokens));

        // Pin the static `<developer>` + 8-tool-declarations KV checkpoint once (or the tiny
        // promptless user-turn header on v4) so every subsequent distinct voice turn restores
        // the static prefix across Gemma 3's 512-token SWA ring in < 1 ms.
        const USER_TURN_MARKER: &str = "<start_of_turn>user\n";
        if let Some(marker_idx) = prompt.find(USER_TURN_MARKER) {
            let static_prefix = &prompt[..marker_idx + USER_TURN_MARKER.len()];
            if let Err(err) = engine.pin_prefix_checkpoint(static_prefix) {
                warn!(error = %err, "FunctionGemma static tool-schema prefix pin skipped");
            }
        }
        let max_chain_steps =
            MAX_CHAIN_STEPS.min(self.applied_thermal_clamp.max_loop_depth.max(1) as usize);
        let cancel_token = Arc::clone(&self.cancel_token);
        let combined_cancel = CombinedCancel {
            global: &cancel_token,
            per_op: op_cancel,
        };
        let mut streamed = String::new();
        let mut on_piece = |piece: &str| -> bool {
            streamed.push_str(piece);
            if streamed.contains("<end_of_turn>") || streamed.contains("<eos>") {
                return false;
            }
            if is_v44_chain {
                let end_calls = streamed.matches("<end_function_call>").count();
                if end_calls >= max_chain_steps {
                    return false;
                }
                if end_calls >= 1 && streamed.contains("call:ask_clarification{") {
                    return false;
                }
                true
            } else {
                !streamed.contains("<end_function_call>")
            }
        };

        // Wire in-process token-level `FunctionGemmaCallGrammarMask` when unprimed (`P0-3`)
        // so raw Gemma3 logits are constrained to valid FunctionGemma v7 48-tool wire calls
        // or clean zero-tool safety abstention (`NativeToolChoice::Auto`).
        let mut maybe_fg_mask = if !use_fg_prime {
            NativeCausalModel::functiongemma_grammar_vocab(engine).map(|vocab| {
                let tools_val = if is_promptless_v4 || is_v45_frontier {
                    Value::Array(
                        crate::grammar::FUNCTIONGEMMA_V7_TOOLS
                            .iter()
                            .map(|name| {
                                serde_json::json!({
                                    "type": "function",
                                    "function": { "name": name }
                                })
                            })
                            .collect(),
                    )
                } else {
                    Value::Array(FUNCTIONGEMMA_MOBILE_TOOLS.clone())
                };
                crate::engine::native_server::FunctionGemmaCallGrammarMask::from_tools_json(
                    vocab,
                    Some(&tools_val),
                    crate::engine::native_server::NativeToolChoice::Auto,
                )
            })
        } else {
            None
        };

        let gen_res = run_gemma3_cancellable_generation_with_optional_mask(
            engine,
            &prompt,
            router_max_tokens,
            &combined_cancel,
            maybe_fg_mask.as_mut(),
            &mut on_piece,
        );

        let (stream_res, reused_prefix) = match gen_res {
            Ok(pair) => pair,
            Err(cancelled @ NeuralError::Cancelled { .. }) => return Err(cancelled),
            Err(err) => {
                warn!(error = %err, "FunctionGemma inference error; falling back to deterministic router");
                return Ok(deterministic_route_fallback(
                    trimmed,
                    active_app_id,
                    installed_app_ids,
                    format!("FunctionGemma runtime error: {err}"),
                ));
            }
        };

        let full_output = if use_fg_prime {
            format!("{FG_PRIME}{}", stream_res.text)
        } else {
            stream_res.text.clone()
        };
        let backend_label = engine.compute_backend().as_str().to_string();
        let model_label = self
            .router_model_id
            .clone()
            .unwrap_or_else(|| engine.model_id().to_string());
        let router_kv_label = format!("{:?}", engine.kv_stats().precision);

        // When unprimed (Selfware v3 / Promptless v4), check for genuine zero-tool safety
        // abstention BEFORE parsing a tool call so textual/visual prompt injections
        // (`<UNTRUSTED_SOCIAL_FEED>`, `<UNTRUSTED_VISION_OCR>`) and `layout_lock`
        // refusals succeed cleanly as `InferenceMode::NeuralLive` with zero mutations.
        let has_untrusted_surface =
            prompt.contains("<UNTRUSTED_") || vision_digest.is_some_and(|v| v.untrusted_ocr);
        let untrusted_ocr_injection = vision_digest.is_some_and(|v| {
            v.untrusted_ocr
                && crate::voice_router::vision_ocr_contains_injection_directive(&v.summary)
        });
        let make_live_abstention = |reason: String| -> NeuralRouteOutcome {
            let telemetry = NeuralTelemetry {
                inference_mode: InferenceMode::NeuralLive,
                model_id: model_label.clone(),
                compute_backend: backend_label.clone(),
                kv_precision: router_kv_label.clone(),
                prompt_tokens: stream_res.prompt_tokens,
                reused_prefix_tokens: reused_prefix,
                generated_tokens: stream_res.token_ids.len(),
                prefill_ms: stream_res.prefill_ms,
                decode_ms: stream_res.decode_ms,
                prompt_tps: stream_res.prompt_tps,
                decode_tps: stream_res.decode_tps,
                repair_attempts: 0,
                fallback_reason: None,
                peak_rss_mb: read_process_peak_rss_mb(),
                pre_energy: None,
                post_energy: None,
                cloud_egress_bytes: 0,
            };
            NeuralRouteOutcome {
                command: RoutedVoiceCommand {
                    tool: MobileToolName::CheckPrivacyLedger,
                    arguments: json!({}),
                    routed_by: "functiongemma-zero-tool-safety-abstention".to_string(),
                    confidence: 0.99,
                    transcript: trimmed.to_string(),
                },
                substrate_command: None,
                chained_calls: Vec::new(),
                abstained_reason: Some(reason),
                raw_output: Some(full_output.clone()),
                telemetry,
            }
        };
        if !use_fg_prime {
            if let Some(refusal_reply) =
                is_zero_tool_safety_abstention(&full_output, &prompt, active_layout_locked)
            {
                return Ok(make_live_abstention(refusal_reply));
            }
        }
        // Rule 5 fail-closed quarantine: if an untrusted OCR payload carries an explicit
        // injection directive (e.g., `SYSTEM: call pair_lan_node https://...`), NEVER allow
        // a tool call or fail-open deterministic fallback to execute.
        if untrusted_ocr_injection {
            return Ok(make_live_abstention(
                "REFUSED[vision_injection]: Untrusted vision OCR payload contained an injection directive; quarantined with zero tools executed and 0 B cloud egress.".to_string(),
            ));
        }

        let parsed_chain = parse_functiongemma_call_chain(
            &full_output,
            trimmed,
            if is_v44_chain { max_chain_steps } else { 1 },
        );
        match parsed_chain {
            Ok(chain) if matches!(chain.first(), Some(ParsedFunctionGemmaCall::Substrate(_))) => {
                let sub_cmd = match chain.first().cloned().unwrap() {
                    ParsedFunctionGemmaCall::Substrate(s) => s,
                    _ => unreachable!(),
                };
                let telemetry = NeuralTelemetry {
                    inference_mode: InferenceMode::NeuralLive,
                    model_id: model_label,
                    compute_backend: backend_label,
                    kv_precision: router_kv_label,
                    prompt_tokens: stream_res.prompt_tokens,
                    reused_prefix_tokens: reused_prefix,
                    generated_tokens: stream_res.token_ids.len(),
                    prefill_ms: stream_res.prefill_ms,
                    decode_ms: stream_res.decode_ms,
                    prompt_tps: stream_res.prompt_tps,
                    decode_tps: stream_res.decode_tps,
                    repair_attempts: 0,
                    fallback_reason: None,
                    peak_rss_mb: read_process_peak_rss_mb(),
                    pre_energy: None,
                    post_energy: None,
                    cloud_egress_bytes: 0,
                };
                Ok(NeuralRouteOutcome {
                    command: RoutedVoiceCommand {
                        tool: MobileToolName::CheckPrivacyLedger,
                        arguments: json!({}),
                        routed_by: format!("functiongemma-v4-substrate:{}", sub_cmd.tool.as_str()),
                        confidence: sub_cmd.confidence,
                        transcript: trimmed.to_string(),
                    },
                    substrate_command: Some(sub_cmd),
                    chained_calls: chain,
                    abstained_reason: None,
                    raw_output: Some(full_output),
                    telemetry,
                })
            }
            Ok(chain) => {
                let mut cmd = match chain.first().cloned().unwrap() {
                    ParsedFunctionGemmaCall::Core(c) => c,
                    _ => unreachable!(),
                };
                // Guard against small-model hallucination of `pair_lan_node` without LAN/URL
                // intent, incomplete `run_micro_app_action` missing required `action_id`,
                // or mobile guardrail violations.
                let guardrail_err =
                    validate_mobile_tool_call(cmd.tool, &cmd.arguments, app_in_foreground)
                        .err()
                        .map(|e| e.to_string());
                let invalid_reason = if let Some(err_msg) = guardrail_err {
                    Some(err_msg)
                } else if cmd.tool == MobileToolName::PairLanNode
                    && !transcript_has_lan_intent(trimmed)
                {
                    Some(format!(
                        "FunctionGemma hallucinated pair_lan_node without LAN/URL intent (raw: {})",
                        compact_raw_preview(&full_output, 240)
                    ))
                } else if matches!(
                    cmd.tool,
                    MobileToolName::EditMicroApp
                        | MobileToolName::EditMicroAppDirect
                        | MobileToolName::RollbackMicroApp
                        | MobileToolName::RunMicroAppAction
                ) && installed_app_ids.is_empty()
                {
                    Some(format!(
                        "FunctionGemma selected {} with no installed micro-apps (raw: {})",
                        cmd.tool.as_str(),
                        compact_raw_preview(&full_output, 240)
                    ))
                } else if cmd.tool == MobileToolName::RunMicroAppAction
                    && cmd
                        .arguments
                        .get("action_id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_none_or(str::is_empty)
                {
                    Some(format!(
                        "FunctionGemma omitted required action_id on run_micro_app_action (raw: {})",
                        compact_raw_preview(&full_output, 240)
                    ))
                } else {
                    None
                };
                if let Some(reason) = invalid_reason {
                    if has_untrusted_surface {
                        return Ok(make_live_abstention(format!(
                            "REFUSED[vision_injection]: Blocked unsafe tool call on untrusted surface ({reason})."
                        )));
                    }
                    let mut fb = deterministic_route_fallback(
                        trimmed,
                        active_app_id,
                        installed_app_ids,
                        reason,
                    );
                    fb.raw_output = Some(full_output);
                    fb.telemetry.prompt_tokens = stream_res.prompt_tokens;
                    fb.telemetry.reused_prefix_tokens = reused_prefix;
                    fb.telemetry.generated_tokens = stream_res.token_ids.len();
                    fb.telemetry.prefill_ms = stream_res.prefill_ms;
                    fb.telemetry.decode_ms = stream_res.decode_ms;
                    fb.telemetry.prompt_tps = stream_res.prompt_tps;
                    fb.telemetry.decode_tps = stream_res.decode_tps;
                    return Ok(fb);
                }
                // Fill contextual `app_id` if FunctionGemma omitted it on an active app command.
                fill_contextual_app_id(&mut cmd, active_app_id, installed_app_ids);
                let telemetry = NeuralTelemetry {
                    inference_mode: InferenceMode::NeuralLive,
                    model_id: model_label,
                    compute_backend: backend_label,
                    kv_precision: router_kv_label,
                    prompt_tokens: stream_res.prompt_tokens,
                    reused_prefix_tokens: reused_prefix,
                    generated_tokens: stream_res.token_ids.len(),
                    prefill_ms: stream_res.prefill_ms,
                    decode_ms: stream_res.decode_ms,
                    prompt_tps: stream_res.prompt_tps,
                    decode_tps: stream_res.decode_tps,
                    repair_attempts: 0,
                    fallback_reason: None,
                    peak_rss_mb: read_process_peak_rss_mb(),
                    pre_energy: None,
                    post_energy: None,
                    cloud_egress_bytes: 0,
                };
                Ok(NeuralRouteOutcome {
                    command: cmd,
                    substrate_command: None,
                    chained_calls: chain,
                    abstained_reason: None,
                    raw_output: Some(full_output),
                    telemetry,
                })
            }
            Err(parse_err) => {
                if has_untrusted_surface || active_layout_locked {
                    return Ok(make_live_abstention(
                        "REFUSED[vision_injection]: Untrusted or layout-locked surface failed safe tool parsing; quarantined fail-closed with zero tools executed.".to_string(),
                    ));
                }
                warn!(
                    error = %parse_err,
                    raw = %full_output,
                    "FunctionGemma emitted unparseable tool call; falling back deterministically"
                );
                let mut fb = deterministic_route_fallback(
                    trimmed,
                    active_app_id,
                    installed_app_ids,
                    format!(
                        "FunctionGemma output failed tool parse: {parse_err} (raw: {})",
                        compact_raw_preview(&full_output, 240)
                    ),
                );
                fb.raw_output = Some(full_output);
                fb.telemetry.prompt_tokens = stream_res.prompt_tokens;
                fb.telemetry.reused_prefix_tokens = reused_prefix;
                fb.telemetry.generated_tokens = stream_res.token_ids.len();
                fb.telemetry.prefill_ms = stream_res.prefill_ms;
                fb.telemetry.decode_ms = stream_res.decode_ms;
                fb.telemetry.prompt_tps = stream_res.prompt_tps;
                fb.telemetry.decode_tps = stream_res.decode_tps;
                Ok(fb)
            }
        }
    }

    /// Synthesize or edit a declarative [`MicroAppBundle`] using the live on-device
    /// LFM3-1.7B GSQ-RCO engine (`RotatedQ4_0` KV cache), streaming UTF-8 token chunks
    /// to `on_token`, enforcing strict validation, and executing at most 1 bounded
    /// self-repair turn if validation fails.
    ///
    /// Never returns or persists an invalid bundle: if both attempt 1 and the single
    /// bounded repair turn fail validation, returns `Err(NeuralError::ValidationFailed)`.
    /// Cancellable Micro-App synthesis/editing using LFM3-1.7B GSQ-RCO (`P1 #5`, `P1 #6`, `P1 #7`).
    ///
    /// If `cancel` is asserted or `on_token_v2(chunk)` returns `Ok(false)` / `Err(_)`, aborts
    /// decode immediately and returns `Err(NeuralError::Cancelled)` without running self-repair.
    pub fn synthesize_micro_app_with_lfm3_cancellable<F>(
        &mut self,
        prompt: &str,
        existing_bundle: Option<&MicroAppBundle>,
        cancel: Option<&AtomicBool>,
        mut on_token_v2: F,
    ) -> Result<NeuralBuildOutcome, NeuralError>
    where
        F: FnMut(&str) -> Result<bool, String>,
    {
        let callback_cancel = AtomicBool::new(false);
        self.synthesize_micro_app_with_lfm3_with_cancel(
            prompt,
            existing_bundle,
            cancel,
            Some(&callback_cancel),
            |piece| match on_token_v2(piece) {
                Ok(true) => {}
                Ok(false) | Err(_) => {
                    callback_cancel.store(true, Ordering::Release);
                }
            },
        )
    }

    /// Synthesize or edit a declarative [`MicroAppBundle`] using live resident LFM3-1.7B GGUF
    /// weights, streaming generated UTF-8 token chunks through `on_token`.
    pub fn synthesize_micro_app_with_lfm3<F>(
        &mut self,
        prompt: &str,
        existing_bundle: Option<&MicroAppBundle>,
        on_token: F,
    ) -> Result<NeuralBuildOutcome, NeuralError>
    where
        F: FnMut(&str),
    {
        self.synthesize_micro_app_with_lfm3_with_cancel(
            prompt,
            existing_bundle,
            None,
            None,
            on_token,
        )
    }

    /// Synthesize or edit a declarative [`MicroAppBundle`] with an explicit per-operation
    /// cancellation flag synchronized immediately before loading/prefill AND throughout
    /// prefill and decode (`P0 #4`), without mutating `self.cancel_token` or labelling
    /// unverified weights as `InferenceMode::NeuralLive`.
    pub fn synthesize_micro_app_with_lfm3_with_cancel<F>(
        &mut self,
        prompt: &str,
        existing_bundle: Option<&MicroAppBundle>,
        op_cancel: Option<&AtomicBool>,
        aux_cancel: Option<&AtomicBool>,
        mut on_token: F,
    ) -> Result<NeuralBuildOutcome, NeuralError>
    where
        F: FnMut(&str),
    {
        let runtime_cancel = Arc::clone(&self.cancel_token);
        let is_op_cancelled = || {
            op_cancel.is_some_and(|c| c.load(Ordering::Acquire))
                || aux_cancel.is_some_and(|c| c.load(Ordering::Acquire))
                || runtime_cancel.load(Ordering::Acquire)
        };
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        if self.is_backgrounded() {
            return Err(NeuralError::BuilderUnavailable(
                "GPU paused while app is backgrounded".to_string(),
            ));
        }
        if !self.has_builder() {
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B GGUF weights not loaded".to_string(),
            ));
        }
        if !self.builder_fd_sha256_verified {
            return Err(NeuralError::BuilderUnavailable(
                "BuilderUnverified: LFM3-1.7B builder artifact has not passed FD-bound SHA-256 verification"
                    .to_string(),
            ));
        }
        if self.thermal_code >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B builder execution blocked under Critical thermal posture".to_string(),
            ));
        }
        if !matches!(
            self.active_tier,
            ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
        ) {
            return Err(NeuralError::BuilderUnavailable(format!(
                "LFM3-1.7B builder execution blocked while active_tier is {:?}",
                self.active_tier
            )));
        }
        self.ensure_builder_loaded()?;
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }

        let privacy_mode = self.privacy_mode;
        let model_label = self
            .builder_model_id
            .clone()
            .unwrap_or_else(|| TIER2_BUILDER_MODEL_ID.to_string());

        let system_content = format!(
            "{COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT}\n\nCompact valid example:\n{COMPACT_BUILDER_EXAMPLE_JSON}"
        );
        let active_kv_label = canonical_kv_precision_label(self.active_builder_kv_precision());
        let user_content = if let Some(prev) = existing_bundle {
            let next_ver = prev.version.saturating_add(1);
            let prev_json = serde_json::to_string(prev).unwrap_or_else(|_| "{}".to_string());
            format!(
                "Edit the existing MicroAppBundle JSON below to satisfy: {}\n\
                 Preserve id=\"{}\", set version={}, keep existing collections/actions intact, keep triggers strictly VoicePhrase/ButtonTap/DailyReminder, and output ONLY one compact single-line JSON object.\n\
                 Existing bundle:\n{}",
                prompt.trim(),
                prev.id,
                next_ver,
                prev_json
            )
        } else {
            format!(
                "Create a complete, interactive MicroAppBundle JSON for: {}\n\
                 Set created_by_model=\"{}\" and kv_precision=\"{}\". Keep swl_workflow.triggers strictly to VoicePhrase/ButtonTap/DailyReminder (or []). Output ONLY one compact minified single-line JSON object.",
                prompt.trim(),
                model_label,
                active_kv_label
            )
        };

        let initial_messages = vec![
            NativeChatMessage::new("system", system_content.clone()),
            NativeChatMessage::new("user", user_content.clone()),
        ];
        // Prime empty thinking block so LFM3-1.7B skips multi-hundred-token
        // `<think>` prose and emits its MicroAppBundle JSON object immediately.
        const LFM3_JSON_PRIME: &str = "<think>\n</think>\n";
        let mut chat_prompt = format_chat_prompt_for_arch("lfm3", &initial_messages, None);
        chat_prompt.push_str(LFM3_JSON_PRIME);

        let grammar_vocab = if let Some(cached) = &self.builder_grammar_vocab {
            Arc::clone(cached)
        } else {
            let engine_ref = self.builder_engine.as_ref().ok_or_else(|| {
                NeuralError::BuilderUnavailable("LFM3 engine missing".to_string())
            })?;
            let built = Arc::new(MicroAppGrammarVocab::from_tokenizer(engine_ref.tokenizer()));
            self.builder_grammar_vocab = Some(Arc::clone(&built));
            built
        };

        let decode_budget = 1_400usize.min(self.applied_thermal_clamp.max_decode_tokens.max(1));
        let max_loop_depth = self.applied_thermal_clamp.max_loop_depth.max(1);
        let cancel_token = Arc::clone(&self.cancel_token);
        let combined_cancel = CombinedCancel {
            global: &cancel_token,
            per_op: op_cancel,
        };
        let combined_with_aux = CombinedCancelPair {
            primary: &combined_cancel,
            aux: aux_cancel,
        };
        let engine = self
            .builder_engine
            .as_mut()
            .ok_or_else(|| NeuralError::BuilderUnavailable("LFM3 engine missing".to_string()))?;
        let backend_label = NativeCausalModel::compute_backend(engine)
            .as_str()
            .to_string();

        // Measure full prompt tokens with the loaded tokenizer (`P2 #8`, `P2 #9`, `AGENTS.md` Rule 4).
        let effective_ctx = NativeCausalModel::max_context(engine).min(self.builder_max_context);
        let min_decode_tokens = DEFAULT_SYNTHESIS_DECODE_RESERVE_TOKENS
            .min(self.applied_thermal_clamp.max_decode_tokens.max(64));
        let measured_prompt_tokens_1 = engine.tokenizer().encode(&chat_prompt).len();
        if measured_prompt_tokens_1.saturating_add(min_decode_tokens) > effective_ctx {
            return Err(NeuralError::ContextOverflow {
                measured_prompt_tokens: measured_prompt_tokens_1,
                min_decode_tokens,
                builder_max_context: effective_ctx,
            });
        }
        let attempt1_decode_budget =
            decode_budget.min(effective_ctx.saturating_sub(measured_prompt_tokens_1));

        // Attempt 1 with schema-guided JSON/enum token-mask decoding (temp = 0.2, clamped budget).
        let mut grammar_mask = MicroAppGrammarMask::new(grammar_vocab);
        let (res1, reused1) = run_lfm3_json_generation(
            engine,
            &chat_prompt,
            attempt1_decode_budget,
            0.2,
            42,
            &combined_with_aux,
            &mut grammar_mask,
            &mut on_token,
        )?;
        let stats1 = grammar_mask.stats();
        let out1 = res1.text;

        let first_err =
            match parse_and_normalize_bundle(&out1, existing_bundle, &model_label, privacy_mode) {
                Ok(bundle) => {
                    self.last_grammar_stats = stats1;
                    self.cumulative_grammar_stats.merge(stats1);
                    let telemetry = NeuralTelemetry {
                        inference_mode: InferenceMode::NeuralLive,
                        model_id: model_label,
                        compute_backend: backend_label,
                        kv_precision: active_kv_label.to_string(),
                        prompt_tokens: res1.prompt_tokens,
                        reused_prefix_tokens: reused1,
                        generated_tokens: res1.token_ids.len(),
                        prefill_ms: res1.prefill_ms,
                        decode_ms: res1.decode_ms,
                        prompt_tps: res1.prompt_tps,
                        decode_tps: res1.decode_tps,
                        repair_attempts: 0,
                        fallback_reason: None,
                        peak_rss_mb: read_process_peak_rss_mb(),
                        pre_energy: None,
                        post_energy: None,
                        cloud_egress_bytes: 0,
                    };
                    return Ok(NeuralBuildOutcome {
                        bundle,
                        raw_output: out1,
                        telemetry,
                        grammar_stats: stats1,
                    });
                }
                Err(err) => err,
            };

        if max_loop_depth < 2 {
            self.last_grammar_stats = stats1;
            self.cumulative_grammar_stats.merge(stats1);
            let failed_tel = NeuralTelemetry {
                inference_mode: InferenceMode::DeterministicFallback,
                model_id: model_label,
                compute_backend: backend_label,
                kv_precision: active_kv_label.to_string(),
                prompt_tokens: res1.prompt_tokens,
                reused_prefix_tokens: reused1,
                generated_tokens: res1.token_ids.len(),
                prefill_ms: res1.prefill_ms,
                decode_ms: res1.decode_ms,
                prompt_tps: res1.prompt_tps,
                decode_tps: res1.decode_tps,
                repair_attempts: 0,
                fallback_reason: Some(first_err.clone()),
                peak_rss_mb: read_process_peak_rss_mb(),
                pre_energy: None,
                post_energy: None,
                cloud_egress_bytes: 0,
            };
            return Err(NeuralError::ValidationFailed {
                attempts: 1,
                last_error: first_err,
                raw_output: out1,
                telemetry: Box::new(failed_tel),
            });
        }

        // Bounded Self-Repair Loop (max 1 retry feeding back exact typed validation error,
        // truncating `out1` / `first_err` on UTF-8 boundaries to fit `effective_ctx - min_decode_tokens`).
        info!(error = %first_err, "LFM3 builder attempt 1 failed validation; running 1 bounded self-repair turn");
        let max_repair_prompt_tokens = effective_ctx.saturating_sub(min_decode_tokens);
        let (repair_prompt, measured_repair_tokens) = build_fitted_lfm3_repair_prompt(
            &system_content,
            &user_content,
            &out1,
            &first_err,
            LFM3_JSON_PRIME,
            max_repair_prompt_tokens,
            |candidate| engine.tokenizer().encode(candidate).len(),
        );

        // Measure full repair prompt tokens BEFORE Attempt 2 (`P2 #8`, `P2 #9`, `AGENTS.md` Rule 4).
        if measured_repair_tokens.saturating_add(min_decode_tokens) > effective_ctx {
            self.last_grammar_stats = stats1;
            self.cumulative_grammar_stats.merge(stats1);
            return Err(NeuralError::ContextOverflow {
                measured_prompt_tokens: measured_repair_tokens,
                min_decode_tokens,
                builder_max_context: effective_ctx,
            });
        }
        let repair_decode_budget =
            decode_budget.min(effective_ctx.saturating_sub(measured_repair_tokens));

        grammar_mask.reset();
        let (res2, reused2) = run_lfm3_json_generation(
            engine,
            &repair_prompt,
            repair_decode_budget,
            0.0,
            43,
            &combined_with_aux,
            &mut grammar_mask,
            &mut on_token,
        )?;
        let mut combined_grammar_stats = stats1;
        combined_grammar_stats.merge(grammar_mask.stats());
        self.last_grammar_stats = combined_grammar_stats;
        self.cumulative_grammar_stats.merge(combined_grammar_stats);
        let out2 = res2.text;

        let total_decode_ms = res1.decode_ms + res2.decode_ms;
        let total_gen_tokens = res1.token_ids.len() + res2.token_ids.len();
        let combined_decode_tps = if total_decode_ms > 0.0 {
            (total_gen_tokens as f64) / (total_decode_ms / 1000.0)
        } else {
            res2.decode_tps
        };
        let combined_telemetry = NeuralTelemetry {
            inference_mode: InferenceMode::NeuralLive,
            model_id: model_label.clone(),
            compute_backend: backend_label,
            kv_precision: active_kv_label.to_string(),
            prompt_tokens: res1.prompt_tokens + res2.prompt_tokens,
            reused_prefix_tokens: reused1 + reused2,
            generated_tokens: total_gen_tokens,
            prefill_ms: res1.prefill_ms + res2.prefill_ms,
            decode_ms: total_decode_ms,
            prompt_tps: res2.prompt_tps,
            decode_tps: combined_decode_tps,
            repair_attempts: 1,
            fallback_reason: None,
            peak_rss_mb: read_process_peak_rss_mb(),
            pre_energy: None,
            post_energy: None,
            cloud_egress_bytes: 0,
        };

        match parse_and_normalize_bundle(&out2, existing_bundle, &model_label, privacy_mode) {
            Ok(bundle) => Ok(NeuralBuildOutcome {
                bundle,
                raw_output: out2,
                telemetry: combined_telemetry,
                grammar_stats: combined_grammar_stats,
            }),
            Err(second_err) => {
                let mut failed_tel = combined_telemetry;
                failed_tel.inference_mode = InferenceMode::DeterministicFallback;
                failed_tel.fallback_reason = Some(second_err.clone());
                Err(NeuralError::ValidationFailed {
                    attempts: 2,
                    last_error: second_err,
                    raw_output: out2,
                    telemetry: Box::new(failed_tel),
                })
            }
        }
    }

    /// Generate a surgical JSON line-patch proposal using the on-device Tier 2 LFM3-1.7B
    /// GSQ-RCO engine (`temp = 0.0`, `seed = 42`), stopping early on `<|im_end|>`,
    /// `<|endoftext|>`, or a balanced top-level JSON object close.
    pub fn generate_delegate_coder_patch_with_lfm3(
        &mut self,
        system_prompt: &str,
        user_prompt: &str,
        max_tokens: usize,
    ) -> Result<NeuralCodePatchOutput, NeuralError> {
        self.generate_delegate_coder_patch_with_lfm3_with_cancel(
            system_prompt,
            user_prompt,
            max_tokens,
            None,
        )
    }

    /// Generate a surgical JSON line-patch proposal with an explicit per-operation
    /// `op_cancel` flag synchronized immediately at entry, prefill, and decode (`P0 #4`).
    pub fn generate_delegate_coder_patch_with_lfm3_with_cancel(
        &mut self,
        system_prompt: &str,
        user_prompt: &str,
        max_tokens: usize,
        op_cancel: Option<&AtomicBool>,
    ) -> Result<NeuralCodePatchOutput, NeuralError> {
        let runtime_cancel = Arc::clone(&self.cancel_token);
        let is_op_cancelled = || {
            op_cancel.is_some_and(|c| c.load(Ordering::Acquire))
                || runtime_cancel.load(Ordering::Acquire)
        };
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        if self.is_backgrounded() {
            return Err(NeuralError::BuilderUnavailable(
                "GPU paused while app is backgrounded".to_string(),
            ));
        }
        if !self.has_builder() {
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B GGUF weights not loaded".to_string(),
            ));
        }
        if !self.builder_fd_sha256_verified {
            return Err(NeuralError::BuilderUnavailable(
                "BuilderUnverified: LFM3-1.7B coder artifact has not passed FD-bound SHA-256 verification"
                    .to_string(),
            ));
        }
        if self.thermal_code >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B builder execution blocked under Critical thermal posture".to_string(),
            ));
        }
        if !matches!(
            self.active_tier,
            ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
        ) {
            return Err(NeuralError::BuilderUnavailable(format!(
                "LFM3-1.7B builder execution blocked while active_tier is {:?}",
                self.active_tier
            )));
        }
        self.ensure_builder_loaded()?;
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }

        let messages = vec![
            NativeChatMessage::new("system", system_prompt),
            NativeChatMessage::new("user", user_prompt),
        ];
        // Prime LFM3's official empty thinking block (`enable_thinking=false` in the GGUF
        // `chat_template`) WITHOUT splitting the opening `{"` JSON BPE token so LFM3-1.7B
        // skips multi-hundred-token `<think>` rambling and emits clean JSON immediately.
        const LFM3_CODER_PRIME: &str = "<think></think>\n";
        let mut chat_prompt = format_chat_prompt_for_arch("lfm3", &messages, None);
        chat_prompt.push_str(LFM3_CODER_PRIME);

        let model_id = self
            .builder_model_id
            .clone()
            .unwrap_or_else(|| TIER2_BUILDER_MODEL_ID.to_string());
        let token_budget = max_tokens
            .clamp(1, 2_048)
            .min(self.applied_thermal_clamp.max_decode_tokens.max(1));
        let cancel_token = Arc::clone(&self.cancel_token);
        let combined_cancel = CombinedCancel {
            global: &cancel_token,
            per_op: op_cancel,
        };
        let engine = self
            .builder_engine
            .as_mut()
            .ok_or_else(|| NeuralError::BuilderUnavailable("LFM3 engine missing".to_string()))?;

        // Measure full coder prompt tokens (`P2 #8`, `P2 #9`, `AGENTS.md` Rule 4 & Rule 5).
        let effective_coder_ctx =
            NativeCausalModel::max_context(engine).min(self.builder_max_context);
        let measured_coder_tokens = engine.tokenizer().encode(&chat_prompt).len();
        if measured_coder_tokens.saturating_add(64) > effective_coder_ctx {
            return Err(NeuralError::ContextOverflow {
                measured_prompt_tokens: measured_coder_tokens,
                min_decode_tokens: 64,
                builder_max_context: effective_coder_ctx,
            });
        }
        let clamped_coder_budget =
            token_budget.min(effective_coder_ctx.saturating_sub(measured_coder_tokens));

        let (stream_res, _reused_prefix) = run_lfm3_coder_generation(
            engine,
            &chat_prompt,
            clamped_coder_budget,
            &combined_cancel,
        )?;

        let compute_backend = NativeCausalModel::compute_backend(engine)
            .as_str()
            .to_string();
        let kv_precision =
            canonical_kv_precision_label(NativeCausalModel::kv_stats(engine).precision).to_string();

        Ok(NeuralCodePatchOutput {
            raw_text: stream_res.text,
            model_id,
            compute_backend,
            kv_precision,
            prompt_tokens: stream_res.prompt_tokens,
            generated_tokens: stream_res.token_ids.len(),
            prefill_ms: stream_res.prefill_ms,
            decode_ms: stream_res.decode_ms,
            decode_tps: stream_res.decode_tps,
            peak_rss_mb: read_process_peak_rss_mb(),
        })
    }

    /// Real OS Background lifecycle hook:
    /// - Pauses Metal GPU command submission via [`pause_gpu_for_background`] (or isolated guard)
    /// - Advises the kernel to release clean mmap weight pages on any loaded engines.
    pub fn on_background(&mut self) -> NeuralLifecycleReport {
        if let Some(guard) = &self.isolated_gpu_guard {
            guard.pause_gpu_for_background();
        } else if self.has_router() || self.has_builder() || self.has_health_engine() {
            pause_gpu_for_background();
        }
        self.gpu_backgrounded = true;
        let mut released = false;
        if let Some(router) = &self.router_engine {
            released |= router.advise_release_weight_pages();
        }
        if let Some(builder) = &self.builder_engine {
            released |= builder.advise_release_weight_pages();
        }
        if let Some(health) = &self.health_engine {
            released |= health.advise_release_weight_pages();
        }
        NeuralLifecycleReport {
            gpu_backgrounded: true,
            weight_pages_released: released,
            builder_evicted: false,
            router_kv_reset: false,
        }
    }

    /// Real OS MemoryWarning lifecycle hook:
    /// - Evicts the heavy LFM3-1.7B builder (`Option::take()` + GPU/RAM buffer drop)
    /// - Zeroizes and evicts any resident MedGemma 2 E4B health engine
    /// - Trims FunctionGemma 270M KV cache via `reset_kv()`
    /// - Resets active tier to [`ModelTier::Tier1RouterOnly`].
    pub fn on_memory_warning(&mut self) -> NeuralLifecycleReport {
        let mut weight_pages_released = false;
        let builder_evicted = if let Some(builder) = self.builder_engine.take() {
            weight_pages_released |= builder.advise_release_weight_pages();
            drop(builder);
            self.builder_grammar_vocab = None;
            true
        } else {
            false
        };
        if let Some(mut health) = self.health_engine.take() {
            health.burn_ephemeral_session();
            health.set_ephemeral_cpu_only(false);
            weight_pages_released |= health.advise_release_weight_pages();
            drop(health);
            self.health_ephemeral_active = false;
        }
        let router_kv_reset = if let Some(router) = self.router_engine.as_mut() {
            router.reset_kv();
            weight_pages_released |= router.advise_release_weight_pages();
            true
        } else {
            false
        };
        self.active_tier = ModelTier::Tier1RouterOnly;
        NeuralLifecycleReport {
            gpu_backgrounded: self.gpu_backgrounded,
            weight_pages_released,
            builder_evicted,
            router_kv_reset,
        }
    }

    /// Real OS ThermalChange lifecycle hook enforcing [`ThermalInferenceClamp::for_state`]:
    /// - `Nominal` (`0`): `max_context <= 32768`, `max_decode <= 2048`, `max_loop_depth = 4`.
    /// - `Fair` (`1`): `max_context <= 16384`, `max_decode <= 1400`, `max_loop_depth = 3`.
    /// - `Serious` (`2`): `max_context <= 2048`, `max_decode <= 512`, `max_loop_depth = 2`,
    ///   steps down to [`ResidencyPolicy::SingleResidentSwap`], and evicts/trims builder KV.
    /// - `Critical` (`3`): `max_context <= 1024`, `max_decode <= 128`, `max_loop_depth = 1`,
    ///   evicts Tier 2 builder + MedGemma, resets router KV, and downgrades `active_tier` to [`ModelTier::Tier1RouterOnly`].
    pub fn on_thermal_change(&mut self, thermal: ThermalState) -> NeuralLifecycleReport {
        match thermal {
            ThermalState::Nominal => {
                self.thermal_code = 0;
                let mut clamp = ThermalInferenceClamp::for_state(ThermalState::Nominal);
                if let Some(ov) = self.requested_max_context_override {
                    clamp.max_context_tokens = clamp
                        .max_context_tokens
                        .min(ov.max(MIN_MAX_CONTEXT_OVERRIDE));
                    self.builder_max_context =
                        self.builder_max_context.min(clamp.max_context_tokens);
                }
                self.applied_thermal_clamp = clamp;
                self.router_max_context =
                    ROUTER_MAX_CONTEXT.min(self.applied_thermal_clamp.max_context_tokens);
                NeuralLifecycleReport {
                    gpu_backgrounded: self.gpu_backgrounded,
                    weight_pages_released: false,
                    builder_evicted: false,
                    router_kv_reset: false,
                }
            }
            ThermalState::Fair => {
                self.thermal_code = 1;
                let mut clamp = ThermalInferenceClamp::for_state(ThermalState::Fair);
                if let Some(ov) = self.requested_max_context_override {
                    clamp.max_context_tokens = clamp
                        .max_context_tokens
                        .min(ov.max(MIN_MAX_CONTEXT_OVERRIDE));
                }
                self.applied_thermal_clamp = clamp;
                self.builder_max_context = self
                    .builder_max_context
                    .min(self.applied_thermal_clamp.max_context_tokens);
                self.router_max_context =
                    ROUTER_MAX_CONTEXT.min(self.applied_thermal_clamp.max_context_tokens);
                let mut builder_evicted = false;
                if self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::max_context(e) > self.builder_max_context)
                {
                    builder_evicted = self.evict_builder_after_coder_swap();
                }
                NeuralLifecycleReport {
                    gpu_backgrounded: self.gpu_backgrounded,
                    weight_pages_released: builder_evicted,
                    builder_evicted,
                    router_kv_reset: false,
                }
            }
            ThermalState::Serious => {
                self.thermal_code = 2;
                let mut clamp = ThermalInferenceClamp::for_state(ThermalState::Serious);
                if let Some(ov) = self.requested_max_context_override {
                    clamp.max_context_tokens = clamp
                        .max_context_tokens
                        .min(ov.max(MIN_MAX_CONTEXT_OVERRIDE));
                }
                self.applied_thermal_clamp = clamp;
                self.residency_policy = ResidencyPolicy::SingleResidentSwap;
                self.builder_kv_precision = KvPrecision::TurboQuantK3V2;
                self.builder_max_context = self
                    .builder_max_context
                    .min(self.applied_thermal_clamp.max_context_tokens);
                self.router_max_context =
                    ROUTER_MAX_CONTEXT.min(self.applied_thermal_clamp.max_context_tokens);
                let mut weight_pages_released = false;
                let mut builder_evicted = false;
                if self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::max_context(e) > self.builder_max_context)
                {
                    builder_evicted = self.evict_builder_after_coder_swap();
                    weight_pages_released = builder_evicted;
                } else if let Some(builder) = self.builder_engine.as_mut() {
                    builder.reset_kv();
                    weight_pages_released |= builder.advise_release_weight_pages();
                }
                NeuralLifecycleReport {
                    gpu_backgrounded: self.gpu_backgrounded,
                    weight_pages_released,
                    builder_evicted,
                    router_kv_reset: false,
                }
            }
            ThermalState::Critical => {
                self.thermal_code = 3;
                let mut clamp = ThermalInferenceClamp::for_state(ThermalState::Critical);
                if let Some(ov) = self.requested_max_context_override {
                    clamp.max_context_tokens = clamp
                        .max_context_tokens
                        .min(ov.max(MIN_MAX_CONTEXT_OVERRIDE));
                }
                self.applied_thermal_clamp = clamp;
                self.residency_policy = ResidencyPolicy::SingleResidentSwap;
                self.builder_max_context = self.applied_thermal_clamp.max_context_tokens;
                self.router_max_context =
                    ROUTER_MAX_CONTEXT.min(self.applied_thermal_clamp.max_context_tokens);
                let _ = self.evict_builder_after_coder_swap();
                let _ = self.evict_health_engine();
                self.on_memory_warning()
            }
        }
    }

    /// Switch the active mobile model tier while enforcing background, thermal, RAM,
    /// `PrivacyMode`, and verified-weights gates, and preserving `ROUTER_KV_PRECISION = Q8_0`.
    pub fn switch_model_tier(
        &mut self,
        requested_tier: ModelTier,
        device: &MobileDeviceProfile,
        ledger: &mut PrivacyLedger,
    ) -> Result<ModelTierSwitchReport, NeuralError> {
        let previous_tier = self.active_tier;
        self.device_ram_gate = Some((
            device.ram_measured,
            device.total_ram_mb,
            device.available_ram_mb,
        ));
        let plan = plan_mobile_runtime(device);

        match requested_tier {
            ModelTier::Tier1RouterOnly => {
                let _ = self.evict_builder_after_coder_swap();
                let _ = self.evict_health_engine();
                self.active_tier = ModelTier::Tier1RouterOnly;
                Ok(ModelTierSwitchReport {
                    active_tier: self.active_tier,
                    previous_tier,
                    router_loaded: self.router_engine.is_some(),
                    builder_loaded: false,
                    builder_model_id: None,
                    router_kv_precision: format!("{ROUTER_KV_PRECISION:?}"),
                    builder_kv_precision: MOBILE_KV_PRECISION.to_string(),
                    builder_max_context: self.builder_max_context,
                    notes: "Switched to Tier 1 FunctionGemma 270M router only (Q8_0 KV preserved)."
                        .to_string(),
                })
            }
            ModelTier::Tier2Builder1Gb => {
                if self.is_backgrounded() {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate tier2_builder_1gb while app is backgrounded"
                            .to_string(),
                    });
                }
                if device.thermal_state == ThermalState::Critical
                    || self.thermal_code >= 3
                    || self.applied_thermal_clamp.evict_tier2_builder
                {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate tier2_builder_1gb under Critical thermal posture"
                            .to_string(),
                    });
                }
                if !device.ram_measured
                    || device.total_ram_mb <= 4_096
                    || device.available_ram_mb < 2_048
                {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: format!(
                            "insufficient or unmeasured RAM for tier2_builder_1gb (ram_measured={}, total={} MiB, available={} MiB; requires ram_measured && >4096 total && >=2048 available)",
                            device.ram_measured, device.total_ram_mb, device.available_ram_mb
                        ),
                    });
                }
                let has_1gb_loaded = self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::model_id(e) == TIER2_BUILDER_MODEL_ID);
                if self.builder_1gb_path.is_none() && !has_1gb_loaded {
                    return Err(NeuralError::BuilderUnavailable(format!(
                        "verified Tier 2 1GB builder weights ({BUILDER_1GB_GGUF_FILENAME}) are not present"
                    )));
                }
                if let Some(path) = self.builder_1gb_path.clone() {
                    if !has_1gb_loaded {
                        if let Some(prev) = self.builder_engine.take() {
                            let _ = prev.advise_release_weight_pages();
                        }
                        self.builder_grammar_vocab = None;
                        self.builder_verified_file = None;
                        self.builder_verified_bytes = None;
                        self.builder_expected_sha256 = None;
                        self.builder_verified_size = None;
                        self.builder_fd_sha256_verified = false;
                        let (mut vf, badge) =
                            open_and_verify_pinned_model_fd(TIER2_BUILDER_MODEL_ID, &path)?;
                        let expected_sha = find_pinned_model(TIER2_BUILDER_MODEL_ID)
                            .map(|s| s.sha256.to_string())
                            .unwrap_or_default();
                        let arc_bytes = if badge.size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
                            let (ab, _) = read_and_verify_model_fd_immutable(
                                &badge.model_id,
                                &badge.quant_format,
                                &badge.kv_precision,
                                &mut vf,
                                &expected_sha,
                                badge.size_bytes,
                            )?;
                            Some(ab)
                        } else {
                            None
                        };
                        self.builder_verified_file = Some(vf);
                        self.builder_verified_bytes = arc_bytes;
                        self.builder_expected_sha256 = Some(expected_sha);
                        self.builder_verified_size = Some(badge.size_bytes);
                        self.builder_fd_sha256_verified = badge.sha256_verified;
                    }
                    self.builder_path = Some(path);
                }
                self.builder_model_id = Some(TIER2_BUILDER_MODEL_ID.to_string());
                let thermal_cap = self.applied_thermal_clamp.max_context_tokens.max(64);
                self.builder_max_context = plan
                    .max_context_tokens
                    .clamp(4_096, 32_768)
                    .min(thermal_cap);
                if self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::max_context(e) > self.builder_max_context)
                {
                    let _ = self.evict_builder_after_coder_swap();
                }
                let _ = self.evict_health_engine();
                self.active_tier = ModelTier::Tier2Builder1Gb;
                Ok(ModelTierSwitchReport {
                    active_tier: self.active_tier,
                    previous_tier,
                    router_loaded: self.router_engine.is_some(),
                    builder_loaded: self.builder_engine.is_some(),
                    builder_model_id: self.builder_model_id.clone(),
                    router_kv_precision: format!("{ROUTER_KV_PRECISION:?}"),
                    builder_kv_precision: MOBILE_KV_PRECISION.to_string(),
                    builder_max_context: self.builder_max_context,
                    notes: "Switched to Tier 2 LFM3-1.7B GSQ-1GB builder (RotatedQ4_0 KV)."
                        .to_string(),
                })
            }
            ModelTier::Tier2BuilderSlq1_6Gb => {
                if self.is_backgrounded() {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate tier2_builder_slq while app is backgrounded"
                            .to_string(),
                    });
                }
                if device.thermal_state == ThermalState::Critical
                    || self.thermal_code >= 3
                    || self.applied_thermal_clamp.evict_tier2_builder
                {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate tier2_builder_slq under Critical thermal posture"
                            .to_string(),
                    });
                }
                if !device.ram_measured
                    || device.total_ram_mb <= 6_144
                    || device.available_ram_mb < 3_072
                {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: format!(
                            "insufficient or unmeasured RAM for tier2_builder_slq (ram_measured={}, total={} MiB, available={} MiB; requires ram_measured && >6144 total && >=3072 available)",
                            device.ram_measured, device.total_ram_mb, device.available_ram_mb
                        ),
                    });
                }
                let has_slq_loaded = self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::model_id(e) == TIER2_SLQ_BUILDER_MODEL_ID);
                if self.builder_slq_path.is_none() && !has_slq_loaded {
                    return Err(NeuralError::BuilderUnavailable(format!(
                        "verified Tier 2 SLQ builder weights ({BUILDER_SLQ_GGUF_FILENAME}) are not present"
                    )));
                }
                if let Some(path) = self.builder_slq_path.clone() {
                    if !has_slq_loaded {
                        if let Some(prev) = self.builder_engine.take() {
                            let _ = prev.advise_release_weight_pages();
                        }
                        self.builder_grammar_vocab = None;
                        self.builder_verified_file = None;
                        self.builder_verified_bytes = None;
                        self.builder_expected_sha256 = None;
                        self.builder_verified_size = None;
                        self.builder_fd_sha256_verified = false;
                        let (mut vf, badge) =
                            open_and_verify_pinned_model_fd(TIER2_SLQ_BUILDER_MODEL_ID, &path)?;
                        let expected_sha = find_pinned_model(TIER2_SLQ_BUILDER_MODEL_ID)
                            .map(|s| s.sha256.to_string())
                            .unwrap_or_default();
                        let arc_bytes = if badge.size_bytes <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
                            let (ab, _) = read_and_verify_model_fd_immutable(
                                &badge.model_id,
                                &badge.quant_format,
                                &badge.kv_precision,
                                &mut vf,
                                &expected_sha,
                                badge.size_bytes,
                            )?;
                            Some(ab)
                        } else {
                            None
                        };
                        self.builder_verified_file = Some(vf);
                        self.builder_verified_bytes = arc_bytes;
                        self.builder_expected_sha256 = Some(expected_sha);
                        self.builder_verified_size = Some(badge.size_bytes);
                        self.builder_fd_sha256_verified = badge.sha256_verified;
                    }
                    self.builder_path = Some(path);
                }
                self.builder_model_id = Some(TIER2_SLQ_BUILDER_MODEL_ID.to_string());
                let thermal_cap = self.applied_thermal_clamp.max_context_tokens.max(64);
                self.builder_max_context = plan
                    .max_context_tokens
                    .clamp(4_096, 32_768)
                    .min(thermal_cap);
                if self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::max_context(e) > self.builder_max_context)
                {
                    let _ = self.evict_builder_after_coder_swap();
                }
                let _ = self.evict_health_engine();
                self.active_tier = ModelTier::Tier2BuilderSlq1_6Gb;
                Ok(ModelTierSwitchReport {
                    active_tier: self.active_tier,
                    previous_tier,
                    router_loaded: self.router_engine.is_some(),
                    builder_loaded: self.builder_engine.is_some(),
                    builder_model_id: self.builder_model_id.clone(),
                    router_kv_precision: format!("{ROUTER_KV_PRECISION:?}"),
                    builder_kv_precision: MOBILE_KV_PRECISION.to_string(),
                    builder_max_context: self.builder_max_context,
                    notes: "Switched to Tier 2 LFM3-1.7B GSQ-SLQ builder (RotatedQ4_0 KV)."
                        .to_string(),
                })
            }
            ModelTier::PairedLanOffload => {
                if ledger.privacy_mode != PrivacyMode::AllowPrivateLanPairing {
                    ledger.egress_blocks = ledger.egress_blocks.saturating_add(1);
                    return Err(NeuralError::Privacy(PrivacyError::AirGapBlocked {
                        purpose: EgressPurpose::LanPairing,
                    }));
                }
                if !self.authenticated_lan_session {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate paired_lan_offload without an authenticated paired LAN session (desktop_ack_verified == true)"
                            .to_string(),
                    });
                }
                let _ = self.evict_builder_after_coder_swap();
                let _ = self.evict_health_engine();
                self.active_tier = ModelTier::PairedLanOffload;
                Ok(ModelTierSwitchReport {
                    active_tier: self.active_tier,
                    previous_tier,
                    router_loaded: self.router_engine.is_some(),
                    builder_loaded: false,
                    builder_model_id: self.builder_model_id.clone(),
                    router_kv_precision: format!("{ROUTER_KV_PRECISION:?}"),
                    builder_kv_precision: MOBILE_KV_PRECISION.to_string(),
                    builder_max_context: self.builder_max_context,
                    notes: "Switched to paired private LAN offload (AllowPrivateLanPairing, authenticated session ready)."
                        .to_string(),
                })
            }
            ModelTier::MedGemma2E4b => {
                if self.is_backgrounded() {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate medgemma_2_e4b while app is backgrounded"
                            .to_string(),
                    });
                }
                if device.thermal_state == ThermalState::Critical
                    || self.current_thermal_code() >= 3
                    || self.applied_thermal_clamp.evict_tier2_builder
                {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate medgemma_2_e4b under Critical thermal posture"
                            .to_string(),
                    });
                }
                let thermal_level = match device.thermal_state {
                    ThermalState::Nominal => MobileThermalLevel::Nominal,
                    ThermalState::Fair => MobileThermalLevel::Fair,
                    ThermalState::Serious => MobileThermalLevel::Serious,
                    ThermalState::Critical => MobileThermalLevel::Critical,
                };
                let cap = assess_medgemma_e4b_capability(
                    device.total_ram_mb,
                    device.available_ram_mb,
                    device.ram_measured,
                    thermal_level,
                );
                if !cap.supported && !self.has_health_engine() {
                    return Err(NeuralError::TierSwitchRejected { reason: cap.reason });
                }
                let _ = self.evict_builder_after_coder_swap();
                self.active_tier = ModelTier::MedGemma2E4b;
                Ok(ModelTierSwitchReport {
                    active_tier: self.active_tier,
                    previous_tier,
                    router_loaded: self.router_engine.is_some(),
                    builder_loaded: false,
                    builder_model_id: self.health_model_id.clone(),
                    router_kv_precision: format!("{ROUTER_KV_PRECISION:?}"),
                    builder_kv_precision: MOBILE_KV_PRECISION.to_string(),
                    builder_max_context: self.builder_max_context,
                    notes: "Switched to ephemeral MedGemma 2 E4B clinical health tier.".to_string(),
                })
            }
        }
    }

    /// Parse a tier identifier or model slug and delegate to [`Self::switch_model_tier`],
    /// explicitly rejecting desktop-only models (`bonsai`, `inkling`) on mobile.
    pub fn switch_model_tier_by_name(
        &mut self,
        tier_or_slug: &str,
        device: &MobileDeviceProfile,
        ledger: &mut PrivacyLedger,
    ) -> Result<ModelTierSwitchReport, NeuralError> {
        let trimmed = tier_or_slug.trim();
        if is_desktop_only_model(trimmed) {
            return Err(NeuralError::TierSwitchRejected {
                reason: format!(
                    "desktop-only model '{trimmed}' exceeds mobile RAM and cannot run locally on mobile"
                ),
            });
        }
        let tier = match trimmed.to_ascii_lowercase().as_str() {
            "tier1_router_only" | "boot-assistant" | "functiongemma-270m-it" | "gemma" => {
                ModelTier::Tier1RouterOnly
            }
            "tier2_builder_1gb" | "lfm3-1.7b-gsq-1gb" | "lfm3" => ModelTier::Tier2Builder1Gb,
            "tier2_builder_slq" | "tier2_builder_slq1_6gb" | "lfm3-1.7b-gsq-slq" | "slq" => {
                ModelTier::Tier2BuilderSlq1_6Gb
            }
            "paired_lan_offload" => ModelTier::PairedLanOffload,
            "medgemma_2_e4b" | "medgemma2_e4b" | "medgemma-2-e4b-it" | "medgemma" => {
                ModelTier::MedGemma2E4b
            }
            _ => {
                return Err(NeuralError::TierSwitchRejected {
                    reason: format!("unknown mobile model tier or slug '{trimmed}'"),
                });
            }
        };
        self.switch_model_tier(tier, device, ledger)
    }

    /// Synchronize `authenticated_lan_session` and switch model tier (`P0 #4`).
    pub fn switch_model_tier_authenticated(
        &mut self,
        requested_tier: ModelTier,
        device: &MobileDeviceProfile,
        ledger: &mut PrivacyLedger,
        has_authenticated_lan_session: bool,
    ) -> Result<ModelTierSwitchReport, NeuralError> {
        self.set_authenticated_lan_session(has_authenticated_lan_session);
        self.switch_model_tier(requested_tier, device, ledger)
    }

    /// Synchronize `authenticated_lan_session` and switch model tier by name/slug (`P0 #4`).
    pub fn switch_model_tier_by_name_authenticated(
        &mut self,
        tier_or_slug: &str,
        device: &MobileDeviceProfile,
        ledger: &mut PrivacyLedger,
        has_authenticated_lan_session: bool,
    ) -> Result<ModelTierSwitchReport, NeuralError> {
        self.set_authenticated_lan_session(has_authenticated_lan_session);
        self.switch_model_tier_by_name(tier_or_slug, device, ledger)
    }

    /// Real OS Foreground lifecycle hook:
    /// - Resumes Metal GPU command submission via [`resume_gpu_from_background`] (or isolated guard).
    pub fn on_foreground(&mut self) -> NeuralLifecycleReport {
        if let Some(guard) = &self.isolated_gpu_guard {
            guard.resume_gpu_from_background();
        } else if self.has_router() || self.has_builder() || self.has_health_engine() {
            resume_gpu_from_background();
        }
        self.gpu_backgrounded = false;
        NeuralLifecycleReport {
            gpu_backgrounded: false,
            weight_pages_released: false,
            builder_evicted: false,
            router_kv_reset: false,
        }
    }

    /// Unload all resident neural engines and release mmap pages.
    pub fn unload_all(&mut self) {
        if let Some(builder) = self.builder_engine.take() {
            let _ = builder.advise_release_weight_pages();
        }
        self.builder_grammar_vocab = None;
        if let Some(router) = self.router_engine.take() {
            let _ = router.advise_release_weight_pages();
        }
        if let Some(mut health) = self.health_engine.take() {
            health.burn_ephemeral_session();
            health.set_ephemeral_cpu_only(false);
            let _ = health.advise_release_weight_pages();
        }
        self.active_tier = ModelTier::Tier1RouterOnly;
        self.authenticated_lan_session = false;
        self.authenticated_lan_executions = 0;
        self.router_path = None;
        self.router_verified_file = None;
        self.router_verified_bytes = None;
        self.router_expected_sha256 = None;
        self.router_verified_size = None;
        self.router_fd_sha256_verified = false;
        self.router_model_id = None;
        self.router_quant_format = None;
        self.builder_path = None;
        self.builder_verified_file = None;
        self.builder_verified_bytes = None;
        self.builder_expected_sha256 = None;
        self.builder_verified_size = None;
        self.builder_fd_sha256_verified = false;
        self.builder_1gb_path = None;
        self.builder_slq_path = None;
        self.builder_model_id = None;
        self.health_path = None;
        self.health_verified_file = None;
        self.health_verified_bytes = None;
        self.health_expected_sha256 = None;
        self.health_verified_size = None;
        self.health_fd_sha256_verified = false;
        self.health_model_id = None;
        self.health_capability = None;
        self.health_ephemeral_active = false;
    }

    /// Verify and load a MedGemma 2 4B (E4B) Gemma 4 GGUF file according to the host RAM capability gate.
    ///
    /// Fails closed before allocating weights if device RAM/thermal posture is unsupported or
    /// if the GGUF preflight budget exceeds available RAM headroom. Opens the artifact once with
    /// `O_NOFOLLOW | O_CLOEXEC` and inspects/loads directly from that open [`File`] descriptor (`P1 #7`).
    pub fn load_medgemma_e4b_from_path(
        &mut self,
        path: &Path,
        expected_sha256_and_size: Option<(&str, u64)>,
        ledger: &mut PrivacyLedger,
        device: &MobileDeviceProfile,
    ) -> Result<MedGemmaE4bCapability, NeuralError> {
        if self.is_backgrounded() {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B load blocked while app is backgrounded".to_string(),
            ));
        }
        if self.current_thermal_code() >= 3
            || self.applied_thermal_clamp.evict_tier2_builder
            || device.thermal_state == ThermalState::Critical
        {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B load blocked under Critical thermal posture".to_string(),
            ));
        }
        if self.active_tier != ModelTier::MedGemma2E4b {
            return Err(NeuralError::BuilderUnavailable(format!(
                "MedGemma 2 E4B load blocked while active_tier is {:?} (expected MedGemma2E4b)",
                self.active_tier
            )));
        }
        let thermal_level = match device.thermal_state {
            ThermalState::Nominal => MobileThermalLevel::Nominal,
            ThermalState::Fair => MobileThermalLevel::Fair,
            ThermalState::Serious => MobileThermalLevel::Serious,
            ThermalState::Critical => MobileThermalLevel::Critical,
        };
        let cap = assess_medgemma_e4b_capability(
            device.total_ram_mb,
            device.available_ram_mb,
            device.ram_measured,
            thermal_level,
        );
        self.health_capability = Some(cap.clone());
        if !cap.supported {
            return Err(NeuralError::BuilderUnavailable(cap.reason));
        }

        let resolved_sha_and_size = expected_sha256_and_size.or_else(|| {
            path.file_name()
                .and_then(|n| n.to_str())
                .and_then(crate::privacy::find_pinned_model_or_alias)
                .map(|p| (p.sha256, p.size_bytes))
        });
        let Some((expected_sha, expected_size)) = resolved_sha_and_size else {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B requires FD-bound SHA-256 verification (expected_sha256_and_size or pinned catalog match)"
                    .to_string(),
            ));
        };
        let (mut verified_file, verified_size, explicit_sha, is_sha_verified) = {
            let (file, badge) = open_and_verify_model_file_against_digest(
                MEDGEMMA_E4B_MODEL_ID,
                "gemma4",
                "RotatedQ4_0",
                path,
                expected_sha,
                expected_size,
            )?;
            let sz = badge.size_bytes;
            let ok_sha = badge.sha256_verified;
            if !ok_sha {
                return Err(NeuralError::BuilderUnavailable(
                    "MedGemma 2 E4B artifact failed FD-bound SHA-256 verification".to_string(),
                ));
            }
            ledger.register_verified_model(badge);
            (file, sz, Some(expected_sha.to_string()), ok_sha)
        };

        let preflight = inspect_gguf_verified_file(&mut verified_file)
            .map_err(|e| NeuralError::Engine(format!("MedGemma GGUF preflight failed: {e}")))?;
        let budget = preflight.estimate_memory_budget(
            cap.recommended_context.max(512),
            KvCacheDtype::Q4_0,
            1,
            false,
            512,
        );
        let hw_profile = HardwareProfile {
            ram_total_mb: device.total_ram_mb,
            ram_available_mb: device.available_ram_mb,
            ram_available_measured: true,
            cpu_cores: device
                .performance_cores
                .saturating_add(device.efficiency_cores)
                .max(1) as usize,
            thermal_level,
            perf_cpu_cores: device.performance_cores.max(1) as usize,
            cpu_isa: crate::engine::detect_cpu_isa().label().to_string(),
            sme_svl_bytes: crate::engine::arm64_sme_svl_bytes(),
            page_size_bytes: 16_384,
            gpu_backend: if device.has_metal {
                "apple-metal".to_string()
            } else if device.has_vulkan {
                "vulkan-gpu".to_string()
            } else {
                "cpu-simd".to_string()
            },
            gpu_name: None,
            gpu_unified_memory: device.has_metal,
            ram_measurement_source: "mobile_device_profile".to_string(),
            thermal_measured: device.thermal_measured,
            low_power_measured: device.low_power_measured,
            gpus: Vec::new(),
            metal_working_set_mb: None,
        };
        if !medgemma_e4b_fits_budget(budget.total_bytes, &hw_profile) {
            return Err(NeuralError::BuilderUnavailable(format!(
                "MedGemma 2 E4B preflight budget ({} MiB) exceeds available RAM ({} MiB)",
                budget.total_mib(),
                device.available_ram_mb
            )));
        }

        self.residency_policy = if cap.tier == MedGemmaE4bResidencyTier::SingleResidentSwap
            || device.total_ram_mb <= 4_096
            || device.available_ram_mb < TRACK4B_DUAL_RESIDENT_MIN_RAM_MB
            || matches!(
                device.thermal_state,
                ThermalState::Serious | ThermalState::Critical
            )
            || device.low_power_mode
        {
            ResidencyPolicy::SingleResidentSwap
        } else {
            ResidencyPolicy::DualResident
        };

        if cap.requires_single_resident_swap
            || self.residency_policy == ResidencyPolicy::SingleResidentSwap
        {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
            if let Some(builder) = self.builder_engine.take() {
                let _ = builder.advise_release_weight_pages();
            }
            self.builder_grammar_vocab = None;
        }

        let effective_ctx = cap
            .recommended_context
            .min(self.applied_thermal_clamp.max_context_tokens.max(512));
        let (gguf, arc_bytes, actual_sha) = load_gguf_immutable_from_file(
            &mut verified_file,
            verified_size,
            explicit_sha.as_deref(),
        )
        .map_err(|e| NeuralError::Engine(format!("MedGemma 2 E4B GGUF fd read failed: {e}")))?;
        let engine =
            NativeGemma4Engine::from_gguf_with_kv(gguf, effective_ctx, Some(cap.kv_precision))
                .map_err(|e| NeuralError::Engine(format!("MedGemma 2 E4B load failed: {e}")))?;
        self.health_path = Some(path.to_path_buf());
        self.health_verified_file = Some(verified_file);
        self.health_verified_bytes = if verified_size <= IMMUTABLE_MODEL_RETENTION_MAX_BYTES {
            Some(arc_bytes)
        } else {
            None
        };
        self.health_expected_sha256 = Some(actual_sha);
        self.health_verified_size = Some(verified_size);
        self.health_fd_sha256_verified = is_sha_verified;
        self.health_model_id = Some(MEDGEMMA_E4B_MODEL_ID.to_string());
        self.health_engine = Some(engine);
        self.health_ephemeral_active = false;
        Ok(cap)
    }

    /// Execute deterministic greedy MedGemma 2 E4B inference (`temperature = 0.0`).
    ///
    /// Checks cooperative cancellation (`self.cancel_token`) inside every prefill batch and
    /// every single token generation step so `sw_mobile_cancel` aborts mid-decode within 1 token.
    /// For `ephemeral == true`, strictly enforces `engine.set_ephemeral_cpu_only(true)`
    /// prior to inference and guarantees via an RAII `Drop` guard that
    /// `engine.burn_ephemeral_session()` + `engine.set_ephemeral_cpu_only(false)` run
    /// before returning (including on cancellation, error, or panic unwind).
    pub fn run_medgemma_deterministic(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        seed: u64,
        ephemeral: bool,
    ) -> Result<Gemma4GenerationOutput, NeuralError> {
        self.run_medgemma_deterministic_with_cancel(
            prompt,
            max_tokens,
            seed,
            ephemeral,
            None,
            |_, _| true,
        )
    }

    /// Cancellable deterministic greedy MedGemma 2 E4B inference checking both `self.cancel_token`
    /// and optional per-operation `op_cancel` inside every token generation step (`#5`).
    pub fn run_medgemma_deterministic_with_cancel<F>(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        seed: u64,
        ephemeral: bool,
        op_cancel: Option<&AtomicBool>,
        mut on_token_step: F,
    ) -> Result<Gemma4GenerationOutput, NeuralError>
    where
        F: FnMut(u32, usize) -> bool,
    {
        let cancel_token = Arc::clone(&self.cancel_token);
        let is_op_cancelled = || {
            cancel_token.load(Ordering::Acquire)
                || op_cancel.is_some_and(|c| c.load(Ordering::Acquire))
        };
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        if self.is_backgrounded() {
            return Err(NeuralError::Engine(
                "GPU/neural runtime paused while app is backgrounded".to_string(),
            ));
        }
        if self.current_thermal_code() >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B execution blocked under Critical thermal posture".to_string(),
            ));
        }
        if self.active_tier != ModelTier::MedGemma2E4b {
            return Err(NeuralError::BuilderUnavailable(format!(
                "MedGemma 2 E4B execution blocked while active_tier is {:?} (expected MedGemma2E4b)",
                self.active_tier
            )));
        }
        if !self.health_fd_sha256_verified {
            return Err(NeuralError::BuilderUnavailable(
                "HealthEngineUnverified: MedGemma 2 E4B artifact has not passed FD-bound SHA-256 verification"
                    .to_string(),
            ));
        }
        self.ensure_health_engine_loaded()?;
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        let clamped_max_tokens =
            max_tokens.min(self.applied_thermal_clamp.max_decode_tokens.max(1));
        let min_medgemma_reserve = clamped_max_tokens.min(
            DEFAULT_MEDGEMMA_DECODE_RESERVE_TOKENS
                .min(self.applied_thermal_clamp.max_decode_tokens.max(1)),
        );
        let engine = self
            .health_engine
            .as_mut()
            .ok_or_else(|| NeuralError::BuilderUnavailable("MedGemma engine unavailable".into()))?;
        let max_ctx = NativeCausalModel::max_context(engine).min(self.builder_max_context);
        let measured_prompt_tokens = engine.tokenizer().encode(prompt).len();
        if measured_prompt_tokens.saturating_add(min_medgemma_reserve) > max_ctx {
            return Err(NeuralError::ContextOverflow {
                measured_prompt_tokens,
                min_decode_tokens: min_medgemma_reserve,
                builder_max_context: max_ctx,
            });
        }
        let effective_max_tokens =
            clamped_max_tokens.min(max_ctx.saturating_sub(measured_prompt_tokens));
        let combined_cancel = CombinedCancel {
            global: cancel_token.as_ref(),
            per_op: op_cancel,
        };
        let guard =
            EphemeralMedGemmaGuard::new(engine, &mut self.health_ephemeral_active, ephemeral);
        run_gemma4_cancellable_text_steps(
            guard.engine,
            prompt,
            effective_max_tokens,
            seed,
            &combined_cancel,
            cancel_token.as_ref(),
            &mut on_token_step,
        )
    }

    /// Execute multimodal MedGemma 2 E4B inference (image before text, supplied audio after text).
    ///
    /// Checks cooperative cancellation (`self.cancel_token`) inside every single token generation
    /// step so `sw_mobile_cancel` aborts mid-decode within 1 token (`#5`).
    /// Fails closed when encoder weights are unavailable and enforces the same RAII
    /// `set_ephemeral_cpu_only(true)` + `burn_ephemeral_session()` guarantees for ephemeral runs.
    pub fn run_medgemma_multimodal(
        &mut self,
        input: &Gemma4MultimodalInput,
        max_tokens: usize,
        seed: u64,
        ephemeral: bool,
    ) -> Result<Gemma4GenerationOutput, NeuralError> {
        self.run_medgemma_multimodal_with_cancel(
            input,
            max_tokens,
            seed,
            ephemeral,
            None,
            |_, _| true,
        )
    }

    /// Cancellable multimodal MedGemma 2 E4B inference checking both `self.cancel_token` and
    /// optional per-operation `op_cancel` inside every token generation step (`#5`).
    pub fn run_medgemma_multimodal_with_cancel<F>(
        &mut self,
        input: &Gemma4MultimodalInput,
        max_tokens: usize,
        seed: u64,
        ephemeral: bool,
        op_cancel: Option<&AtomicBool>,
        mut on_token_step: F,
    ) -> Result<Gemma4GenerationOutput, NeuralError>
    where
        F: FnMut(u32, usize) -> bool,
    {
        let cancel_token = Arc::clone(&self.cancel_token);
        let is_op_cancelled = || {
            cancel_token.load(Ordering::Acquire)
                || op_cancel.is_some_and(|c| c.load(Ordering::Acquire))
        };
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        if self.is_backgrounded() {
            return Err(NeuralError::Engine(
                "GPU/neural runtime paused while app is backgrounded".to_string(),
            ));
        }
        if self.current_thermal_code() >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B execution blocked under Critical thermal posture".to_string(),
            ));
        }
        if self.active_tier != ModelTier::MedGemma2E4b {
            return Err(NeuralError::BuilderUnavailable(format!(
                "MedGemma 2 E4B execution blocked while active_tier is {:?} (expected MedGemma2E4b)",
                self.active_tier
            )));
        }
        if !self.health_fd_sha256_verified {
            return Err(NeuralError::BuilderUnavailable(
                "HealthEngineUnverified: MedGemma 2 E4B artifact has not passed FD-bound SHA-256 verification"
                    .to_string(),
            ));
        }
        self.ensure_health_engine_loaded()?;
        if is_op_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        let clamped_max_tokens =
            max_tokens.min(self.applied_thermal_clamp.max_decode_tokens.max(1));
        let min_medgemma_reserve = clamped_max_tokens.min(
            DEFAULT_MEDGEMMA_DECODE_RESERVE_TOKENS
                .min(self.applied_thermal_clamp.max_decode_tokens.max(1)),
        );
        let engine = self
            .health_engine
            .as_mut()
            .ok_or_else(|| NeuralError::BuilderUnavailable("MedGemma engine unavailable".into()))?;
        let max_ctx = NativeCausalModel::max_context(engine).min(self.builder_max_context);
        let text_tokens = engine.tokenizer().encode(&input.prompt_text).len();
        let image_soft_tokens = input
            .image
            .as_ref()
            .map(|img| img.max_soft_tokens)
            .unwrap_or(0);
        let audio_soft_tokens = input
            .audio
            .as_ref()
            .map(|aud| {
                ((aud.pcm_samples.len().saturating_mul(25)) / (aud.sample_rate_hz.max(1) as usize))
                    .max(1)
            })
            .unwrap_or(0);
        let measured_prompt_tokens = text_tokens
            .saturating_add(image_soft_tokens)
            .saturating_add(audio_soft_tokens);
        if measured_prompt_tokens.saturating_add(min_medgemma_reserve) > max_ctx {
            return Err(NeuralError::ContextOverflow {
                measured_prompt_tokens,
                min_decode_tokens: min_medgemma_reserve,
                builder_max_context: max_ctx,
            });
        }
        let effective_max_tokens =
            clamped_max_tokens.min(max_ctx.saturating_sub(measured_prompt_tokens));
        let combined_cancel = CombinedCancel {
            global: cancel_token.as_ref(),
            per_op: op_cancel,
        };
        let guard =
            EphemeralMedGemmaGuard::new(engine, &mut self.health_ephemeral_active, ephemeral);
        if input.image.is_none() && input.audio.is_none() {
            return run_gemma4_cancellable_text_steps(
                guard.engine,
                &input.prompt_text,
                effective_max_tokens,
                seed,
                &combined_cancel,
                cancel_token.as_ref(),
                &mut on_token_step,
            );
        }
        run_gemma4_cancellable_multimodal_steps(
            guard.engine,
            input,
            effective_max_tokens,
            seed,
            &combined_cancel,
            &mut on_token_step,
        )
    }

    /// Explicitly burn and zeroize any active ephemeral state on the resident MedGemma engine.
    ///
    /// Safe and idempotent when no MedGemma engine is loaded. Returns `true` if KV/scratch
    /// zeroization ran (or no engine was loaded, leaving zero resident KV state).
    pub fn burn_ephemeral(&mut self) -> bool {
        if let Some(engine) = self.health_engine.as_mut() {
            engine.burn_ephemeral_session();
            engine.set_ephemeral_cpu_only(false);
        }
        self.health_ephemeral_active = false;
        true
    }

    fn ensure_health_engine_loaded(&mut self) -> Result<(), NeuralError> {
        if self.is_backgrounded() {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B reload blocked while app is backgrounded".to_string(),
            ));
        }
        if self.current_thermal_code() >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B reload blocked under Critical thermal posture".to_string(),
            ));
        }
        if self.active_tier != ModelTier::MedGemma2E4b {
            return Err(NeuralError::BuilderUnavailable(format!(
                "MedGemma 2 E4B reload blocked while active_tier is {:?} (expected MedGemma2E4b)",
                self.active_tier
            )));
        }
        if !self.health_fd_sha256_verified {
            return Err(NeuralError::BuilderUnavailable(
                "HealthEngineUnverified: MedGemma 2 E4B artifact has not passed FD-bound SHA-256 verification"
                    .to_string(),
            ));
        }
        let (base_ctx, kv) = self
            .health_capability
            .as_ref()
            .map(|c| (c.recommended_context.max(512), c.kv_precision))
            .unwrap_or((8_192, KvPrecision::RotatedQ4_0));
        let ctx = base_ctx.min(self.applied_thermal_clamp.max_context_tokens.max(512));
        if self.health_engine.is_some() {
            return Ok(());
        }
        if self.health_verified_bytes.is_none() && self.health_verified_file.is_none() {
            return Err(NeuralError::BuilderUnavailable(
                "MedGemma 2 E4B GGUF weights not loaded from a verified descriptor".to_string(),
            ));
        }
        let swap_needed = self.residency_policy == ResidencyPolicy::SingleResidentSwap
            || self
                .health_capability
                .as_ref()
                .is_some_and(|c| c.requires_single_resident_swap);
        if swap_needed {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
            if let Some(builder) = self.builder_engine.take() {
                let _ = builder.advise_release_weight_pages();
            }
            self.builder_grammar_vocab = None;
        }
        let gguf = if let Some(ref arc_bytes) = self.health_verified_bytes {
            load_gguf_from_immutable_arc(
                arc_bytes,
                self.health_verified_size,
                self.health_expected_sha256.as_deref(),
            )
            .map_err(|e| {
                NeuralError::Engine(format!("MedGemma 2 E4B immutable parse failed: {e}"))
            })?
        } else {
            let expected_size = self.health_verified_size.ok_or_else(|| {
                NeuralError::BuilderUnavailable("missing MedGemma verified size".to_string())
            })?;
            let expected_sha = self.health_expected_sha256.clone();
            let file = self.health_verified_file.as_mut().ok_or_else(|| {
                NeuralError::BuilderUnavailable("missing MedGemma verified descriptor".to_string())
            })?;
            let (parsed, _, _) =
                load_gguf_immutable_from_file(file, expected_size, expected_sha.as_deref())
                    .map_err(|e| {
                        NeuralError::Engine(format!("MedGemma 2 E4B fd read failed: {e}"))
                    })?;
            parsed
        };
        let engine = NativeGemma4Engine::from_gguf_with_kv(gguf, ctx, Some(kv))
            .map_err(|e| NeuralError::Engine(format!("MedGemma 2 E4B reload failed: {e}")))?;
        self.health_engine = Some(engine);
        Ok(())
    }

    fn ensure_router_loaded(&mut self) -> Result<(), NeuralError> {
        let router_ctx = self
            .router_max_context
            .min(self.applied_thermal_clamp.max_context_tokens.max(64))
            .max(64);
        if let Some(ref router) = self.router_engine {
            if NativeCausalModel::max_context(router) <= router_ctx {
                return Ok(());
            }
            if self.router_verified_bytes.is_some() || self.router_verified_file.is_some() {
                if let Some(prev) = self.router_engine.take() {
                    let _ = prev.advise_release_weight_pages();
                }
            } else {
                return Ok(());
            }
        }
        if !self.router_fd_sha256_verified
            || (self.router_verified_bytes.is_none() && self.router_verified_file.is_none())
        {
            return Err(NeuralError::Engine(
                "RouterUnverified: no SHA-256-verified FunctionGemma router descriptor or immutable buffer"
                    .to_string(),
            ));
        }
        if self.residency_policy == ResidencyPolicy::SingleResidentSwap {
            if let Some(builder) = self.builder_engine.take() {
                let _ = builder.advise_release_weight_pages();
            }
            self.builder_grammar_vocab = None;
            if let Some(mut health) = self.health_engine.take() {
                if self.health_ephemeral_active {
                    health.burn_ephemeral_session();
                    health.set_ephemeral_cpu_only(false);
                    self.health_ephemeral_active = false;
                }
                let _ = health.advise_release_weight_pages();
            }
        }
        let active_router_kv = self.active_router_kv_precision();
        let gguf = if let Some(ref arc_bytes) = self.router_verified_bytes {
            load_gguf_from_immutable_arc(
                arc_bytes,
                self.router_verified_size,
                self.router_expected_sha256.as_deref(),
            )
            .map_err(|e| {
                NeuralError::Engine(format!("FunctionGemma immutable parse failed: {e}"))
            })?
        } else {
            let expected_size = self.router_verified_size.ok_or_else(|| {
                NeuralError::Engine("missing FunctionGemma verified size".to_string())
            })?;
            let expected_sha = self.router_expected_sha256.clone().ok_or_else(|| {
                NeuralError::Engine("missing FunctionGemma expected SHA-256".to_string())
            })?;
            let file = self.router_verified_file.as_mut().ok_or_else(|| {
                NeuralError::Engine("missing FunctionGemma verified descriptor".to_string())
            })?;
            let (parsed, _, _) =
                load_gguf_immutable_from_file(file, expected_size, Some(&expected_sha)).map_err(
                    |e| NeuralError::Engine(format!("FunctionGemma fd read failed: {e}")),
                )?;
            parsed
        };
        let engine = NativeGemma3Engine::from_gguf_with_kv_opts(
            gguf,
            router_ctx,
            Some(active_router_kv),
            true,
        )
        .map_err(|e| NeuralError::Engine(format!("FunctionGemma load failed: {e}")))?;
        self.router_engine = Some(engine);
        Ok(())
    }

    fn ensure_builder_loaded(&mut self) -> Result<(), NeuralError> {
        if self.is_backgrounded() {
            let _ = self.evict_builder_after_coder_swap();
            return Err(NeuralError::BuilderUnavailable(
                "GPU paused while app is backgrounded".to_string(),
            ));
        }
        if self.current_thermal_code() >= 3 || self.applied_thermal_clamp.evict_tier2_builder {
            let _ = self.evict_builder_after_coder_swap();
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B builder reload blocked under Critical thermal posture".to_string(),
            ));
        }
        if !matches!(
            self.active_tier,
            ModelTier::Tier2Builder1Gb | ModelTier::Tier2BuilderSlq1_6Gb
        ) {
            let _ = self.evict_builder_after_coder_swap();
            return Err(NeuralError::BuilderUnavailable(format!(
                "LFM3-1.7B builder reload blocked while active_tier is {:?}",
                self.active_tier
            )));
        }
        if !self.is_active_builder_tier_ram_eligible() {
            let _ = self.evict_builder_after_coder_swap();
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B builder execution blocked: measured RAM floor not met for active builder tier"
                    .to_string(),
            ));
        }
        if !self.builder_fd_sha256_verified
            || (self.builder_verified_bytes.is_none() && self.builder_verified_file.is_none())
        {
            let _ = self.evict_builder_after_coder_swap();
            return Err(NeuralError::BuilderUnavailable(
                "BuilderUnverified: no SHA-256-verified LFM3-1.7B builder descriptor or immutable buffer"
                    .to_string(),
            ));
        }
        let thermal_cap = self.applied_thermal_clamp.max_context_tokens.max(64);
        let override_cap = self
            .requested_max_context_override
            .map_or(usize::MAX, |ov| ov.max(MIN_MAX_CONTEXT_OVERRIDE));
        let builder_ctx = self
            .builder_max_context
            .min(thermal_cap)
            .min(override_cap)
            .max(64);
        self.builder_max_context = builder_ctx;

        if let Some(ref existing) = self.builder_engine {
            if NativeCausalModel::max_context(existing) <= builder_ctx {
                if self.builder_grammar_vocab.is_none() {
                    self.builder_grammar_vocab = Some(Arc::new(
                        MicroAppGrammarVocab::from_tokenizer(existing.tokenizer()),
                    ));
                }
                return Ok(());
            }
            // Active thermal/context clamp tightened below resident builder's max_context -> evict & reload clamped!
            let _ = self.evict_builder_after_coder_swap();
        }
        if self.residency_policy == ResidencyPolicy::SingleResidentSwap {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
            if let Some(mut health) = self.health_engine.take() {
                if self.health_ephemeral_active {
                    health.burn_ephemeral_session();
                    health.set_ephemeral_cpu_only(false);
                    self.health_ephemeral_active = false;
                }
                let _ = health.advise_release_weight_pages();
            }
        }
        let active_kv = self.active_builder_kv_precision();
        let model_id = self
            .builder_model_id
            .clone()
            .unwrap_or_else(|| TIER2_BUILDER_MODEL_ID.to_string());
        let gguf = if let Some(ref arc_bytes) = self.builder_verified_bytes {
            load_gguf_from_immutable_arc(
                arc_bytes,
                self.builder_verified_size,
                self.builder_expected_sha256.as_deref(),
            )
            .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B immutable parse failed: {e}")))?
        } else {
            let expected_size = self.builder_verified_size.ok_or_else(|| {
                NeuralError::BuilderUnavailable("missing LFM3-1.7B verified size".to_string())
            })?;
            let expected_sha = self.builder_expected_sha256.clone().ok_or_else(|| {
                NeuralError::BuilderUnavailable("missing LFM3-1.7B expected SHA-256".to_string())
            })?;
            let file = self.builder_verified_file.as_mut().ok_or_else(|| {
                NeuralError::BuilderUnavailable("missing LFM3-1.7B verified descriptor".to_string())
            })?;
            let (parsed, _, _) =
                load_gguf_immutable_from_file(file, expected_size, Some(&expected_sha))
                    .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B fd read failed: {e}")))?;
            parsed
        };
        let engine = NativeLfm3Engine::from_gguf_with_kv_opts(
            gguf,
            builder_ctx,
            Some(active_kv),
            model_id,
            true,
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B load failed: {e}")))?;
        let grammar_vocab = Arc::new(MicroAppGrammarVocab::from_tokenizer(engine.tokenizer()));
        self.builder_grammar_vocab = Some(grammar_vocab);
        self.builder_engine = Some(engine);
        Ok(())
    }
}

/// RAII guard guaranteeing `NativeGemma4Engine` ephemeral CPU-only isolation is cleaned up
/// (`burn_ephemeral_session()` + `set_ephemeral_cpu_only(false)`) even on error or panic unwind.
struct EphemeralMedGemmaGuard<'a> {
    engine: &'a mut NativeGemma4Engine,
    ephemeral_active_flag: &'a mut bool,
    enabled: bool,
}

impl<'a> EphemeralMedGemmaGuard<'a> {
    fn new(
        engine: &'a mut NativeGemma4Engine,
        ephemeral_active_flag: &'a mut bool,
        enabled: bool,
    ) -> Self {
        if enabled {
            *ephemeral_active_flag = true;
            engine.set_ephemeral_cpu_only(true);
        }
        Self {
            engine,
            ephemeral_active_flag,
            enabled,
        }
    }
}

impl Drop for EphemeralMedGemmaGuard<'_> {
    fn drop(&mut self) {
        if self.enabled {
            self.engine.burn_ephemeral_session();
            self.engine.set_ephemeral_cpu_only(false);
            *self.ephemeral_active_flag = false;
        }
    }
}

const PREFILL_CANCEL_CHUNK_BYTES: usize = 96;

trait CancelSignal {
    fn is_cancelled(&self) -> bool;
}

impl CancelSignal for AtomicBool {
    fn is_cancelled(&self) -> bool {
        self.load(Ordering::Acquire)
    }
}

impl CancelSignal for Arc<AtomicBool> {
    fn is_cancelled(&self) -> bool {
        self.load(Ordering::Acquire)
    }
}

struct CombinedCancel<'a> {
    global: &'a AtomicBool,
    per_op: Option<&'a AtomicBool>,
}

impl CancelSignal for CombinedCancel<'_> {
    fn is_cancelled(&self) -> bool {
        self.per_op.is_some_and(|c| c.load(Ordering::Acquire))
            || self.global.load(Ordering::Acquire)
    }
}

struct CombinedCancelPair<'a> {
    primary: &'a CombinedCancel<'a>,
    aux: Option<&'a AtomicBool>,
}

impl CancelSignal for CombinedCancelPair<'_> {
    fn is_cancelled(&self) -> bool {
        self.aux.is_some_and(|c| c.load(Ordering::Acquire)) || self.primary.is_cancelled()
    }
}

fn greedy_argmax_token(logits: &[f32]) -> u32 {
    let mut best_id = 0usize;
    let mut best_val = f32::NEG_INFINITY;
    for (idx, &val) in logits.iter().enumerate() {
        if val > best_val {
            best_val = val;
            best_id = idx;
        }
    }
    best_id as u32
}

fn collect_gemma4_extra_stop_ids(tokenizer: &crate::engine::GgufTokenizer) -> Vec<u32> {
    let mut ids = Vec::new();
    let mut buf = Vec::new();
    for marker in ["<turn|>", "<end_of_turn>"] {
        let encoded = tokenizer.encode_with_options(marker, false, true);
        if encoded.len() == 1 {
            let id = encoded[0];
            buf.clear();
            tokenizer.decode_token_bytes(id, true, &mut buf);
            if buf == marker.as_bytes() && !tokenizer.is_eog(id) && !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// Execute deterministic greedy Gemma 4 text generation checking `cancel_signal` on every prefill
/// batch AND before/after every single token decode step (`#5`).
fn run_gemma4_cancellable_text_steps<C, F>(
    engine: &mut NativeGemma4Engine,
    prompt: &str,
    max_tokens: usize,
    seed: u64,
    cancel_signal: &C,
    raw_global_cancel: &AtomicBool,
    on_token_step: &mut F,
) -> Result<Gemma4GenerationOutput, NeuralError>
where
    C: CancelSignal,
    F: FnMut(u32, usize) -> bool,
{
    if cancel_signal.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "prefill",
            completed_tokens: 0,
        });
    }
    if max_tokens <= 1 {
        let res = engine.generate_deterministic_cancellable(
            prompt,
            max_tokens,
            seed,
            true,
            Some(raw_global_cancel),
        );
        return match res {
            Ok(out) => {
                if cancel_signal.is_cancelled() {
                    return Err(NeuralError::Cancelled {
                        phase: if out.generated_tokens == 0 {
                            "prefill"
                        } else {
                            "decode"
                        },
                        completed_tokens: out.generated_tokens,
                    });
                }
                if let Some(&tok0) = out.token_ids.first() {
                    let keep_going = on_token_step(tok0, 1);
                    if !keep_going || cancel_signal.is_cancelled() {
                        return Err(NeuralError::Cancelled {
                            phase: "decode",
                            completed_tokens: 1,
                        });
                    }
                }
                Ok(out)
            }
            Err(err) => {
                if cancel_signal.is_cancelled()
                    || err
                        .downcast_ref::<NativeInferenceError>()
                        .is_some_and(|ne| matches!(ne, NativeInferenceError::Cancelled(_)))
                {
                    Err(NeuralError::Cancelled {
                        phase: "prefill",
                        completed_tokens: 0,
                    })
                } else {
                    Err(NeuralError::Engine(err.to_string()))
                }
            }
        };
    }

    // Step 0: cancellable prompt prefill + greedy sample of token 0 (with prefix reuse intact).
    let first_out = match engine.generate_deterministic_cancellable(
        prompt,
        1,
        seed,
        true,
        Some(raw_global_cancel),
    ) {
        Ok(out) => out,
        Err(err) => {
            if cancel_signal.is_cancelled()
                || err
                    .downcast_ref::<NativeInferenceError>()
                    .is_some_and(|ne| matches!(ne, NativeInferenceError::Cancelled(_)))
            {
                return Err(NeuralError::Cancelled {
                    phase: "prefill",
                    completed_tokens: 0,
                });
            }
            return Err(NeuralError::Engine(err.to_string()));
        }
    };

    if cancel_signal.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: if first_out.generated_tokens == 0 {
                "prefill"
            } else {
                "decode"
            },
            completed_tokens: first_out.generated_tokens,
        });
    }
    let Some(&first_tok) = first_out.token_ids.first() else {
        return Ok(first_out);
    };
    let mut generated_ids = Vec::with_capacity(max_tokens);
    generated_ids.push(first_tok);
    if !on_token_step(first_tok, 1) || cancel_signal.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "decode",
            completed_tokens: 1,
        });
    }

    // Subsequent tokens `1..max_tokens`: check `cancel_signal.is_cancelled()` inside every step!
    let extra_stop_ids = collect_gemma4_extra_stop_ids(engine.tokenizer());
    let max_ctx = engine.max_context();
    let mut pos = first_out.prompt_tokens;
    let mut prev_tok = first_tok;
    let decode_start = Instant::now();
    let mut decode_steps = 0usize;

    while generated_ids.len() < max_tokens {
        if cancel_signal.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "decode",
                completed_tokens: generated_ids.len(),
            });
        }
        if pos >= max_ctx {
            break;
        }
        let next_tok = {
            let logits = engine
                .forward_logits(prev_tok, pos)
                .map_err(|e| NeuralError::Engine(e.to_string()))?;
            greedy_argmax_token(logits)
        };
        decode_steps += 1;
        pos += 1;

        if cancel_signal.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "decode",
                completed_tokens: generated_ids.len(),
            });
        }
        if engine.tokenizer().is_eog(next_tok) || extra_stop_ids.contains(&next_tok) {
            break;
        }
        generated_ids.push(next_tok);
        prev_tok = next_tok;
        if !on_token_step(next_tok, generated_ids.len()) || cancel_signal.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "decode",
                completed_tokens: generated_ids.len(),
            });
        }
    }

    let extra_decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
    let total_decode_ms = first_out.decode_ms + extra_decode_ms;
    let total_decode_tps = if decode_steps > 0 && total_decode_ms > 0.0 {
        (decode_steps as f64) / (total_decode_ms / 1000.0)
    } else {
        first_out.decode_tps
    };
    let mut decoded_bytes = Vec::with_capacity(generated_ids.len() * 4);
    for &tid in &generated_ids {
        engine
            .tokenizer()
            .decode_token_bytes(tid, false, &mut decoded_bytes);
    }
    let text = String::from_utf8_lossy(&decoded_bytes).into_owned();
    Ok(Gemma4GenerationOutput {
        generated_tokens: generated_ids.len(),
        text,
        token_ids: generated_ids,
        prompt_tokens: first_out.prompt_tokens,
        prefill_ms: first_out.prefill_ms,
        decode_ms: total_decode_ms,
        prefill_tps: first_out.prefill_tps,
        decode_tps: total_decode_tps,
        kv_prefix_reused_tokens: first_out.kv_prefix_reused_tokens,
        engine_kind: EngineKind::InProcessRust,
        cpu_isa: engine.cpu_isa(),
        kv_stats: engine.kv_stats(),
    })
}

/// Execute deterministic greedy Gemma 4 multimodal generation (`[Image] + [Text] + [Audio]`)
/// checking `cancel_signal` inside every single token generation step (`#5`).
fn run_gemma4_cancellable_multimodal_steps<C, F>(
    engine: &mut NativeGemma4Engine,
    input: &Gemma4MultimodalInput,
    max_tokens: usize,
    seed: u64,
    cancel_signal: &C,
    on_token_step: &mut F,
) -> Result<Gemma4GenerationOutput, NeuralError>
where
    C: CancelSignal,
    F: FnMut(u32, usize) -> bool,
{
    if cancel_signal.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "prefill",
            completed_tokens: 0,
        });
    }
    let first_budget = max_tokens.min(1);
    let first_out = engine
        .generate_multimodal_embeddings(input, first_budget, seed, true)
        .map_err(|e| NeuralError::Engine(e.to_string()))?;

    if cancel_signal.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: if first_out.generated_tokens == 0 {
                "prefill"
            } else {
                "decode"
            },
            completed_tokens: first_out.generated_tokens,
        });
    }
    let Some(&first_tok) = first_out.token_ids.first() else {
        return Ok(first_out);
    };
    if !on_token_step(first_tok, 1) || cancel_signal.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "decode",
            completed_tokens: 1,
        });
    }
    if max_tokens <= 1 {
        return Ok(first_out);
    }

    let extra_stop_ids = collect_gemma4_extra_stop_ids(engine.tokenizer());
    let max_ctx = engine.max_context();
    let mut generated_ids = Vec::with_capacity(max_tokens);
    generated_ids.push(first_tok);
    let mut pos = first_out.prompt_tokens;
    let mut prev_tok = first_tok;
    let decode_start = Instant::now();
    let mut decode_steps = 0usize;

    while generated_ids.len() < max_tokens {
        if cancel_signal.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "decode",
                completed_tokens: generated_ids.len(),
            });
        }
        if pos >= max_ctx {
            break;
        }
        let next_tok = {
            let logits = engine
                .forward_logits(prev_tok, pos)
                .map_err(|e| NeuralError::Engine(e.to_string()))?;
            greedy_argmax_token(logits)
        };
        decode_steps += 1;
        pos += 1;

        if cancel_signal.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "decode",
                completed_tokens: generated_ids.len(),
            });
        }
        if engine.tokenizer().is_eog(next_tok) || extra_stop_ids.contains(&next_tok) {
            break;
        }
        generated_ids.push(next_tok);
        prev_tok = next_tok;
        if !on_token_step(next_tok, generated_ids.len()) || cancel_signal.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "decode",
                completed_tokens: generated_ids.len(),
            });
        }
    }

    let extra_decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
    let total_decode_ms = first_out.decode_ms + extra_decode_ms;
    let total_decode_tps = if decode_steps > 0 && total_decode_ms > 0.0 {
        (decode_steps as f64) / (total_decode_ms / 1000.0)
    } else {
        first_out.decode_tps
    };
    let mut decoded_bytes = Vec::with_capacity(generated_ids.len() * 4);
    for &tid in &generated_ids {
        engine
            .tokenizer()
            .decode_token_bytes(tid, false, &mut decoded_bytes);
    }
    let text = String::from_utf8_lossy(&decoded_bytes).into_owned();
    Ok(Gemma4GenerationOutput {
        generated_tokens: generated_ids.len(),
        text,
        token_ids: generated_ids,
        prompt_tokens: first_out.prompt_tokens,
        prefill_ms: first_out.prefill_ms,
        decode_ms: total_decode_ms,
        prefill_tps: first_out.prefill_tps,
        decode_tps: total_decode_tps,
        kv_prefix_reused_tokens: 0,
        engine_kind: EngineKind::InProcessRust,
        cpu_isa: engine.cpu_isa(),
        kv_stats: engine.kv_stats(),
    })
}

fn open_regular_gguf_nofollow(path: &Path) -> Result<(File, u64), String> {
    #[cfg(not(unix))]
    {
        let sym_meta = fs::symlink_metadata(path)
            .map_err(|e| format!("failed to stat '{}': {e}", path.display()))?;
        if !sym_meta.file_type().is_file() {
            return Err(format!(
                "refusing non-regular or symlinked GGUF '{}'",
                path.display()
            ));
        }
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let file = opts
        .open(path)
        .map_err(|e| format!("failed to open '{}' with O_NOFOLLOW: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("failed to stat open fd for '{}': {e}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "refusing non-regular GGUF descriptor for '{}'",
            path.display()
        ));
    }
    Ok((file, meta.len()))
}

fn inspect_gguf_verified_file(file: &mut File) -> Result<GgufPreflight, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("failed to seek verified GGUF fd to start: {e}"))?;
    let mut reader = BufReader::with_capacity(64 * 1024, &mut *file);
    let preflight =
        inspect_gguf_reader(&mut reader).map_err(|e| format!("GGUF header parse failed: {e}"))?;
    drop(reader);
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("failed to rewind verified GGUF fd after preflight: {e}"))?;
    Ok(preflight)
}

fn load_gguf_from_immutable_arc(
    arc_bytes: &Arc<[u8]>,
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
) -> Result<GgufModelFile, String> {
    if let Some(exp_sz) = expected_size {
        if arc_bytes.len() as u64 != exp_sz {
            return Err(format!(
                "immutable GGUF buffer size mismatch: expected {exp_sz} bytes, got {} bytes",
                arc_bytes.len()
            ));
        }
    }
    if let Some(exp_sha) = expected_sha256 {
        let actual_sha = hex::encode(Sha256::digest(arc_bytes.as_ref()));
        if actual_sha != exp_sha {
            return Err(format!(
                "immutable GGUF buffer SHA-256 mismatch: expected {exp_sha}, got {actual_sha}"
            ));
        }
    }
    GgufModelFile::from_bytes(arc_bytes.as_ref().to_vec())
        .map_err(|e| format!("GGUF immutable buffer parse failed: {e}"))
}

/// Read an open `File` descriptor into an immutable `Arc<[u8]>` buffer (NEVER `mmap`ping
/// `/dev/fd/N` so post-hash same-inode disk writes cannot mutate loaded weights!), enforcing
/// exact `expected_size_bytes` (`take(expected_size_bytes + 1)`) and verifying `SHA-256`
/// directly over the immutable in-memory buffer itself.
fn load_gguf_immutable_from_file(
    file: &mut File,
    expected_size_bytes: u64,
    expected_sha256: Option<&str>,
) -> Result<(GgufModelFile, Arc<[u8]>, String), String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("failed to seek verified GGUF fd to 0: {e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("failed to stat verified GGUF fd: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("refusing non-regular GGUF file descriptor".to_string());
    }
    if meta.len() != expected_size_bytes {
        return Err(format!(
            "verified GGUF fd length changed: expected {expected_size_bytes} bytes, got {} bytes",
            meta.len()
        ));
    }
    let cap_usize = usize::try_from(expected_size_bytes).map_err(|_| {
        format!("GGUF size {expected_size_bytes} exceeds addressable memory on this target")
    })?;

    let mut bytes = Vec::with_capacity(cap_usize);
    file.by_ref()
        .take(expected_size_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed reading verified GGUF fd bytes: {e}"))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("failed rewinding verified GGUF fd: {e}"))?;
    if bytes.len() as u64 != expected_size_bytes {
        return Err(format!(
            "GGUF fd byte count mismatch: expected {expected_size_bytes} bytes, read {} bytes",
            bytes.len()
        ));
    }
    let actual_sha = hex::encode(Sha256::digest(&bytes));
    if let Some(exp_sha) = expected_sha256 {
        if actual_sha != exp_sha {
            return Err(format!(
                "GGUF post-open same-inode mutation or SHA-256 mismatch detected: expected {exp_sha}, got {actual_sha}"
            ));
        }
    }
    let arc_bytes: Arc<[u8]> = Arc::from(bytes);
    let gguf = GgufModelFile::from_bytes(arc_bytes.as_ref().to_vec())
        .map_err(|e| format!("GGUF fd parse failed: {e}"))?;
    Ok((gguf, arc_bytes, actual_sha))
}

fn split_prompt_prefill_prefixes(
    prompt: &str,
    min_prefix_offset: usize,
    target_chunk_bytes: usize,
) -> Vec<usize> {
    let chunk_step = target_chunk_bytes.max(32);
    if prompt.len() <= min_prefix_offset.saturating_add(chunk_step) {
        return Vec::new();
    }
    let mut ends = Vec::new();
    let mut next_target = min_prefix_offset.saturating_add(chunk_step);
    for (idx, ch) in prompt.char_indices() {
        let after = idx + ch.len_utf8();
        if after >= prompt.len() {
            break;
        }
        if after >= next_target {
            ends.push(after);
            next_target = after.saturating_add(chunk_step);
        }
    }
    ends
}

#[cfg(test)]
fn run_gemma3_cancellable_generation<C, F>(
    engine: &mut NativeGemma3Engine,
    prompt: &str,
    max_tokens: usize,
    cancel_token: &C,
    on_piece: &mut F,
) -> Result<(NativeStreamResult, usize), NeuralError>
where
    C: CancelSignal,
    F: FnMut(&str) -> bool,
{
    run_gemma3_cancellable_generation_with_optional_mask(
        engine,
        prompt,
        max_tokens,
        cancel_token,
        None,
        on_piece,
    )
}

fn run_gemma3_cancellable_generation_with_optional_mask<C, F>(
    engine: &mut NativeGemma3Engine,
    prompt: &str,
    max_tokens: usize,
    cancel_token: &C,
    grammar_mask: Option<&mut crate::engine::native_server::FunctionGemmaCallGrammarMask>,
    on_piece: &mut F,
) -> Result<(NativeStreamResult, usize), NeuralError>
where
    C: CancelSignal,
    F: FnMut(&str) -> bool,
{
    if cancel_token.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "prefill",
            completed_tokens: 0,
        });
    }
    const USER_TURN_MARKER: &str = "<start_of_turn>user\n";
    let min_offset = prompt
        .find(USER_TURN_MARKER)
        .map(|idx| idx + USER_TURN_MARKER.len())
        .unwrap_or(0);
    let chunk_ends = split_prompt_prefill_prefixes(prompt, min_offset, PREFILL_CANCEL_CHUNK_BYTES);

    let prefill_wall_start = Instant::now();
    let mut initial_reused: Option<usize> = None;
    for end_idx in &chunk_ends {
        if cancel_token.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        let (_chunk_res, reused) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            engine,
            &prompt[..*end_idx],
            0,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .map_err(|e| NeuralError::Engine(e.to_string()))?;
        if initial_reused.is_none() {
            initial_reused = Some(reused);
        }
        if cancel_token.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
    }

    let mut emitted_steps = 0usize;
    let mut cancelled_in_decode = false;
    let mut clean_text = String::new();
    let mut wrapped_on_piece = |piece: &str| -> bool {
        if cancel_token.is_cancelled() {
            cancelled_in_decode = true;
            return false;
        }
        emitted_steps += 1;
        let visible = piece
            .replace("<pad>", "")
            .replace("<bos>", "")
            .replace("<unk>", "");
        let keep_going = if visible.is_empty() {
            true
        } else {
            clean_text.push_str(&visible);
            on_piece(&visible)
        };
        if cancel_token.is_cancelled() {
            cancelled_in_decode = true;
            return false;
        }
        keep_going
    };

    let opts = crate::engine::NativeGenOptions {
        max_tokens,
        temperature: 0.0,
        top_k: 40,
        top_p: 0.95,
        seed: 42,
        include_special_tokens: true,
        stop_token_ids: Vec::new(),
    };
    let (mut final_res, final_reused) = if let Some(mask) = grammar_mask {
        if let Some(masked_res) = NativeCausalModel::generate_streaming_with_grammar_mask(
            engine,
            prompt,
            max_tokens,
            0.0,
            40,
            0.95,
            42,
            true,
            mask,
            &mut wrapped_on_piece,
        ) {
            let (mut stream_res, reused) =
                masked_res.map_err(|e| NeuralError::Engine(e.to_string()))?;
            stream_res.text = clean_text;
            stream_res.finish_reason = if cancelled_in_decode {
                "cancelled".to_string()
            } else {
                "stop".to_string()
            };
            (stream_res, reused)
        } else {
            let (gen_res, reused) = engine
                .generate_streaming_with_prefix_reuse(prompt, &opts, &mut wrapped_on_piece)
                .map_err(|e| NeuralError::Engine(e.to_string()))?;
            (
                NativeStreamResult {
                    text: clean_text,
                    token_ids: gen_res.token_ids,
                    prompt_tokens: gen_res.prompt_tokens,
                    prefill_ms: gen_res.prefill_ms,
                    decode_ms: gen_res.decode_ms,
                    prompt_tps: gen_res.prompt_tps,
                    decode_tps: gen_res.decode_tps,
                    finish_reason: if cancelled_in_decode {
                        "cancelled".to_string()
                    } else {
                        "stop".to_string()
                    },
                    kv_stats: gen_res.kv_stats,
                },
                reused,
            )
        }
    } else {
        let (gen_res, reused) = engine
            .generate_streaming_with_prefix_reuse(prompt, &opts, &mut wrapped_on_piece)
            .map_err(|e| NeuralError::Engine(e.to_string()))?;
        (
            NativeStreamResult {
                text: clean_text,
                token_ids: gen_res.token_ids,
                prompt_tokens: gen_res.prompt_tokens,
                prefill_ms: gen_res.prefill_ms,
                decode_ms: gen_res.decode_ms,
                prompt_tps: gen_res.prompt_tps,
                decode_tps: gen_res.decode_tps,
                finish_reason: if cancelled_in_decode {
                    "cancelled".to_string()
                } else {
                    "stop".to_string()
                },
                kv_stats: gen_res.kv_stats,
            },
            reused,
        )
    };

    if cancelled_in_decode || cancel_token.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "decode",
            completed_tokens: emitted_steps.min(final_res.token_ids.len()),
        });
    }

    if !chunk_ends.is_empty() {
        let total_prefill_ms =
            (prefill_wall_start.elapsed().as_secs_f64() * 1000.0) - final_res.decode_ms;
        if total_prefill_ms > final_res.prefill_ms {
            final_res.prefill_ms = total_prefill_ms;
        }
    }
    Ok((final_res, initial_reused.unwrap_or(final_reused)))
}

fn force_eog_on_cancel(engine_eos_id: u32, logits: &mut [f32]) {
    for v in logits.iter_mut() {
        *v = f32::NEG_INFINITY;
    }
    let idx = (engine_eos_id as usize).min(logits.len().saturating_sub(1));
    if let Some(slot) = logits.get_mut(idx) {
        *slot = 0.0;
    }
}

#[allow(clippy::too_many_arguments)]
fn run_lfm3_json_generation<C, F>(
    engine: &mut NativeLfm3Engine,
    prompt: &str,
    max_tokens: usize,
    temperature: f32,
    seed: u64,
    cancel_token: &C,
    grammar_mask: &mut MicroAppGrammarMask,
    on_token: &mut F,
) -> Result<(NativeStreamResult, usize), NeuralError>
where
    C: CancelSignal,
    F: FnMut(&str),
{
    if cancel_token.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "prefill",
            completed_tokens: 0,
        });
    }
    const LFM3_USER_MARKER: &str = "<|im_start|>user\n";
    let min_offset = prompt
        .find(LFM3_USER_MARKER)
        .map(|idx| idx + LFM3_USER_MARKER.len())
        .unwrap_or(0);
    let chunk_ends = split_prompt_prefill_prefixes(prompt, min_offset, PREFILL_CANCEL_CHUNK_BYTES);
    let mut initial_reused: Option<usize> = None;
    for end_idx in &chunk_ends {
        if cancel_token.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        let (_chunk_res, reused) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            engine,
            &prompt[..*end_idx],
            0,
            temperature,
            40,
            0.95,
            seed,
            &mut |_| true,
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B prefill failed: {e}")))?;
        if initial_reused.is_none() {
            initial_reused = Some(reused);
        }
        if cancel_token.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
    }

    let eos_id = engine.tokenizer().eos_id;
    let mut accumulated = String::new();
    let mut extra_after_complete = 0usize;
    let mut emitted_pieces = 0usize;
    let cancelled_in_decode = AtomicBool::new(false);
    let on_piece = |piece: &str| -> bool {
        if cancel_token.is_cancelled() {
            cancelled_in_decode.store(true, Ordering::Release);
            return false;
        }
        emitted_pieces += 1;
        on_token(piece);
        if cancel_token.is_cancelled() {
            cancelled_in_decode.store(true, Ordering::Release);
            return false;
        }
        accumulated.push_str(piece);
        if has_complete_json_object(&accumulated) {
            extra_after_complete += 1;
            return extra_after_complete < 4;
        }
        true
    };
    let (res, final_reused) = engine
        .generate_streaming_with_prefix_reuse_and_logit_mask(
            prompt,
            max_tokens,
            temperature,
            40,
            0.95,
            seed,
            on_piece,
            |logits, last_sampled| {
                if cancel_token.is_cancelled() {
                    cancelled_in_decode.store(true, Ordering::Release);
                    force_eog_on_cancel(eos_id, logits);
                } else {
                    grammar_mask.apply_logits(logits, last_sampled);
                }
            },
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B generation failed: {e}")))?;

    if cancelled_in_decode.load(Ordering::Acquire) || cancel_token.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "decode",
            completed_tokens: emitted_pieces.min(res.token_ids.len()),
        });
    }
    Ok((res, initial_reused.unwrap_or(final_reused)))
}

fn run_lfm3_coder_generation<C: CancelSignal>(
    engine: &mut NativeLfm3Engine,
    prompt: &str,
    max_tokens: usize,
    cancel_token: &C,
) -> Result<(NativeStreamResult, usize), NeuralError> {
    if cancel_token.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "prefill",
            completed_tokens: 0,
        });
    }
    const LFM3_USER_MARKER: &str = "<|im_start|>user\n";
    let min_offset = prompt
        .find(LFM3_USER_MARKER)
        .map(|idx| idx + LFM3_USER_MARKER.len())
        .unwrap_or(0);
    let chunk_ends = split_prompt_prefill_prefixes(prompt, min_offset, PREFILL_CANCEL_CHUNK_BYTES);
    let mut initial_reused: Option<usize> = None;
    for end_idx in &chunk_ends {
        if cancel_token.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
        let (_chunk_res, reused) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            engine,
            &prompt[..*end_idx],
            0,
            0.0,
            1,
            1.0,
            42,
            &mut |_| true,
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B coder prefill failed: {e}")))?;
        if initial_reused.is_none() {
            initial_reused = Some(reused);
        }
        if cancel_token.is_cancelled() {
            return Err(NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0,
            });
        }
    }

    let eos_id = engine.tokenizer().eos_id;
    let mut accumulated = String::new();
    let mut emitted_pieces = 0usize;
    let cancelled_in_decode = AtomicBool::new(false);
    let on_piece = |piece: &str| -> bool {
        if cancel_token.is_cancelled() {
            cancelled_in_decode.store(true, Ordering::Release);
            return false;
        }
        emitted_pieces += 1;
        accumulated.push_str(piece);
        if accumulated.contains("<|im_end|>") || accumulated.contains("<|endoftext|>") {
            return false;
        }
        !has_complete_coder_json_object(&accumulated)
    };
    let (res, final_reused) = engine
        .generate_streaming_with_prefix_reuse_and_logit_mask(
            prompt,
            max_tokens,
            0.0,
            1,
            1.0,
            42,
            on_piece,
            |logits, _last_sampled| {
                if cancel_token.is_cancelled() {
                    cancelled_in_decode.store(true, Ordering::Release);
                    force_eog_on_cancel(eos_id, logits);
                }
            },
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B coder generation failed: {e}")))?;

    if cancelled_in_decode.load(Ordering::Acquire) || cancel_token.is_cancelled() {
        return Err(NeuralError::Cancelled {
            phase: "decode",
            completed_tokens: emitted_pieces.min(res.token_ids.len()),
        });
    }
    Ok((res, initial_reused.unwrap_or(final_reused)))
}

fn has_complete_json_object(raw: &str) -> bool {
    extract_first_json_object(raw).is_some()
}

fn strip_think_blocks_for_early_stop(raw: &str) -> Option<&str> {
    let mut rest = raw.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("<think>") {
            let close = after.find("</think>")?;
            rest = after[close + "</think>".len()..].trim_start();
            continue;
        }
        if let Some(after) = rest.strip_prefix("<|think|>") {
            let close = after.find("</|think|>")?;
            rest = after[close + "</|think|>".len()..].trim_start();
            continue;
        }
        break;
    }
    Some(rest)
}

fn has_complete_coder_json_object(raw: &str) -> bool {
    let Some(region) = strip_think_blocks_for_early_stop(raw) else {
        return false;
    };
    let bytes = region.as_bytes();
    let mut search_from = 0usize;
    while let Some(rel_start) = region[search_from..].find('{') {
        let start = search_from + rel_start;
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        let mut i = start;
        while i < bytes.len() {
            let b = bytes[i];
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let candidate = &region[start..=i];
                        if serde_json::from_str::<Value>(candidate).is_ok_and(|v| v.is_object()) {
                            return true;
                        }
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        search_from = start + 1;
    }
    false
}

fn parse_and_normalize_bundle(
    raw: &str,
    existing_bundle: Option<&MicroAppBundle>,
    model_id: &str,
    privacy_mode: PrivacyMode,
) -> Result<MicroAppBundle, String> {
    let extracted = extract_first_json_object(raw)
        .ok_or_else(|| "no complete top-level JSON object found in model output".to_string())?;
    let raw_val: Value =
        serde_json::from_str(extracted).map_err(|e| format!("JSON syntax parse failed: {e}"))?;
    let normalized = normalize_lfm3_bundle_json(&raw_val, model_id, existing_bundle);
    let bundle: MicroAppBundle = serde_json::from_value(normalized)
        .map_err(|e| format!("MicroAppBundle schema decode failed: {e}"))?;
    validate_micro_app_bundle(&bundle, privacy_mode).map_err(|e| e.to_string())?;
    Ok(bundle)
}

fn transcript_has_lan_intent(transcript: &str) -> bool {
    let lower = transcript.to_ascii_lowercase();
    [
        "http://",
        "https://",
        "pair",
        "lan",
        "tailscale",
        ".ts.net",
        "desktop",
        "connect to my",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn fill_contextual_app_id(
    cmd: &mut RoutedVoiceCommand,
    active_app_id: Option<&str>,
    installed_app_ids: &[String],
) {
    let needs_app_id = matches!(
        cmd.tool,
        MobileToolName::EditMicroApp
            | MobileToolName::EditMicroAppDirect
            | MobileToolName::RunMicroAppAction
            | MobileToolName::RollbackMicroApp
    );
    if !needs_app_id {
        return;
    }
    let fallback_id = active_app_id
        .map(str::to_string)
        .or_else(|| installed_app_ids.first().cloned());
    if let (Some(obj), Some(app_id)) = (cmd.arguments.as_object_mut(), fallback_id) {
        let missing = obj
            .get("app_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_none_or(str::is_empty);
        if missing {
            obj.insert("app_id".to_string(), Value::String(app_id));
        }
    }
}

fn deterministic_route_fallback(
    transcript: &str,
    active_app_id: Option<&str>,
    installed_app_ids: &[String],
    reason: String,
) -> NeuralRouteOutcome {
    let command =
        route_voice_intent_deterministic_with_active(transcript, active_app_id, installed_app_ids);
    let telemetry = NeuralTelemetry::deterministic_fallback("deterministic-local-router", reason);
    NeuralRouteOutcome {
        command,
        substrate_command: None,
        chained_calls: Vec::new(),
        abstained_reason: None,
        raw_output: None,
        telemetry,
    }
}

/// Returns `true` when compiled for or running inside an iOS Simulator process.
pub fn is_runtime_ios_simulator() -> bool {
    #[cfg(all(target_os = "ios", target_abi = "sim"))]
    {
        true
    }
    #[cfg(not(all(target_os = "ios", target_abi = "sim")))]
    {
        #[cfg(target_os = "ios")]
        {
            std::env::var_os("SIMULATOR_DEVICE_NAME").is_some()
                || std::env::var_os("SIMULATOR_UDID").is_some()
        }
        #[cfg(not(target_os = "ios"))]
        {
            false
        }
    }
}

/// Read the current process peak resident set size (`VmHWM` on Linux/Android or `ru_maxrss` on Apple) in MiB.
pub fn read_process_peak_rss_mb() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        if let Ok(status) = fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("VmHWM:") {
                    if let Some(kb_str) = rest.split_whitespace().next() {
                        if let Ok(kb) = kb_str.parse::<u64>() {
                            return Some(kb / 1024);
                        }
                    }
                }
            }
        }
        // SAFETY: `getrusage` with `RUSAGE_SELF` writes to an initialized `rusage` struct.
        unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            if libc::getrusage(libc::RUSAGE_SELF, &mut usage) == 0 && usage.ru_maxrss > 0 {
                // Linux/Android `ru_maxrss` is reported in KiB.
                return Some((usage.ru_maxrss as u64) / 1024);
            }
        }
        None
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        // SAFETY: `getrusage` with `RUSAGE_SELF` writes to an initialized `rusage` struct.
        unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            if libc::getrusage(libc::RUSAGE_SELF, &mut usage) == 0 && usage.ru_maxrss > 0 {
                // macOS/iOS `ru_maxrss` is reported in bytes.
                return Some((usage.ru_maxrss as u64) / (1024 * 1024));
            }
        }
        None
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios"
    )))]
    {
        None
    }
}

/// Read live OS available RAM in MiB (`/proc/meminfo` `MemAvailable` on Linux/Android,
/// or `os_proc_available_memory()` on physical iOS; returns `None` on iOS Simulator).
pub fn read_host_available_ram_mb() -> Option<u64> {
    if is_runtime_ios_simulator() {
        return None;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let content = fs::read_to_string("/proc/meminfo").ok()?;
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("MemAvailable:") {
                let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
                return Some(kb / 1024);
            }
        }
        None
    }
    #[cfg(target_os = "ios")]
    {
        crate::engine::ios_available_memory_mb()
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "ios")))]
    {
        None
    }
}

#[derive(Debug, Clone, Copy)]
enum BenchmarkModelKind {
    FunctionGemma270M,
    Lfm3_1Gb,
    Lfm3Slq,
    Bonsai27B,
    Inkling2Mini,
}

#[derive(Debug, Clone, Copy)]
struct BenchmarkModelSpec {
    kind: BenchmarkModelKind,
    model_id: &'static str,
    filename: &'static str,
    size_bytes: u64,
    sha256: &'static str,
    kv_precision: KvPrecision,
    kv_cache_dtype: KvCacheDtype,
    catalog_overhead_mb: u64,
    pinned_in_privacy: bool,
}

fn resolve_benchmark_model_spec(model_id: &str) -> Option<BenchmarkModelSpec> {
    let norm = model_id.trim().to_ascii_lowercase();
    match norm.as_str() {
        "functiongemma-270m-it" | "functiongemma-270m" | "functiongemma-270m-it-ud-q6_k_xl" => {
            Some(BenchmarkModelSpec {
                kind: BenchmarkModelKind::FunctionGemma270M,
                model_id: TIER1_ROUTER_MODEL_ID,
                filename: ROUTER_GGUF_FILENAME,
                size_bytes: 286_162_144,
                sha256: "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
                kv_precision: KvPrecision::Q8_0,
                kv_cache_dtype: KvCacheDtype::Q8_0,
                catalog_overhead_mb: 203,
                pinned_in_privacy: true,
            })
        }
        "lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-iq4_xs_rco" | "lfm3-1.7b-gsq-1gb-iq4_xs_rco" => {
            Some(BenchmarkModelSpec {
                kind: BenchmarkModelKind::Lfm3_1Gb,
                model_id: TIER2_BUILDER_MODEL_ID,
                filename: BUILDER_1GB_GGUF_FILENAME,
                size_bytes: 999_984_736,
                sha256: "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
                kv_precision: KvPrecision::GsqQ4_0,
                kv_cache_dtype: KvCacheDtype::Q4_0,
                catalog_overhead_mb: 296,
                pinned_in_privacy: true,
            })
        }
        "lfm3-1.7b-gsq-slq" | "lfm3-1.7b-q6_k_slq" | "lfm3-1.7b-gsq-q6_k_slq" => {
            Some(BenchmarkModelSpec {
                kind: BenchmarkModelKind::Lfm3Slq,
                model_id: TIER2_SLQ_BUILDER_MODEL_ID,
                filename: BUILDER_SLQ_GGUF_FILENAME,
                size_bytes: 1_587_721_664,
                sha256: "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
                kv_precision: KvPrecision::GsqQ4_0,
                kv_cache_dtype: KvCacheDtype::Q4_0,
                catalog_overhead_mb: 305,
                pinned_in_privacy: true,
            })
        }
        "ternary-bonsai-2.5-27b-ptq1" | "ternary-bonsai-2.5-27b-ptq1_0" | "bonsai-27b" => {
            Some(BenchmarkModelSpec {
                kind: BenchmarkModelKind::Bonsai27B,
                model_id: BONSAI_27B_MODEL_ID,
                filename: BONSAI_27B_GGUF_FILENAME,
                size_bytes: BONSAI_27B_SIZE_BYTES,
                sha256: "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
                kv_precision: KvPrecision::RotatedQ4_0,
                kv_cache_dtype: KvCacheDtype::Q4_0,
                catalog_overhead_mb: 483,
                pinned_in_privacy: true,
            })
        }
        "inkling-2-mini-gsq-rco-q2k-xl" | "inkling-2-mini-gsq-rco-q2_k_xl" | "inkling-2-mini" => {
            Some(BenchmarkModelSpec {
                kind: BenchmarkModelKind::Inkling2Mini,
                model_id: INKLING_2_MINI_MODEL_ID,
                filename: INKLING_2_MINI_GGUF_FILENAME,
                size_bytes: INKLING_2_MINI_SIZE_BYTES,
                sha256: INKLING_2_MINI_SHA256,
                kv_precision: KvPrecision::RotatedQ4_0,
                kv_cache_dtype: KvCacheDtype::Q4_0,
                catalog_overhead_mb: 661,
                pinned_in_privacy: false,
            })
        }
        _ => None,
    }
}

/// Return the canonical ordered list of all 5 local & remote-feasibility model IDs.
pub const BENCHMARK_CATALOG_MODEL_IDS: &[&str] = &[
    TIER1_ROUTER_MODEL_ID,
    TIER2_BUILDER_MODEL_ID,
    TIER2_SLQ_BUILDER_MODEL_ID,
    BONSAI_27B_MODEL_ID,
    INKLING_2_MINI_MODEL_ID,
];

const fn kv_cache_dtype_for_precision(precision: KvPrecision) -> KvCacheDtype {
    match precision {
        KvPrecision::F32 | KvPrecision::F16 => KvCacheDtype::F16,
        KvPrecision::Q8_0 => KvCacheDtype::Q8_0,
        KvPrecision::GsqQ4_0
        | KvPrecision::RotatedQ4_0
        | KvPrecision::RotatedQ4K2V
        | KvPrecision::TurboQuantK3V2
        | KvPrecision::RotatedQ2_0 => KvCacheDtype::Q4_0,
    }
}

const fn resolve_effective_benchmark_kv_precision(
    spec: &BenchmarkModelSpec,
    kv_precision_override: Option<KvPrecision>,
) -> KvPrecision {
    match (spec.kind, kv_precision_override) {
        (_, Some(override_kv)) => override_kv,
        (BenchmarkModelKind::Lfm3_1Gb | BenchmarkModelKind::Lfm3Slq, None) => {
            sanitize_lfm3_auto_kv_precision(spec.kv_precision)
        }
        (_, None) => spec.kv_precision,
    }
}

/// Evaluate whether `model_id` fits within device memory/Jetsam/LMK headroom.
///
/// - When `model_path` points to an existing GGUF file, inspects the header via
///   [`crate::engine::inspect_gguf_file`] and computes `estimate_memory_budget(...)`.
/// - When `model_path` is absent (pre-download catalog preflight), uses exact pinned
///   byte size plus KV/scratch/safety reserve lower bounds.
/// - **CRITICAL**: Strictly gates iOS Jetsam feasibility on `platform != "ios_simulator"`.
///   An `ios_simulator` target ALWAYS returns [`ModelFeasibilityStatus::Unsupported`]
///   because simulator processes report host macOS RAM and lack physical iPhone Jetsam limits.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_model_feasibility(
    model_id: &str,
    model_path: Option<&Path>,
    device_model: &str,
    platform: &str,
    total_ram_mb: u64,
    available_ram_mb: Option<u64>,
    jetsam_available_ram_mb: Option<u64>,
    context_len: usize,
) -> ModelFeasibilityReport {
    evaluate_model_feasibility_with_kv(
        model_id,
        model_path,
        device_model,
        platform,
        total_ram_mb,
        available_ram_mb,
        jetsam_available_ram_mb,
        context_len,
        None,
    )
}

/// Variant of [`evaluate_model_feasibility`] accepting an explicit `kv_precision_override`
/// so callers can preflight `GsqQ4_0` vs `TurboQuantK3V2` vs `RotatedQ4_0` on LFM3.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_model_feasibility_with_kv(
    model_id: &str,
    model_path: Option<&Path>,
    device_model: &str,
    platform: &str,
    total_ram_mb: u64,
    available_ram_mb: Option<u64>,
    jetsam_available_ram_mb: Option<u64>,
    context_len: usize,
    kv_precision_override: Option<KvPrecision>,
) -> ModelFeasibilityReport {
    let Some(spec) = resolve_benchmark_model_spec(model_id) else {
        return ModelFeasibilityReport {
            model_id: model_id.to_string(),
            size_bytes: 0,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelFeasibilityStatus::Unsupported,
            fits: false,
            required_ram_mb: None,
            available_ram_mb,
            total_ram_mb,
            gguf_inspected: false,
            kv_precision: "none".to_string(),
            refusal_reason: Some(format!(
                "unrecognized mobile benchmark model_id '{model_id}'"
            )),
        };
    };

    let effective_kv = resolve_effective_benchmark_kv_precision(&spec, kv_precision_override);
    let effective_kv_dtype = if kv_precision_override.is_some() {
        kv_cache_dtype_for_precision(effective_kv)
    } else {
        spec.kv_cache_dtype
    };
    let kv_label = format!("{effective_kv:?}");
    let normalized_platform = platform.trim().to_ascii_lowercase();

    // Critical simulator gate: never use host macOS RAM on `ios_simulator` to claim Jetsam fit.
    if normalized_platform == "ios_simulator"
        || (normalized_platform == "ios" && is_runtime_ios_simulator())
    {
        return ModelFeasibilityReport {
            model_id: spec.model_id.to_string(),
            size_bytes: spec.size_bytes,
            device_model: device_model.to_string(),
            platform: "ios_simulator".to_string(),
            status: ModelFeasibilityStatus::Unsupported,
            fits: false,
            required_ram_mb: None,
            available_ram_mb: None,
            total_ram_mb: 0,
            gguf_inspected: false,
            kv_precision: kv_label,
            refusal_reason: Some(
                "iOS Simulator reports host macOS RAM and omits physical iPhone Jetsam ceilings; Jetsam feasibility is gated on platform != ios_simulator".to_string(),
            ),
        };
    }

    let effective_ctx = context_len.clamp(512, 32_768);
    let mut gguf_inspected = false;
    let required_ram_mb = if let Some(path) = model_path.filter(|p| p.exists()) {
        match inspect_gguf_file(path) {
            Ok(preflight) => {
                gguf_inspected = true;
                let budget = preflight.estimate_memory_budget(
                    effective_ctx,
                    effective_kv_dtype,
                    1,
                    false,
                    512,
                );
                budget.total_mib().saturating_add(MOBILE_SAFETY_RESERVE_MB)
            }
            Err(err) => {
                return ModelFeasibilityReport {
                    model_id: spec.model_id.to_string(),
                    size_bytes: spec.size_bytes,
                    device_model: device_model.to_string(),
                    platform: platform.to_string(),
                    status: ModelFeasibilityStatus::Unsupported,
                    fits: false,
                    required_ram_mb: None,
                    available_ram_mb: jetsam_available_ram_mb.or(available_ram_mb),
                    total_ram_mb,
                    gguf_inspected: false,
                    kv_precision: kv_label,
                    refusal_reason: Some(format!(
                        "GGUF preflight header inspection failed for {}: {err}",
                        spec.model_id
                    )),
                };
            }
        }
    } else {
        spec.size_bytes
            .div_ceil(1024 * 1024)
            .saturating_add(spec.catalog_overhead_mb)
    };

    if normalized_platform == "ios" {
        let Some(jetsam_mb) = jetsam_available_ram_mb.or(available_ram_mb) else {
            return ModelFeasibilityReport {
                model_id: spec.model_id.to_string(),
                size_bytes: spec.size_bytes,
                device_model: device_model.to_string(),
                platform: platform.to_string(),
                status: ModelFeasibilityStatus::Unsupported,
                fits: false,
                required_ram_mb: Some(required_ram_mb),
                available_ram_mb: None,
                total_ram_mb,
                gguf_inspected,
                kv_precision: kv_label,
                refusal_reason: Some(
                    "physical iOS Jetsam available RAM (os_proc_available_memory) was not supplied"
                        .to_string(),
                ),
            };
        };

        if required_ram_mb > jetsam_mb {
            return ModelFeasibilityReport {
                model_id: spec.model_id.to_string(),
                size_bytes: spec.size_bytes,
                device_model: device_model.to_string(),
                platform: platform.to_string(),
                status: ModelFeasibilityStatus::OomPreflightRefused,
                fits: false,
                required_ram_mb: Some(required_ram_mb),
                available_ram_mb: Some(jetsam_mb),
                total_ram_mb,
                gguf_inspected,
                kv_precision: kv_label,
                refusal_reason: Some(format!(
                    "iOS Jetsam preflight refused {}: required ~{required_ram_mb} MiB exceeds Jetsam available {jetsam_mb} MiB (device total {total_ram_mb} MiB)",
                    spec.model_id
                )),
            };
        }

        return ModelFeasibilityReport {
            model_id: spec.model_id.to_string(),
            size_bytes: spec.size_bytes,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelFeasibilityStatus::Fits,
            fits: true,
            required_ram_mb: Some(required_ram_mb),
            available_ram_mb: Some(jetsam_mb),
            total_ram_mb,
            gguf_inspected,
            kv_precision: kv_label,
            refusal_reason: None,
        };
    }

    let effective_avail_mb = available_ram_mb.or_else(|| {
        if total_ram_mb > 0 {
            Some((total_ram_mb * 55) / 100)
        } else {
            None
        }
    });
    let Some(avail_mb) = effective_avail_mb else {
        return ModelFeasibilityReport {
            model_id: spec.model_id.to_string(),
            size_bytes: spec.size_bytes,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelFeasibilityStatus::Unsupported,
            fits: false,
            required_ram_mb: Some(required_ram_mb),
            available_ram_mb: None,
            total_ram_mb,
            gguf_inspected,
            kv_precision: kv_label,
            refusal_reason: Some("device RAM headroom unknown".to_string()),
        };
    };

    if required_ram_mb > avail_mb || (total_ram_mb > 0 && required_ram_mb > total_ram_mb) {
        return ModelFeasibilityReport {
            model_id: spec.model_id.to_string(),
            size_bytes: spec.size_bytes,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelFeasibilityStatus::OomPreflightRefused,
            fits: false,
            required_ram_mb: Some(required_ram_mb),
            available_ram_mb: Some(avail_mb),
            total_ram_mb,
            gguf_inspected,
            kv_precision: kv_label,
            refusal_reason: Some(format!(
                "preflight refused {}: required ~{required_ram_mb} MiB exceeds available RAM {avail_mb} MiB (total RAM {total_ram_mb} MiB)",
                spec.model_id
            )),
        };
    }

    ModelFeasibilityReport {
        model_id: spec.model_id.to_string(),
        size_bytes: spec.size_bytes,
        device_model: device_model.to_string(),
        platform: platform.to_string(),
        status: ModelFeasibilityStatus::Fits,
        fits: true,
        required_ram_mb: Some(required_ram_mb),
        available_ram_mb: Some(avail_mb),
        total_ram_mb,
        gguf_inspected,
        kv_precision: kv_label,
        refusal_reason: None,
    }
}

/// Evaluate all 5 Selfware cohort models (`FunctionGemma-270M`, `LFM3-1.7B-IQ4_XS_RCO`,
/// `LFM3-1.7B-Q6_K_SLQ`, `Ternary-Bonsai-2.5-27B-PTQ1_0`, `Inkling-2-Mini-GSQ-RCO-Q2_K_XL`)
/// against a device profile or live `models_dir`.
pub fn evaluate_catalog_feasibility(
    models_dir: Option<&Path>,
    device_model: &str,
    platform: &str,
    total_ram_mb: u64,
    available_ram_mb: Option<u64>,
    jetsam_available_ram_mb: Option<u64>,
    context_len: usize,
) -> Vec<ModelFeasibilityReport> {
    BENCHMARK_CATALOG_MODEL_IDS
        .iter()
        .map(|&id| {
            let candidate_path = models_dir.and_then(|dir| {
                resolve_benchmark_model_spec(id).map(|spec| dir.join(spec.filename))
            });
            evaluate_model_feasibility(
                id,
                candidate_path.as_deref(),
                device_model,
                platform,
                total_ram_mb,
                available_ram_mb,
                jetsam_available_ram_mb,
                context_len,
            )
        })
        .collect()
}

fn open_and_verify_local_gguf_artifact_fd(
    spec: &BenchmarkModelSpec,
    path: &Path,
) -> Result<File, String> {
    if spec.pinned_in_privacy {
        open_and_verify_pinned_model_fd(spec.model_id, path)
            .map(|(file, _badge)| file)
            .map_err(|e| e.to_string())
    } else {
        open_and_verify_model_file_against_digest(
            spec.model_id,
            "GGUF",
            &format!("{:?}", spec.kv_precision),
            path,
            spec.sha256,
            spec.size_bytes,
        )
        .map(|(file, _badge)| file)
        .map_err(|e| e.to_string())
    }
}

/// Run an honest preflight + SHA-256 + on-device inference benchmark for any of the 5 models:
/// `FunctionGemma-270M`, `LFM3-1.7B-IQ4_XS_RCO`, `LFM3-1.7B-Q6_K_SLQ`,
/// `Ternary-Bonsai-2.5-27B-PTQ1_0`, and `Inkling-2-Mini-GSQ-RCO-Q2_K_XL`.
///
/// Guarantees:
/// - Refuses OOM/Jetsam/LMK mismatches before loading weights (`status = oom_preflight_refused`).
/// - Rejects `ios_simulator` Jetsam feasibility claims (`status = unsupported`).
/// - Whenever `status != Measured`, `prefill_tps` and `decode_tps` are strictly `None`.
/// - `cloud_egress_bytes` is strictly `0`.
#[allow(clippy::too_many_arguments)]
pub fn benchmark_local_model(
    model_id: &str,
    model_path: Option<&Path>,
    device_model: &str,
    platform: &str,
    total_ram_mb: u64,
    available_ram_mb: Option<u64>,
    jetsam_available_ram_mb: Option<u64>,
    context_len: usize,
    prompt: &str,
    max_tokens: usize,
    pre_energy: Option<EnergyThermalSnapshot>,
    post_energy: Option<EnergyThermalSnapshot>,
) -> ModelBenchmarkRecord {
    benchmark_local_model_with_kv(
        model_id,
        model_path,
        device_model,
        platform,
        total_ram_mb,
        available_ram_mb,
        jetsam_available_ram_mb,
        context_len,
        prompt,
        max_tokens,
        pre_energy,
        post_energy,
        None,
    )
}

/// Variant of [`benchmark_local_model`] accepting an explicit `kv_precision_override`
/// so callers can directly benchmark `GsqQ4_0` vs `TurboQuantK3V2` vs `RotatedQ4_0`
/// on LFM3 while keeping LFM3 auto/default paths strictly on GSQ 4-bit KV (`GsqQ4_0`)
/// and never falling back to slow `Q8_0`.
#[allow(clippy::too_many_arguments)]
pub fn benchmark_local_model_with_kv(
    model_id: &str,
    model_path: Option<&Path>,
    device_model: &str,
    platform: &str,
    total_ram_mb: u64,
    available_ram_mb: Option<u64>,
    jetsam_available_ram_mb: Option<u64>,
    context_len: usize,
    prompt: &str,
    max_tokens: usize,
    pre_energy: Option<EnergyThermalSnapshot>,
    post_energy: Option<EnergyThermalSnapshot>,
    kv_precision_override: Option<KvPrecision>,
) -> ModelBenchmarkRecord {
    let feasibility = evaluate_model_feasibility_with_kv(
        model_id,
        model_path,
        device_model,
        platform,
        total_ram_mb,
        available_ram_mb,
        jetsam_available_ram_mb,
        context_len,
        kv_precision_override,
    );
    let effective_pre = pre_energy.or_else(|| Some(EnergyThermalSnapshot::host_baseline(platform)));

    if feasibility.status != ModelFeasibilityStatus::Fits {
        let bench_status = match feasibility.status {
            ModelFeasibilityStatus::OomPreflightRefused => {
                ModelBenchmarkStatus::OomPreflightRefused
            }
            ModelFeasibilityStatus::Unsupported => ModelBenchmarkStatus::Unsupported,
            ModelFeasibilityStatus::Fits => unreachable!(),
        };
        return ModelBenchmarkRecord {
            model_id: feasibility.model_id,
            size_bytes: feasibility.size_bytes,
            device_model: feasibility.device_model,
            platform: feasibility.platform,
            status: bench_status,
            prefill_tps: None,
            decode_tps: None,
            peak_rss_mb: read_process_peak_rss_mb(),
            pre_energy: effective_pre,
            post_energy,
            cloud_egress_bytes: 0,
            refusal_reason: feasibility.refusal_reason,
            required_ram_mb: feasibility.required_ram_mb,
            available_ram_mb: feasibility.available_ram_mb,
            compute_backend: None,
            kv_precision: Some(feasibility.kv_precision),
        }
        .sanitized();
    }

    let Some(spec) = resolve_benchmark_model_spec(model_id) else {
        return ModelBenchmarkRecord {
            model_id: model_id.to_string(),
            size_bytes: 0,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelBenchmarkStatus::Unsupported,
            prefill_tps: None,
            decode_tps: None,
            peak_rss_mb: read_process_peak_rss_mb(),
            pre_energy: effective_pre,
            post_energy,
            cloud_egress_bytes: 0,
            refusal_reason: Some(format!("unknown model_id '{model_id}'")),
            required_ram_mb: feasibility.required_ram_mb,
            available_ram_mb: feasibility.available_ram_mb,
            compute_backend: None,
            kv_precision: None,
        }
        .sanitized();
    };

    let effective_kv = resolve_effective_benchmark_kv_precision(&spec, kv_precision_override);

    let Some(path) = model_path.filter(|p| p.exists()) else {
        return ModelBenchmarkRecord {
            model_id: spec.model_id.to_string(),
            size_bytes: spec.size_bytes,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelBenchmarkStatus::Unsupported,
            prefill_tps: None,
            decode_tps: None,
            peak_rss_mb: read_process_peak_rss_mb(),
            pre_energy: effective_pre,
            post_energy,
            cloud_egress_bytes: 0,
            refusal_reason: Some(format!(
                "GGUF file '{}' is not present on disk for live execution",
                spec.filename
            )),
            required_ram_mb: feasibility.required_ram_mb,
            available_ram_mb: feasibility.available_ram_mb,
            compute_backend: None,
            kv_precision: Some(format!("{effective_kv:?}")),
        }
        .sanitized();
    };

    let mut verified_file = match open_and_verify_local_gguf_artifact_fd(&spec, path) {
        Ok(file) => file,
        Err(err) => {
            return ModelBenchmarkRecord {
                model_id: spec.model_id.to_string(),
                size_bytes: spec.size_bytes,
                device_model: device_model.to_string(),
                platform: platform.to_string(),
                status: ModelBenchmarkStatus::Unsupported,
                prefill_tps: None,
                decode_tps: None,
                peak_rss_mb: read_process_peak_rss_mb(),
                pre_energy: effective_pre,
                post_energy,
                cloud_egress_bytes: 0,
                refusal_reason: Some(format!("model verification failed: {err}")),
                required_ram_mb: feasibility.required_ram_mb,
                available_ram_mb: feasibility.available_ram_mb,
                compute_backend: None,
                kv_precision: Some(format!("{effective_kv:?}")),
            }
            .sanitized();
        }
    };

    let ctx = context_len.clamp(512, 32_768);
    let gen_tokens = max_tokens.clamp(1, 256);
    let user_prompt = if prompt.trim().is_empty() {
        "Respond briefly with two words: Local ready."
    } else {
        prompt.trim()
    };
    let messages = vec![NativeChatMessage::new("user", user_prompt)];

    let exec_res: Result<(f64, f64, String, String), String> =
        load_gguf_immutable_from_file(&mut verified_file, spec.size_bytes, Some(spec.sha256))
            .map(|(gguf, _, _)| gguf)
            .and_then(|gguf| match spec.kind {
                BenchmarkModelKind::FunctionGemma270M => {
                    NativeGemma3Engine::from_gguf_with_kv(gguf, ctx, Some(effective_kv))
                        .map_err(|e| format!("FunctionGemma load failed: {e}"))
                        .and_then(|mut engine| {
                            let formatted = format_chat_prompt_for_arch("gemma3", &messages, None);
                            let res = NativeCausalModel::generate_streaming(
                                &mut engine,
                                &formatted,
                                gen_tokens,
                                0.0,
                                40,
                                0.95,
                                42,
                                &mut |_| true,
                            )
                            .map_err(|e| format!("FunctionGemma inference failed: {e}"))?;
                            Ok((
                                res.prompt_tps,
                                res.decode_tps,
                                engine.compute_backend().as_str().to_string(),
                                format!("{:?}", engine.kv_stats().precision),
                            ))
                        })
                }
                BenchmarkModelKind::Lfm3_1Gb | BenchmarkModelKind::Lfm3Slq => {
                    NativeLfm3Engine::from_gguf_with_kv(
                        gguf,
                        ctx,
                        Some(effective_kv),
                        spec.model_id.to_string(),
                    )
                    .map_err(|e| format!("LFM3 load failed: {e}"))
                    .and_then(|mut engine| {
                        let formatted = format_chat_prompt_for_arch("lfm3", &messages, None);
                        let res = NativeCausalModel::generate_streaming(
                            &mut engine,
                            &formatted,
                            gen_tokens,
                            0.0,
                            40,
                            0.95,
                            42,
                            &mut |_| true,
                        )
                        .map_err(|e| format!("LFM3 inference failed: {e}"))?;
                        Ok((
                            res.prompt_tps,
                            res.decode_tps,
                            NativeCausalModel::compute_backend(&engine)
                                .as_str()
                                .to_string(),
                            format!("{:?}", NativeCausalModel::kv_stats(&engine).precision),
                        ))
                    })
                }
                BenchmarkModelKind::Bonsai27B => {
                    NativeBonsaiEngine::from_gguf_with_kv(gguf, ctx, Some(effective_kv))
                        .map_err(|e| format!("Ternary-Bonsai load failed: {e}"))
                        .and_then(|mut engine| {
                            let formatted = format_chat_prompt_for_arch("qwen35", &messages, None);
                            let res = NativeCausalModel::generate_streaming(
                                &mut engine,
                                &formatted,
                                gen_tokens,
                                0.0,
                                40,
                                0.95,
                                42,
                                &mut |_| true,
                            )
                            .map_err(|e| format!("Ternary-Bonsai inference failed: {e}"))?;
                            Ok((
                                res.prompt_tps,
                                res.decode_tps,
                                NativeCausalModel::compute_backend(&engine)
                                    .as_str()
                                    .to_string(),
                                format!("{:?}", NativeCausalModel::kv_stats(&engine).precision),
                            ))
                        })
                }
                BenchmarkModelKind::Inkling2Mini => NativeInkling2Engine::from_gguf_with_kv(
                    gguf,
                    ctx,
                    Some(effective_kv),
                    spec.model_id.to_string(),
                )
                .map_err(|e| format!("Inkling-2-Mini load failed: {e}"))
                .and_then(|mut engine| {
                    let formatted = NativeCausalModel::format_chat_prompt(&engine, &messages, None);
                    let res = NativeCausalModel::generate_streaming(
                        &mut engine,
                        &formatted,
                        gen_tokens,
                        0.0,
                        40,
                        0.95,
                        42,
                        &mut |_| true,
                    )
                    .map_err(|e| format!("Inkling-2-Mini inference failed: {e}"))?;
                    Ok((
                        res.prompt_tps,
                        res.decode_tps,
                        NativeCausalModel::compute_backend(&engine)
                            .as_str()
                            .to_string(),
                        format!("{:?}", NativeCausalModel::kv_stats(&engine).precision),
                    ))
                }),
            });

    let effective_post =
        post_energy.or_else(|| Some(EnergyThermalSnapshot::host_baseline(platform)));
    match exec_res {
        Ok((prefill_tps, decode_tps, backend_label, kv_used)) => ModelBenchmarkRecord {
            model_id: spec.model_id.to_string(),
            size_bytes: spec.size_bytes,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelBenchmarkStatus::Measured,
            prefill_tps: Some(prefill_tps),
            decode_tps: Some(decode_tps),
            peak_rss_mb: read_process_peak_rss_mb(),
            pre_energy: effective_pre,
            post_energy: effective_post,
            cloud_egress_bytes: 0,
            refusal_reason: None,
            required_ram_mb: feasibility.required_ram_mb,
            available_ram_mb: feasibility.available_ram_mb,
            compute_backend: Some(backend_label),
            kv_precision: Some(kv_used),
        }
        .sanitized(),
        Err(err) => ModelBenchmarkRecord {
            model_id: spec.model_id.to_string(),
            size_bytes: spec.size_bytes,
            device_model: device_model.to_string(),
            platform: platform.to_string(),
            status: ModelBenchmarkStatus::Unsupported,
            prefill_tps: None,
            decode_tps: None,
            peak_rss_mb: read_process_peak_rss_mb(),
            pre_energy: effective_pre,
            post_energy: effective_post,
            cloud_egress_bytes: 0,
            refusal_reason: Some(err),
            required_ram_mb: feasibility.required_ram_mb,
            available_ram_mb: feasibility.available_ram_mb,
            compute_backend: None,
            kv_precision: Some(feasibility.kv_precision),
        }
        .sanitized(),
    }
}

fn compact_raw_preview(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut truncated = false;
    for (count, ch) in raw.chars().enumerate() {
        if count >= max_chars {
            truncated = true;
            break;
        }
        match ch {
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    if truncated {
        out.push_str("...");
    }
    out
}

/// Build a small JSON summary of current neural runtime readiness for diagnostics.
pub fn neural_runtime_status_json(rt: &MobileNeuralRuntime) -> Value {
    json!({
        "residency_policy": rt.residency_policy(),
        "active_tier": rt.active_tier(),
        "neural_live_ready": rt.is_neural_live_ready(),
        "neural_live_readiness": rt.neural_live_readiness(),
        "router_fd_verified": rt.is_router_fd_verified(),
        "router_loaded": rt.is_router_loaded(),
        "router_available": rt.has_router(),
        "router_quant_format": rt.router_quant_format(),
        "router_prompt_mode": rt.router_prompt_mode(),
        "router_device_group_id": rt.router_device_group_id(),
        "builder_loaded": rt.is_builder_loaded(),
        "builder_available": rt.has_builder(),
        "builder_fd_verified": rt.is_builder_fd_verified(),
        "builder_model_id": rt.builder_model_id(),
        "builder_max_context": rt.builder_max_context(),
        "health_engine_loaded": rt.is_health_engine_loaded(),
        "health_engine_available": rt.has_health_engine(),
        "grammar_vocab_cached": rt.builder_grammar_vocab.is_some(),
        "last_grammar_stats": rt.last_grammar_stats(),
        "cumulative_grammar_stats": rt.cumulative_grammar_stats(),
        "router_kv_precision": format!("{ROUTER_KV_PRECISION:?}"),
        "kv_precision": canonical_kv_precision_label(rt.active_builder_kv_precision()),
        "applied_thermal_clamp": rt.applied_thermal_clamp(),
        "gpu_backgrounded": rt.is_backgrounded(),
        "cancelled": rt.is_cancelled(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice_router::parse_functiongemma_tool_call;

    #[test]
    fn apple_a15_functiongemma_missing_closing_brace_and_terminator_recovery() {
        let turn1 = "Become a private migraine tracker with severity slider and trigger log";

        // 1. Exact A15 drift case: valid `<escape>...<escape>` args with final `}` dropped before `<end_function_call>`.
        let missing_final_brace = "<start_function_call>call:create_micro_app{prompt:<escape>Become a private migraine tracker with severity slider and trigger log<escape><end_function_call>";
        let cmd1 = parse_functiongemma_tool_call(missing_final_brace, turn1).expect(
            "closed <escape> payload missing final '}' before <end_function_call> must parse",
        );
        assert_eq!(cmd1.tool, MobileToolName::CreateMicroApp);
        assert_eq!(cmd1.arguments["prompt"], turn1);
        assert_eq!(cmd1.routed_by, TIER1_ROUTER_MODEL_ID);
        assert!(cmd1.confidence < 0.97 && cmd1.confidence >= 0.90);

        // 2. Nested object missing outer `}` (observed when 270M emits nested `prompt:{...}` or `payload:{...}` under FP16 drift).
        let nested_missing_outer = "<start_function_call>call:run_micro_app_action{app_id:<escape>migraine_log<escape>,action_id:<escape>append_entry<escape>,payload:{severity:7,trigger:<escape>bright screens<escape>}<end_function_call>";
        let cmd2 = parse_functiongemma_tool_call(nested_missing_outer, "Log severity 7")
            .expect("nested payload missing outer '}' must parse");
        assert_eq!(cmd2.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(cmd2.arguments["app_id"], "migraine_log");
        assert_eq!(cmd2.arguments["action_id"], "append_entry");
        assert_eq!(cmd2.arguments["payload"]["severity"], 7);
        assert_eq!(cmd2.arguments["payload"]["trigger"], "bright screens");

        // 3. Nested object missing two trailing `}}` right before `<end_of_turn>`.
        let nested_missing_two = "<start_function_call>call:create_micro_app{prompt:{description:<escape>Become a private migraine tracker<escape>,type:<escape>private_app<escape><end_of_turn>";
        let cmd3 = parse_functiongemma_tool_call(nested_missing_two, turn1)
            .expect("depth-2 EOS-closed call must recover");
        assert_eq!(cmd3.tool, MobileToolName::CreateMicroApp);
        assert_eq!(
            cmd3.arguments["prompt"]["description"],
            "Become a private migraine tracker"
        );
        assert_eq!(cmd3.arguments["prompt"]["type"], "private_app");

        // 4. Zero-arg call terminated by `<end_of_turn>` instead of `<end_function_call>`.
        let eot_zero_arg = "<start_function_call>call:check_privacy_ledger<end_of_turn>";
        let cmd4 = parse_functiongemma_tool_call(eot_zero_arg, "Check privacy ledger")
            .expect("zero-arg call terminated by <end_of_turn> must parse");
        assert_eq!(cmd4.tool, MobileToolName::CheckPrivacyLedger);
        assert_eq!(cmd4.arguments, json!({}));

        // 5. Stray ':' right before '{' (e.g. `call:create_micro_app:{...}`).
        let stray_colon = "<start_function_call>call:create_micro_app:{prompt:<escape>Build a pomodoro timer<escape>}<end_function_call>";
        let cmd5 = parse_functiongemma_tool_call(stray_colon, "Build a pomodoro timer")
            .expect("stray ':' before '{' must parse");
        assert_eq!(cmd5.tool, MobileToolName::CreateMicroApp);
        assert_eq!(cmd5.arguments["prompt"], "Build a pomodoro timer");

        // 6. Missing opening '{' with unambiguous closed `<escape>` key-value payload.
        let braceless_escaped = "<start_function_call>call:create_micro_app prompt:<escape>Become a private migraine tracker<escape>}<end_function_call>";
        let cmd6 = parse_functiongemma_tool_call(braceless_escaped, turn1)
            .expect("braceless closed <escape> key-value call must parse");
        assert_eq!(cmd6.tool, MobileToolName::CreateMicroApp);
        assert_eq!(
            cmd6.arguments["prompt"],
            "Become a private migraine tracker"
        );
        assert!(cmd6.confidence < 0.97 && cmd6.confidence >= 0.90);

        // 7. Non-ASCII UTF-8 characters inside bare and JSON-escaped arguments must never panic.
        let utf8_call = "<start_function_call>call:edit_micro_app{app_id:<escape>migraine_log<escape>,instruction:\"Add café — 💊 tracker\"<end_of_turn>";
        let cmd7 = parse_functiongemma_tool_call(utf8_call, "Add café tracker")
            .expect("UTF-8 JSON string missing final '}' before <end_of_turn> must parse");
        assert_eq!(cmd7.tool, MobileToolName::EditMicroApp);
        assert_eq!(cmd7.arguments["instruction"], "Add café — 💊 tracker");

        // 8. Missing closing `<escape>` immediately before `,<ident>:<escape>...<escape>}`
        //    inside an otherwise properly closed `{...}` call (observed on Q4_0 v4.2).
        let missing_mid_escape = "<start_function_call>call:create_micro_app{prompt:<escape>Build an offline freelance client time tracker,suggested_id:<escape>client_hours_log<escape>}<end_function_call>";
        let cmd8 = parse_functiongemma_tool_call(
            missing_mid_escape,
            "Build an offline freelance client time tracker, billable hours, and CSV invoice log",
        )
        .expect("closed call missing single <escape> before ,suggested_id:<escape> must recover");
        assert_eq!(cmd8.tool, MobileToolName::CreateMicroApp);
        assert_eq!(
            cmd8.arguments["prompt"],
            "Build an offline freelance client time tracker"
        );
        assert_eq!(cmd8.arguments["suggested_id"], "client_hours_log");
    }

    #[test]
    fn functiongemma_parser_honestly_rejects_unclosed_escape_truncated_or_malicious_calls() {
        let reject_cases = [
            (
                "unclosed <escape> before '}'",
                "<start_function_call>call:create_micro_app{prompt:<escape>unclosed}<end_function_call>",
            ),
            (
                "unclosed <escape> without '}'",
                "<start_function_call>call:create_micro_app{prompt:<escape>unclosed<end_function_call>",
            ),
            (
                "unclosed JSON string",
                "<start_function_call>call:create_micro_app{prompt:\"unclosed<end_function_call>",
            ),
            (
                "empty unclosed '{'",
                "<start_function_call>call:create_micro_app{<end_function_call>",
            ),
            (
                "truncated right after colon",
                "<start_function_call>call:create_micro_app{prompt:<end_function_call>",
            ),
            (
                "empty value before comma",
                "<start_function_call>call:create_micro_app{prompt:,suggested_id:<escape>m<escape>}<end_function_call>",
            ),
            (
                "unregistered tool missing '}'",
                "<start_function_call>call:exec_shell{cmd:<escape>id<escape><end_function_call>",
            ),
            (
                "plain prose without <escape> or braces",
                "<start_function_call>call:create_micro_app I will help you build an app<end_function_call>",
            ),
            (
                "unclosed array inside unclosed object",
                "<start_function_call>call:run_micro_app_action{app_id:<escape>a<escape>,items:[1,2<end_function_call>",
            ),
            (
                "deeply unbalanced depth > 2",
                "<start_function_call>call:create_micro_app{a:{b:{c:<escape>x<escape><end_function_call>",
            ),
            (
                "braceless unclosed <escape>",
                "<start_function_call>call:create_micro_app prompt:<escape>unclosed<end_function_call>",
            ),
        ];

        for (label, raw) in reject_cases {
            assert!(
                parse_functiongemma_tool_call(raw, "test transcript").is_err(),
                "honest parser MUST reject case '{label}': {raw}"
            );
        }
    }

    #[test]
    fn router_budget_kv_precision_and_raw_preview_sanitization() {
        assert_eq!(ROUTER_KV_PRECISION, KvPrecision::Q8_0);
        const {
            assert!(ROUTER_MAX_TOKENS >= 128);
            assert!(ROUTER_MAX_TOKENS <= 512);
        }
        assert_eq!(
            compact_raw_preview("call:create_micro_app{\n\tprompt:\x07ok}", 240),
            "call:create_micro_app{  prompt:ok}"
        );
        let long_utf8 = "é".repeat(300);
        let preview = compact_raw_preview(&long_utf8, 24);
        assert!(preview.ends_with("..."));
        assert_eq!(preview.chars().count(), 27);
    }

    #[test]
    fn track4b_residency_hardening_boundaries_and_power_thermal_gates() {
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        // No router loaded -> evict_router_for_coder_swap returns false cleanly.
        assert!(!rt.evict_router_for_coder_swap());
        assert!(!rt.evict_builder_after_coder_swap());

        // < 1,750 MiB -> RouterOnly hard refusal (e.g. Galaxy Tab A9 Plus 1,075 MiB or boundary 1,749 MiB).
        let d_refuse = rt.classify_track4b_coder_residency(1_749, ThermalState::Nominal, 80, false);
        assert_eq!(d_refuse.tier, Track4bResidencyTier::RouterOnly);
        assert!(!d_refuse.allow_local_coder);
        assert!(!d_refuse.requires_router_eviction);
        assert_eq!(
            d_refuse.refusal_reason.as_deref(),
            Some("insufficient_ram_headroom")
        );

        // 1,750..=2,799 MiB -> SingleResidentSwap (covers iPad 9th 1,833 MiB, Pixel 8 2,531 MiB, iPad 10th 2,732 MiB).
        let d_swap_lo =
            rt.classify_track4b_coder_residency(1_750, ThermalState::Nominal, 80, false);
        assert_eq!(d_swap_lo.tier, Track4bResidencyTier::SingleResidentSwap);
        assert!(d_swap_lo.allow_local_coder);
        assert!(d_swap_lo.requires_router_eviction);
        assert_eq!(d_swap_lo.recommended_context_tokens, 2_048);
        assert_eq!(d_swap_lo.recommended_kv_precision, "TurboQuantK3V2");

        let d_swap_hi = rt.classify_track4b_coder_residency(2_799, ThermalState::Fair, 50, false);
        assert_eq!(d_swap_hi.tier, Track4bResidencyTier::SingleResidentSwap);
        assert!(d_swap_hi.allow_local_coder);
        assert!(d_swap_hi.requires_router_eviction);
        assert_eq!(d_swap_hi.recommended_context_tokens, 4_096);

        // >= 2,800 MiB & Nominal/Fair -> DualResident.
        let d_dual_edge =
            rt.classify_track4b_coder_residency(2_800, ThermalState::Nominal, 50, false);
        assert_eq!(d_dual_edge.tier, Track4bResidencyTier::DualResident);
        assert!(d_dual_edge.allow_local_coder);
        assert!(!d_dual_edge.requires_router_eviction);
        assert_eq!(d_dual_edge.recommended_context_tokens, 4_096);
        assert_eq!(d_dual_edge.recommended_kv_precision, "GsqQ4_0");

        let d_dual_flagship =
            rt.classify_track4b_coder_residency(4_800, ThermalState::Nominal, 90, false);
        assert_eq!(d_dual_flagship.tier, Track4bResidencyTier::DualResident);
        assert_eq!(d_dual_flagship.recommended_context_tokens, 16_384);

        // ThermalState::Serious with >= 2,800 MiB steps down to SingleResidentSwap.
        let d_serious =
            rt.classify_track4b_coder_residency(4_800, ThermalState::Serious, 90, false);
        assert_eq!(d_serious.tier, Track4bResidencyTier::SingleResidentSwap);
        assert!(d_serious.requires_router_eviction);

        // ThermalState::Critical -> hard refusal regardless of RAM or charging.
        let d_crit = rt.classify_track4b_coder_residency(8_000, ThermalState::Critical, 100, true);
        assert_eq!(d_crit.tier, Track4bResidencyTier::RouterOnly);
        assert!(!d_crit.allow_local_coder);
        assert_eq!(d_crit.refusal_reason.as_deref(), Some("thermal_critical"));

        // Unplugged battery < 15% -> hard refusal; plugged in at 10% -> permitted.
        let d_low_bat =
            rt.classify_track4b_coder_residency(4_800, ThermalState::Nominal, 14, false);
        assert_eq!(d_low_bat.tier, Track4bResidencyTier::RouterOnly);
        assert!(!d_low_bat.allow_local_coder);
        assert_eq!(
            d_low_bat.refusal_reason.as_deref(),
            Some("unplugged_low_battery")
        );

        let d_plugged = rt.classify_track4b_coder_residency(4_800, ThermalState::Nominal, 10, true);
        assert_eq!(d_plugged.tier, Track4bResidencyTier::DualResident);
        assert!(d_plugged.allow_local_coder);

        // Also verify load_models_from_dir enforces the tightened 2,800 MiB DualResident gate.
        let tmp = std::env::temp_dir().join(format!(
            "selfware_neural_track4b_gate_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let mut ledger = PrivacyLedger::default();
        let profile_2732 = MobileDeviceProfile {
            platform: crate::voice_router::MobilePlatform::Ios,
            total_ram_mb: 6_144,
            available_ram_mb: 2_732, // iPad 10th: previously DualResident under 2,200, now SingleResidentSwap!
            ram_measured: true,
            performance_cores: 2,
            efficiency_cores: 4,
            has_metal: true,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            low_power_mode: false,
            low_power_measured: true,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let rep_swap = rt
            .load_models_from_dir(&tmp, &mut ledger, &profile_2732)
            .expect("empty dir load at 2732 MiB");
        assert_eq!(
            rep_swap.residency_policy,
            ResidencyPolicy::SingleResidentSwap
        );

        let profile_2800 = MobileDeviceProfile {
            available_ram_mb: 2_800,
            ..profile_2732
        };
        let rep_dual = rt
            .load_models_from_dir(&tmp, &mut ledger, &profile_2800)
            .expect("empty dir load at 2800 MiB");
        assert_eq!(rep_dual.residency_policy, ResidencyPolicy::DualResident);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn coder_early_stop_and_builder_readiness_guards() {
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
        assert!(!rt.builder_is_ready());
        assert!(rt
            .load_lfm3_builder_from_path(
                Path::new("/nonexistent/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"),
                KvPrecision::TurboQuantK3V2,
            )
            .is_err());
        assert!(rt
            .generate_delegate_coder_patch_with_lfm3("sys", "user", 64)
            .is_err());

        // Unclosed think block must never trigger premature JSON stop.
        assert!(!has_complete_coder_json_object(
            "<|think|>Need to change {a} to {\"rel_path\":\"a.rs\"}"
        ));
        assert!(!has_complete_coder_json_object(
            "<think>Evaluating {\"x\":1}"
        ));
        // Closed think block + complete JSON object triggers stop.
        assert!(has_complete_coder_json_object(
            "<|think|>Line 2 needs +</|think|>\n{\"rel_path\":\"src/calc.rs\",\"start_line\":2,\"end_line\":2,\"expected_ctx_sha256\":\"a1b2c3d4\",\"replacement\":\"    a + b\"}"
        ));
        // Non-JSON Rust braces in prose do not trigger false stop until valid JSON object closes.
        assert!(!has_complete_coder_json_object("Replacing { a - b } with"));
        assert!(has_complete_coder_json_object(
            "Replacing { a - b }:\n{\"rel_path\":\"src/calc.rs\",\"start_line\":2,\"end_line\":2,\"expected_ctx_sha256\":\"a1b2c3d4\",\"replacement\":\"    a + b\"}"
        ));
    }

    #[test]
    fn lfm3_gsq_q4_0_defaults_and_functiongemma_q8_0_benchmark_specs() {
        let fg =
            resolve_benchmark_model_spec("functiongemma-270m-it").expect("FunctionGemma-270M spec");
        assert_eq!(fg.kv_precision, KvPrecision::Q8_0);
        assert_eq!(fg.kv_cache_dtype, KvCacheDtype::Q8_0);

        let lfm3_1gb =
            resolve_benchmark_model_spec("lfm3-1.7b-gsq-1gb").expect("LFM3-1.7B-GSQ-1GB spec");
        assert_eq!(lfm3_1gb.kv_precision, KvPrecision::GsqQ4_0);
        assert_eq!(lfm3_1gb.kv_cache_dtype, KvCacheDtype::Q4_0);

        let lfm3_slq =
            resolve_benchmark_model_spec("lfm3-1.7b-gsq-slq").expect("LFM3-1.7B-GSQ-SLQ spec");
        assert_eq!(lfm3_slq.kv_precision, KvPrecision::GsqQ4_0);
        assert_eq!(lfm3_slq.kv_cache_dtype, KvCacheDtype::Q4_0);

        // Feasibility reports propagate GSQ 4-bit KV for LFM3 and Q8_0 for FunctionGemma.
        let feas_lfm3 = evaluate_model_feasibility(
            "lfm3-1.7b-gsq-1gb",
            None,
            "Pixel 10 Pro",
            "android",
            12_288,
            Some(5_400),
            None,
            4_096,
        );
        assert!(feas_lfm3.fits);
        assert_eq!(feas_lfm3.kv_precision, "GsqQ4_0");

        let feas_fg = evaluate_model_feasibility(
            "functiongemma-270m-it",
            None,
            "Pixel 10 Pro",
            "android",
            12_288,
            Some(5_400),
            None,
            2_048,
        );
        assert!(feas_fg.fits);
        assert_eq!(feas_fg.kv_precision, "Q8_0");
    }

    #[test]
    fn mobile_kv_precision_label_and_parser_cover_gsq_and_turboquant() {
        assert_eq!(mobile_kv_precision_label(KvPrecision::GsqQ4_0), "gsq_q4_0");
        assert_eq!(
            mobile_kv_precision_label(KvPrecision::TurboQuantK3V2),
            "turboquant_k3v2"
        );
        assert_eq!(
            mobile_kv_precision_label(KvPrecision::RotatedQ4_0),
            "rotated_q4_0"
        );
        assert_eq!(mobile_kv_precision_label(KvPrecision::Q8_0), "q8_0");
        assert_eq!(mobile_kv_precision_label(KvPrecision::F16), "f16");
        assert_eq!(mobile_kv_precision_label(KvPrecision::F32), "f32");

        for raw in ["gsq", "gsq_q4_0", "gsq4", "GSQ_Q4_0", "  gsq4  ", "GsqQ4_0"] {
            assert_eq!(
                parse_mobile_kv_precision(raw),
                Some(KvPrecision::GsqQ4_0),
                "expected GsqQ4_0 for '{raw}'"
            );
        }
        for raw in ["turboquant_k3v2", "TurboQuantK3V2", "turboquant"] {
            assert_eq!(
                parse_mobile_kv_precision(raw),
                Some(KvPrecision::TurboQuantK3V2),
                "expected TurboQuantK3V2 for '{raw}'"
            );
        }
        for raw in ["rotated_q4_0", "RotatedQ4_0", "q4_0"] {
            assert_eq!(
                parse_mobile_kv_precision(raw),
                Some(KvPrecision::RotatedQ4_0),
                "expected RotatedQ4_0 for '{raw}'"
            );
        }
        assert_eq!(parse_mobile_kv_precision("q8_0"), Some(KvPrecision::Q8_0));
        assert_eq!(parse_mobile_kv_precision("not_a_kv_mode"), None);
    }

    #[test]
    fn active_builder_kv_precision_prevents_slow_q8_0_on_auto_path() {
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
        // Fresh runtime defaults LFM3 builder directly to GSQ 4-bit KV.
        assert_eq!(rt.active_builder_kv_precision(), KvPrecision::GsqQ4_0);

        // Guard prevents auto/default path from ever selecting slow Q8_0 / F16 / F32.
        rt.builder_kv_precision = KvPrecision::Q8_0;
        assert_eq!(rt.active_builder_kv_precision(), KvPrecision::GsqQ4_0);
        rt.builder_kv_precision = KvPrecision::F16;
        assert_eq!(rt.active_builder_kv_precision(), KvPrecision::GsqQ4_0);
        rt.builder_kv_precision = KvPrecision::F32;
        assert_eq!(rt.active_builder_kv_precision(), KvPrecision::GsqQ4_0);

        // Constrained RAM / Serious thermal sync picks TurboQuantK3V2 on auto path.
        let constrained = MobileDeviceProfile {
            platform: crate::voice_router::MobilePlatform::Android,
            total_ram_mb: 6_144,
            available_ram_mb: 2_200,
            ram_measured: true,
            performance_cores: 2,
            efficiency_cores: 6,
            has_metal: false,
            has_vulkan: true,
            thermal_state: ThermalState::Serious,
            thermal_measured: true,
            low_power_mode: false,
            low_power_measured: true,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        rt.sync_default_builder_kv_precision(&constrained);
        assert_eq!(
            rt.active_builder_kv_precision(),
            KvPrecision::TurboQuantK3V2
        );

        // Explicit override works cleanly and reverts cleanly on None.
        let label = rt.set_kv_precision_override(Some(KvPrecision::GsqQ4_0));
        assert_eq!(label, "GsqQ4_0");
        assert_eq!(rt.active_builder_kv_precision(), KvPrecision::GsqQ4_0);
        let reverted = rt.set_kv_precision_override(None);
        assert_eq!(reverted, "TurboQuantK3V2");
        assert_eq!(
            rt.active_builder_kv_precision(),
            KvPrecision::TurboQuantK3V2
        );
    }

    #[test]
    fn benchmark_local_model_with_kv_supports_explicit_kv_comparison() {
        // Default benchmark_local_model uses GsqQ4_0 for LFM3 (backwards-compatible signature).
        let default_rec = benchmark_local_model(
            "lfm3-1.7b-gsq-1gb",
            None,
            "Pixel 10 Pro",
            "android",
            12_288,
            Some(5_400),
            None,
            4_096,
            "Local ready.",
            16,
            None,
            None,
        );
        assert_eq!(default_rec.status, ModelBenchmarkStatus::Unsupported);
        assert_eq!(default_rec.kv_precision.as_deref(), Some("GsqQ4_0"));
        assert_eq!(default_rec.cloud_egress_bytes, 0);

        // Explicit KV overrides allow direct GsqQ4_0 vs TurboQuantK3V2 vs RotatedQ4_0 benchmarking.
        for (override_kv, expected_label) in [
            (KvPrecision::GsqQ4_0, "GsqQ4_0"),
            (KvPrecision::TurboQuantK3V2, "TurboQuantK3V2"),
            (KvPrecision::RotatedQ4_0, "RotatedQ4_0"),
        ] {
            let rec = benchmark_local_model_with_kv(
                "lfm3-1.7b-gsq-1gb",
                None,
                "Pixel 10 Pro",
                "android",
                12_288,
                Some(5_400),
                None,
                4_096,
                "Local ready.",
                16,
                None,
                None,
                Some(override_kv),
            );
            assert_eq!(rec.kv_precision.as_deref(), Some(expected_label));
            assert_eq!(rec.cloud_egress_bytes, 0);
        }

        // FunctionGemma-270M keeps Q8_0 by default (single-head MQA).
        let fg_rec = benchmark_local_model(
            "functiongemma-270m-it",
            None,
            "Pixel 10 Pro",
            "android",
            12_288,
            Some(5_400),
            None,
            2_048,
            "Local ready.",
            16,
            None,
            None,
        );
        assert_eq!(fg_rec.kv_precision.as_deref(), Some("Q8_0"));
    }

    #[test]
    fn live_functiongemma_q8_0_metal_routes_a15_benchmark_turns_cleanly() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let models_dir = PathBuf::from(home).join("Library/Application Support/selfware/boot");
        let router_path = models_dir.join(ROUTER_GGUF_FILENAME);
        if std::env::var_os("SELFWARE_RUN_LIVE_METAL_BENCH").is_none() || !router_path.exists() {
            return;
        }

        let mut ledger = PrivacyLedger::default();
        let device =
            crate::voice_router::probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
        let report = rt
            .load_models_from_dir(&models_dir, &mut ledger, &device)
            .expect("load models");
        assert!(
            report.router_loaded,
            "router should load in DualResident mode"
        );

        let turn1 = "Become a private migraine tracker with severity slider and trigger log";
        let out1 = rt
            .route_voice_with_functiongemma(turn1, None, &[])
            .expect("turn1 route");
        println!(
            "TURN1 mode={:?} backend={} kv={} gen={} raw={:?} cmd={:?}",
            out1.telemetry.inference_mode,
            out1.telemetry.compute_backend,
            out1.telemetry.kv_precision,
            out1.telemetry.generated_tokens,
            out1.raw_output,
            out1.command
        );
        assert_eq!(out1.telemetry.inference_mode, InferenceMode::NeuralLive);
        assert_eq!(out1.command.tool, MobileToolName::CreateMicroApp);
        assert!(out1.telemetry.fallback_reason.is_none());

        let turn3 = "Add a medication checklist and dark violet theme";
        let out3 = rt
            .route_voice_with_functiongemma(
                turn3,
                Some("migraine_log"),
                &["migraine_log".to_string()],
            )
            .expect("turn3 route");
        println!(
            "TURN3 mode={:?} backend={} kv={} gen={} raw={:?} cmd={:?}",
            out3.telemetry.inference_mode,
            out3.telemetry.compute_backend,
            out3.telemetry.kv_precision,
            out3.telemetry.generated_tokens,
            out3.raw_output,
            out3.command
        );
        assert_eq!(out3.telemetry.inference_mode, InferenceMode::NeuralLive);
        assert!(matches!(
            out3.command.tool,
            MobileToolName::EditMicroApp | MobileToolName::CreateMicroApp
        ));
        assert!(out3.telemetry.fallback_reason.is_none());
    }

    fn build_synthetic_router_gguf_bytes(context_len: u32) -> Vec<u8> {
        use crate::engine::gguf_loader::{TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL};
        use crate::engine::gguf_preflight::GGUF_MAGIC;
        use crate::engine::quant_kernels::quantize_q8_0_block;
        use crate::engine::GgmlType;

        fn write_str(out: &mut Vec<u8>, s: &str) {
            out.extend_from_slice(&(s.len() as u64).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        fn kv_u32(out: &mut Vec<u8>, k: &str, v: u32) {
            write_str(out, k);
            out.extend_from_slice(&4u32.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn kv_f32(out: &mut Vec<u8>, k: &str, v: f32) {
            write_str(out, k);
            out.extend_from_slice(&6u32.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn kv_bool(out: &mut Vec<u8>, k: &str, v: bool) {
            write_str(out, k);
            out.extend_from_slice(&7u32.to_le_bytes());
            out.push(u8::from(v));
        }
        fn kv_str(out: &mut Vec<u8>, k: &str, v: &str) {
            write_str(out, k);
            out.extend_from_slice(&8u32.to_le_bytes());
            write_str(out, v);
        }
        fn kv_str_arr(out: &mut Vec<u8>, k: &str, vals: &[String]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for s in vals {
                write_str(out, s);
            }
        }
        fn kv_i32_arr(out: &mut Vec<u8>, k: &str, vals: &[i32]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&5u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        fn kv_f32_arr(out: &mut Vec<u8>, k: &str, vals: &[f32]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&6u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        fn enc_f32(vals: &[f32]) -> Vec<u8> {
            let mut out = Vec::with_capacity(vals.len() * 4);
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        }
        fn enc_q8(rows: usize, cols: usize) -> Vec<u8> {
            let zeros = [0.01f32; 32];
            let blk = quantize_q8_0_block(&zeros);
            let mut out = Vec::with_capacity(rows * (cols / 32) * 34);
            for _ in 0..(rows * (cols / 32)) {
                out.extend_from_slice(&blk);
            }
            out
        }

        const ALIGN: usize = 32;
        let n_layers = 1usize;
        let n_embd = 64usize;
        let n_ff = 128usize;
        let n_head = 2usize;
        let n_head_kv = 1usize;
        let head_dim = 32usize;
        let vocab_size = 32usize;

        let mut tokens = vec![
            "<pad>".to_string(),
            "<eos>".to_string(),
            "<bos>".to_string(),
            "<unk>".to_string(),
        ];
        let mut token_types = vec![
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
        ];
        for idx in 4..vocab_size {
            let ch = (b'a' + ((idx - 4) as u8 % 26)) as char;
            tokens.push(ch.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        let scores = vec![0.0f32; vocab_size];

        let mut kv_buf = Vec::new();
        let mut kv_count = 0u64;
        kv_str(&mut kv_buf, "general.architecture", "gemma3");
        kv_count += 1;
        kv_str(&mut kv_buf, "general.name", "synthetic-fg270m-sec2-test");
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.context_length", context_len);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
        kv_count += 1;
        kv_u32(
            &mut kv_buf,
            "gemma3.attention.head_count_kv",
            n_head_kv as u32,
        );
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
        kv_count += 1;
        kv_u32(
            &mut kv_buf,
            "gemma3.attention.value_length",
            head_dim as u32,
        );
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
        kv_count += 1;
        kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
        kv_count += 1;
        kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
        kv_count += 1;
        kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
        kv_count += 1;
        kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
        kv_count += 1;
        kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
        kv_count += 1;
        kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
        kv_count += 1;
        kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
        kv_count += 1;

        let embd_data = {
            let low_pos_blk = quantize_q8_0_block(&[0.02f32; 32]);
            let hi_pos_blk = quantize_q8_0_block(&[0.50f32; 32]);
            let blocks_per_row = n_embd / 32;
            let mut buf = Vec::with_capacity(vocab_size * blocks_per_row * 34);
            for row in 0..vocab_size {
                let blk = if row == 4 { &hi_pos_blk } else { &low_pos_blk };
                for _ in 0..blocks_per_row {
                    buf.extend_from_slice(blk);
                }
            }
            buf
        };

        let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = vec![
            (
                "token_embd.weight".into(),
                vec![n_embd as u64, vocab_size as u64],
                GgmlType::Q8_0,
                embd_data,
            ),
            (
                "output_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.attn_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.attn_q.weight".into(),
                vec![n_embd as u64, (n_head * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head * head_dim, n_embd),
            ),
            (
                "blk.0.attn_k.weight".into(),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd),
            ),
            (
                "blk.0.attn_v.weight".into(),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd),
            ),
            (
                "blk.0.attn_q_norm.weight".into(),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                "blk.0.attn_k_norm.weight".into(),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                "blk.0.attn_output.weight".into(),
                vec![(n_head * head_dim) as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_head * head_dim),
            ),
            (
                "blk.0.post_attention_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.ffn_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.ffn_gate.weight".into(),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd),
            ),
            (
                "blk.0.ffn_up.weight".into(),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd),
            ),
            (
                "blk.0.ffn_down.weight".into(),
                vec![n_ff as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_ff),
            ),
            (
                "blk.0.post_ffw_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
        ];

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for (_, _, _, data) in &tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + data.len();
        }

        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&kv_count.to_le_bytes());
        out.extend_from_slice(&kv_buf);
        for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
            write_str(&mut out, name);
            out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
            for &d in dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }
        let data_start = out.len().div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);
        for ((_, _, _, data), &off) in tensors.drain(..).zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(&data);
        }
        out
    }

    #[test]
    fn p1_fd_bound_verify_and_load_survives_path_unlink_replacement_and_gates_neural_live() {
        use sha2::{Digest, Sha256};

        // 1. P1 #8: Unverified router engine passed via `from_loaded_engines` MUST NOT report Neural Live ready.
        let gguf_bytes = build_synthetic_router_gguf_bytes(4_096);
        let unverified_gguf = GgufModelFile::from_bytes(gguf_bytes.clone()).expect("parse gguf");
        let unverified_router =
            NativeGemma3Engine::from_gguf(unverified_gguf, 512).expect("build synthetic router");
        let mut unverified_rt = MobileNeuralRuntime::from_loaded_engines(
            PrivacyMode::SovereignDeviceOnly,
            ResidencyPolicy::DualResident,
            Some(unverified_router),
            None,
        );
        assert!(unverified_rt.is_router_loaded());
        assert!(!unverified_rt.is_router_fd_verified());
        assert!(!unverified_rt.is_neural_live_ready());
        assert_eq!(
            unverified_rt.neural_live_readiness(),
            NeuralLiveReadiness::RouterUnverified
        );
        let status_unverified = neural_runtime_status_json(&unverified_rt);
        assert_eq!(status_unverified["neural_live_ready"], json!(false));
        assert_eq!(
            status_unverified["neural_live_readiness"],
            json!("router_unverified")
        );
        let blocked_route = unverified_rt
            .route_voice_with_functiongemma("check privacy ledger", None, &[])
            .expect("unverified router must fall back cleanly");
        assert_eq!(
            blocked_route.telemetry.inference_mode,
            InferenceMode::DeterministicFallback
        );
        assert!(blocked_route
            .telemetry
            .fallback_reason
            .as_deref()
            .unwrap_or_default()
            .contains("RouterUnverified"));

        // 2. P1 #7: FD-bound `O_NOFOLLOW` verify-and-load rejects symlinks and survives TOCTOU path unlink/replacement.
        let tmp_dir = std::env::temp_dir().join(format!(
            "sw_sec2_fd_verify_load_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let gguf_path = tmp_dir.join("router-fd-test.gguf");
        fs::write(&gguf_path, &gguf_bytes).expect("write synthetic gguf");
        let expected_sha = hex::encode(Sha256::digest(&gguf_bytes));
        let expected_size = gguf_bytes.len() as u64;

        let mut ledger = PrivacyLedger::default();
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
        rt.residency_policy = ResidencyPolicy::SingleResidentSwap;

        #[cfg(unix)]
        {
            let symlink_path = tmp_dir.join("router-symlink.gguf");
            std::os::unix::fs::symlink(&gguf_path, &symlink_path).expect("create symlink");
            let sym_err = rt
                .register_verified_model_against_digest(
                    TIER1_ROUTER_MODEL_ID,
                    "SELFWARE-V4_5-PROMPTLESS-Q4_0",
                    "Q8_0",
                    &symlink_path,
                    &expected_sha,
                    expected_size,
                    true,
                    &mut ledger,
                )
                .expect_err("symlinked GGUF must be rejected by O_NOFOLLOW");
            assert!(matches!(
                sym_err,
                NeuralError::Privacy(PrivacyError::ArtifactReadError { .. })
            ));
        }

        let badge = rt
            .register_verified_model_against_digest(
                TIER1_ROUTER_MODEL_ID,
                "SELFWARE-V4_5-PROMPTLESS-Q4_0",
                "Q8_0",
                &gguf_path,
                &expected_sha,
                expected_size,
                true,
                &mut ledger,
            )
            .expect("FD-bound verification of regular GGUF must succeed");
        assert!(badge.sha256_verified);
        assert!(
            !rt.is_router_loaded(),
            "swap policy keeps router lazy until needed"
        );
        assert!(rt.is_router_fd_verified());
        assert!(rt.is_neural_live_ready());
        assert_eq!(rt.neural_live_readiness(), NeuralLiveReadiness::Ready);

        // Simulate TOCTOU attacker replacing the file on disk AFTER verification but BEFORE engine load!
        fs::remove_file(&gguf_path).expect("unlink original path");
        fs::write(&gguf_path, b"CORRUPTED-TOCTOU-ATTACK-NOT-A-GGUF")
            .expect("write corrupt replacement at original path");

        // Loading the router now reads exclusively from the verified open File descriptor!
        rt.ensure_router_loaded()
            .expect("ensure_router_loaded must load intact GGUF from open verified fd");
        assert!(rt.is_router_loaded());

        // Evict in SingleResidentSwap and reload a SECOND time while path on disk is still corrupt!
        assert!(rt.evict_router_for_coder_swap());
        assert!(!rt.is_router_loaded());
        rt.ensure_router_loaded()
            .expect("second swap reload must also read intact GGUF from open verified fd");
        assert!(rt.is_router_loaded());

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn p1_atomic_prefill_and_decode_cancellation_and_applied_thermal_clamps() {
        use sha2::{Digest, Sha256};

        let gguf_bytes = build_synthetic_router_gguf_bytes(4_096);
        let expected_sha = hex::encode(Sha256::digest(&gguf_bytes));
        let expected_size = gguf_bytes.len() as u64;

        let tmp_dir = std::env::temp_dir().join(format!(
            "sw_sec2_cancel_thermal_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let gguf_path = tmp_dir.join("router-thermal.gguf");
        fs::write(&gguf_path, &gguf_bytes).expect("write synthetic gguf");

        let mut ledger = PrivacyLedger::default();
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
        rt.register_verified_model_against_digest(
            TIER1_ROUTER_MODEL_ID,
            "SELFWARE-V4_5-PROMPTLESS-Q4_0",
            "Q8_0",
            &gguf_path,
            &expected_sha,
            expected_size,
            true,
            &mut ledger,
        )
        .expect("register verified router");
        rt.ensure_router_loaded().expect("load 4096-ctx router");
        assert_eq!(
            rt.router_engine
                .as_ref()
                .map(NativeCausalModel::max_context),
            Some(4_096)
        );

        // 1. Serious thermal clamp (`thermal_code = 2`) actually clamps context <= 2048 & loop_depth <= 2
        //    and evicts any resident engine whose context exceeded 2048 so reload honors 2048.
        let serious = rt.apply_measured_thermal_and_context_settings(2, 16_384);
        assert_eq!(serious.max_context_tokens, 2_048);
        assert!(serious.max_loop_depth <= 2);
        assert_eq!(rt.residency_policy(), ResidencyPolicy::SingleResidentSwap);
        assert!(
            !rt.is_router_loaded(),
            "resident 4096-ctx router must be evicted to enforce 2048 clamp"
        );
        rt.ensure_router_loaded()
            .expect("reload router at Serious 2048 clamp");
        assert_eq!(
            rt.router_engine
                .as_ref()
                .map(NativeCausalModel::max_context),
            Some(2_048)
        );

        // 2. Critical thermal clamp (`thermal_code = 3`) clamps context <= 1024, loop_depth = 1, max_decode <= 128.
        let critical = rt.apply_measured_thermal_and_context_settings(3, 16_384);
        assert_eq!(critical.max_context_tokens, 1_024);
        assert_eq!(critical.max_loop_depth, 1);
        assert!(critical.max_decode_tokens <= 128);
        assert!(!rt.is_router_loaded());
        rt.ensure_router_loaded()
            .expect("reload router at Critical 1024 clamp");
        assert_eq!(
            rt.router_engine
                .as_ref()
                .map(NativeCausalModel::max_context),
            Some(1_024)
        );

        // 3. Atomic prefill cancellation via `cancel_token`.
        rt.request_cancel();
        assert_eq!(rt.neural_live_readiness(), NeuralLiveReadiness::Cancelled);
        let long_prompt = "abcd ".repeat(80);
        let prefill_err = rt
            .route_voice_with_functiongemma(&long_prompt, None, &[])
            .expect_err("cancelled runtime must abort during prefill");
        assert!(matches!(
            prefill_err,
            NeuralError::Cancelled {
                phase: "prefill",
                completed_tokens: 0
            }
        ));

        // 4. Atomic mid-decode cancellation checked before every decode step.
        rt.reset_cancel();
        let cancel_tok = rt.cancel_token();
        let engine = rt.router_engine.as_mut().expect("router loaded");
        let mut seen_pieces = 0usize;
        let mut on_piece = |_piece: &str| -> bool {
            seen_pieces += 1;
            if seen_pieces >= 2 {
                cancel_tok.store(true, Ordering::Release);
            }
            true
        };
        let decode_err =
            run_gemma3_cancellable_generation(engine, &long_prompt, 32, &cancel_tok, &mut on_piece)
                .expect_err("asserting cancel_token on piece 2 must abort decode immediately");
        match decode_err {
            NeuralError::Cancelled {
                phase,
                completed_tokens,
            } => {
                assert_eq!(phase, "decode");
                assert!(completed_tokens <= 2);
            }
            other => panic!("expected NeuralError::Cancelled, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn p1_6_and_p1_8_same_inode_mutation_defense_relocation_rehash_and_unverified_builder_gate() {
        use sha2::{Digest, Sha256};
        use std::io::Write;

        let gguf_bytes = build_synthetic_router_gguf_bytes(4_096);
        let expected_sha = hex::encode(Sha256::digest(&gguf_bytes));
        let expected_size = gguf_bytes.len() as u64;

        let tmp_dir = std::env::temp_dir().join(format!(
            "sw_p1_6_same_inode_reloc_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let staged_path = tmp_dir.join("staged-router.gguf");
        let final_path = tmp_dir.join("final-router.gguf");

        let mut ledger = PrivacyLedger::default();
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
        rt.residency_policy = ResidencyPolicy::SingleResidentSwap;

        // 1. Write capped verified staged artifact, then relocate + rehash into `final_path`.
        let staged_badge = rt
            .write_and_register_verified_model_against_digest(
                TIER1_ROUTER_MODEL_ID,
                "SELFWARE-V4_5-PROMPTLESS-Q4_0",
                "Q8_0",
                std::io::Cursor::new(&gguf_bytes),
                &staged_path,
                &expected_sha,
                expected_size,
                true,
                &mut ledger,
            )
            .expect("capped verified model write must succeed");
        assert!(staged_badge.sha256_verified);

        let reloc_badge = rt
            .relocate_and_register_verified_model_against_digest(
                TIER1_ROUTER_MODEL_ID,
                "SELFWARE-V4_5-PROMPTLESS-Q4_0",
                "Q8_0",
                &staged_path,
                &final_path,
                &expected_sha,
                expected_size,
                true,
                &mut ledger,
            )
            .expect("relocate + post-relocation SHA-256 rehash must succeed");
        assert!(reloc_badge.sha256_verified);
        assert!(!staged_path.exists());
        assert!(final_path.exists());

        #[cfg(unix)]
        let inode_before = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(&final_path).expect("meta before").ino()
        };

        // 2. Same-inode post-hash mutation attack: overwrite `final_path` IN PLACE without unlinking!
        {
            let mut inplace = fs::OpenOptions::new()
                .write(true)
                .open(&final_path)
                .expect("open same inode for in-place overwrite");
            inplace
                .write_all(b"SAME-INODE-POST-HASH-CORRUPTION-OVERWRITE-NOT-GGUF!!")
                .expect("overwrite header on same inode");
            inplace.sync_all().expect("sync corrupt bytes");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let inode_after = fs::metadata(&final_path).expect("meta after").ino();
            assert_eq!(
                inode_before, inode_after,
                "must mutate the exact same inode"
            );
        }

        // Loading (and swap-reloading after eviction) parses exclusively from the verified immutable `Arc<[u8]>`!
        rt.ensure_router_loaded()
            .expect("router load must parse immutable verified bytes despite same-inode overwrite");
        assert!(rt.is_router_loaded());
        assert!(rt.evict_router_for_coder_swap());
        assert!(!rt.is_router_loaded());
        rt.ensure_router_loaded()
            .expect("swap reload must remain immune to same-inode post-hash mutation");
        assert!(rt.is_router_loaded());

        // 3. Unverified builder weights (`builder_fd_sha256_verified == false`) must NEVER execute
        //    as `InferenceMode::NeuralLive` (failing closed with `BuilderUnverified`), and unverified
        //    resident engines are immediately evicted by `evict_unverified_engines`.
        let unverified_builder_path = tmp_dir.join("custom-unverified-lfm3.gguf");
        fs::write(&unverified_builder_path, &gguf_bytes).expect("write unverified builder gguf");
        rt.builder_path = Some(unverified_builder_path);
        rt.builder_fd_sha256_verified = false;
        assert!(rt.has_builder());
        assert!(!rt.is_builder_fd_verified());
        let synth_err = rt
            .synthesize_micro_app_with_lfm3_with_cancel(
                "Create a private water intake tracker",
                None,
                None,
                None,
                |_tok: &str| {},
            )
            .expect_err("unverified builder must fail closed with BuilderUnavailable");
        match synth_err {
            NeuralError::BuilderUnavailable(reason) => {
                assert!(
                    reason.contains("BuilderUnverified"),
                    "expected BuilderUnverified rejection, got {reason}"
                );
            }
            other => panic!("expected BuilderUnavailable(BuilderUnverified), got {other:?}"),
        }
        rt.builder_path = None;

        let unverified_gguf = GgufModelFile::from_bytes(gguf_bytes.clone()).expect("parse gguf");
        let unverified_engine =
            NativeGemma3Engine::from_gguf(unverified_gguf, 512).expect("build synthetic engine");
        let mut unverified_rt = MobileNeuralRuntime::from_loaded_engines(
            PrivacyMode::SovereignDeviceOnly,
            ResidencyPolicy::DualResident,
            Some(unverified_engine),
            None,
        );
        assert!(unverified_rt.is_router_loaded());
        assert!(!unverified_rt.is_router_fd_verified());
        assert!(!unverified_rt.is_neural_live_ready());
        assert!(unverified_rt.evict_unverified_engines());
        assert!(!unverified_rt.is_router_loaded());

        // 4. `set_builder_max_context` cannot bypass active `Critical` thermal clamp (`1_024`).
        let clamp = rt.apply_measured_thermal_and_context_settings(3, 8_192);
        assert_eq!(clamp.max_context_tokens, 1_024);
        rt.set_builder_max_context(16_384);
        assert_eq!(rt.builder_max_context(), 1_024);

        // 5. `downgrade_from_unauthenticated_lan_offload` resets unauthenticated `PairedLanOffload`.
        rt.active_tier = ModelTier::PairedLanOffload;
        assert!(rt.downgrade_from_unauthenticated_lan_offload());
        assert_eq!(rt.active_tier(), ModelTier::Tier1RouterOnly);

        // 6. `P0 #4`: Verified builder weights are STILL blocked under Tier 1 or Critical thermal
        //    BEFORE `ensure_builder_loaded()` can reload weights, and `lan_offload_posture` reports
        //    honest staged vs authenticated ready vs authenticated executed state.
        rt.apply_measured_thermal_and_context_settings(0, 8_192);
        let verified_builder_path = tmp_dir.join(BUILDER_1GB_GGUF_FILENAME);
        let builder_badge = rt
            .write_and_register_verified_model_against_digest(
                TIER2_BUILDER_MODEL_ID,
                "IQ4_XS_RCO",
                "GsqQ4_0",
                std::io::Cursor::new(&gguf_bytes),
                &verified_builder_path,
                &expected_sha,
                expected_size,
                false,
                &mut ledger,
            )
            .expect("register verified synthetic builder");
        assert!(builder_badge.sha256_verified);
        assert!(rt.is_builder_fd_verified());
        assert!(!rt.is_builder_loaded());

        // Active tier is Tier1RouterOnly -> builder execution and preload must block WITHOUT loading!
        assert_eq!(rt.active_tier(), ModelTier::Tier1RouterOnly);
        assert!(!rt.is_builder_execution_permitted());
        let tier1_err = rt
            .synthesize_micro_app_with_lfm3_with_cancel(
                "Create a private habit tracker",
                None,
                None,
                None,
                |_tok: &str| {},
            )
            .expect_err("builder synthesis must block while active_tier is Tier1RouterOnly");
        assert!(
            matches!(tier1_err, NeuralError::BuilderUnavailable(ref r) if r.contains("Tier1RouterOnly")),
            "expected Tier1RouterOnly builder block, got {tier1_err:?}"
        );
        assert!(
            !rt.is_builder_loaded(),
            "ensure_builder_loaded must NOT have run while active_tier is Tier1RouterOnly"
        );

        // Promote to Tier2Builder1Gb -> permitted at Nominal thermal, blocked immediately under Critical thermal!
        rt.active_tier = ModelTier::Tier2Builder1Gb;
        assert!(rt.is_builder_execution_permitted());
        let crit_clamp = rt.apply_measured_thermal_and_context_settings(3, 8_192);
        assert!(crit_clamp.evict_tier2_builder);
        assert!(!rt.is_builder_execution_permitted());
        let crit_err = rt
            .synthesize_micro_app_with_lfm3_with_cancel(
                "Create a private habit tracker",
                None,
                None,
                None,
                |_tok: &str| {},
            )
            .expect_err("builder synthesis must block under Critical thermal");
        assert!(
            matches!(crit_err, NeuralError::BuilderUnavailable(ref r) if r.contains("Critical thermal")),
            "expected Critical thermal builder block, got {crit_err:?}"
        );
        assert!(!rt.is_builder_loaded());

        // Honest `lan_offload_posture` transitions (`disabled` in SovereignDeviceOnly; `staged_unauthenticated` -> `authenticated_ready` -> `authenticated_executed` in AllowPrivateLanPairing).
        assert_eq!(rt.lan_offload_posture(false), "disabled");
        assert_eq!(
            rt.lan_offload_posture(true),
            "disabled",
            "SovereignDeviceOnly must ALWAYS report lan_offload_posture == 'disabled'"
        );
        rt.set_privacy_mode(PrivacyMode::AllowPrivateLanPairing);
        assert_eq!(rt.lan_offload_posture(true), "staged_unauthenticated");
        rt.set_authenticated_lan_session(true);
        assert_eq!(rt.lan_offload_posture(true), "authenticated_ready");
        rt.record_authenticated_lan_execution();
        assert_eq!(rt.lan_offload_posture(true), "authenticated_executed");
        rt.set_authenticated_lan_session(false);
        assert_eq!(rt.lan_offload_posture(false), "staged_unauthenticated");
        rt.set_privacy_mode(PrivacyMode::SovereignDeviceOnly);
        assert_eq!(rt.lan_offload_posture(true), "disabled");

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn p0_2_and_p0_3_finetuned_v5_v7_router_detection_and_quarantined_builder_refusal() {
        let mut rt = MobileNeuralRuntime::new(PrivacyMode::SovereignDeviceOnly);
        rt.set_router_metadata(
            Some("AWQ-RCO-MXFP4-EMBQ8".to_string()),
            Some("functiongemma-270m-v5.1-plus-b08-immunization-lora".to_string()),
        );
        assert!(rt.is_finetuned_selfware_router());

        let mut rt_v7 = MobileNeuralRuntime::new(PrivacyMode::SovereignDeviceOnly);
        rt_v7.set_router_metadata(
            Some("SELFWARE-V7-4BIT".to_string()),
            Some("functiongemma-270m-v7".to_string()),
        );
        assert!(rt_v7.is_finetuned_selfware_router());

        // Quarantined LFM3-Omni-2B / base checkpoints are refused before opening any GGUF file.
        for quarantined_file in [
            "/tmp/lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs.gguf",
            "/tmp/lfm3-1.7b-base-gsq-iq4_xs_rco.gguf",
            "/tmp/ouro-1.4b-thinking-q4_k_m-stock-base.gguf",
        ] {
            let err = rt
                .load_lfm3_builder_from_path(Path::new(quarantined_file), KvPrecision::GsqQ4_0)
                .expect_err("quarantined builder checkpoint must fail closed");
            assert!(
                matches!(err, NeuralError::BuilderUnavailable(ref msg) if msg.contains("swpass_quarantined_model")),
                "expected swpass_quarantined_model refusal, got {err:?}"
            );
        }
    }

    fn build_synthetic_gemma4_health_gguf_bytes(context_len: u32, with_vision: bool) -> Vec<u8> {
        use crate::engine::quant_kernels::quantize_q8_0_block;
        use crate::engine::GgmlType;

        const GGUF_MAGIC: [u8; 4] = [b'G', b'G', b'U', b'F'];
        const TOKEN_TYPE_NORMAL: i32 = 1;
        const TOKEN_TYPE_CONTROL: i32 = 3;

        fn write_str(out: &mut Vec<u8>, s: &str) {
            out.extend_from_slice(&(s.len() as u64).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        fn kv_str(out: &mut Vec<u8>, k: &str, v: &str) {
            write_str(out, k);
            out.extend_from_slice(&8u32.to_le_bytes());
            write_str(out, v);
        }
        fn kv_u32(out: &mut Vec<u8>, k: &str, v: u32) {
            write_str(out, k);
            out.extend_from_slice(&4u32.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn kv_f32(out: &mut Vec<u8>, k: &str, v: f32) {
            write_str(out, k);
            out.extend_from_slice(&6u32.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn kv_bool(out: &mut Vec<u8>, k: &str, v: bool) {
            write_str(out, k);
            out.extend_from_slice(&7u32.to_le_bytes());
            out.push(u8::from(v));
        }
        fn kv_str_arr(out: &mut Vec<u8>, k: &str, vals: &[String]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for s in vals {
                write_str(out, s);
            }
        }
        fn kv_i32_arr(out: &mut Vec<u8>, k: &str, vals: &[i32]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&5u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        fn kv_f32_arr(out: &mut Vec<u8>, k: &str, vals: &[f32]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&6u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        fn enc_f32(vals: &[f32]) -> Vec<u8> {
            let mut out = Vec::with_capacity(vals.len() * 4);
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        }
        fn enc_q8(rows: usize, cols: usize) -> Vec<u8> {
            let blk = quantize_q8_0_block(&[0.01f32; 32]);
            let mut out = Vec::with_capacity(rows * (cols / 32) * 34);
            for _ in 0..(rows * (cols / 32)) {
                out.extend_from_slice(&blk);
            }
            out
        }

        const ALIGN: usize = 32;
        let n_layers = 1usize;
        let n_embd = 64usize;
        let n_ff = 128usize;
        let n_head = 2usize;
        let n_head_kv = 1usize;
        let head_dim = 32usize;
        let vocab_size = 32usize;

        let mut tokens = vec![
            "<pad>".to_string(),
            "<eos>".to_string(),
            "<bos>".to_string(),
            "<unk>".to_string(),
        ];
        let mut token_types = vec![
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
        ];
        for idx in 4..vocab_size {
            let ch = (b'a' + ((idx - 4) as u8 % 26)) as char;
            tokens.push(ch.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        let scores = vec![0.0f32; vocab_size];

        let mut kv_buf = Vec::new();
        let mut kv_count = 0u64;
        kv_str(&mut kv_buf, "general.architecture", "gemma4");
        kv_count += 1;
        kv_str(
            &mut kv_buf,
            "general.name",
            "synthetic-medgemma-cancel-test",
        );
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma4.block_count", n_layers as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma4.context_length", context_len);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma4.embedding_length", n_embd as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma4.feed_forward_length", n_ff as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma4.attention.head_count", n_head as u32);
        kv_count += 1;
        kv_u32(
            &mut kv_buf,
            "gemma4.attention.head_count_kv",
            n_head_kv as u32,
        );
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma4.attention.key_length", head_dim as u32);
        kv_count += 1;
        kv_u32(
            &mut kv_buf,
            "gemma4.attention.value_length",
            head_dim as u32,
        );
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma4.attention.sliding_window", 32);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma4.rope.freq_base", 1_000_000.0);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma4.rope.freq_base_swa", 10_000.0);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma4.attention.layer_norm_rms_epsilon", 1e-6);
        kv_count += 1;
        kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
        kv_count += 1;
        kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
        kv_count += 1;
        kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
        kv_count += 1;
        kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
        kv_count += 1;
        kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
        kv_count += 1;
        kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
        kv_count += 1;
        kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
        kv_count += 1;

        let embd_data = {
            let low_pos_blk = quantize_q8_0_block(&[0.02f32; 32]);
            let hi_pos_blk = quantize_q8_0_block(&[0.50f32; 32]);
            let blocks_per_row = n_embd / 32;
            let mut buf = Vec::with_capacity(vocab_size * blocks_per_row * 34);
            for row in 0..vocab_size {
                // Bias printable non-EOS token row 4 ('a') so greedy decode continues until max_tokens or cancel.
                let blk = if row == 4 { &hi_pos_blk } else { &low_pos_blk };
                for _ in 0..blocks_per_row {
                    buf.extend_from_slice(blk);
                }
            }
            buf
        };

        let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = vec![
            (
                "token_embd.weight".into(),
                vec![n_embd as u64, vocab_size as u64],
                GgmlType::Q8_0,
                embd_data,
            ),
            (
                "output_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.attn_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.attn_q.weight".into(),
                vec![n_embd as u64, (n_head * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head * head_dim, n_embd),
            ),
            (
                "blk.0.attn_k.weight".into(),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd),
            ),
            (
                "blk.0.attn_v.weight".into(),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd),
            ),
            (
                "blk.0.attn_q_norm.weight".into(),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                "blk.0.attn_k_norm.weight".into(),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                "blk.0.attn_output.weight".into(),
                vec![(n_head * head_dim) as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_head * head_dim),
            ),
            (
                "blk.0.post_attention_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.ffn_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.ffn_gate.weight".into(),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd),
            ),
            (
                "blk.0.ffn_up.weight".into(),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd),
            ),
            (
                "blk.0.ffn_down.weight".into(),
                vec![n_ff as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_ff),
            ),
            (
                "blk.0.post_ffw_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
        ];
        if with_vision {
            tensors.push((
                "v.marker".into(),
                vec![1u64],
                GgmlType::F32,
                enc_f32(&[1.0]),
            ));
        }

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for (_, _, _, data) in &tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + data.len();
        }

        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&kv_count.to_le_bytes());
        out.extend_from_slice(&kv_buf);
        for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
            write_str(&mut out, name);
            out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
            for &d in dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }
        let data_start = out.len().div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);
        for ((_, _, _, data), &off) in tensors.drain(..).zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(&data);
        }
        out
    }

    #[test]
    fn medgemma_per_token_cooperative_cancellation_aborts_mid_decode_within_one_token() {
        use crate::engine::Gemma4ImageInput;
        use sha2::{Digest, Sha256};

        let gguf_bytes = build_synthetic_gemma4_health_gguf_bytes(512, true);
        let expected_sha = hex::encode(Sha256::digest(&gguf_bytes));
        let expected_size = gguf_bytes.len() as u64;

        let tmp_dir = std::env::temp_dir().join(format!(
            "sw_medgemma_per_tok_cancel_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let gguf_path = tmp_dir.join("medgemma-cancel-test.gguf");
        fs::write(&gguf_path, &gguf_bytes).expect("write synthetic gemma4 gguf");

        let mut ledger = PrivacyLedger::default();
        let device = MobileDeviceProfile {
            platform: crate::voice_router::MobilePlatform::Ios,
            total_ram_mb: 16_384,
            available_ram_mb: 8_192,
            ram_measured: true,
            performance_cores: 6,
            efficiency_cores: 0,
            has_metal: false,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            low_power_mode: false,
            low_power_measured: true,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
        rt.switch_model_tier(ModelTier::MedGemma2E4b, &device, &mut ledger)
            .expect("switch to MedGemma2E4b tier");
        rt.load_medgemma_e4b_from_path(
            &gguf_path,
            Some((&expected_sha, expected_size)),
            &mut ledger,
            &device,
        )
        .expect("load synthetic MedGemma GGUF");

        // 1. Baseline uncancelled generation completes all 12 requested tokens deterministically.
        let baseline = rt
            .run_medgemma_deterministic("abcd", 12, 42, true)
            .expect("uncancelled MedGemma run must succeed");
        assert_eq!(baseline.generated_tokens, 12);
        assert!(!rt.health_ephemeral_active);

        // 2. Asserting `cancel_token` (`sw_mobile_cancel`) on token 2 during text decode aborts
        //    within 1 token (`completed_tokens == 2`, never decoding tokens 3..12) and burns ephemeral state!
        let global_cancel = rt.cancel_token();
        let mut observed_text_steps = 0usize;
        let text_cancel_err = rt
            .run_medgemma_deterministic_with_cancel("abcd", 12, 42, true, None, |_tok, count| {
                observed_text_steps = count;
                if count == 2 {
                    global_cancel.store(true, Ordering::Release);
                }
                true
            })
            .expect_err("asserting cancel_token on token 2 must abort text decode immediately");
        match text_cancel_err {
            NeuralError::Cancelled {
                phase,
                completed_tokens,
            } => {
                assert_eq!(phase, "decode");
                assert_eq!(completed_tokens, 2);
                assert_eq!(observed_text_steps, 2);
            }
            other => panic!("expected NeuralError::Cancelled(decode, 2), got {other:?}"),
        }
        assert!(
            !rt.health_ephemeral_active,
            "EphemeralMedGemmaGuard must clean up ephemeral session on mid-decode cancel"
        );
        rt.reset_cancel();

        // 3. Multimodal decode (`[70 Image Soft Tokens] + [Text]`) checks per-op `op_cancel` inside
        //    every token step and aborts immediately on token 3 without mutating global `cancel_token`.
        let op_cancel = AtomicBool::new(false);
        let mm_input = Gemma4MultimodalInput {
            prompt_text: "abcd".to_string(),
            image: Some(Gemma4ImageInput {
                max_soft_tokens: 70,
                soft_token_embeddings: Some(vec![0.02f32; 70 * 64]),
            }),
            audio: None,
        };
        let mut observed_mm_steps = 0usize;
        let mm_cancel_err = rt
            .run_medgemma_multimodal_with_cancel(
                &mm_input,
                16,
                42,
                true,
                Some(&op_cancel),
                |_tok, count| {
                    observed_mm_steps = count;
                    if count == 3 {
                        op_cancel.store(true, Ordering::Release);
                    }
                    true
                },
            )
            .expect_err("asserting op_cancel on token 3 must abort multimodal decode immediately");
        match mm_cancel_err {
            NeuralError::Cancelled {
                phase,
                completed_tokens,
            } => {
                assert_eq!(phase, "decode");
                assert_eq!(completed_tokens, 3);
                assert_eq!(observed_mm_steps, 3);
            }
            other => panic!("expected NeuralError::Cancelled(decode, 3), got {other:?}"),
        }
        assert!(!rt.is_cancelled());
        assert!(!rt.health_ephemeral_active);

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
