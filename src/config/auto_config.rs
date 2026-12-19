//! Auto-configuration — probes an LLM endpoint and detects backend type,
//! model capabilities, context length, tool calling support, and streaming.
//!
//! Usage via CLI:
//!   selfware auto-config --endpoint http://localhost:8000/v1 --toml
//!   selfware auto-config --endpoint <https://example.com/v1> --save
//!   selfware auto-config --endpoint \<url\> --api-key \<key\> --save

use anyhow::{Context, Result};
use serde_json::{json, Value};
use tracing::debug;

use super::{Config, RedactedString};

macro_rules! autoconfig_progress {
    () => {
        if !crate::output::is_quiet() && !crate::output::is_json_mode() {
            eprintln!();
        }
    };
    ($($arg:tt)*) => {
        if !crate::output::is_quiet() && !crate::output::is_json_mode() {
            eprintln!($($arg)*);
        }
    };
}

/// Detected backend type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendType {
    Vllm,
    Sglang,
    Ollama,
    LlamaServer,
    /// Built-in pure-Rust in-process OpenAI-compatible GGUF engine (`selfware-rust-native`).
    InProcessRust,
    OpenAI,
    Unknown,
}

impl BackendType {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Vllm => "vLLM",
            Self::Sglang => "SGLang",
            Self::Ollama => "Ollama",
            Self::LlamaServer => "llama.cpp",
            Self::InProcessRust => crate::engine::NATIVE_ENGINE_LABEL,
            Self::OpenAI => "OpenAI",
            Self::Unknown => "Unknown",
        }
    }
}

/// Model info from /models endpoint.
#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub id: String,
    pub root: String,
    pub owned_by: String,
    pub max_model_len: usize,
}

/// Typed outcome of the live function-calling probe (`CT-4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FunctionCallingSupport {
    /// Endpoint returned HTTP 200 with a non-empty `tool_calls` array.
    NativeToolCalls,
    /// Endpoint returned a valid HTTP 200 chat completion without native `tool_calls`.
    TextBasedFallback,
    /// Probe failed due to transport error, non-2xx HTTP status, invalid JSON, or SSRF block.
    ProbeFailed(String),
}

/// Results from capability detection tests.
#[derive(Debug, Clone)]
pub struct DetectionResults {
    pub backend_type: Option<BackendType>,
    pub function_calling: bool,
    pub function_calling_support: FunctionCallingSupport,
    pub streaming: bool,
    pub chat_works: bool,
    pub thinking_supported: bool,
    pub thinking_eats_tokens: bool,
}

/// Resolve an API key strictly scoped to `target_endpoint`'s origin for `auto-config` (`MD #7`):
/// - Explicit `--api-key` / `--api-key-stdin` always applies to `target_endpoint`.
/// - When `--api-key` was NOT passed, `config.api_key` is reused ONLY if `!auto_discovered`
///   AND `target_endpoint` shares the exact normalized `(scheme, host, port)` origin with
///   `config.endpoint`.
/// - Otherwise (`-e <other-host>` or local port-scan auto-discovery), credentials are resolved
///   strictly for `target_endpoint`'s own origin (host-exact env var or keyring entry when
///   `check_keyring && !auto_discovered`), NEVER forwarding `config.api_key` or global env keys
///   belonging to another origin!
pub fn resolve_autoconfig_api_key_for_target(
    explicit_cli_key: Option<&str>,
    target_endpoint: &str,
    config: &Config,
    auto_discovered: bool,
    check_keyring: bool,
) -> Option<String> {
    if let Some(explicit) = explicit_cli_key.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(explicit.to_string());
    }
    if !auto_discovered && crate::config::endpoints_share_origin(target_endpoint, &config.endpoint)
    {
        if let Some(existing) = config
            .api_key
            .as_ref()
            .map(|k| k.expose().trim().to_string())
            .filter(|s| !s.is_empty())
        {
            return Some(existing);
        }
    }
    if let Some((key, _)) = crate::config::host_scoped_env_api_key(target_endpoint) {
        return Some(key);
    }
    if check_keyring && !auto_discovered {
        if let Ok(Some(kr)) = crate::config::load_api_key_from_keyring(target_endpoint) {
            let trimmed = kr.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Probes and auto-configures an LLM endpoint.
pub struct AutoConfigurator {
    endpoint: String,
    api_key: Option<String>,
    client: std::result::Result<reqwest::Client, String>,
}

impl AutoConfigurator {
    fn client_builder_for(endpoint: &str) -> reqwest::ClientBuilder {
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .connect_timeout(std::time::Duration::from_secs(10));
        if endpoint
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("https://")
        {
            builder = builder.https_only(true);
        }
        if crate::config::api_key::is_local_endpoint(endpoint) {
            builder = builder.no_proxy();
        }
        builder
    }

    /// Fallible constructor returning a `Result` without `.expect()` (`CT-12`) and
    /// never falling back to an unconstrained `reqwest::Client::new()` (`§3.2`).
    pub fn try_new(endpoint: &str, api_key: Option<&str>) -> Result<Self> {
        let client = Self::client_builder_for(endpoint)
            .build()
            .context("Failed to build HTTP client")?;
        Ok(Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            api_key: api_key.map(|s| s.to_string()),
            client: Ok(client),
        })
    }

    pub fn new(endpoint: &str, api_key: Option<&str>) -> Self {
        let client = Self::client_builder_for(endpoint)
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"));

        Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            api_key: api_key.map(|s| s.to_string()),
            client,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_with_failed_client_for_test(
        endpoint: &str,
        api_key: Option<&str>,
        build_error: &str,
    ) -> Self {
        Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            api_key: api_key.map(|s| s.to_string()),
            client: Err(format!("Failed to build HTTP client: {build_error}")),
        }
    }

    fn http_client(&self) -> Result<&reqwest::Client> {
        self.client.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn auth_header(&self) -> Option<(&str, String)> {
        self.api_key
            .as_ref()
            .map(|key| ("Authorization", format!("Bearer {key}")))
    }

    fn assert_credential_safe(&self) -> Result<()> {
        crate::config::api_key::assert_credential_endpoint_safe(
            &self.endpoint,
            self.api_key.is_some(),
        )
    }

    fn assert_endpoint_safe(&self) -> Result<()> {
        crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(&self.endpoint)?;
        self.assert_credential_safe()?;
        if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(&self.endpoint).is_some()
        {
            anyhow::bail!(
                "Refused link-local, metadata, zone-ID, or nonstandard-loopback SSRF endpoint URL: {}",
                crate::config::redact_endpoint(&self.endpoint)
            );
        }
        Ok(())
    }

    /// Fetch available models from the /models endpoint.
    pub async fn fetch_models(&self) -> Result<Vec<ModelInfo>> {
        self.assert_endpoint_safe()?;
        let client = self.http_client()?;
        let url = format!("{}/models", self.endpoint);
        let redacted_url = crate::llm_doctor::redact_url_for_display(&url);
        debug!("Fetching models from {redacted_url}");

        let mut req = client.get(&url);
        if let Some((k, v)) = self.auth_header() {
            req = req.header(k, v);
        }

        let resp = req.send().await.map_err(|e| {
            anyhow::anyhow!(
                "Failed to connect to {}: {}",
                redacted_url,
                crate::llm_doctor::redact_reqwest_error(&e, &[&url, &self.endpoint])
            )
        })?;

        if !resp.status().is_success() {
            anyhow::bail!("GET {} returned HTTP {}", redacted_url, resp.status());
        }

        let body: Value = resp.json().await.map_err(|e| {
            anyhow::anyhow!(
                "Failed to parse /models response from {}: {}",
                redacted_url,
                crate::llm_doctor::redact_reqwest_error(&e, &[&url, &self.endpoint])
            )
        })?;

        if crate::boot::model::is_stub_json_value(&body) {
            anyhow::bail!(
                "Endpoint {} answered with non-neural StubHarness metadata (`is_stub: true` / `neural_inference: false`)",
                redacted_url
            );
        }

        let models = body
            .get("data")
            .and_then(|d| d.as_array())
            .map(|arr| {
                arr.iter()
                    .filter(|m| !crate::boot::model::is_stub_json_value(m))
                    .filter_map(|m| {
                        let id_raw = m
                            .get("id")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?;
                        if crate::config::unpack::is_non_chat_model_entry(id_raw, Some(m)) {
                            return None;
                        }
                        let id = id_raw.to_string();
                        let root = m
                            .get("root")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(id.as_str())
                            .to_string();
                        let owned_by = m
                            .get("owned_by")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown")
                            .to_string();
                        let max_model_len = m
                            .get("max_model_len")
                            .and_then(|v| v.as_u64())
                            .or_else(|| m.get("context_length").and_then(|v| v.as_u64()))
                            .or_else(|| {
                                m.get("meta")
                                    .and_then(|meta| meta.get("n_ctx"))
                                    .and_then(|v| v.as_u64())
                            })
                            .unwrap_or(0) as usize;
                        Some(ModelInfo {
                            id,
                            root,
                            owned_by,
                            max_model_len,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(models)
    }

    /// Run capability detection tests against a model.
    pub async fn run_tests(&self, model: &str) -> Result<DetectionResults> {
        self.assert_endpoint_safe()?;
        let models = self.fetch_models().await?;

        // Validate model name exists in available models
        let model_info = models.iter().find(|m| m.id == model);
        if model_info.is_none() {
            let available: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
            if !available.is_empty() {
                tracing::warn!(
                    "Model '{}' not found in endpoint. Available models: {:?}",
                    model,
                    available
                );
                autoconfig_progress!("⚠️  Warning: Model '{}' not found in endpoint", model);
                autoconfig_progress!("   Available models: {:?}", available);
                autoconfig_progress!("   Continuing with detection, but this may fail...\n");
            }
        }

        let backend_type = model_info.map(|m| detect_backend(&m.owned_by));

        autoconfig_progress!("   [1/4] Testing chat completion...");
        let chat_result = self.test_chat(model, None).await;
        let chat_works = chat_result.is_ok();
        autoconfig_progress!(
            "         Chat: {}",
            if chat_works { "OK" } else { "FAILED" }
        );

        autoconfig_progress!("   [2/4] Testing thinking mode...");
        let (thinking_supported, thinking_eats_tokens) = if chat_works {
            self.test_thinking(model).await
        } else {
            (false, false)
        };
        autoconfig_progress!(
            "         Thinking: {}",
            if !chat_works {
                "skipped (chat probe failed)"
            } else if thinking_supported {
                if thinking_eats_tokens {
                    "supported (consumes all tokens at low max_tokens)"
                } else {
                    "supported (co-exists with content)"
                }
            } else {
                "not detected"
            }
        );

        autoconfig_progress!("   [3/4] Testing streaming...");
        let streaming = if chat_works {
            self.test_streaming(model).await
        } else {
            false
        };
        autoconfig_progress!(
            "         Streaming: {}",
            if !chat_works {
                "skipped (chat probe failed)"
            } else if streaming {
                "OK"
            } else {
                "not detected"
            }
        );

        autoconfig_progress!("   [4/4] Testing function calling...");
        let function_calling_support = if chat_works {
            self.probe_function_calling(model).await
        } else {
            FunctionCallingSupport::ProbeFailed("skipped (chat probe failed)".to_string())
        };
        let function_calling = matches!(
            function_calling_support,
            FunctionCallingSupport::NativeToolCalls
        );
        let fc_label = if !chat_works {
            "skipped (chat probe failed)".to_string()
        } else {
            match &function_calling_support {
                FunctionCallingSupport::NativeToolCalls => {
                    "native (returns tool_calls)".to_string()
                }
                FunctionCallingSupport::TextBasedFallback => {
                    "text-based (tools in system prompt)".to_string()
                }
                FunctionCallingSupport::ProbeFailed(reason) => {
                    format!("probe failed ({reason}) — defaulting to text-based")
                }
            }
        };
        autoconfig_progress!("         Function calling: {fc_label}");

        Ok(DetectionResults {
            backend_type,
            function_calling,
            function_calling_support,
            streaming,
            chat_works,
            thinking_supported,
            thinking_eats_tokens,
        })
    }

    /// Generate a Config based on model info and pre-computed detection results.
    ///
    /// The returned config is run through the same validation the loader
    /// applies on disk reads ([`Config::validate_generated`]), so callers can
    /// persist it directly — a config selfware would reject is an error here,
    /// not a file on disk.
    pub async fn generate_config(&self, model: &str) -> Result<Config> {
        let results = self.run_tests(model).await?;
        self.generate_config_with_results(model, &results).await
    }

    /// Generate a Config using already-collected [`DetectionResults`] so callers
    /// that already ran [`Self::run_tests`] do not repeat the network probes.
    pub async fn generate_config_with_results(
        &self,
        model: &str,
        results: &DetectionResults,
    ) -> Result<Config> {
        let models = self.fetch_models().await?;
        let model_info = models.iter().find(|m| m.id == model);

        // A model missing from /models — or listed WITHOUT a max_model_len
        // (common on hosted gateways like OpenRouter) — yields 0, which the
        // loader rejects ("context_length must be greater than 0"). Treat 0
        // as "unknown" and fall back to the conservative unknown-model context.
        let max_model_len = model_info
            .map(|m| m.max_model_len)
            .filter(|&n| n > 0)
            .unwrap_or(super::UNKNOWN_MODEL_CONTEXT_LENGTH);
        let model_root = model_info.map(|m| m.root.as_str()).unwrap_or(model);

        let profile = crate::config::model_profiles::match_profile(model);
        // If a profile pins context_length (e.g. the measured 160k operational window for Qwen3.8),
        // use that deliberate margin instead of blindly accepting the server's raw
        // advertised max_model_len (e.g. 1M), which leads to upstream gateway timeout cliffs.
        let effective_context_len = profile
            .as_ref()
            .and_then(|p| p.context_length)
            .unwrap_or(max_model_len);

        let default_max_tokens = if results.thinking_eats_tokens {
            16384
        } else if effective_context_len > 500_000 {
            32768
        } else if effective_context_len > 100_000 {
            16384
        } else {
            8192
        };
        let max_tokens = profile
            .as_ref()
            .and_then(|p| p.max_tokens)
            .unwrap_or(default_max_tokens);

        let default_temperature = if model_root.to_lowercase().contains("qwen") {
            0.6
        } else {
            0.7
        };
        let temperature = profile
            .as_ref()
            .and_then(|p| p.temperature)
            .unwrap_or(default_temperature);

        let mut config = Config {
            endpoint: self.endpoint.clone(),
            model: model.to_string(),
            max_tokens,
            context_length: effective_context_len,
            temperature,
            ..Default::default()
        };

        if let Some(ref key) = self.api_key {
            config.api_key = Some(RedactedString::new(key));
        }

        config.agent.native_function_calling = profile
            .as_ref()
            .and_then(|p| p.native_function_calling)
            .unwrap_or(results.function_calling);
        config.agent.streaming = profile
            .as_ref()
            .and_then(|p| p.streaming)
            .unwrap_or(results.streaming);

        // Preferred budget: when context_length is profile-pinned, derive the standard
        // 60%-of-context budget (e.g. 98,304 for 163,840). Otherwise, context minus
        // headroom for output + overhead. When that saturates to 0 (small/unknown context),
        // the 0 sentinel lets `validate_generated` derive the standard 60%-of-context budget.
        config.agent.token_budget = if profile.as_ref().and_then(|p| p.context_length).is_some() {
            effective_context_len * 3 / 5
        } else {
            effective_context_len.saturating_sub(max_tokens + 50_000)
        };

        if let Some(ref p) = profile {
            if let Some(ms) = p.max_streams {
                config.concurrency.max_streams = ms;
            }
            if let Some(mg) = p.max_global {
                config.concurrency.max_global = mg;
            }
            // Same sizing rule as the loader: the cap follows this config's
            // max_tokens (equal to the profile's here, so unscaled today).
            if let Some((secs, _)) = p.max_call_secs_for(config.max_tokens) {
                config.agent.max_call_secs = Some(secs);
            }
            if let serde_json::Value::Object(extra) = &p.extra_body {
                let dest = config.extra_body.get_or_insert_with(serde_json::Map::new);
                for (k, v) in extra {
                    dest.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
        }

        if results.thinking_eats_tokens {
            let extra = config.extra_body.get_or_insert_with(serde_json::Map::new);
            extra.insert(
                "chat_template_kwargs".to_string(),
                json!({"enable_thinking": false}),
            );
        }

        // Never hand back a config the loader would refuse: derive the
        // remaining limits and validate exactly as a disk read would.
        config.validate_generated()?;

        Ok(config)
    }

    /// Single source-of-truth TOML renderer shared by `--toml`, `--dry-run`, and `--save`
    /// (`CT-10`) so previewed and persisted `selfware.toml` files never diverge.
    ///
    /// Strips any embedded URL userinfo (`user:pass@`) while preserving valid query
    /// parameters such as Azure OpenAI `?api-version=2024-10-21`. Terminal display
    /// ([`Self::print_config_toml`]) applies full [`crate::config::redact_endpoint`].
    pub fn render_config_toml(&self, config: &Config) -> String {
        use std::fmt::Write as _;

        let persisted_endpoint = sanitize_endpoint_for_persisted_toml(&config.endpoint);
        let mut out = String::new();
        let _ = writeln!(out, "# Auto-configured by selfware auto-config");
        let _ = writeln!(
            out,
            "endpoint = {}",
            crate::cli::init_wizard::toml_quote(&persisted_endpoint)
        );
        let _ = writeln!(
            out,
            "model = {}",
            crate::cli::init_wizard::toml_quote(&config.model)
        );
        let _ = writeln!(out, "max_tokens = {}", config.max_tokens);
        let _ = writeln!(out, "context_length = {}", config.context_length);
        let _ = writeln!(out, "temperature = {}", config.temperature);
        let _ = writeln!(out);
        let _ = writeln!(out, "[safety]");
        let _ = writeln!(out, "allowed_paths = [\"./**\", \"/tmp/**\"]");
        let _ = writeln!(
            out,
            "denied_paths = {}",
            crate::config::default_denied_paths_toml()
        );
        let _ = writeln!(out, "protected_branches = [\"main\", \"master\"]");
        let _ = writeln!(out);
        let _ = writeln!(out, "[agent]");
        let _ = writeln!(
            out,
            "native_function_calling = {}",
            config.agent.native_function_calling
        );
        let _ = writeln!(out, "streaming = {}", config.agent.streaming);
        let _ = writeln!(out, "token_budget = {}", config.agent.token_budget);
        let _ = writeln!(
            out,
            "step_timeout_secs = {}",
            config.agent.step_timeout_secs
        );
        let _ = writeln!(out);
        let _ = writeln!(out, "[continuous_work]");
        let _ = writeln!(out, "enabled = true");
        let _ = writeln!(out, "checkpoint_interval_tools = 10");
        let _ = writeln!(out, "checkpoint_interval_secs = 300");
        let _ = writeln!(out, "auto_recovery = true");
        let _ = writeln!(out, "max_recovery_attempts = 3");
        if let Some(ref extra) = config.extra_body {
            let mut view = serde_json::Value::Object(extra.clone());
            crate::config::model::redact_config_secrets(&mut view);
            let extra = view.as_object().cloned().unwrap_or_default();
            if !extra.is_empty() {
                let _ = writeln!(out);
                let _ = writeln!(out, "[extra_body]");
                for (k, v) in &extra {
                    let fmt_key = if k
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                        && !k.is_empty()
                    {
                        k.clone()
                    } else {
                        toml::Value::String(k.clone()).to_string()
                    };
                    if let Ok(tv) = toml::Value::try_from(v.clone()) {
                        let _ = writeln!(out, "{fmt_key} = {tv}");
                    } else if let Some(s) = v.as_str() {
                        let _ = writeln!(out, "{fmt_key} = {}", toml::Value::String(s.to_string()));
                    } else {
                        let _ = writeln!(out, "{fmt_key} = {v}");
                    }
                }
            }
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "[retry]");
        let _ = writeln!(out, "max_retries = 5");
        let _ = writeln!(out, "base_delay_ms = 1000");
        let _ = writeln!(out, "max_delay_ms = 60000");
        out
    }

    /// Print a TOML representation of the config for terminal display (redacting
    /// both URL userinfo and query parameters so query tokens never print to stdout).
    pub fn print_config_toml(&self, config: &Config) {
        let mut display_cfg = config.clone();
        display_cfg.endpoint = crate::config::redact_endpoint(&config.endpoint);
        println!("\n# --- Generated configuration ---");
        print!("{}", self.render_config_toml(&display_cfg));
        println!("# --- end ---\n");
    }

    async fn test_chat(&self, model: &str, extra_body: Option<Value>) -> Result<Value> {
        self.assert_endpoint_safe()?;
        let client = self.http_client()?;
        let url = format!("{}/chat/completions", self.endpoint);
        let mut body = json!({
            "model": model,
            "messages": [{"role": "user", "content": "Say exactly: HELLO_SELFWARE"}],
            "max_tokens": 64,
            "temperature": 0.0,
            "stream": false,
        });

        if let Some(extra) = extra_body {
            if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
                for (k, v) in e {
                    b.insert(k.clone(), v.clone());
                }
            }
        }

        let mut req = client.post(&url).json(&body);
        if let Some((k, v)) = self.auth_header() {
            req = req.header(k, v);
        }

        let resp = req.send().await.map_err(|e| {
            anyhow::anyhow!(
                "chat completion request failed for {}: {}",
                crate::llm_doctor::redact_url_for_display(&url),
                crate::llm_doctor::redact_reqwest_error(&e, &[&url, &self.endpoint])
            )
        })?;
        if !resp.status().is_success() {
            anyhow::bail!("chat completion returned HTTP {}", resp.status());
        }
        let result: Value = resp.json().await.map_err(|e| {
            anyhow::anyhow!(
                "Failed to parse chat completion response from {}: {}",
                crate::llm_doctor::redact_url_for_display(&url),
                crate::llm_doctor::redact_reqwest_error(&e, &[&url, &self.endpoint])
            )
        })?;
        validate_chat_completion_payload(&result, model)?;
        Ok(result)
    }

    async fn test_thinking(&self, model: &str) -> (bool, bool) {
        let result = match self.test_chat(model, None).await {
            Ok(r) => r,
            Err(_) => return (false, false),
        };

        let content = result["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("");
        let has_reasoning = result["choices"][0]["message"]["reasoning_content"]
            .as_str()
            .or_else(|| result["choices"][0]["message"]["reasoning"].as_str())
            .is_some();

        let content_empty = content.is_empty() || content == "null";
        (has_reasoning, has_reasoning && content_empty)
    }

    async fn test_streaming(&self, model: &str) -> bool {
        if self.assert_endpoint_safe().is_err() {
            return false;
        }
        let Ok(client) = self.http_client() else {
            return false;
        };
        let url = format!("{}/chat/completions", self.endpoint);
        let body = json!({
            "model": model,
            "messages": [{"role": "user", "content": "Hi"}],
            "max_tokens": 16,
            "temperature": 0.0,
            "stream": true,
        });

        let mut req = client.post(&url).json(&body);
        if let Some((k, v)) = self.auth_header() {
            req = req.header(k, v);
        }

        let mut resp = match req.send().await {
            Ok(resp) if resp.status().is_success() => resp,
            _ => return false,
        };

        // Read bounded chunks (`<= 64 KiB`) and require at least one valid `data:` SSE
        // frame with zero embedded SSE `"error"` or StubHarness payloads (`MD #30`).
        const MAX_STREAM_PROBE_BYTES: usize = 64 * 1024;
        let mut buf = Vec::new();
        while buf.len() < MAX_STREAM_PROBE_BYTES {
            match tokio::time::timeout(std::time::Duration::from_secs(10), resp.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    let take = chunk.len().min(MAX_STREAM_PROBE_BYTES - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
                Ok(Ok(None)) => break,
                _ => return false,
            }
        }
        validate_sse_stream_probe_body(&String::from_utf8_lossy(&buf))
    }

    #[cfg(test)]
    async fn test_function_calling(&self, model: &str) -> bool {
        matches!(
            self.probe_function_calling(model).await,
            FunctionCallingSupport::NativeToolCalls
        )
    }

    async fn probe_function_calling(&self, model: &str) -> FunctionCallingSupport {
        if let Err(err) = self.assert_endpoint_safe() {
            return FunctionCallingSupport::ProbeFailed(err.to_string());
        }
        let client = match self.http_client() {
            Ok(c) => c,
            Err(err) => return FunctionCallingSupport::ProbeFailed(err.to_string()),
        };
        let url = format!("{}/chat/completions", self.endpoint);
        let body = json!({
            "model": model,
            "messages": [{"role": "user", "content": "What time is it in Tokyo?"}],
            "tools": [{
                "type": "function",
                "function": {
                    "name": "get_time",
                    "description": "Get the current time in a city",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "city": {"type": "string", "description": "City name"}
                        },
                        "required": ["city"]
                    }
                }
            }],
            "tool_choice": "auto",
            "max_tokens": 256,
            "temperature": 0.0,
            "stream": false,
            "chat_template_kwargs": {"enable_thinking": false},
        });

        let mut req = client.post(&url).json(&body);
        if let Some((k, v)) = self.auth_header() {
            req = req.header(k, v);
        }

        match req.send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    return FunctionCallingSupport::ProbeFailed(format!("HTTP {}", resp.status()));
                }
                let result: Value = match resp.json().await {
                    Ok(v) => v,
                    Err(_) => {
                        return FunctionCallingSupport::ProbeFailed(
                            "unparseable JSON response".to_string(),
                        );
                    }
                };
                if crate::boot::model::is_stub_json_value(&result) {
                    return FunctionCallingSupport::ProbeFailed(
                        "non-neural StubHarness response".to_string(),
                    );
                }
                let Some(choices) = result.get("choices").and_then(|c| c.as_array()) else {
                    return FunctionCallingSupport::ProbeFailed(
                        "response missing choices array".to_string(),
                    );
                };
                if choices.is_empty() {
                    return FunctionCallingSupport::ProbeFailed(
                        "response returned empty choices array".to_string(),
                    );
                }
                let has_native_tools = choices[0]["message"]["tool_calls"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty());
                if has_native_tools {
                    FunctionCallingSupport::NativeToolCalls
                } else {
                    FunctionCallingSupport::TextBasedFallback
                }
            }
            Err(e) => FunctionCallingSupport::ProbeFailed(format!(
                "transport error: {}",
                crate::llm_doctor::redact_reqwest_error(&e, &[&url, &self.endpoint])
            )),
        }
    }
}

pub(crate) fn validate_sse_stream_probe_body(text: &str) -> bool {
    let mut saw_valid_data_frame = false;
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        let Some(rest) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = rest.trim();
        if payload.is_empty() {
            continue;
        }
        if payload == "[DONE]" {
            // `[DONE]` alone without any JSON chunk is not sufficient proof of SSE completion chunks.
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(payload) else {
            return false;
        };
        if parsed.get("error").is_some() || crate::boot::model::is_stub_json_value(&parsed) {
            return false;
        }
        if parsed.get("choices").is_some() {
            saw_valid_data_frame = true;
        }
    }
    saw_valid_data_frame
}

fn detect_backend(owned_by: &str) -> BackendType {
    let lower = owned_by.to_lowercase();
    if lower.contains(crate::engine::NATIVE_ENGINE_LABEL)
        || lower == "in-process-rust"
        || lower == "selfware"
    {
        BackendType::InProcessRust
    } else if lower.contains("vllm") {
        BackendType::Vllm
    } else if lower.contains("sglang") {
        BackendType::Sglang
    } else if lower.contains("ollama") {
        BackendType::Ollama
    } else if lower.contains("llama") {
        BackendType::LlamaServer
    } else if lower.contains("openai") {
        BackendType::OpenAI
    } else {
        BackendType::Unknown
    }
}

pub(crate) fn sanitize_endpoint_for_persisted_toml(raw: &str) -> String {
    let trimmed = raw.trim();
    if !crate::config::endpoint_has_userinfo(trimmed) {
        return trimmed.to_string();
    }
    if let Ok(mut parsed) = url::Url::parse(trimmed) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        return parsed.to_string();
    }
    crate::config::redact_endpoint(trimmed)
}

pub(crate) fn chat_completion_models_agree(served: &str, requested: &str) -> bool {
    let s = served.trim();
    let r = requested.trim();
    if s.is_empty() || r.is_empty() {
        return false;
    }
    if s.eq_ignore_ascii_case(r) || crate::boot::endpoint_scout::boot_model_ids_agree(s, r) {
        return true;
    }
    let sl = s.to_ascii_lowercase();
    let rl = r.to_ascii_lowercase();
    if sl.starts_with(&format!("{rl}-"))
        || sl.starts_with(&format!("{rl}:"))
        || rl.starts_with(&format!("{sl}:"))
    {
        return true;
    }
    let s_tail = sl.rsplit('/').next().unwrap_or(sl.as_str());
    let r_tail = rl.rsplit('/').next().unwrap_or(rl.as_str());
    !s_tail.is_empty() && (s_tail == r_tail || s_tail.starts_with(&format!("{r_tail}-")))
}

pub(crate) fn validate_chat_completion_payload(
    result: &Value,
    requested_model: &str,
) -> Result<()> {
    if crate::boot::model::is_stub_json_value(result) {
        anyhow::bail!("chat completion response advertised non-neural StubHarness metadata");
    }
    if let Some(err_val) = result.get("error").filter(|v| !v.is_null()) {
        anyhow::bail!("chat completion response contained error payload: {err_val}");
    }
    if let Some(model_val) = result.get("model").filter(|v| !v.is_null()) {
        let Some(served_model) = model_val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            anyhow::bail!("chat completion response contained invalid or empty `model` field");
        };
        if !chat_completion_models_agree(served_model, requested_model) {
            anyhow::bail!(
                "chat completion response model `{served_model}` does not agree with requested model `{requested_model}`"
            );
        }
    }
    let Some(choices) = result.get("choices").and_then(|c| c.as_array()) else {
        anyhow::bail!("chat completion response missing non-empty choices array");
    };
    let Some(first_choice) = choices.first() else {
        anyhow::bail!("chat completion response missing non-empty choices array");
    };
    let Some(message) = first_choice.get("message").and_then(|m| m.as_object()) else {
        anyhow::bail!("chat completion response missing assistant `choices[0].message` object");
    };
    if let Some(role_val) = message.get("role").filter(|v| !v.is_null()) {
        let Some(role) = role_val.as_str() else {
            anyhow::bail!("chat completion `choices[0].message.role` is not a string");
        };
        if !role.trim().eq_ignore_ascii_case("assistant") {
            anyhow::bail!(
                "chat completion `choices[0].message.role` must be `assistant`, got `{role}`"
            );
        }
    }
    let has_non_empty_content = match message.get("content") {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Array(parts)) => parts.iter().any(|part| {
            part.get("text")
                .and_then(|t| t.as_str())
                .is_some_and(|t| !t.trim().is_empty())
        }),
        _ => false,
    };
    let has_valid_tool_calls = message
        .get("tool_calls")
        .and_then(|tc| tc.as_array())
        .is_some_and(|arr| {
            !arr.is_empty()
                && arr.iter().all(|tc| {
                    tc.get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| !n.trim().is_empty())
                })
        });
    let has_non_empty_reasoning = message
        .get("reasoning_content")
        .and_then(|r| r.as_str())
        .or_else(|| message.get("reasoning").and_then(|r| r.as_str()))
        .is_some_and(|r| !r.trim().is_empty());

    if !has_non_empty_content && !has_valid_tool_calls && !has_non_empty_reasoning {
        anyhow::bail!(
            "chat completion `choices[0].message` contained neither non-empty content nor valid tool_calls"
        );
    }
    Ok(())
}

/// Discover a running local OpenAI-compatible endpoint, or (ONLY when `allow_server_spawn`
/// is `true`) auto-start the native pure-Rust local GGUF server (`selfware-rust-native`)
/// when a verified boot model is present on disk (`§3.2`: `--dry-run` passes `false` so
/// dry-run never spawns a local inference listener).
pub async fn discover_local_endpoint_for_autoconfig(
    allow_server_spawn: bool,
) -> Result<Option<String>> {
    let endpoints = crate::config::unpack::scan_local_endpoints().await;
    if let Some(best) = endpoints.first() {
        return Ok(Some(best.endpoint.clone()));
    }

    if !allow_server_spawn || !crate::config::unpack::has_verified_local_boot_model() {
        return Ok(None);
    }

    match crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
        None, None, false,
    )
    .await
    {
        Ok(base_url)
            if crate::boot::model::active_boot_server_kind()
                != Some(crate::engine::EngineKind::StubHarness) =>
        {
            Ok(Some(base_url))
        }
        Ok(_) => Ok(None),
        Err(err) => {
            debug!("Native boot server unavailable during auto-config discovery: {err:#}");
            Ok(None)
        }
    }
}

/// Discover a running local OpenAI-compatible endpoint, or auto-start the native
/// pure-Rust local GGUF server (`selfware-rust-native`) when a verified boot model
/// is present on disk (requiring zero external `llama-server` binary).
pub async fn discover_or_start_local_endpoint_for_autoconfig() -> Result<Option<String>> {
    discover_local_endpoint_for_autoconfig(true).await
}

#[cfg(test)]
#[path = "../../tests/unit/config/auto_config/auto_config_test.rs"]
mod tests;

#[cfg(test)]
mod non_chat_filter_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn fetch_models_filters_embedding_reranker_and_stub_entries() {
        // 1. Non-chat embedding/reranker entries are filtered out, leaving only real chat models.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let body = serde_json::json!({
                    "object": "list",
                    "data": [
                        { "id": "nomic-embed-text:latest", "object": "model", "owned_by": "ollama" },
                        { "id": "bge-reranker-v2-m3", "object": "model", "owned_by": "vllm" },
                        { "id": "custom-vec", "object": "model", "capabilities": ["embedding"] },
                        { "id": "qwen2.5-coder:7b", "object": "model", "owned_by": "ollama", "max_model_len": 32768 }
                    ]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let ac = AutoConfigurator::new(&format!("http://{addr}/v1"), None);
        let models = ac.fetch_models().await.expect("fetch_models");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "qwen2.5-coder:7b");
        assert_eq!(models[0].max_model_len, 32_768);
        srv.abort();

        // 2. Any StubHarness entry inside `/v1/models` fails closed at endpoint level
        //    (matching `test_fetch_models_rejects_stub_harness_responses`), while slice-level
        //    `select_openai_chat_model_entry` skips stub and non-chat entries.
        let mixed_entries = vec![
            serde_json::json!({ "id": "nomic-embed-text:latest", "object": "model" }),
            serde_json::json!({ "id": "stub-chat", "object": "model", "is_stub": true }),
            serde_json::json!({ "id": "qwen2.5-coder:7b", "object": "model", "owned_by": "ollama" }),
        ];
        let (_, picked_id) = crate::config::unpack::select_openai_chat_model_entry(&mixed_entries)
            .expect("slice selector skips stub and embedding entries");
        assert_eq!(picked_id, "qwen2.5-coder:7b");

        let stub_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stub_addr = stub_listener.local_addr().unwrap();
        let stub_srv = tokio::spawn(async move {
            if let Ok((mut stream, _)) = stub_listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let body = serde_json::json!({
                    "object": "list",
                    "data": mixed_entries
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        let stub_ac = AutoConfigurator::new(&format!("http://{stub_addr}/v1"), None);
        let stub_err = stub_ac
            .fetch_models()
            .await
            .expect_err("mixed StubHarness /v1/models endpoint must fail closed");
        assert!(
            stub_err.to_string().contains("StubHarness"),
            "expected StubHarness error, got: {stub_err:#}"
        );
        stub_srv.abort();
    }

    #[test]
    fn validate_sse_stream_probe_body_requires_valid_sse_choices_and_rejects_errors() {
        assert!(!validate_sse_stream_probe_body(""));
        assert!(!validate_sse_stream_probe_body(
            r#"{"id":"plain-json","choices":[{"message":{"content":"hi"}}]}"#
        ));
        assert!(!validate_sse_stream_probe_body("data: [DONE]\n\n"));
        assert!(!validate_sse_stream_probe_body(
            "data: {\"error\":{\"message\":\"stream unsupported\"}}\n\ndata: [DONE]\n\n"
        ));
        assert!(validate_sse_stream_probe_body(
            "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"}}]}\n\ndata: [DONE]\n\n"
        ));
    }

    #[tokio::test]
    async fn probe_function_calling_distinguishes_probe_failure_from_text_based_fallback() {
        // 1. HTTP 500 on tool probe -> ProbeFailed (NOT TextBasedFallback)
        let l1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a1 = l1.local_addr().unwrap();
        let s1 = tokio::spawn(async move {
            if let Ok((mut stream, _)) = l1.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 5\r\nConnection: close\r\n\r\nerror")
                    .await;
            }
        });
        let ac1 = AutoConfigurator::try_new(&format!("http://{a1}/v1"), None).unwrap();
        let r1 = ac1.probe_function_calling("m").await;
        assert!(
            matches!(r1, FunctionCallingSupport::ProbeFailed(ref msg) if msg.contains("500")),
            "expected ProbeFailed on HTTP 500, got: {r1:?}"
        );
        s1.abort();

        // 2. Valid HTTP 200 completion without tool_calls -> TextBasedFallback
        let l2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a2 = l2.local_addr().unwrap();
        let s2 = tokio::spawn(async move {
            if let Ok((mut stream, _)) = l2.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let body = r#"{"id":"1","choices":[{"index":0,"message":{"role":"assistant","content":"It is 12:00 in Tokyo"}}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        let ac2 = AutoConfigurator::try_new(&format!("http://{a2}/v1"), None).unwrap();
        assert_eq!(
            ac2.probe_function_calling("m").await,
            FunctionCallingSupport::TextBasedFallback
        );
        s2.abort();
    }

    #[tokio::test]
    async fn s3_2_validate_completion_shape_preserve_persisted_query_params_and_enforce_offline() {
        // 1. Completion payload validation checks assistant message content/tool_calls + model agreement.
        assert!(validate_chat_completion_payload(
            &serde_json::json!({"choices": [{}]}),
            "qwen3-coder"
        )
        .is_err());
        assert!(validate_chat_completion_payload(
            &serde_json::json!({"choices": [{"message": {"role": "user", "content": "hi"}}]}),
            "qwen3-coder"
        )
        .is_err());
        assert!(validate_chat_completion_payload(
            &serde_json::json!({"choices": [{"message": {"role": "assistant", "content": "   "}}]}),
            "qwen3-coder"
        )
        .is_err());
        assert!(validate_chat_completion_payload(
            &serde_json::json!({
                "model": "completely-different-model",
                "choices": [{"message": {"role": "assistant", "content": "ok"}}]
            }),
            "qwen3-coder"
        )
        .is_err());
        assert!(validate_chat_completion_payload(
            &serde_json::json!({
                "model": "Qwen/qwen3-coder-instruct",
                "choices": [{"message": {"role": "assistant", "content": "ok"}}]
            }),
            "qwen3-coder"
        )
        .is_ok());
        assert!(validate_chat_completion_payload(
            &serde_json::json!({
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "ping", "arguments": "{}"}}]
                    }
                }]
            }),
            "qwen3-coder"
        )
        .is_ok());

        // 2. `render_config_toml` strips embedded URL userinfo credentials while preserving
        // valid query parameters like Azure `?api-version=2024-10-21`.
        let ac = AutoConfigurator::try_new(
            "https://my-resource.openai.azure.com/openai/deployments/gpt4/v1?api-version=2024-10-21",
            None,
        )
        .unwrap();
        let mut cfg = Config {
            endpoint: "https://svcuser:topsecret@my-resource.openai.azure.com/openai/deployments/gpt4/v1?api-version=2024-10-21".to_string(),
            model: "gpt-4o".to_string(),
            ..Config::default()
        };
        let rendered_toml = ac.render_config_toml(&cfg);
        assert!(
            !rendered_toml.contains("svcuser") && !rendered_toml.contains("topsecret"),
            "persisted TOML must strip URL userinfo credentials: {rendered_toml}"
        );
        assert!(
            rendered_toml.contains("?api-version=2024-10-21"),
            "persisted TOML must preserve valid query parameters: {rendered_toml}"
        );
        cfg.endpoint = "https://api.openai.com/v1".to_string();

        // 3. Offline latch blocks non-loopback `AutoConfigurator` calls before socket creation.
        let off_res = {
            let _offline_guard =
                crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
            let ac_off = AutoConfigurator::new("https://api.openai.com/v1", None);
            ac_off.fetch_models().await
        };
        let off_err = off_res.expect_err("offline mode must block remote auto-config probe");
        assert_eq!(
            crate::errors::get_exit_code(&off_err),
            crate::errors::EXIT_SAFETY_ERROR
        );

        // 4. ClientBuilder error propagation: failed client build NEVER falls back to an
        // unconstrained `reqwest::Client::new()`, failing closed on every probe method.
        let broken = AutoConfigurator::new_with_failed_client_for_test(
            "http://127.0.0.1:9/v1",
            None,
            "simulated TLS backend init error",
        );
        assert!(broken
            .fetch_models()
            .await
            .unwrap_err()
            .to_string()
            .contains("simulated TLS backend init error"));
        assert!(broken
            .run_tests("m")
            .await
            .unwrap_err()
            .to_string()
            .contains("simulated TLS backend init error"));
        assert!(!broken.test_streaming("m").await);
        assert!(matches!(
            broken.probe_function_calling("m").await,
            FunctionCallingSupport::ProbeFailed(ref msg)
            if msg.contains("simulated TLS backend init error")
        ));

        // 5. `--dry-run` (`allow_server_spawn = false`) never spawns a background boot server.
        let snap_before = crate::boot::model::snapshot_active_boot_server();
        let _ = discover_local_endpoint_for_autoconfig(false)
            .await
            .expect("dry-run discovery should not error");
        let snap_after = crate::boot::model::snapshot_active_boot_server();
        assert_eq!(
            snap_before, snap_after,
            "dry-run local discovery must NEVER spawn or mutate a background boot server"
        );
    }
}
