//! Agent behavior configuration.

use serde::{Deserialize, Serialize};

use super::types::default_true;

/// Policy for mutation-required tasks that keep issuing read-only tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum ReadLoopPolicy {
    /// Preserve the historical behavior: block read-only tools and nudge.
    Nudge,
    /// Require the next action to mutate state, then abort if the model keeps
    /// trying read-only actions. This is the default for SWE-style tasks.
    #[default]
    ForceMutation,
}

/// Agent behavior settings: iteration limits, timeouts, token budgets, and calling mode.
///
/// ### Unified Zero-Budget & Timeout Semantics (`P2 #7c`)
/// - **Strictly positive required fields** (`max_iterations`, `step_timeout_secs`,
///   and post-load `token_budget`, plus top-level `max_tokens` / `context_length`
///   and optional chunk-watchdog timeout `stream_stall_timeout_secs` when `Some`):
///   `0` is rejected consistently across `Config::validate()` and `ApiClient::new()`
///   with [`super::BudgetValidationError`]. (`token_budget = 0` is only a pre-load
///   serde sentinel resolved by `Config::load` before validation.)
/// - **Optional run/call budget caps** (`max_budget_tokens`, `max_wall_secs`,
///   `max_cost_usd`, `max_call_secs`): `None` means **uncapped** across
///   `Config::validate()`, `ApiClient::new()`, `ApiClient::set_budget_limits()`,
///   and CLI flags (`--max-budget-tokens`, `--max-wall-secs`, `--max-cost-usd`).
///   Explicit zero (`0` / `0.0` / `-0.0`), negative, non-finite, or overflow
///   (`> MAX_WALL_SECS_LIMIT`) values fail closed with
///   [`super::BudgetValidationError`] (`CT-3`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Strictly positive per-run iteration ceiling (`0` rejected by `Config::validate` and `ApiClient::new`).
    #[serde(default = "default_max_iterations")]
    pub max_iterations: usize,
    /// Strictly positive per-step tool/request timeout in seconds (`0` rejected by `Config::validate` and `ApiClient::new`).
    #[serde(default = "default_step_timeout")]
    pub step_timeout_secs: u64,
    /// Verify-after-every-edit cadence (the measured gemini behavior): when
    /// on, the stale-verification rescue fires after ONE unverified edit
    /// instead of two — the build runs and errors come back immediately
    /// after each change. Off by default (preserves prior behavior); turn on
    /// for proof/Lean/TB profiles where the write->build->fix loop pays.
    #[serde(default)]
    pub verify_after_edit: Option<bool>,
    /// Structured "are you done?" self-check (`agent::done_check`): a short
    /// side call whose DONE claim is verified against what the harness
    /// recorded, fired on the finish stall, near/at the iteration cap and at
    /// the deadline/budget wrap-up. OFF by default: live c24 (0.9.5 cycle)
    /// showed honest verdicts but no pass-rate gain, so it ships for
    /// measurement only. Off, the run behaves exactly as without it (the
    /// finish-stall directive fires as before).
    #[serde(default)]
    pub done_check: bool,
    /// Cancel a streaming request that produces NO chunks for this many
    /// seconds (no-progress watchdog). `None` keeps the legacy behavior
    /// (`max(step_timeout_secs, 30)`). Tune per endpoint: slow local boxes
    /// with long prefill phases want 1200+, fast boxes want 300 — silence on
    /// a fast box means wedged, silence on a slow box means prefill.
    #[serde(default)]
    pub stream_stall_timeout_secs: Option<u64>,
    #[serde(default = "default_token_budget")]
    pub token_budget: usize,
    /// Safety margin subtracted from token_budget to prevent exceeding model context limit.
    /// Accounts for tool definitions, system prompt overhead, and output tokens.
    #[serde(default = "default_token_safety_margin")]
    pub token_safety_margin: usize,
    /// Enable native function calling (requires backend support like sglang --tool-call-parser)
    /// When true, tools are passed via API and tool_calls are returned in response
    /// When false (default), tools are embedded in system prompt and parsed from content
    #[serde(default)]
    pub native_function_calling: bool,
    /// Enable streaming responses for real-time output
    /// When true, LLM responses are displayed as they arrive
    #[serde(default = "default_true")]
    pub streaming: bool,
    /// Minimum number of execution steps before accepting task completion.
    /// Prevents early self-termination by requiring the agent to do meaningful work.
    #[serde(default = "default_min_completion_steps")]
    pub min_completion_steps: usize,
    /// Require at least one successful verification (cargo_check/cargo_test/cargo_clippy)
    /// before accepting task completion.
    ///
    /// This gate is project-type-aware: it is automatically skipped when the working
    /// directory has no `Cargo.toml` or when only non-Rust tools (browser, vision,
    /// computer control, web fetch, etc.) were used during the task.
    #[serde(default = "default_true")]
    pub require_verification_before_completion: bool,
    /// Behavior when a mutation-required task loops on read-only tools.
    #[serde(default)]
    pub read_loop_policy: ReadLoopPolicy,

    /// When true, visual verification failures with confidence > 0.6 act as hard
    /// gates — the tool result is marked as needing retry and the assertion is
    /// logged to the checkpoint.  When false (default), failures are advisory only.
    #[serde(default)]
    pub require_visual_verification: bool,
    /// Fraction of token_budget reserved for content (files, conversation, tool results).
    /// Compression triggers when content exceeds this fraction.
    #[serde(default = "default_context_content_ratio")]
    pub context_content_ratio: f32,
    /// Measured p99 per-turn prompt growth (tokens). When set, the
    /// compaction ratio is derived from the session's history budget —
    /// `1 − growth / max_context_tokens` — instead of `context_content_ratio`
    /// (see `Config::effective_context_content_ratio`). Filled by a model
    /// profile that measured it, unless `context_content_ratio` is set
    /// explicitly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_growth_p99_tokens: Option<usize>,
    /// Fraction of token_budget reserved as compression headroom.
    /// Ensures compression always has room to work.
    #[serde(default = "default_context_compression_ratio")]
    pub context_compression_ratio: f32,
    /// Fraction of token_budget reserved for model thinking/reasoning blocks.
    #[serde(default = "default_context_thinking_ratio")]
    pub context_thinking_ratio: f32,
    /// Compression detail level: "names", "signatures", or "full".
    /// Controls how much information is preserved when downgrading context levels.
    /// - "names": only module/function/struct names (~90% reduction)
    /// - "signatures": full function signatures and struct field types (~70% reduction)
    /// - "full": current behavior, summarize everything via LLM (~50% reduction)
    #[serde(default = "default_compression_detail")]
    pub compression_detail: String,
    /// Disable per-turn debug artifact capture under `<workdir>/.selfware/turns/`.
    ///
    /// Capture is off by default because these files contain model responses,
    /// parsed tool calls, and agent decisions. Set this to `false` explicitly
    /// when per-turn diagnostic artifacts are needed.
    #[serde(default = "default_true")]
    pub disable_turn_artifacts: bool,

    /// Prompt profile used for benchmark / evaluation runs.
    #[serde(default = "default_prompt_profile")]
    pub prompt_profile: String,

    /// Optional command to run automatically after every file_edit/file_write.
    /// Used by SWE-bench Pro to run the official fail_to_pass tests.
    #[serde(default)]
    pub post_edit_test_command: Option<String>,

    /// Hard limit: stop when total prompt+completion tokens exceed this.
    /// Omit (`None`) for uncapped; `Some(0)` is rejected (`CT-3`).
    #[serde(default)]
    pub max_budget_tokens: Option<usize>,

    /// Hard limit: stop after this many wall-clock seconds.
    /// Omit (`None`) for uncapped; `Some(0)` is rejected (`CT-3`).
    #[serde(default)]
    pub max_wall_secs: Option<u64>,

    /// Hard limit: stop when accumulated provider-reported USD cost exceeds this.
    /// Omit (`None`) for uncapped; non-positive (`<= 0.0`) or non-finite (`NaN`,
    /// `±inf`) values are rejected with [`super::BudgetValidationError`] (`CT-3`).
    #[serde(default)]
    pub max_cost_usd: Option<f64>,

    /// Hard limit: fail any single LLM call that exceeds this many wall-clock
    /// seconds with a typed `CallTimeBudgetExceeded` error (never a silent
    /// hang). Omit (`None`) for uncapped (the default); `Some(0)` is rejected.
    #[serde(default)]
    pub max_call_secs: Option<u64>,

    /// Maximum subagent recursion depth (`0` disables nested subagent spawning;
    /// default `2` allows root -> subagent -> grandchild).
    #[serde(default = "default_max_subagent_depth")]
    pub max_subagent_depth: usize,

    /// Force zero-internet offline mode (skips remote probes and runs strictly
    /// on local loopback neural inference).
    #[serde(default)]
    pub offline_mode: bool,

    /// Automatically fail over to local FunctionGemma 270M (`NativeGemma3Engine`)
    /// when the primary endpoint is unreachable (`is_endpoint_down_error`).
    /// Enabled by default in production; mock-endpoint unit tests opt out.
    #[serde(default = "default_true")]
    pub auto_offline_fallback: bool,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_iterations: default_max_iterations(),
            step_timeout_secs: default_step_timeout(),
            verify_after_edit: None,
            done_check: false,
            stream_stall_timeout_secs: None,
            token_budget: super::default_max_tokens(), // matches max_tokens; overridden by Config::load() when user sets max_tokens
            token_safety_margin: default_token_safety_margin(),
            native_function_calling: false,
            streaming: true,
            min_completion_steps: default_min_completion_steps(),
            require_verification_before_completion: true,
            read_loop_policy: ReadLoopPolicy::default(),
            require_visual_verification: false,
            context_content_ratio: default_context_content_ratio(),
            context_growth_p99_tokens: None,
            context_compression_ratio: default_context_compression_ratio(),
            context_thinking_ratio: default_context_thinking_ratio(),
            compression_detail: default_compression_detail(),
            disable_turn_artifacts: true,
            prompt_profile: default_prompt_profile(),
            post_edit_test_command: None,
            max_budget_tokens: None,
            max_wall_secs: None,
            max_cost_usd: None,
            max_call_secs: None,
            max_subagent_depth: default_max_subagent_depth(),
            offline_mode: false,
            auto_offline_fallback: true,
        }
    }
}

/// Baseline per-run iteration ceiling.
///
/// USER-APPROVED long-task caps policy: raised from 100 to 400 so productive
/// long-horizon runs get 4× the default budget before the adaptive +25%×4
/// extension (and, past that, the auto-checkpoint-and-continue chain) is
/// needed. Still configurable via `[agent] max_iterations`.
pub fn default_max_iterations() -> usize {
    400
}
pub fn default_step_timeout() -> u64 {
    300
}
pub fn default_min_completion_steps() -> usize {
    3
}
pub fn default_token_budget() -> usize {
    0 // sentinel: 0 means "derive from max_tokens at load time"
}
pub fn default_token_safety_margin() -> usize {
    8_192 // 8K token safety margin for tool definitions + output + overhead
}
pub fn default_context_content_ratio() -> f32 {
    0.75
}
pub fn default_context_compression_ratio() -> f32 {
    0.20
}
pub fn default_context_thinking_ratio() -> f32 {
    0.05
}
pub fn default_compression_detail() -> String {
    "signatures".to_string()
}
pub fn default_prompt_profile() -> String {
    "default".to_string()
}
pub fn default_max_subagent_depth() -> usize {
    2
}

/// Maximum allowed value for `max_tokens` and `agent.token_budget`.
pub const MAX_TOKEN_LIMIT: usize = 10_000_000;

/// Maximum allowed wall-clock cap (30 days in seconds) for `agent.max_wall_secs`
/// and `agent.max_call_secs` so `Instant + Duration::from_secs(cap)` can never panic.
pub const MAX_WALL_SECS_LIMIT: u64 = 30 * 24 * 60 * 60;

/// Filter an optional token budget cap to `Some(b)` only when `b > 0`
/// (retained for infallible projection helpers; config and client validation
/// use [`validate_token_budget_cap`] to reject explicit `Some(0)`).
pub fn normalize_token_budget_cap(max_budget_tokens: Option<usize>) -> Option<usize> {
    max_budget_tokens.filter(|&b| b > 0)
}

/// Validate an optional token budget cap (`agent.max_budget_tokens`):
/// - `None` represents an uncapped token budget (`Ok(None)`).
/// - `Some(0)` is rejected with [`super::BudgetValidationError`] instructing the
///   user to omit the field for uncapped (`CT-3`).
/// - Values exceeding [`MAX_TOKEN_LIMIT`] are accepted as large multi-turn run budgets
///   (only `0` is invalid).
pub fn validate_token_budget_cap(
    max_budget_tokens: Option<usize>,
) -> Result<Option<usize>, super::BudgetValidationError> {
    match max_budget_tokens {
        None => Ok(None),
        Some(0) => Err(super::BudgetValidationError::new(
            "agent.max_budget_tokens",
            "agent.max_budget_tokens must be greater than 0 (omit the field for uncapped)",
        )),
        Some(b) => Ok(Some(b)),
    }
}

/// Validate an optional run-level wall-clock cap (`agent.max_wall_secs`):
/// - `None` is uncapped (`Ok(None)`).
/// - `Some(0)` is rejected with [`super::BudgetValidationError`] instructing the
///   user to omit the field for uncapped (`CT-3`).
/// - Values exceeding [`MAX_WALL_SECS_LIMIT`] (30 days, including `u64::MAX`) fail
///   with [`super::BudgetValidationError`].
pub fn validate_wall_cap_secs(
    max_wall_secs: Option<u64>,
) -> Result<Option<u64>, super::BudgetValidationError> {
    match max_wall_secs {
        None => Ok(None),
        Some(0) => Err(super::BudgetValidationError::new(
            "agent.max_wall_secs",
            "agent.max_wall_secs must be greater than 0 (omit the field for uncapped)",
        )),
        Some(s) if s > MAX_WALL_SECS_LIMIT => Err(super::BudgetValidationError::new(
            "agent.max_wall_secs",
            format!(
                "agent.max_wall_secs ({s}) exceeds maximum allowed ({MAX_WALL_SECS_LIMIT} = 30 days)"
            ),
        )),
        Some(s) => Ok(Some(s)),
    }
}

/// Validate an optional per-call wall-clock cap (`agent.max_call_secs`):
/// - `None` is uncapped (`Ok(None)`).
/// - `Some(0)` is rejected with [`super::BudgetValidationError`] instructing the
///   user to omit the field for uncapped (`CT-3`).
/// - Values exceeding [`MAX_WALL_SECS_LIMIT`] (30 days, including `u64::MAX`) fail
///   with [`super::BudgetValidationError`].
pub fn validate_call_cap_secs(
    max_call_secs: Option<u64>,
) -> Result<Option<u64>, super::BudgetValidationError> {
    match max_call_secs {
        None => Ok(None),
        Some(0) => Err(super::BudgetValidationError::new(
            "agent.max_call_secs",
            "agent.max_call_secs must be greater than 0 (omit the field for uncapped)",
        )),
        Some(s) if s > MAX_WALL_SECS_LIMIT => Err(super::BudgetValidationError::new(
            "agent.max_call_secs",
            format!(
                "agent.max_call_secs ({s}) exceeds maximum allowed ({MAX_WALL_SECS_LIMIT} = 30 days)"
            ),
        )),
        Some(s) => Ok(Some(s)),
    }
}

/// Validate a programmatic or configured USD cost cap (`agent.max_cost_usd`):
/// - `None` is uncapped (`Ok(None)`).
/// - Any non-finite (`NaN`, `+inf`, `-inf`) or non-positive (`<= 0.0`, including
///   `0.0` and `-0.0`) value is rejected fail-closed with a typed
///   [`super::BudgetValidationError`] instructing the user to omit the field for
///   uncapped (`CT-3`, matching `--max-cost-usd` CLI validation).
pub fn validate_cost_cap_usd(
    max_cost_usd: Option<f64>,
) -> Result<Option<f64>, super::BudgetValidationError> {
    match max_cost_usd {
        None => Ok(None),
        Some(c) if !c.is_finite() => Err(super::BudgetValidationError::new(
            "agent.max_cost_usd",
            format!("agent.max_cost_usd must be a finite number greater than 0, got: {c}"),
        )),
        Some(c) if c <= 0.0 => Err(super::BudgetValidationError::new(
            "agent.max_cost_usd",
            format!(
                "agent.max_cost_usd must be greater than 0 (omit the field for uncapped), got: {c}"
            ),
        )),
        Some(c) => Ok(Some(c)),
    }
}

impl AgentConfig {
    /// Validate all optional `Option<...>` budget caps in place (`None` = uncapped;
    /// zero, negative, non-finite, or overflow caps fail closed with
    /// [`super::BudgetValidationError`]).
    pub fn validate_and_normalize_optional_caps(
        &mut self,
    ) -> Result<(), super::BudgetValidationError> {
        let validated_tokens = validate_token_budget_cap(self.max_budget_tokens)?;
        let validated_wall = validate_wall_cap_secs(self.max_wall_secs)?;
        let validated_cost = validate_cost_cap_usd(self.max_cost_usd)?;
        let validated_call = validate_call_cap_secs(self.max_call_secs)?;
        self.max_budget_tokens = validated_tokens;
        self.max_wall_secs = validated_wall;
        self.max_cost_usd = validated_cost;
        self.max_call_secs = validated_call;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/config/agent/agent_test.rs"]
mod tests;
