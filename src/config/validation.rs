use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use anyhow::{bail, Result};

use super::api_key::{endpoint_has_userinfo, is_local_endpoint, redact_endpoint};
use super::Config;

static SGLANG_CAPABILITY_CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();

fn sglang_cache() -> &'static Mutex<HashMap<String, bool>> {
    SGLANG_CAPABILITY_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Query the capability cache for an endpoint.
pub fn get_sglang_capability(endpoint: &str) -> Option<bool> {
    let base = normalize_endpoint_base(endpoint);
    sglang_cache().lock().ok()?.get(&base).copied()
}

/// Explicitly cache the SGLang capability for an endpoint.
pub fn set_sglang_capability(endpoint: &str, is_sglang: bool) {
    let base = normalize_endpoint_base(endpoint);
    if let Ok(mut cache) = sglang_cache().lock() {
        cache.insert(base, is_sglang);
    }
}

/// Clear the capability cache for testing or runtime reset.
pub fn clear_sglang_capability_cache() {
    if let Ok(mut cache) = sglang_cache().lock() {
        cache.clear();
    }
}

/// Normalize an endpoint URL to its base host/root path (stripping /v1 and trailing slashes).
pub fn normalize_endpoint_base(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    trimmed.strip_suffix("/v1").unwrap_or(trimmed).to_string()
}

impl Config {
    /// Validate configuration values, returning an error for truly invalid
    /// settings and logging warnings for suspicious-but-non-fatal ones.
    pub fn validate(&self) -> Result<()> {
        // --- Endpoint URL validation ---
        // Must start with http:// or https:// and contain a host component.
        if self.endpoint.is_empty() {
            bail!("Config error: endpoint must not be empty");
        }
        if !self.endpoint.starts_with("http://") && !self.endpoint.starts_with("https://") {
            bail!(
                "Config error: endpoint must start with http:// or https://, got: {}",
                redact_endpoint(&self.endpoint)
            );
        }
        // Quick structural check: after the scheme there should be a host
        let after_scheme = if self.endpoint.starts_with("https://") {
            &self.endpoint[8..]
        } else {
            &self.endpoint[7..]
        };
        if after_scheme.is_empty() || after_scheme.starts_with('/') {
            bail!(
                "Config error: endpoint URL has no host: {}",
                redact_endpoint(&self.endpoint)
            );
        }
        // Warn if the endpoint uses plain HTTP to a remote host (unencrypted).
        // Local HTTP is fine — most local LLMs (ollama, vllm, sglang, llama.cpp) serve HTTP.
        if self.endpoint.starts_with("http://") && !is_local_endpoint(&self.endpoint) {
            eprintln!(
                "WARNING: endpoint '{}' uses plain HTTP to a remote host. API keys and data \
                 will be transmitted unencrypted. Consider using https:// instead.",
                redact_endpoint(&self.endpoint)
            );
        }

        // --- Model name ---
        if self.model.trim().is_empty() {
            bail!("Config error: model name must not be empty");
        }

        // --- Token limits ---
        if self.max_tokens == 0 {
            return Err(anyhow::Error::new(super::BudgetValidationError::new(
                "max_tokens",
                "max_tokens must be greater than 0",
            )));
        }
        if self.context_length == 0 {
            return Err(anyhow::Error::new(super::BudgetValidationError::new(
                "context_length",
                "context_length must be greater than 0",
            )));
        }
        const MAX_TOKEN_LIMIT: usize = 10_000_000;
        if self.max_tokens > MAX_TOKEN_LIMIT {
            bail!(
                "Config error: max_tokens ({}) exceeds maximum allowed ({})",
                self.max_tokens,
                MAX_TOKEN_LIMIT
            );
        }

        // --- Temperature ---
        if self.temperature < 0.0 {
            bail!(
                "Config error: temperature must be non-negative, got: {}",
                self.temperature
            );
        }
        if self.temperature > 10.0 {
            eprintln!(
                "Config warning: temperature {} is unusually high (typical range 0.0-2.0)",
                self.temperature
            );
        }

        // --- Agent config ---
        if self.agent.max_iterations == 0 {
            return Err(anyhow::Error::new(super::BudgetValidationError::new(
                "agent.max_iterations",
                "agent.max_iterations must be greater than 0",
            )));
        }
        if self.agent.step_timeout_secs == 0 {
            return Err(anyhow::Error::new(super::BudgetValidationError::new(
                "agent.step_timeout_secs",
                "agent.step_timeout_secs must be greater than 0",
            )));
        }
        if self.agent.token_budget == 0 {
            return Err(anyhow::Error::new(super::BudgetValidationError::new(
                "agent.token_budget",
                "agent.token_budget must be greater than 0",
            )));
        }
        if self.agent.max_budget_tokens == Some(0) {
            return Err(anyhow::Error::new(super::BudgetValidationError::new(
                "agent.max_budget_tokens",
                "agent.max_budget_tokens must be greater than 0 when set",
            )));
        }
        if self.agent.token_budget > MAX_TOKEN_LIMIT {
            bail!(
                "Config error: agent.token_budget ({}) exceeds maximum allowed ({})",
                self.agent.token_budget,
                MAX_TOKEN_LIMIT
            );
        }
        // Validate token_safety_margin doesn't exceed token_budget
        if self.agent.token_safety_margin >= self.agent.token_budget {
            bail!(
                "Config error: agent.token_safety_margin ({}) must be less than agent.token_budget ({})",
                self.agent.token_safety_margin,
                self.agent.token_budget
            );
        }
        // A run-level USD cost cap, when set, must be a positive finite amount —
        // a NaN/infinite/zero/negative cap would silently disable enforcement or
        // abort immediately.
        if let Some(max_cost) = self.agent.max_cost_usd {
            if !max_cost.is_finite() {
                return Err(anyhow::Error::new(super::BudgetValidationError::new(
                    "agent.max_cost_usd",
                    format!("agent.max_cost_usd must be a finite number, got: {max_cost}"),
                )));
            }
            if max_cost <= 0.0 {
                return Err(anyhow::Error::new(super::BudgetValidationError::new(
                    "agent.max_cost_usd",
                    format!("agent.max_cost_usd must be greater than 0 when set, got: {max_cost}"),
                )));
            }
        }

        // --- Retry settings: base_delay_ms should not exceed max_delay_ms ---
        if self.retry.base_delay_ms > self.retry.max_delay_ms {
            bail!(
                "Config error: retry.base_delay_ms ({}) must not exceed retry.max_delay_ms ({})",
                self.retry.base_delay_ms,
                self.retry.max_delay_ms
            );
        }

        // --- Sentinel values that crash or disable the API client ---
        // u64::MAX panics on `Instant + Duration` at the first billable
        // request; anything past 30 days is a misconfiguration, not a budget.
        const MAX_WALL_SECS_LIMIT: u64 = 30 * 24 * 60 * 60;
        if let Some(max_wall) = self.agent.max_wall_secs {
            if max_wall == 0 {
                return Err(anyhow::Error::new(super::BudgetValidationError::new(
                    "agent.max_wall_secs",
                    "agent.max_wall_secs must be greater than 0 when set",
                )));
            }
            if max_wall > MAX_WALL_SECS_LIMIT {
                bail!(
                    "Config error: agent.max_wall_secs ({}) exceeds maximum allowed ({} = 30 days)",
                    max_wall,
                    MAX_WALL_SECS_LIMIT
                );
            }
        }
        // A zero stall timeout times out every stream on the first chunk
        // wait — every streamed request fails and the retry loop re-bills it.
        if let Some(stall) = self.agent.stream_stall_timeout_secs {
            if stall == 0 {
                return Err(anyhow::Error::new(super::BudgetValidationError::new(
                    "agent.stream_stall_timeout_secs",
                    "agent.stream_stall_timeout_secs must be greater than 0 when set \
                     (0 would time out every stream immediately)",
                )));
            }
        }
        // u32::MAX overflows `max_retries + 1` (debug panic; release wraps to
        // zero attempts). Past 100 the exponential backoff is meaningless.
        const MAX_RETRIES_LIMIT: u32 = 100;
        if self.retry.max_retries > MAX_RETRIES_LIMIT {
            bail!(
                "Config error: retry.max_retries ({}) exceeds maximum allowed ({})",
                self.retry.max_retries,
                MAX_RETRIES_LIMIT
            );
        }
        // Same overflow class through the per-profile override, which feeds
        // the same `max_retries + 1` arithmetic on both chat paths.
        for (name, profile) in &self.models {
            if let Some(retries) = profile.max_retries {
                if retries > MAX_RETRIES_LIMIT {
                    bail!(
                        "Config error: models.{}.max_retries ({}) exceeds maximum allowed ({})",
                        name,
                        retries,
                        MAX_RETRIES_LIMIT
                    );
                }
            }
        }

        // --- UI animation speed ---
        if self.ui.animation_speed <= 0.0 {
            bail!(
                "Config error: ui.animation_speed must be positive, got: {}",
                self.ui.animation_speed
            );
        }
        if self.ui.animation_speed > 100.0 {
            eprintln!(
                "Config warning: ui.animation_speed {} is unusually high",
                self.ui.animation_speed
            );
        }

        // --- Warnings for suspicious but non-fatal values ---
        if self.agent.step_timeout_secs > 3600 {
            eprintln!(
                "Config warning: agent.step_timeout_secs ({}) exceeds 1 hour",
                self.agent.step_timeout_secs
            );
        }
        if let Some(ref key) = self.api_key {
            if key.expose().is_empty() {
                eprintln!("Config warning: api_key is set but empty");
            }
        }

        // --- Continuous work recovery settings ---
        if self.continuous_work.max_recovery_attempts > 100 {
            bail!(
                "continuous_work.max_recovery_attempts must be <= 100, got: {}",
                self.continuous_work.max_recovery_attempts
            );
        }

        // --- Continuous work checkpoint settings ---
        if self.continuous_work.checkpoint_interval_tools < 1 {
            bail!(
                "checkpoint_interval_tools must be >= 1, got: {}",
                self.continuous_work.checkpoint_interval_tools
            );
        }

        // --- Concurrency limits ---
        self.concurrency.validate()?;

        // --- Phi meta-agent policy ---
        self.phi.validate()?;

        // --- Glob pattern validation ---
        // Fail fast on invalid patterns instead of deferring to runtime.
        for (label, patterns) in [
            ("allowed_paths", &self.safety.allowed_paths),
            ("denied_paths", &self.safety.denied_paths),
        ] {
            for pattern in patterns {
                if let Err(e) = glob::Pattern::new(pattern) {
                    bail!("Invalid glob in safety.{}: '{}' — {}", label, pattern, e);
                }
            }
        }

        // --- extra_body sampling parameters ---
        // Catch out-of-range sampling values here rather than letting the
        // provider reject them mid-run. top_p/top_k/min_p are probabilities.
        if let Some(extra) = &self.extra_body {
            for key in ["top_p", "min_p"] {
                if let Some(v) = extra.get(key).and_then(|v| v.as_f64()) {
                    if !(0.0..=1.0).contains(&v) {
                        bail!(
                            "Config error: extra_body.{} must be in [0.0, 1.0], got: {}",
                            key,
                            v
                        );
                    }
                }
            }
            if let Some(v) = extra.get("top_k").and_then(|v| v.as_i64()) {
                if v < 0 {
                    bail!("Config error: extra_body.top_k must be >= 0, got: {}", v);
                }
            }
        }

        // Reasoning effort validation:
        // Top-level extra_body reasoning_effort
        if let Some(extra) = &self.extra_body {
            if let Some(val_raw) = extra.get("reasoning_effort") {
                let Some(val) = val_raw.as_str() else {
                    bail!(
                        "Config error: extra_body.reasoning_effort must be a string, got: {}",
                        val_raw
                    );
                };
                let val_lower = val.to_ascii_lowercase();
                if !matches!(val_lower.as_str(), "low" | "medium" | "high" | "xhigh") {
                    bail!(
                        "Config error: extra_body.reasoning_effort must be one of 'low', 'medium', 'high', 'xhigh', got: '{}'",
                        val
                    );
                }

                // 1. Unconditional check for Qwen: 'high' is refused by the Qwen chat template on any serving stack
                if self.model.to_ascii_lowercase().contains("qwen") && val_lower == "high" {
                    bail!(
                        "Config error: extra_body.reasoning_effort cannot be 'high' for Qwen models. \
                         The Qwen chat template refuses 'high' on all serving stacks (accepted values: 'low', 'medium', or default/xhigh via chat_template_kwargs)."
                    );
                }

                // 2. Behavioral SGLang check: 'xhigh' is rejected by SGLang schema at top-level
                if val_lower == "xhigh" {
                    match check_sglang_backend(&self.endpoint) {
                        Some(true) => {
                            bail!(
                                "Config error: extra_body.reasoning_effort cannot be 'xhigh' at top-level on SGLang serving deployments. \
                                 Top-level reasoning_effort only accepts 'low' or 'medium' ('xhigh' is rejected by the endpoint schema). \
                                 For xhigh reasoning, place it under [extra_body.chat_template_kwargs.reasoning_effort] \
                                 or omit the field (default is xhigh)."
                            );
                        }
                        None => {
                            bail!(
                                "Config error: extra_body.reasoning_effort cannot be 'xhigh' at top-level for unverified endpoint '{}'. \
                                 Top-level 'xhigh' is rejected by SGLang deployments. \
                                 For xhigh reasoning, place it under [extra_body.chat_template_kwargs.reasoning_effort] \
                                 or omit the field (default is xhigh).",
                                redact_endpoint(&self.endpoint)
                            );
                        }
                        Some(false) => {}
                    }
                }
            }
        }

        // Validate model profile extra_body reasoning_effort
        for (name, profile) in &self.models {
            if let Some(extra) = &profile.extra_body {
                if let Some(val_raw) = extra.get("reasoning_effort") {
                    let Some(val) = val_raw.as_str() else {
                        bail!(
                            "Config error: models.{}.extra_body.reasoning_effort must be a string, got: {}",
                            name,
                            val_raw
                        );
                    };
                    let val_lower = val.to_ascii_lowercase();
                    if !matches!(val_lower.as_str(), "low" | "medium" | "high" | "xhigh") {
                        bail!(
                            "Config error: models.{}.extra_body.reasoning_effort must be one of 'low', 'medium', 'high', 'xhigh', got: '{}'",
                            name,
                            val
                        );
                    }

                    let is_qwen_profile = profile.model.to_ascii_lowercase().contains("qwen");
                    if is_qwen_profile && val_lower == "high" {
                        bail!(
                            "Config error: models.{}.extra_body.reasoning_effort cannot be 'high' for Qwen models. \
                             The Qwen chat template refuses 'high' on all serving stacks (accepted values: 'low', 'medium', or default/xhigh via chat_template_kwargs).",
                            name
                        );
                    }

                    if val_lower == "xhigh" {
                        match check_sglang_backend(&profile.endpoint) {
                            Some(true) => {
                                bail!(
                                    "Config error: models.{}.extra_body.reasoning_effort cannot be 'xhigh' at top-level on SGLang serving deployments. \
                                     Top-level reasoning_effort only accepts 'low' or 'medium' ('xhigh' is rejected by the endpoint schema). \
                                     For xhigh reasoning, place it under [models.{}.extra_body.chat_template_kwargs.reasoning_effort] \
                                     or omit the field (default is xhigh).",
                                    name, name
                                );
                            }
                            None => {
                                bail!(
                                    "Config error: models.{}.extra_body.reasoning_effort cannot be 'xhigh' at top-level for unverified endpoint '{}'. \
                                     Top-level 'xhigh' is rejected by SGLang deployments. \
                                     For xhigh reasoning, place it under [models.{}.extra_body.chat_template_kwargs.reasoning_effort] \
                                     or omit the field (default is xhigh).",
                                    name,
                                    redact_endpoint(&profile.endpoint),
                                    name
                                );
                            }
                            Some(false) => {}
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Bounded async discovery of backend capabilities for all endpoints
    /// where `reasoning_effort == "xhigh"`.
    pub async fn discover_sglang_capabilities(&self) {
        let mut endpoints_to_probe = Vec::new();

        if let Some(extra) = &self.extra_body {
            if let Some(val) = extra.get("reasoning_effort").and_then(|v| v.as_str()) {
                if val.eq_ignore_ascii_case("xhigh") {
                    endpoints_to_probe.push(&self.endpoint);
                }
            }
        }

        for profile in self.models.values() {
            if let Some(extra) = &profile.extra_body {
                if let Some(val) = extra.get("reasoning_effort").and_then(|v| v.as_str()) {
                    if val.eq_ignore_ascii_case("xhigh") {
                        endpoints_to_probe.push(&profile.endpoint);
                    }
                }
            }
        }

        endpoints_to_probe.sort();
        endpoints_to_probe.dedup();

        for ep in endpoints_to_probe {
            probe_sglang_backend_async(ep).await;
        }
    }

    /// Async validation step: runs bounded capability discovery before validating invariants.
    pub async fn validate_async(&self) -> Result<()> {
        self.discover_sglang_capabilities().await;
        self.validate()
    }
}

/// Validates whether the response body from /get_server_info corresponds to an SGLang deployment.
/// Requires backend-specific evidence (e.g. `sglang_version`, `tool_call_parser`, `reasoning_parser`,
/// or explicit mention of `sglang` in the payload) to prevent misclassifying generic servers or models.
pub fn is_sglang_server_info_body(body: &str) -> bool {
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(obj) = json.as_object() {
            // 1. SGLang-specific fields
            if obj.contains_key("sglang_version")
                || obj.contains_key("tool_call_parser")
                || obj.contains_key("reasoning_parser")
            {
                return true;
            }

            // 2. Version string explicitly mentioning sglang
            if let Some(ver) = obj.get("version").and_then(|v| v.as_str()) {
                if ver.to_ascii_lowercase().contains("sglang") {
                    return true;
                }
            }

            // 3. Any key or string value explicitly mentioning sglang
            let lower_body = body.to_ascii_lowercase();
            if lower_body.contains("sglang") {
                return true;
            }
        }
    }
    false
}

fn build_sglang_probe_url(endpoint: &str) -> Option<url::Url> {
    let trimmed = endpoint.trim();
    if endpoint_has_userinfo(trimmed) {
        return None;
    }
    let mut parsed = url::Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    let path = parsed.path().trim_end_matches('/');
    let base_path = path.strip_suffix("/v1").unwrap_or(path).to_string();
    parsed.set_path(&format!("{base_path}/get_server_info"));
    Some(parsed)
}

/// Bounded async discovery for SGLang backend via `/get_server_info`.
/// Probes both HTTP and HTTPS, validates the response body, and caches the result.
/// Transient failures (timeouts, connection errors, server errors, auth failures)
/// preserve an unknown state and are NOT cached as negative results.
pub async fn probe_sglang_backend_async(endpoint: &str) -> bool {
    let trimmed = endpoint.trim();
    if endpoint_has_userinfo(trimmed) {
        return false;
    }
    let base = normalize_endpoint_base(trimmed);

    // 1. Check cache
    if let Some(cached) = get_sglang_capability(&base) {
        return cached;
    }

    // 2. Fast hostname heuristic
    if is_sglang_serving_deployment(&base) {
        set_sglang_capability(&base, true);
        return true;
    }

    // 3. Bounded HTTP probe (strictly skipped on non-loopback hosts in offline mode)
    let Some(parsed_url) = build_sglang_probe_url(trimmed) else {
        return false;
    };
    if crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(parsed_url.as_str())
        .is_err()
    {
        return false;
    }
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_millis(500))
        .connect_timeout(std::time::Duration::from_millis(300));
    if parsed_url.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if is_local_endpoint(parsed_url.as_str()) {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(_) => return false,
    };

    match client.get(parsed_url.as_str()).send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                if let Ok(body) = resp.text().await {
                    let is_sg = is_sglang_server_info_body(&body);
                    set_sglang_capability(&base, is_sg);
                    is_sg
                } else {
                    // Failed to read body - transient error, do not cache
                    false
                }
            } else if status.as_u16() == 404 {
                // Route does not exist on this server - conclusive non-SGLang
                set_sglang_capability(&base, false);
                false
            } else {
                // Transient status (401/403 auth, 408 timeout, 5xx server error) - do not cache
                false
            }
        }
        Err(_) => {
            // Connection refused, timeout, DNS resolution error - transient failure, do not cache
            false
        }
    }
}

fn probe_sglang_backend_blocking_direct(base: &str) -> (bool, bool) {
    let Some(parsed_url) = build_sglang_probe_url(base) else {
        return (false, false);
    };
    if crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(parsed_url.as_str())
        .is_err()
    {
        return (false, false);
    }
    let mut builder = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_millis(500))
        .connect_timeout(std::time::Duration::from_millis(300));
    if parsed_url.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if is_local_endpoint(parsed_url.as_str()) {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(_) => return (false, false),
    };

    match client.get(parsed_url.as_str()).send() {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                if let Ok(body) = resp.text() {
                    let is_sg = is_sglang_server_info_body(&body);
                    (is_sg, true)
                } else {
                    (false, false)
                }
            } else if status.as_u16() == 404 {
                (false, true)
            } else {
                (false, false)
            }
        }
        Err(_) => (false, false),
    }
}

/// Tri-state detection of whether an endpoint is an SGLang deployment:
/// - `Some(true)`: confirmed SGLang (via server info body or known deployment heuristic)
/// - `Some(false)`: confirmed non-SGLang (e.g. 404 on /get_server_info)
/// - `None`: unknown / unprobed / transient failure / cold cache inside Tokio runtime
pub fn check_sglang_backend(endpoint: &str) -> Option<bool> {
    let trimmed = endpoint.trim();
    if endpoint_has_userinfo(trimmed) {
        return None;
    }
    let base = normalize_endpoint_base(trimmed);

    // 1. Cached capability
    if let Some(cached) = get_sglang_capability(&base) {
        return Some(cached);
    }

    // 2. Fast hostname / known deployment heuristic
    if is_sglang_serving_deployment(&base) {
        set_sglang_capability(&base, true);
        return Some(true);
    }
    if is_known_non_sglang_endpoint(&base) {
        set_sglang_capability(&base, false);
        return Some(false);
    }

    // 3. Do not block inside an async Tokio runtime.
    // In async contexts, capability discovery is performed non-blockingly via `validate_async`.
    if tokio::runtime::Handle::try_current().is_ok() {
        return None;
    }

    // 4. Synchronous probe outside of Tokio runtime
    let (is_sg, is_conclusive) = probe_sglang_backend_blocking_direct(&base);
    if is_conclusive {
        set_sglang_capability(&base, is_sg);
        Some(is_sg)
    } else {
        None
    }
}

/// Convenience boolean helper for SGLang detection.
/// Evaluates `check_sglang_backend(endpoint)` and defaults unknown or inconclusive states (`None`) to `false`.
/// Note: Hostname/port deployment heuristics are evaluated upfront in `check_sglang_backend`;
/// when probing is unavailable or inconclusive without matching heuristics, this helper conservatively returns false.
pub fn is_sglang_backend(endpoint: &str) -> bool {
    check_sglang_backend(endpoint).unwrap_or(false)
}

/// Returns true if the endpoint domain corresponds to a well-known public cloud provider
/// (e.g. OpenRouter, OpenAI, Anthropic, Gemini, Groq, Mistral, Together, DeepSeek)
/// that does not run an SGLang serving stack. Uses strict URL parsing to prevent
/// lookalike hostname spoofing (e.g. `openrouter.ai.evil.com`).
pub fn is_known_non_sglang_endpoint(endpoint: &str) -> bool {
    let Ok(url) = url::Url::parse(endpoint) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    const EXACT_DOMAINS: &[&str] = &[
        "openrouter.ai",
        "openai.com",
        "anthropic.com",
        "generativelanguage.googleapis.com",
        "groq.com",
        "mistral.ai",
        "together.xyz",
        "deepseek.com",
    ];
    EXACT_DOMAINS
        .iter()
        .any(|&domain| host == domain || host.ends_with(&format!(".{domain}")))
}

/// Returns true if the endpoint URL indicates an SGLang serving deployment
/// where OpenAI schema enforcement and SGLang chat templates diverge on top-level `reasoning_effort`.
/// Uses strict URL parsing to prevent hostname spoofing.
pub fn is_sglang_serving_deployment(endpoint: &str) -> bool {
    if let Ok(url) = url::Url::parse(endpoint) {
        if let Some(host) = url.host_str() {
            let host_lower = host.to_ascii_lowercase();
            if host_lower == "selfware.design"
                || host_lower.ends_with(".selfware.design")
                || host_lower.split(['.', '-']).any(|part| part == "sglang")
            {
                return true;
            }
        }
        if url.port() == Some(30000) {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "../../tests/unit/config/validation/validation_test.rs"]
mod tests;

#[cfg(test)]
mod security_hardening_tests {
    use super::*;

    #[test]
    fn validate_redacts_endpoint_credentials_and_query_in_errors() {
        let cfg = Config {
            endpoint: "ftp://alice:supersecret@example.com/v1?api_key=leakme".to_string(),
            ..Default::default()
        };
        let err = cfg
            .validate()
            .expect_err("non-http scheme must fail validation")
            .to_string();
        assert!(!err.contains("supersecret"), "password leaked: {err}");
        assert!(!err.contains("leakme"), "query leaked: {err}");

        let no_host = Config {
            endpoint: "http:///v1?api_key=leakme2".to_string(),
            ..Default::default()
        };
        let err = no_host
            .validate()
            .expect_err("missing host must fail validation")
            .to_string();
        assert!(!err.contains("leakme2"), "query leaked: {err}");
    }

    #[test]
    fn build_sglang_probe_url_rejects_userinfo_and_strips_query_fragment() {
        assert!(build_sglang_probe_url("http://user:pass@127.0.0.1:30000/v1").is_none());
        assert!(build_sglang_probe_url("  https://user@example.com/v1 ").is_none());
        let parsed = build_sglang_probe_url("  https://example.com/v1?api_key=secret#frag  ")
            .expect("valid https url");
        assert_eq!(parsed.as_str(), "https://example.com/get_server_info");
    }

    #[tokio::test]
    async fn probe_sglang_backend_async_rejects_userinfo() {
        assert!(!probe_sglang_backend_async("http://user:pass@127.0.0.1:30000/v1").await);
    }

    #[test]
    fn zero_valued_budgets_fail_with_typed_budget_validation_error() {
        type BudgetMutator = fn(&mut Config);
        let cases: &[(&str, BudgetMutator)] = &[
            ("max_tokens", |c| c.max_tokens = 0),
            ("context_length", |c| c.context_length = 0),
            ("agent.max_iterations", |c| c.agent.max_iterations = 0),
            ("agent.step_timeout_secs", |c| c.agent.step_timeout_secs = 0),
            ("agent.token_budget", |c| c.agent.token_budget = 0),
            ("agent.max_budget_tokens", |c| {
                c.agent.max_budget_tokens = Some(0)
            }),
            ("agent.max_wall_secs", |c| c.agent.max_wall_secs = Some(0)),
            ("agent.max_cost_usd", |c| c.agent.max_cost_usd = Some(0.0)),
            ("agent.max_cost_usd", |c| c.agent.max_cost_usd = Some(-0.25)),
            ("agent.stream_stall_timeout_secs", |c| {
                c.agent.stream_stall_timeout_secs = Some(0)
            }),
        ];

        for &(expected_field, mutate) in cases {
            let mut cfg = Config::default();
            mutate(&mut cfg);
            let err = cfg
                .validate()
                .expect_err(&format!("expected `{expected_field}` zero budget to fail"));
            let typed = err
                .downcast_ref::<crate::config::BudgetValidationError>()
                .expect("zero budget validation must return typed BudgetValidationError");
            assert_eq!(typed.field, expected_field);
            assert!(err.to_string().contains("Config error:"));
        }
    }
}
