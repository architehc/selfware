//! Configuration for long-running system tests.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

/// Configuration for a long-running system test.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LongRunningConfig {
    /// OpenAI-compatible API endpoint.
    pub endpoint: String,
    /// Model name to request.
    pub model: String,
    /// Maximum duration for the entire test run.
    pub max_duration: Duration,
    /// Timeout per project in seconds.
    pub timeout_per_project_secs: u64,
    /// Maximum iterations per project.
    pub max_iterations: usize,
    /// Directory containing project templates.
    pub templates_dir: PathBuf,
    /// Directory for output results.
    pub output_dir: PathBuf,
    /// Maximum concurrent projects.
    pub max_concurrent: usize,
    /// Maximum tokens per response.
    pub max_tokens: usize,
    /// Sampling temperature.
    pub temperature: f32,
    /// Context length for the model.
    pub context_length: usize,
    /// Extra body parameters for API requests.
    #[serde(default)]
    pub extra_body: serde_json::Value,
    /// Whether to enable YOLO mode (auto-approve).
    pub yolo_mode: bool,
    /// Whether to require verification before completion.
    pub require_verification: bool,
}

impl Default for LongRunningConfig {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:1234/v1".into(),
            model: "qwen3.5-27b".into(),
            max_duration: Duration::from_secs(8 * 3600), // 8 hours
            timeout_per_project_secs: 900,               // 15 minutes
            max_iterations: 80,
            templates_dir: PathBuf::from("system_tests/projecte2e/templates"),
            output_dir: PathBuf::from("long_run_results"),
            max_concurrent: 1, // Sequential by default for system tests
            max_tokens: 16384,
            temperature: 0.6,
            context_length: 1_048_576,
            extra_body: serde_json::json!({
                "chat_template_kwargs": {"enable_thinking": false}
            }),
            yolo_mode: true,
            require_verification: true,
        }
    }
}

impl LongRunningConfig {
    /// Create a config targeting a specific endpoint and model.
    pub fn new(endpoint: impl Into<String>, model: impl Into<String>) -> Self {
        let endpoint = endpoint.into();
        let model = model.into();
        let mut cfg = Self {
            endpoint,
            model: model.clone(),
            ..Default::default()
        };
        if let Some(profile) = crate::config::model_profiles::match_profile(&model) {
            if let Some(ctx) = profile.context_length {
                cfg.context_length = ctx;
            }
            if let Some(max_tok) = profile.max_tokens {
                cfg.max_tokens = max_tok;
            }
        }
        cfg
    }

    /// Set the maximum duration.
    pub fn with_duration(mut self, duration: Duration) -> Self {
        self.max_duration = duration;
        self
    }

    /// Set the maximum number of concurrent projects.
    pub fn with_max_concurrent(mut self, max_concurrent: usize) -> Self {
        self.max_concurrent = max_concurrent.max(1);
        self
    }

    /// Set timeout per project.
    pub fn with_project_timeout(mut self, secs: u64) -> Self {
        self.timeout_per_project_secs = secs;
        self
    }

    /// Set max iterations per project.
    pub fn with_max_iterations(mut self, iters: usize) -> Self {
        self.max_iterations = iters;
        self
    }

    /// Set templates directory.
    pub fn with_templates_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.templates_dir = dir.into();
        self
    }

    /// Set output directory.
    pub fn with_output_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.output_dir = dir.into();
        self
    }

    /// Enable or disable thinking mode in `extra_body.chat_template_kwargs.enable_thinking`.
    pub fn with_thinking(mut self, enable_thinking: bool) -> Self {
        if let Some(obj) = self.extra_body.as_object_mut() {
            let kwargs = obj
                .entry("chat_template_kwargs")
                .or_insert_with(|| serde_json::json!({}));
            if let Some(kwargs_obj) = kwargs.as_object_mut() {
                kwargs_obj.insert(
                    "enable_thinking".to_string(),
                    serde_json::Value::Bool(enable_thinking),
                );
            }
        } else {
            self.extra_body = serde_json::json!({
                "chat_template_kwargs": {"enable_thinking": enable_thinking}
            });
        }
        self
    }

    /// Validate the configuration (enforcing `--offline` loopback-only policy).
    pub fn validate(&self) -> Result<(), String> {
        self.validate_with_offline(false)
    }

    /// Validate against both `self` and an application [`crate::config::Config`] (`agent.offline_mode`).
    pub fn validate_for_config(&self, app_config: &crate::config::Config) -> Result<(), String> {
        self.validate_with_offline(crate::boot::offline_fallback::is_offline_forced(app_config))
    }

    /// Validate with an explicit `config_offline` flag (`A-P2-21`).
    pub fn validate_with_offline(&self, config_offline: bool) -> Result<(), String> {
        if self.endpoint.is_empty() {
            return Err("endpoint must not be empty".into());
        }
        if let Err(e) = crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            &self.endpoint,
            config_offline,
        ) {
            return Err(e.to_string());
        }
        if self.model.is_empty() {
            return Err("model must not be empty".into());
        }
        if self.timeout_per_project_secs == 0 {
            return Err("timeout_per_project_secs must be >= 1".into());
        }
        if self.max_iterations == 0 {
            return Err("max_iterations must be >= 1".into());
        }
        if !self.templates_dir.exists() {
            return Err(format!(
                "templates_dir does not exist: {}",
                self.templates_dir.display()
            ));
        }
        Ok(())
    }

    /// Generate a selfware.toml config string for this configuration.
    pub fn to_selfware_toml(&self) -> String {
        let offline_line = if crate::boot::offline_fallback::is_process_offline_mode() {
            "offline_mode = true\n"
        } else {
            ""
        };
        format!(
            r#"endpoint = "{endpoint}"
model = "{model}"
max_tokens = {max_tokens}
context_length = {context_length}
temperature = {temperature}

[safety]
allowed_paths = ["./**", "/tmp/**"]

[agent]
{offline_line}max_iterations = {max_iterations}
step_timeout_secs = {step_timeout}
native_function_calling = false
streaming = true
min_completion_steps = 5
require_verification_before_completion = {require_verification}

[continuous_work]
enabled = true
checkpoint_interval_tools = 5
auto_recovery = true
max_recovery_attempts = 3

[retry]
max_retries = 3
base_delay_ms = 2000
max_delay_ms = 30000

{extra_body}"#,
            endpoint = self.endpoint,
            model = self.model,
            max_tokens = self.max_tokens,
            context_length = self.context_length,
            temperature = self.temperature,
            offline_line = offline_line,
            max_iterations = self.max_iterations,
            step_timeout = self.timeout_per_project_secs,
            require_verification = self.require_verification,
            extra_body = self.extra_body_toml_section(),
        )
    }

    /// Serialize `extra_body` as a valid TOML `[extra_body]` section.
    ///
    /// The previous implementation dumped serde_json's pretty-printed JSON
    /// under a hand-written `[extra_body]` header, which is NOT valid TOML — so
    /// every spawned child died at config parse and long-test was broken out of
    /// the box. Serialize through the `toml` crate instead (emitted last so its
    /// nested sub-tables cannot bleed into a following section). Returns an
    /// empty string when there is nothing to emit.
    fn extra_body_toml_section(&self) -> String {
        let is_empty = self
            .extra_body
            .as_object()
            .map(|o| o.is_empty())
            .unwrap_or(true);
        if is_empty {
            return String::new();
        }
        let mut wrapper = serde_json::Map::new();
        wrapper.insert("extra_body".to_string(), self.extra_body.clone());
        toml::to_string(&serde_json::Value::Object(wrapper)).unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/long_running/config/config_test.rs"]
mod tests;

#[cfg(test)]
mod a_p2_21_offline_long_running_config_tests {
    use super::*;

    #[test]
    fn long_running_config_refuses_remote_endpoint_and_emits_offline_toml_in_offline_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = LongRunningConfig::new("https://api.example.com/v1", "test-model")
            .with_templates_dir(tmp.path());
        let local = LongRunningConfig::new("http://127.0.0.1:8000/v1", "test-model")
            .with_templates_dir(tmp.path());

        {
            let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
            let err = remote
                .validate()
                .expect_err("offline long_running config must reject remote endpoint");
            assert!(err.contains("offline_egress_blocked"), "{err}");
            local.validate().expect("loopback allowed");
            assert!(local.to_selfware_toml().contains("offline_mode = true"));
        }

        {
            let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(false);
            let mut app_cfg = crate::config::Config::default();
            app_cfg.agent.offline_mode = true;
            let err = remote
                .validate_for_config(&app_cfg)
                .expect_err("config offline_mode must reject remote endpoint");
            assert!(err.contains("offline_egress_blocked"), "{err}");
        }
    }
}
