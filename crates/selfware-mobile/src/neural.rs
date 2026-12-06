//! Live On-Device Dual-Tier Neural Engine Orchestrator (`FunctionGemma 270M` + `LFM3-1.7B GSQ-RCO`).
//!
//! Coordinates the real pure-Rust GGUF engines compiled inside [`crate::engine`]
//! with strict privacy verification, honest inference-mode reporting
//! (`AGENTS.md` Rule 3), RAM-aware residency policies (`SingleResidentSwap` on
//! `<= 4 GB` phones vs `DualResident` on `>= 6 GB` devices), 4-bit
//! `RotatedQ4_0` KV caching, bounded 1-retry JSON self-repair, and real OS
//! lifecycle hooks wired directly to [`crate::engine::gpu_metal`] and
//! `advise_release_weight_pages()`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tracing::{info, warn};

use crate::engine::{
    format_chat_prompt_for_arch, is_gpu_backgrounded, pause_gpu_for_background,
    resume_gpu_from_background, KvPrecision, MetalLifecycleGuard, NativeCausalModel,
    NativeChatMessage, NativeGemma3Engine, NativeLfm3Engine,
};
use crate::grammar::{
    normalize_lfm3_bundle_json, GrammarMaskStats, MicroAppGrammarMask, MicroAppGrammarVocab,
};
use crate::micro_app::{validate_micro_app_bundle, MicroAppBundle};
use crate::privacy::{
    verify_model_file, PrivacyError, PrivacyLedger, PrivacyMode, VerifiedModelBadge,
};
use crate::voice_router::{
    extract_first_json_object, parse_functiongemma_tool_call, plan_mobile_runtime,
    route_voice_intent_deterministic_with_active, MobileDeviceProfile, MobileToolName,
    RoutedVoiceCommand, COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT, FUNCTIONGEMMA_MOBILE_TOOLS,
    MOBILE_KV_PRECISION, TIER1_ROUTER_MODEL_ID, TIER2_BUILDER_MODEL_ID, TIER2_SLQ_BUILDER_MODEL_ID,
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

/// Live on-device Dual-Tier Neural Engine Orchestrator.
pub struct MobileNeuralRuntime {
    privacy_mode: PrivacyMode,
    residency_policy: ResidencyPolicy,
    router_path: Option<PathBuf>,
    router_model_id: Option<String>,
    builder_path: Option<PathBuf>,
    builder_model_id: Option<String>,
    builder_max_context: usize,
    router_engine: Option<NativeGemma3Engine>,
    builder_engine: Option<NativeLfm3Engine>,
    builder_grammar_vocab: Option<Arc<MicroAppGrammarVocab>>,
    last_grammar_stats: GrammarMaskStats,
    cumulative_grammar_stats: GrammarMaskStats,
    isolated_gpu_guard: Option<MetalLifecycleGuard>,
    gpu_backgrounded: bool,
}

impl std::fmt::Debug for MobileNeuralRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileNeuralRuntime")
            .field("privacy_mode", &self.privacy_mode)
            .field("residency_policy", &self.residency_policy)
            .field("router_loaded", &self.router_engine.is_some())
            .field("builder_loaded", &self.builder_engine.is_some())
            .field("builder_available", &self.builder_path.is_some())
            .field("builder_max_context", &self.builder_max_context)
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
            router_path: None,
            router_model_id: None,
            builder_path: None,
            builder_model_id: None,
            builder_max_context: 8_192,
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
        rt.isolated_gpu_guard = Some(MetalLifecycleGuard::new());
        rt
    }

    /// Construct a runtime pre-populated with already-loaded synthetic or test engines
    /// (useful for deterministic unit tests exercising real inference & lifecycle hooks).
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
            router_path: None,
            router_model_id,
            builder_path: None,
            builder_model_id,
            builder_max_context,
            router_engine,
            builder_engine,
            builder_grammar_vocab,
            last_grammar_stats: GrammarMaskStats::default(),
            cumulative_grammar_stats: GrammarMaskStats::default(),
            isolated_gpu_guard: Some(MetalLifecycleGuard::new()),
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

    /// Returns `true` when FunctionGemma 270M IT is loaded or has a verified path ready to swap in.
    pub fn has_router(&self) -> bool {
        self.router_engine.is_some() || self.router_path.is_some()
    }

    /// Returns `true` when LFM3-1.7B GSQ-RCO is loaded or has a verified path ready to load.
    pub fn has_builder(&self) -> bool {
        self.builder_engine.is_some() || self.builder_path.is_some()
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
        self.builder_max_context = plan.max_context_tokens.clamp(4_096, 32_768);
        self.privacy_mode = ledger.privacy_mode;

        // Release any previously loaded engines before switching directories.
        self.unload_all();

        let mut verified_badges = Vec::new();
        let mut warnings = Vec::new();

        // 1. Discover & SHA-256-verify Tier 1 Router (FunctionGemma 270M IT UD-Q6_K_XL).
        let router_candidate = models_dir.join(ROUTER_GGUF_FILENAME);
        if router_candidate.exists() || router_candidate.symlink_metadata().is_ok() {
            let badge = verify_model_file(TIER1_ROUTER_MODEL_ID, &router_candidate)?;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.router_path = Some(router_candidate);
            self.router_model_id = Some(TIER1_ROUTER_MODEL_ID.to_string());
        } else {
            warnings.push(format!(
                "Tier 1 router GGUF '{ROUTER_GGUF_FILENAME}' not found in {}",
                models_dir.display()
            ));
        }

        // 2. Discover & SHA-256-verify Tier 2 Builder (prefer Q6_K_SLQ on >= 8 GB RAM if present).
        let slq_candidate = models_dir.join(BUILDER_SLQ_GGUF_FILENAME);
        let gsq_1gb_candidate = models_dir.join(BUILDER_1GB_GGUF_FILENAME);

        let chosen_builder = if device.total_ram_mb >= 8_192
            && (slq_candidate.exists() || slq_candidate.symlink_metadata().is_ok())
        {
            Some((TIER2_SLQ_BUILDER_MODEL_ID, slq_candidate))
        } else if gsq_1gb_candidate.exists() || gsq_1gb_candidate.symlink_metadata().is_ok() {
            Some((TIER2_BUILDER_MODEL_ID, gsq_1gb_candidate))
        } else if slq_candidate.exists() || slq_candidate.symlink_metadata().is_ok() {
            Some((TIER2_SLQ_BUILDER_MODEL_ID, slq_candidate))
        } else {
            None
        };

        if let Some((builder_id, builder_path)) = chosen_builder {
            let badge = verify_model_file(builder_id, &builder_path)?;
            ledger.register_verified_model(badge.clone());
            verified_badges.push(badge);
            self.builder_path = Some(builder_path);
            self.builder_model_id = Some(builder_id.to_string());
        } else {
            warnings.push(format!(
                "Tier 2 builder GGUF ('{BUILDER_1GB_GGUF_FILENAME}' or '{BUILDER_SLQ_GGUF_FILENAME}') not found in {}",
                models_dir.display()
            ));
        }

        // 3. Eagerly load FunctionGemma 270M IT in DualResident mode (keeping LFM3-1.7B lazy
        //    to minimize cold-start latency & RSS until a build/edit request arrives).
        if self.residency_policy == ResidencyPolicy::DualResident && self.router_path.is_some() {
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
            builder_available: self.builder_path.is_some() || self.builder_engine.is_some(),
            builder_loaded: self.builder_engine.is_some(),
            builder_model_id: self.builder_model_id.clone(),
            builder_backend,
            kv_precision: MOBILE_KV_PRECISION.to_string(),
            builder_max_context: self.builder_max_context,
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
    /// GPU is backgrounded, or model output fails strict tool parsing).
    pub fn route_voice_with_functiongemma(
        &mut self,
        transcript: &str,
        active_app_id: Option<&str>,
        installed_app_ids: &[String],
    ) -> Result<NeuralRouteOutcome, NeuralError> {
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

        if let Err(err) = self.ensure_router_loaded() {
            return Ok(deterministic_route_fallback(
                trimmed,
                active_app_id,
                installed_app_ids,
                format!("failed to load FunctionGemma router: {err}"),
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

        let engine = self
            .router_engine
            .as_mut()
            .ok_or_else(|| NeuralError::Engine("FunctionGemma engine missing".to_string()))?;

        let mut streamed = String::new();
        let mut on_piece = |piece: &str| -> bool {
            streamed.push_str(piece);
            !streamed.contains("<end_function_call>") && !streamed.contains("<end_of_turn>")
        };

        let gen_res = NativeCausalModel::generate_streaming_with_prefix_reuse(
            engine,
            &prompt,
            128,
            0.0,
            40,
            0.95,
            42,
            &mut on_piece,
        );

        let (stream_res, reused_prefix) = match gen_res {
            Ok(pair) => pair,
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

        let full_output = format!("{FG_PRIME}{}", stream_res.text);
        let backend_label = engine.compute_backend().as_str().to_string();
        let model_label = self
            .router_model_id
            .clone()
            .unwrap_or_else(|| engine.model_id().to_string());

        match parse_functiongemma_tool_call(&full_output, trimmed) {
            Ok(mut cmd) => {
                // Guard against small-model hallucination of `pair_lan_node` without LAN/URL
                // intent or incomplete `run_micro_app_action` missing required `action_id`.
                let invalid_reason = if cmd.tool == MobileToolName::PairLanNode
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
        self.ensure_builder_loaded()?;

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

        let engine = self
            .builder_engine
            .as_mut()
            .ok_or_else(|| NeuralError::BuilderUnavailable("LFM3 engine missing".to_string()))?;
        let backend_label = NativeCausalModel::compute_backend(engine)
            .as_str()
            .to_string();

        // Attempt 1 with schema-guided JSON/enum token-mask decoding (temp = 0.2, max_tokens = 1400).
        let mut grammar_mask = MicroAppGrammarMask::new(grammar_vocab);
        let (res1, reused1) = run_lfm3_json_generation(
            engine,
            &chat_prompt,
            1_400,
            0.2,
            42,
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

        grammar_mask.reset();
        let (res2, reused2) = run_lfm3_json_generation(
            engine,
            &repair_prompt,
            1_400,
            0.0,
            43,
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
    /// - Trims FunctionGemma 270M KV cache via `reset_kv()`.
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
        let router_kv_reset = if let Some(router) = self.router_engine.as_mut() {
            router.reset_kv();
            weight_pages_released |= router.advise_release_weight_pages();
            true
        } else {
            false
        };
        NeuralLifecycleReport {
            gpu_backgrounded: self.gpu_backgrounded,
            weight_pages_released,
            builder_evicted,
            router_kv_reset,
        }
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

    /// Unload all resident neural engines and release mmap pages.
    pub fn unload_all(&mut self) {
        if let Some(builder) = self.builder_engine.take() {
            let _ = builder.advise_release_weight_pages();
        }
        self.builder_grammar_vocab = None;
        if let Some(router) = self.router_engine.take() {
            let _ = router.advise_release_weight_pages();
        }
        self.router_path = None;
        self.router_model_id = None;
        self.builder_path = None;
        self.builder_model_id = None;
    }

    fn ensure_router_loaded(&mut self) -> Result<(), NeuralError> {
        if self.router_engine.is_some() {
            return Ok(());
        }
        let Some(path) = self.router_path.clone() else {
            return Err(NeuralError::Engine(
                "no verified FunctionGemma router GGUF path".to_string(),
            ));
        };
        if self.residency_policy == ResidencyPolicy::SingleResidentSwap {
            if let Some(builder) = self.builder_engine.take() {
                let _ = builder.advise_release_weight_pages();
            }
            self.builder_grammar_vocab = None;
        }
        let engine =
            NativeGemma3Engine::load_with_kv(&path, ROUTER_MAX_CONTEXT, Some(ROUTER_KV_PRECISION))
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
        let Some(path) = self.builder_path.clone() else {
            return Err(NeuralError::BuilderUnavailable(
                "no verified LFM3-1.7B builder GGUF path".to_string(),
            ));
        };
        if self.residency_policy == ResidencyPolicy::SingleResidentSwap {
            if let Some(router) = self.router_engine.take() {
                let _ = router.advise_release_weight_pages();
            }
        }
        let engine = NativeLfm3Engine::load_with_kv(
            &path,
            self.builder_max_context,
            Some(KvPrecision::RotatedQ4_0),
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B load failed: {e}")))?;
        let grammar_vocab = Arc::new(MicroAppGrammarVocab::from_tokenizer(engine.tokenizer()));
        self.builder_grammar_vocab = Some(grammar_vocab);
        self.builder_engine = Some(engine);
        Ok(())
    }
}

fn run_lfm3_json_generation<F>(
    engine: &mut NativeLfm3Engine,
    prompt: &str,
    max_tokens: usize,
    temperature: f32,
    seed: u64,
    grammar_mask: &mut MicroAppGrammarMask,
    on_token: &mut F,
) -> Result<(crate::engine::NativeStreamResult, usize), NeuralError>
where
    F: FnMut(&str),
{
    let mut accumulated = String::new();
    let mut extra_after_complete = 0usize;
    let on_piece = |piece: &str| -> bool {
        on_token(piece);
        accumulated.push_str(piece);
        // Let the grammar mask force a clean EOG stop right after root `}` closes so
        // LFM3 records its turn-boundary KV prefix checkpoint; keep a bounded failsafe
        // in case a fail-open step ever emits trailing text.
        if has_complete_json_object(&accumulated) {
            extra_after_complete += 1;
            return extra_after_complete < 4;
        }
        true
    };
    engine
        .generate_streaming_with_prefix_reuse_and_logit_mask(
            prompt,
            max_tokens,
            temperature,
            40,
            0.95,
            seed,
            on_piece,
            |logits, last_sampled| grammar_mask.apply_logits(logits, last_sampled),
        )
        .map_err(|e| NeuralError::Engine(format!("LFM3-1.7B generation failed: {e}")))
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
        "router_loaded": rt.is_router_loaded(),
        "router_available": rt.has_router(),
        "builder_loaded": rt.is_builder_loaded(),
        "builder_available": rt.has_builder(),
        "grammar_vocab_cached": rt.builder_grammar_vocab.is_some(),
        "last_grammar_stats": rt.last_grammar_stats(),
        "cumulative_grammar_stats": rt.cumulative_grammar_stats(),
        "kv_precision": MOBILE_KV_PRECISION,
        "gpu_backgrounded": rt.is_backgrounded(),
    })
}
