//! Auto-configuration — probes an LLM endpoint and detects backend type,
//! model capabilities, context length, tool calling support, and streaming.
//!
//! Usage via CLI:
//!   selfware auto-config --endpoint http://localhost:8000/v1 --toml
//!   selfware auto-config --endpoint <https://example.com/v1> --save
//!   selfware auto-config --endpoint \<url\> --api-key \<key\> --save

use anyhow::Result;
use serde_json::{json, Value};
use tracing::debug;

use super::{Config, RedactedString};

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

/// Results from capability detection tests.
#[derive(Debug, Clone)]
pub struct DetectionResults {
    pub backend_type: Option<BackendType>,
    pub function_calling: bool,
    pub streaming: bool,
    pub chat_works: bool,
    pub thinking_supported: bool,
    pub thinking_eats_tokens: bool,
}

/// Probes and auto-configures an LLM endpoint.
pub struct AutoConfigurator {
    endpoint: String,
    api_key: Option<String>,
    client: reqwest::Client,
}

impl AutoConfigurator {
    pub fn new(endpoint: &str, api_key: Option<&str>) -> Self {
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
        let client = builder.build().expect("Failed to build HTTP client");

        Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            api_key: api_key.map(|s| s.to_string()),
            client,
        }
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
        let url = format!("{}/models", self.endpoint);
        let redacted_url = crate::llm_doctor::redact_url_for_display(&url);
        debug!("Fetching models from {redacted_url}");

        let mut req = self.client.get(&url);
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
                        let id = m
                            .get("id")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?
                            .to_string();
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
                println!("⚠️  Warning: Model '{}' not found in endpoint", model);
                println!("   Available models: {:?}", available);
                println!("   Continuing with detection, but this may fail...\n");
            }
        }

        let backend_type = model_info.map(|m| detect_backend(&m.owned_by));

        println!("   [1/4] Testing chat completion...");
        let chat_result = self.test_chat(model, None).await;
        let chat_works = chat_result.is_ok();
        println!(
            "         Chat: {}",
            if chat_works { "OK" } else { "FAILED" }
        );

        println!("   [2/4] Testing thinking mode...");
        let (thinking_supported, thinking_eats_tokens) = if chat_works {
            self.test_thinking(model).await
        } else {
            (false, false)
        };
        println!(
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

        println!("   [3/4] Testing streaming...");
        let streaming = if chat_works {
            self.test_streaming(model).await
        } else {
            false
        };
        println!(
            "         Streaming: {}",
            if !chat_works {
                "skipped (chat probe failed)"
            } else if streaming {
                "OK"
            } else {
                "not detected"
            }
        );

        println!("   [4/4] Testing function calling...");
        let function_calling = if chat_works {
            self.test_function_calling(model).await
        } else {
            false
        };
        println!(
            "         Function calling: {}",
            if !chat_works {
                "skipped (chat probe failed)"
            } else if function_calling {
                "native (returns tool_calls)"
            } else {
                "text-based (tools in system prompt)"
            }
        );

        Ok(DetectionResults {
            backend_type,
            function_calling,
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

    /// Print a TOML representation of the config.
    pub fn print_config_toml(&self, config: &Config) {
        let redacted_endpoint = crate::config::redact_endpoint(&config.endpoint);
        println!("\n# --- Generated configuration ---");
        println!(
            "endpoint = {}",
            crate::cli::init_wizard::toml_quote(&redacted_endpoint)
        );
        println!(
            "model = {}",
            crate::cli::init_wizard::toml_quote(&config.model)
        );
        println!("max_tokens = {}", config.max_tokens);
        println!("context_length = {}", config.context_length);
        println!("temperature = {}", config.temperature);
        println!();
        println!("[safety]");
        println!("allowed_paths = [\"./**\", \"/tmp/**\"]");
        // Emit the full current default list (single source of truth:
        // `default_denied_paths_toml`), not a frozen subset — a stale 3-entry
        // list in a generated config used to REPLACE the stronger defaults.
        println!(
            "denied_paths = {}",
            crate::config::default_denied_paths_toml()
        );
        println!("protected_branches = [\"main\"]");
        println!();
        println!("[agent]");
        println!(
            "native_function_calling = {}",
            config.agent.native_function_calling
        );
        println!("streaming = {}", config.agent.streaming);
        println!("token_budget = {}", config.agent.token_budget);
        println!("step_timeout_secs = {}", config.agent.step_timeout_secs);
        println!();
        println!("[continuous_work]");
        println!("enabled = true");
        println!("checkpoint_interval_tools = 10");
        println!("checkpoint_interval_secs = 300");
        println!("auto_recovery = true");
        println!("max_recovery_attempts = 3");
        if let Some(ref extra) = config.extra_body {
            // A display, not the saved file: secrets print as the marker.
            let mut view = serde_json::Value::Object(extra.clone());
            crate::config::model::redact_config_secrets(&mut view);
            let extra = view.as_object().cloned().unwrap_or_default();
            println!();
            println!("[extra_body]");
            for (k, v) in &extra {
                if let Some(obj) = v.as_object() {
                    let inner: Vec<String> =
                        obj.iter().map(|(ik, iv)| format!("{ik} = {iv}")).collect();
                    println!("{k} = {{ {} }}", inner.join(", "));
                } else {
                    println!("{k} = {v}");
                }
            }
        }
        println!();
        println!("[retry]");
        println!("max_retries = 5");
        println!("base_delay_ms = 1000");
        println!("max_delay_ms = 60000");
        println!("# --- end ---\n");
    }

    async fn test_chat(&self, model: &str, extra_body: Option<Value>) -> Result<Value> {
        self.assert_endpoint_safe()?;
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

        let mut req = self.client.post(&url).json(&body);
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
        if crate::boot::model::is_stub_json_value(&result) {
            anyhow::bail!("chat completion response advertised non-neural StubHarness metadata");
        }
        if result
            .get("choices")
            .and_then(|c| c.as_array())
            .is_none_or(|a| a.is_empty())
        {
            anyhow::bail!("chat completion response missing non-empty choices array");
        }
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
        let url = format!("{}/chat/completions", self.endpoint);
        let body = json!({
            "model": model,
            "messages": [{"role": "user", "content": "Hi"}],
            "max_tokens": 16,
            "temperature": 0.0,
            "stream": true,
        });

        let mut req = self.client.post(&url).json(&body);
        if let Some((k, v)) = self.auth_header() {
            req = req.header(k, v);
        }

        match req.send().await {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    async fn test_function_calling(&self, model: &str) -> bool {
        if self.assert_endpoint_safe().is_err() {
            return false;
        }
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

        let mut req = self.client.post(&url).json(&body);
        if let Some((k, v)) = self.auth_header() {
            req = req.header(k, v);
        }

        match req.send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    return false;
                }
                let result: Value = match resp.json().await {
                    Ok(v) => v,
                    Err(_) => return false,
                };
                if crate::boot::model::is_stub_json_value(&result) {
                    return false;
                }
                result["choices"][0]["message"]["tool_calls"]
                    .as_array()
                    .map(|a| !a.is_empty())
                    .unwrap_or(false)
            }
            Err(_) => false,
        }
    }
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

/// Discover a running local OpenAI-compatible endpoint, or auto-start the native
/// pure-Rust local GGUF server (`selfware-rust-native`) when a verified boot model
/// is present on disk (requiring zero external `llama-server` binary).
pub async fn discover_or_start_local_endpoint_for_autoconfig() -> Result<Option<String>> {
    let endpoints = crate::config::unpack::scan_local_endpoints().await;
    if let Some(best) = endpoints.first() {
        return Ok(Some(best.endpoint.clone()));
    }

    if !crate::config::unpack::has_verified_local_boot_model() {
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

#[cfg(test)]
#[path = "../../tests/unit/config/auto_config/auto_config_test.rs"]
mod tests;
