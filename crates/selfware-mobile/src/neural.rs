//! Live On-Device Dual-Tier Neural Engine Orchestrator (`FunctionGemma 270M` + `LFM3-1.7B GSQ-RCO`).
//!
//! Coordinates the real pure-Rust GGUF engines compiled inside [`crate::engine`]
//! with strict privacy verification, honest inference-mode reporting
//! (`AGENTS.md` Rule 3), RAM-aware residency policies (`SingleResidentSwap` on
//! `<= 4 GB` phones vs `DualResident` on `>= 6 GB` devices), 4-bit
//! `RotatedQ4_0` KV caching, bounded 1-retry JSON self-repair, and real OS
//! lifecycle hooks wired directly to [`crate::engine::gpu_metal`] and
//! `advise_release_weight_pages()`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tracing::{info, warn};

use crate::engine::{
    format_chat_prompt_for_arch, is_gpu_backgrounded, pause_gpu_for_background,
    resume_gpu_from_background, GgufModelFile, KvPrecision, MetalLifecycleGuard, NativeCausalModel,
    NativeChatMessage, NativeGemma3Engine, NativeInferenceError, NativeLfm3Engine,
};
use crate::grammar::{
    normalize_lfm3_bundle_json, GrammarMaskStats, MicroAppGrammarMask, MicroAppGrammarVocab,
};
use crate::micro_app::{validate_micro_app_bundle, MicroAppBundle};
use crate::privacy::{
    is_desktop_only_model, open_and_verify_pinned_model_fd, EgressPurpose, PrivacyError,
    PrivacyLedger, PrivacyMode, VerifiedModelBadge,
};
use crate::voice_router::{
    extract_first_json_object, parse_functiongemma_tool_call_strict, plan_mobile_runtime,
    route_voice_intent_deterministic_with_active, validate_mobile_tool_call, MobileDeviceProfile,
    MobileToolName, ModelTier, RoutedVoiceCommand, ThermalState,
    COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT, FUNCTIONGEMMA_MOBILE_TOOLS, MOBILE_KV_PRECISION,
    TIER1_ROUTER_MODEL_ID, TIER2_BUILDER_MODEL_ID, TIER2_SLQ_BUILDER_MODEL_ID,
};

/// Pinned GGUF filename for Tier 1 FunctionGemma 270M IT router.
pub const ROUTER_GGUF_FILENAME: &str = "functiongemma-270m-it-UD-Q6_K_XL.gguf";

/// Pinned GGUF filename for default Tier 2 LFM3-1.7B GSQ-RCO (954 MiB) builder.
pub const BUILDER_1GB_GGUF_FILENAME: &str = "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf";

/// Pinned GGUF filename for flagship Tier 2 LFM3-1.7B GSQ+SLQ (1.59 GB) builder.
pub const BUILDER_SLQ_GGUF_FILENAME: &str = "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf";

/// Default maximum KV context window for the FunctionGemma 270M IT router.
const ROUTER_MAX_CONTEXT: usize = 4_096;

/// KV-cache precision for the Tier 1 FunctionGemma 270M IT router (`n_head_kv = 1`).
///
/// FunctionGemma-270M is a single-KV-head MQA model whose entire `Q8_0` KV cache
/// at `ROUTER_MAX_CONTEXT` is only ~11 MiB (5.2 MiB at 2K context, 3.76x smaller
/// than F32) and maps cleanly to `F16` on Apple Metal Single-CB. Using 8-bit `Q8_0`
/// avoids the 10-18 logit 4-bit MQA quantization drift observed with `RotatedQ4_0`
/// on 270M single-head attention while keeping the 1.7B builder (`n_head_kv = 8`,
/// up to 32K context) on `RotatedQ4_0`.
pub const ROUTER_KV_PRECISION: KvPrecision = KvPrecision::Q8_0;

/// Compact schema-valid JSON example appended to the builder system prompt so a
/// 1.7B on-device model consistently matches exact `MicroAppBundle` field names.
const COMPACT_BUILDER_EXAMPLE_JSON: &str = r##"{"id":"water_log","title":"Water Tracker","version":1,"description":"Private daily water tracker","accent_hex":"#0284C7","swl_workflow":{"name":"water_workflow","triggers":[{"type":"ButtonTap","button_id":"btn_save","action_id":"append_entry"}],"actions":[{"type":"AppendRecord","id":"append_entry","collection":"logs","fields":["date","ml","note"]},{"type":"ComputeSummary","id":"compute_summary","source_collection":"logs","target_metric":"total_ml","operation":"sum"},{"type":"SpeakText","id":"speak_ok","template":"Logged {{ml}} ml. Total {{total_ml}} ml."}],"guardrails":[{"id":"gr_airgap","description":"No egress","check":{"type":"ForbidNetworkEgress"}},{"id":"gr_local","description":"Local only","check":{"type":"RequireLocalStorageOnly"}}]},"ui_tree":{"type":"VStack","id":"root","spacing":12,"children":[{"type":"Metric","id":"m_total","label":"Today","value_key":"total_ml","unit":"ml"},{"type":"ProgressBar","id":"p_goal","label":"Daily Goal","value_key":"total_ml","goal":2000.0,"unit":"ml","accent_hex":"#0284C7"},{"type":"Form","id":"f_log","title":"Add Water","submit_action_id":"append_entry","children":[{"type":"Slider","id":"s_ml","label":"Amount","field":"ml","min":50.0,"max":1000.0,"step":50.0,"value":250.0,"unit":"ml"},{"type":"Button","id":"btn_save","label":"Save","action_id":"append_entry","style":"primary"}]}]},"created_by_model":"lfm3-1.7b-gsq-1gb","kv_precision":"RotatedQ4_0"}"##;

/// Memory residency strategy chosen from the host device's RAM profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResidencyPolicy {
    /// <= 4 GB RAM devices: keep verified paths on disk and swap router/builder
    /// engines cleanly with `advise_release_weight_pages()` between phases.
    SingleResidentSwap,
    /// Devices with 6 GB or more RAM: keep FunctionGemma 270M loaded (`4096` ctx, `Q8_0` KV)
    /// and lazily load/retain LFM3-1.7B GSQ-RCO (`RotatedQ4_0` KV).
    DualResident,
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
    /// Requested model-tier switch violated device RAM, thermal, background, privacy, or mobile-platform constraints.
    #[error("model tier switch rejected: {reason}")]
    TierSwitchRejected {
        /// Human-readable reason the tier switch was denied.
        reason: String,
    },
    /// Operation was cancelled mid-flight via `sw_mobile_cancel_operation`, `SwMobileTokenCallbackV2`,
    /// handle destruction, Air-Gap Hard Lock, or urgent OS background/memory lifecycle transition (`P1 #5`).
    #[error("on-device neural operation cancelled: {0}")]
    Cancelled(String),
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
}

/// Result returned by [`MobileNeuralRuntime::route_voice_with_functiongemma`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeuralRouteOutcome {
    /// Parsed and validated voice command.
    pub command: RoutedVoiceCommand,
    /// Raw model text emitted by FunctionGemma (when neural inference ran).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
    /// Honest measured neural/fallback telemetry.
    pub telemetry: NeuralTelemetry,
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

/// Live on-device Dual-Tier Neural Engine Orchestrator.
pub struct MobileNeuralRuntime {
    privacy_mode: PrivacyMode,
    residency_policy: ResidencyPolicy,
    active_tier: ModelTier,
    router_path: Option<PathBuf>,
    router_verified_fd: Option<Arc<File>>,
    router_fd_verified: bool,
    router_model_id: Option<String>,
    router_max_context: usize,
    router_max_decode_tokens: usize,
    builder_path: Option<PathBuf>,
    builder_verified_fd: Option<Arc<File>>,
    builder_1gb_path: Option<PathBuf>,
    builder_1gb_verified_fd: Option<Arc<File>>,
    builder_slq_path: Option<PathBuf>,
    builder_slq_verified_fd: Option<Arc<File>>,
    builder_fd_verified: bool,
    builder_model_id: Option<String>,
    builder_max_context: usize,
    builder_max_decode_tokens: usize,
    router_engine: Option<NativeGemma3Engine>,
    builder_engine: Option<NativeLfm3Engine>,
    builder_grammar_vocab: Option<Arc<MicroAppGrammarVocab>>,
    last_grammar_stats: GrammarMaskStats,
    cumulative_grammar_stats: GrammarMaskStats,
    isolated_gpu_guard: Option<Arc<MetalLifecycleGuard>>,
    gpu_backgrounded: bool,
}

impl std::fmt::Debug for MobileNeuralRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileNeuralRuntime")
            .field("privacy_mode", &self.privacy_mode)
            .field("residency_policy", &self.residency_policy)
            .field("active_tier", &self.active_tier)
            .field("router_loaded", &self.router_engine.is_some())
            .field("router_fd_verified", &self.router_fd_verified)
            .field("builder_loaded", &self.builder_engine.is_some())
            .field("builder_fd_verified", &self.builder_fd_verified)
            .field("builder_available", &self.builder_verified_fd.is_some())
            .field("router_max_context", &self.router_max_context)
            .field("router_max_decode_tokens", &self.router_max_decode_tokens)
            .field("builder_max_context", &self.builder_max_context)
            .field("builder_max_decode_tokens", &self.builder_max_decode_tokens)
            .field(
                "grammar_vocab_cached",
                &self.builder_grammar_vocab.is_some(),
            )
            .field("last_grammar_stats", &self.last_grammar_stats)
            .field("gpu_backgrounded", &self.gpu_backgrounded)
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
            router_verified_fd: None,
            router_fd_verified: false,
            router_model_id: None,
            router_max_context: ROUTER_MAX_CONTEXT,
            router_max_decode_tokens: 128,
            builder_path: None,
            builder_verified_fd: None,
            builder_1gb_path: None,
            builder_1gb_verified_fd: None,
            builder_slq_path: None,
            builder_slq_verified_fd: None,
            builder_fd_verified: false,
            builder_model_id: None,
            builder_max_context: 8_192,
            builder_max_decode_tokens: 1_400,
            router_engine: None,
            builder_engine: None,
            builder_grammar_vocab: None,
            last_grammar_stats: GrammarMaskStats::default(),
            cumulative_grammar_stats: GrammarMaskStats::default(),
            isolated_gpu_guard: None,
            gpu_backgrounded: false,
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

    /// Construct a runtime pre-populated with synthetic/unverified test engines.
    ///
    /// Per `P1 #7`, `router_fd_verified` and `builder_fd_verified` are `false` unless loaded
    /// through an FD-verified descriptor, so `is_neural_live_ready()` remains `false`.
    pub fn from_loaded_engines(
        privacy_mode: PrivacyMode,
        residency_policy: ResidencyPolicy,
        router_engine: Option<NativeGemma3Engine>,
        builder_engine: Option<NativeLfm3Engine>,
    ) -> Self {
        let router_model_id = router_engine.as_ref().map(|e| e.model_id().to_string());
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
            router_verified_fd: None,
            router_fd_verified: false,
            router_model_id,
            router_max_context: ROUTER_MAX_CONTEXT,
            router_max_decode_tokens: 128,
            builder_path: None,
            builder_verified_fd: None,
            builder_1gb_path: None,
            builder_1gb_verified_fd: None,
            builder_slq_path: None,
            builder_slq_verified_fd: None,
            builder_fd_verified: false,
            builder_model_id,
            builder_max_context,
            builder_max_decode_tokens: 1_400,
            router_engine,
            builder_engine,
            builder_grammar_vocab,
            last_grammar_stats: GrammarMaskStats::default(),
            cumulative_grammar_stats: GrammarMaskStats::default(),
            isolated_gpu_guard: Some(Arc::new(MetalLifecycleGuard::new())),
            gpu_backgrounded: false,
        }
    }

    /// Returns `true` when this runtime's Metal lifecycle guard is currently backgrounded.
    pub fn is_backgrounded(&self) -> bool {
        if let Some(guard) = &self.isolated_gpu_guard {
            self.gpu_backgrounded || guard.is_gpu_backgrounded()
        } else {
            self.gpu_backgrounded || is_gpu_backgrounded()
        }
    }

    /// Update active privacy policy used during Micro-App validation.
    pub fn set_privacy_mode(&mut self, mode: PrivacyMode) {
        self.privacy_mode = mode;
    }

    /// Returns `true` when FunctionGemma 270M IT is loaded or has a verified open FD ready to swap in.
    pub fn has_router(&self) -> bool {
        self.router_engine.is_some() || self.router_verified_fd.is_some()
    }

    /// Returns `true` when LFM3-1.7B GSQ-RCO is loaded or has a verified open FD ready to load.
    pub fn has_builder(&self) -> bool {
        self.builder_engine.is_some() || self.builder_verified_fd.is_some()
    }

    /// Returns `true` strictly when the Tier 1 FunctionGemma router was opened and SHA-256-verified
    /// via a pinned file descriptor without path reopen (`P1 #6` / `P1 #7`).
    pub const fn is_router_fd_verified(&self) -> bool {
        self.router_fd_verified
    }

    /// Returns `true` strictly when the Tier 2 LFM3-1.7B builder was opened and SHA-256-verified
    /// via a pinned file descriptor without path reopen (`P1 #6`).
    pub const fn is_builder_fd_verified(&self) -> bool {
        self.builder_fd_verified
    }

    /// Honest `NeuralLive` readiness check (`P1 #7` / `AGENTS.md` Rule 3):
    /// strictly requires `router_fd_verified == true`, a loaded or FD-pinned router, and foreground state.
    pub fn is_neural_live_ready(&self) -> bool {
        self.router_fd_verified
            && (self.router_engine.is_some() || self.router_verified_fd.is_some())
            && !self.is_backgrounded()
    }

    /// Returns `true` when the Tier 1 FunctionGemma engine is currently resident in RAM.
    pub fn is_router_loaded(&self) -> bool {
        self.router_engine.is_some()
    }

    /// Returns `true` when the Tier 2 LFM3-1.7B builder engine is currently resident in RAM.
    pub fn is_builder_loaded(&self) -> bool {
        self.builder_engine.is_some()
    }

    /// Current RAM residency policy.
    pub const fn residency_policy(&self) -> ResidencyPolicy {
        self.residency_policy
    }

    /// Current active model tier.
    pub const fn active_tier(&self) -> ModelTier {
        self.active_tier
    }

    /// Current configured maximum context window for the Tier 1 router.
    pub const fn router_max_context(&self) -> usize {
        self.router_max_context
    }

    /// Current configured maximum decode token budget for the Tier 1 router.
    pub const fn router_max_decode_tokens(&self) -> usize {
        self.router_max_decode_tokens
    }

    /// Current configured maximum context window for the Tier 2 builder.
    pub const fn builder_max_context(&self) -> usize {
        self.builder_max_context
    }

    /// Current configured maximum decode token budget for the Tier 2 builder.
    pub const fn builder_max_decode_tokens(&self) -> usize {
        self.builder_max_decode_tokens
    }

    /// Current verified Tier 1 router model identifier, if discovered or loaded.
    pub fn router_model_id(&self) -> Option<&str> {
        self.router_model_id.as_deref()
    }

    /// Current verified Tier 2 builder model identifier, if discovered or loaded.
    pub fn builder_model_id(&self) -> Option<&str> {
        self.builder_model_id.as_deref()
    }

    /// Update the configured Tier 2 builder context window (clamped to safe mobile bounds)
    /// and proportionately clamp decode token budgets (`P1 #5`).
    pub fn set_builder_max_context(&mut self, ctx_size: usize) {
        self.builder_max_context = ctx_size.clamp(2_048, 32_768);
        let max_safe_decode = (self.builder_max_context / 4).clamp(256, 1_400);
        if self.builder_max_decode_tokens > max_safe_decode {
            self.builder_max_decode_tokens = max_safe_decode;
        }
    }

    /// Explicitly clamp Tier 1 and Tier 2 decode token budgets (`P1 #5`).
    pub fn set_decode_token_clamps(&mut self, router_max_decode: usize, builder_max_decode: usize) {
        self.router_max_decode_tokens = router_max_decode.clamp(16, 256);
        self.builder_max_decode_tokens = builder_max_decode.clamp(128, 2_048);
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
        self.residency_policy = if device.total_ram_mb <= 4_096 || device.available_ram_mb < 1_600 {
            ResidencyPolicy::SingleResidentSwap
        } else {
            ResidencyPolicy::DualResident
        };
        self.router_max_context = ROUTER_MAX_CONTEXT.min(plan.max_context_tokens.max(2_048));
        self.builder_max_context = plan.max_context_tokens.clamp(2_048, 32_768);
        match device.thermal_state {
            ThermalState::Nominal | ThermalState::Fair => {
                self.router_max_decode_tokens = 128;
                self.builder_max_decode_tokens = 1_400.min((self.builder_max_context / 3).max(512));
            }
            ThermalState::Serious => {
                self.router_max_decode_tokens = 64;
                self.builder_max_decode_tokens = 768;
            }
            ThermalState::Critical => {
                self.router_max_context = 2_048;
                self.builder_max_context = 2_048;
                self.router_max_decode_tokens = 32;
                self.builder_max_decode_tokens = 384;
            }
        }
        self.privacy_mode = ledger.privacy_mode;

        // Release any previously loaded engines before switching directories.
        self.unload_all();

        let mut verified_badges = Vec::new();
        let mut warnings = Vec::new();

        // 1. Discover & FD-pin SHA-256-verify Tier 1 Router (`O_CLOEXEC | O_NOFOLLOW`, zero path reopen; `P1 #6`).
        let router_candidate = models_dir.join(ROUTER_GGUF_FILENAME);
        if router_candidate.exists() || router_candidate.symlink_metadata().is_ok() {
            let (badge, verified_file) =
                open_and_verify_pinned_model_fd(TIER1_ROUTER_MODEL_ID, &router_candidate)?;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.router_path = Some(router_candidate);
            self.router_verified_fd = Some(Arc::new(verified_file));
            self.router_fd_verified = true;
            self.router_model_id = Some(TIER1_ROUTER_MODEL_ID.to_string());
        } else {
            warnings.push(format!(
                "Tier 1 router GGUF '{ROUTER_GGUF_FILENAME}' not found in {}",
                models_dir.display()
            ));
        }

        // 2. Discover & FD-pin SHA-256-verify both Tier 2 Builder variants if present so
        //    `switch_model_tier` and `SingleResidentSwap` reload strictly from verified open FDs!
        let slq_candidate = models_dir.join(BUILDER_SLQ_GGUF_FILENAME);
        let gsq_1gb_candidate = models_dir.join(BUILDER_1GB_GGUF_FILENAME);

        if gsq_1gb_candidate.exists() || gsq_1gb_candidate.symlink_metadata().is_ok() {
            let (badge, verified_file) =
                open_and_verify_pinned_model_fd(TIER2_BUILDER_MODEL_ID, &gsq_1gb_candidate)?;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.builder_1gb_path = Some(gsq_1gb_candidate);
            self.builder_1gb_verified_fd = Some(Arc::new(verified_file));
        }
        if slq_candidate.exists() || slq_candidate.symlink_metadata().is_ok() {
            let (badge, verified_file) =
                open_and_verify_pinned_model_fd(TIER2_SLQ_BUILDER_MODEL_ID, &slq_candidate)?;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.builder_slq_path = Some(slq_candidate);
            self.builder_slq_verified_fd = Some(Arc::new(verified_file));
        }

        let chosen_builder =
            if device.total_ram_mb >= 8_192 && self.builder_slq_verified_fd.is_some() {
                self.builder_slq_verified_fd.clone().map(|fd| {
                    (
                        TIER2_SLQ_BUILDER_MODEL_ID,
                        self.builder_slq_path.clone(),
                        fd,
                        ModelTier::Tier2BuilderSlq1_6Gb,
                    )
                })
            } else if let Some(fd) = self.builder_1gb_verified_fd.clone() {
                Some((
                    TIER2_BUILDER_MODEL_ID,
                    self.builder_1gb_path.clone(),
                    fd,
                    ModelTier::Tier2Builder1Gb,
                ))
            } else {
                self.builder_slq_verified_fd.clone().map(|fd| {
                    (
                        TIER2_SLQ_BUILDER_MODEL_ID,
                        self.builder_slq_path.clone(),
                        fd,
                        ModelTier::Tier2BuilderSlq1_6Gb,
                    )
                })
            };

        if let Some((builder_id, builder_path, builder_fd, tier)) = chosen_builder {
            self.builder_path = builder_path;
            self.builder_verified_fd = Some(builder_fd);
            self.builder_fd_verified = true;
            self.builder_model_id = Some(builder_id.to_string());
            self.active_tier = tier;
        } else {
            self.active_tier = ModelTier::Tier1RouterOnly;
            self.builder_fd_verified = false;
            warnings.push(format!(
                "Tier 2 builder GGUF ('{BUILDER_1GB_GGUF_FILENAME}' or '{BUILDER_SLQ_GGUF_FILENAME}') not found in {}",
                models_dir.display()
            ));
        }

        // 3. Eagerly load FunctionGemma 270M IT from the verified pinned FD in DualResident mode.
        if self.residency_policy == ResidencyPolicy::DualResident
            && self.router_verified_fd.is_some()
        {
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
            router_backend,
            builder_available: self.builder_verified_fd.is_some() || self.builder_engine.is_some(),
            builder_loaded: self.builder_engine.is_some(),
            builder_model_id: self.builder_model_id.clone(),
            builder_backend,
            kv_precision: MOBILE_KV_PRECISION.to_string(),
            builder_max_context: self.builder_max_context,
            router_fd_verified: self.router_fd_verified,
            builder_fd_verified: self.builder_fd_verified,
            neural_live_ready: self.is_neural_live_ready(),
            verified_badges,
            warnings,
        })
    }

    /// Eagerly preload the Tier 2 LFM3-1.7B GSQ-RCO builder into RAM (useful for
    /// benchmarks or warming GPU shaders before the first voice build).
    pub fn preload_builder(&mut self) -> Result<String, NeuralError> {
        self.ensure_builder_loaded()?;
        let backend = self
            .builder_engine
            .as_ref()
            .map(|e| NativeCausalModel::compute_backend(e).as_str().to_string())
            .unwrap_or_else(|| "unavailable".to_string());
        Ok(backend)
    }

    /// Route a voice transcript using the live on-device FunctionGemma 270M IT GGUF
    /// engine (with honest fallback to the deterministic router if weights are absent,
    /// router FD is unverified, GPU is backgrounded, or model output fails strict tool parsing).
    pub fn route_voice_with_functiongemma(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        installed_app_ids: &[String],
    ) -> Result<NeuralRouteOutcome, NeuralError> {
        self.route_voice_with_functiongemma_cancellable(
            transcript,
            active_app_id,
            installed_app_ids,
            None,
        )
    }

    /// Cancellable on-device FunctionGemma 270M IT voice routing (`P1 #5` & `P1 #7`).
    ///
    /// - Strictly requires `self.router_fd_verified == true` before claiming `InferenceMode::NeuralLive` (`P1 #7`).
    /// - Checks `cancel` before prefill, inside native prefill, and on every decode token (`P1 #5`),
    ///   returning `Err(NeuralError::Cancelled)` immediately if cancelled.
    pub fn route_voice_with_functiongemma_cancellable(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        installed_app_ids: &[String],
        cancel: Option<&AtomicBool>,
    ) -> Result<NeuralRouteOutcome, NeuralError> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(NeuralError::Cancelled(
                "voice routing cancelled before prefill".to_string(),
            ));
        }
        let trimmed = transcript.trim();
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
        if !self.router_fd_verified {
            return Ok(deterministic_route_fallback(
                trimmed,
                active_app_id,
                installed_app_ids,
                "FunctionGemma 270M router lacks verified pinned file descriptor (router_fd_verified == false)"
                    .to_string(),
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
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(NeuralError::Cancelled(
                "voice routing cancelled after engine load".to_string(),
            ));
        }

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
        let mut prompt = format_chat_prompt_for_arch("gemma3", &messages, Some(&tools_val));
        // Prime FunctionGemma `tool_choice = "required"` right after `<start_of_turn>model\n`.
        const FG_PRIME: &str = "<start_function_call>call:";
        prompt.push_str(FG_PRIME);

        let app_in_foreground = !self.is_backgrounded();
        let max_decode = self.router_max_decode_tokens.clamp(16, 256);
        let engine = self
            .router_engine
            .as_mut()
            .ok_or_else(|| NeuralError::Engine("FunctionGemma engine missing".to_string()))?;

        let mut streamed = String::new();
        let never_cancel = AtomicBool::new(false);
        let cancel_flag = cancel.unwrap_or(&never_cancel);
        let mut on_piece = |piece: &str| -> bool {
            if cancel_flag.load(Ordering::Acquire) {
                return false;
            }
            streamed.push_str(piece);
            !streamed.contains("<end_function_call>") && !streamed.contains("<end_of_turn>")
        };

        let gen_res = NativeCausalModel::generate_streaming_cancellable(
            engine,
            &prompt,
            max_decode,
            0.0,
            40,
            0.95,
            42,
            true,
            cancel_flag,
            None,
            &mut on_piece,
        );

        let (stream_res, reused_prefix) = match gen_res {
            Ok(pair) => {
                if cancel_flag.load(Ordering::Acquire) {
                    return Err(NeuralError::Cancelled(
                        "voice routing cancelled during decode".to_string(),
                    ));
                }
                pair
            }
            Err(err) => {
                if let Some(NativeInferenceError::Cancelled(reason)) =
                    err.downcast_ref::<NativeInferenceError>()
                {
                    return Err(NeuralError::Cancelled(format!(
                        "voice routing cancelled during native prefill/decode: {reason}"
                    )));
                }
                if cancel_flag.load(Ordering::Acquire) {
                    return Err(NeuralError::Cancelled(
                        "voice routing cancelled".to_string(),
                    ));
                }
                warn!(error = %err, "FunctionGemma inference error; falling back to deterministic router");
                return Ok(deterministic_route_fallback(
                    trimmed,
                    active_app_id,
                    installed_app_ids,
                    format!("FunctionGemma runtime error: {err}"),
                ));
            }
        };

        let full_output = format!("{FG_PRIME}{}", stream_res.text);
        let backend_label = engine.compute_backend().as_str().to_string();
        let model_label = self
            .router_model_id
            .clone()
            .unwrap_or_else(|| engine.model_id().to_string());

        match parse_functiongemma_tool_call_strict(&full_output, trimmed) {
            Ok(mut cmd) => {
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
                        "FunctionGemma hallucinated pair_lan_node without LAN/URL intent (raw: {full_output})"
                    ))
                } else if matches!(
                    cmd.tool,
                    MobileToolName::EditMicroApp
                        | MobileToolName::RollbackMicroApp
                        | MobileToolName::RunMicroAppAction
                ) && installed_app_ids.is_empty()
                {
                    Some(format!(
                        "FunctionGemma selected {} with no installed micro-apps (raw: {full_output})",
                        cmd.tool.as_str()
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
                        "FunctionGemma omitted required action_id on run_micro_app_action (raw: {full_output})"
                    ))
                } else {
                    None
                };
                if let Some(reason) = invalid_reason {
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
                let router_kv_label = format!("{:?}", engine.kv_stats().precision);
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
                };
                Ok(NeuralRouteOutcome {
                    command: cmd,
                    raw_output: Some(full_output),
                    telemetry,
                })
            }
            Err(parse_err) => {
                warn!(
                    error = %parse_err,
                    raw = %full_output,
                    "FunctionGemma emitted unparseable tool call; falling back deterministically"
                );
                let mut fb = deterministic_route_fallback(
                    trimmed,
                    active_app_id,
                    installed_app_ids,
                    format!("FunctionGemma output failed tool parse: {parse_err}"),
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
    pub fn synthesize_micro_app_with_lfm3<F>(
        &mut self,
        prompt: &str,
        existing_bundle: Option<&MicroAppBundle>,
        mut on_token: F,
    ) -> Result<NeuralBuildOutcome, NeuralError>
    where
        F: FnMut(&str),
    {
        self.synthesize_micro_app_with_lfm3_cancellable(prompt, existing_bundle, None, |piece| {
            on_token(piece);
            Ok(true)
        })
    }

    /// Cancellable Micro-App synthesis/editing using LFM3-1.7B GSQ-RCO (`P1 #5`, `P1 #6`, `P1 #7`).
    ///
    /// - Checks `cancel` and `self.is_backgrounded()` before prefill, immediately post-prefill,
    ///   on every decoded UTF-8 chunk, and before the bounded self-repair retry.
    /// - If `on_token_v2(chunk)` returns `Ok(false)` (clean user cancel) or `Err(reason)` (callback error),
    ///   aborts immediately and returns `Err(NeuralError::Cancelled)` without running self-repair.
    /// - Enforces active `builder_max_decode_tokens` and `builder_max_context` thermal/memory clamps.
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
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(NeuralError::Cancelled(
                "LFM3 synthesis cancelled before start".to_string(),
            ));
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
        if !self.builder_fd_verified {
            return Err(NeuralError::BuilderUnavailable(
                "LFM3-1.7B builder lacks verified pinned file descriptor (builder_fd_verified == false)"
                    .to_string(),
            ));
        }
        self.ensure_builder_loaded()?;
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(NeuralError::Cancelled(
                "LFM3 synthesis cancelled after builder load".to_string(),
            ));
        }

        let privacy_mode = self.privacy_mode;
        let model_label = self
            .builder_model_id
            .clone()
            .unwrap_or_else(|| TIER2_BUILDER_MODEL_ID.to_string());

        let system_content = format!(
            "{COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT}\n\nCompact valid example:\n{COMPACT_BUILDER_EXAMPLE_JSON}"
        );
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
                MOBILE_KV_PRECISION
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

        let max_decode_budget = self
            .builder_max_decode_tokens
            .min(self.builder_max_context.saturating_sub(512).max(128));
        let gpu_guard = self.isolated_gpu_guard.clone();
        let never_cancel = AtomicBool::new(false);
        let cancel_flag = cancel.unwrap_or(&never_cancel);

        let engine = self
            .builder_engine
            .as_mut()
            .ok_or_else(|| NeuralError::BuilderUnavailable("LFM3 engine missing".to_string()))?;
        let backend_label = NativeCausalModel::compute_backend(engine)
            .as_str()
            .to_string();

        // Attempt 1 with schema-guided JSON/enum token-mask decoding (temp = 0.2, clamped max_tokens).
        let mut grammar_mask = MicroAppGrammarMask::new(grammar_vocab);
        let (res1, reused1) = run_lfm3_json_generation_cancellable(
            engine,
            &chat_prompt,
            max_decode_budget,
            0.2,
            42,
            &mut grammar_mask,
            cancel_flag,
            gpu_guard.as_deref(),
            &mut on_token_v2,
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
                        kv_precision: MOBILE_KV_PRECISION.to_string(),
                        prompt_tokens: res1.prompt_tokens,
                        reused_prefix_tokens: reused1,
                        generated_tokens: res1.token_ids.len(),
                        prefill_ms: res1.prefill_ms,
                        decode_ms: res1.decode_ms,
                        prompt_tps: res1.prompt_tps,
                        decode_tps: res1.decode_tps,
                        repair_attempts: 0,
                        fallback_reason: None,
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

        if cancel_flag.load(Ordering::Acquire) || self.is_backgrounded() {
            return Err(NeuralError::Cancelled(
                "LFM3 synthesis cancelled before self-repair retry".to_string(),
            ));
        }

        // Bounded Self-Repair Loop (max 1 retry feeding back exact typed validation error).
        info!(error = %first_err, "LFM3 builder attempt 1 failed validation; running 1 bounded self-repair turn");
        let repair_messages = vec![
            NativeChatMessage::new("system", system_content),
            NativeChatMessage::new("user", user_content),
            NativeChatMessage::new("assistant", out1),
            NativeChatMessage::new(
                "user",
                format!(
                    "Your previous JSON failed strict validation with error:\n{first_err}\n\
                     Output ONLY the corrected, complete MicroAppBundle JSON object with no prose or markdown fences."
                ),
            ),
        ];
        let mut repair_prompt = format_chat_prompt_for_arch("lfm3", &repair_messages, None);
        repair_prompt.push_str(LFM3_JSON_PRIME);

        let engine = self
            .builder_engine
            .as_mut()
            .ok_or_else(|| NeuralError::BuilderUnavailable("LFM3 engine missing".to_string()))?;
        grammar_mask.reset();
        let (res2, reused2) = run_lfm3_json_generation_cancellable(
            engine,
            &repair_prompt,
            max_decode_budget,
            0.0,
            43,
            &mut grammar_mask,
            cancel_flag,
            gpu_guard.as_deref(),
            &mut on_token_v2,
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
            kv_precision: MOBILE_KV_PRECISION.to_string(),
            prompt_tokens: res1.prompt_tokens + res2.prompt_tokens,
            reused_prefix_tokens: reused1 + reused2,
            generated_tokens: total_gen_tokens,
            prefill_ms: res1.prefill_ms + res2.prefill_ms,
            decode_ms: total_decode_ms,
            prompt_tps: res2.prompt_tps,
            decode_tps: combined_decode_tps,
            repair_attempts: 1,
            fallback_reason: None,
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

    /// Real OS Background lifecycle hook:
    /// - Pauses Metal GPU command submission via [`pause_gpu_for_background`] (or isolated guard)
    /// - Advises the kernel to release clean mmap weight pages on any loaded engines.
    pub fn on_background(&mut self) -> NeuralLifecycleReport {
        if let Some(guard) = &self.isolated_gpu_guard {
            guard.pause_gpu_for_background();
        } else if self.has_router() || self.has_builder() {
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
        NeuralLifecycleReport {
            gpu_backgrounded: true,
            weight_pages_released: released,
            builder_evicted: false,
            router_kv_reset: false,
        }
    }

    /// Real OS MemoryWarning lifecycle hook:
    /// - Evicts the heavy LFM3-1.7B builder (`Option::take()` + GPU/RAM buffer drop)
    /// - Trims FunctionGemma 270M KV cache via `reset_kv()`
    /// - Resets active tier to [`ModelTier::Tier1RouterOnly`].
    pub fn on_memory_warning(&mut self) -> NeuralLifecycleReport {
        self.router_max_context = self.router_max_context.min(2_048);
        self.router_max_decode_tokens = self.router_max_decode_tokens.min(64);
        self.builder_max_context = self.builder_max_context.min(4_096);
        self.builder_max_decode_tokens = self.builder_max_decode_tokens.min(512);
        let mut weight_pages_released = false;
        let builder_evicted = if let Some(builder) = self.builder_engine.take() {
            weight_pages_released |= builder.advise_release_weight_pages();
            drop(builder);
            self.builder_grammar_vocab = None;
            true
        } else {
            false
        };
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

    /// Real OS ThermalChange lifecycle hook (`P1 #5`):
    /// - `ThermalState::Nominal | Fair`: restores normal mobile decode token clamps (`128` / `1400`).
    /// - `ThermalState::Serious`: halves `builder_max_context` (min 4096), clamps decode budgets
    ///   (`router <= 64`, `builder <= 768`), and trims builder KV cache.
    /// - `ThermalState::Critical`: clamps `router_max_context = 2048`, `builder_max_context = 2048`,
    ///   `router_max_decode_tokens = 32`, `builder_max_decode_tokens = 384`, evicts Tier 2 builder,
    ///   resets router KV, and downgrades `active_tier` to [`ModelTier::Tier1RouterOnly`].
    pub fn on_thermal_change(&mut self, thermal: ThermalState) -> NeuralLifecycleReport {
        match thermal {
            ThermalState::Nominal | ThermalState::Fair => {
                self.router_max_context = ROUTER_MAX_CONTEXT;
                self.router_max_decode_tokens = 128;
                self.builder_max_decode_tokens = 1_400.min((self.builder_max_context / 3).max(512));
                NeuralLifecycleReport {
                    gpu_backgrounded: self.gpu_backgrounded,
                    weight_pages_released: false,
                    builder_evicted: false,
                    router_kv_reset: false,
                }
            }
            ThermalState::Serious => {
                self.builder_max_context = (self.builder_max_context / 2).max(4_096);
                self.router_max_decode_tokens = self.router_max_decode_tokens.min(64);
                self.builder_max_decode_tokens = self.builder_max_decode_tokens.min(768);
                let mut weight_pages_released = false;
                if let Some(builder) = self.builder_engine.as_mut() {
                    builder.reset_kv();
                    weight_pages_released |= builder.advise_release_weight_pages();
                }
                NeuralLifecycleReport {
                    gpu_backgrounded: self.gpu_backgrounded,
                    weight_pages_released,
                    builder_evicted: false,
                    router_kv_reset: false,
                }
            }
            ThermalState::Critical => {
                self.router_max_context = 2_048;
                self.builder_max_context = 2_048;
                self.router_max_decode_tokens = 32;
                self.builder_max_decode_tokens = 384;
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
        let plan = plan_mobile_runtime(device);

        match requested_tier {
            ModelTier::Tier1RouterOnly => {
                if let Some(builder) = self.builder_engine.take() {
                    let _ = builder.advise_release_weight_pages();
                }
                self.builder_grammar_vocab = None;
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
                if device.thermal_state == ThermalState::Critical {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate tier2_builder_1gb under Critical thermal posture"
                            .to_string(),
                    });
                }
                if device.total_ram_mb <= 4_096 || device.available_ram_mb < 2_048 {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: format!(
                            "insufficient RAM for tier2_builder_1gb (total={} MiB, available={} MiB; requires >4096 total and >=2048 available)",
                            device.total_ram_mb, device.available_ram_mb
                        ),
                    });
                }
                let has_1gb_loaded = self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::model_id(e) == TIER2_BUILDER_MODEL_ID);
                if self.builder_1gb_verified_fd.is_none() && !has_1gb_loaded {
                    return Err(NeuralError::BuilderUnavailable(format!(
                        "verified Tier 2 1GB builder weights ({BUILDER_1GB_GGUF_FILENAME}) are not present"
                    )));
                }
                if let Some(fd) = self.builder_1gb_verified_fd.clone() {
                    if !has_1gb_loaded {
                        if let Some(prev) = self.builder_engine.take() {
                            let _ = prev.advise_release_weight_pages();
                        }
                        self.builder_grammar_vocab = None;
                    }
                    self.builder_path = self.builder_1gb_path.clone();
                    self.builder_verified_fd = Some(fd);
                    self.builder_fd_verified = true;
                }
                self.builder_model_id = Some(TIER2_BUILDER_MODEL_ID.to_string());
                self.builder_max_context = plan.max_context_tokens.clamp(4_096, 32_768);
                if device.thermal_state == ThermalState::Serious {
                    self.builder_max_context = (self.builder_max_context / 2).max(4_096);
                    self.builder_max_decode_tokens = self.builder_max_decode_tokens.min(768);
                }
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
                if device.thermal_state == ThermalState::Critical {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: "cannot activate tier2_builder_slq under Critical thermal posture"
                            .to_string(),
                    });
                }
                if device.total_ram_mb <= 6_144 || device.available_ram_mb < 3_072 {
                    return Err(NeuralError::TierSwitchRejected {
                        reason: format!(
                            "insufficient RAM for tier2_builder_slq (total={} MiB, available={} MiB; requires >6144 total and >=3072 available)",
                            device.total_ram_mb, device.available_ram_mb
                        ),
                    });
                }
                let has_slq_loaded = self
                    .builder_engine
                    .as_ref()
                    .is_some_and(|e| NativeCausalModel::model_id(e) == TIER2_SLQ_BUILDER_MODEL_ID);
                if self.builder_slq_verified_fd.is_none() && !has_slq_loaded {
                    return Err(NeuralError::BuilderUnavailable(format!(
                        "verified Tier 2 SLQ builder weights ({BUILDER_SLQ_GGUF_FILENAME}) are not present"
                    )));
                }
                if let Some(fd) = self.builder_slq_verified_fd.clone() {
                    if !has_slq_loaded {
                        if let Some(prev) = self.builder_engine.take() {
                            let _ = prev.advise_release_weight_pages();
                        }
                        self.builder_grammar_vocab = None;
                    }
                    self.builder_path = self.builder_slq_path.clone();
                    self.builder_verified_fd = Some(fd);
                    self.builder_fd_verified = true;
                }
                self.builder_model_id = Some(TIER2_SLQ_BUILDER_MODEL_ID.to_string());
                self.builder_max_context = plan.max_context_tokens.clamp(4_096, 32_768);
                if device.thermal_state == ThermalState::Serious {
                    self.builder_max_context = (self.builder_max_context / 2).max(4_096);
                    self.builder_max_decode_tokens = self.builder_max_decode_tokens.min(768);
                }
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
                self.active_tier = ModelTier::PairedLanOffload;
                Ok(ModelTierSwitchReport {
                    active_tier: self.active_tier,
                    previous_tier,
                    router_loaded: self.router_engine.is_some(),
                    builder_loaded: self.builder_engine.is_some(),
                    builder_model_id: self.builder_model_id.clone(),
                    router_kv_precision: format!("{ROUTER_KV_PRECISION:?}"),
                    builder_kv_precision: MOBILE_KV_PRECISION.to_string(),
                    builder_max_context: self.builder_max_context,
                    notes: "Switched to paired private LAN offload (AllowPrivateLanPairing)."
                        .to_string(),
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
            _ => {
                return Err(NeuralError::TierSwitchRejected {
                    reason: format!("unknown mobile model tier or slug '{trimmed}'"),
                });
            }
        };
        self.switch_model_tier(tier, device, ledger)
    }

    /// Real OS Foreground lifecycle hook:
    /// - Resumes Metal GPU command submission via [`resume_gpu_from_background`] (or isolated guard).
    pub fn on_foreground(&mut self) -> NeuralLifecycleReport {
        if let Some(guard) = &self.isolated_gpu_guard {
            guard.resume_gpu_from_background();
        } else if self.has_router() || self.has_builder() {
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

    /// Unload all resident neural engines, close pinned FDs, and release mmap pages.
    pub fn unload_all(&mut self) {
        if let Some(builder) = self.builder_engine.take() {
            let _ = builder.advise_release_weight_pages();
        }
        self.builder_grammar_vocab = None;
        if let Some(router) = self.router_engine.take() {
            let _ = router.advise_release_weight_pages();
        }
        self.active_tier = ModelTier::Tier1RouterOnly;
        self.router_path = None;
        self.router_verified_fd = None;
        self.router_fd_verified = false;
        self.router_model_id = None;
        self.builder_path = None;
        self.builder_verified_fd = None;
        self.builder_1gb_path = None;
        self.builder_1gb_verified_fd = None;
        self.builder_slq_path = None;
        self.builder_slq_verified_fd = None;
        self.builder_fd_verified = false;
        self.builder_model_id = None;
    }

    fn ensure_router_loaded(&mut self) -> Result<(), NeuralError> {
        if self.router_engine.is_some() {
            return Ok(());
        }
        let Some(verified_fd) = self.router_verified_fd.clone() else {
            return Err(NeuralError::Engine(
                "no verified FunctionGemma router GGUF file descriptor".to_string(),
            ));
        };
        if self.residency_policy == ResidencyPolicy::SingleResidentSwap {
            if let Some(builder) = self.builder_engine.take() {
                let _ = builder.advise_release_weight_pages();
            }
            self.builder_grammar_vocab = None;
        }
        let gguf = load_gguf_from_verified_fd(&verified_fd, "FunctionGemma 270M")?;
        let engine = NativeGemma3Engine::from_gguf_with_kv(
            gguf,
            self.router_max_context,
            Some(ROUTER_KV_PRECISION),
        )
        .map_err(|e| NeuralError::Engine(format!("FunctionGemma load failed: {e}")))?;
        self.router_engine = Some(engine);
        Ok(())
    }

    fn ensure_builder_loaded(&mut self) -> Result<(), NeuralError> {
        if self.builder_engine.is_some() {
            if self.builder_grammar_vocab.is_none() {
                if let Some(engine) = &self.builder_engine {
                    self.builder_grammar_vocab = Some(Arc::new(
                        MicroAppGrammarVocab::from_tokenizer(engine.tokenizer()),
                    ));
                }
            }
            return Ok(());
        }
        let Some(verified_fd) = self.builder_verified_fd.clone() else {
            return Err(NeuralError::BuilderUnavailable(
                "no verified LFM3-1.7B builder GGUF file descriptor".to_string(),
            ));
        };
        if self.residency_policy == ResidencyPolicy::SingleResidentSwap {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
        }
        let model_id = self
            .builder_model_id
            .clone()
            .unwrap_or_else(|| TIER2_BUILDER_MODEL_ID.to_string());
        let gguf = load_gguf_from_verified_fd(&verified_fd, &model_id)?;
        let engine = NativeLfm3Engine::from_gguf_with_kv(
            gguf,
            self.builder_max_context,
            Some(KvPrecision::RotatedQ4_0),
            model_id,
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B load failed: {e}")))?;
        let grammar_vocab = Arc::new(MicroAppGrammarVocab::from_tokenizer(engine.tokenizer()));
        self.builder_grammar_vocab = Some(grammar_vocab);
        self.builder_engine = Some(engine);
        Ok(())
    }
}

/// Construct a [`GgufModelFile`] directly from an already-verified open [`File`] descriptor
/// **without ever reopening the mutable filesystem path** (`P1 #6` zero-TOCTOU guarantee).
fn load_gguf_from_verified_fd(file: &File, label: &str) -> Result<GgufModelFile, NeuralError> {
    let orig_meta = file.metadata().map_err(|e| {
        NeuralError::Engine(format!("failed to stat verified FD for '{label}': {e}"))
    })?;
    if !orig_meta.file_type().is_file() {
        return Err(NeuralError::Engine(format!(
            "verified FD for '{label}' is no longer a regular file"
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        use std::os::unix::io::AsRawFd;

        let raw_fd = file.as_raw_fd();
        let orig_dev = orig_meta.dev();
        let orig_ino = orig_meta.ino();
        let orig_len = orig_meta.len();

        for fd_prefix in ["/dev/fd", "/proc/self/fd"] {
            let fd_path = PathBuf::from(format!("{fd_prefix}/{raw_fd}"));
            if let Ok(fd_meta) = std::fs::metadata(&fd_path) {
                if fd_meta.dev() == orig_dev
                    && fd_meta.ino() == orig_ino
                    && fd_meta.len() == orig_len
                {
                    if let Ok(gguf) = GgufModelFile::open(&fd_path) {
                        return Ok(gguf);
                    }
                }
            }
        }
    }

    // Hermetic fallback (e.g. chroot without /dev/fd or non-Unix): read directly from cloned FD!
    let mut dup = file.try_clone().map_err(|e| {
        NeuralError::Engine(format!("failed to clone verified FD for '{label}': {e}"))
    })?;
    dup.seek(SeekFrom::Start(0)).map_err(|e| {
        NeuralError::Engine(format!("failed to rewind verified FD for '{label}': {e}"))
    })?;
    let mut bytes = Vec::with_capacity(orig_meta.len() as usize);
    dup.read_to_end(&mut bytes).map_err(|e| {
        NeuralError::Engine(format!(
            "failed to stream GGUF from verified FD for '{label}': {e}"
        ))
    })?;
    GgufModelFile::from_bytes(bytes)
        .map_err(|e| NeuralError::Engine(format!("GGUF parse from verified FD failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
fn run_lfm3_json_generation_cancellable<F>(
    engine: &mut NativeLfm3Engine,
    prompt: &str,
    max_tokens: usize,
    temperature: f32,
    seed: u64,
    grammar_mask: &mut MicroAppGrammarMask,
    cancel: &AtomicBool,
    gpu_guard: Option<&MetalLifecycleGuard>,
    on_token_v2: &mut F,
) -> Result<(crate::engine::NativeStreamResult, usize), NeuralError>
where
    F: FnMut(&str) -> Result<bool, String>,
{
    if cancel.load(Ordering::Acquire)
        || gpu_guard.is_some_and(MetalLifecycleGuard::is_gpu_backgrounded)
    {
        return Err(NeuralError::Cancelled(
            "LFM3 generation cancelled before prefill".to_string(),
        ));
    }

    let eog_token_id =
        (0..engine.tokenizer().vocab_size() as u32).find(|&tid| engine.tokenizer().is_eog(tid));
    let mut cancel_reason: Option<String> = None;
    let mut cancelled_in_mask = false;
    let mut accumulated = String::new();
    let mut extra_after_complete = 0usize;

    let on_piece = |piece: &str| -> bool {
        if cancel.load(Ordering::Acquire)
            || gpu_guard.is_some_and(MetalLifecycleGuard::is_gpu_backgrounded)
        {
            cancel_reason = Some("LFM3 generation cancelled mid-stream".to_string());
            return false;
        }
        match on_token_v2(piece) {
            Ok(true) => {}
            Ok(false) => {
                cancel_reason = Some("LFM3 generation cancelled by token callback".to_string());
                return false;
            }
            Err(err_msg) => {
                cancel_reason = Some(format!("token callback aborted generation: {err_msg}"));
                return false;
            }
        }
        accumulated.push_str(piece);
        if has_complete_json_object(&accumulated) {
            extra_after_complete += 1;
            return extra_after_complete < 4;
        }
        true
    };

    let gen_res = engine.generate_streaming_with_prefix_reuse_and_logit_mask(
        prompt,
        max_tokens,
        temperature,
        40,
        0.95,
        seed,
        on_piece,
        |logits, last_sampled| {
            if cancel.load(Ordering::Acquire)
                || gpu_guard.is_some_and(MetalLifecycleGuard::is_gpu_backgrounded)
            {
                cancelled_in_mask = true;
                if let Some(eog) = eog_token_id {
                    let idx = eog as usize;
                    if idx < logits.len() {
                        logits.fill(f32::NEG_INFINITY);
                        logits[idx] = 0.0;
                        return;
                    }
                }
            }
            grammar_mask.apply_logits(logits, last_sampled);
        },
    );

    if let Some(reason) = cancel_reason {
        return Err(NeuralError::Cancelled(reason));
    }
    if cancelled_in_mask
        || cancel.load(Ordering::Acquire)
        || gpu_guard.is_some_and(MetalLifecycleGuard::is_gpu_backgrounded)
    {
        return Err(NeuralError::Cancelled(
            "LFM3 generation cancelled during prefill/decode".to_string(),
        ));
    }

    gen_res.map_err(|e| NeuralError::Engine(format!("LFM3-1.7B generation failed: {e}")))
}

fn has_complete_json_object(raw: &str) -> bool {
    extract_first_json_object(raw).is_some()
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
    let telemetry = NeuralTelemetry {
        inference_mode: InferenceMode::DeterministicFallback,
        model_id: "deterministic-local-router".to_string(),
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
    };
    NeuralRouteOutcome {
        command,
        raw_output: None,
        telemetry,
    }
}

/// Build a small JSON summary of current neural runtime readiness for diagnostics.
pub fn neural_runtime_status_json(rt: &MobileNeuralRuntime) -> Value {
    json!({
        "residency_policy": rt.residency_policy(),
        "active_tier": rt.active_tier(),
        "router_loaded": rt.is_router_loaded(),
        "router_available": rt.has_router(),
        "router_fd_verified": rt.is_router_fd_verified(),
        "router_max_context": rt.router_max_context(),
        "router_max_decode_tokens": rt.router_max_decode_tokens(),
        "builder_loaded": rt.is_builder_loaded(),
        "builder_available": rt.has_builder(),
        "builder_fd_verified": rt.is_builder_fd_verified(),
        "builder_model_id": rt.builder_model_id(),
        "builder_max_context": rt.builder_max_context(),
        "builder_max_decode_tokens": rt.builder_max_decode_tokens(),
        "neural_live_ready": rt.is_neural_live_ready(),
        "grammar_vocab_cached": rt.builder_grammar_vocab.is_some(),
        "last_grammar_stats": rt.last_grammar_stats(),
        "cumulative_grammar_stats": rt.cumulative_grammar_stats(),
        "router_kv_precision": format!("{ROUTER_KV_PRECISION:?}"),
        "kv_precision": MOBILE_KV_PRECISION,
        "gpu_backgrounded": rt.is_backgrounded(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neural_live_readiness_requires_fd_verified_router_and_clamps_apply_to_runtime() {
        let mut rt = MobileNeuralRuntime::from_loaded_engines(
            PrivacyMode::SovereignDeviceOnly,
            ResidencyPolicy::DualResident,
            None,
            None,
        );
        assert!(!rt.is_router_fd_verified());
        assert!(!rt.is_neural_live_ready());
        let status = neural_runtime_status_json(&rt);
        assert_eq!(status["router_fd_verified"], false);
        assert_eq!(status["neural_live_ready"], false);

        assert_eq!(rt.builder_max_context(), 8_192);
        assert_eq!(rt.builder_max_decode_tokens(), 1_400);
        assert_eq!(rt.router_max_decode_tokens(), 128);

        rt.on_thermal_change(ThermalState::Serious);
        assert_eq!(rt.builder_max_context(), 4_096);
        assert_eq!(rt.builder_max_decode_tokens(), 768);
        assert_eq!(rt.router_max_decode_tokens(), 64);

        rt.on_thermal_change(ThermalState::Critical);
        assert_eq!(rt.builder_max_context(), 2_048);
        assert_eq!(rt.router_max_context(), 2_048);
        assert_eq!(rt.builder_max_decode_tokens(), 384);
        assert_eq!(rt.router_max_decode_tokens(), 32);

        let cancel = AtomicBool::new(true);
        let route_err = rt
            .route_voice_with_functiongemma_cancellable("log water", None, &[], Some(&cancel))
            .expect_err("tripped cancel flag must return NeuralError::Cancelled");
        assert!(matches!(route_err, NeuralError::Cancelled(_)));

        let synth_err = rt
            .synthesize_micro_app_with_lfm3_cancellable(
                "water tracker",
                None,
                Some(&cancel),
                |_| Ok(true),
            )
            .expect_err("tripped cancel flag must return NeuralError::Cancelled");
        assert!(matches!(synth_err, NeuralError::Cancelled(_)));
    }
}
