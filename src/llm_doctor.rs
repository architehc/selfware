//! LLM Doctor — diagnostic module for local LLM backend configuration.
//!
//! Detects the backend type (sglang, vllm, ollama, llama.cpp, lmstudio),
//! analyses model capabilities, checks context length and chat templates,
//! runs a connectivity/latency test, probes streaming + tool calling +
//! `chat_template_kwargs` (Qwen-style thinking) support, and prints a
//! unified `[PASS]/[WARN]/[FAIL]` capabilities matrix with remediation
//! hints on failure.

use anyhow::Result;
use colored::Colorize;
use reqwest::Client;
use serde_json::Value;
use std::time::{Duration, Instant};

use crate::api::merge_extra_body;
use crate::config::Config;
use crate::doctor::{config_checks, CheckStatus as DoctorCheckStatus};
#[cfg(test)]
use crate::testing::verification::truncate_str;

macro_rules! dprintln {
    () => {
        if !crate::output::is_json_mode() {
            println!();
        }
    };
    ($($arg:tt)*) => {
        if !crate::output::is_json_mode() {
            println!($($arg)*);
        }
    };
}

// ── Timeout applied to every HTTP probe ──────────────────────────────────────
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_CONNECTION_TEST_TIMEOUT_SECS: u64 = 30;
const MAX_CONNECTION_TEST_TIMEOUT_SECS: u64 = 45;

// ── Minimum recommended context length ───────────────────────────────────────
const MIN_RECOMMENDED_CONTEXT: u64 = 32_768;

// ── Backend detection ────────────────────────────────────────────────────────

/// Recognised LLM backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    Colibri,
    Sglang,
    Vllm,
    Ollama,
    LlamaCpp,
    SelfwareNative,
    LmStudio,
    Unknown(String),
}

impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Backend::Colibri => write!(f, "colibri"),
            Backend::Sglang => write!(f, "sglang"),
            Backend::Vllm => write!(f, "vllm"),
            Backend::Ollama => write!(f, "ollama"),
            Backend::LlamaCpp => write!(f, "llama.cpp"),
            Backend::SelfwareNative => write!(f, "selfware-rust-native"),
            Backend::LmStudio => write!(f, "lmstudio"),
            Backend::Unknown(hint) => write!(f, "unknown ({})", hint),
        }
    }
}

/// Model information extracted from the backend.
#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub id: String,
    pub max_model_len: Option<u64>,
    pub raw: Value,
}

/// Results from detecting the backend.
#[derive(Debug)]
struct DetectionResult {
    backend: Backend,
    models: Vec<ModelInfo>,
    endpoint: String,
}

/// Results from the connection test.
#[derive(Debug)]
struct ConnectionTestResult {
    latency: Duration,
    queue_wait_ms: Option<u64>,
    tokens_per_second: Option<f64>,
    tool_calling_works: Option<bool>,
}

// ── Streamed tool-call probe ────────────────────────────────────────────────

/// Verdict of the streamed tool-call probe.
///
/// The probe issues ONE `stream: true` chat-completions request whose payload
/// includes a native tool definition, then inspects the raw streamed body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum StreamToolCallVerdict {
    /// The streamed response delivered a tool call (native `tool_calls` delta
    /// or a text/XML tool call inside streamed content).
    Delivered,
    /// The streaming path failed: transport error, HTTP error, a non-SSE
    /// response to the streamed request, or a stream with no usable
    /// completion chunks for the tool-call payload.
    Broken,
    /// The stream completed healthily but delivered no tool call — the
    /// streaming path works, tool calling on it could not be confirmed.
    NoToolCall,
}

/// Structured result of the streamed tool-call probe.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StreamingToolCallProbe {
    /// Typed verdict (see [`StreamToolCallVerdict`]).
    pub verdict: StreamToolCallVerdict,
    /// Human-readable detail describing what was observed.
    pub detail: String,
}

// ── Server capacity (`/get_server_info`) ────────────────────────────────────

/// Server-level capabilities parsed out of `/get_server_info` (SGLang
/// exposes this route; other OpenAI-compatible backends 404 on it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ServerInfo {
    /// Per-request server context window in tokens (`max_model_len` / `context_length`).
    /// Never populated from `max_total_num_tokens` (which is the shared KV-cache pool).
    pub context_length: Option<u64>,
    /// Which `/get_server_info` key `context_length` came from (`max_model_len` or `context_length`).
    pub context_source: Option<&'static str>,
    /// Shared KV-cache token pool across all concurrent requests (`max_total_num_tokens`).
    pub kv_pool_tokens: Option<u64>,
    /// Concurrent request/stream limit
    /// (`max_running_requests` / `max_streams` / `max_concurrent_requests`).
    pub max_streams: Option<u64>,
    /// Configured tool-call parser name (`tool_call_parser`), if any.
    /// An empty string means the field is present but no parser is set.
    pub tool_call_parser: Option<String>,
}

// ── Structured report ────────────────────────────────────────────────────────

/// Status of an individual doctor check.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum CheckOutcome {
    /// Check passed.
    Pass,
    /// Check produced a warning.
    Warn,
    /// Check failed.
    Fail,
    /// Check was skipped (e.g. endpoint unreachable).
    Skip,
}

impl From<DoctorCheckStatus> for CheckOutcome {
    fn from(s: DoctorCheckStatus) -> Self {
        match s {
            DoctorCheckStatus::Ok => CheckOutcome::Pass,
            DoctorCheckStatus::Warning => CheckOutcome::Warn,
            DoctorCheckStatus::Missing => CheckOutcome::Fail,
        }
    }
}

/// A single check result within the structured doctor report.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorCheckResult {
    /// Human-readable name of the check.
    pub name: String,
    /// Outcome (pass / warn / fail / skip).
    pub status: CheckOutcome,
    /// Detail message.
    pub detail: String,
    /// Optional remediation hint.
    pub fix_hint: Option<String>,
}

/// Structured report returned by [`run_llm_doctor`].
///
/// Contains the outcome of every probe so callers (e.g. JSON mode, CI
/// scripts, programmatic consumers) can inspect the results without parsing
/// human-readable terminal output.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorReport {
    /// Config sanity checks (Step 0).
    pub config_checks: Vec<DoctorCheckResult>,
    /// Endpoint reachability check (Step 1).
    pub endpoint_reachable: Option<DoctorCheckResult>,
    /// Whether the configured model is available on the endpoint.
    pub model_available: Option<DoctorCheckResult>,
    /// Detected backend name (e.g. "vllm", "sglang", "ollama").
    pub backend: Option<String>,
    /// Model IDs listed by the endpoint.
    pub available_models: Vec<String>,
    /// Connection test outcome (Step 5).
    pub connection_test: Option<DoctorCheckResult>,
    /// Connection latency in milliseconds (Step 5).
    pub latency_ms: Option<u64>,
    /// Estimated throughput in tokens/second (Step 5).
    pub tokens_per_second: Option<f64>,
    /// Whether tool calling produced tool_calls (Step 5).
    pub tool_calling_works: Option<bool>,
    /// Result of the streamed tool-call probe (Step 7): one `stream: true`
    /// request whose payload includes a tool call.
    pub streaming_tool_call: Option<StreamingToolCallProbe>,
    /// Capability matrix (Step 7).
    pub capabilities: Vec<DoctorCheckResult>,
    /// `/get_server_info` capacity comparisons vs the configured model (Step 8).
    pub server_capacity_checks: Vec<DoctorCheckResult>,
    /// Active per-workload quota table and the matched profile's measured
    /// endpoint quotas (Step 0b), as display lines.
    pub quota_table: Vec<String>,
    /// Measured 5-stage coding-readiness evidence level (`P0.1`).
    #[serde(default)]
    pub readiness_level: crate::boot::ReadinessEvidenceLevel,
    /// `true` ONLY when `readiness_level` reaches `first_task_verified` with
    /// zero `FAIL`-level checks (`P0.1`).
    #[serde(default)]
    pub coding_ready: bool,
    /// `true` if any check had a FAIL outcome.
    pub had_failures: bool,
}

impl DoctorReport {
    /// Create an empty report.
    fn new() -> Self {
        Self {
            config_checks: Vec::new(),
            endpoint_reachable: None,
            model_available: None,
            backend: None,
            available_models: Vec::new(),
            connection_test: None,
            latency_ms: None,
            tokens_per_second: None,
            tool_calling_works: None,
            streaming_tool_call: None,
            capabilities: Vec::new(),
            server_capacity_checks: Vec::new(),
            quota_table: Vec::new(),
            readiness_level: crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified,
            coding_ready: false,
            had_failures: false,
        }
    }
}

// ── Public entry-point ───────────────────────────────────────────────────────

/// Run the full LLM doctor diagnostic.
///
/// Prints human-readable output to stdout for interactive use (or structured
/// JSON when `output::is_json_mode()` is active) **and** returns a structured
/// [`DoctorReport`] so callers can inspect individual check outcomes.
///
/// Returns `Ok(report)` ONLY when `report.coding_ready` is `true`
/// (`readiness_level == FirstTaskVerified`) and no `FAIL`-level check occurred;
/// otherwise returns `Err(SetupReadinessError)`.
pub async fn run_llm_doctor(config: &Config) -> Result<DoctorReport> {
    run_llm_doctor_with_options(config, false).await
}

/// Variant of [`run_llm_doctor`] supporting `--report-only` (`report_only = true`),
/// which emits the diagnostic report without side-effecting auto-remediation while
/// still propagating non-zero exit codes whenever configuration, safety, or endpoint
/// checks fail (`AGENTS.md` Rule 3).
pub async fn run_llm_doctor_with_options(
    config: &Config,
    _report_only: bool,
) -> Result<DoctorReport> {
    let json_out = crate::output::is_json_mode();
    let (report, had_fail) = Box::pin(run_llm_doctor_inner(config)).await?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&report)?);
    }
    if had_fail {
        if json_out {
            crate::mark_failure_reported();
        }
        if let Some(ref reach) = report.endpoint_reachable {
            if matches!(reach.status, CheckOutcome::Fail) {
                return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                    readiness_level: report.readiness_level.as_str().to_string(),
                    shadowed: false,
                    live_endpoint_failure: true,
                    detail: format!(
                        "LLM endpoint `{}` is unreachable: {}",
                        crate::config::redact_endpoint(&config.endpoint),
                        reach.detail
                    ),
                }));
            }
        }
        let live_failure = report
            .model_available
            .as_ref()
            .is_some_and(|c| matches!(c.status, CheckOutcome::Fail))
            || report
                .connection_test
                .as_ref()
                .is_some_and(|c| matches!(c.status, CheckOutcome::Fail))
            || report
                .capabilities
                .iter()
                .any(|c| matches!(c.status, CheckOutcome::Fail))
            || report
                .server_capacity_checks
                .iter()
                .any(|c| matches!(c.status, CheckOutcome::Fail));
        if !json_out {
            eprintln!(
                "{}",
                "  llm-doctor finished with FAILures — see remediation hints above."
                    .red()
                    .bold()
            );
        }
        let effective_readiness = if live_failure {
            report.readiness_level.as_str().to_string()
        } else {
            crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified
                .as_str()
                .to_string()
        };
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: effective_readiness,
            shadowed: false,
            live_endpoint_failure: live_failure,
            detail: format!(
                "llm-doctor: one or more checks failed (readiness={})",
                report.readiness_level.as_str()
            ),
        }));
    }
    if !report.coding_ready {
        if json_out {
            crate::mark_failure_reported();
        } else {
            eprintln!(
                "{}",
                format!(
                    "  llm-doctor finished at `{}` (coding_ready=false) — see tool-calling and workspace readiness hints above.",
                    report.readiness_level.as_str()
                )
                .yellow()
                .bold()
            );
        }
        let live_probed = report
            .endpoint_reachable
            .as_ref()
            .is_some_and(|c| matches!(c.status, CheckOutcome::Pass));
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: report.readiness_level.as_str().to_string(),
            shadowed: false,
            live_endpoint_failure: live_probed,
            detail: format!(
                "llm-doctor finished at `{}` (coding_ready=false): full coding readiness requires `first_task_verified`.",
                report.readiness_level.as_str()
            ),
        }));
    }
    Ok(report)
}

/// Run the full LLM doctor diagnostic and always return the structured
/// report, even if some checks failed.  The `had_failures` field on the
/// report indicates whether any FAIL-level check was encountered.
pub async fn run_llm_doctor_report(config: &Config) -> Result<DoctorReport> {
    let (report, _) = Box::pin(run_llm_doctor_inner(config)).await?;
    Ok(report)
}

// ── Headless endpoint preflight ─────────────────────────────────────────────

/// One `GET {endpoint}/models`: long enough to reach a loaded local server,
/// short enough that every attempt together costs less than one streaming
/// retry of the agent loop.
const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(5);
const PREFLIGHT_ATTEMPTS: u32 = 3;
const PREFLIGHT_BACKOFF: Duration = Duration::from_millis(500);

/// Escape hatch for the rare backend that refuses `GET /models` at the
/// transport level yet still serves completions. Any non-empty value other
/// than `0` skips the probe.
const PREFLIGHT_SKIP_ENV: &str = "SELFWARE_SKIP_ENDPOINT_PREFLIGHT";

/// Honest verification status of [`EndpointPreflight`] (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointPreflightOutcome {
    /// Endpoint answered a live `GET /models` probe without StubHarness metadata.
    Verified,
    /// Probe was bypassed via `SELFWARE_SKIP_ENDPOINT_PREFLIGHT`; reachability
    /// and model catalog remain unverified (`passed = false`, `preflight_verified = false`).
    SkippedUnverified,
}

impl EndpointPreflightOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::SkippedUnverified => "skipped_unverified",
        }
    }
}

/// What the preflight learned about the configured endpoint.
#[derive(Debug)]
pub struct EndpointPreflight {
    /// Status `GET /models` answered with, or `None` when skipped. Every
    /// status counts as reachable — a 404 only means the backend does not
    /// implement the listing.
    pub status: Option<reqwest::StatusCode>,
    pub models: Vec<ModelInfo>,
    /// Whether the configured model is among the served IDs, matched leniently
    /// the way llm-doctor's "configured model available" check does.
    pub configured_model_listed: bool,
    pub skipped: bool,
    /// `true` ONLY when a live non-stub HTTP response was actually observed;
    /// always `false` when `SELFWARE_SKIP_ENDPOINT_PREFLIGHT` skipped the probe.
    pub passed: bool,
    /// `true` ONLY when `outcome == EndpointPreflightOutcome::Verified` (`!skipped`).
    pub preflight_verified: bool,
    /// Structured verification state (`Verified` vs `SkippedUnverified`).
    pub outcome: EndpointPreflightOutcome,
}

impl EndpointPreflight {
    /// Whether the endpoint preflight actually executed and verified live reachability.
    pub const fn is_verified(&self) -> bool {
        !self.skipped
            && self.passed
            && self.preflight_verified
            && matches!(self.outcome, EndpointPreflightOutcome::Verified)
    }

    /// Honest one-line disclosure when `SELFWARE_SKIP_ENDPOINT_PREFLIGHT` bypassed
    /// the probe so skipped preflights never masquerade as verified success.
    pub fn skip_notice(&self, config: &Config) -> Option<String> {
        if !self.skipped {
            return None;
        }
        Some(format!(
            "endpoint preflight skipped via {} (unverified: `{}` was not probed)",
            PREFLIGHT_SKIP_ENV,
            redact_url_for_display(&config.endpoint),
        ))
    }

    /// A one-line note when the endpoint serves models but not the configured
    /// one. Deliberately a warning and not a failure: backends differ in how
    /// they name a served model, and llm-doctor owns the authoritative check.
    pub fn advisory(&self, config: &Config) -> Option<String> {
        if self.skipped
            || !self.preflight_verified
            || !self.status.is_some_and(|s| s.is_success())
            || self.configured_model_listed
            || self.models.is_empty()
        {
            return None;
        }
        let served: Vec<&str> = self.models.iter().take(5).map(|m| m.id.as_str()).collect();
        let suffix = if self.models.len() > served.len() {
            ", …"
        } else {
            ""
        };
        Some(format!(
            "endpoint `{}` does not list the configured model `{}` (it serves: {}{}) — \
             check the `model` key, or run `selfware llm-doctor` for the full diagnostic",
            redact_url_for_display(&config.endpoint),
            config.model,
            served.join(", "),
            suffix
        ))
    }
}

/// Reachability preflight for the unattended entry points (`run`, `-p`).
///
/// Without it, a backend that is not listening surfaces from inside the agent
/// loop as "Network error: Failed to send streaming request after 5 attempts …
/// Non-streaming fallback request also failed" — a message that names neither
/// the endpoint nor the cause, so a daily timer can fail that way for weeks
/// while looking like a model problem. One listing request before the agent is
/// constructed turns that into a single actionable error.
///
/// Only a TRANSPORT failure is fatal: `reqwest` reports a refused connection,
/// timeout, DNS or TLS failure as an `Err` from `send()`, while every HTTP
/// status arrives as `Ok`. A backend that answers 404 because it does not
/// implement `/models` is therefore reachable and is left to the run itself.
pub async fn preflight_endpoint(config: &Config) -> Result<EndpointPreflight> {
    preflight_endpoint_observed(config, None).await
}

/// Variant of [`preflight_endpoint`] recording every outbound HTTP request attempt
/// in `observer` (`§3.3`).
pub async fn preflight_endpoint_observed(
    config: &Config,
    observer: Option<&crate::boot::endpoint_scout::ProbeTrafficObserver>,
) -> Result<EndpointPreflight> {
    crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        &config.endpoint,
        config.agent.offline_mode,
    )?;

    let skipped = std::env::var(PREFLIGHT_SKIP_ENV)
        .map(|v| {
            let v = v.trim();
            !v.is_empty() && v != "0"
        })
        .unwrap_or(false);
    if skipped {
        return Ok(EndpointPreflight {
            status: None,
            models: Vec::new(),
            configured_model_listed: false,
            skipped: true,
            passed: false,
            preflight_verified: false,
            outcome: EndpointPreflightOutcome::SkippedUnverified,
        });
    }

    let url = format!("{}/models", config.endpoint.trim_end_matches('/'));
    // Reuse the doctor's probe client: it refuses redirects (so a 302 cannot
    // carry a Bearer token off-host) and bypasses system `HTTP_PROXY` for
    // loopback endpoints — which is the whole point when the backend is a
    // local model server.
    let client = build_probe_client(&config.endpoint, PREFLIGHT_TIMEOUT)?;
    let mut last_error = None;
    for attempt in 1..=PREFLIGHT_ATTEMPTS {
        if attempt > 1 {
            tokio::time::sleep(PREFLIGHT_BACKOFF * (attempt - 1)).await;
        }
        if let Some(obs) = observer {
            obs.record_http11_request("GET", &url, None, 0);
        }
        match client.get(&url).send().await {
            Ok(resp) => {
                let status = resp.status();
                // An unparseable body just means there is no listing to advise
                // on; reachability was already established by the response.
                let parsed_body = resp.json::<Value>().await.ok();
                if let Some(ref body) = parsed_body {
                    if crate::boot::model::is_stub_json_value(body) {
                        let safe_endpoint = redact_url_for_display(&config.endpoint);
                        let msg = format!(
                            "LLM endpoint `{}` answered with non-neural StubHarness metadata (`is_stub: true` / `neural_inference: false`).\n\
                             Start a real neural LLM backend (llama-server / vLLM / SGLang / Ollama / LM Studio), or set {}=1 to skip this probe.",
                            safe_endpoint,
                            PREFLIGHT_SKIP_ENV
                        );
                        return Err(anyhow::Error::new(crate::errors::SelfwareError::Api(
                            crate::errors::ApiError::Network(msg),
                        )));
                    }
                }
                let models = parsed_body
                    .map(|body| parse_models(&body))
                    .unwrap_or_default();
                let configured_model_listed = find_matching_model(&models, &config.model).is_some();
                return Ok(EndpointPreflight {
                    status: Some(status),
                    models,
                    configured_model_listed,
                    skipped: false,
                    passed: true,
                    preflight_verified: true,
                    outcome: EndpointPreflightOutcome::Verified,
                });
            }
            Err(e) => last_error = Some(e),
        }
    }

    let last_error = last_error.ok_or_else(|| {
        anyhow::anyhow!("endpoint preflight exhausted its attempts without an error")
    })?;
    let safe_endpoint = redact_url_for_display(&config.endpoint);
    let safe_err = redact_reqwest_error(&last_error, &[&url, &config.endpoint]);
    let msg = format!(
        "LLM endpoint `{}` is unreachable after {} attempts: {}\n\
         No task can run without a model backend. Start the server that should answer \
         there (vLLM / SGLang / Ollama / llama.cpp / LM Studio), or point `endpoint` at \
         one that is listening. `selfware llm-doctor` prints the full diagnostic; \
         {}=1 skips this probe.",
        safe_endpoint, PREFLIGHT_ATTEMPTS, safe_err, PREFLIGHT_SKIP_ENV
    );
    Err(anyhow::Error::new(crate::errors::SelfwareError::Api(
        crate::errors::ApiError::Network(msg),
    )))
}

/// Internal implementation shared by both public entry points.
async fn run_llm_doctor_inner(config: &Config) -> Result<(DoctorReport, bool)> {
    crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        &config.endpoint,
        config.agent.offline_mode,
    )?;
    let mut report = DoctorReport::new();
    if config.endpoint.trim().is_empty() || config.model.trim().is_empty() {
        report.readiness_level = crate::boot::ReadinessEvidenceLevel::Unconfigured;
    } else {
        report.readiness_level = crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified;
    }
    report.coding_ready = false;
    let mut had_fail = false;
    dprintln!();
    dprintln!(
        "{}",
        "╭─────────────────────────────────────────────╮"
            .bold()
            .cyan()
    );
    dprintln!(
        "{}",
        "│         LLM Doctor — Backend Diagnostic     │"
            .bold()
            .cyan()
    );
    dprintln!(
        "{}",
        "╰─────────────────────────────────────────────╯"
            .bold()
            .cyan()
    );
    dprintln!();

    let endpoint = config.endpoint.clone();
    let model_name = config.model.clone();

    // ── Step 0: Config sanity checks (unified [PASS]/[WARN]/[FAIL] format) ──
    dprintln!("{}", "Step 0: Config Sanity".bold().underline());
    for c in config_checks(config) {
        let printed_fail =
            print_unified_check(&c.name, c.status, &c.message, c.fix_hint.as_deref());
        had_fail |= printed_fail;
        report.config_checks.push(DoctorCheckResult {
            name: c.name,
            status: c.status.into(),
            detail: c.message,
            fix_hint: c.fix_hint,
        });
    }
    dprintln!();

    // Quotas this session runs under — the per-workload table (thinking /
    // max_tokens per kind of turn) and the matched profile's measured
    // endpoint quotas. Static config, printed before any probe so it shows
    // even when the endpoint is down.
    let quota_lines = quota_report_lines(config);
    if !quota_lines.is_empty() {
        dprintln!("{}", "Step 0b: Endpoint Quotas".bold().underline());
        for line in &quota_lines {
            dprintln!("  {line}");
        }
        dprintln!();
        report.quota_table = quota_lines;
    }

    // Step 1: Detect Backend
    dprintln!("{}", "Step 1: Detecting Backend".bold().underline());
    let api_key = config.api_key.as_ref().map(|k| k.expose());
    if crate::boot::model::is_boot_server_endpoint(&endpoint)
        && crate::boot::model::active_boot_server_kind()
            == Some(crate::engine::EngineKind::StubHarness)
    {
        let safe_endpoint = redact_url_for_display(&endpoint);
        print_unified_check(
            "endpoint reachable",
            DoctorCheckStatus::Missing,
            &format!(
                "`{}` is backed by non-neural StubHarness (`EngineKind::StubHarness`)",
                safe_endpoint
            ),
            Some("Start a real neural LLM backend (pure-Rust engine / vLLM / SGLang / Ollama / LM Studio)."),
        );
        report.endpoint_reachable = Some(DoctorCheckResult {
            name: "endpoint reachable".to_string(),
            status: CheckOutcome::Fail,
            detail: format!(
                "`{}` is backed by non-neural StubHarness (`EngineKind::StubHarness`)",
                safe_endpoint
            ),
            fix_hint: Some("Start a real neural LLM backend (pure-Rust engine / vLLM / SGLang / Ollama / LM Studio).".to_string()),
        });
        report.readiness_level = crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified;
        report.coding_ready = false;
        report.had_failures = true;
        dprintln!();
        dprintln!("{}", "Step 9: Readiness Evidence".bold().underline());
        print_unified_check(
            "Readiness Evidence",
            CheckOutcome::Warn,
            &format!(
                "{} (coding_ready=false — StubHarness rejected)",
                report.readiness_level.as_str()
            ),
            Some("Full coding readiness requires `first_task_verified` against a real neural backend."),
        );
        dprintln!();
        return Ok((report, true));
    }
    let detection = detect_backend(&endpoint, api_key).await;

    match &detection {
        Ok(det) => {
            let safe_det_endpoint = redact_url_for_display(&det.endpoint);
            print_unified_check(
                "endpoint reachable",
                DoctorCheckStatus::Ok,
                &format!("{} (backend: {})", safe_det_endpoint, det.backend),
                None,
            );
            report.endpoint_reachable = Some(DoctorCheckResult {
                name: "endpoint reachable".to_string(),
                status: CheckOutcome::Pass,
                detail: format!("{} (backend: {})", safe_det_endpoint, det.backend),
                fix_hint: None,
            });
            report.backend = Some(det.backend.to_string());
            report.available_models = det.models.iter().map(|m| m.id.clone()).collect();
            dprintln!(
                "  {} Models available: {}",
                ">>".green(),
                det.models.len().to_string().bright_white()
            );
            const MAX_MODELS_PREVIEW: usize = 12;
            let show_all_models =
                crate::output::is_verbose() || det.models.len() <= MAX_MODELS_PREVIEW;
            for m in det.models.iter().take(if show_all_models {
                det.models.len()
            } else {
                MAX_MODELS_PREVIEW
            }) {
                let ctx = m
                    .max_model_len
                    .map(|l| format!(" (ctx: {})", l))
                    .unwrap_or_default();
                dprintln!("     - {}{}", m.id.bright_white(), ctx.dimmed());
            }
            if !show_all_models {
                dprintln!(
                    "     {} ... and {} more (pass `--verbose` to list all)",
                    "--".dimmed(),
                    det.models.len() - MAX_MODELS_PREVIEW
                );
            }
            // Configured model is in the list?
            let configured_in_list = find_matching_model(&det.models, &model_name).is_some();
            if configured_in_list {
                print_unified_check(
                    "configured model available",
                    DoctorCheckStatus::Ok,
                    &model_name,
                    None,
                );
                report.model_available = Some(DoctorCheckResult {
                    name: "configured model available".to_string(),
                    status: CheckOutcome::Pass,
                    detail: model_name.clone(),
                    fix_hint: None,
                });
            } else {
                had_fail |= print_unified_check(
                    "configured model available",
                    DoctorCheckStatus::Missing,
                    &format!("`{}` is not listed by the endpoint", model_name),
                    Some(
                        "Set selfware.toml `model` to one of the available IDs above, or load that model in your backend.",
                    ),
                );
                report.model_available = Some(DoctorCheckResult {
                    name: "configured model available".to_string(),
                    status: CheckOutcome::Fail,
                    detail: format!("`{}` is not listed by the endpoint", model_name),
                    fix_hint: Some("Set selfware.toml `model` to one of the available IDs above, or load that model in your backend.".to_string()),
                });
            }
        }
        Err(e) => {
            let safe_endpoint = redact_url_for_display(&endpoint);
            let raw_err = e.to_string().replace(&endpoint, &safe_endpoint);
            let scrubbed_err = scrub_configured_api_key_and_secrets(&raw_err, api_key);
            let err_str =
                if scrubbed_err.contains("<!DOCTYPE html") || scrubbed_err.contains("<html") {
                    let prefix = scrubbed_err
                        .split("<!DOCTYPE html")
                        .next()
                        .and_then(|s| s.split("<html").next())
                        .unwrap_or(&scrubbed_err)
                        .trim()
                        .trim_end_matches(':');
                    format!("{prefix} (HTML error page returned by remote proxy/gateway)")
                } else {
                    scrubbed_err
                };
            let is_local_ep = crate::config::is_local_endpoint(&endpoint);
            let fix_hint = if err_str.contains("401")
                || err_str.contains("403")
                || err_str.to_lowercase().contains("unauthorized")
                || err_str.to_lowercase().contains("invalid_api_key")
            {
                "Set `SELFWARE_API_KEY` or run `selfware config set-key` (OS keyring) for this endpoint."
            } else if !is_local_ep {
                "Verify remote endpoint URL/status and network connectivity, or run `selfware guide --use lfm3 --yes` for local inference."
            } else {
                "Start your local LLM backend (or run `selfware guide --use lfm3 --yes` for Selfware's built-in pure-Rust engine) and verify `endpoint` in selfware.toml."
            };
            print_unified_check(
                "endpoint reachable",
                DoctorCheckStatus::Missing,
                &format!("could not reach `{}`: {}", safe_endpoint, err_str),
                Some(fix_hint),
            );
            report.endpoint_reachable = Some(DoctorCheckResult {
                name: "endpoint reachable".to_string(),
                status: CheckOutcome::Fail,
                detail: format!("could not reach `{}`: {}", safe_endpoint, err_str),
                fix_hint: Some(fix_hint.to_string()),
            });
            report.had_failures = true;
            dprintln!();
            dprintln!("{}", "Step 9: Readiness Evidence".bold().underline());
            print_unified_check(
                "Readiness Evidence",
                CheckOutcome::Warn,
                &format!("{} (coding_ready=false)", report.readiness_level.as_str()),
                Some(fix_hint),
            );
            dprintln!();
            // Return the populated report with `had_fail = true` so
            // `run_llm_doctor_report` honors its contract of returning the
            // structured DoctorReport even when the endpoint is unreachable,
            // while `run_llm_doctor` still returns an Err for CLI exit codes.
            return Ok((report, true));
        }
    }
    dprintln!();

    let det = detection.unwrap();
    let matched_model_info = find_matching_model(&det.models, &model_name);
    let server_advertises_vision = matched_model_info.is_some_and(ModelInfo::advertises_vision);

    // Thinking-control support is probed once, right after detection, so the
    // Step 3/6 recommendations and the Step 7 matrix all see the same typed
    // signal without re-issuing the request.
    let thinking_support = probe_thinking_support(&endpoint, &model_name, config).await;

    let native_kv_summary = if det.backend == Backend::SelfwareNative {
        probe_native_health_kv_summary(&endpoint).await
    } else {
        None
    };

    // Step 2: Model Analysis
    dprintln!("{}", "Step 2: Model Analysis".bold().underline());
    analyse_model(&det, config);
    dprintln!();

    // Step 3: Template / Chat Format Check
    dprintln!(
        "{}",
        "Step 3: Template / Chat Format Check".bold().underline()
    );
    check_template(&det, config, thinking_support, native_kv_summary.as_deref());
    dprintln!();

    // Step 4: Capability Assessment
    dprintln!("{}", "Step 4: Capability Assessment".bold().underline());
    let detected_max_ctx = matched_model_info.and_then(|m| m.max_model_len);
    assess_capabilities(
        &model_name,
        config,
        server_advertises_vision,
        detected_max_ctx,
    );
    dprintln!();

    // Step 5: Connection Test
    dprintln!("{}", "Step 5: Connection Test".bold().underline());
    let conn_result = connection_test(&endpoint, &model_name, config).await;
    match &conn_result {
        Ok(res) => {
            let total_ms = res.latency.as_millis() as u64;
            let detail = match res.queue_wait_ms {
                Some(q) if q > 0 => format!(
                    "{}ms ({}ms inference + {}ms queue wait)",
                    total_ms,
                    total_ms.saturating_sub(q),
                    q
                ),
                _ => format!("{}ms", total_ms),
            };
            report.connection_test = Some(DoctorCheckResult {
                name: "connection test".to_string(),
                status: CheckOutcome::Pass,
                detail: detail.clone(),
                fix_hint: None,
            });
            report.latency_ms = Some(total_ms);
            report.tokens_per_second = res.tokens_per_second;
            report.tool_calling_works = res.tool_calling_works;
            dprintln!("  {} Response latency: {}", ">>".green(), detail);
            if let Some(tps) = res.tokens_per_second {
                dprintln!(
                    "  {} Estimated throughput: {:.1} tokens/s",
                    ">>".green(),
                    tps
                );
            }
            match res.tool_calling_works {
                Some(true) => {
                    dprintln!(
                        "  {} Tool calling: {}",
                        ">>".green(),
                        "working".green().bold()
                    );
                }
                Some(false) => {
                    dprintln!(
                        "  {} Tool calling: {}",
                        "!!".yellow(),
                        "not working or unsupported".yellow()
                    );
                }
                None => {
                    dprintln!(
                        "  {} Tool calling: {}",
                        "--".dimmed(),
                        "skipped (could not test)".dimmed()
                    );
                }
            }
        }
        Err(e) => {
            let safe_err = scrub_configured_api_key_and_secrets(&e.to_string(), api_key);
            dprintln!(
                "  {} Connection test failed: {}",
                "!!".red().bold(),
                safe_err.red()
            );
            report.connection_test = Some(DoctorCheckResult {
                name: "connection test".to_string(),
                status: CheckOutcome::Fail,
                detail: safe_err,
                fix_hint: Some(
                    "Check the API key and model configuration in selfware.toml.".to_string(),
                ),
            });
            // A reached-but-failed completion (401 bad key, 500, timeout) is a
            // real failure — the report must not say verified. (Was printed but
            // never OR'd into had_fail; found via `selfware boot` accepting a
            // fake key.)
            had_fail = true;
        }
    }
    dprintln!();

    // Step 6: Recommendations Tree
    dprintln!("{}", "Step 6: Recommendations".bold().underline());
    print_recommendations(
        &det,
        config,
        conn_result.as_ref().ok(),
        thinking_support,
        native_kv_summary.as_deref(),
    );
    dprintln!();

    // Step 7: Capabilities matrix (tools / streaming / thinking / multimodal /
    // streamed tool calling)
    dprintln!("{}", "Step 7: Capabilities Matrix".bold().underline());
    let caps = probe_capabilities(
        &endpoint,
        &model_name,
        config,
        thinking_support,
        server_advertises_vision,
    )
    .await;
    let tools_status = match conn_result
        .as_ref()
        .ok()
        .and_then(|r| r.tool_calling_works)
        .or(caps.tools)
    {
        Some(true) => DoctorCheckStatus::Ok,
        _ => DoctorCheckStatus::Warning,
    };
    let tools_detail = match tools_status {
        DoctorCheckStatus::Ok => "model honored a calculator tool call",
        DoctorCheckStatus::Warning => "model did not produce tool_calls",
        DoctorCheckStatus::Missing => "tool calling probe failed",
    };
    let tools_fix = if tools_status == DoctorCheckStatus::Ok {
        None
    } else {
        Some("vLLM: pass `--enable-auto-tool-choice --tool-call-parser hermes`. SGLang: ensure a tool-aware chat template. Ollama: upgrade to >= 0.5.0.")
    };
    had_fail |= print_unified_check("tool calling", tools_status, tools_detail, tools_fix);
    report.capabilities.push(DoctorCheckResult {
        name: "tool calling".to_string(),
        status: tools_status.into(),
        detail: tools_detail.to_string(),
        fix_hint: tools_fix.map(String::from),
    });

    let streaming_ok = caps.streaming.unwrap_or(false);
    let streaming_status = if streaming_ok {
        DoctorCheckStatus::Ok
    } else {
        DoctorCheckStatus::Warning
    };
    let streaming_detail = if streaming_ok {
        "SSE streaming responded with chunks"
    } else {
        "streaming not available or returned no chunks"
    };
    let streaming_fix = if streaming_ok {
        None
    } else {
        Some("Ensure the backend supports SSE streaming (default for vLLM/SGLang/Ollama). Disable any reverse proxy buffering.")
    };
    had_fail |= print_unified_check(
        "streaming",
        streaming_status,
        streaming_detail,
        streaming_fix,
    );
    report.capabilities.push(DoctorCheckResult {
        name: "streaming".to_string(),
        status: streaming_status.into(),
        detail: streaming_detail.to_string(),
        fix_hint: streaming_fix.map(String::from),
    });

    let thinking_ok = caps.thinking.unwrap_or(false);
    let thinking_status = if thinking_ok {
        DoctorCheckStatus::Ok
    } else {
        DoctorCheckStatus::Warning
    };
    let thinking_detail = if thinking_ok {
        "backend accepts chat_template_kwargs (Qwen-style thinking)"
    } else {
        "chat_template_kwargs not supported (or backend ignored it)"
    };
    let thinking_fix = if thinking_ok {
        None
    } else {
        Some("Required for Qwen3.5 thinking control. Use vLLM/SGLang with a Qwen template, or set `[extra_body] chat_template_kwargs = { enable_thinking = false }` to opt out.")
    };
    had_fail |= print_unified_check(
        "chat_template_kwargs (thinking)",
        thinking_status,
        thinking_detail,
        thinking_fix,
    );
    report.capabilities.push(DoctorCheckResult {
        name: "chat_template_kwargs (thinking)".to_string(),
        status: thinking_status.into(),
        detail: thinking_detail.to_string(),
        fix_hint: thinking_fix.map(String::from),
    });

    let is_expected = expected_visual_processing(&model_name, config, server_advertises_vision);
    let (mm_status, mm_detail, mm_fix) = map_vision_status_and_detail(
        caps.multimodal,
        caps.multimodal_target.as_deref(),
        is_expected,
    );
    let check_name = match &caps.multimodal_target {
        Some(target) => format!("multimodal (vision: {})", target),
        None => "multimodal (vision)".to_string(),
    };
    had_fail |= print_unified_check(
        &check_name,
        mm_status.clone(),
        &mm_detail,
        mm_fix.as_deref(),
    );
    report.capabilities.push(DoctorCheckResult {
        name: check_name,
        status: mm_status,
        detail: mm_detail,
        fix_hint: mm_fix,
    });

    // ── streamed tool-call probe: one `stream: true` request whose payload
    // carries a tool definition, so a server whose streaming path mishandles
    // tool-calling cannot be reported healthy.
    let stream_tc = probe_streaming_tool_call(&endpoint, &model_name, config).await;
    let (stc_status, stc_detail, stc_fix) = match stream_tc.verdict {
        StreamToolCallVerdict::Delivered => (
            DoctorCheckStatus::Ok,
            "streamed request with a tool call delivered the tool call",
            None,
        ),
        StreamToolCallVerdict::Broken => (
            DoctorCheckStatus::Warning,
            "streaming path did not deliver a tool call (no usable SSE completion for the tool-call payload)",
            Some("vLLM: pass `--enable-auto-tool-choice --tool-call-parser hermes`. SGLang: ensure a tool-aware chat template. Check that the proxy does not buffer/convert SSE.")
        ),
        StreamToolCallVerdict::NoToolCall => (
            DoctorCheckStatus::Warning,
            "stream completed but produced no tool call — tool calling on the streaming path not confirmed",
            Some("The streamed request was answered without a tool call. Confirm the backend's chat template supports tool calling and retry.")
        ),
    };
    had_fail |= print_unified_check("streamed tool calling", stc_status, stc_detail, stc_fix);
    report.capabilities.push(DoctorCheckResult {
        name: "streamed tool calling".to_string(),
        status: stc_status.into(),
        detail: stc_detail.to_string(),
        fix_hint: stc_fix.map(String::from),
    });
    report.streaming_tool_call = Some(stream_tc);
    dprintln!();

    // Step 8: Server capacity check — compare `/get_server_info` (SGLang) and
    // `/v1/models` `max_tokens` ceiling metadata against the configured model's
    // needs. Silent when the server reports nothing comparable or satisfies demand.
    let mut capacity_rows = match fetch_server_info(&endpoint, api_key).await {
        Some(info) => server_capacity_checks(&info, config),
        None => Vec::new(),
    };
    if let Some(max_tok_row) = model_max_tokens_capacity_check(matched_model_info, config) {
        capacity_rows.push(max_tok_row);
    }
    if !capacity_rows.is_empty() {
        dprintln!("{}", "Step 8: Server Capacity Check".bold().underline());
        for (name, status, detail, fix_hint) in capacity_rows {
            had_fail |= print_unified_check(&name, status, &detail, fix_hint.as_deref());
            report.server_capacity_checks.push(DoctorCheckResult {
                name,
                status: status.into(),
                detail,
                fix_hint,
            });
        }
        dprintln!();
    }

    // Step 9: Unified 5-stage Readiness Evidence (`P0.1`, `AGENTS.md` Rule 3)
    // - Unreachable / failed connection / unlisted model / StubHarness -> `ConfigWrittenUnverified`
    // - Endpoint reachable & basic completion works, but tool calling warned/failed (`NoToolCall` / `Broken` / `Warn`) -> `EndpointVerified`
    // - Real `ToolRegistry` read-only tool call succeeded -> `ToolUseVerified`
    // - Real `ToolRegistry` read-only workspace task succeeded with grounded summary -> `FirstTaskVerified`
    let matched_served_model = find_matching_model(&det.models, &model_name).map(|m| m.id.clone());
    let basic_tools_ok = tools_status == DoctorCheckStatus::Ok;
    let stream_tools_ok = !config.agent.streaming
        || report
            .streaming_tool_call
            .as_ref()
            .is_some_and(|s| s.verdict == StreamToolCallVerdict::Delivered);

    let mut readiness_note = String::new();
    if conn_result.is_err() || matched_served_model.is_none() {
        report.readiness_level = crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified;
        report.coding_ready = false;
        readiness_note = "completion or model availability failed".to_string();
    } else if !basic_tools_ok || !stream_tools_ok {
        report.readiness_level = crate::boot::ReadinessEvidenceLevel::EndpointVerified;
        report.coding_ready = false;
        readiness_note =
            "endpoint verified, but tool calling warned/failed (never sufficient for coding readiness)"
                .to_string();
    } else if let Some(ref served_id) = matched_served_model {
        let probe_timeout = connection_test_timeout(config);
        match build_probe_client(&endpoint, probe_timeout) {
            Ok(probe_client) => {
                let cwd = std::env::current_dir().ok();
                let safe_api_key = api_key.filter(|_| {
                    let chat_url = format!("{}/chat/completions", endpoint.trim_end_matches('/'));
                    crate::config::api_key::assert_credential_endpoint_safe(&chat_url, true).is_ok()
                });
                let mut stage_notes = Vec::new();
                match Box::pin(
                    crate::boot::wizard::verify_tool_and_first_task_stages_in_workspace_with_client(
                        &probe_client,
                        &endpoint,
                        served_id,
                        safe_api_key,
                        cwd.as_deref(),
                        &mut stage_notes,
                    ),
                )
                .await
                {
                    Err(true) => {
                        report.readiness_level =
                            crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified;
                        report.coding_ready = false;
                        had_fail = true;
                        readiness_note =
                            "rejected non-neural StubHarness during workspace readiness probe"
                                .to_string();
                    }
                    Err(false) | Ok((false, _)) => {
                        report.readiness_level =
                            crate::boot::ReadinessEvidenceLevel::EndpointVerified;
                        report.coding_ready = false;
                        readiness_note = stage_notes.last().cloned().unwrap_or_else(|| {
                            "real ToolRegistry read-only tool call did not succeed".to_string()
                        });
                    }
                    Ok((true, false)) => {
                        report.readiness_level =
                            crate::boot::ReadinessEvidenceLevel::ToolUseVerified;
                        report.coding_ready = false;
                        readiness_note = stage_notes.last().cloned().unwrap_or_else(|| {
                            "ToolRegistry call succeeded, but workspace task summary was ungrounded"
                                .to_string()
                        });
                    }
                    Ok((true, true)) => {
                        let core_config_failed = report
                            .config_checks
                            .iter()
                            .any(|c| matches!(c.status, CheckOutcome::Fail));
                        report.readiness_level =
                            crate::boot::ReadinessEvidenceLevel::FirstTaskVerified;
                        if !core_config_failed {
                            report.coding_ready = true;
                            readiness_note =
                                "endpoint, real ToolRegistry read-only tool call, and grounded workspace task all verified"
                                    .to_string();
                        } else {
                            report.coding_ready = false;
                            readiness_note =
                                "workspace task verified (`first_task_verified`), but one or more FAIL-level config sanity checks remain"
                                    .to_string();
                        }
                    }
                }
            }
            Err(_) => {
                report.readiness_level = crate::boot::ReadinessEvidenceLevel::EndpointVerified;
                report.coding_ready = false;
                readiness_note = "failed to build workspace probe client".to_string();
            }
        }
    }

    dprintln!("{}", "Step 9: Readiness Evidence".bold().underline());
    let readiness_check_outcome = if report.coding_ready {
        CheckOutcome::Pass
    } else {
        CheckOutcome::Warn
    };
    let readiness_detail = if readiness_note.is_empty() {
        format!(
            "{} (coding_ready={})",
            report.readiness_level.as_str(),
            report.coding_ready
        )
    } else {
        format!(
            "{} (coding_ready={}) — {}",
            report.readiness_level.as_str(),
            report.coding_ready,
            readiness_note
        )
    };
    let readiness_fix = if report.coding_ready {
        None
    } else {
        Some("Ensure tool-aware chat templates are enabled on your backend so real read-only ToolRegistry workspace tasks (`directory_tree` / `file_read`) reach `first_task_verified`.")
    };
    print_unified_check(
        "Readiness Evidence",
        readiness_check_outcome,
        &readiness_detail,
        readiness_fix,
    );
    dprintln!();

    report.had_failures = had_fail;

    Ok((report, had_fail))
}

/// Step 0b lines: the active per-workload table, then the matched profile's
/// measured endpoint quotas (labelled `measured:` with their basis).
fn quota_report_lines(config: &Config) -> Vec<String> {
    let mut lines = Vec::new();
    let workloads = crate::config::model_profiles::workload_quota_lines(config);
    if !workloads.is_empty() {
        lines.push("per-turn quotas (workload: thinking, max_tokens [source]):".to_string());
        lines.extend(workloads.into_iter().map(|l| format!("  {l}")));
    }
    let measured = crate::config::model_profiles::measured_quota_lines(config);
    if !measured.is_empty() {
        lines.push(format!(
            "profile {} endpoint quotas:",
            config.matched_profile.as_deref().unwrap_or("?")
        ));
        lines.extend(measured.into_iter().map(|l| format!("  {l}")));
    }
    lines
}

// ── Unified output + capability probe helpers ────────────────────────────────

/// Print a single `[PASS]/[WARN]/[FAIL]` line with optional `How to fix:` hint.
/// Returns `true` if the printed status was a FAIL (so the caller can OR into a
/// `had_fail` flag).
fn print_unified_check(
    name: &str,
    status: impl Into<CheckOutcome>,
    detail: &str,
    fix_hint: Option<&str>,
) -> bool {
    let outcome = status.into();
    let (tag, line) = match outcome {
        CheckOutcome::Pass => (
            "[PASS]".green().bold().to_string(),
            format!("{} — {}", name, detail).green().to_string(),
        ),
        CheckOutcome::Warn => (
            "[WARN]".yellow().bold().to_string(),
            format!("{} — {}", name, detail).yellow().to_string(),
        ),
        CheckOutcome::Fail => (
            "[FAIL]".red().bold().to_string(),
            format!("{} — {}", name, detail).red().to_string(),
        ),
        CheckOutcome::Skip => (
            "[SKIP]".cyan().bold().to_string(),
            format!("{} — {}", name, detail).dimmed().to_string(),
        ),
    };
    dprintln!("  {} {}", tag, line);
    if outcome != CheckOutcome::Pass && outcome != CheckOutcome::Skip {
        if let Some(hint) = fix_hint {
            dprintln!("         {} {}", "How to fix:".bold().cyan(), hint);
        }
    }
    outcome == CheckOutcome::Fail
}

/// Behavioral vision conditioning probe outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisionProbeOutcome {
    /// Control images condition properly on pixel content (e.g. Red for red image, Blue for blue image).
    Conditioned,
    /// Probe outputs fail conditioning: either invariant response to different images or inverted colors.
    Unconditioned,
    /// Probe was inconclusive: empty response, tokens exhausted by reasoning, or non-color answer.
    Inconclusive,
    /// Authentication failed (HTTP 401/403) when reaching the vision endpoint.
    Unauthorized,
    /// Non-success HTTP status (other than 401/403) returned by the vision endpoint (e.g. HTTP 500 engine_error).
    HttpError(u16),
}

/// Capability probe results.
#[derive(Debug, Default, Clone)]
pub(crate) struct Capabilities {
    /// Tool calling worked (populated from Step 5 or fallback probe).
    pub tools: Option<bool>,
    /// Streaming returned at least one SSE chunk (None = not probed).
    pub streaming: Option<bool>,
    /// `chat_template_kwargs` accepted by the backend without error.
    pub thinking: Option<bool>,
    /// Behavioral vision conditioning outcome (None = not probed / non-multimodal model).
    pub multimodal: Option<VisionProbeOutcome>,
    /// Label of the target probed for vision (e.g. "primary model (qwen-vl)" or "model profile 'vision' (qwen-vl)").
    pub multimodal_target: Option<String>,
}

/// Map vision probe outcome into display status, detail message, and optional fix hint.
pub(crate) fn map_vision_status_and_detail(
    outcome: Option<VisionProbeOutcome>,
    target_label: Option<&str>,
    is_vision_expected: bool,
) -> (CheckOutcome, String, Option<String>) {
    match outcome {
        Some(VisionProbeOutcome::Conditioned) => (
            CheckOutcome::Pass,
            match target_label {
                Some(t) => format!(
                    "target {} conditioned on image input (red/blue control probes passed)",
                    t
                ),
                None => "model conditioned on image input (red/blue control probes passed)"
                    .to_string(),
            },
            None,
        ),
        Some(VisionProbeOutcome::Inconclusive) => (
            CheckOutcome::Warn,
            match target_label {
                Some(t) => format!(
                    "vision capability unknown for {} (probe inconclusive or empty response)",
                    t
                ),
                None => "vision capability unknown (probe inconclusive or empty response)"
                    .to_string(),
            },
            Some(
                "Model did not return conclusive color tokens for 1x1 test probes. Multimodal processing may still work for natural images."
                    .to_string(),
            ),
        ),
        Some(VisionProbeOutcome::Unconditioned) => (
            CheckOutcome::Warn,
            match target_label {
                Some(t) => format!(
                    "vision probe on {} failed image conditioning (color invariant or inverted)",
                    t
                ),
                None => "model name suggests vision but behavioral image conditioning failed (color invariant or inverted)"
                    .to_string(),
            },
            Some(
                "Vision endpoint returned unconditioned or inverted responses. Verify server multimodal image pipeline."
                    .to_string(),
            ),
        ),
        Some(VisionProbeOutcome::Unauthorized) => (
            CheckOutcome::Warn,
            match target_label {
                Some(t) => format!(
                    "vision probe for {} failed: authentication error (HTTP 401/403)",
                    t
                ),
                None => "vision probe failed: authentication error (HTTP 401/403)".to_string(),
            },
            Some(
                "Vision endpoint returned 401/403 Unauthorized. Check API key in config or model profile."
                    .to_string(),
            ),
        ),
        Some(VisionProbeOutcome::HttpError(code)) => (
            CheckOutcome::Warn,
            match target_label {
                Some(t) => format!(
                    "vision probe for {} failed: backend returned HTTP {}",
                    t, code
                ),
                None => format!("vision probe failed: backend returned HTTP {}", code),
            },
            Some(format!(
                "Vision endpoint returned HTTP {} on image_url request. Verify backend multimodal processor or disable vision modality.",
                code
            )),
        ),
        None => {
            if is_vision_expected {
                (
                    CheckOutcome::Warn,
                    match target_label {
                        Some(t) => format!(
                            "vision suggested for {} but vision probe was not completed",
                            t
                        ),
                        None => "model or config suggests vision but vision probe was not completed"
                            .to_string(),
                    },
                    Some(
                        "Vision endpoint could not be probed. Verify network connection and model configuration."
                            .to_string(),
                    ),
                )
            } else {
                (
                    CheckOutcome::Skip,
                    "no vision modality configured (text-only model)".to_string(),
                    None,
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisionTarget<'a> {
    pub endpoint: &'a str,
    pub model: &'a str,
    pub api_key: Option<&'a str>,
    pub label: String,
}

fn endpoints_share_host(a: &str, b: &str) -> bool {
    let (Ok(url_a), Ok(url_b)) = (url::Url::parse(a), url::Url::parse(b)) else {
        return false;
    };
    let (Some(host_a), Some(host_b)) = (url_a.host_str(), url_b.host_str()) else {
        return false;
    };
    host_a.eq_ignore_ascii_case(host_b)
        && url_a.port_or_known_default() == url_b.port_or_known_default()
}

pub(crate) fn expected_visual_processing(
    model: &str,
    config: &Config,
    server_advertises_vision: bool,
) -> bool {
    server_advertises_vision || looks_multimodal(model) || is_vision_configured(model, config)
}

#[cfg(test)]
pub(crate) fn resolve_vision_target<'a>(
    model: &'a str,
    config: &'a Config,
) -> Option<VisionTarget<'a>> {
    resolve_vision_target_with_server_metadata(model, config, false)
}

pub(crate) fn resolve_vision_target_with_server_metadata<'a>(
    model: &'a str,
    config: &'a Config,
    server_advertises_vision: bool,
) -> Option<VisionTarget<'a>> {
    // 1. Explicit model profiles take precedence over name heuristics
    if let Some((name, p)) = config.models.iter().find(|(name, p)| {
        p.supports_vision() && (p.model == model || p.model.ends_with(model) || *name == model)
    }) {
        let api_key = p.api_key.as_ref().map(|k| k.expose()).or_else(|| {
            // Keep credentials scoped to their endpoint: only inherit primary key if endpoints share host
            if endpoints_share_host(&p.endpoint, &config.endpoint) {
                config.api_key.as_ref().map(|k| k.expose())
            } else {
                None
            }
        });
        return Some(VisionTarget {
            endpoint: &p.endpoint,
            model: &p.model,
            api_key,
            label: format!("model profile '{}' ({})", name, p.model),
        });
    }

    // 2. Fall back to name-based heuristic or `/v1/models` `modalities`/`capabilities` metadata on primary endpoint
    if looks_multimodal(model) || server_advertises_vision {
        return Some(VisionTarget {
            endpoint: &config.endpoint,
            model,
            api_key: config.api_key.as_ref().map(|k| k.expose()),
            label: format!("primary model ({})", model),
        });
    }

    None
}

/// Strip userinfo, query parameters, and URL fragments before displaying an
/// endpoint or probe URL in diagnostics or errors.
pub(crate) fn redact_url_for_display(raw: &str) -> String {
    let redacted = crate::config::redact_endpoint(raw);
    match redacted.split_once('#') {
        Some((without_fragment, _)) => without_fragment.to_string(),
        None => redacted,
    }
}

/// Format a `reqwest::Error` without leaking userinfo, query-string API keys,
/// or URL fragments attached by `reqwest`'s `Display` implementation.
pub(crate) fn redact_reqwest_error(err: &reqwest::Error, raw_urls: &[&str]) -> String {
    let mut text = err.to_string();
    if let Some(url) = err.url() {
        let raw = url.as_str();
        let redacted = redact_url_for_display(raw);
        text = text.replace(raw, &redacted);
    }
    for raw in raw_urls {
        if !raw.is_empty() {
            let redacted = redact_url_for_display(raw);
            text = text.replace(raw, &redacted);
        }
    }
    crate::safety::redact::redact_secrets(&text).into_owned()
}

/// Build an HTTP client for probing `endpoint`: never follow redirects (so a
/// 302 cannot carry a Bearer token off-host), enforce `https_only` when the
/// configured URL is `https://`, and bypass system `HTTP_PROXY` / `ALL_PROXY`
/// variables when probing a loopback/local endpoint, matching
/// [`crate::api::ApiClient::new`].
pub(crate) fn build_probe_client(endpoint: &str, timeout: Duration) -> Result<Client> {
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(endpoint)?;
    let mut builder = Client::builder()
        .user_agent(concat!("selfware/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if url::Url::parse(endpoint.trim())
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .is_some_and(|h| {
            h == "llm.selfware.design"
                || h.ends_with(".ngrok-free.app")
                || h.ends_with(".ngrok.app")
                || h.ends_with(".ngrok.io")
                || h.ends_with(".ngrok.dev")
                || h.ends_with(".ngrok-free.dev")
        })
    {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::HeaderName::from_static("ngrok-skip-browser-warning"),
            reqwest::header::HeaderValue::from_static("true"),
        );
        builder = builder.default_headers(headers);
    }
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
    builder.build().map_err(anyhow::Error::from)
}

/// Probe whether the backend accepts `chat_template_kwargs` (Qwen-style
/// thinking control). Sends one request with `enable_thinking: false`; a
/// 2xx response means the backend accepts thinking control, a rejection or
/// transport error means it cannot consume it.
async fn probe_thinking_support(endpoint: &str, model: &str, config: &Config) -> Option<bool> {
    let probe_timeout = connection_test_timeout(config);
    let client = match build_probe_client(endpoint, probe_timeout) {
        Ok(c) => c,
        Err(_) => return None,
    };

    let base = endpoint.trim_end_matches('/');
    let url = format!("{}/chat/completions", base);
    let api_key = config.api_key.as_ref().map(|k| k.expose().to_string());

    let body = serde_json::json!({
        "model": model,
        "messages": [{"role": "user", "content": "Reply with the single word: ok"}],
        "max_tokens": 8,
        "temperature": 0.0,
        "chat_template_kwargs": { "enable_thinking": false }
    });
    let mut req = client.post(&url).json(&body);
    if let Some(ref k) = api_key {
        // Don't leak the key over plaintext HTTP to a remote host / userinfo URL.
        if crate::config::api_key::assert_credential_endpoint_safe(&url, true).is_ok() {
            req = req.bearer_auth(k);
        } else {
            eprintln!(
                "  ⚠ not sending API key to unsafe endpoint {}",
                crate::config::redact_endpoint(&url)
            );
        }
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(json) = resp.json::<Value>().await {
                let reasoning_tokens = json
                    .get("usage")
                    .and_then(|u| {
                        u.get("reasoning_tokens")
                            .and_then(|v| v.as_u64())
                            .or_else(|| {
                                u.get("completion_tokens_details")
                                    .and_then(|d| d.get("reasoning_tokens"))
                                    .and_then(|v| v.as_u64())
                            })
                    })
                    .unwrap_or(0);
                let ignored_disable = reasoning_tokens > 0
                    || json
                        .get("choices")
                        .and_then(|c| c.get(0))
                        .is_some_and(|choice| {
                            choice
                                .get("reasoning_content")
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| !s.trim().is_empty())
                                || choice
                                    .get("message")
                                    .and_then(|m| m.get("reasoning_content"))
                                    .and_then(|v| v.as_str())
                                    .is_some_and(|s| !s.trim().is_empty())
                        });
                Some(!ignored_disable)
            } else {
                Some(true)
            }
        }
        Ok(resp) if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 => None,
        Ok(_) => Some(false),
        Err(_) => None,
    }
}

async fn probe_capabilities(
    endpoint: &str,
    model: &str,
    config: &Config,
    thinking_support: Option<bool>,
    server_advertises_vision: bool,
) -> Capabilities {
    let mut caps = Capabilities {
        thinking: thinking_support,
        ..Capabilities::default()
    };
    // Thinking-control signal comes from the probe hoisted to run before
    // Steps 3/6 so the recommendations and the matrix agree.

    let probe_timeout = connection_test_timeout(config);
    let client = match build_probe_client(endpoint, probe_timeout) {
        Ok(c) => c,
        Err(_) => return caps,
    };

    let base = endpoint.trim_end_matches('/');
    let url = format!("{}/chat/completions", base);
    let api_key = config.api_key.as_ref().map(|k| k.expose().to_string());

    // ── streaming probe ──
    let body = serde_json::json!({
        "model": model,
        "messages": [{"role": "user", "content": "Reply with the single word: hi"}],
        "max_tokens": 8,
        "stream": true,
        "temperature": 0.0,
    });
    let mut req = client.post(&url).json(&body);
    if let Some(ref k) = api_key {
        // Don't leak the key over plaintext HTTP to a remote host / userinfo URL.
        if crate::config::api_key::assert_credential_endpoint_safe(&url, true).is_ok() {
            req = req.bearer_auth(k);
        } else {
            eprintln!(
                "  ⚠ not sending API key to unsafe endpoint {}",
                crate::config::redact_endpoint(&url)
            );
        }
    }
    caps.streaming = match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            match read_bounded_sse_stream_body(resp, Duration::from_secs(10)).await {
                Ok(text) => Some(validate_doctor_sse_stream_probe_body(&text)),
                Err(_) => Some(false),
            }
        }
        Ok(resp) if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 => None,
        Ok(_) => Some(false),
        Err(_) => None,
    };

    // ── behavioral vision conditioning probe ──
    if let Some(target) =
        resolve_vision_target_with_server_metadata(model, config, server_advertises_vision)
    {
        if crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            target.endpoint,
            config.agent.offline_mode,
        )
        .is_ok()
        {
            if let Ok(vision_client) = build_probe_client(target.endpoint, probe_timeout) {
                let target_base = target.endpoint.trim_end_matches('/');
                let target_url = format!("{}/chat/completions", target_base);
                caps.multimodal = Some(
                    probe_vision_conditioning(
                        &vision_client,
                        &target_url,
                        target.model,
                        target.api_key,
                    )
                    .await,
                );
                caps.multimodal_target = Some(target.label);
            }
        }
    }

    caps
}

// ── SSE stream validation & streamed tool-call probe ────────────────────────

const MAX_SSE_STREAM_PROBE_BYTES: usize = 64 * 1024;

async fn read_bounded_sse_stream_body(
    mut resp: reqwest::Response,
    chunk_timeout: Duration,
) -> std::result::Result<String, Option<reqwest::Error>> {
    let mut buf = Vec::new();
    while buf.len() < MAX_SSE_STREAM_PROBE_BYTES {
        match tokio::time::timeout(chunk_timeout, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                let take = chunk.len().min(MAX_SSE_STREAM_PROBE_BYTES - buf.len());
                buf.extend_from_slice(&chunk[..take]);
            }
            Ok(Ok(None)) => break,
            Ok(Err(err)) => return Err(Some(err)),
            Err(_) => return Err(None),
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Validate an SSE streaming probe body using the shared [`crate::config::auto_config::validate_sse_stream_probe_body`]
/// parser plus requiring at least one parsed SSE `data:` JSON frame whose `choices`
/// array contains a `delta` object (and zero `"error"` / `StubHarness` frames; `P2-10`).
pub(crate) fn validate_doctor_sse_stream_probe_body(text: &str) -> bool {
    if !crate::config::auto_config::validate_sse_stream_probe_body(text) {
        return false;
    }
    text.lines().any(|raw_line| {
        let Some(rest) = raw_line.trim().strip_prefix("data:") else {
            return false;
        };
        let payload = rest.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return false;
        }
        serde_json::from_str::<Value>(payload)
            .ok()
            .and_then(|v| {
                v.get("choices")?
                    .as_array()?
                    .first()?
                    .get("delta")?
                    .as_object()
                    .map(|_| ())
            })
            .is_some()
    })
}

/// Classify the raw body of a `stream: true` chat-completions response that
/// carried a tool-call payload. Pure so the verdict logic is fixture-testable.
///
/// - Native `tool_calls` deltas or a text/XML tool call inside streamed
///   content → [`StreamToolCallVerdict::Delivered`].
/// - A response with no SSE `data:` events (plain JSON, error payloads, empty
///   bodies) → [`StreamToolCallVerdict::Broken`] — the streaming path did not
///   behave like a streaming endpoint.
/// - A healthy SSE stream whose deltas contain neither a tool call nor
///   parseable tool-call content → [`StreamToolCallVerdict::NoToolCall`].
fn classify_streaming_tool_call_body(body: &str) -> StreamToolCallVerdict {
    // A streamed request must be answered with SSE. A plain JSON body
    // (even one containing tool_calls) means the server ignored `stream`.
    if !body.contains("data:") {
        return StreamToolCallVerdict::Broken;
    }

    let mut content = String::new();
    let mut saw_delta = false;
    let mut native_tool_call_name: Option<String> = None;

    for line in body.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = rest.trim();
        if payload == "[DONE]" {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
        if event.get("error").is_some() || crate::boot::model::is_stub_json_value(&event) {
            return StreamToolCallVerdict::Broken;
        }
        let Some(delta) = event
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|choice| choice.get("delta"))
            .and_then(|d| d.as_object())
        else {
            continue;
        };
        saw_delta = true;
        if let Some(text) = delta.get("content").and_then(|v| v.as_str()) {
            if !text.is_empty() {
                content.push_str(text);
            }
        }
        if let Some(tool_deltas) = delta.get("tool_calls").and_then(|v| v.as_array()) {
            for tc in tool_deltas {
                if let Some(name) = tc
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|n| n.as_str())
                {
                    if !name.is_empty() && native_tool_call_name.is_none() {
                        native_tool_call_name = Some(name.to_string());
                    }
                }
            }
        }
    }

    if native_tool_call_name.is_some() {
        return StreamToolCallVerdict::Delivered;
    }

    if !content.trim().is_empty() {
        // GLM/Qwen and other text-format models emit tool calls as text/XML
        // inside the content field even on the streaming path.
        let parsed = crate::tool_parser::parse_tool_calls(&content);
        if !parsed.tool_calls.is_empty() {
            return StreamToolCallVerdict::Delivered;
        }
        return StreamToolCallVerdict::NoToolCall;
    }

    if saw_delta {
        // Deltas arrived (e.g. role + finish_reason) but no content and no
        // tool call: the stream completed healthily without calling a tool.
        StreamToolCallVerdict::NoToolCall
    } else {
        StreamToolCallVerdict::Broken
    }
}

/// Run the streamed tool-call probe against the configured endpoint: ONE
/// `stream: true` request whose payload includes a native tool definition.
///
/// The probe verifies that the streaming path actually delivers the tool call
/// (native `tool_calls` delta or text/XML tool call in streamed content) and
/// returns a typed verdict; it never reports a healthy stream on a broken
/// tool-calling path.
async fn probe_streaming_tool_call(
    endpoint: &str,
    model: &str,
    config: &Config,
) -> StreamingToolCallProbe {
    let probe_timeout = connection_test_timeout(config);
    let client = match build_probe_client(endpoint, probe_timeout) {
        Ok(c) => c,
        Err(e) => {
            let safe_err = if let Some(re) = e.downcast_ref::<reqwest::Error>() {
                redact_reqwest_error(re, &[endpoint])
            } else {
                crate::observability::telemetry::redact_secrets(&e.to_string())
            };
            return StreamingToolCallProbe {
                verdict: StreamToolCallVerdict::Broken,
                detail: format!("probe client could not be built: {safe_err}"),
            };
        }
    };

    let base = endpoint.trim_end_matches('/');
    let url = format!("{}/chat/completions", base);
    let api_key = config.api_key.as_ref().map(|k| k.expose().to_string());

    let mut body = serde_json::json!({
        "model": model,
        "messages": [
            {
                "role": "system",
                "content": "When a suitable tool is provided, call it instead of answering directly."
            },
            {"role": "user", "content": "What is 2 + 2? Use the calculator tool."}
        ],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "calculator",
                    "description": "Perform arithmetic calculations",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "expression": {
                                "type": "string",
                                "description": "The arithmetic expression to evaluate"
                            }
                        },
                        "required": ["expression"]
                    }
                }
            }
        ],
        "max_tokens": 1024,
        "temperature": 0.0,
        "stream": true
    });
    if let Err(e) = merge_extra_body(
        &mut body,
        config.extra_body.as_ref(),
        "llm doctor streamed tool-call probe",
        Some(&config.endpoint),
    ) {
        return StreamingToolCallProbe {
            verdict: StreamToolCallVerdict::Broken,
            detail: format!("probe payload rejected by config: {e}"),
        };
    }
    if let Some(kwargs) = body
        .get_mut("chat_template_kwargs")
        .and_then(|v| v.as_object_mut())
    {
        kwargs.insert("enable_thinking".to_string(), Value::Bool(false));
    }

    let mut req = client.post(&url).json(&body);
    if let Some(ref key) = api_key {
        // Don't leak the key over plaintext HTTP to a remote host / userinfo URL.
        if crate::config::api_key::assert_credential_endpoint_safe(&url, true).is_ok() {
            req = req.bearer_auth(key);
        } else {
            eprintln!(
                "  ⚠ not sending API key to unsafe endpoint {}",
                crate::config::redact_endpoint(&url)
            );
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let safe_err = redact_reqwest_error(&e, &[&url, endpoint]);
            return StreamingToolCallProbe {
                verdict: StreamToolCallVerdict::Broken,
                detail: format!("stream request failed: {safe_err}"),
            };
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let err_body = resp.text().await.unwrap_or_default();
        return StreamingToolCallProbe {
            verdict: StreamToolCallVerdict::Broken,
            detail: format!(
                "stream request returned HTTP {}: {}",
                status,
                format_redacted_http_error_body(&err_body, api_key.as_deref())
            ),
        };
    }

    let text = match read_bounded_sse_stream_body(resp, probe_timeout).await {
        Ok(t) => t,
        Err(Some(e)) => {
            let safe_err = redact_reqwest_error(&e, &[&url, endpoint]);
            return StreamingToolCallProbe {
                verdict: StreamToolCallVerdict::Broken,
                detail: format!("could not read stream body: {safe_err}"),
            };
        }
        Err(None) => {
            return StreamingToolCallProbe {
                verdict: StreamToolCallVerdict::Broken,
                detail: "timed out reading stream body".to_string(),
            };
        }
    };

    let verdict = classify_streaming_tool_call_body(&text);
    let detail = match verdict {
        StreamToolCallVerdict::Delivered => {
            "streamed request with a tool call delivered the tool call".to_string()
        }
        StreamToolCallVerdict::Broken => {
            "streaming path did not deliver a tool call (no usable SSE completion for the tool-call payload)"
                .to_string()
        }
        StreamToolCallVerdict::NoToolCall => {
            "stream completed but produced no tool call".to_string()
        }
    };
    StreamingToolCallProbe { verdict, detail }
}

/// Check if configuration specifies vision modality for the given model.
pub(crate) fn is_vision_configured(model: &str, config: &Config) -> bool {
    config.models.iter().any(|(name, p)| {
        p.supports_vision() && (p.model == model || p.model.ends_with(model) || name == model)
    })
}

/// Solid 1x1 Red and Blue PNGs (base64) for behavioral vision conditioning verification.
const RED_PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
const BLUE_PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYPgPAAEDAQAIicLsAAAAAElFTkSuQmCC";

/// Behavioral check: evaluate vision outputs on control images, distinguishing
/// between conditioned responses, invariant/inverted unconditioned failures, and
/// inconclusive/empty outputs.
pub(crate) fn evaluate_vision_responses(
    red_resp: Option<&str>,
    blue_resp: Option<&str>,
) -> VisionProbeOutcome {
    let (Some(red), Some(blue)) = (red_resp, blue_resp) else {
        return VisionProbeOutcome::Inconclusive;
    };
    let r_lower = red.trim().to_lowercase();
    let b_lower = blue.trim().to_lowercase();

    if r_lower.is_empty() || b_lower.is_empty() {
        return VisionProbeOutcome::Inconclusive;
    }

    // If both return identical text (e.g. invariant "White" or "ok"), image conditioning is broken.
    if r_lower == b_lower {
        return VisionProbeOutcome::Unconditioned;
    }

    let red_has_red = r_lower.contains("red");
    let red_has_blue = r_lower.contains("blue");
    let blue_has_blue = b_lower.contains("blue");
    let blue_has_red = b_lower.contains("red");

    if red_has_red && !red_has_blue && blue_has_blue && !blue_has_red {
        VisionProbeOutcome::Conditioned
    } else if (red_has_blue && !red_has_red) || (blue_has_red && !blue_has_blue) {
        // Inverted colors / color swap
        VisionProbeOutcome::Unconditioned
    } else if !red_has_red && !red_has_blue && !blue_has_blue && !blue_has_red {
        // Neither color token detected (empty, exhausted tokens, or irrelevant response)
        VisionProbeOutcome::Inconclusive
    } else {
        VisionProbeOutcome::Unconditioned
    }
}

#[allow(dead_code)]
pub(crate) fn verify_vision_responses(red_resp: Option<&str>, blue_resp: Option<&str>) -> bool {
    evaluate_vision_responses(red_resp, blue_resp) == VisionProbeOutcome::Conditioned
}

async fn probe_vision_conditioning(
    client: &Client,
    url: &str,
    model: &str,
    api_key: Option<&str>,
) -> VisionProbeOutcome {
    let send_probe = |b64: &'static str| {
        let body = serde_json::json!({
            "model": model,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {
                            "type": "text",
                            "text": "What color is this image? Reply with only one word: red or blue."
                        },
                        {
                            "type": "image_url",
                            "image_url": {
                                "url": format!("data:image/png;base64,{}", b64)
                            }
                        }
                    ]
                }
            ],
            "max_tokens": 64,
            "temperature": 0.0,
            "chat_template_kwargs": {
                "enable_thinking": false
            }
        });
        let mut req = client.post(url).json(&body);
        if let Some(k) = api_key {
            if crate::config::api_key::assert_credential_endpoint_safe(url, true).is_ok() {
                req = req.bearer_auth(k);
            } else {
                eprintln!(
                    "  ⚠ not sending API key to unsafe endpoint {}",
                    crate::config::redact_endpoint(url)
                );
            }
        }
        req
    };

    let red_res = match send_probe(RED_PNG_B64).send().await {
        Ok(resp) if resp.status().is_success() => {
            resp.json::<serde_json::Value>().await.ok().and_then(|j| {
                let msg = j
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("message"));
                let content = msg.and_then(|m| m.get("content")).and_then(|v| v.as_str());
                content
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        msg.and_then(|m| m.get("reasoning_content"))
                            .and_then(|v| v.as_str())
                    })
                    .map(String::from)
            })
        }
        Ok(resp)
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED
                || resp.status() == reqwest::StatusCode::FORBIDDEN =>
        {
            eprintln!(
                "  ⚠ vision probe: unauthorized (HTTP {}) — check API key",
                resp.status()
            );
            return VisionProbeOutcome::Unauthorized;
        }
        Ok(resp) => {
            let code = resp.status().as_u16();
            eprintln!(
                "  ⚠ vision probe: backend returned HTTP {} on image request",
                resp.status()
            );
            return VisionProbeOutcome::HttpError(code);
        }
        Err(_) => None,
    };

    let blue_res = match send_probe(BLUE_PNG_B64).send().await {
        Ok(resp) if resp.status().is_success() => {
            resp.json::<serde_json::Value>().await.ok().and_then(|j| {
                let msg = j
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("message"));
                let content = msg.and_then(|m| m.get("content")).and_then(|v| v.as_str());
                content
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        msg.and_then(|m| m.get("reasoning_content"))
                            .and_then(|v| v.as_str())
                    })
                    .map(String::from)
            })
        }
        Ok(resp)
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED
                || resp.status() == reqwest::StatusCode::FORBIDDEN =>
        {
            eprintln!(
                "  ⚠ vision probe: unauthorized (HTTP {}) — check API key",
                resp.status()
            );
            return VisionProbeOutcome::Unauthorized;
        }
        Ok(resp) => {
            let code = resp.status().as_u16();
            eprintln!(
                "  ⚠ vision probe: backend returned HTTP {} on image request",
                resp.status()
            );
            return VisionProbeOutcome::HttpError(code);
        }
        Err(_) => None,
    };

    evaluate_vision_responses(red_res.as_deref(), blue_res.as_deref())
}

/// Heuristic: does the model name suggest vision-language capabilities?
pub(crate) fn looks_multimodal(model: &str) -> bool {
    let l = model.to_lowercase();
    let l_no_vllm = l.replace("vllm", "");
    l_no_vllm.contains("vl")
        || l.contains("vision")
        || l.contains("llava")
        || l.contains("multimodal")
        || l.contains("kimi")
        || l.contains("gemini")
        || l.contains("gpt-4o")
        || l.contains("claude-3")
        || l.contains("qvq")
        || l.contains("122b") // selfware-hosted Qwen3.5-VL family commonly uses this size tag
}

// ── Server capacity (`/get_server_info`) helpers ────────────────────────────

/// Pick the first present numeric field from the object.
fn first_u64(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| obj.get(*key).and_then(|v| v.as_u64()))
}

/// Parse SGLang `/get_server_info` body into typed server capabilities.
/// Unknown/missing fields stay `None`; a body that is not JSON yields the
/// default (all-`None`) struct.
fn parse_server_info(body: &str) -> ServerInfo {
    let Ok(json) = serde_json::from_str::<Value>(body) else {
        return ServerInfo::default();
    };
    let Some(obj) = json.as_object() else {
        return ServerInfo::default();
    };
    const WINDOW_KEYS: [&str; 2] = ["max_model_len", "context_length"];
    let context_source = WINDOW_KEYS
        .iter()
        .copied()
        .find(|k| obj.get(*k).and_then(|v| v.as_u64()).is_some());
    ServerInfo {
        context_length: first_u64(obj, &WINDOW_KEYS),
        context_source,
        kv_pool_tokens: obj.get("max_total_num_tokens").and_then(|v| v.as_u64()),
        max_streams: first_u64(
            obj,
            &[
                "max_running_requests",
                "max_streams",
                "max_concurrent_requests",
            ],
        ),
        tool_call_parser: obj
            .get("tool_call_parser")
            .and_then(|v| v.as_str())
            .map(String::from),
    }
}

/// Fetch `/get_server_info` (SGLang) and parse it. Returns `None` when the
/// route is missing (404 — non-SGLang backend), unreachable, or not JSON.
async fn fetch_server_info(endpoint: &str, api_key: Option<&str>) -> Option<ServerInfo> {
    let base = endpoint.trim_end_matches('/');
    let base_no_v1 = base.trim_end_matches("/v1");
    let url = format!("{}/get_server_info", base_no_v1);

    let client = build_probe_client(endpoint, HTTP_TIMEOUT).ok()?;
    let mut req = client.get(&url);
    if let Some(key) = api_key {
        if crate::config::api_key::assert_credential_endpoint_safe(&url, true).is_ok() {
            req = req.bearer_auth(key);
        }
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    Some(parse_server_info(&text))
}

/// Effective native-function-calling flag for the primary model, mirroring
/// `crate::api::client`'s profile resolution.
fn effective_native_fc(config: &Config) -> bool {
    config
        .resolve_model(None)
        .map_or(config.agent.native_function_calling, |profile| {
            profile.effective_native_function_calling(config.agent.native_function_calling)
        })
}

/// Name where a `/get_server_info` token figure came from, so it cannot be
/// confused with the `/models` context length shown in Step 2.
pub(crate) fn server_context_source_label(key: Option<&str>) -> String {
    match key {
        Some("max_total_num_tokens") => {
            "(get_server_info max_total_num_tokens: KV-cache pool shared by all requests, not the per-request window)".to_string()
        }
        Some(k) => format!("(get_server_info {k})"),
        None => "(get_server_info)".to_string(),
    }
}

/// Compare `/get_server_info` capabilities against the configured model's
/// needs. Pure: returns typed check rows only for demands the config
/// actually has, so a report stays silent when the server satisfies the
/// model or reports nothing comparable.
fn server_capacity_checks(
    info: &ServerInfo,
    config: &Config,
) -> Vec<(String, DoctorCheckStatus, String, Option<String>)> {
    let mut rows = Vec::new();

    // Per-request server context window vs configured context_length.
    if let Some(server_ctx) = info.context_length {
        let server_ctx = server_ctx as usize;
        let source = server_context_source_label(info.context_source);
        if server_ctx < config.context_length {
            rows.push((
                "server context window (get_server_info)".to_string(),
                DoctorCheckStatus::Warning,
                format!(
                    "server {server_ctx} tokens {source} < configured context_length {}",
                    config.context_length
                ),
                Some(
                    "Raise the backend's context limit (sglang --context-length / vLLM --max-model-len) or lower selfware.toml\n\
                     context_length to fit the server window."
                        .to_string(),
                ),
            ));
        } else {
            rows.push((
                "server context window (get_server_info)".to_string(),
                DoctorCheckStatus::Ok,
                format!(
                    "server {server_ctx} tokens {source} >= configured context_length {}",
                    config.context_length
                ),
                None,
            ));
        }
    }

    // Shared KV-cache token pool (`max_total_num_tokens`): warn only when the
    // entire pool cannot even hold a single configured `context_length` request;
    // never emit a green "server context window" badge for the shared pool.
    if let Some(pool_tokens) = info.kv_pool_tokens {
        let pool_tokens = pool_tokens as usize;
        let pool_source = server_context_source_label(Some("max_total_num_tokens"));
        if pool_tokens < config.context_length {
            rows.push((
                "server KV-cache token pool (get_server_info)".to_string(),
                DoctorCheckStatus::Warning,
                format!(
                    "server KV-cache pool {pool_tokens} tokens {pool_source} < configured context_length {}",
                    config.context_length
                ),
                Some(
                    "Raise the server's KV-cache pool (`--mem-fraction-static` / `--max-total-tokens`) or lower selfware.toml\n\
                     context_length so a full request fits inside the KV pool."
                        .to_string(),
                ),
            ));
        }
    }

    // Server concurrent-stream limit vs selfware's own streaming demand.
    // Only relevant while streaming is enabled.
    if config.agent.streaming {
        if let Some(server_streams) = info.max_streams {
            let cfg_streams = config.concurrency.max_streams as u64;
            if server_streams == 0 || server_streams < cfg_streams {
                rows.push((
                    "server stream capacity (get_server_info)".to_string(),
                    DoctorCheckStatus::Warning,
                    format!(
                        "server max concurrent streams {server_streams} < selfware [concurrency] max_streams {cfg_streams}",
                    ),
                    Some(
                        "Raise the server's request limit (sglang --max-running-requests) or lower [concurrency] max_streams in selfware.toml."
                            .to_string(),
                    ),
                ));
            } else {
                rows.push((
                    "server stream capacity (get_server_info)".to_string(),
                    DoctorCheckStatus::Ok,
                    format!(
                        "server concurrent stream capacity {server_streams} >= selfware [concurrency] max_streams {cfg_streams}",
                    ),
                    None,
                ));
            }
        }
    }

    // Server tool-call parser vs native function calling in config.
    if effective_native_fc(config) {
        let parser_ok = info
            .tool_call_parser
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty());
        if parser_ok {
            rows.push((
                "server tool-call parser (get_server_info)".to_string(),
                DoctorCheckStatus::Ok,
                format!(
                    "server tool-call parser '{}' supports native function calling",
                    info.tool_call_parser.as_deref().unwrap_or("")
                ),
                None,
            ));
        } else {
            rows.push((
                "server tool-call parser (get_server_info)".to_string(),
                DoctorCheckStatus::Warning,
                "config uses native function calling but the server reports no tool-call parser"
                    .to_string(),
                Some(
                    "sglang: start with `--tool-call-parser` (e.g. `--tool-call-parser qwen` / `hermes`).\n\
                     vLLM: pass `--enable-auto-tool-choice --tool-call-parser hermes`."
                        .to_string(),
                ),
            ));
        }
    }

    rows
}

/// Compare the matched `/v1/models` entry's advertised per-request `max_tokens`
/// ceiling (e.g. Colibri advertising `"max_tokens": 32768` while `[profile: deepseek-v4]`
/// configures `max_tokens = 65536`) against `config.max_tokens`.
///
/// Surfaces an honest advisory `Warning` in Step 8 when `config.max_tokens`
/// exceeds the server's advertised `max_tokens`, without failing readiness.
pub(crate) fn model_max_tokens_capacity_check(
    matched_model: Option<&ModelInfo>,
    config: &Config,
) -> Option<(String, DoctorCheckStatus, String, Option<String>)> {
    let model = matched_model?;
    let server_max_tokens = model.advertised_max_tokens()?;
    if config.max_tokens <= server_max_tokens as usize {
        return None;
    }
    Some((
        "server max_tokens ceiling (/v1/models)".to_string(),
        DoctorCheckStatus::Warning,
        format!(
            "configured max_tokens {} exceeds server-advertised max_tokens {} for `{}` (/v1/models) — requests above {} completion tokens may be clamped or rejected",
            config.max_tokens, server_max_tokens, model.id, server_max_tokens
        ),
        Some(format!(
            "Lower `max_tokens = {server_max_tokens}` in selfware.toml (or workload profile) to match the server ceiling, or raise the server's per-request max_tokens limit."
        )),
    ))
}

// ── Step 1 implementation ────────────────────────────────────────────────────

async fn detect_backend(endpoint: &str, api_key: Option<&str>) -> Result<DetectionResult> {
    let client = build_probe_client(endpoint, HTTP_TIMEOUT)?;

    // Strip trailing /v1 for base URL probes
    let base = endpoint.trim_end_matches('/');
    let base_no_v1 = base.trim_end_matches("/v1");

    // Try /v1/models (OpenAI-compatible)
    let models_url = format!("{}/models", base);
    let safe_models_url = redact_url_for_display(&models_url);
    let mut req = client.get(&models_url);
    if let Some(key) = api_key {
        if crate::config::api_key::assert_credential_endpoint_safe(&models_url, true).is_ok() {
            req = req.bearer_auth(key);
        } else {
            eprintln!("  ⚠ not sending API key to unsafe endpoint {safe_models_url}");
        }
    }
    let resp = req.send().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to connect to {}: {}",
            safe_models_url,
            redact_reqwest_error(&e, &[&models_url, endpoint])
        )
    })?;

    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        if err_body.trim().is_empty() {
            anyhow::bail!(
                "Endpoint returned HTTP {} for GET {}",
                status,
                safe_models_url
            );
        }
        let safe_snippet = format_redacted_http_error_body(&err_body, api_key);
        anyhow::bail!(
            "Endpoint returned HTTP {} for GET {}: {}",
            status,
            safe_models_url,
            safe_snippet
        );
    }

    // Snapshot interesting response headers BEFORE consuming the body. Backends
    // like vLLM, SGLang, and LM Studio ship distinctive headers we can use for
    // identification even if the JSON body is generic OpenAI-compatible.
    let mut header_blob = String::new();
    for (name, value) in resp.headers().iter() {
        if let Ok(v) = value.to_str() {
            header_blob.push_str(&format!("{}: {}\n", name.as_str().to_lowercase(), v));
        }
    }

    let body: Value = resp.json().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to parse /models response from {}: {}",
            safe_models_url,
            redact_reqwest_error(&e, &[&models_url, endpoint])
        )
    })?;
    if crate::boot::model::is_stub_json_value(&body) {
        anyhow::bail!(
            "Endpoint {} answered with non-neural StubHarness metadata (`is_stub: true` / `neural_inference: false`)",
            safe_models_url
        );
    }

    // Parse model list
    let mut models = parse_models(&body);

    // Header-first detection (cheap), falling back to active probes.
    let backend = match detect_backend_from_headers(&header_blob, &body) {
        Some(b) => b,
        None => identify_backend(&client, base_no_v1, &body, api_key).await,
    };

    // For llama.cpp, `/v1/models` exposes `meta.n_ctx_train` (the training window,
    // e.g. 262144 for LFM3) whereas `/props` exposes `default_generation_settings.n_ctx`
    // (the active `-c` server window, e.g. 65536 / 131072 / 262144). Prefer `/props`
    // when available so Step 1/2/6 report the active server KV allocation.
    if backend == Backend::LlamaCpp {
        if let Some(active_ctx) = fetch_llama_props_n_ctx(&client, base_no_v1, api_key).await {
            for m in &mut models {
                m.max_model_len = Some(active_ctx);
            }
        }
    }

    Ok(DetectionResult {
        backend,
        models,
        endpoint: endpoint.to_string(),
    })
}

async fn fetch_llama_props_n_ctx(
    client: &Client,
    base_url: &str,
    api_key: Option<&str>,
) -> Option<u64> {
    let props_url = format!("{}/props", base_url.trim_end_matches('/'));
    let mut req = client.get(&props_url).timeout(HTTP_TIMEOUT);
    if let Some(key) = api_key {
        if crate::config::api_key::assert_credential_endpoint_safe(&props_url, true).is_ok() {
            req = req.bearer_auth(key);
        }
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json = resp.json::<Value>().await.ok()?;
    crate::boot::model::extract_llama_props_n_ctx(&json).map(|v| v as u64)
}

/// Try to identify the backend purely from response headers / body contents,
/// without making additional probe requests. Returns `None` if no signal is
/// found — the caller will fall back to active probing.
fn detect_backend_from_headers(header_blob: &str, models_body: &Value) -> Option<Backend> {
    let lower = header_blob.to_lowercase();
    if lower.contains("server: colibri") || lower.contains("x-colibri") {
        return Some(Backend::Colibri);
    }
    if lower.contains("x-vllm-version") || lower.contains("server: vllm") {
        return Some(Backend::Vllm);
    }
    if lower.contains("x-sglang-version") || lower.contains("server: sglang") {
        return Some(Backend::Sglang);
    }
    if lower.contains("server: ollama") {
        return Some(Backend::Ollama);
    }
    if lower.contains("server: llama.cpp") || lower.contains("server: llama-cpp") {
        return Some(Backend::LlamaCpp);
    }
    if lower.contains("server: lm-studio") || lower.contains("lm-studio") {
        return Some(Backend::LmStudio);
    }

    // Inspect served-model-name field (vLLM) or "lm-studio" model IDs.
    if let Some(data) = models_body.get("data").and_then(|d| d.as_array()) {
        for item in data {
            let raw = item.to_string().to_lowercase();
            if raw.contains("served-model-name") || raw.contains("served_model_name") {
                // SGLang/vLLM both use this; prefer not to disambiguate here.
                if raw.contains("sglang") {
                    return Some(Backend::Sglang);
                }
                if raw.contains("vllm") {
                    return Some(Backend::Vllm);
                }
            }
            if raw.contains("lm-studio") || raw.contains("lmstudio") {
                return Some(Backend::LmStudio);
            }
        }
    }

    None
}

fn json_value_indicates_vision(val: &Value) -> bool {
    let token_is_vision = |s: &str| {
        let t = s.trim();
        t.eq_ignore_ascii_case("vision")
            || t.eq_ignore_ascii_case("image")
            || t.eq_ignore_ascii_case("images")
            || t.eq_ignore_ascii_case("image_url")
            || t.eq_ignore_ascii_case("multimodal")
    };
    match val {
        Value::Array(items) => items
            .iter()
            .any(|item| item.as_str().is_some_and(token_is_vision)),
        Value::Object(map) => {
            map.iter()
                .any(|(k, v)| token_is_vision(k) && v.as_bool() == Some(true))
                || map.get("input").is_some_and(json_value_indicates_vision)
                || map
                    .get("input_modalities")
                    .is_some_and(json_value_indicates_vision)
        }
        Value::String(s) => s.split(['+', ',', '/', ' ']).any(token_is_vision),
        _ => false,
    }
}

impl ModelInfo {
    /// Training context metadata (`meta.n_ctx_train`), kept separate from active
    /// served per-request `max_model_len` / `/props` `n_ctx`.
    pub fn n_ctx_train(&self) -> Option<u64> {
        self.raw
            .get("meta")
            .and_then(|m| m.get("n_ctx_train"))
            .and_then(|v| v.as_u64())
    }

    /// Per-request completion token ceiling advertised on `/v1/models`
    /// (`max_tokens`, `max_completion_tokens`, or `max_output_tokens`).
    pub fn advertised_max_tokens(&self) -> Option<u64> {
        self.raw
            .get("max_tokens")
            .and_then(|v| v.as_u64())
            .or_else(|| {
                self.raw
                    .get("max_completion_tokens")
                    .and_then(|v| v.as_u64())
            })
            .or_else(|| self.raw.get("max_output_tokens").and_then(|v| v.as_u64()))
            .filter(|&n| n > 0)
    }

    /// Whether `/v1/models` explicitly advertises vision/image support for this
    /// model via `"modalities"` or `"capabilities"` metadata.
    pub fn advertises_vision(&self) -> bool {
        [
            self.raw.get("modalities"),
            self.raw.get("capabilities"),
            self.raw.get("input_modalities"),
            self.raw.get("meta").and_then(|m| m.get("modalities")),
            self.raw.get("meta").and_then(|m| m.get("capabilities")),
            self.raw
                .get("architecture")
                .and_then(|a| a.get("input_modalities")),
            self.raw.get("architecture").and_then(|a| a.get("modality")),
        ]
        .into_iter()
        .flatten()
        .any(json_value_indicates_vision)
    }
}

fn parse_models(body: &Value) -> Vec<ModelInfo> {
    let mut models = Vec::new();
    if crate::boot::model::is_stub_json_value(body) {
        return models;
    }

    if let Some(data) = body.get("data").and_then(|d| d.as_array()) {
        for item in data {
            if crate::boot::model::is_stub_json_value(item) {
                continue;
            }
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();

            // Active per-request context window only (`max_model_len`, `context_length`,
            // `meta.n_ctx`, `max_tokens`); never treat `meta.n_ctx_train` as live capacity.
            let max_model_len = item
                .get("max_model_len")
                .and_then(|v| v.as_u64())
                .or_else(|| item.get("context_length").and_then(|v| v.as_u64()))
                .or_else(|| {
                    item.get("meta")
                        .and_then(|m| m.get("n_ctx"))
                        .and_then(|v| v.as_u64())
                })
                .or_else(|| item.get("max_tokens").and_then(|v| v.as_u64()));

            models.push(ModelInfo {
                id,
                max_model_len,
                raw: item.clone(),
            });
        }
    }

    models
}

async fn identify_backend(
    client: &Client,
    base_url: &str,
    models_body: &Value,
    api_key: Option<&str>,
) -> Backend {
    let attach_auth = |req: reqwest::RequestBuilder, url: &str| -> reqwest::RequestBuilder {
        if let Some(key) = api_key {
            if crate::config::api_key::assert_credential_endpoint_safe(url, true).is_ok() {
                return req.bearer_auth(key);
            }
        }
        req
    };

    // Check for sglang-specific endpoint: /get_server_info
    let sglang_url = format!("{}/get_server_info", base_url);
    if let Ok(resp) = attach_auth(client.get(&sglang_url), &sglang_url)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(body) = resp.text().await {
                if crate::config::is_sglang_server_info_body(&body) {
                    return Backend::Sglang;
                }
            }
        }
    }

    // Check for vllm-specific: /version or model metadata containing "vllm"
    let vllm_url = format!("{}/version", base_url);
    if let Ok(resp) = attach_auth(client.get(&vllm_url), &vllm_url)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(body) = resp.text().await {
                let lower = body.to_lowercase();
                if lower.contains("vllm") {
                    return Backend::Vllm;
                }
            }
        }
    }

    // Check for Ollama: /api/tags endpoint
    let ollama_url = format!("{}/api/tags", base_url);
    if let Ok(resp) = attach_auth(client.get(&ollama_url), &ollama_url)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(tags_json) = resp.json::<Value>().await {
                if !crate::boot::model::is_stub_json_value(&tags_json) {
                    return Backend::Ollama;
                }
            }
        }
    }

    // Check for LM Studio: typically has "lm-studio" or "lmstudio" in headers or model IDs
    if let Some(data) = models_body.get("data").and_then(|d| d.as_array()) {
        for item in data {
            let raw = item.to_string().to_lowercase();
            if raw.contains("lm-studio") || raw.contains("lmstudio") {
                return Backend::LmStudio;
            }
        }
    }

    // Check for llama.cpp: /health endpoint with llama.cpp specific fields
    let llama_url = format!("{}/health", base_url);
    if let Ok(resp) = attach_auth(client.get(&llama_url), &llama_url)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(body) = resp.text().await {
                if !crate::boot::model::is_stub_health_json(&body) {
                    let lower = body.to_lowercase();
                    if lower.contains(crate::engine::native_server::NATIVE_ENGINE_LABEL) {
                        return Backend::SelfwareNative;
                    }
                    if lower.contains("slots") || lower.contains("llama") {
                        return Backend::LlamaCpp;
                    }
                }
            }
        }
    }

    // Check /v1/models response for owned_by hints
    if let Some(data) = models_body.get("data").and_then(|d| d.as_array()) {
        for item in data {
            if let Some(owned_by) = item.get("owned_by").and_then(|v| v.as_str()) {
                let lower = owned_by.to_lowercase();
                if lower.contains(crate::engine::native_server::NATIVE_ENGINE_LABEL) {
                    return Backend::SelfwareNative;
                }
                if lower.contains("vllm") {
                    return Backend::Vllm;
                }
                if lower.contains("llamacpp") || lower.contains("llama.cpp") {
                    return Backend::LlamaCpp;
                }
            }
        }
    }

    Backend::Unknown("OpenAI-compatible".to_string())
}

// ── Step 2 implementation ────────────────────────────────────────────────────

fn strip_model_namespace(id: &str) -> Option<&str> {
    let (_, tail) = id.trim().rsplit_once('/')?;
    (!tail.is_empty()).then_some(tail)
}

pub(crate) fn find_matching_model<'a>(
    models: &'a [ModelInfo],
    configured_model: &str,
) -> Option<&'a ModelInfo> {
    let configured = configured_model.trim();
    if configured.is_empty() {
        return None;
    }
    models
        .iter()
        .find(|m| m.id.trim() == configured)
        .or_else(|| {
            models
                .iter()
                .find(|m| m.id.trim().eq_ignore_ascii_case(configured))
        })
        .or_else(|| {
            models.iter().find(|m| {
                match (
                    strip_model_namespace(m.id.trim()),
                    strip_model_namespace(configured),
                ) {
                    (Some(served_base), None) => served_base.eq_ignore_ascii_case(configured),
                    (None, Some(cfg_base)) => m.id.trim().eq_ignore_ascii_case(cfg_base),
                    _ => false,
                }
            })
        })
        .or_else(|| {
            let cfg_spec = crate::boot::model::find_boot_model_spec(configured)?;
            models.iter().find(|m| {
                crate::boot::model::find_boot_model_spec(m.id.trim())
                    .is_some_and(|served_spec| served_spec.id == cfg_spec.id)
            })
        })
}

fn analyse_model(det: &DetectionResult, config: &Config) {
    let configured_model = config.model.as_str();

    // Try to find the configured model in the list (prefer exact match over prefix/substring)
    let matching = find_matching_model(&det.models, configured_model);

    let is_qwen35 = is_qwen35_model(configured_model);

    if let Some(model) = matching {
        dprintln!(
            "  {} Configured model found: {}",
            "ok".green().bold(),
            model.id.bright_white()
        );
        dprintln!(
            "  {} Selfware context_length (config): {} tokens",
            ">>".green(),
            config.context_length.to_string().bright_white()
        );
        let mem = crate::boot::model::measure_memory_snapshot();
        dprintln!(
            "  {} Memory footprint (measured): {}",
            ">>".green(),
            mem.summary_line().bright_white()
        );
        if crate::boot::model::is_boot_server_endpoint(&config.endpoint)
            || crate::boot::model::find_boot_model_spec(configured_model).is_some()
        {
            let readiness = crate::boot::model::check_model_resource_readiness(
                Some(configured_model),
                Some(config.context_length),
                &crate::boot::model::boot_dir(),
            );
            let badge = if readiness.is_ready() {
                "ok".green().bold()
            } else {
                "!!".yellow().bold()
            };
            dprintln!(
                "  {} Resource readiness (RAM & disk): {}",
                badge,
                readiness.summary_line().bright_white()
            );
            for tip in &readiness.tips {
                dprintln!("     {}", tip.cyan());
            }
        }

        if let Some(ctx) = model.max_model_len {
            dprintln!(
                "  {} Backend context length (from /models): {} tokens",
                ">>".green(),
                ctx.to_string().bright_white()
            );

            if config.context_length < ctx as usize {
                if config.context_length >= MIN_RECOMMENDED_CONTEXT as usize {
                    dprintln!(
                        "  {} Configured context_length ({}) operates within backend capacity ({}) (operational margin)",
                        "ok".green().bold(),
                        config.context_length,
                        ctx
                    );
                } else {
                    dprintln!(
                        "  {} Configured context_length ({}) is below backend max_model_len ({})",
                        ">>".yellow(),
                        config.context_length,
                        ctx
                    );
                    dprintln!(
                        "     Raise selfware.toml {} to use the full window.",
                        "context_length".bright_white()
                    );
                }
            } else if config.context_length > ctx as usize {
                dprintln!(
                    "  {} Configured context_length ({}) exceeds backend max_model_len ({})",
                    "!!".yellow().bold(),
                    config.context_length,
                    ctx
                );
                dprintln!(
                    "     Lower {} or increase the backend limit to avoid runtime overflows.",
                    "context_length".bright_white()
                );
            } else {
                dprintln!(
                    "  {} Selfware context_length matches the backend limit",
                    "ok".green().bold()
                );
            }

            if ctx < MIN_RECOMMENDED_CONTEXT {
                dprintln!(
                    "  {} Context length {} is below recommended minimum ({})",
                    "!!".yellow().bold(),
                    ctx,
                    MIN_RECOMMENDED_CONTEXT
                );
                print_context_extension_help(&det.backend);
            } else {
                dprintln!("  {} Context length is sufficient", "ok".green().bold());
            }
        } else if let Some(train_ctx) = model.n_ctx_train() {
            dprintln!(
                "  {} Model training window metadata (n_ctx_train): {} tokens (active server n_ctx not verified; `/props` unavailable)",
                "--".dimmed(),
                train_ctx.to_string().bright_white()
            );
        } else {
            dprintln!(
                "  {} Could not determine context length from model info",
                "--".dimmed()
            );
            if is_qwen35 {
                dprintln!(
                    "  {} Qwen3.5 models support up to 131072 tokens — ensure your backend is configured accordingly",
                    ">>".yellow()
                );
                print_context_extension_help(&det.backend);
            }
        }
    } else {
        dprintln!(
            "  {} Configured model '{}' was not found in the backend's model list",
            "!!".yellow().bold(),
            configured_model.bright_white()
        );
        dprintln!(
            "  {} Selfware config context_length: {} tokens",
            ">>".green(),
            config.context_length.to_string().bright_white()
        );
        if !det.models.is_empty() {
            const MAX_AVAILABLE_PREVIEW: usize = 12;
            let show_all = crate::output::is_verbose() || det.models.len() <= MAX_AVAILABLE_PREVIEW;
            dprintln!("     Available models:");
            for m in det.models.iter().take(if show_all {
                det.models.len()
            } else {
                MAX_AVAILABLE_PREVIEW
            }) {
                dprintln!("       - {}", m.id);
            }
            if !show_all {
                dprintln!(
                    "       ... and {} more (pass `--verbose` to list all)",
                    det.models.len() - MAX_AVAILABLE_PREVIEW
                );
            }
        }
    }

    if is_qwen35 {
        dprintln!(
            "  {} Qwen3.5 series detected — checking model-specific recommendations",
            ">>".cyan()
        );
    }
}

fn is_qwen35_model(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("qwen3.5") || lower.contains("qwen3-5")
}

fn is_qwen_model(name: &str) -> bool {
    name.to_lowercase().contains("qwen")
}

fn print_context_extension_help(backend: &Backend) {
    dprintln!(
        "  {} To extend context length, use the appropriate flag:",
        ">>".yellow()
    );
    match backend {
        Backend::Colibri => {
            dprintln!("     colibri: configure model context window on the server");
        }
        Backend::Sglang => {
            dprintln!(
                "     sglang: {} or {}",
                "--context-length 131072".bright_white(),
                "--max-model-len 131072".bright_white()
            );
        }
        Backend::Vllm => {
            dprintln!("     vllm: {}", "--max-model-len 131072".bright_white());
        }
        Backend::Ollama => {
            dprintln!(
                "     ollama: set {} in your Modelfile",
                "num_ctx 131072".bright_white()
            );
        }
        Backend::LlamaCpp => {
            dprintln!("     llama.cpp: {}", "-c 131072".bright_white());
        }
        Backend::SelfwareNative => {
            dprintln!(
                "     selfware-rust-native: {}",
                "--ctx-size 32768 --kv q4_rot --prefix-cache".bright_white()
            );
        }
        Backend::LmStudio => {
            dprintln!("     LM Studio: set context length in the model settings UI");
        }
        Backend::Unknown(_) => {
            dprintln!("     Check your backend's documentation for context length flags.");
            dprintln!("     Common options:");
            dprintln!(
                "       sglang:    {}",
                "--context-length 131072".bright_white()
            );
            dprintln!(
                "       vllm:      {}",
                "--max-model-len 131072".bright_white()
            );
            dprintln!("       llama.cpp: {}", "-c 131072".bright_white());
        }
    }
}

async fn probe_native_health_kv_summary(endpoint: &str) -> Option<String> {
    let base = endpoint.trim_end_matches('/').trim_end_matches("/v1");
    let health_url = format!("{base}/health");
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    let val: Value = client
        .get(&health_url)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let kv_prec = val
        .pointer("/kv_cache/precision")
        .and_then(|v| v.as_str())
        .unwrap_or("configured");
    let prefix_on = val
        .pointer("/prefix_cache/enabled")
        .and_then(|v| v.as_bool());
    let prefix_label = match prefix_on {
        Some(true) => "prefix cache enabled",
        Some(false) => "prefix cache disabled",
        None => "prefix cache",
    };
    Some(format!("{kv_prec} KV + {prefix_label}"))
}

// ── Step 3 implementation ────────────────────────────────────────────────────

fn check_template(
    det: &DetectionResult,
    config: &Config,
    thinking_support: Option<bool>,
    native_kv_summary: Option<&str>,
) {
    let model_name = config.model.as_str();
    let is_qwen = is_qwen_model(model_name);

    match det.backend {
        Backend::Colibri => {
            dprintln!(
                "  {} colibri custom backend detected — checking chat template and thinking control",
                "ok".green().bold()
            );
            if thinking_support == Some(true) {
                dprintln!(
                    "  {} Endpoint accepts chat_template_kwargs — per-workload thinking control active.",
                    "ok".green().bold()
                );
            }
        }
        Backend::Sglang => {
            dprintln!(
                "  {} sglang detected — checking chat template configuration",
                ">>".green()
            );
            if is_qwen {
                dprintln!(
                    "  {} For Qwen models, ensure the Jinja template supports tool calling.",
                    ">>".cyan()
                );
                dprintln!(
                    "     Recommended: {} (sglang auto-detects from model metadata)",
                    "--chat-template auto".bright_white()
                );
                dprintln!("     If tool calls fail, try specifying a template explicitly:");
                dprintln!(
                    "       {}",
                    "--chat-template /path/to/qwen_tool_call.jinja".bright_white()
                );
                match configured_enable_thinking(config) {
                    Some(false) => {
                        dprintln!(
                            "  {} Selfware config already sets {}",
                            "ok".green().bold(),
                            "chat_template_kwargs.enable_thinking = false".bright_white()
                        );
                    }
                    configured => match thinking_disable_advice(configured, thinking_support) {
                        Some(advice) => {
                            dprintln!("  {} {}", "!!".yellow().bold(), advice.yellow().bold());
                            dprintln!(
                                "     Add {}",
                                "[extra_body]\nchat_template_kwargs = { enable_thinking = false }"
                                    .bright_white()
                            );
                        }
                        None if thinking_support == Some(true) => {
                            dprintln!(
                                "  {} Endpoint accepts chat_template_kwargs — thinking control available (no need to disable).",
                                "ok".green().bold()
                            );
                        }
                        None => {
                            // No typed signal (probe skipped) — no advice.
                            dprintln!(
                                "  {} Thinking-control support could not be probed — no recommendation.",
                                "--".dimmed()
                            );
                        }
                    },
                }
            } else {
                dprintln!(
                    "  {} Use {} to let sglang auto-detect the template",
                    ">>".cyan(),
                    "--chat-template auto".bright_white()
                );
            }
        }
        Backend::Vllm => {
            dprintln!(
                "  {} vllm detected — checking chat template configuration",
                ">>".green()
            );
            if is_qwen {
                dprintln!(
                    "  {} Qwen models with vllm: the bundled chat template usually",
                    ">>".cyan()
                );
                dprintln!("     supports tool calling out of the box.");
                dprintln!(
                    "     If issues arise, pass {} for Hermes-style tool use.",
                    "--tool-call-parser hermes".bright_white()
                );
                dprintln!(
                    "     Or enable the auto parser: {}",
                    "--enable-auto-tool-choice".bright_white()
                );
            } else {
                dprintln!(
                    "  {} vllm typically auto-selects the chat template from model metadata.",
                    ">>".cyan()
                );
            }
        }
        Backend::Ollama => {
            dprintln!(
                "  {} Ollama uses built-in templates per model — no manual config needed.",
                "ok".green().bold()
            );
            if is_qwen {
                dprintln!(
                    "  {} Ollama's Qwen templates generally support tool calling.",
                    ">>".cyan()
                );
                dprintln!(
                    "  {} If tool calls don't work, make sure you're using a recent",
                    ">>".yellow()
                );
                dprintln!("     Ollama version (>= 0.5.0) with native tool support.");
            }
        }
        Backend::LlamaCpp => {
            dprintln!(
                "  {} llama.cpp: ensure you're using {} for Qwen models",
                ">>".cyan(),
                "--chat-template chatml".bright_white()
            );
            if is_qwen {
                dprintln!(
                    "  {} Tool calling with llama.cpp may require a custom",
                    "!!".yellow().bold()
                );
                dprintln!("     grammar or GBNF constraint. Consider sglang or vllm for");
                dprintln!("     full tool-calling support.");
            }
        }
        Backend::SelfwareNative => {
            let kv_note = native_kv_summary.unwrap_or("paged KV cache + prefix caching");
            dprintln!(
                "  {} selfware-rust-native: built-in pure-Rust engine handles chat templates, tool calling, FlashAttention, and {} automatically.",
                "ok".green().bold(),
                kv_note,
            );
        }
        Backend::LmStudio => {
            dprintln!(
                "  {} LM Studio: template is configured in the UI per model.",
                "ok".green().bold()
            );
            if is_qwen {
                dprintln!(
                    "  {} Ensure \"Chat Template\" is set to the model's native format.",
                    ">>".cyan()
                );
                dprintln!(
                    "  {} Tool calling support in LM Studio depends on the model and version.",
                    ">>".yellow()
                );
            }
        }
        Backend::Unknown(_) => {
            dprintln!(
                "  {} Unknown backend — cannot verify chat template configuration.",
                "--".dimmed()
            );
            if is_qwen {
                dprintln!(
                    "  {} For Qwen models, ensure the backend applies a Jinja template",
                    ">>".yellow()
                );
                dprintln!("     that supports tool calling (function-call tokens).");
            }
        }
    }
}

// ── Step 4 implementation ────────────────────────────────────────────────────

fn assess_capabilities(
    model_name: &str,
    config: &Config,
    server_advertises_vision: bool,
    detected_max_ctx: Option<u64>,
) {
    let lower = model_name.to_lowercase();

    // Detect model family and size (including all first-party pure-Rust models)
    let assessment = if lower.contains("qwen3.5-122b") || lower.contains("qwen3-5-122b") {
        ModelAssessment {
            quality: "Excellent",
            summary: "Excellent for code generation, tool use, and visual processing",
        }
    } else if lower.contains("deepseek-v4")
        || lower.contains("deepseek-v3")
        || lower.contains("deepseek-r1")
        || lower.contains("deepseek")
    {
        ModelAssessment {
            quality: "Excellent",
            summary: "DeepSeek reasoning/coding model — strong multi-step tool use and synthesis",
        }
    } else if lower.contains("nemotron-3-ultra") || lower.contains("glm-5") {
        ModelAssessment {
            quality: "Excellent",
            summary: "Frontier coding/reasoning model — strong multi-step tool use",
        }
    } else if lower.contains("inkling") {
        ModelAssessment {
            quality: "Very Good",
            summary: "First-party pure-Rust looped sparse MoE coder (Inkling-2-Mini) — native tool calling",
        }
    } else if lower.contains("bonsai") {
        ModelAssessment {
            quality: "Very Good",
            summary: "First-party pure-Rust ternary 27B hybrid coder (Ternary-Bonsai) — native tool calling",
        }
    } else if lower.contains("lfm3") || lower.contains("lfm-3") || lower.contains("lfm 3") {
        ModelAssessment {
            quality: "Good",
            summary: "First-party pure-Rust LiquidAI LFM3 local coder — native tool calling and surgical edits",
        }
    } else if lower.contains("functiongemma") || lower == "boot-assistant" {
        ModelAssessment {
            quality: "Router",
            summary: "First-party FunctionGemma 270M IT setup/tool router — fast single-step tool routing (not multi-file coding)",
        }
    } else if lower.contains("qwen3-coder") || lower.contains("qwen3.5-coder") {
        ModelAssessment {
            quality: "Very Good",
            summary: "Optimized for coding tasks",
        }
    } else if is_model_small(&lower) {
        ModelAssessment {
            quality: "Limited",
            summary: "May struggle with complex multi-step tasks",
        }
    } else if lower.contains("qwen") {
        ModelAssessment {
            quality: "Good",
            summary: "Qwen model — generally good for selfware tasks",
        }
    } else {
        ModelAssessment {
            quality: "Unknown",
            summary: "Unknown model — capabilities not assessed",
        }
    };

    // Everything in this step is inferred from the model NAME — nothing is
    // measured here (Steps 5 and 7 measure). Say so on screen; the old
    // "Quality tier: Good" + generic Strengths/Limitations read as a
    // measured verdict (0.9.1 field finding).
    dprintln!(
        "  {} {} {}",
        "--".dimmed(),
        "Heuristic from the model name only (not measured):".dimmed(),
        assessment.summary
    );

    // Feature compatibility
    dprintln!();
    dprintln!(
        "  {} {}",
        ">>".green(),
        "Expected feature support (name heuristic; Steps 5 and 7 measure tools/streaming):".bold()
    );

    let long_ctx_supported = match detected_max_ctx {
        Some(ctx) => ctx > 32_768,
        None => !is_model_small(&lower) && assessment.quality != "Router",
    };

    let features = [
        ("Shell tool execution", true),
        ("File editing", true),
        ("Code analysis", true),
        (
            "Multi-step tool workflows",
            assessment.quality != "Limited" && assessment.quality != "Router",
        ),
        (
            "Tool calling (function use)",
            assessment.quality != "Limited" && assessment.quality != "Unknown",
        ),
        (
            "Visual processing",
            expected_visual_processing(model_name, config, server_advertises_vision),
        ),
        ("Long-context tasks (>32K)", long_ctx_supported),
    ];

    for (feature, supported) in &features {
        if *supported {
            dprintln!("     {} {}", "ok".green(), feature);
        } else {
            dprintln!("     {} {} (may be limited)", "!!".yellow(), feature);
        }
    }
}

struct ModelAssessment {
    quality: &'static str,
    summary: &'static str,
}

fn is_model_small(lower: &str) -> bool {
    // Detect small models by parameter count in name.
    // We need to be careful not to match "72b" as "2b", so we require that
    // the digit(s) forming the param count are preceded by a separator
    // (-, _, or start of the token).
    let small_sizes = ["0.5b", "1b", "1.5b", "2b", "3b", "4b", "5b", "6b", "7b"];
    for size in &small_sizes {
        // Match "-{size}", "_{size}", or the string starting with the size
        let with_dash = format!("-{}", size);
        let with_underscore = format!("_{}", size);
        // Check each pattern, ensuring it's either at the end or followed
        // by a non-digit (to avoid "-7b" matching inside "-72b")
        for pat in [&with_dash, &with_underscore] {
            if let Some(pos) = lower.find(pat.as_str()) {
                let after = pos + pat.len();
                // Accept if at end, or next char is not alphanumeric (except known suffixes like -instruct)
                if after >= lower.len() || !lower.as_bytes()[after].is_ascii_digit() {
                    return true;
                }
            }
        }
    }
    false
}

// ── Step 5 implementation ────────────────────────────────────────────────────

async fn connection_test(
    endpoint: &str,
    model: &str,
    config: &Config,
) -> Result<ConnectionTestResult> {
    let probe_timeout = connection_test_timeout(config);
    let client = build_probe_client(endpoint, probe_timeout)?;

    let base = endpoint.trim_end_matches('/');
    let completions_url = format!("{}/chat/completions", base);

    // Build the auth header if available
    let api_key = config.api_key.as_ref().map(|k| k.expose().to_string());

    // Simple completion test
    let mut request_body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "You are a concise assistant."},
            {"role": "user", "content": "Say 'hello' and nothing else."}
        ],
        "max_tokens": 1024,
        "temperature": 0.0
    });
    merge_extra_body(
        &mut request_body,
        config.extra_body.as_ref(),
        "llm doctor completion probe",
        Some(&config.endpoint),
    )?;
    if let Some(kwargs) = request_body
        .get_mut("chat_template_kwargs")
        .and_then(|v| v.as_object_mut())
    {
        kwargs.insert("enable_thinking".to_string(), Value::Bool(false));
    }

    let start = Instant::now();

    let mut req = client.post(&completions_url).json(&request_body);
    if let Some(ref key) = api_key {
        // Don't leak the key over plaintext HTTP to a remote host / userinfo URL.
        if crate::config::api_key::assert_credential_endpoint_safe(&completions_url, true).is_ok() {
            req = req.bearer_auth(key);
        } else {
            eprintln!(
                "  ⚠ not sending API key to unsafe endpoint {}",
                crate::config::redact_endpoint(&completions_url)
            );
        }
    }

    let resp = req.send().await.map_err(|e| {
        anyhow::anyhow!(
            "Connection test failed: {}",
            redact_reqwest_error(&e, &[&completions_url, endpoint])
        )
    })?;

    let latency = start.elapsed();

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let safe_snippet = format_redacted_http_error_body(&body, api_key.as_deref());
        anyhow::bail!(
            "Completion request returned HTTP {}: {}",
            status,
            safe_snippet
        );
    }

    let queue_wait_ms = resp
        .headers()
        .get("x-colibri-queue-wait-ms")
        .or_else(|| resp.headers().get("x-queue-wait-ms"))
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&q| q > 0);

    let body: Value = resp.json().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to parse completion response from {}: {}",
            redact_url_for_display(&completions_url),
            redact_reqwest_error(&e, &[&completions_url, endpoint])
        )
    })?;
    if crate::boot::model::is_stub_json_value(&body)
        || body
            .get("choices")
            .and_then(|c| c.as_array())
            .is_some_and(|arr| {
                arr.iter().any(|choice| {
                    choice
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(|c| c.as_str())
                        .is_some_and(|s| s.contains("EngineKind::StubHarness"))
                })
            })
    {
        anyhow::bail!(
            "Completion response from {} returned non-neural StubHarness metadata",
            redact_url_for_display(&completions_url)
        );
    }
    let infer_duration = match queue_wait_ms {
        Some(q) => latency
            .saturating_sub(Duration::from_millis(q))
            .max(Duration::from_millis(1)),
        None => latency,
    };
    let tokens_per_second = extract_tokens_per_second(&body, infer_duration);

    // Test tool calling
    let tool_calling_works =
        test_tool_calling(&client, &completions_url, model, api_key.as_deref(), config).await?;

    Ok(ConnectionTestResult {
        latency,
        queue_wait_ms,
        tokens_per_second,
        tool_calling_works,
    })
}

fn extract_tokens_per_second(body: &Value, latency: Duration) -> Option<f64> {
    // Try usage.completion_tokens
    let completion_tokens = body
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(|t| t.as_u64())?;

    let secs = latency.as_secs_f64();
    if secs > 0.0 && completion_tokens > 0 {
        Some(completion_tokens as f64 / secs)
    } else {
        None
    }
}

async fn test_tool_calling(
    client: &Client,
    completions_url: &str,
    model: &str,
    api_key: Option<&str>,
    config: &Config,
) -> Result<Option<bool>> {
    let mut request_body = serde_json::json!({
        "model": model,
        "messages": [
            {
                "role": "system",
                "content": "When a suitable tool is provided, call it instead of answering directly."
            },
            {"role": "user", "content": "What is 2 + 2? Use the calculator tool."}
        ],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "calculator",
                    "description": "Perform arithmetic calculations",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "expression": {
                                "type": "string",
                                "description": "The arithmetic expression to evaluate"
                            }
                        },
                        "required": ["expression"]
                    }
                }
            }
        ],
        "max_tokens": 1024,
        "temperature": 0.0
    });
    merge_extra_body(
        &mut request_body,
        config.extra_body.as_ref(),
        "llm doctor tool-calling probe",
        Some(&config.endpoint),
    )?;
    if let Some(kwargs) = request_body
        .get_mut("chat_template_kwargs")
        .and_then(|v| v.as_object_mut())
    {
        kwargs.insert("enable_thinking".to_string(), Value::Bool(false));
    }

    let mut req = client
        .post(completions_url)
        .timeout(connection_test_timeout(config))
        .json(&request_body);
    if let Some(key) = api_key {
        // Don't leak the key over plaintext HTTP to a remote host / userinfo URL.
        if crate::config::api_key::assert_credential_endpoint_safe(completions_url, true).is_ok() {
            req = req.bearer_auth(key);
        } else {
            eprintln!(
                "  ⚠ not sending API key to unsafe endpoint {}",
                crate::config::redact_endpoint(completions_url)
            );
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(_) => return Ok(None),
    };

    if !resp.status().is_success() {
        return Ok(Some(false));
    }

    let body: Value = match resp.json().await {
        Ok(b) => b,
        Err(_) => return Ok(Some(false)),
    };

    // Check if the response contains native tool_calls
    let has_tool_calls = body
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|msg| msg.get("tool_calls"))
        .and_then(|tc| tc.as_array())
        .is_some_and(|arr| !arr.is_empty());

    // GLM-5.2, Qwen, and other text-format models emit tool calls as
    // text/XML inside the `content` field rather than as native `tool_calls`.
    // If there are no native tool_calls, also check whether the response
    // content contains a parseable text/XML tool call before concluding that
    // tool calling is broken.
    if !has_tool_calls {
        let content = body
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|choice| choice.get("message"))
            .and_then(|msg| msg.get("content"))
            .and_then(|c| c.as_str())
            .unwrap_or("");

        if !content.is_empty() {
            let parsed = crate::tool_parser::parse_tool_calls(content);
            if !parsed.tool_calls.is_empty() {
                return Ok(Some(true));
            }
        }
        return Ok(Some(false));
    }

    Ok(Some(has_tool_calls))
}

// ── Step 6 implementation ────────────────────────────────────────────────────

fn print_recommendations(
    det: &DetectionResult,
    config: &Config,
    conn: Option<&ConnectionTestResult>,
    thinking_support: Option<bool>,
    native_kv_summary: Option<&str>,
) {
    let model_name = config.model.as_str();
    // Find the model in the list (prefer exact match over prefix/substring)
    let model_info = find_matching_model(&det.models, model_name);

    let ctx_str = model_info
        .and_then(|m| m.max_model_len)
        .map(|l| format!("{} tokens", l))
        .or_else(|| {
            model_info
                .and_then(ModelInfo::n_ctx_train)
                .map(|t| format!("unknown (n_ctx_train={t})"))
        })
        .unwrap_or_else(|| "unknown".to_string());

    let backend_str = det.backend.to_string();
    let model_display = model_info.map(|m| m.id.as_str()).unwrap_or(model_name);

    // Collect recommendations
    let mut checks: Vec<(CheckStatus, String)> = Vec::new();

    // Context length: only what needs action (Step 2 already printed the
    // numbers and the "sufficient / within capacity" confirmations).
    if let Some(info) = model_info {
        if let Some(ctx) = info.max_model_len {
            if ctx < MIN_RECOMMENDED_CONTEXT {
                checks.push((
                    CheckStatus::Warn,
                    format!(
                        "Context length ({}) is below recommended ({})",
                        ctx, MIN_RECOMMENDED_CONTEXT
                    ),
                ));
            }

            if config.context_length < ctx as usize {
                if config.context_length < MIN_RECOMMENDED_CONTEXT as usize {
                    checks.push((
                        CheckStatus::Info,
                        format!(
                            "Raise selfware context_length from {} to {} to use the full backend window",
                            config.context_length, ctx
                        ),
                    ));
                }
            } else if config.context_length > ctx as usize {
                checks.push((
                    CheckStatus::Warn,
                    format!(
                        "selfware context_length ({}) exceeds backend max_model_len ({})",
                        config.context_length, ctx
                    ),
                ));
            }
        }
    }

    // Tool calling check
    if let Some(c) = conn {
        match c.tool_calling_works {
            Some(true) => {
                checks.push((CheckStatus::Ok, "Tool calling supported".to_string()));
            }
            Some(false) => {
                checks.push((
                    CheckStatus::Warn,
                    "Tool calling did not produce tool_calls — check chat template".to_string(),
                ));
            }
            None => {}
        }

        // Latency check
        if c.latency.as_millis() > 10_000 {
            checks.push((
                CheckStatus::Warn,
                "High latency — consider a faster backend or smaller model".to_string(),
            ));
        }
    }

    // Backend-specific recommendations
    match det.backend {
        Backend::Sglang => {
            checks.push((
                CheckStatus::Info,
                format!("{SERVER_OPERATOR} --enable-torch-compile may raise throughput"),
            ));
            if is_qwen_model(model_name) {
                match configured_enable_thinking(config) {
                    Some(false) => checks.push((
                        CheckStatus::Ok,
                        "Qwen/SGLang thinking is disabled in selfware extra_body".to_string(),
                    )),
                    configured => match thinking_disable_advice(configured, thinking_support) {
                        Some(advice) => checks.push((CheckStatus::Warn, advice.to_string())),
                        None if thinking_support == Some(true) => checks.push((
                            CheckStatus::Ok,
                            "Endpoint accepts chat_template_kwargs thinking control".to_string(),
                        )),
                        None => {
                            // No typed signal (probe skipped) — no advice.
                        }
                    },
                }
            }
            let model_lower_no_vllm = model_name.to_lowercase().replace("vllm", "");
            if model_lower_no_vllm.contains("vision") || model_lower_no_vllm.contains("vl") {
                checks.push((
                    CheckStatus::Info,
                    format!("{SERVER_OPERATOR} for visual tasks, add --served-model-name"),
                ));
            }
        }
        Backend::Vllm => {
            checks.push((
                CheckStatus::Info,
                format!("{SERVER_OPERATOR} --enable-prefix-caching helps repeated prompts"),
            ));
        }
        Backend::Ollama if is_qwen_model(model_name) => {
            checks.push((
                CheckStatus::Info,
                format!(
                    "{SERVER_OPERATOR} OLLAMA_NUM_PARALLEL=1 for best single-request throughput"
                ),
            ));
        }
        Backend::LlamaCpp => {
            checks.push((
                CheckStatus::Info,
                format!("{SERVER_OPERATOR} --mlock keeps the model from swapping to disk"),
            ));
        }
        Backend::SelfwareNative => {
            let kv_note = native_kv_summary.unwrap_or("paged KV cache + prefix cache");
            checks.push((
                CheckStatus::Ok,
                format!("Built-in pure-Rust engine (FlashAttention + {kv_note})"),
            ));
        }
        _ => {}
    }

    for line in recommendations_box(&backend_str, model_display, &ctx_str, &checks) {
        dprintln!("{line}");
    }
}

/// Prefix for advice that only the person running the inference SERVER can
/// act on (launch flags / env of sglang, vLLM, llama.cpp, Ollama) — not a
/// selfware setting.
pub(crate) const SERVER_OPERATOR: &str = "[server operator]";

/// Step 6 box, framed by display width (`frame_box`): the hand-padded ASCII
/// box had ragged right borders whenever a message or model name was
/// longer than its fixed 52 columns (0.9.1 field finding).
fn recommendations_box(
    backend: &str,
    model: &str,
    ctx: &str,
    checks: &[(CheckStatus, String)],
) -> Vec<String> {
    let mut rows = vec![
        format!("Backend: {backend}"),
        format!("Model: {model}"),
        format!("Context (from /models): {ctx}"),
    ];
    if !checks.is_empty() {
        rows.push(crate::ui::components::FRAME_SEPARATOR.to_string());
    }
    for (status, msg) in checks {
        let row = match status {
            CheckStatus::Ok => format!("{} {}", "ok".green(), msg.green()),
            CheckStatus::Warn => format!("{} {}", "!!".yellow(), msg.yellow()),
            CheckStatus::Info => format!("{} {}", ">>".cyan(), msg.cyan()),
        };
        rows.push(row);
    }
    let colour = colored::control::SHOULD_COLORIZE.should_colorize();
    let (border, reset) = if colour {
        ("\x1b[36m", "\x1b[0m")
    } else {
        ("", "")
    };
    crate::ui::components::frame_box(
        "LLM Configuration Recommendations",
        &rows,
        52,
        border,
        reset,
    )
}

#[derive(Debug)]
enum CheckStatus {
    Ok,
    Warn,
    Info,
}

/// Maximum character length of a redacted HTTP error body snippet in `llm-doctor`
/// diagnostics (`MD #6`, matching bounded error reporting in `ApiClient::http_status_error`).
const MAX_HTTP_ERROR_BODY_PREVIEW_CHARS: usize = 256;

fn scrub_configured_api_key_and_secrets(raw: &str, api_key: Option<&str>) -> String {
    let mut scrubbed = crate::safety::redact::redact_secrets(raw).into_owned();
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if trimmed.len() >= 8 {
            if key != trimmed {
                scrubbed = scrubbed.replace(key, "[REDACTED]");
            }
            scrubbed = scrubbed.replace(trimmed, "[REDACTED]");
        }
    }
    scrubbed
}

pub(crate) fn format_redacted_http_error_body(raw_body: &str, api_key: Option<&str>) -> String {
    let scrubbed = scrub_configured_api_key_and_secrets(raw_body, api_key);
    let collapsed = scrubbed.trim();
    if collapsed.is_empty() {
        "(empty error body)".to_string()
    } else if collapsed.chars().count() <= MAX_HTTP_ERROR_BODY_PREVIEW_CHARS {
        collapsed.to_string()
    } else {
        let mut head: String = collapsed
            .chars()
            .take(MAX_HTTP_ERROR_BODY_PREVIEW_CHARS.saturating_sub(3))
            .collect();
        head.push_str("...");
        head
    }
}

fn connection_test_timeout(config: &Config) -> Duration {
    Duration::from_secs(config.agent.step_timeout_secs.clamp(
        MIN_CONNECTION_TEST_TIMEOUT_SECS,
        MAX_CONNECTION_TEST_TIMEOUT_SECS,
    ))
}

fn configured_enable_thinking(config: &Config) -> Option<bool> {
    config
        .extra_body
        .as_ref()?
        .get("chat_template_kwargs")?
        .as_object()?
        .get("enable_thinking")?
        .as_bool()
}

/// Decide whether the doctor should advise disabling thinking for a
/// Qwen/SGLang tool workflow, based on the typed thinking-control probe
/// signal.
///
/// The advice fires ONLY when the endpoint rejects thinking control — the
/// typed signal that the provider cannot consume it ([`Some(false)`] from
/// [`probe_thinking_support`]). It never fires when the endpoint accepts
/// thinking control ([`Some(true)`]) and never when no typed signal is
/// available (`None`): in both of those cases the old unconditional advice
/// was noise.
fn thinking_disable_advice(
    configured: Option<bool>,
    support: Option<bool>,
) -> Option<&'static str> {
    match (configured, support) {
        (Some(true), Some(false)) => Some(
            "Endpoint rejects thinking control — disable chat_template_kwargs.enable_thinking in selfware config",
        ),
        (None, Some(false)) => Some(
            "Endpoint rejects thinking control — add chat_template_kwargs.enable_thinking = false for tool-heavy Qwen requests",
        ),
        _ => None,
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "../tests/unit/llm_doctor/llm_doctor_test.rs"]
mod tests;

#[cfg(test)]
mod slice8_tests {
    use super::*;

    fn spawn_truncated_body_server() -> std::net::SocketAddr {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                // Advertise 1024 bytes and close early so reqwest body-read fails with URL attached.
                let resp = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: 1024\r\nconnection: close\r\n\r\ndata: {\"partial\":";
                let mut stream = reader.into_inner();
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });
        addr
    }

    #[tokio::test]
    async fn probe_streaming_tool_call_redacts_query_secret_on_body_read_error() {
        let addr = spawn_truncated_body_server();
        let endpoint = format!("http://user:pwsecret@{}/v1?api_key=secret", addr);
        let config = Config {
            endpoint: endpoint.clone(),
            model: "test-model".to_string(),
            ..Default::default()
        };

        let probe = probe_streaming_tool_call(&endpoint, "test-model", &config).await;
        assert_eq!(probe.verdict, StreamToolCallVerdict::Broken);
        assert!(
            probe.detail.contains("could not read stream body"),
            "expected body-read failure detail, got: {}",
            probe.detail
        );
        assert!(
            !probe.detail.contains("api_key=secret"),
            "leaked query api_key in detail: {}",
            probe.detail
        );
        assert!(
            !probe.detail.contains("pwsecret"),
            "leaked userinfo password in detail: {}",
            probe.detail
        );
    }

    #[tokio::test]
    async fn detect_and_connection_test_redact_query_secret_on_body_read_error() {
        let addr = spawn_truncated_body_server();
        let endpoint = format!("http://user:detectpw@{}/v1?api_key=secret", addr);
        let err = detect_backend(&endpoint, None)
            .await
            .expect_err("truncated /models body must error");
        let full = format!("{err:#}");
        assert!(
            !full.contains("api_key=secret") && !full.contains("detectpw"),
            "detect_backend leaked secret: {full}"
        );

        let addr2 = spawn_truncated_body_server();
        let endpoint2 = format!("http://user:connpw@{}/v1?api_key=secret", addr2);
        let cfg = Config {
            endpoint: endpoint2.clone(),
            model: "test-model".to_string(),
            ..Default::default()
        };
        let err2 = connection_test(&endpoint2, "test-model", &cfg)
            .await
            .expect_err("truncated completion body must error");
        let full2 = format!("{err2:#}");
        assert!(
            !full2.contains("api_key=secret") && !full2.contains("connpw"),
            "connection_test leaked secret: {full2}"
        );
    }

    #[tokio::test]
    async fn llm_doctor_computes_unified_readiness_level_and_fails_nonzero_when_not_coding_ready() {
        use crate::boot::ReadinessEvidenceLevel;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. Server where `/models` and basic completion work, but tool calling produces plain text (`NoToolCall` / `Warn`)
        //    -> `EndpointVerified`, `coding_ready == false`, `run_llm_doctor` returns `SetupReadinessError` (`EXIT_API_ERROR` = 4)!
        let warn_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let warn_addr = warn_listener.local_addr().unwrap();
        let warn_srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = warn_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (ct, body) = if req.starts_with("GET /v1/models") {
                    (
                        "application/json",
                        r#"{"object":"list","data":[{"id":"plain-chat-model","max_model_len":32768}]}"#,
                    )
                } else if req.contains("\"stream\":true") || req.contains("\"stream\": true") {
                    (
                        "text/event-stream",
                        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"4\"},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n",
                    )
                } else if req.starts_with("POST /v1/chat/completions") {
                    (
                        "application/json",
                        r#"{"id":"c1","model":"plain-chat-model","choices":[{"index":0,"message":{"role":"assistant","content":"hello"}}],"usage":{"completion_tokens":2}}"#,
                    )
                } else {
                    ("application/json", "{}")
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let warn_cfg = Config {
            endpoint: format!("http://{warn_addr}/v1"),
            model: "plain-chat-model".to_string(),
            ..Default::default()
        };
        let warn_report = run_llm_doctor_report(&warn_cfg).await.unwrap();
        assert_eq!(
            warn_report.readiness_level,
            ReadinessEvidenceLevel::EndpointVerified
        );
        assert!(!warn_report.coding_ready);

        let warn_err = run_llm_doctor(&warn_cfg)
            .await
            .expect_err("NoToolCall / EndpointVerified must fail run_llm_doctor");
        assert_eq!(
            crate::errors::get_exit_code(&warn_err),
            crate::errors::EXIT_API_ERROR
        );
        assert!(crate::errors::as_setup_readiness_error(&warn_err).is_some());
        warn_srv.abort();

        // 2. Server that honors calculator tool calls, SSE streamed tool calls, AND real ToolRegistry `directory_tree` + grounded summary
        //    -> `FirstTaskVerified`, `coding_ready == true`, `run_llm_doctor` returns `Ok`!
        let ready_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ready_addr = ready_listener.local_addr().unwrap();
        let ready_srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = ready_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 16384];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (ct, body) = if req.starts_with("GET /v1/models") {
                    (
                        "application/json",
                        r#"{"object":"list","data":[{"id":"ready-coder","max_model_len":65536}]}"#,
                    )
                } else if (req.contains("\"stream\":true") || req.contains("\"stream\": true"))
                    && req.contains("\"calculator\"")
                {
                    (
                        "text/event-stream",
                        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_s1\",\"type\":\"function\",\"function\":{\"name\":\"calculator\",\"arguments\":\"{\\\"expression\\\":\\\"2+2\\\"}\"}}]},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n",
                    )
                } else if req.contains("\"stream\":true") || req.contains("\"stream\": true") {
                    (
                        "text/event-stream",
                        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n",
                    )
                } else if req.contains("\"calculator\"") {
                    (
                        "application/json",
                        r#"{"id":"tc1","model":"ready-coder","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_c1","type":"function","function":{"name":"calculator","arguments":"{\"expression\":\"2+2\"}"}}]}}]}"#,
                    )
                } else if req.contains("\"tools\"") && req.contains("directory_tree") {
                    (
                        "application/json",
                        r#"{"id":"tc2","model":"ready-coder","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_dt","type":"function","function":{"name":"directory_tree","arguments":"{\"path\":\".\",\"max_depth\":1}"}}]}}]}"#,
                    )
                } else if req.contains("\"role\":\"tool\"") || req.contains("<tool_result") {
                    (
                        "application/json",
                        r#"{"id":"s3","model":"ready-coder","choices":[{"index":0,"message":{"role":"assistant","content":"The workspace contains Cargo.toml and src."}}]}"#,
                    )
                } else if req.starts_with("POST /v1/chat/completions") {
                    (
                        "application/json",
                        r#"{"id":"c1","model":"ready-coder","choices":[{"index":0,"message":{"role":"assistant","content":"ok"}}],"usage":{"completion_tokens":1}}"#,
                    )
                } else {
                    ("application/json", "{}")
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let ready_cfg = Config {
            endpoint: format!("http://{ready_addr}/v1"),
            model: "ready-coder".to_string(),
            ..Default::default()
        };
        let ready_report = run_llm_doctor(&ready_cfg)
            .await
            .expect("full FirstTaskVerified endpoint must pass run_llm_doctor");
        assert_eq!(
            ready_report.readiness_level,
            ReadinessEvidenceLevel::FirstTaskVerified
        );
        assert!(ready_report.coding_ready);
        let serialized = serde_json::to_value(&ready_report).unwrap();
        assert_eq!(serialized["readiness_level"], "first_task_verified");
        assert_eq!(serialized["coding_ready"], true);
        ready_srv.abort();
    }

    #[tokio::test]
    async fn llm_doctor_scrubs_echoed_api_keys_and_bounds_401_429_error_bodies() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let custom_key = "custom-gateway-token-9876543210-secret";
        let sk_key = "sk-proj-abcdefghijklmnopqrstuvwxyz123456";
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status_line, body) = if req.starts_with("GET /v1/models") {
                    (
                        "200 OK",
                        r#"{"object":"list","data":[{"id":"echo-model","max_model_len":32768}]}"#
                            .to_string(),
                    )
                } else if req.contains("\"stream\":true") || req.contains("\"stream\": true") {
                    (
                        "429 Too Many Requests",
                        format!(
                            "Rate limit exceeded for key {} and upstream {} {}",
                            custom_key,
                            sk_key,
                            "X".repeat(600)
                        ),
                    )
                } else {
                    (
                        "401 Unauthorized",
                        format!(
                            "{{\"error\":{{\"message\":\"Invalid API key provided: {} / {}\",\"pad\":\"{}\"}}}}",
                            custom_key,
                            sk_key,
                            "Y".repeat(600)
                        ),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let cfg = Config {
            endpoint: format!("http://{addr}/v1"),
            model: "echo-model".to_string(),
            api_key: Some(crate::config::RedactedString::new(custom_key)),
            ..Default::default()
        };

        let report = run_llm_doctor_report(&cfg).await.unwrap();
        assert!(report.had_failures);
        let conn_detail = &report.connection_test.as_ref().unwrap().detail;
        assert!(
            !conn_detail.contains(custom_key) && !conn_detail.contains(sk_key),
            "connection_test leaked echoed API key: {conn_detail}"
        );
        assert!(conn_detail.contains("[REDACTED]"));

        let stream_probe = probe_streaming_tool_call(&cfg.endpoint, "echo-model", &cfg).await;
        assert_eq!(stream_probe.verdict, StreamToolCallVerdict::Broken);
        assert!(
            !stream_probe.detail.contains(custom_key) && !stream_probe.detail.contains(sk_key),
            "probe_streaming_tool_call leaked echoed API key: {}",
            stream_probe.detail
        );

        let snippet = format_redacted_http_error_body(
            &format!("bad key {custom_key} {}", "Z".repeat(500)),
            Some(custom_key),
        );
        assert!(!snippet.contains(custom_key));
        assert!(snippet.chars().count() <= 256);
        srv.abort();
    }

    #[tokio::test]
    async fn p2_10_llm_doctor_streaming_probe_rejects_non_json_sse_and_plain_json_without_sse_choices(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        assert!(!validate_doctor_sse_stream_probe_body(""));
        assert!(!validate_doctor_sse_stream_probe_body("data: not-json\n"));
        assert!(!validate_doctor_sse_stream_probe_body("data: [DONE]\n\n"));
        assert!(!validate_doctor_sse_stream_probe_body(
            r#"{"id":"plain","choices":[{"index":0,"message":{"role":"assistant","content":"hi"}}]}"#
        ));
        assert!(!validate_doctor_sse_stream_probe_body(
            "data: {\"id\":\"non-delta\",\"choices\":[{\"index\":0,\"message\":{\"role\":\"assistant\",\"content\":\"hi\"}}]}\n\n"
        ));
        assert!(!validate_doctor_sse_stream_probe_body(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\ndata: {\"error\":{\"message\":\"upstream failed\"}}\n"
        ));
        assert!(validate_doctor_sse_stream_probe_body(
            "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\n"
        ));

        for invalid_stream_body in [
            "data: not-json\n",
            r#"{"id":"plain","choices":[{"index":0,"message":{"role":"assistant","content":"hi"}}]}"#,
            "data: [DONE]\n\n",
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let payload = invalid_stream_body.to_string();
            let srv = tokio::spawn(async move {
                loop {
                    let Ok((mut s, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let (ct, body) =
                        if req.contains("\"stream\":true") || req.contains("\"stream\": true") {
                            ("text/event-stream", payload.as_str())
                        } else {
                            ("application/json", "{}")
                        };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });

            let endpoint = format!("http://{addr}/v1");
            let cfg = Config {
                endpoint: endpoint.clone(),
                model: "broken-sse-model".to_string(),
                ..Default::default()
            };
            let caps = probe_capabilities(&endpoint, "broken-sse-model", &cfg, None, false).await;
            assert_eq!(
                caps.streaming,
                Some(false),
                "HTTP 200 payload `{invalid_stream_body}` must NOT be marked as valid SSE streaming"
            );
            srv.abort();
        }
    }

    #[tokio::test]
    async fn s2_1_s3_1_a_p2_12_llm_doctor_enforces_offline_zero_egress_exit_4_and_report_only() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. Offline mode (`config.agent.offline_mode = true`) refuses non-loopback endpoints
        // BEFORE constructing clients or sending any probes (`EXIT_SAFETY_ERROR = 5`).
        let mut off_cfg = Config {
            endpoint: "https://api.openai.com/v1".to_string(),
            model: "gpt-4.1".to_string(),
            ..Default::default()
        };
        off_cfg.agent.offline_mode = true;

        let preflight_off_err = preflight_endpoint(&off_cfg)
            .await
            .expect_err("offline preflight must block non-loopback endpoint");
        assert_eq!(
            crate::errors::get_exit_code(&preflight_off_err),
            crate::errors::EXIT_SAFETY_ERROR
        );
        let doctor_off_err = run_llm_doctor(&off_cfg)
            .await
            .expect_err("offline run_llm_doctor must block non-loopback endpoint");
        assert_eq!(
            crate::errors::get_exit_code(&doctor_off_err),
            crate::errors::EXIT_SAFETY_ERROR
        );

        // 2. Live HTTP 401 auth failure returns `EXIT_ENDPOINT_ERROR` (`4`, not setup exit `2`),
        // and `--report-only` preserves the non-zero failure exit code rather than masking it as `Ok`.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let body = r#"{"error":{"message":"invalid api key"}}"#;
                let resp = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let auth_fail_cfg = Config {
            endpoint: format!("http://{addr}/v1"),
            model: "test-model".to_string(),
            ..Default::default()
        };
        let auth_err = run_llm_doctor(&auth_fail_cfg)
            .await
            .expect_err("HTTP 401 live endpoint failure must fail llm-doctor");
        assert_eq!(
            crate::errors::get_exit_code(&auth_err),
            crate::errors::EXIT_ENDPOINT_ERROR,
            "live HTTP 401 failure must map to EXIT_ENDPOINT_ERROR (4), got: {auth_err:#}"
        );
        let report_only_err = run_llm_doctor_with_options(&auth_fail_cfg, true)
            .await
            .expect_err(
                "--report-only must preserve non-zero exit when live endpoint is unhealthy",
            );
        assert_eq!(
            crate::errors::get_exit_code(&report_only_err),
            crate::errors::EXIT_ENDPOINT_ERROR,
            "--report-only live HTTP 401 failure must map to EXIT_ENDPOINT_ERROR (4)"
        );
        srv.abort();
    }

    #[test]
    fn models_metadata_parses_max_tokens_advisory_and_vision_modalities_or_capabilities() {
        let body = serde_json::json!({
            "object": "list",
            "data": [
                {
                    "id": "deepseek-v4",
                    "context_length": 131072,
                    "max_tokens": 32768,
                    "modalities": ["text", "vision"]
                },
                {
                    "id": "custom-coder",
                    "max_model_len": 65536,
                    "capabilities": ["tools", "vision"]
                },
                {
                    "id": "plain-text-coder",
                    "max_model_len": 65536,
                    "max_tokens": 65536,
                    "modalities": ["text"]
                }
            ]
        });
        let models = parse_models(&body);
        assert_eq!(models.len(), 3);

        let ds = find_matching_model(&models, "deepseek-v4").unwrap();
        assert_eq!(ds.max_model_len, Some(131_072));
        assert_eq!(ds.advertised_max_tokens(), Some(32_768));
        assert!(ds.advertises_vision());

        let cap_vision = find_matching_model(&models, "custom-coder").unwrap();
        assert!(cap_vision.advertises_vision());

        let text_only = find_matching_model(&models, "plain-text-coder").unwrap();
        assert_eq!(text_only.advertised_max_tokens(), Some(65_536));
        assert!(!text_only.advertises_vision());

        // Step 8 `max_tokens` ceiling check emits advisory `Warning` when `config.max_tokens > server_max_tokens`,
        // and stays `None` when within the advertised ceiling.
        let over_cfg = Config {
            endpoint: "http://127.0.0.1:8000/v1".to_string(),
            model: "deepseek-v4".to_string(),
            max_tokens: 65_536,
            ..Default::default()
        };
        let (check_name, status, detail, fix_hint) =
            model_max_tokens_capacity_check(Some(ds), &over_cfg)
                .expect("configured max_tokens 65536 > server 32768 must emit advisory warning");
        assert_eq!(check_name, "server max_tokens ceiling (/v1/models)");
        assert_eq!(status, DoctorCheckStatus::Warning);
        assert!(
            detail.contains("65536") && detail.contains("32768") && detail.contains("deepseek-v4"),
            "unexpected detail: {detail}"
        );
        assert!(fix_hint.is_some());
        assert!(
            model_max_tokens_capacity_check(Some(text_only), &over_cfg).is_none(),
            "configured max_tokens == server max_tokens must not warn"
        );

        // Step 4 & Step 7 vision target recognition when `/v1/models` advertises `modalities: ["text", "vision"]`
        // even for a model name (`deepseek-v4`) that does not match `looks_multimodal`.
        assert!(!looks_multimodal("deepseek-v4"));
        assert!(expected_visual_processing(
            "deepseek-v4",
            &over_cfg,
            ds.advertises_vision()
        ));
        let vision_target = resolve_vision_target_with_server_metadata(
            "deepseek-v4",
            &over_cfg,
            ds.advertises_vision(),
        )
        .expect("server-advertised vision modality must resolve a vision probe target");
        assert_eq!(vision_target.endpoint, "http://127.0.0.1:8000/v1");
        assert_eq!(vision_target.model, "deepseek-v4");
    }

    #[tokio::test]
    async fn llm_doctor_live_models_max_tokens_warning_and_vision_modalities_preserve_healthy_readiness(
    ) {
        use crate::boot::ReadinessEvidenceLevel;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 32768];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, ct, body) = if req.starts_with("GET /v1/models") {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"object":"list","data":[{"id":"deepseek-v4","context_length":131072,"max_tokens":32768,"modalities":["text","vision"]}]}"#,
                    )
                } else if req.starts_with("GET /get_server_info") {
                    (
                        "404 Not Found",
                        "application/json",
                        r#"{"error":"not found"}"#,
                    )
                } else if req.contains("image_url") && req.contains(RED_PNG_B64) {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"id":"v1","model":"deepseek-v4","choices":[{"index":0,"message":{"role":"assistant","content":"red"}}]}"#,
                    )
                } else if req.contains("image_url") && req.contains(BLUE_PNG_B64) {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"id":"v2","model":"deepseek-v4","choices":[{"index":0,"message":{"role":"assistant","content":"blue"}}]}"#,
                    )
                } else if (req.contains("\"stream\":true") || req.contains("\"stream\": true"))
                    && req.contains("\"calculator\"")
                {
                    (
                        "200 OK",
                        "text/event-stream",
                        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_s1\",\"type\":\"function\",\"function\":{\"name\":\"calculator\",\"arguments\":\"{\\\"expression\\\":\\\"2+2\\\"}\"}}]},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n",
                    )
                } else if req.contains("\"stream\":true") || req.contains("\"stream\": true") {
                    (
                        "200 OK",
                        "text/event-stream",
                        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n",
                    )
                } else if req.contains("\"calculator\"") {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"id":"tc1","model":"deepseek-v4","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_c1","type":"function","function":{"name":"calculator","arguments":"{\"expression\":\"2+2\"}"}}]}}]}"#,
                    )
                } else if req.contains("\"tools\"") && req.contains("directory_tree") {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"id":"tc2","model":"deepseek-v4","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_dt","type":"function","function":{"name":"directory_tree","arguments":"{\"path\":\".\",\"max_depth\":1}"}}]}}]}"#,
                    )
                } else if req.contains("\"role\":\"tool\"") || req.contains("<tool_result") {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"id":"s3","model":"deepseek-v4","choices":[{"index":0,"message":{"role":"assistant","content":"The workspace contains Cargo.toml and src."}}]}"#,
                    )
                } else {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"id":"c1","model":"deepseek-v4","choices":[{"index":0,"message":{"role":"assistant","content":"ok"}}],"usage":{"completion_tokens":1}}"#,
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let cfg = Config {
            endpoint: format!("http://{addr}/v1"),
            model: "deepseek-v4".to_string(),
            context_length: 131_072,
            max_tokens: 65_536,
            ..Default::default()
        };
        let report = run_llm_doctor(&cfg)
            .await
            .expect("advisory max_tokens warning must NOT fail healthy endpoint readiness");
        assert!(!report.had_failures);
        assert!(report.coding_ready);
        assert_eq!(
            report.readiness_level,
            ReadinessEvidenceLevel::FirstTaskVerified
        );

        // 1. Step 8 captured the `/v1/models` `max_tokens` ceiling advisory warning.
        let max_tok_check = report
            .server_capacity_checks
            .iter()
            .find(|c| c.name == "server max_tokens ceiling (/v1/models)")
            .expect("Step 8 must include `/v1/models` max_tokens ceiling advisory");
        assert_eq!(max_tok_check.status, CheckOutcome::Warn);
        assert!(max_tok_check.detail.contains("65536") && max_tok_check.detail.contains("32768"));

        // 2. Step 7 recognized `"modalities": ["text", "vision"]` and probed vision instead of skipping as text-only.
        let mm_check = report
            .capabilities
            .iter()
            .find(|c| c.name.starts_with("multimodal (vision"))
            .expect("Step 7 must include multimodal (vision) row");
        assert_eq!(mm_check.status, CheckOutcome::Pass, "{mm_check:?}");
        assert!(
            !mm_check
                .detail
                .contains("no vision modality configured (text-only model)"),
            "must not report text-only model when /v1/models advertises vision: {mm_check:?}"
        );

        srv.abort();
    }
}
