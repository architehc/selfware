//! HTTP client for OpenAI-compatible chat completion APIs.

use anyhow::{Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{debug, warn};

use crate::errors::ApiError;
use crate::supervision::circuit_breaker::{
    CircuitBreaker, CircuitBreakerConfig, CircuitBreakerError,
};
use crate::token_count::{estimate_messages_tokens, estimate_tool_definitions_tokens};

/// Helper: token estimate for an optional tool list, returning 0 when `None`.
fn estimate_tool_definitions_tokens_opt(tools: Option<&Vec<ToolDefinition>>) -> usize {
    tools
        .map(|t| estimate_tool_definitions_tokens(t))
        .unwrap_or(0)
}

fn extract_runtime_attribution_from_response(
    headers: Option<&reqwest::header::HeaderMap>,
    fallback_model: Option<&str>,
    body_attr: Option<RuntimeExecutionAttribution>,
) -> Option<RuntimeExecutionAttribution> {
    let mut attr = body_attr.unwrap_or_default();
    if let Some(hdrs) = headers {
        let hdr_str = |name: &str| -> Option<String> {
            hdrs.get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        if attr.gguf_sha256.is_none() {
            attr.gguf_sha256 = hdr_str("x-selfware-gguf-sha256");
        }
        if attr.runtime_model_id.is_none() {
            attr.runtime_model_id = hdr_str("x-selfware-runtime-model");
        }
        if attr.compute_backend.is_none() {
            attr.compute_backend = hdr_str("x-selfware-compute-backend");
        }
        if attr.cuda_device_ordinal.is_none() {
            attr.cuda_device_ordinal =
                hdr_str("x-selfware-cuda-device-ordinal").and_then(|s| s.parse::<u32>().ok());
        }
        if attr.cuda_device_name.is_none() {
            attr.cuda_device_name = hdr_str("x-selfware-cuda-device-name");
        }
        if attr.chat_template_version.is_none() {
            attr.chat_template_version = hdr_str("x-selfware-chat-template-version");
        }
        if attr.tool_schema_version.is_none() {
            attr.tool_schema_version = hdr_str("x-selfware-tool-schema-version");
        }
        if attr.tool_schema_sha256.is_none() {
            attr.tool_schema_sha256 = hdr_str("x-selfware-tool-schema-sha256");
        }
    }
    if attr.runtime_model_id.is_none() {
        attr.runtime_model_id = fallback_model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    let has_any = attr.gguf_sha256.is_some()
        || attr.runtime_model_id.is_some()
        || attr.compute_backend.is_some()
        || attr.cuda_device_ordinal.is_some()
        || attr.chat_template_version.is_some()
        || attr.tool_schema_version.is_some()
        || attr.tool_schema_sha256.is_some();
    has_any.then_some(attr)
}

use super::streaming::StreamingResponse;
use super::types::*;
use super::{
    attach_tools_to_body, canonicalize_message_order_with_options,
    estimate_request_message_tokens_for, is_anthropic_endpoint_or_model, merge_extra_body,
    prepare_request_messages_for, LlmClient, ThinkingMode,
};

/// Print a request body to stderr when the configured debug `requests`
/// channel is active (CLI `--debug=requests`, `[debug] log_requests = true`,
/// or the legacy `SELFWARE_DEBUG_REQUEST` env var).
///
/// The body is sanitized of obvious credential locations before printing —
/// defence in depth, since the JSON request body should never carry an API
/// key in normal operation (creds live on headers).
fn maybe_log_request_body(
    debug: &crate::config::DebugConfig,
    body: &serde_json::Value,
    label: &str,
) {
    if !debug.should_log_requests() {
        return;
    }
    let mut sanitized = body.clone();
    crate::agent::turn_artifacts::sanitize_request_body(&mut sanitized);
    match serde_json::to_string_pretty(&sanitized) {
        Ok(s) => eprintln!("=== SELFWARE_DEBUG_REQUEST ({label}) ===\n{s}\n=== END REQUEST ==="),
        Err(e) => eprintln!("SELFWARE_DEBUG_REQUEST: failed to format body: {e}"),
    }
}

/// The run-level wall-clock budget (`agent.max_wall_secs`) is exhausted.
///
/// Raised BEFORE any new billable request is issued once the run's wall
/// budget has elapsed, and in place of a generic network/timeout error when a
/// retry wait outlives the budget. This is deliberately NOT
/// [`ApiError::Network`]: agent error-recovery classifies network errors as
/// transient and retries/reroutes them (which kept issuing billed requests
/// after the budget expired), while this type plus its canonical
/// `"Wall-clock timeout: <elapsed>s >= <limit>s"` message (same wording as
/// `Agent::enforce_hard_budgets`) is filed as a budget stop.
#[derive(Debug, Clone)]
pub struct WallClockBudgetExceeded {
    /// Seconds elapsed since the first billable request of this run.
    pub elapsed_secs: u64,
    /// Configured `agent.max_wall_secs` limit.
    pub limit_secs: u64,
}

impl std::fmt::Display for WallClockBudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Wall-clock timeout: {}s >= {}s",
            self.elapsed_secs, self.limit_secs
        )
    }
}

impl std::error::Error for WallClockBudgetExceeded {}

#[derive(Debug)]
pub struct UsageBudgetExceeded(pub String);

impl std::fmt::Display for UsageBudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageBudgetExceeded {}

/// The per-call wall-time cap (`agent.max_call_secs`) was exceeded by ONE
/// LLM call, which was aborted mid-flight.
///
/// Raised in place of the generic retryable network/timeout error when the
/// binding deadline was the user-configured per-call cap. Deliberately NOT
/// [`ApiError::Network`] (transient, retried) and NOT [`ApiError::Timeout`]
/// (no detail): the 2026-09-22 long-task e2e saw single calls exceed 5
/// minutes with nothing capping or reporting them. Same shape as
/// [`WallClockBudgetExceeded`]: a typed, downcastable budget stop whose
/// message names both the elapsed time and the configured limit.
#[derive(Debug, Clone)]
pub struct CallTimeBudgetExceeded {
    /// Wall seconds the aborted call had consumed.
    pub elapsed_secs: u64,
    /// Configured `agent.max_call_secs` limit.
    pub limit_secs: u64,
}

impl std::fmt::Display for CallTimeBudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Per-call time cap exceeded: {}s >= {}s (agent.max_call_secs)",
            self.elapsed_secs, self.limit_secs
        )
    }
}

impl std::error::Error for CallTimeBudgetExceeded {}

/// A bounded auxiliary ("side") model call: anything the harness asks the
/// model outside the main agent turn — the completion-time requirements
/// audit, context summarisation, phase-2 synthesis, step reflection.
///
/// Measured failure (2026-09-24, four long runs behind an ngrok gateway):
/// the requirements audit went out NON-streaming with the session's
/// `reasoning_effort=xhigh` and `max_tokens=65536`; past 300 s the gateway
/// answered 503 (`ERR_NGROK_3004`), the client re-sent the identical request
/// three more times, and each cut request kept generating server-side for
/// 20–34 min. 7 such 503s were 14% of all wall time. A side call is
/// therefore always streamed (bytes keep the gateway connection alive), its
/// output budget is small, its reasoning effort is lowered, and it has a
/// hard wall-time cap well under any gateway cut-off.
#[derive(Debug, Clone)]
pub struct SideCall {
    /// Short label for logs and typed errors (`requirements_audit`, …).
    pub purpose: &'static str,
    /// Upper bound on `max_tokens` (the session value is used when smaller).
    pub max_tokens: usize,
    /// Wall-time cap for the whole side call (headers, body, one retry).
    /// A configured `agent.max_call_secs` tightens it, never loosens it.
    pub time_cap_secs: u64,
    /// Take `chat_template_kwargs.enable_thinking` from this workload's
    /// quota (`[workloads.<kind>]`, filled from the model profile) instead
    /// of the session's `extra_body`. `None` keeps the session setting
    /// (every side call before the done-check). Only the thinking toggle is
    /// taken: the side call's own `max_tokens` bound still applies.
    pub thinking_workload: Option<crate::config::TurnWorkload>,
    /// Thinking mode of the request. `Disabled` for every classifier-style
    /// side call; a review shard read asks for its workload quota
    /// (`ThinkingMode::Workload`), whose `max_tokens` is then still clamped
    /// to [`Self::max_tokens`].
    pub thinking: ThinkingMode,
    /// Also switch the model's thinking off in the request
    /// (`chat_template_kwargs.enable_thinking = false`) where the session's
    /// workload table shows the endpoint takes that switch. `Disabled` alone
    /// only adds an instruction: a Qwen3.8 template keeps thinking on unless
    /// the flag is sent (0.9.5 live review: 8 of 125 shard calls spent their
    /// whole 12,288-token budget reasoning and answered nothing, and the
    /// "thinking off" retry did the same for 2 of them).
    pub thinking_off: bool,
    /// Maximum physical HTTP attempts within one transport invocation. The
    /// gateway wrapper below may start one additional invocation unless
    /// `retry_gateway_timeout` is disabled.
    pub max_attempts: u32,
    /// Whether the wrapper may retry one typed gateway timeout after the
    /// transport loop returns it (at the caller's exact `max_tokens`).
    pub retry_gateway_timeout: bool,
    /// Optional cap on raw streamed response bytes, including SSE framing.
    pub response_byte_limit: Option<usize>,
    /// When `true`, allow `side_chat` / `ChatStream::collect` to return `Ok`
    /// on prompt-floor collapse so ledger-reading callers (`artifact-harness`)
    /// can downgrade status to `AnalysisPartial` instead of aborting.
    pub degrade_on_prompt_floor_violation: bool,
    /// When `true`, reject a side call whose explicit `max_tokens` cannot fit
    /// in `context_length - input_tokens` instead of clamping down.
    pub require_unclamped_max_tokens: bool,
    /// When `true`, allow `spec.max_tokens` to exceed a low session `config.max_tokens`
    /// (e.g. `max_tokens = 256` configured for brief tool turns) up to the remaining
    /// `context_length - input_tokens` budget so `requirements_audit` is not truncated
    /// before emitting its final `AUDIT:` verdict line.
    pub allow_above_session_max_tokens: bool,
}

impl SideCall {
    /// Default output budget: enough for a classifier-style verdict or a
    /// summary, far below the 64k main-turn budget.
    pub const DEFAULT_MAX_TOKENS: usize = 8192;
    /// Default wall-time cap. ngrok cuts at 300 s; a side call must finish
    /// (or fail typed) well inside that.
    pub const DEFAULT_TIME_CAP_SECS: u64 = 120;
    /// Reasoning effort a side call is sent with when the session pins one.
    pub const REASONING_EFFORT: &'static str = "low";

    pub fn new(purpose: &'static str) -> Self {
        Self {
            purpose,
            max_tokens: Self::DEFAULT_MAX_TOKENS,
            time_cap_secs: Self::DEFAULT_TIME_CAP_SECS,
            thinking_workload: None,
            thinking: ThinkingMode::Disabled,
            thinking_off: false,
            max_attempts: 2,
            retry_gateway_timeout: true,
            response_byte_limit: Some(super::streaming::DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT),
            degrade_on_prompt_floor_violation: false,
            require_unclamped_max_tokens: false,
            allow_above_session_max_tokens: false,
        }
    }

    pub fn allow_above_session_max_tokens(mut self, allow: bool) -> Self {
        self.allow_above_session_max_tokens = allow;
        self
    }

    /// Send with the thinking toggle of `kind`'s quota (see
    /// [`SideCall::thinking_workload`]).
    pub fn thinking_from(mut self, kind: crate::config::TurnWorkload) -> Self {
        self.thinking_workload = Some(kind);
        self
    }

    /// Thinking disabled in the request itself (see [`Self::thinking_off`]).
    pub fn thinking_off(mut self) -> Self {
        self.thinking = ThinkingMode::Disabled;
        self.thinking_off = true;
        self
    }

    pub fn thinking(mut self, thinking: ThinkingMode) -> Self {
        self.thinking = thinking;
        self
    }

    pub fn max_tokens(mut self, max_tokens: usize) -> Self {
        self.max_tokens = max_tokens.max(1);
        self
    }

    pub fn time_cap_secs(mut self, secs: u64) -> Self {
        self.time_cap_secs = secs.max(1);
        self
    }

    /// Permit exactly one physical request. This is required when the caller
    /// reserves a hard token/cost budget per request.
    pub fn single_attempt(mut self) -> Self {
        self.max_attempts = 1;
        self.retry_gateway_timeout = false;
        self
    }

    /// Bound raw response bytes before the SSE parser or collector can grow.
    pub fn response_byte_limit(mut self, bytes: usize) -> Self {
        self.response_byte_limit = Some(bytes.max(1));
        self
    }

    /// Retain `Ok(ChatResponse)` when provider-reported prompt tokens fall below
    /// the armed prompt floor, leaving `prompt_floor_verified == Some(false)` in
    /// the usage ledger for callers that downgrade status (e.g. `AnalysisPartial`).
    pub fn degrade_on_prompt_floor_violation(mut self) -> Self {
        self.degrade_on_prompt_floor_violation = true;
        self
    }

    /// Alias for [`Self::degrade_on_prompt_floor_violation`].
    pub fn allow_degraded_prompt_floor(self) -> Self {
        self.degrade_on_prompt_floor_violation()
    }

    /// Fail closed with [`ApiError::ContextOverflow`] when the side call's
    /// requested `max_tokens` exceeds the remaining context-window budget.
    pub fn require_unclamped_max_tokens(mut self) -> Self {
        self.require_unclamped_max_tokens = true;
        self
    }

    /// The binding cap: the side-call cap, tightened by `agent.max_call_secs`.
    pub(crate) fn effective_cap_secs(&self, max_call_secs: Option<u64>) -> u64 {
        match max_call_secs.filter(|s| *s > 0) {
            Some(cap) => self.time_cap_secs.min(cap),
            None => self.time_cap_secs,
        }
        .max(1)
    }
}

/// A side call ([`SideCall`]) hit its wall-time cap and was aborted.
///
/// Deliberately NOT [`CallTimeBudgetExceeded`]: that type is a run-terminal
/// budget stop for the main turn, while a side call timing out only means
/// the auxiliary result is unavailable — callers report it (e.g. "requirements
/// audit: NOT PERFORMED") and carry on.
#[derive(Debug, Clone)]
pub struct SideCallTimeout {
    pub purpose: &'static str,
    pub elapsed_secs: u64,
    pub limit_secs: u64,
}

impl std::fmt::Display for SideCallTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "side call '{}' exceeded its time cap: {}s >= {}s",
            self.purpose, self.elapsed_secs, self.limit_secs
        )
    }
}

impl std::error::Error for SideCallTimeout {}

/// A 502/503/504 that arrived after at least this long is treated as a
/// gateway cut, whatever its body says: a genuinely overloaded backend
/// answers 503 immediately, a proxy answers it when its own timer fires.
pub(crate) const GATEWAY_TIMEOUT_MIN_ELAPSED_SECS: u64 = 60;

/// Lower-case body markers that name a proxy/tunnel timeout.
const GATEWAY_TIMEOUT_BODY_MARKERS: &[&str] = &[
    "err_ngrok_3004",
    "gateway timeout",
    "gateway time-out",
    "upstream request timeout",
    "upstream timed out",
];

/// Lower-case body markers indicating that a text-only backend rejected a
/// multimodal (`image_url`) request payload.
const MULTIMODAL_REJECTION_BODY_MARKERS: &[&str] = &[
    "engine_error",
    "image_url",
    "multimodal",
    "does not support image",
    "vision is not",
    "image input",
];

/// Whether a serialized chat-completion request body carries at least one
/// `image_url` content block inside `messages`.
pub(crate) fn body_has_image_url(request_body: &serde_json::Value) -> bool {
    request_body
        .get("messages")
        .and_then(|m| m.as_array())
        .is_some_and(|msgs| {
            msgs.iter().any(|msg| {
                msg.get("content")
                    .and_then(|c| c.as_array())
                    .is_some_and(|blocks| {
                        blocks.iter().any(|b| {
                            b.get("type").and_then(|t| t.as_str()) == Some("image_url")
                                || b.get("image_url").is_some()
                        })
                    })
            })
        })
}

/// Detect when a backend rejects a multimodal (`image_url`) request with an
/// engine or schema error (such as SGLang/vLLM returning HTTP 500
/// `{"error":{"type":"engine_error"}}` when no vision tower / `--mmproj` is
/// loaded, or HTTP 400/415/422/501 naming `image_url` / `multimodal`).
///
/// Retrying a deterministic capability mismatch against the same text-only
/// model burns the entire 5xx retry backoff budget for nothing.
pub(crate) fn is_multimodal_engine_rejection(
    status: u16,
    error_body: &str,
    request_body: &serde_json::Value,
) -> bool {
    if !matches!(status, 400 | 415 | 422 | 500 | 501) {
        return false;
    }
    if !body_has_image_url(request_body) {
        return false;
    }
    let lower = error_body.to_lowercase();
    MULTIMODAL_REJECTION_BODY_MARKERS
        .iter()
        .any(|marker| lower.contains(*marker))
}

pub(crate) fn format_multimodal_rejection_hint(
    endpoint: &str,
    status: reqwest::StatusCode,
    error_body: String,
) -> String {
    let redacted_endpoint = crate::config::redact_endpoint(endpoint);
    format!(
        "{}\nHint: the request contained `image_url` multimodal content and '{}' rejected it (HTTP {}). \
         This model or server engine may not have a vision encoder loaded; use a vision-capable model \
         or run `selfware llm-doctor` to check vision support.",
        error_body.trim(),
        redacted_endpoint,
        status.as_u16()
    )
}

/// Classify a retryable HTTP error as a gateway timeout
/// ([`ApiError::GatewayTimeout`]): status 502/503/504 AND either a body that
/// names a proxy timeout (`ERR_NGROK_3004`, "gateway timeout", …) or an
/// arrival at least [`GATEWAY_TIMEOUT_MIN_ELAPSED_SECS`] after the request was
/// sent. `None` for everything else (a fast plain 503 stays an ordinary
/// retryable error — the kvstore_ext run recovered from one on retry).
pub(crate) fn classify_gateway_timeout(
    status: u16,
    body: &str,
    elapsed: Duration,
) -> Option<ApiError> {
    if !matches!(status, 502..=504) {
        return None;
    }
    let lower = body.to_lowercase();
    let marker = GATEWAY_TIMEOUT_BODY_MARKERS
        .iter()
        .find(|m| lower.contains(*m))
        .copied();
    let long_wait = elapsed >= Duration::from_secs(GATEWAY_TIMEOUT_MIN_ELAPSED_SECS);
    if marker.is_none() && !long_wait {
        return None;
    }
    // The ngrok body is a ~2 KB HTML page; name the marker, not the page.
    let detail = match marker {
        Some(m) if m.starts_with("err_ngrok") => {
            "ngrok gateway error ERR_NGROK_3004 (invalid or incomplete upstream response)"
                .to_string()
        }
        Some(m) => format!("body names a proxy timeout ({m:?})"),
        None => format!(
            "5xx arrived after {}s — the wait itself marks a proxy cut-off",
            elapsed.as_secs()
        ),
    };
    Some(ApiError::GatewayTimeout {
        status,
        elapsed_secs: elapsed.as_secs(),
        detail,
    })
}

/// Bound a side-call request body: clamp `max_tokens` (and any provider
/// reasoning budget) and lower every reasoning-effort pin the session's
/// `extra_body` set, in all the placements `merge_extra_body` accepts
/// (top-level `reasoning_effort`, `chat_template_kwargs.reasoning_effort`,
/// OpenRouter `reasoning.effort`). Keys the session did not set are not
/// added — an endpoint that never saw them may reject them.
pub(crate) fn apply_side_call_bounds(body: &mut serde_json::Value, max_tokens: usize) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let current = obj
        .get("max_tokens")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(max_tokens);
    obj.insert(
        "max_tokens".into(),
        serde_json::json!(current.min(max_tokens)),
    );
    if let Some(v) = obj.get("max_completion_tokens").and_then(|v| v.as_u64()) {
        obj.insert(
            "max_completion_tokens".into(),
            serde_json::json!((v as usize).min(max_tokens)),
        );
    }
    let effort = serde_json::json!(SideCall::REASONING_EFFORT);
    if obj.contains_key("reasoning_effort") {
        obj.insert("reasoning_effort".into(), effort.clone());
    }
    if let Some(serde_json::Value::Object(kwargs)) = obj.get_mut("chat_template_kwargs") {
        if kwargs.contains_key("reasoning_effort") {
            kwargs.insert("reasoning_effort".into(), effort.clone());
        }
    }
    let reasoning_cap = (max_tokens / 2).max(1);
    if let Some(serde_json::Value::Object(reasoning)) = obj.get_mut("reasoning") {
        if reasoning.contains_key("effort") {
            reasoning.insert("effort".into(), effort.clone());
        }
        if let Some(v) = reasoning.get("max_tokens").and_then(|v| v.as_u64()) {
            reasoning.insert(
                "max_tokens".into(),
                serde_json::json!((v as usize).min(reasoning_cap)),
            );
        }
    }
    if let Some(serde_json::Value::Object(thinking)) = obj.get_mut("thinking") {
        if let Some(v) = thinking.get("budget_tokens").and_then(|v| v.as_u64()) {
            thinking.insert(
                "budget_tokens".into(),
                serde_json::json!((v as usize).min(reasoning_cap)),
            );
        }
    }
}

/// Per-request knobs for the streaming send loop. The main turn uses the
/// session retry count and `agent.max_call_secs`; a side call uses its own
/// short cap and explicit attempt budget, and returns a gateway timeout to
/// the wrapper, which may make one retry at the caller's `max_tokens` when enabled.
#[derive(Debug, Clone, Copy)]
struct StreamSendOpts {
    call_cap_secs: Option<u64>,
    max_attempts: u32,
    side_call: bool,
    response_byte_limit: usize,
    degrade_on_prompt_floor_violation: bool,
    requested_max_tokens: Option<usize>,
}

/// Typed cap error when a per-call timeout was actually the configured
/// `agent.max_call_secs` firing. Call sites fold the cap into their deadline
/// alongside the adaptive/wall bounds; the elapsed check discriminates which
/// bound fired, since they share one clock. `None` when uncapped or when less
/// than the cap has elapsed (i.e. the adaptive or wall bound fired instead).
fn call_cap_exceeded(call_cap_secs: Option<u64>, started: Instant) -> Option<anyhow::Error> {
    let cap = call_cap_secs?;
    let elapsed = started.elapsed();
    if elapsed < Duration::from_secs(cap) {
        return None;
    }
    Some(
        CallTimeBudgetExceeded {
            elapsed_secs: elapsed.as_secs(),
            limit_secs: cap,
        }
        .into(),
    )
}

struct ChatCallResult {
    response: ChatResponse,
    body: serde_json::Value,
    coverage: super::usage::UsageCoverage,
    accounted_usage: Usage,
    winning_usage: Usage,
    winning_coverage: super::usage::UsageCoverage,
    winning_raw_prompt_present: bool,
}

fn measured_chat_tokens(body: &serde_json::Value, response: &ChatResponse) -> (usize, usize) {
    let messages: Vec<Message> =
        serde_json::from_value(body["messages"].clone()).unwrap_or_default();
    let tools: Option<Vec<ToolDefinition>> = body
        .get("tools")
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    let prompt =
        estimate_messages_tokens(&messages) + estimate_tool_definitions_tokens_opt(tools.as_ref());
    let mut output = String::new();
    for choice in &response.choices {
        output.push_str(&choice.message.content.text_all());
        if let Some(reasoning) = &choice.message.reasoning_content {
            output.push_str(reasoning);
        }
        if let Some(calls) = &choice.message.tool_calls {
            for call in calls {
                output.push_str(&call.function.name);
                output.push_str(&call.function.arguments);
            }
        }
    }
    (prompt, crate::token_count::estimate_content_tokens(&output))
}

/// Change the complete wire protocol together: schema, instructions, and history.
/// Image blocks and ordinary user/assistant text retain their original provenance.
///
/// Tool definitions come from `tools` (the caller's authoritative list, which
/// `attach_tools` no longer writes into the body when native FC is off) and
/// fall back to `body["tools"]` for call sites that only hold a wire body —
/// the tool-mode-400 retry / latched paths, where native FC was on so the
/// field is still present. The definitions are embedded into the XML-protocol
/// system prompt and are removed from the final wire body.
fn record_verified_image_projections(
    messages: &[Message],
    store: &std::sync::Mutex<std::collections::HashMap<String, usize>>,
) {
    let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
    for msg in messages {
        if let MessageContent::Blocks(blocks) = &msg.content {
            for block in blocks {
                if let ContentBlock::ImageUrl { image_url } = block {
                    if let Some(n) = image_url.measured_tokens.filter(|n| *n > 0) {
                        guard.insert(image_url.url.clone(), n);
                    }
                }
            }
        }
    }
}

fn restore_verified_image_projections(
    messages: &mut [Message],
    store: &std::sync::Mutex<std::collections::HashMap<String, usize>>,
) {
    let guard = store.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_empty() {
        return;
    }
    for msg in messages {
        if let MessageContent::Blocks(blocks) = &mut msg.content {
            for block in blocks {
                if let ContentBlock::ImageUrl { image_url } = block {
                    if image_url.measured_tokens.is_none() {
                        if let Some(&n) = guard.get(&image_url.url) {
                            image_url.measured_tokens = Some(n);
                        }
                    }
                }
            }
        }
    }
}

fn convert_body_to_xml(
    body: &mut serde_json::Value,
    tools: &Option<Vec<ToolDefinition>>,
    context_limit: usize,
    guard_assistant_prefill: bool,
    verified_image_projections: &std::sync::Mutex<std::collections::HashMap<String, usize>>,
) -> Result<()> {
    let tools = if tools.is_some() {
        tools.clone()
    } else {
        body.get("tools")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    };
    let mut messages: Vec<Message> = serde_json::from_value(body["messages"].clone())?;
    restore_verified_image_projections(&mut messages, verified_image_projections);
    if tools.is_none()
        && !messages
            .iter()
            .any(|message| message.role == "tool" || message.tool_calls.is_some())
    {
        return Ok(());
    }
    for message in &mut messages {
        if let Some(calls) = message.tool_calls.take() {
            for call in calls {
                let xml = format!(
                    "\n<tool><name>{}</name><arguments>{}</arguments></tool>",
                    call.function.name, call.function.arguments
                );
                match &mut message.content {
                    MessageContent::Text(text) => text.push_str(&xml),
                    MessageContent::Blocks(blocks) => blocks.push(ContentBlock::Text { text: xml }),
                }
            }
        }
        if message.role == "tool" {
            message.role = "user".into();
            let label = format!(
                "Tool result ({}):\n",
                message
                    .name
                    .as_deref()
                    .or(message.tool_call_id.as_deref())
                    .unwrap_or("tool")
            );
            match &mut message.content {
                MessageContent::Text(text) => text.insert_str(0, &label),
                MessageContent::Blocks(blocks) => {
                    blocks.insert(0, ContentBlock::Text { text: label })
                }
            }
        }
        message.tool_call_id = None;
        message.name = None;
    }
    if let Some(tools) = tools {
        let tools_json = serde_json::to_string(&tools).unwrap_or_default();
        messages.insert(0, Message::system(format!(
            "Tool protocol: this provider uses XML tool calls. To invoke a tool, output <tool><name>TOOL_NAME</name><arguments>{{JSON_ARGUMENTS}}</arguments></tool>. Use the exact names and JSON parameter schemas below. Tool results arrive as user messages labeled Tool result.\nAvailable tools (JSON schemas):\n{tools_json}"
        )));
    }
    canonicalize_message_order_with_options(&mut messages, guard_assistant_prefill);
    let (raw_fit, cal_fit) =
        crate::token_count::measure_raw_and_calibrated_input_tokens_for_fit(&messages, None);
    let requested_output = body["max_tokens"].as_u64().unwrap_or(512) as usize;
    let budget = resolve_output_token_budget_for_fit(
        requested_output,
        raw_fit,
        cal_fit,
        context_limit,
        512,
        "XML tool protocol",
    )?;
    body["max_tokens"] = serde_json::json!(budget.effective_max_tokens);
    body["messages"] = serde_json::to_value(messages)?;
    if let Some(object) = body.as_object_mut() {
        object.remove("tools");
        object.remove("tool_choice");
        object.remove("parallel_tool_calls");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutputTokenBudget {
    pub requested_max_tokens: usize,
    pub effective_max_tokens: usize,
    pub clamped: bool,
}

/// Checked output-token context-window fitter that rejects unmeasured images or
/// `chars/N` heuristic tokenizer fallback before admitting a request (`AGENTS.md` Rule 4).
pub(crate) fn resolve_output_token_budget_for_fit(
    requested_max_tokens: usize,
    raw_fit: crate::token_count::TokenFitMeasurement,
    calibrated_fit: crate::token_count::TokenFitMeasurement,
    context_length: usize,
    min_output: usize,
    context_label: &str,
) -> Result<OutputTokenBudget> {
    if raw_fit.used_heuristic_fallback || calibrated_fit.used_heuristic_fallback {
        let msg = format!(
            "input_tokens ({} raw, {} calibrated) used chars/N heuristic tokenizer fallback for context_length ({context_length}) ({context_label}). Refusing unmeasured context-window fit.",
            raw_fit.tokens, calibrated_fit.tokens
        );
        tracing::error!("CONTEXT OVERFLOW: {}", msg);
        return Err(ApiError::ContextOverflow(msg).into());
    }
    let unmeasured_images = raw_fit
        .unmeasured_images
        .max(calibrated_fit.unmeasured_images);
    if unmeasured_images > 0 {
        let msg = format!(
            "request contains {unmeasured_images} image(s) without a measured image-token projection (vision tile formulas cannot admit context fit) for context_length ({context_length}) ({context_label}). Refusing unmeasured context-window fit."
        );
        tracing::error!("CONTEXT OVERFLOW: {}", msg);
        return Err(ApiError::ContextOverflow(msg).into());
    }
    resolve_output_token_budget(
        requested_max_tokens,
        raw_fit.tokens,
        calibrated_fit.tokens,
        context_length,
        min_output,
        context_label,
    )
}

/// Shared output-token context-window fitter across `build_chat_body_inner`,
/// `chat_with_profile`, and `convert_body_to_xml`.
pub(crate) fn resolve_output_token_budget(
    requested_max_tokens: usize,
    raw_input_tokens: usize,
    calibrated_input_tokens: usize,
    context_length: usize,
    min_output: usize,
    context_label: &str,
) -> Result<OutputTokenBudget> {
    if raw_input_tokens.saturating_add(min_output) > context_length {
        let msg = format!(
            "input_tokens ({raw_input_tokens} raw, {calibrated_input_tokens} calibrated) + min_output ({min_output}) > context_length ({context_length}) ({context_label}). Context trimming failed to stay within limits."
        );
        tracing::error!("CONTEXT OVERFLOW: {}", msg);
        return Err(ApiError::ContextOverflow(msg).into());
    }
    let available_for_output =
        if calibrated_input_tokens.saturating_add(min_output) <= context_length {
            context_length.saturating_sub(calibrated_input_tokens)
        } else {
            context_length.saturating_sub(raw_input_tokens)
        };
    if available_for_output < min_output {
        let msg = format!(
            "available_for_output ({available_for_output}) < min_output ({min_output}) for context_length ({context_length}) ({context_label}). Context trimming failed to stay within limits."
        );
        tracing::error!("CONTEXT OVERFLOW: {}", msg);
        return Err(ApiError::ContextOverflow(msg).into());
    }
    let effective_max_tokens = requested_max_tokens.min(available_for_output);
    let clamped = effective_max_tokens < requested_max_tokens;
    if clamped {
        warn!(
            context = %context_label,
            requested_max_tokens,
            effective_max_tokens,
            raw_input_tokens,
            calibrated_input_tokens,
            context_length,
            "Clamped max_tokens to fit remaining context window"
        );
    }
    Ok(OutputTokenBudget {
        requested_max_tokens,
        effective_max_tokens,
        clamped,
    })
}

fn estimate_body_prompt_tokens(body: &serde_json::Value) -> usize {
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};
    use std::sync::{LazyLock, Mutex};

    static BODY_TOOLS_CACHE: LazyLock<Mutex<HashMap<(u64, usize), usize>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    let msg_tokens = body
        .get("messages")
        .and_then(|m| serde_json::from_value::<Vec<Message>>(m.clone()).ok())
        .map(|msgs| estimate_messages_tokens(&msgs))
        .or_else(|| {
            body.get("messages")
                .and_then(|m| serde_json::to_string(m).ok())
                .map(|s| crate::token_count::estimate_content_tokens(&s))
        })
        .unwrap_or(0);
    let tool_tokens = body
        .get("tools")
        .and_then(|t| {
            let raw = serde_json::to_string(t).ok()?;
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            raw.hash(&mut hasher);
            let key = (hasher.finish(), raw.len());
            if let Ok(cache) = BODY_TOOLS_CACHE.lock() {
                if let Some(&cached) = cache.get(&key) {
                    return Some(cached);
                }
            }
            let parsed: Vec<ToolDefinition> = serde_json::from_str(&raw).ok()?;
            let measured = estimate_tool_definitions_tokens(&parsed);
            if let Ok(mut cache) = BODY_TOOLS_CACHE.lock() {
                if cache.len() >= 256 {
                    cache.clear();
                }
                cache.insert(key, measured);
            }
            Some(measured)
        })
        .unwrap_or(0);
    msg_tokens + tool_tokens
}

/// Retry configuration for API calls
#[derive(Clone, Debug)]
pub struct RetryConfig {
    /// Maximum number of retry attempts
    pub max_retries: u32,
    /// Initial delay between retries (doubles each attempt)
    pub initial_delay_ms: u64,
    /// Maximum delay between retries
    pub max_delay_ms: u64,
    /// HTTP status codes that should trigger a retry
    pub retryable_status_codes: Vec<u16>,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_retries: 3,
            initial_delay_ms: 1000,
            max_delay_ms: 30000,
            retryable_status_codes: vec![429, 500, 502, 503, 504],
        }
    }
}

impl RetryConfig {
    pub fn from_settings(settings: &crate::config::RetrySettings) -> Self {
        Self {
            max_retries: settings.max_retries,
            initial_delay_ms: settings.base_delay_ms,
            max_delay_ms: settings.max_delay_ms,
            retryable_status_codes: vec![429, 500, 502, 503, 504],
        }
    }
}

/// HTTP client for OpenAI-compatible chat completion APIs.
///
/// Supports both synchronous and streaming requests, native tool calling,
/// thinking/reasoning modes, and configurable retry logic.
#[derive(Clone)]
pub struct ApiClient {
    /// HTTP client with a total `.timeout()`, used only by the short FIM
    /// completion path (`complete`). The chat/stream paths use `stream_client`
    /// and bound their own response wait instead.
    client: Client,
    /// HTTP client for chat/stream requests.  Built without a total
    /// `.timeout()` so that long generations from slow models are not truncated
    /// mid-flight; each request bounds its own response wait (streaming:
    /// per-chunk stall timeout; non-streaming: a generous header/response
    /// `tokio::time::timeout`).
    stream_client: Client,
    config: crate::config::Config,
    pub(crate) base_url: String,
    pub(crate) retry_config: RetryConfig,
    circuit_breaker: Arc<CircuitBreaker>,
    /// Progress emitter for `LlmRequestSent` / `LlmResponseReceived` events.
    /// Defaults to a no-op; the agent installs a real emitter via
    /// [`Self::with_progress_emitter`] so the same observability pipe used by
    /// step / tool events also covers the LLM round trip.
    progress_emitter: Arc<dyn crate::agent::progress::ProgressEmitter>,
    /// Per-task wall-clock anchor latched on the first billable request, shared
    /// across clones and rebuilds, and cleared by [`Self::reset_wall_budget`].
    wall_budget_start: Arc<std::sync::Mutex<Option<Instant>>>,
    /// Capabilities are scoped to endpoint AND model; credentials do not reset them.
    native_fc_disabled: Arc<std::sync::Mutex<std::collections::HashSet<(String, String)>>>,
    /// Endpoints/models that returned an HTTP 400 assistant-prefill rejection
    /// and latched the `"Continue with the task."` tail guard for the session.
    prefill_guard_latched: Arc<std::sync::Mutex<std::collections::HashSet<(String, String)>>>,
    verified_image_projections: Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>,
    usage_ledger: super::usage::UsageLedger,
    /// Rolling estimate of the endpoint's effective generation speed
    /// (completion tokens / wall seconds of the whole call, EMA). Drives the
    /// adaptive non-streaming response timeout so slow local CPU servers get
    /// proportionally longer budgets than fast remote ones.
    pub(crate) speed_tracker: Arc<std::sync::Mutex<ServerSpeedTracker>>,
    /// Disables `reqwest`'s internal HTTP/2 protocol-nack retries (`retry::never()`)
    /// so non-idempotent POSTs are never replayed beneath the application loop.
    pub(crate) single_physical_request: bool,
    /// Whether environment proxies were explicitly disabled for this client
    /// regardless of endpoint locality (e.g., artifact harness).
    force_no_proxy: bool,
    /// Latched true when the last transport attempt saw a TCP/DNS `is_connect()`
    /// failure and cleared whenever HTTP response headers arrive, so even a
    /// `max_wall_secs` cutoff mid-retry-backoff classifies `unreachable_endpoint`
    /// rather than `slow_prefill` (`P0.A #3`).
    saw_unreachable_connect: Arc<std::sync::atomic::AtomicBool>,
    /// Test-only override for the zero-content long-call threshold, so unit
    /// tests can exercise the typed outcome without waiting out the real
    /// (60 s) constant.
    #[cfg(test)]
    pub(crate) zero_content_threshold_override_ms: Option<u64>,
    /// Test-only override for the side-call waiting-heartbeat cadence
    /// (`llm_wait::LLM_WAIT_TICK`, 15 s), so a test can observe heartbeats
    /// without a 15-second server stall.
    #[cfg(test)]
    pub(crate) side_call_wait_tick_override: Option<Duration>,
}

/// EMA of observed effective generation speed (tokens/second) for an
/// endpoint. "Effective" means completion tokens over the full call's wall
/// time (queue + prefill + decode), which is deliberately conservative: it
/// underestimates true decode speed and therefore lengthens timeouts.
#[derive(Debug, Default)]
pub(crate) struct ServerSpeedTracker {
    ema_tps: Option<f64>,
}

impl ServerSpeedTracker {
    /// Weight of each new sample in the moving average.
    const EMA_ALPHA: f64 = 0.4;

    pub(crate) fn new() -> Self {
        Self { ema_tps: None }
    }

    /// Fold one observation into the average. Non-positive and non-finite
    /// samples are rejected (a zero-token or failed call says nothing about
    /// server speed).
    pub(crate) fn record(&mut self, tps: f64) {
        if !tps.is_finite() || tps <= 0.0 {
            return;
        }
        self.ema_tps = Some(match self.ema_tps {
            None => tps,
            Some(ema) => ema + Self::EMA_ALPHA * (tps - ema),
        });
    }

    /// Current speed estimate in tokens/second, if any sample was recorded.
    pub(crate) fn estimate(&self) -> Option<f64> {
        self.ema_tps
    }
}

/// Default wall-time threshold for the zero-content long-call outcome.
/// See [`ApiClient::zero_content_long_call_threshold_ms`].
const ZERO_CONTENT_LONG_CALL_THRESHOLD_MS: u64 = 60_000;

/// A response carrying no usable payload on ANY choice: empty text content,
/// no tool calls, no reasoning trace. The non-streaming mirror of the
/// streaming side's `is_unexplained_empty_stream` discrimination
/// (`src/agent/streaming.rs`), minus the terminal-signal terms that only
/// exist on a stream.
fn zero_content_response(resp: &ChatResponse) -> bool {
    resp.choices.iter().all(|c| {
        c.message.content.text_all().trim().is_empty()
            && c.message
                .tool_calls
                .as_ref()
                .is_none_or(|calls| calls.is_empty())
            && [
                c.reasoning_content.as_deref(),
                c.message.reasoning_content.as_deref(),
            ]
            .into_iter()
            .flatten()
            .all(|r| r.trim().is_empty())
    })
}

/// Set `chat_template_kwargs.enable_thinking` on a request body, keeping the
/// other template kwargs (`preserve_thinking`, ...). Toggling it changes only
/// the generation prompt the template appends, not the rendered history.
/// Measured on llm.selfware.design (2026-09-27, see
/// `docs/model-playbook.md` § per-workload quotas): `false` yields zero
/// reasoning tokens.
pub(crate) fn set_enable_thinking(body: &mut serde_json::Value, enable: bool) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let kwargs = obj
        .entry("chat_template_kwargs")
        .or_insert_with(|| serde_json::json!({}));
    if !kwargs.is_object() {
        *kwargs = serde_json::json!({});
    }
    if let Some(map) = kwargs.as_object_mut() {
        map.insert("enable_thinking".into(), serde_json::Value::Bool(enable));
    }
}

/// Whether an `extra_body` already pins reasoning behavior, in EITHER placement.
///
/// Top-level `reasoning_effort` / `reasoning` is the OpenAI-style spelling.
/// Qwen/SGLang chat templates take the same settings nested under
/// `chat_template_kwargs`, and a check that looked only at the top level left a
/// nested pin invisible — the bounded-reasoning retry would then add a
/// conflicting top-level key beside the user's own.
///
/// This lives as one free function on purpose. The client path and the profile
/// path each had their own copy, so fixing one of them fixed exactly one of
/// them; a cross-distribution install test caught the other still wrong.
pub fn extra_body_pins_reasoning(
    extra_body: Option<&serde_json::Map<String, serde_json::Value>>,
) -> bool {
    fn pins(map: &serde_json::Map<String, serde_json::Value>) -> bool {
        map.contains_key("reasoning_effort")
            || map.contains_key("reasoning")
            || map.contains_key("enable_thinking")
    }
    extra_body.is_some_and(|map| {
        pins(map)
            || map
                .get("chat_template_kwargs")
                .and_then(|value| value.as_object())
                .is_some_and(pins)
    })
}

impl ApiClient {
    fn is_https_endpoint(endpoint: &str) -> bool {
        url::Url::parse(endpoint.trim())
            .map(|u| u.scheme().eq_ignore_ascii_case("https"))
            .unwrap_or_else(|_| {
                endpoint
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("https://")
            })
    }

    fn endpoint_uses_ngrok_edge(endpoint: &str) -> bool {
        let Some(host) = url::Url::parse(endpoint.trim())
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        else {
            return false;
        };
        host == "llm.selfware.design"
            || host.ends_with(".ngrok-free.app")
            || host.ends_with(".ngrok.app")
            || host.ends_with(".ngrok.io")
            || host.ends_with(".ngrok.dev")
            || host.ends_with(".ngrok-free.dev")
    }

    fn apply_transport_policy_for_endpoint(
        builder: reqwest::ClientBuilder,
        endpoint: &str,
        disable_environment_proxies: bool,
        https_only: bool,
        _single_physical_request: bool,
    ) -> reqwest::ClientBuilder {
        let builder = builder.user_agent(concat!("selfware/", env!("CARGO_PKG_VERSION")));
        let builder = if Self::endpoint_uses_ngrok_edge(endpoint) {
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(
                reqwest::header::HeaderName::from_static("ngrok-skip-browser-warning"),
                reqwest::header::HeaderValue::from_static("true"),
            );
            builder.default_headers(headers)
        } else {
            builder
        };
        let builder = if disable_environment_proxies {
            builder.no_proxy()
        } else {
            builder
        };
        let builder = if https_only {
            builder.https_only(true)
        } else {
            builder
        };
        // Every ApiClient issues non-idempotent completion / chat / tool POSTs;
        // disable reqwest's HTTP/2 protocol-nack / GOAWAY NO_ERROR replay unconditionally.
        builder.retry(reqwest::retry::never())
    }

    fn stream_client_for_endpoint(&self, endpoint: &str) -> Result<std::borrow::Cow<'_, Client>> {
        let target_https = Self::is_https_endpoint(endpoint);
        let base_https = Self::is_https_endpoint(&self.base_url);
        let target_no_proxy = self.force_no_proxy || crate::config::is_local_endpoint(endpoint);
        let base_no_proxy = self.force_no_proxy || crate::config::is_local_endpoint(&self.base_url);
        if target_https == base_https && target_no_proxy == base_no_proxy {
            return Ok(std::borrow::Cow::Borrowed(&self.stream_client));
        }
        let client = Self::apply_transport_policy_for_endpoint(
            Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none()),
            endpoint,
            target_no_proxy,
            target_https,
            self.single_physical_request,
        )
        .build()
        .context("Failed to build profile streaming HTTP client")?;
        Ok(std::borrow::Cow::Owned(client))
    }

    pub fn new(config: &crate::config::Config) -> Result<Self> {
        Self::new_with_transport_policy(config, false, true)
    }

    /// Build the model transport used for source-bearing artifact calls.
    /// Environment proxies are disabled so a loopback endpoint remains local;
    /// redirects and HTTP/2 protocol-nack retries are disabled across all API
    /// clients so POSTs are never moved or replayed beneath the caller.
    pub(crate) fn new_for_artifact_harness(config: &crate::config::Config) -> Result<Self> {
        // The artifact runtime reserves one bounded completion against the
        // measured messages it constructs. General-purpose `extra_body`
        // fields can add unmeasured schemas, re-enable thinking, multiply
        // generations (`best_of`/beam search), or route to another provider.
        // Remove them from both top-level and named profiles at this authority
        // boundary instead of trying to maintain a growing denylist.
        let mut artifact_config = config.clone();
        artifact_config.extra_body = None;
        for profile in artifact_config.models.values_mut() {
            profile.extra_body = None;
        }
        Self::new_with_transport_policy(&artifact_config, true, true)
    }

    /// Build both underlying `reqwest::Client` instances with redirects and
    /// protocol-nack retries disabled; local endpoints also force `no_proxy`.
    fn new_with_transport_policy(
        config: &crate::config::Config,
        disable_environment_proxies: bool,
        single_physical_request: bool,
    ) -> Result<Self> {
        // Validate shared budget/timeout invariants (`None` / `0` / `0.0` = uncapped
        // for optional `Option<...>` caps; zero required bounds and negative,
        // non-finite, or overflow caps fail closed with `BudgetValidationError`).
        config
            .validate_budget_invariants()
            .map_err(anyhow::Error::new)?;

        // Initialize the embedded local BPE rank tables once at client construction
        // without triggering any Hugging Face filesystem or network lookup (`P1 #5b`).
        crate::token_count::warmup_embedded_bpe();

        let force_no_proxy = disable_environment_proxies;
        let disable_environment_proxies =
            disable_environment_proxies || crate::config::is_local_endpoint(&config.endpoint);
        let https_only = Self::is_https_endpoint(&config.endpoint);
        // Total-timeout client, used only by the short FIM `complete` path.
        let request_timeout = config.agent.step_timeout_secs.max(60);
        let client = Self::apply_transport_policy_for_endpoint(
            Client::builder()
                .timeout(Duration::from_secs(request_timeout))
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none()),
            &config.endpoint,
            disable_environment_proxies,
            https_only,
            single_physical_request,
        )
        .build()
        .context("Failed to build HTTP client")?;

        // Chat/stream client: NO total `.timeout()`. Both the streaming and the
        // non-streaming chat paths bound their own response wait (streaming: a
        // header timeout + per-chunk stall detection; non-streaming: a generous
        // header/response `tokio::time::timeout`) so a slow-but-healthy
        // generation from a local model is never aborted mid-flight.
        let stream_client = Self::apply_transport_policy_for_endpoint(
            Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none()),
            &config.endpoint,
            disable_environment_proxies,
            https_only,
            single_physical_request,
        )
        .build()
        .context("Failed to build streaming HTTP client")?;

        // Request-boundary credential enforcement: never build a client that
        // would send the API key to an endpoint that leaks it — plaintext HTTP
        // to a remote host, or a URL embedding userinfo (user:pass@host). This
        // covers programmatic clients, recovery endpoint switches, and profile
        // endpoints that never went through Config::load's checks.
        crate::config::api_key::assert_credential_endpoint_safe(
            &config.endpoint,
            config.api_key.is_some(),
        )?;

        if config.endpoint.starts_with("http://")
            && !crate::config::is_local_endpoint(&config.endpoint)
        {
            let redacted_endpoint = crate::config::redact_endpoint(&config.endpoint);
            warn!(
                endpoint = %redacted_endpoint,
                "API endpoint uses HTTP \u{2014} credentials may be transmitted in plaintext. \
                 Use HTTPS in production."
            );
        }

        let mut normalized_config = config.clone();
        normalized_config
            .agent
            .validate_and_normalize_optional_caps()
            .map_err(anyhow::Error::new)?;
        crate::config::normalize_legacy_model_override(
            &normalized_config.endpoint,
            &mut normalized_config.model,
        );
        for profile in normalized_config.models.values_mut() {
            crate::config::normalize_legacy_model_override(&profile.endpoint, &mut profile.model);
        }

        Ok(Self {
            client,
            stream_client,
            base_url: normalized_config.endpoint.clone(),
            retry_config: RetryConfig::from_settings(&normalized_config.retry),
            config: normalized_config,
            circuit_breaker: Arc::new(CircuitBreaker::new(CircuitBreakerConfig::default())),
            progress_emitter: Arc::new(crate::agent::progress::NoopProgressEmitter),
            wall_budget_start: Arc::new(std::sync::Mutex::new(None)),
            native_fc_disabled: Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
            prefill_guard_latched: Arc::new(
                std::sync::Mutex::new(std::collections::HashSet::new()),
            ),
            verified_image_projections: Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            usage_ledger: super::usage::UsageLedger::default(),
            speed_tracker: Arc::new(std::sync::Mutex::new(ServerSpeedTracker::new())),
            single_physical_request,
            force_no_proxy,
            saw_unreachable_connect: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(test)]
            zero_content_threshold_override_ms: None,
            #[cfg(test)]
            side_call_wait_tick_override: None,
        })
    }

    pub fn saw_unreachable_connect(&self) -> bool {
        self.saw_unreachable_connect
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn clear_unreachable_connect(&self) {
        self.saw_unreachable_connect
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    fn is_unreachable_connect_error(e: &reqwest::Error) -> bool {
        if e.is_connect() {
            return true;
        }
        let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e);
        while let Some(err) = cur {
            if let Some(io_err) = err.downcast_ref::<std::io::Error>() {
                if matches!(
                    io_err.kind(),
                    std::io::ErrorKind::ConnectionRefused
                        | std::io::ErrorKind::AddrNotAvailable
                        | std::io::ErrorKind::NetworkUnreachable
                        | std::io::ErrorKind::HostUnreachable
                ) {
                    return true;
                }
            }
            let lower = err.to_string().to_ascii_lowercase();
            if lower.contains("connection refused")
                || lower.contains("error trying to connect")
                || lower.contains("tcp connect error")
                || lower.contains("dns error")
                || lower.contains("failed to lookup address")
            {
                return true;
            }
            cur = err.source();
        }
        false
    }

    /// Response timeout for the non-streaming chat path, adapted to the
    /// endpoint's measured generation speed.
    ///
    /// The estimate is `max_tokens / effective_tps * SAFETY_FACTOR`, floored at
    /// 600 s (or `agent.step_timeout_secs` if larger) and clamped to 7200 s.
    /// Until a real measurement exists, local endpoints are presumed slow
    /// (3 t/s — a CPU-bound local MoE) and remote endpoints fast (30 t/s), so
    /// a first long review on a slow local server is not killed by a
    /// remote-tuned budget. The estimate deliberately uses *effective* speed
    /// (whole-call wall time), keeping the budget conservative.
    pub(crate) fn adaptive_response_timeout_secs(&self) -> u64 {
        /// Assumed effective speed before the first measurement lands.
        const LOCAL_DEFAULT_TPS: f64 = 3.0;
        const REMOTE_DEFAULT_TPS: f64 = 30.0;
        /// Headroom over the naive estimate for prefill variance, queueing,
        /// and bimodal slow phases.
        const SAFETY_FACTOR: f64 = 2.5;
        const FLOOR_SECS: u64 = 600;
        const CEILING_SECS: u64 = 7200;

        let measured = self
            .speed_tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .estimate();
        let tps = measured.unwrap_or_else(|| {
            if crate::config::is_local_endpoint(&self.config.endpoint) {
                LOCAL_DEFAULT_TPS
            } else {
                REMOTE_DEFAULT_TPS
            }
        });
        let estimated_secs = (self.config.max_tokens as f64 / tps) * SAFETY_FACTOR;
        let timeout = self
            .config
            .agent
            .step_timeout_secs
            .max(FLOOR_SECS)
            .max(estimated_secs.ceil() as u64);
        timeout.min(CEILING_SECS)
    }

    /// Absolute deadline bounding ONE streaming response body.
    ///
    /// The streaming path previously had no per-call bound: `step_timeout_secs`
    /// applies only to tool execution, and the chunk-stall watchdog resets on
    /// every received chunk, so a model streaming an endless monologue (bytes
    /// flowing, no tool call, no end) was stopped only by the run-level wall
    /// clock — hours. Observed: a cad-model visual trial sat in a single
    /// 2h streamed "analysis" step on the 31000 endpoint (2026-09-05). The
    /// per-call bound reuses the non-streaming path's adaptive budget
    /// (max_tokens / measured tps × safety, floored, capped at 2h) and is
    /// merged with the run-level wall deadline — whichever comes first wins.
    /// A configured `agent.max_call_secs` tightens (never loosens) the bound.
    pub(crate) fn per_call_stream_deadline_from(
        &self,
        started: Instant,
        run_deadline: Option<Instant>,
    ) -> Instant {
        let mut per_call_secs = self.adaptive_response_timeout_secs();
        if let Some(cap) = self.config.agent.max_call_secs.filter(|s| *s > 0) {
            per_call_secs = per_call_secs.min(cap);
        }
        let per_call = started + Duration::from_secs(per_call_secs);
        match run_deadline {
            Some(d) => d.min(per_call),
            None => per_call,
        }
    }

    pub(crate) fn per_call_stream_deadline(&self, run_deadline: Option<Instant>) -> Instant {
        self.per_call_stream_deadline_from(Instant::now(), run_deadline)
    }

    /// Return a reference to the underlying [`Config`](crate::config::Config).
    pub fn config(&self) -> &crate::config::Config {
        &self.config
    }

    /// Update optional run-level budget caps (`CT-3`): `None` means uncapped,
    /// while explicit zero (`0` / `0.0` / `-0.0`), negative/non-finite
    /// `max_cost_usd`, or overflow `max_wall_secs` (`> 30 days`) fail atomically
    /// with [`crate::config::BudgetValidationError`].
    pub fn set_budget_limits(
        &mut self,
        max_budget_tokens: Option<usize>,
        max_wall_secs: Option<u64>,
        max_cost_usd: Option<f64>,
    ) -> Result<()> {
        let validated_tokens = crate::config::validate_token_budget_cap(max_budget_tokens)
            .map_err(anyhow::Error::new)?;
        let validated_wall =
            crate::config::validate_wall_cap_secs(max_wall_secs).map_err(anyhow::Error::new)?;
        let validated_cost =
            crate::config::validate_cost_cap_usd(max_cost_usd).map_err(anyhow::Error::new)?;
        self.config.agent.max_budget_tokens = validated_tokens;
        self.config.agent.max_wall_secs = validated_wall;
        self.config.agent.max_cost_usd = validated_cost;
        Ok(())
    }

    pub fn with_retry_config(mut self, retry_config: RetryConfig) -> Self {
        self.retry_config = retry_config;
        self
    }

    /// Install a [`ProgressEmitter`](crate::agent::progress::ProgressEmitter)
    /// for `LlmRequestSent` / `LlmResponseReceived` events.  The agent calls
    /// this so HTTP round-trips show up in the same structured stream as
    /// step / tool / guard events.
    pub fn with_progress_emitter(
        &mut self,
        emitter: Arc<dyn crate::agent::progress::ProgressEmitter>,
    ) {
        self.progress_emitter = emitter;
    }

    /// Absolute run-level wall-clock deadline, or `None` when no
    /// `agent.max_wall_secs` budget is configured.
    ///
    /// The anchor is latched on first use (i.e. the first billable request
    /// attempt of the run) and shared by every subsequent call, so retries
    /// and later iterations consume the SAME budget window instead of each
    /// getting a fresh one.
    fn run_wall_deadline(&self) -> Option<Instant> {
        let limit = self.config.agent.max_wall_secs.filter(|&s| s > 0)?;
        let mut anchor = self
            .wall_budget_start
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let start = anchor.get_or_insert_with(Instant::now);
        Some(*start + Duration::from_secs(limit))
    }

    /// Reset the run-level wall-clock anchor: the NEXT billable request
    /// latches a fresh budget window.
    ///
    /// Called by the agent at task start (`run_task`), where the agent also
    /// resets its own per-task clock (`task_start_time` /
    /// `prior_elapsed_secs`). Without this the anchor latched once per
    /// ApiClient, so in a multi-task session every request after the FIRST
    /// task's budget elapsed failed with [`WallClockBudgetExceeded`] — the
    /// shared client never observed the task boundary. Resume /
    /// `continue_execution` deliberately does NOT reset: the checkpoint
    /// restores the accumulated budget and the anchor must keep measuring
    /// the same window.
    pub fn reset_wall_budget(&self) {
        self.usage_ledger.reset();
        *self
            .wall_budget_start
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Move the run-level wall-budget anchor forward by `paused`: time the
    /// task spent paused between steps (no request in flight) does not count
    /// against `agent.max_wall_secs`. No-op before the first billable
    /// request latched the anchor (nothing has been measured yet). Shared by
    /// every clone and rebuild, like the anchor itself.
    pub fn exclude_paused_time(&self, paused: Duration) {
        let mut anchor = self
            .wall_budget_start
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(start) = anchor.as_mut() {
            let now = Instant::now();
            *start = start.checked_add(paused).map_or(now, |s| s.min(now));
        }
    }

    /// Seconds the run-level wall budget has consumed, `None` before the
    /// first billable request latched the anchor.
    pub fn wall_budget_elapsed(&self) -> Option<Duration> {
        self.wall_budget_start
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map(|start| start.elapsed())
    }

    /// Return a [`WallClockBudgetExceeded`] error when the run-level wall
    /// budget has already elapsed. Checked BEFORE every new billable request
    /// (and before every retry) so no request is issued after expiry — the
    /// stop is then classified as a budget stop, not a network error.
    fn wall_budget_stop(&self) -> Option<anyhow::Error> {
        let limit = self.config.agent.max_wall_secs.filter(|&s| s > 0)?;
        let deadline = self.run_wall_deadline()?;
        if Instant::now() < deadline {
            return None;
        }
        let elapsed_secs = self
            .wall_budget_start
            .lock()
            .ok()
            .and_then(|a| *a)
            .map(|start| start.elapsed().as_secs())
            .unwrap_or(limit);
        Some(
            WallClockBudgetExceeded {
                elapsed_secs,
                limit_secs: limit,
            }
            .into(),
        )
    }

    /// The `[models.X]` profile the client's main endpoint runs under.
    ///
    /// The loader synthesizes a `"default"` profile from the top-level
    /// endpoint/model fields, and an explicit `[models.default]` section is
    /// how the MAIN endpoint gets per-endpoint knobs (`max_retries`,
    /// `response_timeout_floor_secs`). Those knobs are per-endpoint intent,
    /// so they apply only while the client's effective endpoint still
    /// matches the profile's — after a recovery endpoint switch rebuilds
    /// the client, the old endpoint's retry shape must not leak onto the
    /// fallback.
    fn active_profile(&self) -> Option<&crate::config::ModelProfile> {
        self.config
            .resolve_model(None)
            .filter(|p| p.endpoint == self.base_url && p.model == self.config.model)
    }

    /// Retry count for requests through the main endpoint: the active
    /// profile's `max_retries` wins over the global `retry.max_retries`.
    fn effective_max_retries(&self) -> u32 {
        self.active_profile()
            .map(|p| p.effective_max_retries(self.retry_config.max_retries))
            .unwrap_or(self.retry_config.max_retries)
    }

    /// Header-wait timeout (secs) for the streaming path: at least 120 s (or
    /// the agent step timeout if larger), raised to the active profile's
    /// `response_timeout_floor_secs` when configured. Bounded per attempt;
    /// the caller further caps it by the remaining run wall budget.
    fn stream_header_timeout_secs(&self) -> u64 {
        let mut secs = self.config.agent.step_timeout_secs.max(120);
        if let Some(floor) = self
            .active_profile()
            .and_then(|p| p.response_timeout_floor_secs)
        {
            secs = secs.max(floor);
        }
        secs
    }

    /// Header-wait and prefill timeout (secs) scaled with the outgoing prompt
    /// size so large 1M-context prompts have enough prefill headroom before
    /// the first SSE token arrives.
    pub(crate) fn stream_header_timeout_secs_for_prompt(&self, prompt_tokens: usize) -> u64 {
        let mut secs = self.stream_header_timeout_secs();
        if prompt_tokens > 0 {
            let prefill_allowance = 120u64.saturating_add((prompt_tokens as u64) / 500);
            secs = secs.max(prefill_allowance.min(self.adaptive_response_timeout_secs()));
        }
        secs
    }

    /// Response-wait timeout (secs) for one non-streaming call: the
    /// speed-adaptive budget raised to the given profile's
    /// `response_timeout_floor_secs` when configured.
    fn response_timeout_secs_for(&self, profile: Option<&crate::config::ModelProfile>) -> u64 {
        let mut secs = self.adaptive_response_timeout_secs();
        if let Some(floor) = profile.and_then(|p| p.response_timeout_floor_secs) {
            secs = secs.max(floor);
        }
        secs
    }

    /// True when the user's `extra_body` already pins reasoning behavior — the
    /// bounded-reasoning retry must not override an explicit choice.
    fn user_pinned_reasoning(&self) -> bool {
        extra_body_pins_reasoning(self.config.extra_body.as_ref())
    }

    /// Wall-time threshold above which a completed-but-empty response fails
    /// typed as [`ApiError::ZeroContentLongCall`] instead of passing through
    /// as an empty turn.
    ///
    /// A standalone constant rather than `max_call_secs`: when the cap is
    /// configured, a response slower than the cap is aborted in-flight and
    /// never reaches this check, so reusing the cap would make the outcome
    /// unreachable exactly when configured. 60 s matches the observed failure
    /// regime (5–7 minute zero-content calls) while staying far above any
    /// healthy fast response.
    pub(crate) fn zero_content_long_call_threshold_ms(&self) -> u64 {
        #[cfg(test)]
        if let Some(ms) = self.zero_content_threshold_override_ms {
            return ms;
        }
        ZERO_CONTENT_LONG_CALL_THRESHOLD_MS
    }

    pub(crate) fn has_zero_content_threshold_override(&self) -> bool {
        #[cfg(test)]
        {
            self.zero_content_threshold_override_ms.is_some()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn circuit_open_error(&self) -> ApiError {
        if let Some(cause) = self.circuit_breaker.last_error() {
            ApiError::Network(format!(
                "Circuit breaker is open - API is unavailable (last error: {})",
                cause
            ))
        } else {
            ApiError::Network("Circuit breaker is open - API is unavailable".to_string())
        }
    }

    pub async fn completion(
        &self,
        prompt: &str,
        max_tokens: Option<usize>,
        stop: Option<Vec<String>>,
    ) -> Result<CompletionResponse> {
        self.circuit_breaker
            .call_with_classifier(
                || self.completion_inner(prompt, max_tokens, stop.clone()),
                counts_toward_circuit_breaker,
            )
            .await
            .map_err(|e| match e {
                CircuitBreakerError::CircuitOpen => self.circuit_open_error().into(),
                CircuitBreakerError::OperationFailed(err) => err,
            })
    }

    async fn completion_inner(
        &self,
        prompt: &str,
        max_tokens: Option<usize>,
        stop: Option<Vec<String>>,
    ) -> Result<CompletionResponse> {
        crate::safety::killswitch::check_killswitch(None)?;
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            &self.base_url,
            self.config.agent.offline_mode,
        )?;
        let _call_timing =
            self.usage_ledger
                .timing_guard(&self.config.model, "completion", Instant::now());
        let url = format!("{}/completions", self.base_url);

        let req = CompletionRequest {
            model: self.config.model.clone(),
            prompt: prompt.to_string(),
            max_tokens,
            temperature: Some(0.1),
            top_p: Some(0.9),
            stop,
        };

        // Retry transient failures (429/5xx/network) with exponential backoff,
        // matching the chat/stream paths. The FIM completion path previously gave
        // up on the first transient error.
        let mut receipts = Vec::new();
        let max_attempts = self.retry_config.max_retries + 1;
        let mut delay_ms = self.retry_config.initial_delay_ms;
        // Per-call wall-time cap (agent.max_call_secs): when set, the deadline
        // from `per_call_stream_deadline` already includes it; the timeout
        // branches below name it with a typed error instead of a bare Timeout.
        let call_cap_secs = self.config.agent.max_call_secs.filter(|s| *s > 0);
        for attempt in 1..=max_attempts {
            // Run-level wall budget: never issue a new billable request after
            // expiry — report a budget stop, not a network error.
            if let Some(stop) = self.budget_stop() {
                return Err(stop);
            }
            let mut request = self
                .client
                .post(&url)
                .header("Content-Type", "application/json");
            if let Some(ref key) = self.config.api_key {
                request = request.header("Authorization", format!("Bearer {}", key.expose()));
            }

            let attempt_usage = self.usage_ledger.begin(&self.config.model);
            receipts.push(attempt_usage.receipt());
            let attempt_started = Instant::now();
            let deadline = self.per_call_stream_deadline(self.run_wall_deadline());
            let result = tokio::select! {
                biased;
                _ = crate::shutdown_requested() => return Err(ApiError::ShutdownRequested("Shutdown requested during completion".into()).into()),
                result = tokio::time::timeout(deadline.saturating_duration_since(Instant::now()), request.json(&req).send()) => result,
            };
            let result = match result {
                Ok(result) => result,
                Err(_) => {
                    if let Some(stop) = self.budget_stop() {
                        return Err(stop);
                    }
                    if let Some(err) = call_cap_exceeded(call_cap_secs, attempt_started) {
                        return Err(err);
                    }
                    return Err(ApiError::Timeout.into());
                }
            };
            match result {
                Ok(response) if response.status().is_success() => {
                    attempt_usage.status(response.status().as_u16());
                    let redact_urls = [url.as_str(), self.base_url.as_str()];
                    let body = tokio::select! {
                        biased;
                        _ = crate::shutdown_requested() => return Err(ApiError::ShutdownRequested("Shutdown requested during completion body".into()).into()),
                        result = tokio::time::timeout(
                            deadline.saturating_duration_since(Instant::now()),
                            Self::read_response_text_bounded(
                                response,
                                super::streaming::DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT,
                                &redact_urls,
                            ),
                        ) => result,
                    };
                    let body = match body {
                        Ok(Ok(text)) => text,
                        Ok(Err(err)) => {
                            return Err(err.into());
                        }
                        Err(_) => {
                            if let Some(stop) = self.budget_stop() {
                                return Err(stop);
                            }
                            if let Some(err) = call_cap_exceeded(call_cap_secs, attempt_started) {
                                return Err(err);
                            }
                            return Err(ApiError::Timeout.into());
                        }
                    };
                    let _ = attempt_usage.record_json(&body);
                    let mut resp: CompletionResponse = serde_json::from_str(&body)?;
                    let output = resp
                        .choices
                        .iter()
                        .map(|choice| choice.text.as_str())
                        .collect::<String>();
                    attempt_usage.record_fallback(
                        crate::token_count::estimate_content_tokens(prompt),
                        crate::token_count::estimate_content_tokens(&output),
                    );
                    resp.usage = receipts
                        .iter()
                        .any(|receipt| {
                            receipt
                                .usage()
                                .as_ref()
                                .is_some_and(Usage::is_complete_for_budget)
                        })
                        .then(|| super::usage::aggregate_receipts(&receipts));
                    attempt_usage.complete();
                    return Ok(resp);
                }
                Ok(response) => {
                    self.saw_unreachable_connect
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                    let status = response.status();
                    attempt_usage.status(status.as_u16());
                    let header_retry_after = Self::parse_retry_after(response.headers());
                    let text = self.read_error_body_bounded(response).await;
                    let body_cooldown_secs = parse_retry_after_secs_unclamped(&text);
                    let retry_after =
                        header_retry_after.or_else(|| body_cooldown_secs.map(|s| s.min(300)));
                    let _ = attempt_usage.record_json(&text);
                    if body_cooldown_secs.is_some_and(|secs| secs > 180) {
                        warn!(
                            "completion received {} with long cooldown ({:?}s > 180s); failing fast",
                            status, body_cooldown_secs
                        );
                        return Err(Self::http_status_error(
                            &self.base_url,
                            status,
                            text,
                            self.config.api_key.as_ref(),
                        ));
                    }
                    if self.is_retryable_status(status) && attempt < max_attempts {
                        let sleep_ms = self.retry_sleep_ms(delay_ms, retry_after);
                        warn!(
                            "completion retryable error {} (attempt {}/{}); retrying after {}ms (jittered)",
                            status, attempt, max_attempts, sleep_ms
                        );
                        self.retry_pause(Duration::from_millis(sleep_ms)).await?;
                        delay_ms = (delay_ms * 2).min(self.retry_config.max_delay_ms);
                        continue;
                    }
                    return Err(Self::http_status_error(
                        &self.base_url,
                        status,
                        text,
                        self.config.api_key.as_ref(),
                    ));
                }
                Err(e) => {
                    if Self::is_unreachable_connect_error(&e) {
                        self.saw_unreachable_connect
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    if !e.is_connect() && e.is_timeout() {
                        if let Some(stop) = self.budget_stop() {
                            return Err(stop);
                        }
                        if let Some(err) = call_cap_exceeded(call_cap_secs, attempt_started) {
                            return Err(err);
                        }
                        return Err(ApiError::Timeout.into());
                    }
                    let err_text = Self::sanitize_reqwest_error(&e, &[&url, &self.base_url]);
                    if Self::is_retryable_post_send_error(&e) && attempt < max_attempts {
                        let sleep_ms = self.retry_sleep_ms(delay_ms, None);
                        warn!(
                            "completion network error {} (attempt {}/{}); retrying after {}ms (jittered)",
                            err_text, attempt, max_attempts, sleep_ms
                        );
                        self.retry_pause(Duration::from_millis(sleep_ms)).await?;
                        delay_ms = (delay_ms * 2).min(self.retry_config.max_delay_ms);
                        continue;
                    }
                    return Err(ApiError::Network(err_text).into());
                }
            }
        }
        Err(ApiError::Network("completion: retries exhausted".to_string()).into())
    }

    pub async fn chat(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<ChatResponse> {
        let (resp, _meta) = self.chat_with_meta(messages, tools, thinking).await?;
        Ok(resp)
    }

    /// Like [`Self::chat`], but also returns the exact request body that was sent
    /// and HTTP-layer timing.  Used by the per-turn debug capture.
    pub async fn chat_with_meta(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<(ChatResponse, ChatMetadata)> {
        self.chat_with_meta_inner(messages, tools, thinking, false)
            .await
    }

    /// Like [`Self::chat_with_meta`], except a prompt-floor violation is surfaced
    /// in `ChatMetadata::prompt_floor_verified == Some(false)` instead of
    /// returning `Err(ApiError::PromptFloorViolation)` so callers that explicitly
    /// downgrade trust state (`GroundedAssistant`) can inspect and report the
    /// degraded response.
    pub(crate) async fn chat_with_meta_allowing_degraded_floor(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<(ChatResponse, ChatMetadata)> {
        self.chat_with_meta_inner(messages, tools, thinking, true)
            .await
    }

    async fn chat_with_meta_inner(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
        allow_degraded_floor: bool,
    ) -> Result<(ChatResponse, ChatMetadata)> {
        crate::safety::killswitch::check_killswitch(None)?;
        // Compute the prompt-token estimate before `messages` is moved into
        // `build_chat_body` so the progress event reports the actual outgoing
        // size (messages + tool definitions).
        let suppress_disabled_thinking_msg =
            matches!(thinking, ThinkingMode::Disabled) && self.config_takes_thinking_switch();
        let force_prefill_guard = self.prefill_guard_latched(&self.base_url, &self.config.model);
        let estimated_tokens = estimate_request_message_tokens_for(
            &messages,
            thinking,
            &self.base_url,
            &self.config.model,
            force_prefill_guard,
            suppress_disabled_thinking_msg,
        ) + estimate_tool_definitions_tokens_opt(tools.as_ref());
        let (body, out_budget) =
            self.build_chat_body_with_budget(messages, tools, thinking, false)?;
        maybe_log_request_body(&self.config.debug, &body, "chat");

        self.progress_emitter
            .emit(crate::agent::progress::ProgressEvent::LlmRequestSent {
                tokens: estimated_tokens,
            });

        let call_timing =
            self.usage_ledger
                .timing_guard(&self.config.model, "chat", std::time::Instant::now());
        let ChatCallResult {
            response: mut resp,
            mut body,
            mut coverage,
            mut accounted_usage,
            mut winning_usage,
            mut winning_coverage,
            mut winning_raw_prompt_present,
        } = self.send_with_retry(&body).await?;

        // Reasoning-budget exhaustion (measured with hosted GLM 5.3): the
        // whole completion budget burns on hidden reasoning, returning
        // finish_reason=length with an empty answer — a "successful" empty
        // response that callers then have to untangle. Retry once with
        // bounded reasoning (unless the user pinned reasoning keys — the
        // client must not second-guess an explicit choice), else fail typed.
        //
        // Metering (external review of 6e231e2e, finding #5): the exhausted
        // attempt DID cost money — prompt processed, completion budget burned
        // on hidden reasoning. Its usage must not vanish when `resp` is
        // overwritten by the retry; accumulate it into the reported metadata.
        //
        // Pinned reasoning, or a request that IS already the agent's
        // step-down retry (`ThinkingMode::StepDown`), fails typed with
        // `retry: None` / no second retry here: the agent's main turn owns
        // the one bounded step-down retry for those, so a turn never retries
        // twice. The internal retry below is visible (warn + progress event),
        // and a second exhaustion names it in the error.
        let mut discarded_usage: Option<crate::api::types::Usage> = None;
        if let Some(reasoning_chars) = reasoning_budget_exhausted(&resp) {
            if self.user_pinned_reasoning() || matches!(thinking, ThinkingMode::StepDown(_)) {
                return Err(ApiError::ReasoningBudgetExhausted {
                    reasoning_chars,
                    retry: None,
                }
                .into());
            }
            let Some(step_down) = apply_reasoning_step_down(&mut body, &self.config.model) else {
                return Err(ApiError::ReasoningBudgetExhausted {
                    reasoning_chars,
                    retry: None,
                }
                .into());
            };
            let step_desc = step_down.describe();
            let detail = format!(
                "completion budget exhausted by hidden reasoning ({reasoning_chars} reasoning \
                 chars, finish_reason=length, empty answer); retrying once with {step_desc}"
            );
            warn!("{detail}");
            self.progress_emitter
                .emit(crate::agent::progress::ProgressEvent::TurnDecision {
                    decision: "reasoning_budget_retry".to_string(),
                    detail,
                });
            discarded_usage = Some(resp.usage.clone());
            let retried = self.send_with_retry(&body).await?;
            coverage = coverage.intersect(retried.coverage);
            super::usage::add_response_usage(&mut accounted_usage, &retried.accounted_usage);
            resp = retried.response;
            body = retried.body;
            winning_usage = retried.winning_usage;
            winning_coverage = retried.winning_coverage;
            winning_raw_prompt_present = retried.winning_raw_prompt_present;
            if let Some(reasoning_chars) = reasoning_budget_exhausted(&resp) {
                return Err(ApiError::ReasoningBudgetExhausted {
                    reasoning_chars,
                    retry: Some(format!("retried once with {step_desc}, also exhausted")),
                }
                .into());
            }
        }
        let elapsed_ms = call_timing.elapsed_ms();

        let finish_reason = resp.choices.first().and_then(|c| c.finish_reason.clone());
        self.record_call_shape(
            resp.usage.prompt_tokens as u64,
            resp.usage.completion_tokens as u64,
            elapsed_ms,
        );

        self.progress_emitter
            .emit(crate::agent::progress::ProgressEvent::LlmResponseReceived {
                finish_reason: finish_reason.clone().unwrap_or_else(|| "unknown".into()),
                completion_tokens: resp.usage.completion_tokens as u32,
                elapsed_ms,
            });

        // Zero-content long call (2026-09-22 long-task e2e: a 7-minute xhigh
        // call returned zero content tokens): the call COMPLETED, so it is
        // already billed and reported above, but returning Ok hands the agent
        // an empty turn to silently retry. Fail typed with the elapsed time
        // named. This check deliberately ignores `finish_reason`: the observed
        // failure returns "stop" with nothing in it.
        if elapsed_ms >= self.zero_content_long_call_threshold_ms() && zero_content_response(&resp)
        {
            return Err(ApiError::ZeroContentLongCall { elapsed_ms }.into());
        }
        if !self.has_zero_content_threshold_override()
            && resp.usage.completion_tokens == 0
            && zero_content_response(&resp)
        {
            return Err(ApiError::InvalidUsage(
                "provider returned HTTP 200 with usage.completion_tokens == 0, empty content, empty tool_calls, and empty reasoning_content"
                    .into(),
            )
            .into());
        }

        let effective_prompt_for_floor = if winning_coverage.prompt {
            winning_usage.effective_prompt_tokens_for_floor()
        } else {
            0
        };
        let expected_floor = crate::api::types::expected_prompt_floor_for(estimated_tokens);
        let prompt_floor_verified = if winning_coverage.prompt || winning_raw_prompt_present {
            expected_floor.map(|floor| {
                let ok = winning_coverage.prompt && winning_usage.verifies_prompt_floor(floor);
                if !ok {
                    warn!(
                        model = %resp.model,
                        reported_prompt_tokens = winning_usage.prompt_tokens,
                        provider_reported_prompt = winning_coverage.prompt,
                        effective_prompt_tokens = effective_prompt_for_floor,
                        expected_prompt_floor = floor,
                        "Chat response failed prompt-floor verification"
                    );
                }
                ok
            })
        } else {
            None
        };
        if prompt_floor_verified == Some(false) && !allow_degraded_floor {
            return Err(ApiError::PromptFloorViolation {
                effective_prompt_tokens: effective_prompt_for_floor,
                expected_floor: expected_floor.unwrap_or(0),
            }
            .into());
        }

        if let Some(discarded) = discarded_usage {
            super::usage::add_response_usage(&mut resp.usage, &discarded);
        }
        let Usage {
            prompt_tokens,
            completion_tokens,
            total_tokens,
            cost,
            ..
        } = resp.usage.clone();

        let logprobs = resp.choices.first().and_then(|c| c.logprobs.clone());
        let final_effective_max_tokens = body
            .get("max_tokens")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(out_budget.effective_max_tokens);
        let max_tokens_clamped = final_effective_max_tokens < out_budget.requested_max_tokens;
        resp.effective_max_tokens = Some(final_effective_max_tokens);
        resp.max_tokens_clamped = max_tokens_clamped;
        let runtime_attribution = extract_runtime_attribution_from_response(
            None,
            Some(&resp.model),
            resp.execution_attribution.clone(),
        );
        let meta = ChatMetadata {
            request_body: body,
            elapsed_ms,
            time_to_headers_ms: None,
            finish_reason,
            prompt_tokens: coverage.prompt.then_some(prompt_tokens as u32),
            completion_tokens: coverage.completion.then_some(completion_tokens as u32),
            total_tokens: coverage.total.then_some(total_tokens as u32),
            cost,
            accounted_usage: Some(accounted_usage),
            logprobs,
            requested_max_tokens: Some(out_budget.requested_max_tokens),
            effective_max_tokens: Some(final_effective_max_tokens),
            max_tokens_clamped,
            prompt_floor_verified,
            runtime_attribution,
        };
        Ok((resp, meta))
    }

    /// Build a non-streaming or streaming chat-completion request body.
    ///
    /// Encapsulates message normalization, context-budget enforcement, tool
    /// attachment, thinking-mode injection and `extra_body` merging.  The
    /// returned `serde_json::Value` is exactly what would be POSTed to the
    /// backend (sans HTTP headers — credentials live there, not in the body).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn build_chat_body(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
        stream: bool,
    ) -> Result<serde_json::Value> {
        Ok(self
            .build_chat_body_with_budget(messages, tools, thinking, stream)?
            .0)
    }

    fn build_chat_body_with_budget(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
        stream: bool,
    ) -> Result<(serde_json::Value, OutputTokenBudget)> {
        let suppress_sys =
            matches!(thinking, ThinkingMode::Disabled) && self.config_takes_thinking_switch();
        self.build_chat_body_inner_with_budget(
            messages,
            tools,
            thinking,
            stream,
            false,
            suppress_sys,
        )
    }

    fn build_chat_body_inner(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
        stream: bool,
        is_side_call: bool,
        suppress_disabled_thinking_system_msg: bool,
    ) -> Result<serde_json::Value> {
        Ok(self
            .build_chat_body_inner_with_budget(
                messages,
                tools,
                thinking,
                stream,
                is_side_call,
                suppress_disabled_thinking_system_msg,
            )?
            .0)
    }

    fn build_chat_body_inner_with_budget(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
        stream: bool,
        is_side_call: bool,
        suppress_disabled_thinking_system_msg: bool,
    ) -> Result<(serde_json::Value, OutputTokenBudget)> {
        let force_prefill_guard = self.prefill_guard_latched(&self.base_url, &self.config.model);
        let messages = prepare_request_messages_for(
            messages,
            thinking,
            &self.base_url,
            &self.config.model,
            force_prefill_guard,
            suppress_disabled_thinking_system_msg,
        );

        record_verified_image_projections(&messages, &self.verified_image_projections);
        let (raw_fit, calibrated_fit) =
            crate::token_count::measure_raw_and_calibrated_input_tokens_for_fit(
                &messages,
                tools.as_deref(),
            );
        let hard_limit = self.config.context_length;
        let min_output = 512_usize;
        let quota = match thinking {
            ThinkingMode::Workload(kind) => self.config.workloads.get(kind),
            // The step-down retry keeps the turn's output cap; its thinking
            // switch is the step-down's own (never re-enabled here).
            ThinkingMode::StepDown(Some(kind)) => crate::config::WorkloadQuota {
                max_tokens: self.config.workloads.get(kind).max_tokens,
                ..crate::config::WorkloadQuota::default()
            },
            ThinkingMode::Chat => {
                let planning = self
                    .config
                    .workloads
                    .get(crate::config::TurnWorkload::Planning);
                let takes_kwargs = planning.enable_thinking.is_some()
                    || self
                        .config
                        .extra_body
                        .as_ref()
                        .is_some_and(|b| b.contains_key("chat_template_kwargs"));
                crate::config::WorkloadQuota {
                    max_tokens: planning.max_tokens,
                    enable_thinking: takes_kwargs.then_some(false),
                }
            }
            _ => crate::config::WorkloadQuota::default(),
        };
        let requested_max_tokens = quota.max_tokens.unwrap_or(self.config.max_tokens);
        let mut out_budget = resolve_output_token_budget_for_fit(
            requested_max_tokens,
            raw_fit,
            calibrated_fit,
            hard_limit,
            min_output,
            if stream {
                "streaming chat request"
            } else {
                "default chat request"
            },
        )?;
        let max_tokens = out_budget.effective_max_tokens;

        let mut body = serde_json::json!({
            "model": self.config.model,
            "messages": messages,
            "temperature": self.config.temperature,
            "max_tokens": max_tokens,
            "stream": stream,
        });

        attach_tools_to_body(&mut body, &tools, self.effective_native_fc());

        // Ask for token usage in the final streaming chunk. `stream_options` is
        // STANDARD OpenAI (supported by vLLM/SGLang/llama.cpp/OpenAI/OpenRouter),
        // so a streamed run reports accurate usage on EVERY provider — the
        // token/cost budgets depend on it. Previously this was gated behind the
        // OpenRouter check, so non-OpenRouter streaming undercounted usage.
        if stream {
            body["stream_options"] = serde_json::json!({ "include_usage": true });
        }

        // OpenRouter additionally reports per-call USD cost in `usage.cost`, but
        // only when its `usage.include` extension is requested. That field is
        // OpenRouter-specific, so keep it guarded — a plain OpenAI/vLLM endpoint
        // would reject it.
        if crate::config::is_openrouter_endpoint(&self.config.endpoint) {
            body["usage"] = serde_json::json!({ "include": true });
        }

        let is_anthropic = is_anthropic_endpoint_or_model(&self.base_url, &self.config.model);
        if let ThinkingMode::Budget(tokens) = thinking {
            if is_anthropic {
                body["thinking"] = serde_json::json!({
                    "type": "enabled",
                    "budget_tokens": tokens
                });
            }
        }

        merge_extra_body(
            &mut body,
            self.config.extra_body.as_ref(),
            if stream {
                "streaming chat request"
            } else {
                "default chat request"
            },
            Some(&self.config.endpoint),
        )?;

        if matches!(thinking, ThinkingMode::StepDown(_)) {
            if let Some(step) = apply_reasoning_step_down(&mut body, &self.config.model) {
                debug!("reasoning step-down retry: {}", step.describe());
            }
        }

        if let Some(enable) = quota.enable_thinking {
            set_enable_thinking(&mut body, enable);
        } else if !is_side_call && self.config_takes_thinking_switch() {
            match thinking {
                ThinkingMode::Disabled => set_enable_thinking(&mut body, false),
                ThinkingMode::Budget(tokens) if !is_anthropic => {
                    set_enable_thinking(&mut body, tokens > 0);
                }
                _ => {}
            }
        }

        if !self.effective_native_fc() {
            convert_body_to_xml(
                &mut body,
                &tools,
                self.config.context_length,
                self.should_guard_assistant_prefill(&self.base_url, &self.config.model),
                &self.verified_image_projections,
            )?;
            if let Some(eff) = body.get("max_tokens").and_then(|v| v.as_u64()) {
                out_budget.effective_max_tokens = eff as usize;
                out_budget.clamped =
                    out_budget.effective_max_tokens < out_budget.requested_max_tokens;
            }
        }
        Ok((body, out_budget))
    }

    pub async fn chat_stream(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<StreamingResponse> {
        let (stream, _meta) = self
            .chat_stream_with_meta(messages, tools, thinking)
            .await?;
        Ok(stream)
    }

    /// Like [`Self::chat_stream`], but also returns the exact request body that was
    /// sent.  Used by the per-turn debug capture; the caller is responsible
    /// for filling in `finish_reason` / token usage from the SSE stream.
    pub async fn chat_stream_with_meta(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<(StreamingResponse, ChatMetadata)> {
        crate::safety::killswitch::check_killswitch(None)?;
        let suppress_disabled_thinking_msg =
            matches!(thinking, ThinkingMode::Disabled) && self.config_takes_thinking_switch();
        let force_prefill_guard = self.prefill_guard_latched(&self.base_url, &self.config.model);
        let estimated_tokens = estimate_request_message_tokens_for(
            &messages,
            thinking,
            &self.base_url,
            &self.config.model,
            force_prefill_guard,
            suppress_disabled_thinking_msg,
        ) + estimate_tool_definitions_tokens_opt(tools.as_ref());
        let (body, out_budget) =
            self.build_chat_body_with_budget(messages, tools, thinking, true)?;
        maybe_log_request_body(&self.config.debug, &body, "chat_stream");

        self.progress_emitter
            .emit(crate::agent::progress::ProgressEvent::LlmRequestSent {
                tokens: estimated_tokens,
            });

        let started = std::time::Instant::now();
        let mut send_opts = self.main_stream_send_opts();
        send_opts.requested_max_tokens = Some(out_budget.requested_max_tokens);
        let (stream, body_for_meta) = self
            .circuit_breaker
            .call_with_classifier(
                || self.chat_stream_send(body.clone(), send_opts),
                counts_toward_circuit_breaker,
            )
            .await
            .map_err(|e| -> anyhow::Error {
                match e {
                    CircuitBreakerError::CircuitOpen => self.circuit_open_error().into(),
                    CircuitBreakerError::OperationFailed(err) => err,
                }
            })?;
        // Only the stream is established here; its body has not been read.
        let time_to_headers_ms = started.elapsed().as_millis() as u64;

        let final_effective_max_tokens = body_for_meta
            .get("max_tokens")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(out_budget.effective_max_tokens);
        let stream_runtime_attribution =
            extract_runtime_attribution_from_response(Some(stream.headers()), None, None);
        let meta = ChatMetadata {
            request_body: body_for_meta,
            // Provisional: the stream consumer replaces it with the whole-call
            // time once the body is consumed (see `ChatMetadata::elapsed_ms`).
            elapsed_ms: time_to_headers_ms,
            time_to_headers_ms: Some(time_to_headers_ms),
            finish_reason: None,
            prompt_tokens: None,
            completion_tokens: None,
            total_tokens: None,
            cost: None,
            accounted_usage: None,
            logprobs: None,
            requested_max_tokens: Some(out_budget.requested_max_tokens),
            effective_max_tokens: Some(final_effective_max_tokens),
            max_tokens_clamped: final_effective_max_tokens < out_budget.requested_max_tokens,
            prompt_floor_verified: None,
            runtime_attribution: stream_runtime_attribution,
        };
        Ok((stream, meta))
    }

    /// Whether this endpoint is known to take the
    /// `chat_template_kwargs.enable_thinking` switch: a workload quota (the
    /// matched profile's measured table, or the user's `[workloads]`) sets
    /// it. Other endpoints never get the key — one that never saw it may
    /// reject the request.
    pub(crate) fn endpoint_takes_thinking_switch(&self) -> bool {
        crate::config::TurnWorkload::ALL
            .iter()
            .any(|k| self.config.workloads.get(*k).enable_thinking.is_some())
    }

    fn config_takes_thinking_switch(&self) -> bool {
        self.endpoint_takes_thinking_switch()
            || self
                .config
                .extra_body
                .as_ref()
                .is_some_and(|b| b.contains_key("chat_template_kwargs"))
    }

    /// Send a bounded auxiliary model call ([`SideCall`]) and collect it.
    ///
    /// Always streamed (the SSE bytes keep a proxy/tunnel connection alive,
    /// where a non-streaming call sits silent until the gateway cuts it),
    /// no tools, thinking as the spec says (disabled unless asked), `max_tokens` clamped to the spec and any
    /// session reasoning-effort pin lowered to [`SideCall::REASONING_EFFORT`]
    /// (see `apply_side_call_bounds`). The whole call — header wait, body,
    /// and at most one retry — is bounded by the spec's wall-time cap; an
    /// overrun fails as the typed [`SideCallTimeout`], never as the
    /// run-terminal [`CallTimeBudgetExceeded`]. A gateway timeout
    /// ([`ApiError::GatewayTimeout`]) is retried at most once, with half the
    /// output budget, then returned typed.
    ///
    /// While the call is in flight an `llm_waiting` heartbeat with phase
    /// `side_call:<purpose>` goes to the client's progress emitter (the same
    /// sink the agent's main-call heartbeat uses) every
    /// `llm_wait::LLM_WAIT_TICK` (15 s). The stream
    /// is collected here, so prefill/reasoning/streaming are not told apart
    /// and no token count is claimed (`tokens_source = none`); no spinner is
    /// updated from this layer.
    pub async fn side_chat(&self, messages: Vec<Message>, spec: SideCall) -> Result<ChatResponse> {
        Ok(self.side_chat_with_meta(messages, spec).await?.0)
    }

    pub async fn side_chat_with_meta(
        &self,
        messages: Vec<Message>,
        spec: SideCall,
    ) -> Result<(ChatResponse, ChatMetadata)> {
        // Boxed: side calls are awaited inline from deep agent frames (the
        // auto-continue chain runs test threads at the edge of their 2 MB
        // stack); the caller's future then holds a pointer, not this body.
        Box::pin(self.side_chat_inner(messages, spec)).await
    }

    async fn side_chat_inner(
        &self,
        messages: Vec<Message>,
        spec: SideCall,
    ) -> Result<(ChatResponse, ChatMetadata)> {
        use crate::agent::llm_wait::{await_with_phase_ticks, LlmWaitPhase, LlmWaitTicker};
        crate::safety::killswitch::check_killswitch(None)?;
        if crate::is_shutdown_requested() {
            return Err(ApiError::ShutdownRequested(format!(
                "Shutdown requested before side call '{}'",
                spec.purpose
            ))
            .into());
        }
        let cap_secs = spec.effective_cap_secs(self.config.agent.max_call_secs);
        let cap = Duration::from_secs(cap_secs);
        let started = Instant::now();
        #[cfg(test)]
        let tick = self
            .side_call_wait_tick_override
            .unwrap_or(crate::agent::llm_wait::LLM_WAIT_TICK);
        #[cfg(not(test))]
        let tick = crate::agent::llm_wait::LLM_WAIT_TICK;
        let mut wait_ticker = LlmWaitTicker::with_interval(tokio::time::Instant::now(), tick);
        let suppress_disabled_thinking_msg =
            spec.thinking_off && self.config_takes_thinking_switch();
        let force_prefill_guard = self.prefill_guard_latched(&self.base_url, &self.config.model);
        let estimated_tokens = estimate_request_message_tokens_for(
            &messages,
            spec.thinking,
            &self.base_url,
            &self.config.model,
            force_prefill_guard,
            suppress_disabled_thinking_msg,
        );
        let mut body = self.build_chat_body_inner(
            messages,
            None,
            spec.thinking,
            true,
            true,
            suppress_disabled_thinking_msg,
        )?;
        let max_tokens = spec.max_tokens;
        if spec.allow_above_session_max_tokens {
            let window_cap = if self.config.context_length > 0 {
                self.config
                    .context_length
                    .saturating_sub(estimated_tokens)
                    .saturating_sub(64)
                    .max(256)
            } else {
                max_tokens
            };
            if let Some(obj) = body.as_object_mut() {
                obj.insert(
                    "max_tokens".into(),
                    serde_json::json!(max_tokens.min(window_cap)),
                );
            }
        }
        apply_side_call_bounds(&mut body, max_tokens);
        if spec.purpose == "requirements_audit" && spec.thinking == ThinkingMode::Disabled {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("max_reasoning_tokens");
            }
            if let Some(serde_json::Value::Object(kwargs)) = body.get_mut("chat_template_kwargs") {
                kwargs.remove("max_reasoning_tokens");
                if kwargs.is_empty() {
                    if let Some(obj) = body.as_object_mut() {
                        obj.remove("chat_template_kwargs");
                    }
                }
            }
        }
        let effective_side_max_tokens = body
            .get("max_tokens")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(max_tokens);
        let side_max_tokens_clamped = effective_side_max_tokens < max_tokens;
        if side_max_tokens_clamped && spec.require_unclamped_max_tokens {
            return Err(ApiError::ContextOverflow(format!(
                "side call '{}' requested max_tokens={max_tokens} which exceeds remaining context-window budget ({effective_side_max_tokens})",
                spec.purpose
            ))
            .into());
        }
        if let Some(enable) = spec
            .thinking_workload
            .and_then(|kind| self.config.workloads.get(kind).enable_thinking)
        {
            set_enable_thinking(&mut body, enable);
        }
        // Last: a thinking-off request (a review shard's retry) ends with
        // enable_thinking=false even when a workload toggle was applied.
        if spec.thinking_off && self.endpoint_takes_thinking_switch() {
            set_enable_thinking(&mut body, false);
        }
        maybe_log_request_body(&self.config.debug, &body, spec.purpose);
        let timeout_err = |started: Instant| -> anyhow::Error {
            SideCallTimeout {
                purpose: spec.purpose,
                elapsed_secs: started.elapsed().as_secs(),
                limit_secs: cap_secs,
            }
            .into()
        };

        let mut gateway_retry_used = false;
        loop {
            if crate::is_shutdown_requested() {
                return Err(ApiError::ShutdownRequested(format!(
                    "Shutdown requested during side call '{}'",
                    spec.purpose
                ))
                .into());
            }
            let remaining = cap.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(timeout_err(started));
            }
            self.progress_emitter
                .emit(crate::agent::progress::ProgressEvent::LlmRequestSent {
                    tokens: estimated_tokens,
                });
            let opts = StreamSendOpts {
                call_cap_secs: Some(remaining.as_secs().max(1)),
                max_attempts: spec.max_attempts,
                side_call: true,
                response_byte_limit: spec
                    .response_byte_limit
                    .unwrap_or(super::streaming::DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT)
                    .max(1),
                degrade_on_prompt_floor_violation: spec.degrade_on_prompt_floor_violation,
                requested_max_tokens: Some(max_tokens),
            };
            let attempt_body = body.clone();
            let call = async {
                let (stream, _) = self
                    .circuit_breaker
                    .call_with_classifier(
                        || self.chat_stream_send(attempt_body.clone(), opts),
                        counts_toward_circuit_breaker,
                    )
                    .await
                    .map_err(|e| -> anyhow::Error {
                        match e {
                            CircuitBreakerError::CircuitOpen => self.circuit_open_error().into(),
                            CircuitBreakerError::OperationFailed(err) => err,
                        }
                    })?;
                stream
                    .collect_with_expected_prompt_floor_and_coverage(
                        crate::api::types::expected_prompt_floor_for(estimated_tokens),
                    )
                    .await
            };
            let attempt = await_with_phase_ticks(
                tokio::time::timeout(remaining, call),
                &mut wait_ticker,
                LlmWaitPhase::SideCall(spec.purpose),
                |event| self.progress_emitter.emit(event),
            );
            let attempt_res = tokio::select! {
                biased;
                _ = crate::shutdown_requested() => {
                    return Err(ApiError::ShutdownRequested(format!(
                        "Shutdown requested during side call '{}'",
                        spec.purpose
                    ))
                    .into());
                }
                res = attempt => res,
            };
            let err = match attempt_res {
                Err(_elapsed) => return Err(timeout_err(started)),
                Ok(Ok((mut response, coverage, winning_prompt_floor_verified))) => {
                    response.effective_max_tokens = Some(effective_side_max_tokens);
                    response.max_tokens_clamped = side_max_tokens_clamped;
                    let raw_finish_reason = response
                        .choices
                        .first()
                        .and_then(|c| c.finish_reason.clone());
                    let finish_reason = raw_finish_reason
                        .clone()
                        .unwrap_or_else(|| "unknown".into());
                    let elapsed_ms = started.elapsed().as_millis() as u64;
                    if !self.has_zero_content_threshold_override()
                        && response.usage.completion_tokens == 0
                        && zero_content_response(&response)
                    {
                        return Err(ApiError::InvalidUsage(
                            "provider returned HTTP 200 with usage.completion_tokens == 0, empty content, empty tool_calls, and empty reasoning_content"
                                .into(),
                        )
                        .into());
                    }
                    self.progress_emitter.emit(
                        crate::agent::progress::ProgressEvent::LlmResponseReceived {
                            finish_reason,
                            completion_tokens: response.usage.completion_tokens as u32,
                            elapsed_ms,
                        },
                    );
                    let logprobs = response.choices.first().and_then(|c| c.logprobs.clone());
                    let side_runtime_attribution = extract_runtime_attribution_from_response(
                        None,
                        Some(&response.model),
                        response.execution_attribution.clone(),
                    );
                    let meta = ChatMetadata {
                        request_body: attempt_body,
                        elapsed_ms,
                        time_to_headers_ms: None,
                        finish_reason: raw_finish_reason,
                        prompt_tokens: coverage
                            .prompt
                            .then_some(response.usage.prompt_tokens as u32),
                        completion_tokens: coverage
                            .completion
                            .then_some(response.usage.completion_tokens as u32),
                        total_tokens: coverage.total.then_some(response.usage.total_tokens as u32),
                        cost: response.usage.cost,
                        accounted_usage: None,
                        logprobs,
                        requested_max_tokens: Some(max_tokens),
                        effective_max_tokens: Some(effective_side_max_tokens),
                        max_tokens_clamped: side_max_tokens_clamped,
                        prompt_floor_verified: winning_prompt_floor_verified,
                        runtime_attribution: side_runtime_attribution,
                    };
                    return Ok((response, meta));
                }
                Ok(Err(err)) => err,
            };
            // The stream's own cap fired (header wait or body deadline):
            // report it as the side call's timeout, not a run budget stop.
            if err
                .chain()
                .any(|c| c.downcast_ref::<CallTimeBudgetExceeded>().is_some())
                && self.budget_stop().is_none()
            {
                return Err(timeout_err(started));
            }
            let is_gateway = err.chain().any(|c| {
                matches!(
                    crate::errors::as_api_error(c),
                    Some(ApiError::GatewayTimeout { .. })
                )
            });
            if is_gateway && spec.retry_gateway_timeout && !gateway_retry_used {
                gateway_retry_used = true;
                warn!(
                    "side call '{}': {err} — retrying once with max_tokens={effective_side_max_tokens}",
                    spec.purpose
                );
                continue;
            }
            return Err(err);
        }
    }

    /// Streaming-send knobs for the main agent turn.
    fn main_stream_send_opts(&self) -> StreamSendOpts {
        StreamSendOpts {
            call_cap_secs: self.config.agent.max_call_secs.filter(|s| *s > 0),
            // Per-profile retry-count override ([models.default] max_retries)
            // wins over the global retry config — previously only consumed by
            // chat_with_profile, leaving the knob inert on the streaming path.
            max_attempts: self.effective_max_retries() + 1,
            side_call: false,
            response_byte_limit: super::streaming::DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT,
            degrade_on_prompt_floor_violation: false,
            requested_max_tokens: Some(self.config.max_tokens),
        }
    }

    async fn chat_stream_send(
        &self,
        mut body: serde_json::Value,
        opts: StreamSendOpts,
    ) -> Result<(StreamingResponse, serde_json::Value)> {
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            &self.base_url,
            self.config.agent.offline_mode,
        )?;
        let url = format!("{}/chat/completions", self.base_url);
        debug!(
            "Starting streaming request to {}",
            crate::config::redact_endpoint(&url)
        );

        let mut delay_ms = self.retry_config.initial_delay_ms;
        let max_attempts = opts.max_attempts.max(1);
        // Gateway timeouts retried so far (see classify_gateway_timeout):
        // at most one, and never after a long wait.
        let mut gateway_retries = 0u32;
        let mut saw_connect_error = false;

        // One absolute deadline for the WHOLE run (all calls + retries + body
        // streaming), latched at the first billable request — previously each
        // call built a fresh `Instant::now() + max_wall_secs` deadline, so
        // every call (and every retry) received a full-length budget and the
        // run kept billing long past expiry.
        let deadline = self.run_wall_deadline();

        let mut receipts = Vec::new();
        let mut attempts = 1..=max_attempts;
        let mut tool_mode_retry = false;
        let mut prefill_retry_used = false;
        if self.prefill_guard_latched(&self.base_url, &self.config.model) {
            Self::append_prefill_continuation_if_needed(&mut body);
        }
        while let Some(attempt) = if tool_mode_retry {
            tool_mode_retry = false;
            Some(1)
        } else {
            attempts.next()
        } {
            // Stop rather than begin another billable attempt once the
            // run-level wall-clock deadline has passed. Classified as a
            // budget stop (WallClockBudgetExceeded), not a network error, so
            // error recovery does not "recover" it into more billed requests.
            if let Some(stop) = self.budget_stop() {
                return Err(stop);
            }
            let mut request = self
                .stream_client
                .post(&url)
                .header("Content-Type", "application/json");

            if let Some(ref key) = self.config.api_key {
                request = request.header("Authorization", format!("Bearer {}", key.expose()));
            }

            // Bound the wait for RESPONSE HEADERS without bounding the body.
            // `connect_timeout` only covers TCP connect; a server that accepts
            // the connection then stalls before sending headers would hang
            // forever.  We use a header timeout of at least 120 s (or the
            // agent step timeout if larger, or the active profile's
            // response-timeout floor, scaled with prompt size for large
            // 1M-context prefills) so slow-but-healthy models are unaffected.
            let body_prompt_tokens = body
                .get("messages")
                .and_then(|m| serde_json::to_string(m).ok())
                .map(|s| crate::token_count::estimate_content_tokens(&s))
                .unwrap_or(0);
            let mut hdr_timeout_secs =
                self.stream_header_timeout_secs_for_prompt(body_prompt_tokens);
            // agent.max_call_secs (or a side call's own cap) tightens the
            // header wait too; the timeout branch below names it with a
            // typed CallTimeBudgetExceeded.
            let call_cap_secs = opts.call_cap_secs;
            if let Some(cap) = call_cap_secs {
                hdr_timeout_secs = hdr_timeout_secs.min(cap);
            }
            if let Some(d) = deadline {
                // Cap by the REMAINING wall budget (<= the full limit), so the
                // sum across retries stays within max_wall_secs.
                let remaining = d.saturating_duration_since(Instant::now()).as_secs().max(1);
                hdr_timeout_secs = hdr_timeout_secs.min(remaining);
            }
            // Race the header wait against a shutdown request so a single Ctrl-C
            // interrupts a stalled provider connection instead of blocking for
            // up to hdr_timeout_secs waiting for response headers.
            let attempt_usage = self
                .usage_ledger
                .begin(body["model"].as_str().unwrap_or_default());
            let measured_body_prompt_tokens = estimate_body_prompt_tokens(&body);
            let expected_prompt_floor =
                crate::api::types::expected_prompt_floor_for(measured_body_prompt_tokens);
            attempt_usage.set_expected_prompt_floor(expected_prompt_floor);
            let prior_receipts = receipts.clone();
            receipts.push(attempt_usage.receipt());
            let attempt_started = Instant::now();
            let send_result = tokio::select! {
                biased;
                _ = crate::shutdown_requested() => {
                    return Err(ApiError::ShutdownRequested(
                        "Shutdown requested while waiting for provider response headers"
                            .to_string(),
                    )
                    .into());
                }
                r = tokio::time::timeout(
                    Duration::from_secs(hdr_timeout_secs),
                    request.json(&body).send(),
                ) => r,
            };
            match send_result {
                Err(_elapsed) => {
                    if let Some(stop) = self.budget_stop() {
                        return Err(stop);
                    }
                    // A configured per-call cap fails typed and terminal:
                    // retrying would burn another full cap window per attempt.
                    if let Some(err) = call_cap_exceeded(call_cap_secs, attempt_started) {
                        return Err(err);
                    }
                    if attempt < max_attempts {
                        let sleep_ms = self.retry_sleep_ms(delay_ms, None);
                        warn!(
                            "Streaming request header timeout after {}s (attempt {}/{}); retrying after {}ms (jittered)",
                            hdr_timeout_secs, attempt, max_attempts, sleep_ms
                        );
                        self.retry_pause(Duration::from_millis(sleep_ms)).await?;
                        delay_ms = (delay_ms * 2).min(self.retry_config.max_delay_ms);
                        continue;
                    }
                    return Err(ApiError::Network(format!(
                        "Streaming request timed out waiting for response headers after {}s ({} attempts)",
                        hdr_timeout_secs, attempt
                    ))
                    .into());
                }
                Ok(matched) => {
                    match matched {
                        Ok(response) => {
                            self.saw_unreachable_connect
                                .store(false, std::sync::atomic::Ordering::Relaxed);
                            let status = response.status();
                            attempt_usage.status(status.as_u16());
                            if status.is_success() {
                                let mut stream_chunk_timeout_secs = self
                                    .config
                                    .agent
                                    .stream_stall_timeout_secs
                                    .filter(|&s| s > 0)
                                    .unwrap_or_else(|| self.config.agent.step_timeout_secs.max(30));
                                if let Some(wall) =
                                    self.config.agent.max_wall_secs.filter(|&s| s > 0)
                                {
                                    stream_chunk_timeout_secs = stream_chunk_timeout_secs.min(wall);
                                }
                                let request_max_tokens = body
                                    .get("max_tokens")
                                    .and_then(|v| v.as_u64())
                                    .map(|v| v as usize)
                                    .unwrap_or(self.config.max_tokens);
                                let max_tokens_clamped = opts
                                    .requested_max_tokens
                                    .is_some_and(|req| request_max_tokens < req);
                                let adaptive_budget =
                                    (!opts.side_call).then_some(request_max_tokens);
                                let first_chunk_wait = (!opts.side_call
                                    && call_cap_secs.is_none_or(|c| c >= 120))
                                .then(|| {
                                    Duration::from_secs(
                                        hdr_timeout_secs.max(stream_chunk_timeout_secs),
                                    )
                                });
                                return Ok((
                                    StreamingResponse::new(
                                        response,
                                        Duration::from_secs(stream_chunk_timeout_secs),
                                        Some({
                                            let d = self.per_call_stream_deadline_from(
                                                attempt_started,
                                                deadline,
                                            );
                                            call_cap_secs.map_or(d, |cap| {
                                                d.min(attempt_started + Duration::from_secs(cap))
                                            })
                                        }),
                                    )
                                    .with_attempt(attempt_usage, prior_receipts)
                                    .with_call_started(attempt_started)
                                    .with_call_cap(call_cap_secs)
                                    .with_run_deadline(
                                        deadline,
                                        self.config.agent.max_wall_secs.filter(|&s| s > 0),
                                    )
                                    .with_response_byte_limit(opts.response_byte_limit)
                                    .with_first_chunk_timeout(first_chunk_wait)
                                    .with_adaptive_token_budget(adaptive_budget)
                                    .with_speed_tracker(self.speed_tracker.clone())
                                    .with_expected_prompt_floor(expected_prompt_floor)
                                    .with_estimated_prompt_tokens(measured_body_prompt_tokens)
                                    .with_degrade_on_prompt_floor_violation(
                                        opts.degrade_on_prompt_floor_violation,
                                    )
                                    .with_output_budget(
                                        Some(request_max_tokens),
                                        max_tokens_clamped,
                                    ),
                                    body,
                                ));
                            }

                            let header_retry_after = Self::parse_retry_after(response.headers());
                            let text = self.read_error_body_bounded(response).await;
                            let body_cooldown_secs = parse_retry_after_secs_unclamped(&text);
                            let retry_after = header_retry_after
                                .or_else(|| body_cooldown_secs.map(|s| s.min(300)));
                            let _ = attempt_usage.record_json(&text);
                            // Provider rejects the native tool-call payload:
                            // latch XML mode for the session and retry — the
                            // alternative is a guaranteed dead run on models
                            // without native-FC support (m3:free case).
                            if Self::is_tool_schema_400(status, &text)
                                && body.get("tool_choice").is_some()
                                && body.get("tools").is_some()
                            {
                                self.latch_tool_mode(&self.base_url, &self.config.model);
                                convert_body_to_xml(
                                    &mut body,
                                    &None,
                                    self.config.context_length,
                                    self.should_guard_assistant_prefill(
                                        &self.base_url,
                                        &self.config.model,
                                    ),
                                    &self.verified_image_projections,
                                )?;
                                tool_mode_retry = true;
                                continue;
                            }
                            if Self::is_prefill_400(status, &text)
                                && !prefill_retry_used
                                && Self::append_prefill_continuation_if_needed(&mut body)
                            {
                                self.latch_prefill_guard(&self.base_url, &self.config.model);
                                prefill_retry_used = true;
                                tool_mode_retry = true;
                                continue;
                            }
                            if let Some(gateway) = classify_gateway_timeout(
                                status.as_u16(),
                                &text,
                                attempt_started.elapsed(),
                            ) {
                                // A proxy cut the request. Re-sending the
                                // identical request after a long wait walks
                                // into the same cut while the orphaned one
                                // keeps loading the backend: fail typed. A
                                // side call returns at once (its wrapper
                                // retries once with a reduced budget).
                                let long_wait = attempt_started.elapsed()
                                    >= Duration::from_secs(GATEWAY_TIMEOUT_MIN_ELAPSED_SECS);
                                if opts.side_call
                                    || long_wait
                                    || gateway_retries >= 1
                                    || attempt >= max_attempts
                                {
                                    warn!("Streaming request: {gateway} — not retrying the identical request");
                                    return Err(gateway.into());
                                }
                                gateway_retries += 1;
                            }
                            if is_multimodal_engine_rejection(status.as_u16(), &text, &body) {
                                let hinted =
                                    format_multimodal_rejection_hint(&self.base_url, status, text);
                                warn!(
                                    "Streaming request: multimodal payload rejected by engine ({}) — failing fast without retry",
                                    status
                                );
                                return Err(Self::http_status_error(
                                    &self.base_url,
                                    status,
                                    hinted,
                                    self.config.api_key.as_ref(),
                                ));
                            }
                            if body_cooldown_secs.is_some_and(|secs| secs > 180) {
                                warn!(
                                    "Streaming request received {} with long cooldown ({:?}s > 180s); failing fast",
                                    status, body_cooldown_secs
                                );
                                return Err(Self::http_status_error(
                                    &self.base_url,
                                    status,
                                    text,
                                    self.config.api_key.as_ref(),
                                ));
                            }
                            if self.is_retryable_status(status) && attempt < max_attempts {
                                let sleep_ms = self.retry_sleep_ms(delay_ms, retry_after);
                                warn!(
                                "Streaming request retryable error {} (attempt {}/{}); retrying after {}ms{}",
                                status, attempt, max_attempts, sleep_ms,
                                if retry_after.is_some() { " (server Retry-After)" } else { " (jittered)" }
                            );
                                self.retry_pause(Duration::from_millis(sleep_ms)).await?;
                                delay_ms = (delay_ms * 2).min(self.retry_config.max_delay_ms);
                                continue;
                            }
                            return Err(Self::http_status_error(
                                &self.base_url,
                                status,
                                text,
                                self.config.api_key.as_ref(),
                            ));
                        }
                        Err(e) => {
                            let is_unreach = Self::is_unreachable_connect_error(&e);
                            if is_unreach {
                                self.saw_unreachable_connect
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            saw_connect_error |= is_unreach;
                            let redacted_endpoint = crate::config::redact_endpoint(&self.base_url);
                            let err_text =
                                Self::sanitize_reqwest_error(&e, &[&url, &self.base_url]);
                            if Self::is_retryable_post_send_error(&e) && attempt < max_attempts {
                                let sleep_ms = self.retry_sleep_ms(delay_ms, None);
                                warn!(
                                "Streaming request network error: {} (attempt {}/{}); retrying after {}ms (jittered)",
                                err_text, attempt, max_attempts, sleep_ms
                            );
                                self.retry_pause(Duration::from_millis(sleep_ms)).await?;
                                delay_ms = (delay_ms * 2).min(self.retry_config.max_delay_ms);
                                continue;
                            }
                            let msg = if saw_connect_error {
                                format!(
                                    "Failed to send streaming request after {} attempts: {} \
                                     (endpoint '{}' is unreachable — is the model server running? \
                                     Check the `endpoint` config key, start your local server, or run \
                                     `selfware llm-doctor` for diagnosis)",
                                    attempt, err_text, redacted_endpoint
                                )
                            } else {
                                format!(
                                    "Failed to send streaming request after {} attempts: {}",
                                    attempt, err_text
                                )
                            };
                            return Err(ApiError::Network(msg).into());
                        }
                    }
                }
            }
        }

        // Unreachable because the loop always returns, but keeps the compiler happy.
        Err(ApiError::Network("Streaming request exhausted retries".to_string()).into())
    }

    /// Resolve capabilities independently for each endpoint/model pair.
    pub(crate) fn effective_native_fc(&self) -> bool {
        self.active_profile()
            .map_or(self.config.agent.native_function_calling, |profile| {
                profile.effective_native_function_calling(self.config.agent.native_function_calling)
            })
            && !self.native_fc_latched()
    }

    pub(crate) fn is_tool_schema_400(status: reqwest::StatusCode, body: &str) -> bool {
        // A context-window rejection often mentions tools/functions in its
        // token breakdown ("... including 200 in the functions"); it is not a
        // tool-schema rejection and must not latch XML mode for the session.
        status == reqwest::StatusCode::BAD_REQUEST
            && !crate::errors::is_provider_context_overflow(status.as_u16(), body)
            && ["tool", "function", "schema", "tool_call"]
                .iter()
                .any(|marker| body.to_lowercase().contains(marker))
    }

    fn tool_mode_latched(&self, endpoint: &str, model: &str) -> bool {
        self.native_fc_disabled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&(
                endpoint.trim_end_matches('/').to_string(),
                model.to_string(),
            ))
    }

    pub fn native_fc_latched(&self) -> bool {
        self.tool_mode_latched(&self.base_url, &self.config.model)
    }

    fn latch_tool_mode(&self, endpoint: &str, model: &str) {
        self.native_fc_disabled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((
                endpoint.trim_end_matches('/').to_string(),
                model.to_string(),
            ));
    }

    pub(crate) fn is_prefill_400(status: reqwest::StatusCode, body: &str) -> bool {
        if status != reqwest::StatusCode::BAD_REQUEST
            || crate::errors::is_provider_context_overflow(status.as_u16(), body)
        {
            return false;
        }
        let lower = body.to_ascii_lowercase();
        lower.contains("prefill")
            || lower.contains("must end with a user")
            || lower.contains("conversation must end")
            || (lower.contains("assistant") && lower.contains("last message"))
    }

    fn prefill_guard_latched(&self, endpoint: &str, model: &str) -> bool {
        self.prefill_guard_latched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&(
                endpoint.trim_end_matches('/').to_string(),
                model.to_string(),
            ))
    }

    fn latch_prefill_guard(&self, endpoint: &str, model: &str) {
        self.prefill_guard_latched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((
                endpoint.trim_end_matches('/').to_string(),
                model.to_string(),
            ));
    }

    fn should_guard_assistant_prefill(&self, endpoint: &str, model: &str) -> bool {
        is_anthropic_endpoint_or_model(endpoint, model)
            || self.prefill_guard_latched(endpoint, model)
    }

    fn append_prefill_continuation_if_needed(body: &mut serde_json::Value) -> bool {
        let Some(messages) = body.get_mut("messages").and_then(|v| v.as_array_mut()) else {
            return false;
        };
        let trailing_open_pair = messages.last().is_some_and(|m| {
            m.get("tool_calls")
                .and_then(|c| c.as_array())
                .is_some_and(|calls| !calls.is_empty())
        });
        let trailing_assistant = messages
            .last()
            .and_then(|m| m.get("role"))
            .and_then(|r| r.as_str())
            == Some("assistant");
        if trailing_open_pair || !trailing_assistant {
            return false;
        }
        messages.push(
            serde_json::to_value(Message::user("Continue with the task.")).unwrap_or_else(
                |_| serde_json::json!({"role": "user", "content": "Continue with the task."}),
            ),
        );
        true
    }

    /// A rebuild changes transport/provider settings, never the running task's budget.
    pub fn rebuild(&self, config: &crate::config::Config) -> Result<Self> {
        let mut client = Self::new_with_transport_policy(
            config,
            self.force_no_proxy,
            self.single_physical_request,
        )?;
        client.wall_budget_start = Arc::clone(&self.wall_budget_start);
        client.usage_ledger = self.usage_ledger.clone();
        client.native_fc_disabled = Arc::clone(&self.native_fc_disabled);
        client.prefill_guard_latched = Arc::clone(&self.prefill_guard_latched);
        client.verified_image_projections = Arc::clone(&self.verified_image_projections);
        client.progress_emitter = Arc::clone(&self.progress_emitter);
        #[cfg(test)]
        {
            client.zero_content_threshold_override_ms = self.zero_content_threshold_override_ms;
            client.side_call_wait_tick_override = self.side_call_wait_tick_override;
        }
        if config.endpoint == self.config.endpoint {
            client.saw_unreachable_connect = Arc::clone(&self.saw_unreachable_connect);
        }
        if config.endpoint == self.config.endpoint && config.model == self.config.model {
            client.speed_tracker = Arc::clone(&self.speed_tracker);
        }
        Ok(client)
    }

    pub fn restore_wall_budget(&self, elapsed_secs: u64) {
        let elapsed_secs = self
            .config
            .agent
            .max_wall_secs
            .filter(|&s| s > 0)
            .map_or(elapsed_secs, |limit| elapsed_secs.min(limit));
        *self
            .wall_budget_start
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            Instant::now().checked_sub(Duration::from_secs(elapsed_secs));
    }

    pub fn usage_attempts(&self) -> Vec<super::usage::UsageAttempt> {
        self.usage_ledger.attempts()
    }

    /// Cumulative per-call wall-time stats for the run (count / total / max /
    /// slowest-call detail), measured across every top-level LLM call:
    /// `chat`, `chat_stream` (recorded when the stream ends), profile calls,
    /// and FIM completions. The end-of-run summary reads this to show whether
    /// model latency dominated the run.
    pub fn call_latency_stats(&self) -> super::usage::CallLatencyStats {
        self.usage_ledger.call_latency_stats()
    }

    /// Record one completed chat call's measured shape (prompt tokens,
    /// completion tokens, wall time) for the wrap-up forecast.
    pub(crate) fn record_call_shape(
        &self,
        prompt_tokens: u64,
        completion_tokens: u64,
        elapsed_ms: u64,
    ) {
        self.usage_ledger
            .record_call_shape(super::usage::CallShape {
                prompt_tokens,
                completion_tokens,
                elapsed_ms,
            });
    }

    /// Put call shapes persisted by an earlier segment of this task back in
    /// front of this segment's (resume), so the wrap-up forecast keeps
    /// measuring the whole run.
    pub(crate) fn restore_call_shapes(&self, shapes: &[super::usage::CallShape]) {
        self.usage_ledger.restore_call_shapes(shapes);
    }

    /// Every completed chat call's measured shape this run, oldest first.
    pub fn call_shapes(&self) -> Vec<super::usage::CallShape> {
        self.usage_ledger.call_shapes()
    }

    /// Known run usage, including checkpoint totals and measured fallbacks.
    /// Individual attempts distinguish provider-reported usage from unknown usage.
    pub fn accounted_usage(&self) -> Usage {
        self.usage_ledger.total()
    }
    pub fn cost_accounting_status(&self) -> (bool, usize) {
        self.usage_ledger.cost_status()
    }
    pub(crate) fn mark_restored_usage(&self) {
        self.usage_ledger.mark_restored();
    }
    pub(crate) fn pending_usage(&self) -> Usage {
        self.usage_ledger.pending()
    }
    pub(crate) fn take_pending_usage(&self) -> Usage {
        self.usage_ledger.take_pending()
    }
    #[cfg(test)]
    pub(crate) fn record_with_coverage(
        &self,
        usage: &Usage,
        coverage: super::usage::UsageCoverage,
    ) {
        let attempt = self.usage_ledger.begin(&self.config.model);
        attempt.record_with_coverage(usage, coverage);
    }
    pub(crate) fn ensure_budget_floor(&self, tokens: usize, cost: f64) {
        self.usage_ledger.ensure_budget_floor(tokens, cost);
    }

    /// All billable routes (including audits, profiles and retries) share these caps.
    pub(crate) fn budget_stop(&self) -> Option<anyhow::Error> {
        let usage = self.usage_ledger.total();
        if let Some(limit) = self.config.agent.max_budget_tokens.filter(|&b| b > 0) {
            if usage.total_tokens >= limit {
                return Some(
                    UsageBudgetExceeded(format!(
                        "Token budget exhausted: {} >= {} tokens",
                        usage.total_tokens, limit
                    ))
                    .into(),
                );
            }
        }
        match self.config.agent.max_cost_usd {
            None | Some(0.0) => {}
            Some(limit) if !limit.is_finite() || limit < 0.0 => {
                return Some(
                    UsageBudgetExceeded(format!("Invalid cost budget cap: {limit}")).into(),
                );
            }
            Some(limit) if usage.cost.unwrap_or(0.0) >= limit => {
                return Some(
                    UsageBudgetExceeded(format!(
                        "Cost budget exhausted: ${:.4} >= ${:.4}",
                        usage.cost.unwrap_or(0.0),
                        limit
                    ))
                    .into(),
                );
            }
            Some(_) => {}
        }
        self.wall_budget_stop()
    }

    pub(crate) fn sanitize_reqwest_error(err: &reqwest::Error, raw_urls: &[&str]) -> String {
        let mut text = err.to_string();
        if let Some(url) = err.url() {
            let raw = url.as_str();
            let redacted = crate::config::redact_endpoint(raw);
            let clean = redacted.split('#').next().unwrap_or(&redacted);
            text = text.replace(raw, clean);
        }
        for raw in raw_urls {
            if !raw.is_empty() {
                let redacted = crate::config::redact_endpoint(raw);
                let clean = redacted.split('#').next().unwrap_or(&redacted);
                text = text.replace(raw, clean);
            }
        }
        crate::observability::telemetry::redact_secrets(&text)
    }

    pub(crate) fn is_retryable_status(&self, status: reqwest::StatusCode) -> bool {
        self.retry_config
            .retryable_status_codes
            .contains(&status.as_u16())
    }

    /// Inspect `err`'s cause chain for post-connect mid-flight transport/protocol
    /// aborts (HTTP/2 `GOAWAY` / `RST_STREAM`, hyper `IncompleteMessage`, or OS
    /// `BrokenPipe` / `ConnectionReset` / `ConnectionAborted` / `UnexpectedEof` /
    /// `WriteZero`) where the `POST` bytes may already have reached the server.
    fn error_chain_indicates_midflight_abort(err: &(dyn std::error::Error + 'static)) -> bool {
        let mut current: Option<&(dyn std::error::Error + 'static)> = Some(err);
        while let Some(source) = current {
            if let Some(io_err) = source.downcast_ref::<std::io::Error>() {
                if matches!(
                    io_err.kind(),
                    std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::WriteZero
                ) {
                    return true;
                }
            }
            let lower = source.to_string().to_ascii_lowercase();
            if lower.contains("goaway")
                || lower.contains("rst_stream")
                || lower.contains("stream reset")
                || lower.contains("broken pipe")
                || lower.contains("connection reset")
                || lower.contains("connection closed before message completed")
                || lower.contains("incompletemessage")
            {
                return true;
            }
            current = source.source();
        }
        false
    }

    /// Whether a `reqwest::Error` returned by `.post(...).send()` is safe to retry
    /// for a non-idempotent `POST` without replaying an already-dispatched request
    /// after HTTP/2 `GOAWAY`, `RST_STREAM`, broken pipe, or connection reset.
    pub(crate) fn is_retryable_post_send_error(e: &reqwest::Error) -> bool {
        if !e.is_connect() && Self::error_chain_indicates_midflight_abort(e) {
            return false;
        }
        e.is_timeout() || e.is_connect()
    }

    #[cfg(test)]
    pub(crate) fn with_http2_prior_knowledge_for_test(mut self) -> Self {
        let disable_proxies =
            self.force_no_proxy || crate::config::is_local_endpoint(&self.base_url);
        let https_only = Self::is_https_endpoint(&self.base_url);
        let request_timeout = self.config.agent.step_timeout_secs.max(60);
        self.client = Self::apply_transport_policy_for_endpoint(
            Client::builder()
                .http2_prior_knowledge()
                .timeout(Duration::from_secs(request_timeout))
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none()),
            &self.base_url,
            disable_proxies,
            https_only,
            self.single_physical_request,
        )
        .build()
        .expect("h2c test client");
        self.stream_client = Self::apply_transport_policy_for_endpoint(
            Client::builder()
                .http2_prior_knowledge()
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none()),
            &self.base_url,
            disable_proxies,
            https_only,
            self.single_physical_request,
        )
        .build()
        .expect("h2c test stream_client");
        self
    }

    /// Build the terminal error for a non-retryable HTTP status. A 401 gets a
    /// concrete remediation hint attached — a missing/wrong key otherwise
    /// surfaces only as the upstream `401 No cookie auth credentials found`
    /// with no indication of what to do.
    pub(crate) fn http_status_error(
        endpoint: &str,
        status: reqwest::StatusCode,
        body: String,
        api_key: Option<&crate::config::RedactedString>,
    ) -> anyhow::Error {
        // Some OpenAI-compatible gateways echo the offending API key back in
        // error bodies, and this error flows to headless output — redact the
        // body before embedding it (generic secret patterns plus the literal
        // configured key, same treatment as the raw-response debug log).
        let body = crate::observability::telemetry::redact_secrets(&body);
        let body = match api_key {
            Some(key) if key.expose().trim().len() >= 8 => body.replace(key.expose(), "[REDACTED]"),
            _ => body,
        };
        // A provider-side "prompt exceeds the context window" rejection
        // (OpenAI-compatible `context_length_exceeded`, SGLang/vLLM/llama.cpp/
        // Ollama/OpenRouter/Anthropic-style bodies, or a 413) is NOT a
        // terminal bad request: the agent can compress its history and retry.
        // Type it as ContextOverflow — the same variant the client's own
        // pre-flight budget check raises — so it reaches the compression
        // recovery instead of the terminal-4xx fast-fail.
        if crate::errors::is_provider_context_overflow(status.as_u16(), &body) {
            return ApiError::ContextOverflow(format!(
                "provider rejected the request as exceeding the model context window (HTTP {}): {}",
                status.as_u16(),
                body.trim()
            ))
            .into();
        }
        let message = if status == reqwest::StatusCode::UNAUTHORIZED {
            let redacted_endpoint = crate::config::redact_endpoint(endpoint);
            format!(
                "{}\nHint: authentication failed against '{}'. Set SELFWARE_API_KEY{} in your \
                 environment, run `selfware config set-key <key>` to store it in the OS keyring, \
                 or add `api_key = \"...\"` to your config file.",
                body.trim(),
                redacted_endpoint,
                if crate::config::is_openrouter_endpoint(endpoint) {
                    " (or OPENROUTER_API_KEY)"
                } else {
                    ""
                },
            )
        } else {
            body
        };
        ApiError::HttpStatus {
            status: status.as_u16(),
            message,
        }
        .into()
    }

    /// Parse a `Retry-After` response header (delta-seconds form) into seconds.
    fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
        headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
    }

    /// Read an error-status response body with a time bound and a byte cap.
    ///
    /// `stream_client` is built WITHOUT a total reqwest timeout, so a proxy
    /// that sends 429/5xx (or 400) headers and then stalls mid-body would
    /// hang a headless run forever on a bare `response.text().await`. Ten
    /// seconds is generous for an error body; 64 KiB caps what a
    /// misbehaving gateway can make us buffer. On timeout or read error the
    /// body degrades to empty — the status code still drives the typed
    /// outcome (retry, XML-mode latch, or `http_status_error`).
    async fn read_error_body_bounded(&self, response: reqwest::Response) -> String {
        let remaining = self
            .run_wall_deadline()
            .map(|d| d.saturating_duration_since(Instant::now()));
        tokio::select! {
            biased;
            _ = crate::shutdown_requested() => String::new(),
            result = tokio::time::timeout(remaining.unwrap_or(Duration::from_secs(10)).min(Duration::from_secs(10)), Self::read_error_body(response)) => result.unwrap_or_default(),
        }
    }

    /// Read a non-streaming success response body with a hard byte ceiling so a
    /// runaway or malicious upstream cannot OOM the client via `response.text()`.
    async fn read_response_text_bounded(
        mut response: reqwest::Response,
        max_bytes: usize,
        redact_urls: &[&str],
    ) -> std::result::Result<String, ApiError> {
        let max_bytes = max_bytes.max(1);
        if let Some(len) = response.content_length() {
            if len > max_bytes as u64 {
                return Err(ApiError::Parse(format!(
                    "provider response exceeded the {max_bytes}-byte response limit"
                )));
            }
        }
        let mut buf: Vec<u8> = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if buf.len().saturating_add(chunk.len()) > max_bytes {
                        return Err(ApiError::Parse(format!(
                            "provider response exceeded the {max_bytes}-byte response limit"
                        )));
                    }
                    buf.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    let err_text = Self::sanitize_reqwest_error(&e, redact_urls);
                    return Err(ApiError::Network(format!(
                        "Failed to read response body: {}",
                        err_text
                    )));
                }
            }
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    async fn read_error_body(response: reqwest::Response) -> String {
        /// Time bound for the whole error-body read.
        const TIMEOUT: Duration = Duration::from_secs(10);
        /// Byte cap: error bodies are diagnostic, not data.
        const MAX_BYTES: usize = 64 * 1024;

        let read = async move {
            let mut response = response;
            let mut buf: Vec<u8> = Vec::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        let remaining = MAX_BYTES.saturating_sub(buf.len());
                        buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
                        if buf.len() >= MAX_BYTES {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(_) => return String::new(),
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        };
        tokio::time::timeout(TIMEOUT, read)
            .await
            .unwrap_or_default()
    }

    async fn retry_pause(&self, duration: Duration) -> Result<()> {
        let wait = self.run_wall_deadline().map_or(duration, |d| {
            duration.min(d.saturating_duration_since(Instant::now()))
        });
        tokio::select! {
            biased;
            _ = crate::shutdown_requested() => return Err(ApiError::ShutdownRequested("Shutdown requested during provider retry".into()).into()),
            _ = tokio::time::sleep(wait) => {}
        }
        if let Some(stop) = self.budget_stop() {
            return Err(stop);
        }
        Ok(())
    }

    /// Backoff sleep for a retry: honor the server's `Retry-After` (capped at
    /// max_delay) when present, otherwise the current exponential `delay_ms` with
    /// ±25% jitter so many clients don't retry in lockstep against a rate-limited
    /// gateway (thundering herd).
    fn retry_sleep_ms(&self, delay_ms: u64, retry_after_secs: Option<u64>) -> u64 {
        if let Some(secs) = retry_after_secs {
            return secs
                .saturating_mul(1000)
                .min(self.retry_config.max_delay_ms);
        }
        let jitter = rand::random::<f64>() * 0.5 - 0.25; // [-0.25, +0.25]
        (((delay_ms as f64) * (1.0 + jitter)).max(0.0) as u64).min(self.retry_config.max_delay_ms)
    }

    async fn send_with_retry(&self, body: &serde_json::Value) -> Result<ChatCallResult> {
        self.circuit_breaker
            .call_with_classifier(
                || self.send_with_retry_inner(body),
                counts_toward_circuit_breaker,
            )
            .await
            .map_err(|e| match e {
                CircuitBreakerError::CircuitOpen => self.circuit_open_error().into(),
                CircuitBreakerError::OperationFailed(err) => err,
            })
    }

    async fn send_with_retry_inner(&self, body: &serde_json::Value) -> Result<ChatCallResult> {
        self.send_request_with_retry(
            body.clone(),
            &self.base_url,
            self.config.api_key.as_ref(),
            // Requests through the main endpoint run under the resolved
            // [models.default] profile, so its max_retries /
            // response_timeout_floor_secs apply here too — previously this
            // passed None and the knobs were inert outside chat_with_profile.
            self.active_profile(),
        )
        .await
    }

    async fn send_request_with_retry(
        &self,
        mut body: serde_json::Value,
        endpoint: &str,
        api_key: Option<&crate::config::RedactedString>,
        timeout_overrides: Option<&crate::config::ModelProfile>,
    ) -> Result<ChatCallResult> {
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            endpoint,
            self.config.agent.offline_mode,
        )?;
        crate::config::api_key::assert_credential_endpoint_safe(endpoint, api_key.is_some())?;

        // Per-profile overrides (None fields fall back to the parent's
        // global retry config / adaptive-timeout floor).
        let max_retries = timeout_overrides
            .map(|p| p.effective_max_retries(self.retry_config.max_retries))
            .unwrap_or(self.retry_config.max_retries);

        let url = format!("{}/chat/completions", endpoint);
        let req_model = body["model"].as_str().unwrap_or_default().to_string();
        if self.prefill_guard_latched(endpoint, &req_model) {
            Self::append_prefill_continuation_if_needed(&mut body);
        }
        if self.tool_mode_latched(endpoint, &req_model) {
            convert_body_to_xml(
                &mut body,
                &None,
                timeout_overrides.map_or(self.config.context_length, |p| p.context_length),
                self.should_guard_assistant_prefill(endpoint, &req_model),
                &self.verified_image_projections,
            )?;
        }
        let mut receipts = Vec::new();
        let mut last_error: Option<anyhow::Error> = None;
        let mut saw_connect_error = false;
        let mut delay_ms = self.retry_config.initial_delay_ms;
        let mut honored_retry_after = false;
        // Gateway timeouts retried so far (see classify_gateway_timeout):
        // at most one, and never after a long wait.
        let mut gateway_retries = 0u32;

        // Absolute deadline for the WHOLE run (all calls + the whole retry
        // sequence), latched at the first billable request — retries must not
        // each receive a fresh full-length response timeout, and later calls
        // in the run must not restart the budget window.
        let deadline = self.run_wall_deadline();

        let mut attempts = 0..=max_retries;
        let mut tool_mode_retry = false;
        let mut prefill_retry_used = false;
        while let Some(attempt) = if tool_mode_retry {
            tool_mode_retry = false;
            Some(0)
        } else {
            attempts.next()
        } {
            // Stop rather than begin another billable attempt once the
            // run-level wall-clock deadline has passed. Classified as a
            // budget stop (WallClockBudgetExceeded), not a network error, so
            // error recovery does not "recover" it into more billed requests.
            if let Some(stop) = self.budget_stop() {
                return Err(stop);
            }
            if attempt > 0 {
                warn!(
                    "Retry attempt {}/{} after {}ms delay",
                    attempt, max_retries, delay_ms
                );
                self.retry_pause(Duration::from_millis(delay_ms)).await?;

                // The backoff sleep may have consumed the rest of the wall
                // budget (a server Retry-After past the deadline, or a long
                // exponential delay): re-check BEFORE posting so an expired
                // retry never launches one more billable request.
                if let Some(stop) = self.budget_stop() {
                    return Err(stop);
                }

                // If the server explicitly told us how long to wait, do not
                // also apply exponential backoff doubling for this iteration.
                if honored_retry_after {
                    honored_retry_after = false;
                } else {
                    delay_ms = (delay_ms * 2).min(self.retry_config.max_delay_ms);
                    let jitter = (delay_ms as f64 * 0.1 * (rand_jitter() - 0.5)) as i64;
                    delay_ms = (delay_ms as i64).saturating_add(jitter).max(1) as u64;
                    delay_ms = delay_ms.min(self.retry_config.max_delay_ms);
                }
            }

            debug!(
                "Sending request to {} (attempt {})",
                crate::config::redact_endpoint(&url),
                attempt + 1
            );

            // Use the streaming client, which has NO total `.timeout()`. The
            // default non-streaming client caps the whole request at
            // step_timeout_secs (300s default); many backends send response
            // headers only AFTER the full completion is generated, so on a slow
            // model (GLM-5.2 ~2.5 t/s → a 1000-token reply is ~400s) that hard
            // cap aborts a healthy generation, and the fallback then re-sends
            // the full history and retries — a 30-min-per-turn amplifier.
            let stream_client = self.stream_client_for_endpoint(endpoint)?;
            let mut request = stream_client
                .post(&url)
                .header("Content-Type", "application/json");

            if let Some(key) = api_key {
                request = request.header("Authorization", format!("Bearer {}", key.expose()));
            }

            // Bound the request generously rather than at the tight step
            // timeout: non-streaming can't do per-chunk stall detection, and the
            // "response wait" here effectively covers generation. The budget
            // adapts to the endpoint's measured effective speed (slow local
            // CPU servers get proportionally longer), floored at >=10 minutes
            // (or the step timeout if larger), clamped at 2 hours, and raced
            // against shutdown so Ctrl-C / SIGTERM interrupts promptly.
            let attempt_usage = self
                .usage_ledger
                .begin(body["model"].as_str().unwrap_or_default());
            attempt_usage.set_expected_prompt_floor(crate::api::types::expected_prompt_floor_for(
                estimate_body_prompt_tokens(&body),
            ));
            receipts.push(attempt_usage.receipt());
            let call_started = Instant::now();
            let mut response_timeout_secs = self.response_timeout_secs_for(timeout_overrides);
            // agent.max_call_secs tightens the adaptive budget; tracked
            // separately so a timeout it caused fails typed (terminal), not
            // as a retryable network error.
            let call_cap_secs = self.config.agent.max_call_secs.filter(|s| *s > 0);
            if let Some(cap) = call_cap_secs {
                response_timeout_secs = response_timeout_secs.min(cap);
            }
            if let Some(d) = deadline {
                // Cap by the REMAINING wall budget (<= the full limit).
                let remaining = d.saturating_duration_since(Instant::now()).as_secs().max(1);
                response_timeout_secs = response_timeout_secs.min(remaining);
            }
            let response_deadline = Instant::now() + Duration::from_secs(response_timeout_secs);
            let response_deadline =
                deadline.map_or(response_deadline, |d| d.min(response_deadline));
            let send_result = tokio::select! {
                biased;
                _ = crate::shutdown_requested() => {
                    return Err(ApiError::ShutdownRequested(
                        "Shutdown requested while waiting for provider response".to_string(),
                    )
                    .into());
                }
                r = tokio::time::timeout(
                    response_deadline.saturating_duration_since(Instant::now()),
                    request.json(&body).send(),
                ) => r,
            };

            let result = match send_result {
                Ok(r) => r,
                Err(_elapsed) => {
                    if let Some(stop) = self.budget_stop() {
                        return Err(stop);
                    }
                    if let Some(err) = call_cap_exceeded(call_cap_secs, call_started) {
                        return Err(err);
                    }
                    warn!(
                        "Non-streaming request timed out after {}s (attempt {}/{})",
                        response_timeout_secs,
                        attempt + 1,
                        max_retries + 1
                    );
                    last_error = Some(
                        ApiError::Network(format!(
                            "Non-streaming request timed out after {}s",
                            response_timeout_secs
                        ))
                        .into(),
                    );
                    continue;
                }
            };

            match result {
                Ok(response) => {
                    self.saw_unreachable_connect
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                    let status = response.status();
                    attempt_usage.status(status.as_u16());

                    if status.is_success() {
                        // Bound the body read too: with stream_client there is no
                        // total reqwest timeout, so a backend that sends headers
                        // then stalls mid-body would otherwise hang forever. Reuse
                        // the generous response timeout, and — like the header wait
                        // above — race it against a shutdown request so Ctrl-C /
                        // SIGTERM interrupts a stalled body read promptly instead
                        // of blocking for up to response_timeout_secs. An elapse
                        // is treated as a retryable network error.
                        let redact_urls = [url.as_str(), endpoint];
                        let read_result = tokio::select! {
                            biased;
                            _ = crate::shutdown_requested() => {
                                return Err(ApiError::ShutdownRequested(
                                    "Shutdown requested while reading provider response body"
                                        .to_string(),
                                )
                                .into());
                            }
                            r = tokio::time::timeout(
                                response_deadline.saturating_duration_since(Instant::now()),
                                Self::read_response_text_bounded(
                                    response,
                                    super::streaming::DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT,
                                    &redact_urls,
                                ),
                            ) => r,
                        };
                        let body_text = match read_result {
                            Ok(Ok(text)) => text,
                            Ok(Err(err)) => {
                                return Err(err.into());
                            }
                            Err(_elapsed) => {
                                if let Some(stop) = self.budget_stop() {
                                    return Err(stop);
                                }
                                if let Some(err) = call_cap_exceeded(call_cap_secs, call_started) {
                                    return Err(err);
                                }
                                warn!(
                                    "Non-streaming response body read timed out after {}s (attempt {}/{})",
                                    response_timeout_secs,
                                    attempt + 1,
                                    max_retries + 1
                                );
                                last_error = Some(
                                    ApiError::Network(format!(
                                        "Response body read timed out after {}s",
                                        response_timeout_secs
                                    ))
                                    .into(),
                                );
                                continue;
                            }
                        };

                        debug!("API response body ({} chars)", body_text.len());
                        if self.config.debug.should_log_responses() {
                            // Some OpenAI-compatible gateways (OpenRouter
                            // included) echo the offending API key back in
                            // error/response bodies -- redact before
                            // printing, same as maybe_log_request_body does
                            // for the request side.
                            let redacted =
                                crate::observability::telemetry::redact_secrets(&body_text);
                            eprintln!("=== RAW API RESPONSE ===\n{}\n=== END RAW ===", redacted);
                        }

                        let winning_raw_prompt_present =
                            serde_json::from_str::<serde_json::Value>(&body_text)
                                .ok()
                                .and_then(|v| v.get("usage")?.get("prompt_tokens")?.as_u64())
                                .is_some();
                        let _ = attempt_usage.record_json(&body_text);
                        let mut chat_response: ChatResponse = serde_json::from_str(&body_text)
                            .context("Failed to parse response JSON")?;
                        if chat_response.usage.total_tokens != 0
                            && !chat_response.usage.is_reconciled()
                        {
                            warn!(
                                "API returned inconsistent token usage: prompt={} + completion={} != total={}. Using response anyway.",
                                chat_response.usage.prompt_tokens,
                                chat_response.usage.completion_tokens,
                                chat_response.usage.total_tokens,
                            );
                        }
                        // Feed the observed effective speed back into the
                        // adaptive timeout for the next request on this
                        // endpoint.
                        let elapsed_secs = call_started.elapsed().as_secs_f64();
                        if elapsed_secs > 0.0 && chat_response.usage.completion_tokens > 0 {
                            self.speed_tracker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .record(
                                    chat_response.usage.completion_tokens as f64 / elapsed_secs,
                                );
                        }
                        let winning_coverage =
                            super::usage::receipt_coverage(&[attempt_usage.receipt()]);
                        if !winning_coverage.prompt
                            || !winning_coverage.completion
                            || !winning_coverage.total
                        {
                            let (prompt, completion) = measured_chat_tokens(&body, &chat_response);
                            attempt_usage.record_fallback(prompt, completion);
                        }
                        if reasoning_budget_exhausted(&chat_response).is_none() {
                            attempt_usage.complete();
                        }
                        let winning_receipt = [attempt_usage.receipt()];
                        let winning_usage = if winning_receipt[0].usage().is_some() {
                            super::usage::aggregate_receipts(&winning_receipt)
                        } else {
                            chat_response.usage.clone()
                        };
                        chat_response.usage = super::usage::aggregate_receipts(&receipts);
                        let has_reasoning_content = chat_response.choices.iter().any(|c| {
                            c.reasoning_content
                                .as_deref()
                                .is_some_and(|r| !r.trim().is_empty())
                                || c.message
                                    .reasoning_content
                                    .as_deref()
                                    .is_some_and(|r| !r.trim().is_empty())
                        });
                        let has_authoritative_reasoning =
                            chat_response.usage.reported_reasoning_tokens().is_some();
                        if !has_authoritative_reasoning && has_reasoning_content {
                            let mut est_reasoning = 0;
                            for c in &chat_response.choices {
                                if let Some(r) = c
                                    .reasoning_content
                                    .as_deref()
                                    .or(c.message.reasoning_content.as_deref())
                                {
                                    est_reasoning += crate::token_count::estimate_content_tokens(r);
                                }
                            }
                            if est_reasoning > 0 {
                                chat_response.usage.estimated_reasoning_tokens =
                                    Some(est_reasoning);
                            }
                        }
                        return Ok(ChatCallResult {
                            response: chat_response,
                            body,
                            coverage: super::usage::receipt_coverage(&receipts),
                            accounted_usage: super::usage::accounted_receipts(&receipts),
                            winning_usage,
                            winning_coverage,
                            winning_raw_prompt_present,
                        });
                    }

                    if self
                        .retry_config
                        .retryable_status_codes
                        .contains(&status.as_u16())
                    {
                        let header_retry_after = response
                            .headers()
                            .get("retry-after")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|s| s.trim().parse::<u64>().ok())
                            .map(|s| s.min(300));

                        let error_text = self.read_error_body_bounded(response).await;
                        let body_cooldown_secs = parse_retry_after_secs_unclamped(&error_text);
                        let retry_after_secs =
                            header_retry_after.or_else(|| body_cooldown_secs.map(|s| s.min(300)));
                        let _ = attempt_usage.record_json(&error_text);
                        // Some OpenAI-compatible gateways echo the offending
                        // API key back in error bodies — and 429/5xx bodies are
                        // no exception. Redact before the warn! log fires on
                        // every retry and before the message propagates to
                        // headless output / the session log: generic secret
                        // patterns plus the literal configured key, the same
                        // treatment `http_status_error` gives the
                        // non-retryable path.
                        let error_text =
                            crate::observability::telemetry::redact_secrets(&error_text);
                        let error_text = match api_key {
                            Some(key) if key.expose().trim().len() >= 8 => {
                                error_text.replace(key.expose(), "[REDACTED]")
                            }
                            _ => error_text,
                        };
                        if is_multimodal_engine_rejection(status.as_u16(), &error_text, &body) {
                            let hinted =
                                format_multimodal_rejection_hint(endpoint, status, error_text);
                            warn!(
                                "Multimodal payload rejected by engine ({}) — failing fast without retry",
                                status
                            );
                            return Err(Self::http_status_error(endpoint, status, hinted, api_key));
                        }
                        if let Some(gateway) = classify_gateway_timeout(
                            status.as_u16(),
                            &error_text,
                            call_started.elapsed(),
                        ) {
                            // A proxy cut the request (ngrok ERR_NGROK_3004
                            // at 300 s). Blindly re-sending the identical
                            // long request walks into the same cut while the
                            // orphaned one keeps generating server-side
                            // (kvstore_nat: 4 x 300 s). Fail typed after a
                            // long wait; a fast one gets one retry at most.
                            let long_wait = call_started.elapsed()
                                >= Duration::from_secs(GATEWAY_TIMEOUT_MIN_ELAPSED_SECS);
                            if long_wait || gateway_retries >= 1 || attempt >= max_retries {
                                warn!("{gateway} — not retrying the identical request");
                                return Err(gateway.into());
                            }
                            gateway_retries += 1;
                        }
                        if body_cooldown_secs.is_some_and(|secs| secs > 180) {
                            warn!(
                                "Non-streaming request received {} with long cooldown ({:?}s > 180s); failing fast",
                                status, body_cooldown_secs
                            );
                            return Err(Self::http_status_error(
                                endpoint, status, error_text, api_key,
                            ));
                        }
                        warn!("Retryable error ({}): {}", status, error_text);
                        last_error = Some(
                            ApiError::HttpStatus {
                                status: status.as_u16(),
                                message: error_text,
                            }
                            .into(),
                        );

                        // Honour Retry-After but never exceed the configured max_delay_ms.
                        if let Some(retry_secs) = retry_after_secs {
                            let retry_ms = retry_secs * 1000;
                            delay_ms = retry_ms.min(self.retry_config.max_delay_ms);
                            honored_retry_after = true;
                        }
                        continue;
                    }

                    let status_code = status;
                    let error_text = self.read_error_body_bounded(response).await;
                    let _ = attempt_usage.record_json(&error_text);
                    // Provider rejects the native tool-call payload: latch
                    // XML mode for the session and retry instead of dying —
                    // the alternative is a guaranteed dead run on models
                    // without native-FC support (m3:free case). A 400 lands
                    // here by default since it is not a retryable status.
                    if Self::is_tool_schema_400(status_code, &error_text)
                        && body.get("tool_choice").is_some()
                        && body.get("tools").is_some()
                    {
                        let model = body["model"].as_str().unwrap_or_default().to_string();
                        self.latch_tool_mode(endpoint, &model);
                        convert_body_to_xml(
                            &mut body,
                            &None,
                            timeout_overrides
                                .map_or(self.config.context_length, |p| p.context_length),
                            self.should_guard_assistant_prefill(endpoint, &model),
                            &self.verified_image_projections,
                        )?;
                        tool_mode_retry = true;
                        continue;
                    }
                    if Self::is_prefill_400(status_code, &error_text)
                        && !prefill_retry_used
                        && Self::append_prefill_continuation_if_needed(&mut body)
                    {
                        let model = body["model"].as_str().unwrap_or_default();
                        self.latch_prefill_guard(endpoint, model);
                        prefill_retry_used = true;
                        tool_mode_retry = true;
                        continue;
                    }
                    let error_text =
                        if is_multimodal_engine_rejection(status_code.as_u16(), &error_text, &body)
                        {
                            format_multimodal_rejection_hint(endpoint, status_code, error_text)
                        } else {
                            error_text
                        };
                    return Err(Self::http_status_error(
                        endpoint,
                        status_code,
                        error_text,
                        api_key,
                    ));
                }
                Err(e) => {
                    if Self::is_unreachable_connect_error(&e) {
                        self.saw_unreachable_connect
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    let err_text = Self::sanitize_reqwest_error(&e, &[&url, endpoint]);
                    if Self::is_retryable_post_send_error(&e) {
                        saw_connect_error |= e.is_connect();
                        warn!("Network error (retrying): {}", err_text);
                        last_error = Some(ApiError::Network(err_text).into());
                        continue;
                    }
                    return Err(ApiError::Network(err_text).into());
                }
            }
        }

        if let Some(stop) = self.budget_stop() {
            return Err(stop);
        }
        // Endpoint-down must say how to fix it, not just "connection
        // refused": the retry loop exhausted against an unreachable server.
        let terminal = last_error.unwrap_or_else(|| {
            ApiError::Network("Request failed after all retries".to_string()).into()
        });
        if saw_connect_error {
            let redacted_endpoint = crate::config::redact_endpoint(endpoint);
            Err(terminal.context(format!(
                "endpoint '{redacted_endpoint}' is unreachable — is the model server running? \
                 Check the `endpoint` config key, start your local server, or run \
                 `selfware llm-doctor` for diagnosis"
            )))
        } else {
            Err(terminal)
        }
    }

    /// Send a chat completion to an alternate model described by a `ModelProfile`.
    ///
    /// Applies the same message normalization and context budgeting as the main
    /// `chat()` path so profile-based calls cannot silently diverge.
    pub async fn chat_with_profile(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
        profile: &crate::config::ModelProfile,
    ) -> Result<ChatResponse> {
        crate::safety::killswitch::check_killswitch(None)?;
        // Profile calls (audits, swarm members) are billable LLM calls too —
        // their wall time folds into the same run latency stats.
        let call_timing =
            self.usage_ledger
                .timing_guard(&profile.model, "chat_with_profile", Instant::now());
        let messages: Vec<Message> = if !profile.supports_vision() {
            messages.iter().map(|m| m.strip_images()).collect()
        } else {
            messages
        };

        // Apply the same message normalization as the main chat path.
        let profile_takes_thinking_switch = profile
            .extra_body
            .as_ref()
            .is_some_and(|b| b.contains_key("chat_template_kwargs"));
        let suppress_disabled_thinking_msg =
            matches!(thinking, ThinkingMode::Disabled) && profile_takes_thinking_switch;
        let force_prefill_guard = self.prefill_guard_latched(&profile.endpoint, &profile.model);
        let messages = prepare_request_messages_for(
            messages,
            thinking,
            &profile.endpoint,
            &profile.model,
            force_prefill_guard,
            suppress_disabled_thinking_msg,
        );

        // Context budgeting: cap output tokens to what the profile can produce.
        let estimated_tokens = estimate_messages_tokens(&messages)
            + estimate_tool_definitions_tokens_opt(tools.as_ref());
        record_verified_image_projections(&messages, &self.verified_image_projections);
        let (raw_fit, calibrated_fit) =
            crate::token_count::measure_raw_and_calibrated_input_tokens_for_fit(
                &messages,
                tools.as_deref(),
            );
        let hard_limit = profile.context_length;
        let min_output = 512_usize;
        let out_budget = resolve_output_token_budget_for_fit(
            profile.max_tokens,
            raw_fit,
            calibrated_fit,
            hard_limit,
            min_output,
            &format!("profile '{}'", profile.model),
        )?;
        let max_tokens = out_budget.effective_max_tokens;

        let mut body = serde_json::json!({
            "model": profile.model,
            "messages": messages,
            "temperature": profile.temperature,
            "max_tokens": max_tokens,
            "stream": false,
        });

        // Resolve native FC for this profile: an explicit profile setting
        // wins, otherwise inherit the parent client's
        // `agent.native_function_calling`. Previously this path was
        // hard-coded to `false`, which silently disabled native FC for
        // any swarm code that routed through a `ModelProfile` even when
        // the parent agent had it enabled. See `src/api/tool_calling.rs`.
        let native_fc =
            profile.effective_native_function_calling(self.config.agent.native_function_calling);
        attach_tools_to_body(&mut body, &tools, native_fc);

        let profile_is_anthropic =
            is_anthropic_endpoint_or_model(&profile.endpoint, &profile.model);
        if let ThinkingMode::Budget(tokens) = thinking {
            if profile_is_anthropic {
                body["thinking"] = serde_json::json!({
                    "type": "enabled",
                    "budget_tokens": tokens
                });
            }
        }

        merge_extra_body(
            &mut body,
            profile.extra_body.as_ref(),
            "model profile chat request",
            Some(&profile.endpoint),
        )?;
        if matches!(thinking, ThinkingMode::StepDown(_)) {
            let _ = apply_reasoning_step_down(&mut body, &profile.model);
        } else if profile_takes_thinking_switch {
            match thinking {
                ThinkingMode::Disabled => set_enable_thinking(&mut body, false),
                ThinkingMode::Budget(tokens) if !profile_is_anthropic => {
                    set_enable_thinking(&mut body, tokens > 0);
                }
                _ => {}
            }
        }

        if !native_fc || self.tool_mode_latched(&profile.endpoint, &profile.model) {
            convert_body_to_xml(
                &mut body,
                &tools,
                profile.context_length,
                self.should_guard_assistant_prefill(&profile.endpoint, &profile.model),
                &self.verified_image_projections,
            )?;
        }
        if crate::config::is_openrouter_endpoint(&profile.endpoint) {
            body["usage"] = serde_json::json!({ "include": true });
        }
        let ChatCallResult {
            mut response,
            mut body,
            mut winning_usage,
            mut winning_coverage,
            mut winning_raw_prompt_present,
            ..
        } = self
            .send_request_with_retry(
                body.clone(),
                &profile.endpoint,
                profile.api_key.as_ref(),
                Some(profile),
            )
            .await?;
        let mut discarded_usage: Option<Usage> = None;
        if let Some(reasoning_chars) = reasoning_budget_exhausted(&response) {
            let pinned = extra_body_pins_reasoning(profile.extra_body.as_ref());
            if pinned || matches!(thinking, ThinkingMode::StepDown(_)) {
                return Err(ApiError::ReasoningBudgetExhausted {
                    reasoning_chars,
                    retry: None,
                }
                .into());
            }
            let Some(step_down) = apply_reasoning_step_down(&mut body, &profile.model) else {
                return Err(ApiError::ReasoningBudgetExhausted {
                    reasoning_chars,
                    retry: None,
                }
                .into());
            };
            let step_desc = step_down.describe();
            discarded_usage = Some(response.usage.clone());
            let retried = self
                .send_request_with_retry(
                    body,
                    &profile.endpoint,
                    profile.api_key.as_ref(),
                    Some(profile),
                )
                .await?;
            body = retried.body;
            response = retried.response;
            winning_usage = retried.winning_usage;
            winning_coverage = retried.winning_coverage;
            winning_raw_prompt_present = retried.winning_raw_prompt_present;
            if let Some(reasoning_chars) = reasoning_budget_exhausted(&response) {
                return Err(ApiError::ReasoningBudgetExhausted {
                    reasoning_chars,
                    retry: Some(format!("retried once with {step_desc}, also exhausted")),
                }
                .into());
            }
        }
        let final_effective_max_tokens = body
            .get("max_tokens")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(out_budget.effective_max_tokens);
        response.effective_max_tokens = Some(final_effective_max_tokens);
        response.max_tokens_clamped = final_effective_max_tokens < out_budget.requested_max_tokens;
        let effective_prompt_for_floor = if winning_coverage.prompt {
            winning_usage.effective_prompt_tokens_for_floor()
        } else {
            0
        };
        if winning_coverage.prompt || winning_raw_prompt_present {
            if let Some(floor) = crate::api::types::expected_prompt_floor_for(estimated_tokens) {
                if !winning_coverage.prompt || !winning_usage.verifies_prompt_floor(floor) {
                    warn!(
                        model = %response.model,
                        reported_prompt_tokens = winning_usage.prompt_tokens,
                        provider_reported_prompt = winning_coverage.prompt,
                        effective_prompt_tokens = effective_prompt_for_floor,
                        expected_prompt_floor = floor,
                        "Profile chat response failed prompt-floor verification"
                    );
                    return Err(ApiError::PromptFloorViolation {
                        effective_prompt_tokens: effective_prompt_for_floor,
                        expected_floor: floor,
                    }
                    .into());
                }
            }
        }
        if let Some(discarded) = discarded_usage {
            super::usage::add_response_usage(&mut response.usage, &discarded);
        }
        let elapsed_ms = call_timing.elapsed_ms();
        self.record_call_shape(
            winning_usage.prompt_tokens as u64,
            winning_usage.completion_tokens as u64,
            elapsed_ms,
        );
        if elapsed_ms >= self.zero_content_long_call_threshold_ms()
            && zero_content_response(&response)
        {
            return Err(ApiError::ZeroContentLongCall { elapsed_ms }.into());
        }
        if !self.has_zero_content_threshold_override()
            && response.usage.completion_tokens == 0
            && zero_content_response(&response)
        {
            return Err(ApiError::InvalidUsage(
                "provider returned HTTP 200 with usage.completion_tokens == 0, empty content, empty tool_calls, and empty reasoning_content"
                    .into(),
            )
            .into());
        }
        Ok(response)
    }
}

#[async_trait]
impl LlmClient for ApiClient {
    async fn chat(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<ChatResponse> {
        self.chat(messages, tools, thinking).await
    }

    async fn chat_stream(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<StreamingResponse> {
        self.chat_stream(messages, tools, thinking).await
    }
}

/// Blocking probe of `/v1/models` to detect which backend engine is running.
///
/// Inspects response headers (`Server`) and body content for tell-tale
/// strings from llama.cpp, SGLang, or vLLM.  Returns a lower-case label
/// like `"llama.cpp"`, `"sglang"`, `"vllm"`, or `"unknown"`.
///
/// This is a synchronous helper so it can be called from the bench-harness
/// runner (which runs inside `spawn_blocking`).
/// Detect the reasoning-budget exhaustion failure mode: `finish_reason ==
/// "length"`, empty answer content, and a non-empty reasoning trace. Returns
/// the reasoning length in chars when exhausted. Models without a reasoning
/// field can never trip this — a plain truncated answer passes through.
/// What [`apply_reasoning_step_down`] did to a request body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReasoningStepDown {
    /// Every reasoning-effort pin was lowered; `from`/`to` name the first
    /// pin's change (`from = "provider default"` when nothing was pinned and
    /// a top-level `reasoning_effort=low` was added).
    Lowered { from: String, to: String },
    /// No effort could be lowered, so thinking was switched off
    /// (`chat_template_kwargs.enable_thinking = false`).
    ThinkingDisabled,
}

impl ReasoningStepDown {
    /// Human-readable description for warnings, events and error messages.
    pub fn describe(&self) -> String {
        match self {
            Self::Lowered { from, to } if from == "provider default" => {
                format!("reasoning_effort={to} ({from} -> {to})")
            }
            Self::Lowered { from, to } => format!("reasoning_effort {from} -> {to}"),
            Self::ThinkingDisabled => {
                "thinking disabled (enable_thinking=false; no reasoning effort left to lower)"
                    .to_string()
            }
        }
    }
}

/// One level below `effort`, or `None` when it is already the lowest level
/// (or unrecognized). Qwen chat templates refuse `high` on every serving
/// stack (see config validation), so for Qwen models `xhigh` steps to
/// `medium`.
fn lower_reasoning_effort(effort: &str, is_qwen: bool) -> Option<&'static str> {
    match effort.trim().to_ascii_lowercase().as_str() {
        "xhigh" | "max" => Some(if is_qwen { "medium" } else { "high" }),
        "high" => Some("medium"),
        "medium" => Some("low"),
        _ => None,
    }
}

/// Step a chat request body's reasoning down one level for the main turn's
/// single reasoning-budget recovery retry. Never touches `max_tokens`.
///
/// 1. Lower every effort pin present — top-level `reasoning_effort`,
///    `chat_template_kwargs.reasoning_effort`, OpenRouter `reasoning.effort`.
/// 2. No lowerable pin but a `chat_template_kwargs` map (vLLM/SGLang
///    thinking models): set `enable_thinking = false`.
/// 3. Nothing reasoning-related pinned at all: add top-level
///    `reasoning_effort = "low"` — the same request the non-streaming
///    client's own recovery sends for unpinned configs.
///
/// A model whose built-in profile measured `reasoning_effort` as ignored
/// (`reasoning_effort_honored = false`, e.g. qwen38) skips step 1: with a
/// `chat_template_kwargs` map, thinking is switched off directly.
///
/// Returns `None` when nothing can be lowered or disabled (e.g. every pin is
/// already `low` on an endpoint with no thinking toggle): retrying the
/// identical request would only burn the budget again.
pub fn apply_reasoning_step_down(
    body: &mut serde_json::Value,
    model: &str,
) -> Option<ReasoningStepDown> {
    let is_qwen = model.to_ascii_lowercase().contains("qwen");
    let obj = body.as_object_mut()?;
    // A model whose profile measured `reasoning_effort` as ignored: lowering
    // an effort pin changes nothing, so a template thinking toggle is
    // switched off straight away (effort pins are left as they were).
    let effort_honored =
        crate::config::match_profile(model).is_none_or(|p| p.reasoning_effort_honored);
    if !effort_honored {
        if let Some(serde_json::Value::Object(kwargs)) = obj.get_mut("chat_template_kwargs") {
            if kwargs.get("enable_thinking") != Some(&serde_json::Value::Bool(false)) {
                kwargs.insert("enable_thinking".into(), serde_json::Value::Bool(false));
                return Some(ReasoningStepDown::ThinkingDisabled);
            }
            return None;
        }
    }
    let mut first: Option<ReasoningStepDown> = None;
    let mut any_pin = false;
    let note = |from: &str, to: &str, first: &mut Option<ReasoningStepDown>| {
        if first.is_none() {
            *first = Some(ReasoningStepDown::Lowered {
                from: from.to_string(),
                to: to.to_string(),
            });
        }
    };

    if let Some(current) = obj.get("reasoning_effort").and_then(|v| v.as_str()) {
        any_pin = true;
        if let Some(lower) = lower_reasoning_effort(current, is_qwen) {
            let from = current.to_string();
            obj.insert("reasoning_effort".into(), serde_json::json!(lower));
            note(&from, lower, &mut first);
        }
    }
    if let Some(serde_json::Value::Object(kwargs)) = obj.get_mut("chat_template_kwargs") {
        if kwargs.contains_key("enable_thinking") {
            any_pin = true;
        }
        if let Some(current) = kwargs.get("reasoning_effort").and_then(|v| v.as_str()) {
            any_pin = true;
            if let Some(lower) = lower_reasoning_effort(current, is_qwen) {
                let from = current.to_string();
                kwargs.insert("reasoning_effort".into(), serde_json::json!(lower));
                note(&from, lower, &mut first);
            }
        }
    }
    if let Some(serde_json::Value::Object(reasoning)) = obj.get_mut("reasoning") {
        any_pin = true;
        if let Some(current) = reasoning.get("effort").and_then(|v| v.as_str()) {
            if let Some(lower) = lower_reasoning_effort(current, is_qwen) {
                let from = current.to_string();
                reasoning.insert("effort".into(), serde_json::json!(lower));
                note(&from, lower, &mut first);
            }
        }
    }
    if first.is_some() {
        return first;
    }
    if let Some(serde_json::Value::Object(kwargs)) = obj.get_mut("chat_template_kwargs") {
        if kwargs.get("enable_thinking") != Some(&serde_json::Value::Bool(false)) {
            kwargs.insert("enable_thinking".into(), serde_json::Value::Bool(false));
            return Some(ReasoningStepDown::ThinkingDisabled);
        }
        return None;
    }
    if !any_pin && !obj.contains_key("thinking") {
        obj.insert("reasoning_effort".into(), serde_json::json!("low"));
        return Some(ReasoningStepDown::Lowered {
            from: "provider default".to_string(),
            to: "low".to_string(),
        });
    }
    None
}

fn reasoning_budget_exhausted(resp: &ChatResponse) -> Option<usize> {
    let choice = resp.choices.first()?;
    if choice.finish_reason.as_deref() != Some("length") {
        return None;
    }
    if choice
        .message
        .tool_calls
        .as_ref()
        .is_some_and(|tc| !tc.is_empty())
    {
        return None;
    }
    if !choice.message.content.text_all().trim().is_empty() {
        return None;
    }
    let reasoning = choice
        .reasoning_content
        .as_deref()
        .or(choice.message.reasoning_content.as_deref())
        .map(str::trim)
        .filter(|r| !r.is_empty())?;
    Some(reasoning.len())
}

/// Extract a provider cooldown / retry-after window (in seconds, unclamped)
/// from an error body or message.
pub(crate) fn parse_retry_after_secs_unclamped(body: &str) -> Option<u64> {
    use std::sync::LazyLock;
    static COOLDOWN_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r#"(?i)(?:held\s+for\s*(\d+)\s*(?:s(?:ec(?:ond)?s?)?\b|cooldown\b)|for\s*(\d+)\s*(?:s(?:ec(?:ond)?s?)?\s+)?cooldown\b|(?:retry\s+after|retry\s+in|wait(?:\s+for)?)\s*(\d+)\s*(?:s(?:ec(?:ond)?s?)?\b|cooldown\b)|"retry_after"\s*:\s*(\d+)\b)"#,
        )
        .expect("cooldown regex must compile")
    });
    COOLDOWN_RE
        .captures(body)
        .and_then(|cap| {
            cap.get(1)
                .or_else(|| cap.get(2))
                .or_else(|| cap.get(3))
                .or_else(|| cap.get(4))
        })
        .and_then(|m| m.as_str().parse::<u64>().ok())
        .filter(|&secs| secs > 0)
}

/// Extract a provider cooldown / retry-after window (in seconds) from an error
/// body or message (e.g. `"Queue purged by operator; admission held for 115s cooldown."`,
/// `"retry after 30s"`, `"retry_after": 15`), clamped to 300s.
#[allow(dead_code)]
pub(crate) fn parse_retry_after_from_body(body: &str) -> Option<u64> {
    parse_retry_after_secs_unclamped(body).map(|secs| secs.min(300))
}

/// Whether a failure should count toward opening the circuit breaker.
///
/// Only transient conditions — network errors, timeouts, and retryable
/// 5xx/429 statuses — indicate a sick backend. Permanent typed errors (401
/// auth, 400 bad request, context overflow, parse failures, …) must surface
/// their own remediation message instead of tripping the breaker and being
/// masked as "API unavailable".
fn counts_toward_circuit_breaker(err: &anyhow::Error) -> bool {
    match err.chain().find_map(crate::errors::as_api_error) {
        Some(ApiError::Network(_))
        | Some(ApiError::Timeout)
        | Some(ApiError::RateLimit { .. })
        | Some(ApiError::GatewayTimeout { .. }) => true,
        Some(ApiError::HttpStatus { status, .. }) => *status == 429 || (500..600).contains(status),
        Some(_) => false,
        // Untyped errors (e.g. reqwest body-read failures) keep the previous
        // behavior and count — except the budget stops (run wall-clock, usage,
        // per-call time cap), which are deliberate halts, not a sick backend.
        None => !err.chain().any(|c| {
            c.downcast_ref::<WallClockBudgetExceeded>().is_some()
                || c.downcast_ref::<UsageBudgetExceeded>().is_some()
                || c.downcast_ref::<CallTimeBudgetExceeded>().is_some()
                || c.downcast_ref::<SideCallTimeout>().is_some()
                || c.downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
                    .is_some()
        }),
    }
}

pub fn detect_backend(endpoint: &str) -> Result<String> {
    let trimmed = endpoint.trim();
    if crate::config::endpoint_has_userinfo(trimmed) {
        anyhow::bail!("Refusing to probe endpoint with embedded userinfo");
    }
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(trimmed)?;
    let mut parsed = url::Url::parse(trimmed).context("Invalid endpoint URL")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        anyhow::bail!("Endpoint URL must use http:// or https://");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        anyhow::bail!("Refusing to probe endpoint with embedded userinfo");
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    let base_path = parsed.path().trim_end_matches('/').to_string();
    parsed.set_path(&format!("{base_path}/models"));
    let url = parsed.to_string();

    let mut builder = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10));
    if parsed.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if crate::config::is_local_endpoint(parsed.as_str()) {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .context("Failed to build blocking HTTP client")?;

    let response = client.get(&url).send().map_err(|e| {
        anyhow::anyhow!(
            "Failed to query /v1/models: {}",
            ApiClient::sanitize_reqwest_error(&e, &[&url, endpoint])
        )
    })?;

    // Header hints
    if let Some(server) = response.headers().get("server") {
        if let Ok(s) = server.to_str() {
            let lower = s.to_lowercase();
            if lower.contains("llama") {
                return Ok("llama.cpp".into());
            }
            if lower.contains("sglang") {
                return Ok("sglang".into());
            }
            if lower.contains("vllm") {
                return Ok("vllm".into());
            }
        }
    }

    if !response.status().is_success() {
        return Ok("unknown".into());
    }

    // Body hints (capped at 64 KiB so a misbehaving server cannot force an unbounded read)
    let mut body_bytes = Vec::new();
    let _ = std::io::Read::read_to_end(
        &mut std::io::Read::take(response, 64 * 1024),
        &mut body_bytes,
    );
    let body = String::from_utf8_lossy(&body_bytes);
    let lower = body.to_lowercase();
    if lower.contains("llama.cpp") || lower.contains("llamacpp") {
        return Ok("llama.cpp".into());
    }
    if lower.contains("sglang") {
        return Ok("sglang".into());
    }
    if lower.contains("vllm") {
        return Ok("vllm".into());
    }

    Ok("unknown".into())
}

/// Generate a uniform random jitter value in `[0.0, 1.0)`.
///
/// The previous implementation derived the value from
/// `SystemTime::now().subsec_nanos() % 1000` and was not actually random
/// when called repeatedly in a tight loop — sequential calls landed in
/// the same nanosecond bucket, producing skewed distributions. This now
/// uses thread_rng so retry jitter is genuinely uniform.
pub(crate) fn rand_jitter() -> f64 {
    use rand::distr::{Distribution, StandardUniform};
    StandardUniform.sample(&mut rand::rng())
}

#[cfg(test)]
#[path = "../../tests/unit/api/client/client_test.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/api/client/review_regressions.rs"]
pub(crate) mod review_regressions;

#[cfg(test)]
#[path = "../../tests/unit/api/client/call_governor.rs"]
pub(crate) mod call_governor;

#[cfg(test)]
mod offline_egress_tests {
    use super::*;
    use crate::api::types::Message;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn api_client_blocks_non_loopback_egress_in_offline_mode_and_allows_loopback() {
        let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_OFFLINE"]);
        std::env::remove_var("SELFWARE_OFFLINE");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let mut remote_cfg = crate::test_support::mock_agent_config("https://api.openai.com/v1");
        remote_cfg.api_key = Some(crate::config::RedactedString::new("sk-test-dummy"));
        let remote_client = ApiClient::new(&remote_cfg).unwrap();

        let chat_err = remote_client
            .chat(vec![Message::user("ping")], None, ThinkingMode::Disabled)
            .await
            .expect_err("offline latch must block non-loopback ApiClient::chat");
        assert!(
            chat_err.to_string().contains("offline_egress_blocked"),
            "expected offline_egress_blocked, got: {chat_err}"
        );
        assert!(chat_err
            .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
            .is_some());

        let comp_err = remote_client
            .completion("fn main() {", Some(16), None)
            .await
            .expect_err("offline latch must block non-loopback ApiClient::completion");
        assert!(comp_err.to_string().contains("offline_egress_blocked"));

        let detect_err = detect_backend("https://api.openai.com/v1")
            .expect_err("offline latch must block non-loopback detect_backend");
        assert!(detect_err.to_string().contains("offline_egress_blocked"));

        // Positive control: local loopback http://127.0.0.1:<port>/v1 succeeds in offline mode.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let body = r#"{"id":"cmpl-1","object":"chat.completion","created":1,"model":"mock-model","choices":[{"index":0,"message":{"role":"assistant","content":"pong"},"finish_reason":"stop"}],"usage":{"prompt_tokens":4,"completion_tokens":2,"total_tokens":6}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let local_cfg =
            crate::test_support::mock_agent_config(&format!("http://127.0.0.1:{port}/v1"));
        let local_client = ApiClient::new(&local_cfg).unwrap();
        let resp = local_client
            .chat(vec![Message::user("ping")], None, ThinkingMode::Disabled)
            .await
            .expect("127.0.0.1 loopback server must remain permitted in offline mode");
        assert_eq!(resp.choices[0].message.content.text(), "pong");
        srv.await.unwrap();
    }

    #[test]
    fn main_and_side_stream_send_opts_enforce_hard_default_response_byte_limit() {
        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9999/v1");
        let client = ApiClient::new(&cfg).expect("build test ApiClient");
        let main_opts = client.main_stream_send_opts();
        assert_eq!(
            main_opts.response_byte_limit,
            super::super::streaming::DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT
        );
        assert_eq!(main_opts.response_byte_limit, 64 * 1024 * 1024);

        let side_default = SideCall::new("audit");
        assert_eq!(
            side_default.response_byte_limit,
            Some(super::super::streaming::DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT)
        );
    }

    #[tokio::test]
    async fn read_response_text_bounded_rejects_oversized_body_fail_closed() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let payload = "x".repeat(256);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:X}\r\n{}\r\n0\r\n\r\n",
                    payload.len(),
                    payload
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        let response = reqwest::get(format!("http://{addr}")).await.unwrap();
        let err = ApiClient::read_response_text_bounded(response, 128, &[])
            .await
            .expect_err("oversized chunked body must fail closed");
        assert!(
            matches!(
                &err,
                ApiError::Parse(msg)
                    if msg == "provider response exceeded the 128-byte response limit"
            ),
            "unexpected error: {err:?}"
        );
        srv.await.unwrap();
    }

    #[test]
    fn api_client_set_budget_limits_and_new_reject_zero_caps_and_accept_none() {
        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9999/v1");
        let mut client = ApiClient::new(&cfg).expect("omitted optional caps (None) mean uncapped");
        assert_eq!(client.config().agent.max_budget_tokens, None);
        assert_eq!(client.config().agent.max_wall_secs, None);
        assert_eq!(client.config().agent.max_cost_usd, None);
        assert_eq!(client.config().agent.max_call_secs, None);
        assert!(client.run_wall_deadline().is_none());
        assert!(client.budget_stop().is_none());

        for mutate in [
            |c: &mut crate::config::Config| c.agent.max_budget_tokens = Some(0),
            |c: &mut crate::config::Config| c.agent.max_wall_secs = Some(0),
            |c: &mut crate::config::Config| c.agent.max_cost_usd = Some(0.0),
            |c: &mut crate::config::Config| c.agent.max_call_secs = Some(0),
        ] {
            let mut bad = cfg.clone();
            mutate(&mut bad);
            let err = match ApiClient::new(&bad) {
                Ok(_) => panic!("zero optional cap must fail ApiClient::new"),
                Err(e) => e,
            };
            assert!(err
                .downcast_ref::<crate::config::BudgetValidationError>()
                .is_some());
        }

        client
            .set_budget_limits(Some(1000), Some(120), Some(2.5))
            .expect("positive caps succeed");
        assert_eq!(client.config().agent.max_budget_tokens, Some(1000));
        assert_eq!(client.config().agent.max_wall_secs, Some(120));
        assert_eq!(client.config().agent.max_cost_usd, Some(2.5));

        // Zero or overflow updates fail atomically and leave previously validated caps intact.
        for (tok, wall, cost) in [
            (Some(0), Some(120), Some(2.5)),
            (Some(500), Some(0), Some(2.5)),
            (Some(500), Some(120), Some(-0.0)),
            (Some(500), Some(u64::MAX), Some(-1.0)),
        ] {
            let err = client
                .set_budget_limits(tok, wall, cost)
                .expect_err("zero/invalid cap must fail set_budget_limits");
            assert!(err
                .downcast_ref::<crate::config::BudgetValidationError>()
                .is_some());
            assert_eq!(client.config().agent.max_budget_tokens, Some(1000));
            assert_eq!(client.config().agent.max_wall_secs, Some(120));
            assert_eq!(client.config().agent.max_cost_usd, Some(2.5));
        }

        // Clearing caps back to `None` (uncapped) succeeds cleanly.
        client
            .set_budget_limits(None, None, None)
            .expect("None resets caps to uncapped");
        assert_eq!(client.config().agent.max_budget_tokens, None);
        assert_eq!(client.config().agent.max_wall_secs, None);
        assert_eq!(client.config().agent.max_cost_usd, None);

        // Required strictly positive fields (`token_budget = 0`, `step_timeout_secs = 0`) fail closed.
        let mut bad_token_budget = cfg.clone();
        bad_token_budget.agent.token_budget = 0;
        assert_eq!(
            ApiClient::new(&bad_token_budget)
                .err()
                .unwrap()
                .downcast_ref::<crate::config::BudgetValidationError>()
                .unwrap()
                .field,
            "agent.token_budget"
        );

        let mut bad_step_timeout = cfg;
        bad_step_timeout.agent.step_timeout_secs = 0;
        assert_eq!(
            ApiClient::new(&bad_step_timeout)
                .err()
                .unwrap()
                .downcast_ref::<crate::config::BudgetValidationError>()
                .unwrap()
                .field,
            "agent.step_timeout_secs"
        );
    }

    #[tokio::test]
    async fn zero_completion_tokens_empty_http_200_stop_is_rejected_as_runtime_error() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            for body in [
                r#"{"id":"c-0","object":"chat.completion","created":0,"model":"mock","choices":[{"index":0,"message":{"role":"assistant","content":""},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":0,"total_tokens":12}}"#,
                r#"{"id":"c-1","object":"chat.completion","created":0,"model":"mock","choices":[{"index":0,"message":{"role":"assistant","content":"391"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":0,"total_tokens":12}}"#,
            ] {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let http = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(http.as_bytes()).await;
                }
            }
        });

        let mut cfg = crate::test_support::mock_agent_config(&format!("http://{addr}/v1"));
        cfg.retry.max_retries = 0;
        let client = ApiClient::new(&cfg).expect("build ApiClient");

        // 1. Deceptive HTTP 200 `"stop"` with `completion_tokens == 0`, empty `content`,
        //    empty `tool_calls`, and empty `reasoning_content` MUST fail closed.
        let err = client
            .chat(
                vec![Message::user("What is 17 * 23?")],
                None,
                ThinkingMode::Disabled,
            )
            .await
            .expect_err("zero-token empty HTTP 200 stop must fail");
        assert!(
            matches!(
                err.downcast_ref::<ApiError>(),
                Some(ApiError::InvalidUsage(msg)) if msg.contains("usage.completion_tokens == 0")
            ),
            "expected ApiError::InvalidUsage for zero-token empty completion, got: {err:#}"
        );

        // 2. Non-empty content (`"391"`) succeeds even when a provider omits/zeros completion usage.
        let ok_resp = client
            .chat(
                vec![Message::user("What is 17 * 23?")],
                None,
                ThinkingMode::Disabled,
            )
            .await
            .expect("non-empty content response succeeds");
        assert_eq!(ok_resp.choices[0].message.content.text_all(), "391");

        srv.await.unwrap();
    }
}
