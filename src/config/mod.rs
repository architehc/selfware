//! Configuration Management
//!
//! Loads and manages agent configuration from TOML files.
//!
//! Submodules:
//! - [`model`]: RedactedString, ModelProfile
//! - [`agent`][]: AgentConfig (iteration limits, token budgets, etc.)
//! - [`safety`][]: SafetyConfig (allowed/denied paths, protected branches)
//! - [`types`]: ExecutionMode, UiConfig, ContinuousWorkConfig, RetrySettings,
//!   YoloFileConfig, EvolutionTomlConfig
//! - [`api_key`]: Keyring integration, endpoint validation
//! - `loader`: Config::load() and normalization
//! - `validation`: Config::validate()
//! - [`auto_config`]: Automatic configuration generation
//! - [`resources`][]: ResourcesConfig

pub mod agent;
pub mod api_key;
pub mod auto_config;
pub mod debug;
mod loader;
pub mod model;
pub mod model_profiles;
pub mod phi;
pub mod prompt_profiles;
pub mod provenance;
pub mod resources;
pub mod safety;
pub mod trust;
pub mod types;
pub mod unpack;
mod validation;

pub use agent::*;
pub use api_key::{
    assert_credential_endpoint_safe, authorize_request, endpoint_has_userinfo,
    is_insecure_remote_endpoint, is_keyless_endpoint, is_local_endpoint, is_openrouter_endpoint,
    load_api_key_from_keyring, plaintext_remote_allowed, redact_endpoint, save_api_key_to_keyring,
    set_api_key_for_endpoint, ApiKeySource,
};
pub use auto_config::*;
pub use debug::DebugConfig;
pub(crate) use loader::normalize_legacy_model_override;
pub use loader::{endpoints_share_origin, host_scoped_env_api_key, normalized_endpoint_origin};
pub use model::*;
pub use model_profiles::{
    apply_profile as apply_model_defaults_profile, builtin_profiles,
    extra_body_pins_enable_thinking, glob_matches, match_profile, measured_quota_lines,
    pattern_matches_model, workload_quota_lines, AppliedFields, MeasuredQuota,
    ModelDefaultsProfile, TurnWorkload, UserExplicitFields, WorkloadQuota, WorkloadQuotas,
    DEEPSEEK_V4_MEASURED, DEEPSEEK_V4_WORKLOAD_QUOTAS, QWEN38_MEASURED, QWEN38_WORKLOAD_QUOTAS,
};
pub use phi::{PhiConfig, PhiProjectPolicyConfig};
pub use prompt_profiles::PromptProfile;
#[cfg(feature = "bench-harness")]
pub use prompt_profiles::SwebenchProInstance;
pub use provenance::{
    config_line_suppressed, display_config_path, set_config_line_suppressed, ConfigSource,
    ConfigSources,
};
pub use resources::*;
pub use safety::*;
pub use trust::{add_trusted_config, is_config_trusted, trusted_repos_file};
pub use types::*;
pub use unpack::{
    auto_calibrate, auto_calibrate_with_options, save_unpack_config, scan_local_endpoints, unpack,
    unpack_with_options, DiscoveredEndpoint,
};
pub use validation::{
    check_sglang_backend, clear_sglang_capability_cache, get_sglang_capability,
    is_known_non_sglang_endpoint, is_sglang_backend, is_sglang_server_info_body,
    is_sglang_serving_deployment, normalize_endpoint_base, probe_sglang_backend_async,
    set_sglang_capability,
};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// Re-export default functions used by other config submodules via `super::`.
pub fn default_context_length() -> usize {
    1048576
}

pub fn default_context_mode() -> String {
    "auto".to_string()
}
pub fn default_context_fit_ratio() -> f64 {
    0.70
}

/// Conservative context window (tokens) assumed for a model NO built-in
/// profile recognizes and the user did not configure explicitly. The 1M
/// `default_context_length()` describes the shipped default model; applying
/// it to an arbitrary (typically local) model derives a ~630k token budget
/// that overflows real local contexts. 32k fits most local deployments;
/// `auto-config` / `unpack` still write the real value detected from the
/// endpoint's `/models`, and an explicit `context_length` always wins.
pub(crate) const UNKNOWN_MODEL_CONTEXT_LENGTH: usize = 32_768;

/// Minimum usable conversation budget (tokens). Below this, file content and
/// tool results cannot fit alongside the output reservation, so the agent
/// refuses to start. Shared by the runtime derivation
/// ([`Config::derive_context_budget`], used by the agent) and generated-config
/// validation ([`Config::check_generated_context_fit`], used by the wizards)
/// so both layers judge a config the same way.
pub(crate) const MIN_CONVERSATION_TOKENS: usize = 2048;

/// Initial unconfigured schema default endpoint.
///
/// **Safety Invariants (`P0.1` / `P0.2`)**:
/// - Whenever [`Config::is_local_backend_intent`] holds (loopback URL `127.0.0.1` / `localhost` /
///   `::1`, local boot server port, `--offline`, or a pinned local boot model spec), failed local
///   startup MUST fail closed with deterministic offline remediation and MUST NEVER revert or fall
///   back to this hosted URL.
/// - Unconfigured unattended/headless runs ([`requires_explicit_unattended_provider_decision`])
///   MUST fail closed (`EXIT_CONFIRMATION_REQUIRED`, exit `6`) rather than silently transmitting
///   workspace prompts to this compiled hosted default without an explicit host/provider choice.
pub fn default_endpoint() -> String {
    "https://llm.selfware.design/v1".to_string()
}
pub fn default_model() -> String {
    "deepseek-v4.1-flash".to_string()
}
pub fn default_max_tokens() -> usize {
    65536
}
pub fn default_temperature() -> f32 {
    1.0
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
    /// Context window length in tokens (must match vLLM --max-model-len)
    #[serde(default = "default_context_length")]
    pub context_length: usize,
    /// Evolve context tier: "auto" (fit to the model window) or a pinned tier
    /// (map|lite|compact|full|full_extended).
    #[serde(default = "default_context_mode")]
    pub context_mode: String,
    /// Fraction of the usable window a composed context may occupy in auto mode.
    #[serde(default = "default_context_fit_ratio")]
    pub context_fit_ratio: f64,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    /// API authentication key (can also be set via `SELFWARE_API_KEY` env var).
    ///
    /// Wrapped in [`RedactedString`] so that `Display` and `Debug` both
    /// emit `[REDACTED]` -- preventing accidental exposure in logs or
    /// error messages.  Use `api_key.as_ref().map(|k| k.expose())` to
    /// access the raw value.
    pub api_key: Option<RedactedString>,

    #[serde(default)]
    pub safety: SafetyConfig,

    #[serde(default)]
    pub agent: AgentConfig,

    #[serde(default)]
    pub yolo: YoloFileConfig,

    #[serde(default)]
    pub ui: UiConfig,

    #[serde(default)]
    pub continuous_work: ContinuousWorkConfig,

    #[serde(default)]
    pub retry: RetrySettings,

    #[serde(default)]
    pub resources: ResourcesConfig,

    #[serde(default)]
    pub concurrency: ConcurrencyConfig,

    #[serde(default)]
    pub evolution: EvolutionTomlConfig,

    /// LLM response caching configuration
    #[serde(default)]
    pub cache: crate::session::cache::LlmCacheConfig,

    /// Debug-channel configuration (request/response/gate/turn logging).
    ///
    /// Layered as: defaults → `[debug]` TOML → CLI `--debug[=channels]` →
    /// `SELFWARE_DEBUG_*` env vars (force-on only).
    #[serde(default)]
    pub debug: DebugConfig,

    /// Named model profiles, keyed by ID (e.g. "coder", "vision").
    /// Populated from `[models.*]` TOML sections.  A `"default"` entry is
    /// auto-generated from the top-level endpoint/model/api_key fields if
    /// not explicitly provided.
    #[serde(default)]
    pub models: HashMap<String, ModelProfile>,

    /// Extra fields merged into every chat-completion request body.
    ///
    /// Use this for backend-specific extensions like SGLang's
    /// `chat_template_kwargs`.
    ///
    /// ```toml
    /// [extra_body]
    /// chat_template_kwargs = { enable_thinking = false }
    /// ```
    #[serde(default)]
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,

    /// Per-turn quotas by workload kind (planning / mechanical / edit /
    /// synthesis): `enable_thinking` and `max_tokens` for that kind of turn
    /// only. Unset fields are filled from the matched model profile's
    /// measured table; see [`model_profiles::WorkloadQuotas`] for precedence.
    ///
    /// ```toml
    /// [workloads.mechanical]
    /// enable_thinking = false
    /// max_tokens = 8192
    /// ```
    #[serde(default)]
    pub workloads: model_profiles::WorkloadQuotas,

    /// QA framework configuration for multi-language verification.
    #[serde(default)]
    pub qa: crate::testing::qa_profiles::QaConfig,

    /// MCP (Model Context Protocol) server connections.
    ///
    /// ```toml
    /// [[mcp.servers]]
    /// name = "github"
    /// command = "npx"
    /// args = ["-y", "@modelcontextprotocol/server-github"]
    /// env = { GITHUB_TOKEN = "..." }
    /// ```
    #[serde(default)]
    pub mcp: crate::mcp::McpConfig,

    /// Event hooks that run shell commands at key lifecycle points.
    ///
    /// ```toml
    /// [[hooks]]
    /// event = "PostToolUse"
    /// match_tools = ["file_write", "file_edit"]
    /// command = "cargo fmt -- {path}"
    /// ```
    #[serde(default)]
    pub hooks: Vec<crate::hooks::HookConfig>,

    /// Desktop-automation settings, e.g. an optional window-placement policy.
    ///
    /// ```toml
    /// [computer.window_policy]
    /// owned_title_prefix = "sw-"
    /// visible_region = { x_min = 0, x_max = 7680, y_min = 768, y_max = 2928 }
    /// request_scale = 2
    /// verify_after_move = true
    /// ```
    #[serde(default)]
    pub computer: ComputerConfig,

    /// Code-review reading: parallel shard reads of the review plan.
    ///
    /// ```toml
    /// [review]
    /// shard_parallelism = 6
    /// shard_tokens = 32000
    /// ```
    #[serde(default)]
    pub review: ReviewConfig,

    /// Phi meta-agent timeboxes, Definition-of-Done gates, and cascade routing policy.
    #[serde(default)]
    pub phi: PhiConfig,

    /// Runtime execution mode (set via CLI or trusted config, not serialized by wizards)
    #[serde(default, skip_serializing)]
    pub execution_mode: ExecutionMode,

    /// Compact output mode (less visual chrome) - CLI override
    #[serde(skip)]
    pub compact_mode: bool,

    /// Verbose output mode (detailed tool output) - CLI override
    #[serde(skip)]
    pub verbose_mode: bool,

    /// Always show token usage after responses - CLI override
    #[serde(skip)]
    pub show_tokens: bool,

    /// Plan mode: agent reasons and proposes tool calls without executing them.
    #[serde(skip)]
    pub plan_mode: bool,

    /// Name of the built-in [`ModelDefaultsProfile`] that matched
    /// `self.model` and was applied during config load, if any.  Set by
    /// `Config::load`; `None` for [`Config::default`] or when no rule matches.
    #[serde(skip)]
    pub matched_profile: Option<String>,

    /// Names of fields the matched profile actually filled in (i.e. fields
    /// the user did NOT set explicitly).  Empty when `matched_profile` is
    /// `None` or when the user explicitly set every relevant field.
    #[serde(skip)]
    pub matched_profile_applied: Vec<String>,

    /// Profile workload quotas NOT applied because an explicit user setting
    /// holds for every turn (see `AppliedFields::workload_overrides`).
    #[serde(skip)]
    pub workload_overrides: Vec<String>,

    /// Provenance map: dotted field name → where the value came from.
    /// Populated by `Config::load`. Not persisted (transient runtime metadata).
    #[serde(skip)]
    pub sources: ConfigSources,
}

/// Typed validation error returned when a budget, cost cap, iteration cap,
/// token bound, or timeout is configured with a negative, non-finite, or
/// otherwise invalid value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetValidationError {
    pub field: String,
    pub detail: String,
}

impl BudgetValidationError {
    pub fn new(field: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for BudgetValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Config error: {}", self.detail)
    }
}

impl std::error::Error for BudgetValidationError {}

impl Config {
    /// Validate unified budget, token, and timeout invariants shared 1-to-1
    /// across [`Config::validate`] and [`crate::api::ApiClient::new`] (`CT-3`):
    /// - Strictly positive required bounds (`max_tokens`, `context_length`,
    ///   `agent.max_iterations`, `agent.step_timeout_secs`, `agent.token_budget`,
    ///   and `agent.stream_stall_timeout_secs` when `Some`) reject `0`.
    /// - Optional `Option<...>` caps (`agent.max_budget_tokens`, `agent.max_wall_secs`,
    ///   `agent.max_cost_usd`, `agent.max_call_secs`) treat `None` as uncapped and
    ///   reject explicit `0` / `0.0` / `-0.0`, negative, non-finite, or overflow values.
    pub fn validate_budget_invariants(&self) -> std::result::Result<(), BudgetValidationError> {
        if self.max_tokens == 0 {
            return Err(BudgetValidationError::new(
                "max_tokens",
                "max_tokens must be greater than 0",
            ));
        }
        if self.max_tokens > MAX_TOKEN_LIMIT {
            return Err(BudgetValidationError::new(
                "max_tokens",
                format!(
                    "max_tokens ({}) exceeds maximum allowed ({MAX_TOKEN_LIMIT})",
                    self.max_tokens
                ),
            ));
        }
        if self.context_length == 0 {
            return Err(BudgetValidationError::new(
                "context_length",
                "context_length must be greater than 0",
            ));
        }
        if self.agent.max_iterations == 0 {
            return Err(BudgetValidationError::new(
                "agent.max_iterations",
                "agent.max_iterations must be greater than 0",
            ));
        }
        if self.agent.step_timeout_secs == 0 {
            return Err(BudgetValidationError::new(
                "agent.step_timeout_secs",
                "agent.step_timeout_secs must be greater than 0",
            ));
        }
        if self.agent.token_budget == 0 {
            return Err(BudgetValidationError::new(
                "agent.token_budget",
                "agent.token_budget must be greater than 0",
            ));
        }
        if self.agent.token_budget > MAX_TOKEN_LIMIT {
            return Err(BudgetValidationError::new(
                "agent.token_budget",
                format!(
                    "agent.token_budget ({}) exceeds maximum allowed ({MAX_TOKEN_LIMIT})",
                    self.agent.token_budget
                ),
            ));
        }
        if self.agent.stream_stall_timeout_secs == Some(0) {
            return Err(BudgetValidationError::new(
                "agent.stream_stall_timeout_secs",
                "agent.stream_stall_timeout_secs must be greater than 0 when set \
                 (0 would time out every stream immediately)",
            ));
        }
        validate_token_budget_cap(self.agent.max_budget_tokens)?;
        validate_cost_cap_usd(self.agent.max_cost_usd)?;
        validate_wall_cap_secs(self.agent.max_wall_secs)?;
        validate_call_cap_secs(self.agent.max_call_secs)?;
        Ok(())
    }

    /// Look up where a top-level field's effective value originated.
    ///
    /// Keys use dotted notation matching the TOML schema, e.g. `"endpoint"`,
    /// `"agent.native_function_calling"`, `"extra_body.top_p"`.
    pub fn source_of(&self, key: &str) -> ConfigSource {
        self.sources
            .get(key)
            .cloned()
            .unwrap_or(ConfigSource::Default)
    }

    /// Returns `true` whenever this configuration expresses local-backend intent (`P0.1`):
    /// - `--offline` / `SELFWARE_OFFLINE=1` / `agent.offline_mode = true`,
    /// - a loopback or local boot-server endpoint (`127.0.0.1`, `localhost`, `::1`, `[::1]`, `:8787..=8797`), or
    /// - a pinned local GGUF boot model slug (`boot-assistant`, `lfm3-*`, `bonsai`, `inkling`)
    ///   without an explicit remote endpoint override.
    ///
    /// When `is_local_backend_intent()` is `true`, startup and recovery paths MUST NEVER
    /// silently fall back to [`default_endpoint`] (`https://llm.selfware.design/v1`).
    pub fn is_local_backend_intent(&self) -> bool {
        if crate::boot::offline_fallback::is_offline_forced(self)
            || crate::boot::model::is_boot_server_endpoint(&self.endpoint)
            || crate::config::is_local_endpoint(&self.endpoint)
            || crate::boot::offline_fallback::is_offline_loopback_url(&self.endpoint)
        {
            return true;
        }
        crate::boot::model::find_boot_model_spec(&self.model).is_some()
            && self.source_of("endpoint") == ConfigSource::Default
    }

    /// Derive the usable conversation budget (tokens) from `context_length`
    /// and the `max_tokens` output reservation, leaving a 20% safety margin
    /// for tool definitions, chat-template formatting, and token-estimation
    /// variance.
    ///
    /// `max_tokens` can exceed what the context window leaves — an
    /// unrecognized local model falls back to a conservative 32k
    /// `context_length` while `max_tokens` keeps its 64k default — so the
    /// reservation is clamped DOWN to what fits instead of failing:
    /// max_tokens may never exceed context_length minus the margin. Returns
    /// `(max_context_tokens, effective_output_reservation)`; only errors when
    /// the context window itself is too small to hold even the minimal
    /// conversation floor.
    pub fn derive_context_budget(&self) -> Result<(usize, usize)> {
        let context = self.context_length;
        self.derive_context_budget_with_overhead_reserve(context / 5)
    }

    /// Derive the usable conversation budget (`(max_context_tokens, effective_output_reservation)`),
    /// maintaining the baseline 20% safety margin and expanding the reserve whenever measured
    /// tool-schema and system-prompt framing tokens (`SM-5`, `A-P2-5`, `AGENTS.md` Rule 4) plus a
    /// bounded chat-template cushion exceed 20% across all context window sizes (including `< 16k`).
    pub fn derive_context_budget_with_measured_overhead(
        &self,
        measured_overhead_tokens: usize,
    ) -> Result<(usize, usize)> {
        let context = self.context_length;
        let base_margin = context / 5;
        let max_overhead = context
            .saturating_sub(MIN_CONVERSATION_TOKENS)
            .saturating_sub(1024.min(context / 4));
        let cushion = 512.min(context / 8);
        let overhead_reserve = base_margin.max(
            measured_overhead_tokens
                .saturating_add(cushion)
                .min(max_overhead),
        );
        self.derive_context_budget_with_overhead_reserve(overhead_reserve)
    }

    fn derive_context_budget_with_overhead_reserve(
        &self,
        safety_margin: usize,
    ) -> Result<(usize, usize)> {
        if self.max_tokens == 0 {
            return Err(anyhow::Error::new(BudgetValidationError::new(
                "max_tokens",
                "max_tokens must be greater than 0",
            )));
        }
        let context = self.context_length;
        let max_reservable = context
            .saturating_sub(safety_margin)
            .saturating_sub(MIN_CONVERSATION_TOKENS);
        // When `max_tokens` was neither set explicitly nor pinned by a model
        // profile on a loaded/switched config and exceeds 25% of `context`,
        // cap the output reservation to `context / 4` (e.g. 8,192 on a 32k
        // local model -> 18,023 conversation tokens instead of collapsing to
        // `MIN_CONVERSATION_TOKENS`).
        let reserved_output = if !self.sources.is_empty()
            && self.source_of("max_tokens") == ConfigSource::Default
            && self.max_tokens > context / 4
        {
            (context / 4).max(1024).min(max_reservable)
        } else {
            self.max_tokens.min(max_reservable)
        };
        let max_context_tokens = context
            .saturating_sub(reserved_output)
            .saturating_sub(safety_margin);
        if max_context_tokens < MIN_CONVERSATION_TOKENS {
            bail!(
                "max_context_tokens too small ({}). context_length={}, max_tokens={}. \
                 Increase context_length or decrease max_tokens so at least {} tokens remain for conversation.",
                max_context_tokens,
                context,
                self.max_tokens,
                MIN_CONVERSATION_TOKENS
            );
        }
        Ok((max_context_tokens, reserved_output))
    }

    /// The compaction ratio this session runs with. With a measured per-turn
    /// growth (`agent.context_growth_p99_tokens`) it is derived from the
    /// session's own history budget, so compaction starts exactly one p99
    /// turn below the hard budget whatever `max_tokens` / `context_length`
    /// are (clamped to 0.50–0.95; a budget smaller than the growth gets the
    /// floor). Otherwise `agent.context_content_ratio`.
    pub fn effective_context_content_ratio(&self) -> f32 {
        let Some(growth) = self.agent.context_growth_p99_tokens else {
            return self.agent.context_content_ratio;
        };
        match self.derive_context_budget() {
            Ok((budget, _)) if budget > 0 => {
                (1.0 - growth as f64 / budget as f64).clamp(0.50, 0.95) as f32
            }
            _ => self.agent.context_content_ratio,
        }
    }

    /// Strict context-fit check for GENERATED configs. The runtime
    /// derivation ([`Config::derive_context_budget`]) clamps an oversized
    /// `max_tokens`; a wizard must not silently emit a config that only
    /// starts because of that clamp, so generated output is held to the
    /// unclamped invariant.
    pub fn check_generated_context_fit(&self) -> Result<()> {
        if self.max_tokens == 0 {
            return Err(anyhow::Error::new(BudgetValidationError::new(
                "max_tokens",
                "max_tokens must be greater than 0",
            )));
        }
        let context = self.context_length;
        let safety_margin = context / 5;
        let max_context_tokens = context
            .saturating_sub(self.max_tokens)
            .saturating_sub(safety_margin);
        if max_context_tokens < MIN_CONVERSATION_TOKENS {
            bail!(
                "generated config leaves {} tokens for conversation (< {}): context_length={} \
                 minus max_tokens={} minus a 20% safety margin. Set context_length to the model's \
                 real context window or lower max_tokens.",
                max_context_tokens,
                MIN_CONVERSATION_TOKENS,
                context,
                self.max_tokens
            );
        }
        Ok(())
    }

    /// Returns `true` if `preserve_thinking` is enabled in `extra_body`.
    ///
    /// Checks both `extra_body.chat_template_kwargs.preserve_thinking` and
    /// `extra_body.preserve_thinking`. Defaults to `false` so normal agent loops
    /// do not balloon history with thinking blocks across turns.
    pub fn preserve_thinking(&self) -> bool {
        self.extra_body.as_ref().is_some_and(|extra| {
            extra
                .get("chat_template_kwargs")
                .and_then(|v| v.as_object())
                .and_then(|ctk| ctk.get("preserve_thinking"))
                .and_then(|v| v.as_bool())
                .or_else(|| extra.get("preserve_thinking").and_then(|v| v.as_bool()))
                .unwrap_or(false)
        })
    }
}

/// Returns `true` when an unattended/headless LLM task execution has no loaded config file,
/// no explicit `endpoint` selection (`--endpoint`, `SELFWARE_ENDPOINT`, or local backend),
/// and no `--offline` / `agent.offline_mode` flag (`P0.2`).
///
/// Note (`§2.2` / `Critical #2`):
/// - A `--model` CLI flag or `SELFWARE_MODEL` env override alone while `endpoint` remains the
///   compiled hosted default MUST NOT approve unattended egress to [`default_endpoint`].
/// - `SELFWARE_BOOT_MODEL` only exempts execution once `config.endpoint` has actually been
///   retargeted to a local/loopback endpoint ([`is_local_endpoint`]); it MUST NEVER exempt a
///   non-loopback hosted [`default_endpoint`].
///
/// When `true`, headless/non-TTY execution MUST fail closed (`EXIT_CONFIRMATION_REQUIRED`,
/// exit `6`) before making any network call instead of silently sending workspace prompts
/// to [`default_endpoint`].
pub fn requires_explicit_unattended_provider_decision(
    config: &Config,
    offline_forced: bool,
) -> bool {
    let boot_env = std::env::var("SELFWARE_BOOT_MODEL").ok();
    requires_explicit_unattended_provider_decision_with_boot_env(
        config,
        offline_forced,
        boot_env.as_deref(),
    )
}

/// Hermetic variant of [`requires_explicit_unattended_provider_decision`] accepting an explicit
/// `SELFWARE_BOOT_MODEL` lookup value for deterministic unit tests.
pub fn requires_explicit_unattended_provider_decision_with_boot_env(
    config: &Config,
    offline_forced: bool,
    boot_model_env: Option<&str>,
) -> bool {
    if offline_forced || crate::boot::offline_fallback::is_offline_forced(config) {
        return false;
    }
    if boot_model_env.is_some_and(|v| !v.trim().is_empty())
        && crate::config::is_local_endpoint(&config.endpoint)
    {
        return false;
    }
    config.loaded_config_path().is_none()
        && config.source_of("endpoint") == ConfigSource::Default
        && config.endpoint == default_endpoint()
        && !crate::config::is_local_endpoint(&config.endpoint)
}

/// JSON view of a config section with every secret redacted
/// ([`model::redact_config_secrets`]): for `Debug` fields whose own `Debug`
/// would print raw `extra_body` headers or MCP `env` values.
fn redacted_view<T: Serialize>(section: &T) -> serde_json::Value {
    let mut value = serde_json::to_value(section).unwrap_or_default();
    model::redact_config_secrets(&mut value);
    value
}

// Manual `Debug` implementation that delegates to `RedactedString`'s `Debug`
// (which prints `[REDACTED]`) to prevent accidental exposure of credentials.
// `models`, `extra_body` and `mcp` print as redacted JSON views: their own
// `Debug` would show `extra_body` headers and MCP server `env` maps raw.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("endpoint", &redact_endpoint(&self.endpoint))
            .field("model", &self.model)
            .field("max_tokens", &self.max_tokens)
            .field("temperature", &self.temperature)
            .field("api_key", &self.api_key)
            .field("safety", &self.safety)
            .field("agent", &self.agent)
            .field("yolo", &self.yolo)
            .field("ui", &self.ui)
            .field("continuous_work", &self.continuous_work)
            .field("retry", &self.retry)
            .field("resources", &self.resources)
            .field("concurrency", &self.concurrency)
            .field("evolution", &self.evolution)
            .field("cache", &self.cache)
            .field("debug", &self.debug)
            .field("models", &redacted_view(&self.models))
            .field("execution_mode", &self.execution_mode)
            .field("compact_mode", &self.compact_mode)
            .field("verbose_mode", &self.verbose_mode)
            .field("show_tokens", &self.show_tokens)
            .field("extra_body", &redacted_view(&self.extra_body))
            .field("qa", &self.qa)
            .field("mcp", &redacted_view(&self.mcp))
            .field("hooks", &self.hooks)
            .field("computer", &self.computer)
            .field("review", &self.review)
            .field("phi", &self.phi)
            .field("plan_mode", &self.plan_mode)
            .field("matched_profile", &self.matched_profile)
            .field("matched_profile_applied", &self.matched_profile_applied)
            .field("workloads", &self.workloads)
            .field("workload_overrides", &self.workload_overrides)
            .field("sources", &self.sources)
            .finish()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            endpoint: default_endpoint(),
            model: default_model(),
            max_tokens: default_max_tokens(),
            context_length: default_context_length(),
            context_mode: default_context_mode(),
            context_fit_ratio: default_context_fit_ratio(),
            temperature: default_temperature(),
            api_key: None,
            safety: SafetyConfig::default(),
            agent: AgentConfig::default(),
            yolo: YoloFileConfig::default(),
            ui: UiConfig::default(),
            continuous_work: ContinuousWorkConfig::default(),
            retry: RetrySettings::default(),
            resources: ResourcesConfig::default(),
            concurrency: ConcurrencyConfig::default(),
            evolution: EvolutionTomlConfig::default(),
            cache: crate::session::cache::LlmCacheConfig::default(),
            debug: DebugConfig::default(),
            models: HashMap::new(),
            extra_body: None,
            workloads: model_profiles::WorkloadQuotas::default(),
            qa: crate::testing::qa_profiles::QaConfig::default(),
            mcp: crate::mcp::McpConfig::default(),
            hooks: Vec::new(),
            computer: ComputerConfig::default(),
            review: ReviewConfig::default(),
            phi: PhiConfig::default(),
            execution_mode: ExecutionMode::default(),
            compact_mode: false,
            verbose_mode: false,
            show_tokens: false,
            plan_mode: false,
            matched_profile: None,
            matched_profile_applied: Vec::new(),
            workload_overrides: Vec::new(),
            sources: ConfigSources::new(),
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
