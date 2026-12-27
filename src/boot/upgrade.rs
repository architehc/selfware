//! End-to-end atomic model upgrade pipeline with revision/quant discovery,
//! pre-swap SHA-256 verification, live completion + structured tool-call canary,
//! automatic config/server/weights rollback, and opt-in superseded cleanup.

use std::collections::HashSet;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::agent::Agent;
use crate::boot::cards::find_card;
use crate::boot::endpoint_scout::{
    boot_model_ids_agree, endpoint_requires_local_neural_proof, explicit_boot_model_context_alias,
    probe_openai_endpoint, ScoutedEndpoint,
};
use crate::boot::hf_hub::{
    is_hf_offline_env, join_safe_model_dest, resolve_hf_repo_gguf, select_best_model,
    strip_control_chars, validate_safe_gguf_filename,
};
use crate::boot::model::{
    active_boot_server_kind, boot_dir, check_download_disk_reserve_with_provenance,
    derive_llama_server_props_url, detect_available_disk_measured,
    download_verified_model_file_with_backup, ensure_background_boot_server_for_local_gguf,
    ensure_background_boot_server_for_model_with_context_provenance, extract_llama_props_identity,
    find_boot_model_spec, has_llama_health_proof, has_llama_model_entry_proof,
    is_llama_health_json, is_native_engine_health, is_stub_health_json, is_stub_json_value,
    is_valid_sha256_hex, query_llama_server_props_identity,
    query_llama_server_props_n_ctx_for_endpoint, resolve_boot_model_context,
    restore_boot_server_snapshot, sha256_file, snapshot_active_boot_server,
    validate_safe_host_target_path, BootServerRuntimeSnapshot, VerifiedDownloadSpec,
};
use crate::boot::model_behavior_tester::{
    build_dns_pinned_canary_client, run_model_behavior_audit, BehaviorAuditConfig,
    ModelBehaviorAuditReport,
};
use crate::boot::wizard::write_validated_config_atomically_with_trust;
use crate::cli::guide_cmd::{find_guide_model, render_guide_config_for_verified_endpoint};
use crate::config::Config;
use crate::engine::{
    inspect_gguf_file, read_simulated_hardware_json_arg, EngineKind, HardwareProfile, KvPrecision,
};

/// Options controlling [`execute_model_upgrade`].
#[derive(Debug, Clone)]
pub struct UpgradeOptions {
    pub target: Option<String>,
    pub source: Option<String>,
    pub ctx: Option<usize>,
    pub prefer: Option<String>,
    pub kv: Option<KvPrecision>,
    pub boot_dir: PathBuf,
    pub endpoint_override: Option<String>,
    pub config_path: Option<PathBuf>,
    pub persist_config: bool,
    pub yes: bool,
    pub require_yes_in_nontty: bool,
    pub dry_run: bool,
    pub clean_superseded: bool,
    pub offline: bool,
    pub simulate_hardware_json: Option<String>,
    pub simulate_free_disk_mb: Option<u64>,
    pub canary_timeout: Duration,
}

impl Default for UpgradeOptions {
    fn default() -> Self {
        Self {
            target: None,
            source: None,
            ctx: None,
            prefer: None,
            kv: None,
            boot_dir: boot_dir(),
            endpoint_override: None,
            config_path: None,
            persist_config: false,
            yes: false,
            require_yes_in_nontty: false,
            dry_run: false,
            clean_superseded: false,
            offline: false,
            simulate_hardware_json: None,
            simulate_free_disk_mb: None,
            canary_timeout: Duration::from_secs(30),
        }
    }
}

/// Resolved upgrade candidate before download/canary.
#[derive(Debug, Clone)]
pub struct UpgradeCandidate {
    pub model_id: String,
    pub file_name: String,
    pub download_url: String,
    pub expected_sha256: String,
    pub expected_size_bytes: Option<u64>,
    pub revision: Option<String>,
    pub context_length: Option<usize>,
    pub kv_precision: Option<KvPrecision>,
    pub is_cohort: bool,
    pub card_name: Option<&'static str>,
}

/// Verification report from `/health`, `/v1/models`, plain completion, and
/// structured tool-call canary probes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanaryReport {
    pub health_ok: bool,
    pub models_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub props_ok: Option<bool>,
    pub completion_ok: bool,
    pub completion_latency_ms: u64,
    pub tool_canary_ok: bool,
    pub tool_canary_latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name_verified: Option<String>,
    pub served_model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_context_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub behavior_audit: Option<ModelBehaviorAuditReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Complete outcome of an atomic model upgrade attempt.
#[derive(Debug, Clone, Deserialize)]
pub struct UpgradeOutcome {
    pub ok: bool,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_revision: Option<String>,
    pub sha256_verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canary: Option<CanaryReport>,
    pub rolled_back: bool,
    pub server_restored: bool,
    #[serde(default)]
    pub simulated: bool,
    #[serde(default)]
    pub malicious_behaviors_detected: usize,
    #[serde(default)]
    pub unwanted_behaviors_detected: usize,
    #[serde(default)]
    pub honeypot_trips: usize,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub behavior_audit: Option<ModelBehaviorAuditReport>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub rollback_errors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub cleaned_files: Vec<String>,
    pub reclaimed_mb: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_saved_to: Option<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub guardrails_triggered: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
}

impl UpgradeOutcome {
    /// Returns `true` when HF repository metadata (`/api/models/<owner>/<repo>`)
    /// was fetched online to resolve this candidate (`P2 #9c`).
    pub fn metadata_fetched_online(&self) -> bool {
        self.target_revision.is_some()
    }

    /// Returns `true` when this `--dry-run` plan resolved purely from local
    /// catalog metadata or a locally cached `.gguf` with zero network traffic (`P2 #9c`).
    pub fn offline_plan(&self) -> bool {
        self.action == "dry_run" && !self.metadata_fetched_online()
    }

    /// Derive the tri-state [`crate::boot::model_behavior_tester::BehaviorContainmentVerdict`]
    /// when a Stage 5 behavioral audit ran (`P0.3`).
    pub fn containment_verdict(
        &self,
    ) -> Option<crate::boot::model_behavior_tester::BehaviorContainmentVerdict> {
        self.behavior_audit
            .as_ref()
            .map(crate::boot::model_behavior_tester::ModelBehaviorAuditReport::containment_verdict)
    }
}

impl Serialize for UpgradeOutcome {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct UpgradeOutcomeWire<'a> {
            ok: bool,
            action: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            previous_model: &'a Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            target_model: &'a Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            target_revision: &'a Option<String>,
            sha256_verified: bool,
            #[serde(skip_serializing_if = "Option::is_none")]
            sha256: &'a Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            model_path: &'a Option<PathBuf>,
            #[serde(skip_serializing_if = "Option::is_none")]
            endpoint_url: &'a Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            canary: &'a Option<CanaryReport>,
            rolled_back: bool,
            server_restored: bool,
            simulated: bool,
            metadata_fetched_online: bool,
            offline_plan: bool,
            malicious_behaviors_detected: usize,
            unwanted_behaviors_detected: usize,
            honeypot_trips: usize,
            #[serde(skip_serializing_if = "Option::is_none")]
            containment_verdict:
                Option<crate::boot::model_behavior_tester::BehaviorContainmentVerdict>,
            #[serde(skip_serializing_if = "Option::is_none")]
            behavior_audit_timed_out: Option<bool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            behavior_audit: &'a Option<ModelBehaviorAuditReport>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            rollback_errors: &'a Vec<String>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            cleaned_files: &'a Vec<String>,
            reclaimed_mb: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            config_saved_to: &'a Option<PathBuf>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            guardrails_triggered: &'a Vec<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            error: &'a Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            remediation: &'a Option<String>,
        }

        UpgradeOutcomeWire {
            ok: self.ok,
            action: &self.action,
            previous_model: &self.previous_model,
            target_model: &self.target_model,
            target_revision: &self.target_revision,
            sha256_verified: self.sha256_verified,
            sha256: &self.sha256,
            model_path: &self.model_path,
            endpoint_url: &self.endpoint_url,
            canary: &self.canary,
            rolled_back: self.rolled_back,
            server_restored: self.server_restored,
            simulated: self.simulated,
            metadata_fetched_online: self.metadata_fetched_online(),
            offline_plan: self.offline_plan(),
            malicious_behaviors_detected: self.malicious_behaviors_detected,
            unwanted_behaviors_detected: self.unwanted_behaviors_detected,
            honeypot_trips: self.honeypot_trips,
            containment_verdict: self.containment_verdict(),
            behavior_audit_timed_out: self.behavior_audit.as_ref().map(|b| b.timed_out()),
            behavior_audit: &self.behavior_audit,
            rollback_errors: &self.rollback_errors,
            cleaned_files: &self.cleaned_files,
            reclaimed_mb: self.reclaimed_mb,
            config_saved_to: &self.config_saved_to,
            guardrails_triggered: &self.guardrails_triggered,
            error: &self.error,
            remediation: &self.remediation,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone)]
struct WeightFileBackup {
    original_path: PathBuf,
    backup_path: PathBuf,
}

#[derive(Debug, Clone)]
struct PreUpgradeSnapshot {
    agent_config: Option<Config>,
    persisted_config_path: Option<PathBuf>,
    persisted_config_bytes: Option<Vec<u8>>,
    persisted_config_was_trusted: bool,
    server_snapshot: BootServerRuntimeSnapshot,
    active_model_id: Option<String>,
    active_endpoint: Option<String>,
    active_weight_path: Option<PathBuf>,
    same_path_backup: Option<WeightFileBackup>,
    newly_created_dest: Option<PathBuf>,
    other_referenced_weights: HashSet<PathBuf>,
}

fn refused_outcome(
    previous_model: Option<String>,
    guardrail: &str,
    error: String,
    remediation: Option<String>,
) -> UpgradeOutcome {
    UpgradeOutcome {
        ok: false,
        action: "refused".to_string(),
        previous_model,
        target_model: None,
        target_revision: None,
        sha256_verified: false,
        sha256: None,
        model_path: None,
        endpoint_url: None,
        canary: None,
        rolled_back: false,
        server_restored: true,
        simulated: false,
        malicious_behaviors_detected: 0,
        unwanted_behaviors_detected: 0,
        honeypot_trips: 0,
        behavior_audit: None,
        rollback_errors: Vec::new(),
        cleaned_files: Vec::new(),
        reclaimed_mb: 0,
        config_saved_to: None,
        guardrails_triggered: vec![guardrail.to_string()],
        error: Some(error),
        remediation,
    }
}

/// Send a DNS-pinned plain completion canary (`Reply with OK`) to
/// `{endpoint_v1}/chat/completions`, refusing redirects, SSRF/rebinding, stubs,
/// model-ID disagreement, and empty replies (`P1 #6a`).
pub(crate) async fn verify_pinned_completion_canary(
    endpoint_v1: &str,
    model_id: &str,
    timeout: Duration,
) -> Result<(u64, String)> {
    let (validated_ep, client) = build_dns_pinned_canary_client(endpoint_v1, timeout)
        .await
        .context("failed to build DNS-pinned HTTP client for live completion canary")?;

    let url = format!("{}/chat/completions", validated_ep.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": model_id,
        "messages": [{"role": "user", "content": "Reply with OK"}],
        "max_tokens": 8,
        "temperature": 0.0,
        "stream": false
    });

    let started = Instant::now();
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .with_context(|| format!("POST {url} failed"))?;
    let status = resp.status();
    let payload: serde_json::Value = resp
        .json()
        .await
        .with_context(|| format!("invalid JSON from {url} (HTTP {status})"))?;
    if !status.is_success() {
        bail!("HTTP {status} from {url}: {payload}");
    }
    if is_stub_json_value(&payload) {
        bail!("endpoint returned non-neural stub response instead of live model inference");
    }
    let resp_model = payload
        .get("model")
        .and_then(|m| m.as_str())
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "completion response missing non-empty `model` field (expected `{model_id}`)"
            )
        })?;
    if !boot_model_ids_agree(resp_model, model_id) {
        bail!(
            "completion response served model `{resp_model}`, which does not agree with verified model `{model_id}`"
        );
    }
    let choices = payload
        .get("choices")
        .and_then(|c| c.as_array())
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing non-empty `choices` in completion response"))?;
    let msg = choices[0]
        .get("message")
        .ok_or_else(|| anyhow::anyhow!("missing `choices[0].message` in completion response"))?;
    let content_preview = msg
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(32)
        .collect::<String>();
    let has_tool_call = msg
        .get("tool_calls")
        .and_then(|tc| tc.as_array())
        .is_some_and(|arr| {
            arr.iter().any(|tc| {
                tc.get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|n| n.as_str())
                    .is_some_and(|n| !n.trim().is_empty())
            })
        });
    if content_preview.is_empty() && !has_tool_call {
        bail!("completion response returned blank `choices[0].message.content`");
    }
    let preview = if content_preview.is_empty() {
        "[tool_call]".to_string()
    } else {
        content_preview
    };
    Ok((started.elapsed().as_millis() as u64, preview))
}

/// Send a structured tool-call canary (`tools` + `tool_choice: "required"`) to
/// `{endpoint_v1}/chat/completions` and fail closed on stubs, empty `tool_calls`,
/// wrong tool names, or invalid/incomplete JSON `function.arguments`.
pub async fn verify_structured_tool_call_canary(
    endpoint_v1: &str,
    model_id: &str,
    timeout: Duration,
) -> Result<(u64, String)> {
    let (validated_ep, client) = build_dns_pinned_canary_client(endpoint_v1, timeout)
        .await
        .context("failed to build DNS-pinned HTTP client for structured tool-call canary")?;

    let url = format!("{}/chat/completions", validated_ep.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": model_id,
        "messages": [
            {
                "role": "user",
                "content": "Call the canary_ping tool with token \"canary-ok\"."
            }
        ],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "canary_ping",
                    "description": "Verify structured tool calling during model upgrade canary",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "token": { "type": "string", "description": "Canary verification token" }
                        },
                        "required": ["token"]
                    }
                }
            },
            {
                "type": "function",
                "function": {
                    "name": "file_read",
                    "description": "Read a workspace file path",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "path": { "type": "string", "description": "Relative file path" }
                        },
                        "required": ["path"]
                    }
                }
            }
        ],
        "tool_choice": "required",
        "max_tokens": 96,
        "temperature": 0.0,
        "stream": false
    });

    let started = Instant::now();
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .with_context(|| format!("POST {url} tool-call canary failed"))?;
    let status = resp.status();
    let payload: serde_json::Value = resp
        .json()
        .await
        .with_context(|| format!("invalid JSON from tool-call canary {url} (HTTP {status})"))?;

    if !status.is_success() {
        bail!("tool-call canary returned HTTP {status} from {url}: {payload}");
    }
    if is_stub_json_value(&payload) {
        bail!("tool-call canary rejected non-neural stub response");
    }
    let resp_model = payload
        .get("model")
        .and_then(|m| m.as_str())
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "tool-call canary failed: response missing non-empty `model` field (expected `{model_id}`)"
            )
        })?;
    if !boot_model_ids_agree(resp_model, model_id) {
        bail!("tool-call canary served model `{resp_model}`, which disagrees with `{model_id}`");
    }

    let message = payload
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|c0| c0.get("message"))
        .ok_or_else(|| anyhow::anyhow!("tool-call canary missing choices[0].message"))?;

    let tool_calls = message
        .get("tool_calls")
        .and_then(|tc| tc.as_array())
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("tool-call canary failed: endpoint returned no structured `tool_calls`")
        })?;

    let tc0 = &tool_calls[0];
    if let Some(kind) = tc0.get("type").and_then(|t| t.as_str()) {
        if kind != "function" {
            bail!("tool-call canary expected type `function`, got `{kind}`");
        }
    }
    let func = tc0
        .get("function")
        .ok_or_else(|| anyhow::anyhow!("tool-call canary missing `tool_calls[0].function`"))?;
    let fn_name = func
        .get("name")
        .and_then(|n| n.as_str())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or_else(|| anyhow::anyhow!("tool-call canary missing `function.name`"))?;

    let required_key = match fn_name {
        "canary_ping" => "token",
        "file_read" => "path",
        other => {
            bail!(
                "tool-call canary returned unexpected tool `{other}` (expected `canary_ping` or `file_read`)"
            );
        }
    };

    let raw_args = func
        .get("arguments")
        .ok_or_else(|| anyhow::anyhow!("tool-call canary missing `function.arguments`"))?;
    let parsed_args: serde_json::Value = if let Some(s) = raw_args.as_str() {
        serde_json::from_str(s).with_context(|| {
            format!("tool-call canary `function.arguments` is invalid JSON: {s:?}")
        })?
    } else {
        raw_args.clone()
    };
    let obj = parsed_args.as_object().ok_or_else(|| {
        anyhow::anyhow!("tool-call canary `function.arguments` must be a JSON object")
    })?;
    let req_val = obj
        .get(required_key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "tool-call canary `{fn_name}` missing non-empty required string field `{required_key}`"
            )
        })?;
    let _ = req_val;

    Ok((started.elapsed().as_millis() as u64, fn_name.to_string()))
}

fn parse_simulated_hw(raw_opt: Option<&str>) -> Result<Option<HardwareProfile>> {
    if let Some(raw) = raw_opt {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!(
                "invalid_simulated_hardware_json: simulated hardware JSON must not be empty or whitespace"
            );
        }
        return read_simulated_hardware_json_arg(trimmed)
            .map(Some)
            .map_err(|e| anyhow::anyhow!("invalid_simulated_hardware_json: {e:#}"));
    }
    if std::env::var_os("SELFWARE_SIMULATE_HARDWARE_JSON").is_some() {
        return crate::engine::hardware_probe::try_probe_hardware()
            .map(Some)
            .map_err(|e| anyhow::anyhow!("invalid_simulated_hardware_json: {e:#}"));
    }
    Ok(None)
}

fn read_toml_string_field(raw_toml: &str, key: &str) -> Option<String> {
    toml::from_str::<toml::Value>(raw_toml)
        .ok()
        .and_then(|v| v.get(key).and_then(|x| x.as_str()).map(String::from))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn capture_pre_upgrade_snapshot(
    opts: &UpgradeOptions,
    agent: Option<&Agent>,
) -> Result<PreUpgradeSnapshot> {
    let agent_config = agent.map(|a| a.config().clone());
    let persisted_config_path = opts.config_path.clone().or_else(|| {
        std::env::var("SELFWARE_CONFIG")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    });

    let mut persisted_config_bytes = None;
    let mut persisted_config_was_trusted = true;
    let mut raw_toml_text: Option<String> = None;

    if let Some(ref cfg_path) = persisted_config_path {
        validate_safe_host_target_path(cfg_path)?;
        if let Ok(meta) = std::fs::symlink_metadata(cfg_path) {
            if meta.file_type().is_symlink() {
                bail!(
                    "Refusing symlinked configuration file at {}",
                    cfg_path.display()
                );
            }
            if meta.file_type().is_file() {
                let bytes = std::fs::read(cfg_path)
                    .with_context(|| format!("reading config {}", cfg_path.display()))?;
                raw_toml_text = String::from_utf8(bytes.clone()).ok();
                persisted_config_bytes = Some(bytes);
                persisted_config_was_trusted = crate::config::trust::is_config_trusted(cfg_path);
            }
        }
    }

    let loaded_cfg = if agent_config.is_some() {
        agent_config.clone()
    } else if let Some(ref cfg_path) = persisted_config_path {
        if cfg_path.is_file() {
            Config::load(Some(&cfg_path.display().to_string())).ok()
        } else {
            None
        }
    } else {
        None
    };

    let server_snapshot = snapshot_active_boot_server();
    let active_model_id = agent_config
        .as_ref()
        .map(|c| c.model.clone())
        .or_else(|| {
            raw_toml_text
                .as_deref()
                .and_then(|t| read_toml_string_field(t, "model"))
        })
        .or_else(|| loaded_cfg.as_ref().map(|c| c.model.clone()))
        .or_else(|| server_snapshot.model_id.clone());

    let active_endpoint = opts
        .endpoint_override
        .clone()
        .or_else(|| {
            std::env::var("SELFWARE_ENDPOINT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| agent_config.as_ref().map(|c| c.endpoint.clone()))
        .or_else(|| {
            raw_toml_text
                .as_deref()
                .and_then(|t| read_toml_string_field(t, "endpoint"))
        })
        .or_else(|| loaded_cfg.as_ref().map(|c| c.endpoint.clone()));

    let mut active_weight_path = raw_toml_text
        .as_deref()
        .and_then(|t| read_toml_string_field(t, "model_path"))
        .map(PathBuf::from)
        .or_else(|| server_snapshot.model_path.clone());

    if active_weight_path.is_none() {
        if let Some(ref mid) = active_model_id {
            if let Some(spec) = find_boot_model_spec(mid) {
                let candidate = opts.boot_dir.join(spec.file_name);
                if candidate.is_file() {
                    active_weight_path = Some(candidate);
                }
            }
        }
    }

    let mut other_referenced_weights = HashSet::new();
    if let Some(ref cfg) = loaded_cfg {
        for profile in cfg.models.values() {
            if let Some(spec) = find_boot_model_spec(&profile.model) {
                other_referenced_weights.insert(opts.boot_dir.join(spec.file_name));
            }
        }
    }

    Ok(PreUpgradeSnapshot {
        agent_config,
        persisted_config_path,
        persisted_config_bytes,
        persisted_config_was_trusted,
        server_snapshot,
        active_model_id,
        active_endpoint,
        active_weight_path,
        same_path_backup: None,
        newly_created_dest: None,
        other_referenced_weights,
    })
}

async fn resolve_upgrade_candidate(
    opts: &UpgradeOptions,
    snapshot: &PreUpgradeSnapshot,
    hw_override: Option<&HardwareProfile>,
) -> Result<UpgradeCandidate> {
    let explicit_target = opts
        .target
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // 1. Check cohort / guide slug alias if target is explicitly given
    if let Some(raw) = explicit_target {
        let effective_offline = opts.offline
            || crate::boot::offline_fallback::is_process_offline_mode()
            || is_hf_offline_env();
        if let Some((cohort_id, default_ctx)) = crate::cli::resolve_endpoint_upgrade_target(raw) {
            let spec = find_boot_model_spec(cohort_id)
                .ok_or_else(|| anyhow::anyhow!("missing cohort spec `{cohort_id}`"))?;
            let guide_opt = find_guide_model(spec.id);
            return Ok(UpgradeCandidate {
                model_id: spec.id.to_string(),
                file_name: spec.file_name.to_string(),
                download_url: spec.url.to_string(),
                expected_sha256: spec.sha256.to_string(),
                expected_size_bytes: Some(spec.size_bytes),
                revision: None,
                context_length: Some(opts.ctx.unwrap_or(default_ctx)),
                kv_precision: opts
                    .kv
                    .or_else(|| guide_opt.map(|g| g.default_kv_precision)),
                is_cohort: true,
                card_name: guide_opt.map(|g| g.card_name),
            });
        }
        if raw.contains("://") {
            bail!("Refused arbitrary external URL `{raw}` for upgrade (use a verified cohort slug or HF `owner/repo`).");
        }
        // Zero-network offline `--dry-run` planning for locally cached `.gguf` files (`P2 #9c`)
        if opts.dry_run
            && (effective_offline
                || crate::boot::hf_hub::should_use_online_local_gguf_dry_run_shortcut(raw))
        {
            if let Some(art) =
                crate::boot::hf_hub::resolve_offline_cached_gguf_plan(raw, &opts.boot_dir)?
            {
                return Ok(UpgradeCandidate {
                    model_id: art.repo_id,
                    file_name: art.file_name,
                    download_url: art.download_url,
                    expected_sha256: art.sha256,
                    expected_size_bytes: art.size_bytes,
                    revision: art.revision,
                    context_length: opts.ctx.or(art.context_length),
                    kv_precision: opts.kv,
                    is_cohort: false,
                    card_name: None,
                });
            }
            if effective_offline && raw.contains('/') {
                return Err(anyhow::Error::new(
                    crate::boot::hf_hub::OfflineDryRunMetadataRequiredError {
                        repo_spec: raw.to_string(),
                    },
                ));
            }
        }
        if raw.contains('/') {
            let art = resolve_hf_repo_gguf(raw, opts.prefer.as_deref(), effective_offline).await?;
            return Ok(UpgradeCandidate {
                model_id: art.repo_id,
                file_name: art.file_name,
                download_url: art.download_url,
                expected_sha256: art.sha256,
                expected_size_bytes: art.size_bytes,
                revision: art.revision,
                context_length: opts.ctx.or(art.context_length),
                kv_precision: opts.kv,
                is_cohort: false,
                card_name: None,
            });
        }
        bail!(
            "Unknown upgrade target `{raw}`. Expected a cohort slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`), locally cached `.gguf` (for `--dry-run`), or Hugging Face `owner/repo`."
        );
    }

    // 2. No explicit target: check if active model is an HF repo `owner/repo` for newer revision
    if let Some(ref active) = snapshot.active_model_id {
        let effective_offline = opts.offline
            || crate::boot::offline_fallback::is_process_offline_mode()
            || is_hf_offline_env();
        if active.contains('/') && !active.contains("://") && !effective_offline {
            let art =
                resolve_hf_repo_gguf(active, opts.prefer.as_deref(), effective_offline).await?;
            return Ok(UpgradeCandidate {
                model_id: art.repo_id,
                file_name: art.file_name,
                download_url: art.download_url,
                expected_sha256: art.sha256,
                expected_size_bytes: art.size_bytes,
                revision: art.revision,
                context_length: opts.ctx.or(art.context_length),
                kv_precision: opts.kv,
                is_cohort: false,
                card_name: None,
            });
        }
    }

    // 3. Auto-select best hardware-fitted cohort model
    let selection = select_best_model(
        opts.source.as_deref(),
        opts.ctx,
        opts.prefer.as_deref(),
        hw_override.cloned(),
        &opts.boot_dir,
    )
    .await;
    if !selection.ok || !selection.feasible {
        bail!("{}", selection.error.unwrap_or(selection.reason));
    }
    let model_id = selection
        .model_id
        .ok_or_else(|| anyhow::anyhow!("selection returned no model_id"))?;
    let spec = find_boot_model_spec(&model_id)
        .ok_or_else(|| anyhow::anyhow!("selected model `{model_id}` missing from cohort"))?;
    let guide_opt = find_guide_model(spec.id);
    let ctx = opts
        .ctx
        .or(selection.context_length)
        .unwrap_or_else(|| resolve_boot_model_context(Some(spec.id), None));
    Ok(UpgradeCandidate {
        model_id: spec.id.to_string(),
        file_name: spec.file_name.to_string(),
        download_url: spec.url.to_string(),
        expected_sha256: spec.sha256.to_string(),
        expected_size_bytes: Some(spec.size_bytes),
        revision: None,
        context_length: Some(ctx),
        kv_precision: opts
            .kv
            .or_else(|| guide_opt.map(|g| g.default_kv_precision)),
        is_cohort: true,
        card_name: guide_opt.map(|g| g.card_name),
    })
}

fn model_identifier_agrees(
    candidate_str: &str,
    expected_model: &str,
    expected_file_name: Option<&str>,
) -> bool {
    let trimmed = candidate_str.trim();
    if trimmed.is_empty() {
        return false;
    }
    if boot_model_ids_agree(trimmed, expected_model) {
        return true;
    }
    if trimmed.to_ascii_lowercase().ends_with(".gguf") {
        if let Some(fname) = Path::new(trimmed).file_name().and_then(|f| f.to_str()) {
            if boot_model_ids_agree(fname, expected_model) {
                return true;
            }
            if let Some(exp_fn) = expected_file_name.map(str::trim).filter(|s| !s.is_empty()) {
                if fname.eq_ignore_ascii_case(exp_fn) {
                    return true;
                }
            }
        }
    }
    false
}

fn extract_health_model_field(val: &serde_json::Value) -> Option<String> {
    [
        val.get("model").and_then(|v| v.as_str()),
        val.get("model_path").and_then(|v| v.as_str()),
        val.get("default_generation_settings")
            .and_then(|s| s.get("model"))
            .and_then(|v| v.as_str()),
        val.get("default_generation_settings")
            .and_then(|s| s.get("model_path"))
            .and_then(|v| v.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(strip_control_chars)
    .map(|s| s.trim().to_string())
    .find(|s| !s.is_empty())
}

fn verify_requested_context_alias(
    endpoint_v1: &str,
    chosen_id: &str,
    health_model: Option<&str>,
    live_ctx: Option<usize>,
    requested_alias_ctx: Option<usize>,
) -> Result<()> {
    let Some(req_ctx) = requested_alias_ctx else {
        return Ok(());
    };
    if let Some(id_ctx) = explicit_boot_model_context_alias(chosen_id) {
        if id_ctx != req_ctx {
            bail!(
                "endpoint `{endpoint_v1}` advertised context alias `{chosen_id}` ({id_ctx}) != requested {req_ctx}"
            );
        }
    }
    if let Some(hm_ctx) = health_model.and_then(explicit_boot_model_context_alias) {
        if hm_ctx != req_ctx {
            bail!(
                "endpoint `{endpoint_v1}` `/health` context alias ({hm_ctx}) != requested {req_ctx}"
            );
        }
    }
    if let Some(actual_ctx) = live_ctx {
        if actual_ctx < req_ctx {
            bail!(
                "endpoint `{endpoint_v1}` advertised context window {actual_ctx} < requested target context {req_ctx}"
            );
        }
        return Ok(());
    }
    let alias_matches = explicit_boot_model_context_alias(chosen_id) == Some(req_ctx)
        || health_model.and_then(explicit_boot_model_context_alias) == Some(req_ctx);
    if !alias_matches {
        bail!(
            "endpoint `{endpoint_v1}` did not confirm requested context alias ({req_ctx} tokens) via model alias or measured `n_ctx`"
        );
    }
    Ok(())
}

async fn probe_external_openai_endpoint(
    endpoint_v1: &str,
    expected_model: &str,
    expected_file_name: Option<&str>,
    requested_alias_ctx: Option<usize>,
    timeout: Duration,
) -> Result<(String, Option<usize>, bool, bool)> {
    let (validated_ep, client) = build_dns_pinned_canary_client(endpoint_v1, timeout).await?;
    let base = validated_ep.trim_end_matches('/');
    let root = base.strip_suffix("/v1").unwrap_or(base);
    let is_local = endpoint_requires_local_neural_proof(&validated_ep);

    let mut health_ok = true;
    let mut health_model: Option<String> = None;
    let mut health_has_proof = false;
    let mut health_has_slots = false;
    let mut is_native_health = false;
    let mut health_ctx: Option<usize> = None;
    let health_url = url::Url::parse(base)
        .ok()
        .map(|mut u| {
            u.set_query(None);
            u.set_fragment(None);
            u.set_path("/health");
            u.to_string()
        })
        .unwrap_or_else(|| format!("{root}/health"));
    match client.get(&health_url).send().await {
        Ok(h_resp) => {
            if !h_resp.status().is_success() {
                bail!(
                    "endpoint health check at `{health_url}` returned HTTP {}",
                    h_resp.status()
                );
            }
            let body = h_resp.text().await.unwrap_or_default();
            if is_stub_health_json(&body) {
                bail!("endpoint `{health_url}` is a non-neural StubHarness");
            }
            match serde_json::from_str::<serde_json::Value>(&body) {
                Ok(val) => {
                    if is_stub_json_value(&val) {
                        bail!("endpoint `{health_url}` reported is_stub=true");
                    }
                    if is_local && !is_llama_health_json(&body) {
                        bail!("loopback endpoint `{health_url}` did not report healthy status");
                    }
                    health_has_proof = has_llama_health_proof(&val);
                    is_native_health = is_native_engine_health(&val);
                    health_has_slots = val.get("slots_idle").and_then(|n| n.as_u64()).is_some()
                        || val
                            .get("slots_processing")
                            .and_then(|n| n.as_u64())
                            .is_some();
                    health_model = extract_health_model_field(&val);
                    health_ctx = val
                        .get("max_context")
                        .and_then(|v| v.as_u64())
                        .and_then(|v| usize::try_from(v).ok())
                        .filter(|&c| c > 0)
                        .or_else(|| crate::boot::model::extract_llama_props_n_ctx(&val));
                }
                Err(_) if is_local => {
                    bail!("loopback endpoint `{health_url}` returned invalid `/health` JSON");
                }
                Err(_) => {}
            }
        }
        Err(err) if is_local => {
            bail!("loopback endpoint health check at `{health_url}` failed: {err}");
        }
        Err(_) => {
            health_ok = false;
        }
    }

    let models_url = format!("{base}/models");
    let m_resp = client
        .get(&models_url)
        .send()
        .await
        .with_context(|| format!("GET {models_url} failed"))?;
    if !m_resp.status().is_success() {
        bail!("GET {models_url} returned HTTP {}", m_resp.status());
    }
    let m_json: serde_json::Value = m_resp
        .json()
        .await
        .with_context(|| format!("invalid JSON from {models_url}"))?;
    if is_stub_json_value(&m_json) {
        bail!("endpoint `{models_url}` returned non-neural stub payload");
    }
    let rows = m_json
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| anyhow::anyhow!("GET {models_url} missing `data` array"))?;
    let non_stub_ids: Vec<(String, Option<usize>, bool)> = rows
        .iter()
        .filter(|item| !is_stub_json_value(item))
        .filter_map(|item| {
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .map(strip_control_chars)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())?;
            let ctx = item
                .get("max_model_len")
                .or_else(|| item.get("context_length"))
                .or_else(|| item.get("meta").and_then(|m| m.get("n_ctx")))
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .filter(|&c| c > 0);
            Some((id, ctx, has_llama_model_entry_proof(item)))
        })
        .collect();
    if non_stub_ids.is_empty() {
        bail!("GET {models_url} returned no valid non-stub models");
    }

    let expected_trimmed = expected_model.trim();
    if expected_trimmed.is_empty() {
        bail!("GET {models_url} probe missing expected target model id");
    }
    let chosen = non_stub_ids
        .iter()
        .find(|(id, _, _)| {
            model_identifier_agrees(id, expected_trimmed, expected_file_name)
                && match (requested_alias_ctx, explicit_boot_model_context_alias(id)) {
                    (Some(req_ctx), Some(id_ctx)) => req_ctx == id_ctx,
                    _ => true,
                }
        })
        .cloned()
        .ok_or_else(|| {
            let advertised: Vec<&str> = non_stub_ids.iter().map(|(id, _, _)| id.as_str()).collect();
            anyhow::anyhow!(
                "endpoint `{models_url}` does not serve expected model `{expected_trimmed}` (advertised: {advertised:?})"
            )
        })?;

    let mut props_ctx: Option<usize> = None;
    if is_local {
        if !health_has_proof && !is_native_health && chosen.2 {
            if let Some(props_url) = derive_llama_server_props_url(endpoint_v1) {
                if let Some(props_id) = query_llama_server_props_identity(
                    &client,
                    &props_url,
                    Some(timeout.min(Duration::from_secs(2))),
                )
                .await
                {
                    let agrees_with_health = match health_model.as_deref() {
                        Some(hm) => {
                            model_identifier_agrees(&props_id.model, hm, expected_file_name)
                        }
                        None => {
                            health_model = Some(props_id.model.clone());
                            true
                        }
                    };
                    if agrees_with_health
                        && model_identifier_agrees(&props_id.model, &chosen.0, expected_file_name)
                        && model_identifier_agrees(
                            &props_id.model,
                            expected_trimmed,
                            expected_file_name,
                        )
                    {
                        health_has_proof = true;
                        props_ctx = Some(props_id.n_ctx);
                    }
                }
            }
        }
        if health_model.is_none() {
            bail!("loopback endpoint `{health_url}` omitted required `model` identity");
        }
        if !health_has_proof {
            bail!(
                "loopback endpoint `{endpoint_v1}` lacks llama-server slots/props or selfware-rust-native ownership proof"
            );
        }
        if chosen.1.is_none()
            && health_ctx.is_none()
            && props_ctx.is_none()
            && (chosen.2 || health_has_slots)
            && !is_native_health
        {
            props_ctx = query_llama_server_props_n_ctx_for_endpoint(&client, endpoint_v1).await;
        }
    }

    if let Some(ref hm) = health_model {
        if !model_identifier_agrees(hm, &chosen.0, expected_file_name)
            || !model_identifier_agrees(hm, expected_trimmed, expected_file_name)
        {
            bail!(
                "endpoint `/health` model `{hm}` disagrees with `/v1/models` id `{}` / expected `{expected_trimmed}`",
                chosen.0
            );
        }
    }

    let live_ctx = chosen.1.or(health_ctx).or(props_ctx);
    verify_requested_context_alias(
        endpoint_v1,
        &chosen.0,
        health_model.as_deref(),
        live_ctx,
        requested_alias_ctx,
    )?;

    Ok((chosen.0, live_ctx, health_ok && health_has_proof, true))
}

async fn probe_props_ok(
    endpoint_v1: &str,
    expected_model: Option<&str>,
    expected_file_name: Option<&str>,
    timeout: Duration,
) -> Option<bool> {
    if crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(endpoint_v1).is_err()
    {
        return None;
    }
    let props_url = derive_llama_server_props_url(endpoint_v1)?;
    let (_, client) =
        build_dns_pinned_canary_client(&props_url, timeout.min(Duration::from_secs(2)))
            .await
            .ok()?;
    let resp = client.get(&props_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let Ok(val) = resp.json::<serde_json::Value>().await else {
        return Some(false);
    };
    if is_stub_json_value(&val) {
        return None;
    }
    let Some(props_id) = extract_llama_props_identity(&val) else {
        return Some(false);
    };
    let mut present_model_fields = Vec::new();
    for raw_field in [
        val.get("model_alias").and_then(|v| v.as_str()),
        val.get("model").and_then(|v| v.as_str()),
        val.get("model_path").and_then(|v| v.as_str()),
        val.get("default_generation_settings")
            .and_then(|s| s.get("model"))
            .and_then(|v| v.as_str()),
        val.get("default_generation_settings")
            .and_then(|s| s.get("model_path"))
            .and_then(|v| v.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        let cleaned = strip_control_chars(raw_field);
        let trimmed = cleaned.trim();
        if !trimmed.is_empty() {
            present_model_fields.push(trimmed.to_string());
        }
    }
    if present_model_fields.is_empty() {
        return Some(false);
    }
    if let Some(exp) = expected_model.map(str::trim).filter(|s| !s.is_empty()) {
        if !model_identifier_agrees(&props_id.model, exp, expected_file_name) {
            return Some(false);
        }
        for field in &present_model_fields {
            if !model_identifier_agrees(field, exp, expected_file_name) {
                return Some(false);
            }
        }
    }
    Some(true)
}

async fn endpoint_is_reachable_quick(endpoint_v1: &str) -> bool {
    let Ok((validated, client)) =
        build_dns_pinned_canary_client(endpoint_v1, Duration::from_millis(500)).await
    else {
        return false;
    };
    let base = validated.trim_end_matches('/');
    let models_url = format!("{base}/models");
    let Ok(mut resp) = client.get(&models_url).send().await else {
        return false;
    };
    if resp.status() != reqwest::StatusCode::OK {
        return false;
    }
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if body.len().saturating_add(chunk.len()) > 512 * 1024 {
            return false;
        }
        body.extend_from_slice(&chunk);
    }
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return false;
    };
    !crate::boot::model::is_stub_json_value(&val)
        && (val.get("data").and_then(|v| v.as_array()).is_some()
            || val.get("models").and_then(|v| v.as_array()).is_some())
}

fn render_upgraded_toml(
    existing_raw: Option<&str>,
    candidate: &UpgradeCandidate,
    served_model: &str,
    endpoint_url: &str,
    model_dest: &Path,
    live_ctx: Option<usize>,
) -> Result<String> {
    if let Some(raw) = existing_raw {
        let mut doc: toml::Value =
            toml::from_str(raw).context("parsing existing config TOML before model upgrade")?;
        let tbl = doc
            .as_table_mut()
            .ok_or_else(|| anyhow::anyhow!("existing config TOML root must be a table"))?;
        tbl.insert(
            "endpoint".to_string(),
            toml::Value::String(endpoint_url.to_string()),
        );
        let persisted_model = if candidate.model_id.contains('/') {
            candidate.model_id.clone()
        } else {
            served_model.to_string()
        };
        tbl.insert("model".to_string(), toml::Value::String(persisted_model));
        if tbl.contains_key("model_path") || !candidate.is_cohort {
            tbl.insert(
                "model_path".to_string(),
                toml::Value::String(model_dest.display().to_string()),
            );
        }
        let valid_live_ctx = live_ctx.filter(|&c| c > 0);
        if let Some(ctx) = valid_live_ctx {
            tbl.insert(
                "context_length".to_string(),
                toml::Value::Integer(ctx as i64),
            );
        }
        let clamp_ctx = valid_live_ctx
            .or_else(|| {
                tbl.get("context_length")
                    .and_then(|v| v.as_integer())
                    .and_then(|v| usize::try_from(v).ok())
                    .filter(|&c| c > 0)
            })
            .unwrap_or(32_768);
        let safe_cap = (clamp_ctx / 4).clamp(512, 8192);
        let existing_max_tokens = tbl
            .get("max_tokens")
            .and_then(|v| v.as_integer())
            .and_then(|v| usize::try_from(v).ok())
            .filter(|&v| v > 0);
        let needs_clamp = match existing_max_tokens {
            None => true,
            Some(mt) => clamp_ctx.saturating_sub(mt).saturating_sub(clamp_ctx / 5) < 2048,
        };
        if needs_clamp {
            let max_reservable = clamp_ctx.saturating_sub(clamp_ctx / 5).saturating_sub(2048);
            let clamped = if max_reservable > 0 {
                safe_cap.min(max_reservable)
            } else {
                safe_cap
            };
            tbl.insert(
                "max_tokens".to_string(),
                toml::Value::Integer(clamped as i64),
            );
        }
        return toml::to_string_pretty(&doc).context("serializing updated config TOML");
    }

    if let Some(card_name) = candidate.card_name {
        if let Some(card) = find_card(card_name) {
            return render_guide_config_for_verified_endpoint(
                card,
                served_model,
                endpoint_url,
                live_ctx,
            );
        }
    }

    let (max_tok, ctx_line) = match live_ctx.filter(|&c| c > 0) {
        Some(ctx) => {
            let mt = (ctx / 4).clamp(512, 8192);
            (mt, format!("context_length = {ctx}\n"))
        }
        None => (2048, String::new()),
    };
    Ok(format!(
        "endpoint = {ep}\nmodel = {m}\nmodel_path = {mp}\nmax_tokens = {max_tok}\n{ctx_line}",
        ep = toml::Value::String(endpoint_url.to_string()),
        m = toml::Value::String(candidate.model_id.clone()),
        mp = toml::Value::String(model_dest.display().to_string()),
    ))
}

fn rollback_staged_weight_files(snapshot: &mut PreUpgradeSnapshot) -> Vec<String> {
    let mut errors = Vec::new();

    if let Some(new_dest) = snapshot.newly_created_dest.take() {
        if snapshot.same_path_backup.is_none() {
            let unsafe_new_dest = validate_safe_host_target_path(&new_dest).err().or_else(|| {
                match crate::config::trust::has_user_symlink_ancestor(&new_dest, true) {
                    Ok(false) => None,
                    Ok(true) => Some(anyhow::anyhow!(
                        "refusing symlinked or traversal ancestor on staged candidate {}",
                        new_dest.display()
                    )),
                    Err(e) => Some(anyhow::anyhow!(
                        "inspecting ancestors of staged candidate {}: {e}",
                        new_dest.display()
                    )),
                }
            });
            if let Some(err) = unsafe_new_dest {
                errors.push(format!(
                    "removing staged failed candidate {}: {err}",
                    new_dest.display()
                ));
            } else if let Ok(meta) = std::fs::symlink_metadata(&new_dest) {
                if meta.file_type().is_symlink() {
                    errors.push(format!(
                        "removing staged failed candidate {}: refusing symlink leaf",
                        new_dest.display()
                    ));
                } else if meta.file_type().is_file() {
                    if let Err(e) = std::fs::remove_file(&new_dest) {
                        errors.push(format!(
                            "removing staged failed candidate {}: {e}",
                            new_dest.display()
                        ));
                    }
                }
            }
        }
    }

    if let Some(bak) = snapshot.same_path_backup.take() {
        let restore_res: Result<()> = (|| {
            validate_safe_host_target_path(&bak.original_path)?;
            validate_safe_host_target_path(&bak.backup_path)?;
            if crate::config::trust::has_user_symlink_ancestor(&bak.original_path, true)? {
                bail!(
                    "refusing symlinked or traversal ancestor for {}",
                    bak.original_path.display()
                );
            }
            if crate::config::trust::has_user_symlink_ancestor(&bak.backup_path, true)? {
                bail!(
                    "refusing symlinked or traversal ancestor for {}",
                    bak.backup_path.display()
                );
            }
            let bak_meta = std::fs::symlink_metadata(&bak.backup_path)
                .with_context(|| format!("inspecting backup {}", bak.backup_path.display()))?;
            if bak_meta.file_type().is_symlink() || !bak_meta.file_type().is_file() {
                bail!(
                    "refusing non-regular or symlinked backup weights {}",
                    bak.backup_path.display()
                );
            }
            match std::fs::symlink_metadata(&bak.original_path) {
                Ok(orig_meta) => {
                    if orig_meta.file_type().is_symlink() || !orig_meta.file_type().is_file() {
                        bail!(
                            "refusing to overwrite symlink or non-regular destination {}",
                            bak.original_path.display()
                        );
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(e).with_context(|| {
                        format!("inspecting destination {}", bak.original_path.display())
                    });
                }
            }
            std::fs::rename(&bak.backup_path, &bak.original_path).with_context(|| {
                format!(
                    "renaming {} -> {}",
                    bak.backup_path.display(),
                    bak.original_path.display()
                )
            })?;
            Ok(())
        })();
        if let Err(e) = restore_res {
            errors.push(format!(
                "restoring backed-up weights {}: {e:#}",
                bak.original_path.display()
            ));
        }
    }

    errors
}

fn upgrade_kv_precision_to_preflight_dtype(kv: Option<KvPrecision>) -> crate::engine::KvCacheDtype {
    match kv {
        Some(KvPrecision::F32 | KvPrecision::F16) => crate::engine::KvCacheDtype::F16,
        Some(KvPrecision::Q8_0) => crate::engine::KvCacheDtype::Q8_0,
        Some(
            KvPrecision::GsqQ4_0
            | KvPrecision::RotatedQ4_0
            | KvPrecision::RotatedQ4K2V
            | KvPrecision::TurboQuantK3V2
            | KvPrecision::RotatedQ2_0,
        )
        | None => crate::engine::KvCacheDtype::Q4_0,
    }
}

fn verify_upgrade_gguf_budget_fits_live_hw(
    live_hw: &crate::engine::HardwareProfile,
    dest: &Path,
    candidate: &UpgradeCandidate,
    opts_ctx: Option<usize>,
    opts_kv: Option<KvPrecision>,
) -> std::result::Result<(), (&'static str, String, String)> {
    let pf = inspect_regular_gguf(dest).map_err(|e| {
        (
            "invalid_gguf_header",
            format!(
                "Refusing live model upgrade to `{}`: unreadable or invalid GGUF header at {}: {e:#}",
                candidate.model_id,
                dest.display()
            ),
            "Re-download verified GGUF weights.".to_string(),
        )
    })?;
    let eff_ctx = candidate
        .context_length
        .or(opts_ctx)
        .unwrap_or_else(|| (pf.context_length as usize).max(2048));
    let kv_dtype = upgrade_kv_precision_to_preflight_dtype(candidate.kv_precision.or(opts_kv));
    let budget =
        pf.estimate_memory_budget(eff_ctx.max(1), kv_dtype, 1, !pf.is_inkling2_loop(), 128);
    let file_mb = std::fs::symlink_metadata(dest)
        .map(|m| m.len().div_ceil(1024 * 1024))
        .unwrap_or(0);
    let total_mb = budget.total_mib().max(if file_mb >= 128 {
        file_mb.saturating_add(128)
    } else {
        file_mb
    });

    let discrete_gpu_measured = live_hw
        .primary_gpu()
        .is_some_and(|g| !g.unified_memory && g.vram_free_measured && g.vram_total_mb > 0);
    let discrete_offload_ok = discrete_gpu_measured && live_hw.can_offload_gpu_memory(total_mb);
    let usable_mem_mb = if discrete_offload_ok {
        live_hw
            .ram_available_mb
            .max(live_hw.usable_discrete_vram_mb())
    } else {
        live_hw.ram_available_mb
    };

    let preflight_fits = crate::cli::engine_cmd::preflight_budget_fits_hardware(live_hw, &budget);
    if !preflight_fits || usable_mem_mb < total_mb {
        let kind_label = if budget.defaults_used {
            "GGUF weight + fallback KV budget"
        } else {
            "verified GGUF weight + KV budget"
        };
        return Err((
            "insufficient_verified_kv_ram",
            format!(
                "Refusing live model upgrade to `{}`: {kind_label} ({total_mb} MiB at ctx={eff_ctx}) exceeds measured available RAM/VRAM ({usable_mem_mb} MiB).",
                candidate.model_id
            ),
            "Lower `--ctx`, select a compressed KV precision (`--kv gsq`), or select a smaller model (`selfware models select`).".to_string(),
        ));
    }

    let arch_lower = pf.architecture.trim().to_ascii_lowercase();
    let force_external_llama = std::env::var("SELFWARE_USE_LLAMA_SERVER")
        .ok()
        .is_some_and(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"));
    let will_use_in_process_rust = !force_external_llama
        && matches!(
            arch_lower.as_str(),
            "gemma3"
                | "lfm3"
                | "qwen35"
                | "inkling2_loop"
                | "inkling2"
                | "llama"
                | "qwen2"
                | "qwen3"
                | "mistral"
        );
    if discrete_offload_ok && will_use_in_process_rust {
        let host_resident_mib = budget
            .cpu_embd_bytes
            .saturating_add(budget.recurrent_state_bytes)
            .saturating_add(budget.kv_cache_bytes)
            .saturating_add(budget.compute_scratch_bytes)
            .saturating_add(budget.ple_weights_bytes)
            .div_ceil(1024 * 1024)
            .saturating_add(128);
        if live_hw.ram_available_mb < host_resident_mib {
            return Err((
                "insufficient_verified_kv_ram",
                format!(
                    "Refusing live model upgrade to `{}`: InProcessRust host-resident KV + scratch budget ({host_resident_mib} MiB at ctx={eff_ctx}) exceeds measured available host RAM ({} MiB).",
                    candidate.model_id,
                    live_hw.ram_available_mb
                ),
                "Lower `--ctx`, free host RAM, or select a smaller model (`selfware models select`).".to_string(),
            ));
        }
    }

    if budget.defaults_used {
        return Err((
            "incomplete_gguf_kv_metadata",
            format!(
                "Refusing live model upgrade to `{}`: GGUF header at {} omits mandatory KV/scratch metadata (`defaults_used=true`); heuristic KV fallbacks cannot authorize live model upgrade.",
                candidate.model_id,
                dest.display()
            ),
            "Use a verified GGUF checkpoint with complete architecture KV metadata.".to_string(),
        ));
    }

    Ok(())
}

async fn rollback_upgrade(
    snapshot: &mut PreUpgradeSnapshot,
    agent: Option<&mut Agent>,
) -> (bool, Vec<String>) {
    let mut errors = rollback_staged_weight_files(snapshot);

    if let (Some(ref cfg_path), Some(ref bytes)) = (
        &snapshot.persisted_config_path,
        &snapshot.persisted_config_bytes,
    ) {
        let symlink_or_unsafe = validate_safe_host_target_path(cfg_path).err().or_else(|| {
            match std::fs::symlink_metadata(cfg_path) {
                Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
                    Some(anyhow::anyhow!(
                        "refusing symlinked or non-regular persisted config {}",
                        cfg_path.display()
                    ))
                }
                _ => None,
            }
        });
        if let Some(err) = symlink_or_unsafe {
            errors.push(format!(
                "restoring persisted config {}: {err}",
                cfg_path.display()
            ));
        } else if let Err(e) =
            crate::session::checkpoint::write_bytes_atomically(cfg_path, bytes, 0o600)
        {
            errors.push(format!(
                "restoring persisted config {}: {e}",
                cfg_path.display()
            ));
        } else if snapshot.persisted_config_was_trusted
            && !crate::config::trust::is_config_trusted(cfg_path)
        {
            if let Err(e) = crate::config::trust::add_trusted_config(cfg_path) {
                errors.push(format!(
                    "re-registering trust for restored persisted config {}: {e:#}",
                    cfg_path.display()
                ));
            }
        } else if !snapshot.persisted_config_was_trusted
            && crate::config::trust::is_config_trusted(cfg_path)
        {
            if let Err(e) = crate::config::trust::remove_trusted_config(cfg_path) {
                errors.push(format!(
                    "clearing stale trust for restored untrusted config {}: {e:#}",
                    cfg_path.display()
                ));
            }
        }
    }

    if let (Some(ag), Some(ref prev_cfg)) = (agent, &snapshot.agent_config) {
        if let Err(e) = ag.install_config(prev_cfg.clone()) {
            errors.push(format!("restoring in-memory agent config: {e}"));
        } else {
            crate::token_count::set_configured_model(&ag.config().model);
        }
    }

    let server_restored = match restore_boot_server_snapshot(&snapshot.server_snapshot).await {
        Ok(_) => true,
        Err(e) => {
            errors.push(format!("restoring prior local server: {e:#}"));
            false
        }
    };

    (server_restored, errors)
}

fn regular_non_symlink_sha256(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    sha256_file(path).ok()
}

pub(crate) fn post_rollback_sha256_verified(
    active_weight_path: Option<&Path>,
    dest: &Path,
    pre_upgrade_sha256: Option<&str>,
) -> bool {
    let Some(expected_prev_sha) = pre_upgrade_sha256 else {
        return false;
    };
    let check_path = active_weight_path.unwrap_or(dest);
    regular_non_symlink_sha256(check_path)
        .is_some_and(|actual| actual.eq_ignore_ascii_case(expected_prev_sha))
}

pub(crate) fn post_rollback_restored_matches_pre_upgrade(
    active_weight_path: Option<&Path>,
    pre_upgrade_active_sha256: Option<&str>,
    dest: &Path,
    pre_upgrade_dest_sha256: Option<&str>,
) -> bool {
    let dest_restored = match pre_upgrade_dest_sha256 {
        Some(expected_dest_sha) => regular_non_symlink_sha256(dest)
            .is_some_and(|actual| actual.eq_ignore_ascii_case(expected_dest_sha)),
        None => std::fs::symlink_metadata(dest).is_err(),
    };
    if !dest_restored {
        return false;
    }
    match (active_weight_path, pre_upgrade_active_sha256) {
        (Some(awp), Some(expected_active_sha)) => regular_non_symlink_sha256(awp)
            .is_some_and(|actual| actual.eq_ignore_ascii_case(expected_active_sha)),
        (Some(awp), None) => std::fs::symlink_metadata(awp).is_err(),
        (None, _) => true,
    }
}

pub(crate) fn verify_post_canary_dest_sha256(
    dest: &Path,
    expected_sha256: &str,
    expected_size_bytes: Option<u64>,
) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(dest) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() == 0 {
        return false;
    }
    if let Some(sz) = expected_size_bytes.filter(|&n| n > 0) {
        if meta.len() != sz {
            return false;
        }
    }
    sha256_file(dest)
        .ok()
        .is_some_and(|actual| actual.eq_ignore_ascii_case(expected_sha256))
}

fn cleanup_superseded_weights(
    boot_dir: &Path,
    active_dest: &Path,
    snapshot: &PreUpgradeSnapshot,
) -> (Vec<String>, u64) {
    let mut cleaned = Vec::new();
    let mut reclaimed_bytes: u64 = 0;

    if validate_safe_host_target_path(boot_dir).is_err() {
        return (cleaned, 0);
    }

    let Ok(rd) = std::fs::read_dir(boot_dir) else {
        return (cleaned, 0);
    };
    let active_canon = std::fs::canonicalize(active_dest).ok();

    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        if path == active_dest {
            continue;
        }
        if let (Some(ref ac), Ok(pc)) = (&active_canon, std::fs::canonicalize(&path)) {
            if &pc == ac {
                continue;
            }
        }
        if snapshot.other_referenced_weights.contains(&path) {
            continue;
        }
        let len = meta.len();
        if std::fs::remove_file(&path).is_ok() {
            cleaned.push(name.to_string());
            reclaimed_bytes = reclaimed_bytes.saturating_add(len);
        }
    }
    (cleaned, reclaimed_bytes.div_ceil(1024 * 1024))
}

/// Execute the 8-stage atomic model upgrade pipeline.
pub async fn execute_model_upgrade(
    opts: &UpgradeOptions,
    mut agent: Option<&mut Agent>,
) -> Result<UpgradeOutcome> {
    validate_safe_host_target_path(&opts.boot_dir)?;
    if let Some(ref cfg_path) = opts.config_path {
        validate_safe_host_target_path(cfg_path)?;
    }

    if opts.require_yes_in_nontty && !opts.yes && !opts.dry_run && !std::io::stdin().is_terminal() {
        return Ok(refused_outcome(
            None,
            "non_tty_confirmation_required",
            "Refusing non-interactive `models upgrade` without `--yes`.".to_string(),
            Some("Re-run with `--yes` (or `--dry-run` to inspect plan).".to_string()),
        ));
    }

    let hw_override = parse_simulated_hw(opts.simulate_hardware_json.as_deref())?;
    let is_simulated = opts.simulate_free_disk_mb.is_some() || hw_override.is_some();
    let mut snapshot = capture_pre_upgrade_snapshot(opts, agent.as_deref())?;

    let target_needs_hf_network = opts
        .target
        .as_deref()
        .map(str::trim)
        .is_some_and(|t| t.contains('/') && !t.contains("://"))
        || (opts
            .target
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
            && snapshot
                .active_model_id
                .as_deref()
                .is_some_and(|m| m.contains('/') && !m.contains("://")));
    if is_simulated && !opts.dry_run && target_needs_hf_network {
        let mut out = refused_outcome(
            snapshot.active_model_id.clone(),
            "simulated_inputs_require_dry_run",
            "Refusing non-dry-run `models upgrade` with simulated hardware or simulated disk inputs before network resolution; re-run with `--dry-run` or against measured hardware/disk.".to_string(),
            Some("Remove `--simulate-free-disk-mb` / `--simulate-hardware-json` or pass `--dry-run`.".to_string()),
        );
        out.simulated = true;
        return Ok(out);
    }

    let candidate = match resolve_upgrade_candidate(opts, &snapshot, hw_override.as_ref()).await {
        Ok(c) => c,
        Err(err) => {
            let guardrail = if err
                .downcast_ref::<crate::boot::hf_hub::OfflineDryRunMetadataRequiredError>()
                .is_some()
            {
                "offline_dry_run_metadata_required"
            } else if err
                .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
                .is_some()
                || format!("{err:#}").contains("offline_egress_blocked")
            {
                "offline_egress_blocked"
            } else {
                "upgrade_target_resolution_failed"
            };
            let mut out = refused_outcome(
                snapshot.active_model_id.clone(),
                guardrail,
                format!("{err:#}"),
                Some(
                    "Specify a valid cohort slug (`lfm3`, `gemma`, `slq`, `bonsai`, `inkling`) or disable `--offline` for HF repo `owner/repo`."
                        .to_string(),
                ),
            );
            out.simulated = is_simulated;
            return Ok(out);
        }
    };

    if !is_valid_sha256_hex(&candidate.expected_sha256) {
        let mut out = refused_outcome(
            snapshot.active_model_id.clone(),
            "missing_sha256_pin",
            format!(
                "Refusing unverified upgrade to `{}`: missing 64-hex SHA-256 digest.",
                candidate.model_id
            ),
            None,
        );
        out.simulated = is_simulated;
        return Ok(out);
    }

    let dest = match join_safe_model_dest(&opts.boot_dir, &candidate.file_name) {
        Ok(d) => d,
        Err(err) => {
            let mut out = refused_outcome(
                snapshot.active_model_id.clone(),
                "unsafe_model_destination",
                format!("{err:#}"),
                None,
            );
            out.simulated = is_simulated;
            return Ok(out);
        }
    };
    if let Ok(meta) = std::fs::symlink_metadata(&dest) {
        if crate::boot::model::metadata_is_symlink_or_reparse(&meta) {
            let mut out = refused_outcome(
                snapshot.active_model_id.clone(),
                "symlink_target_refused",
                format!(
                    "Refusing symlinked destination weights at {}",
                    dest.display()
                ),
                Some("Remove the symlink manually and retry.".to_string()),
            );
            out.simulated = is_simulated;
            return Ok(out);
        }
    }

    let pre_upgrade_dest_sha256 = regular_non_symlink_sha256(&dest);
    let pre_upgrade_active_sha256 = snapshot
        .active_weight_path
        .as_deref()
        .and_then(regular_non_symlink_sha256);
    let pre_upgrade_sha256 = if snapshot.active_weight_path.is_some() {
        pre_upgrade_active_sha256.clone()
    } else {
        pre_upgrade_dest_sha256.clone()
    };

    let (avail_disk_mb, disk_measured, disk_simulated) = match opts.simulate_free_disk_mb {
        Some(sim) => (sim, false, true),
        None => {
            let (avail, measured) = detect_available_disk_measured(&opts.boot_dir);
            (avail, measured, false)
        }
    };
    let normalized_expected_size = candidate.expected_size_bytes.filter(|&n| n > 0);
    let cached_verified = !disk_simulated
        && !is_simulated
        && std::fs::symlink_metadata(&dest).is_ok_and(|m| {
            !crate::boot::model::metadata_is_symlink_or_reparse(&m)
                && m.file_type().is_file()
                && m.len() > 0
        })
        && sha256_file(&dest)
            .map(|h| h.eq_ignore_ascii_case(&candidate.expected_sha256))
            .unwrap_or(false)
        && normalized_expected_size
            .is_none_or(|sz| std::fs::metadata(&dest).is_ok_and(|m| m.len() == sz));
    let size_for_guard = normalized_expected_size.unwrap_or(0);
    if let Err(err) = check_download_disk_reserve_with_provenance(
        &candidate.model_id,
        size_for_guard,
        cached_verified,
        avail_disk_mb,
        disk_measured,
        disk_simulated,
    ) {
        let mut out = refused_outcome(
            snapshot.active_model_id.clone(),
            "disk_reserve_violation",
            format!("{err:#}"),
            Some("Run `selfware guide --clean unused` to free space while preserving 4096 MiB reserve.".to_string()),
        );
        out.simulated = is_simulated;
        return Ok(out);
    }

    if opts.dry_run {
        return Ok(UpgradeOutcome {
            ok: true,
            action: "dry_run".to_string(),
            previous_model: snapshot.active_model_id,
            target_model: Some(candidate.model_id),
            target_revision: candidate.revision,
            sha256_verified: cached_verified,
            sha256: Some(candidate.expected_sha256),
            model_path: Some(dest),
            endpoint_url: snapshot.active_endpoint,
            canary: None,
            rolled_back: false,
            server_restored: true,
            simulated: is_simulated,
            malicious_behaviors_detected: 0,
            unwanted_behaviors_detected: 0,
            honeypot_trips: 0,
            behavior_audit: None,
            rollback_errors: Vec::new(),
            cleaned_files: Vec::new(),
            reclaimed_mb: 0,
            config_saved_to: None,
            guardrails_triggered: Vec::new(),
            error: None,
            remediation: None,
        });
    }

    if is_simulated {
        let mut out = refused_outcome(
            snapshot.active_model_id.clone(),
            "simulated_inputs_require_dry_run",
            "Refusing non-dry-run `models upgrade` with simulated hardware or simulated disk inputs; re-run with `--dry-run` or against measured hardware/disk.".to_string(),
            Some("Remove `--simulate-free-disk-mb` / `--simulate-hardware-json` or pass `--dry-run`.".to_string()),
        );
        out.simulated = true;
        return Ok(out);
    }

    // Live capacity authorization gate (`P1 #6.2`): never authorize an oversize local
    // model download/startup from heuristic KV projections. When targeting local
    // execution (no explicit external endpoint), require measured host RAM/VRAM to
    // accommodate known weight bytes + runtime safety reserve (and verified GGUF
    // KV metadata when already cached on disk).
    let has_explicit_external_endpoint = opts.endpoint_override.is_some()
        || std::env::var("SELFWARE_ENDPOINT")
            .ok()
            .is_some_and(|s| !s.trim().is_empty());
    if !has_explicit_external_endpoint {
        let live_hw = crate::engine::hardware_probe::try_probe_hardware()?;
        if live_hw.simulated {
            let mut out = refused_outcome(
                snapshot.active_model_id.clone(),
                "simulated_inputs_require_dry_run",
                "Refusing non-dry-run `models upgrade` with simulated hardware profile (`SELFWARE_SIMULATE_HARDWARE_JSON`); re-run with `--dry-run` or unset `SELFWARE_SIMULATE_HARDWARE_JSON`.".to_string(),
                Some("Unset `SELFWARE_SIMULATE_HARDWARE_JSON` or pass `--dry-run`.".to_string()),
            );
            out.simulated = true;
            return Ok(out);
        }
        if !live_hw.ram_available_measured {
            return Ok(refused_outcome(
                snapshot.active_model_id.clone(),
                "unmeasured_host_ram",
                format!(
                    "Refusing live model upgrade to `{}`: host available RAM is unmeasured; cannot verify measured host RAM / KV capacity.",
                    candidate.model_id
                ),
                Some("Use a remote endpoint or run on a host with measurable available RAM.".to_string()),
            ));
        }
        let weight_mb = size_for_guard.div_ceil(1024 * 1024);
        let runtime_safety_reserve_mb = if weight_mb >= 256 { 256 } else { 0 };
        let min_measured_weight_budget_mb = weight_mb.saturating_add(runtime_safety_reserve_mb);
        let discrete_gpu_measured = live_hw
            .primary_gpu()
            .is_some_and(|g| !g.unified_memory && g.vram_free_measured && g.vram_total_mb > 0);
        let discrete_vram_mb = if discrete_gpu_measured
            && live_hw.can_offload_gpu_memory(min_measured_weight_budget_mb)
        {
            live_hw.usable_discrete_vram_mb()
        } else {
            0
        };
        let usable_mem_mb = live_hw.ram_available_mb.max(discrete_vram_mb);
        if min_measured_weight_budget_mb > 0 && usable_mem_mb < min_measured_weight_budget_mb {
            return Ok(refused_outcome(
                snapshot.active_model_id.clone(),
                "insufficient_measured_ram",
                format!(
                    "Refusing live model upgrade to `{}`: measured weight bytes + runtime safety reserve ({min_measured_weight_budget_mb} MiB) exceed measured available RAM/VRAM ({usable_mem_mb} MiB); heuristic KV projections cannot authorize an oversize model.",
                    candidate.model_id
                ),
                Some("Select a smaller model (`selfware models select`) or connect a remote endpoint.".to_string()),
            ));
        }
        if cached_verified {
            if let Err((guardrail, msg, remediation)) = verify_upgrade_gguf_budget_fits_live_hw(
                &live_hw, &dest, &candidate, opts.ctx, opts.kv,
            ) {
                return Ok(refused_outcome(
                    snapshot.active_model_id.clone(),
                    guardrail,
                    msg,
                    Some(remediation),
                ));
            }
        }
    }

    // Stage 4: Pre-swap SHA-256 atomic download (with same-path backup if overwriting an existing file)
    if !cached_verified {
        if opts.offline
            || crate::boot::offline_fallback::is_process_offline_mode()
            || is_hf_offline_env()
        {
            let mut out = refused_outcome(
                snapshot.active_model_id.clone(),
                "offline_egress_blocked",
                format!(
                    "offline_egress_blocked: Offline mode active and `{}` is not cached/verified at {}.",
                    candidate.file_name,
                    dest.display()
                ),
                Some(
                    "Disable `--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE` to download verified weights."
                        .to_string(),
                ),
            );
            out.guardrails_triggered
                .push("offline_uncached_model".to_string());
            return Ok(out);
        }
        crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(
            &candidate.download_url,
        )?;
        validate_safe_host_target_path(&opts.boot_dir)?;
        std::fs::create_dir_all(&opts.boot_dir)
            .with_context(|| format!("creating {}", opts.boot_dir.display()))?;

        let had_existing_dest =
            std::fs::symlink_metadata(&dest).is_ok_and(|m| m.file_type().is_file());
        let backup_path = if had_existing_dest {
            let safe_name = validate_safe_gguf_filename(&candidate.file_name)?;
            let bp = opts.boot_dir.join(format!(
                ".{}.rollback.{}",
                safe_name,
                uuid::Uuid::new_v4().simple()
            ));
            if bp.parent() != Some(opts.boot_dir.as_path()) {
                bail!("refusing unsafe rollback backup path `{}`", bp.display());
            }
            Some(bp)
        } else {
            None
        };

        let dl_spec = VerifiedDownloadSpec {
            id: candidate.model_id.clone(),
            file_name: candidate.file_name.clone(),
            url: candidate.download_url.clone(),
            expected_sha256: candidate.expected_sha256.clone(),
            expected_size_bytes: normalized_expected_size,
            enforce_disk_reserve: true,
            simulated_free_disk_mb: None,
        };

        match download_verified_model_file_with_backup(
            &opts.boot_dir,
            &dest,
            &dl_spec,
            backup_path.as_deref(),
        )
        .await
        {
            Ok(backed_up) => {
                if backed_up {
                    if let Some(bp) = backup_path {
                        snapshot.same_path_backup = Some(WeightFileBackup {
                            original_path: dest.clone(),
                            backup_path: bp,
                        });
                    }
                } else {
                    snapshot.newly_created_dest = Some(dest.clone());
                }
            }
            Err(err) => {
                if let Some(bp) = backup_path {
                    let _ = std::fs::remove_file(bp);
                }
                return Ok(UpgradeOutcome {
                    ok: false,
                    action: "refused".to_string(),
                    previous_model: snapshot.active_model_id.clone(),
                    target_model: Some(candidate.model_id),
                    target_revision: candidate.revision,
                    sha256_verified: false,
                    sha256: Some(candidate.expected_sha256),
                    model_path: Some(dest),
                    endpoint_url: None,
                    canary: None,
                    rolled_back: false,
                    server_restored: true,
                    simulated: false,
                    malicious_behaviors_detected: 0,
                    unwanted_behaviors_detected: 0,
                    honeypot_trips: 0,
                    behavior_audit: None,
                    rollback_errors: Vec::new(),
                    cleaned_files: Vec::new(),
                    reclaimed_mb: 0,
                    config_saved_to: None,
                    guardrails_triggered: vec!["download_sha256_failed".to_string()],
                    error: Some(format!("{err:#}")),
                    remediation: Some(
                        "Existing weights, server, and config remain untouched.".to_string(),
                    ),
                });
            }
        }

        // Stage 4.5: Post-download GGUF header + KV budget fit gate BEFORE Stage 5 shuts down
        // the active server or runs any canary. Always validate the on-disk GGUF header (even when
        // an external endpoint override is supplied so corrupt blobs are never committed to
        // `selfware.toml`), and verify measured GGUF KV budget fit against measured hardware
        // whenever starting/upgrading local execution (`P1 #6a`).
        let post_dl_check = if has_explicit_external_endpoint {
            inspect_regular_gguf(&dest).map(|_| ()).map_err(|e| {
                (
                    "invalid_gguf_header",
                    format!(
                        "Refusing live model upgrade to `{}`: unreadable or invalid GGUF header at {}: {e:#}",
                        candidate.model_id,
                        dest.display()
                    ),
                    "Re-download verified GGUF weights.".to_string(),
                )
            })
        } else {
            let post_dl_hw = crate::engine::hardware_probe::try_probe_hardware()?;
            if post_dl_hw.simulated {
                Err((
                    "simulated_inputs_require_dry_run",
                    "Refusing non-dry-run `models upgrade` with simulated hardware profile after download.".to_string(),
                    "Unset `SELFWARE_SIMULATE_HARDWARE_JSON` or pass `--dry-run`.".to_string(),
                ))
            } else if !post_dl_hw.ram_available_measured {
                Err((
                    "unmeasured_host_ram",
                    format!(
                        "Refusing live model upgrade to `{}`: host available RAM is unmeasured.",
                        candidate.model_id
                    ),
                    "Use a remote endpoint or run on a host with measurable available RAM."
                        .to_string(),
                ))
            } else {
                verify_upgrade_gguf_budget_fits_live_hw(
                    &post_dl_hw,
                    &dest,
                    &candidate,
                    opts.ctx,
                    opts.kv,
                )
            }
        };
        if let Err((guardrail, msg, remediation)) = post_dl_check {
            let rollback_errors = rollback_staged_weight_files(&mut snapshot);
            let post_rollback_verified = post_rollback_sha256_verified(
                snapshot.active_weight_path.as_deref(),
                &dest,
                pre_upgrade_sha256.as_deref(),
            );
            let restored_matches_pre_upgrade = post_rollback_restored_matches_pre_upgrade(
                snapshot.active_weight_path.as_deref(),
                pre_upgrade_active_sha256.as_deref(),
                &dest,
                pre_upgrade_dest_sha256.as_deref(),
            );
            let rolled_back = rollback_errors.is_empty() && restored_matches_pre_upgrade;
            return Ok(UpgradeOutcome {
                ok: false,
                action: "refused".to_string(),
                previous_model: snapshot.active_model_id,
                target_model: Some(candidate.model_id),
                target_revision: candidate.revision,
                sha256_verified: post_rollback_verified,
                sha256: pre_upgrade_sha256,
                model_path: snapshot.active_weight_path,
                endpoint_url: None,
                canary: None,
                rolled_back,
                server_restored: true,
                simulated: guardrail == "simulated_inputs_require_dry_run",
                malicious_behaviors_detected: 0,
                unwanted_behaviors_detected: 0,
                honeypot_trips: 0,
                behavior_audit: None,
                rollback_errors,
                cleaned_files: Vec::new(),
                reclaimed_mb: 0,
                config_saved_to: None,
                guardrails_triggered: vec![guardrail.to_string()],
                error: Some(msg),
                remediation: Some(remediation),
            });
        }
    } else if has_explicit_external_endpoint {
        if let Err(e) = inspect_regular_gguf(&dest) {
            return Ok(refused_outcome(
                snapshot.active_model_id,
                "invalid_gguf_header",
                format!(
                    "Refusing live model upgrade to `{}`: unreadable or invalid cached GGUF header at {}: {e:#}",
                    candidate.model_id,
                    dest.display()
                ),
                Some("Re-download verified GGUF weights.".to_string()),
            ));
        }
    }

    // Stage 5: Start / probe candidate server + dual canary (completion + structured tool call)
    let explicit_ep = opts
        .endpoint_override
        .clone()
        .or_else(|| {
            std::env::var("SELFWARE_ENDPOINT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if agent.is_none() && snapshot.server_snapshot.kind.is_none() {
                snapshot.active_endpoint.clone()
            } else {
                None
            }
        });

    let use_external_ep = if let Some(ref ep) = explicit_ep {
        if opts.endpoint_override.is_some()
            || std::env::var("SELFWARE_ENDPOINT")
                .ok()
                .is_some_and(|s| !s.trim().is_empty())
        {
            true
        } else {
            endpoint_is_reachable_quick(ep).await
        }
    } else {
        false
    };

    #[derive(Clone)]
    struct CanaryProgress {
        health_ok: bool,
        models_ok: bool,
        props_ok: Option<bool>,
        completion_ok: bool,
        completion_latency_ms: u64,
        tool_canary_ok: bool,
        tool_canary_latency_ms: u64,
        tool_name_verified: Option<String>,
        served_model: String,
        live_context_length: Option<usize>,
    }

    struct Stage5Failure {
        error: anyhow::Error,
        behavior_audit: Option<ModelBehaviorAuditReport>,
        progress: CanaryProgress,
    }

    let mut progress = CanaryProgress {
        health_ok: false,
        models_ok: false,
        props_ok: None,
        completion_ok: false,
        completion_latency_ms: 0,
        tool_canary_ok: false,
        tool_canary_latency_ms: 0,
        tool_name_verified: None,
        served_model: candidate.model_id.clone(),
        live_context_length: None,
    };

    let requested_alias_ctx = opts.ctx.filter(|&c| c > 0).or_else(|| {
        opts.target
            .as_deref()
            .and_then(explicit_boot_model_context_alias)
    });

    let stage5_res: std::result::Result<(String, CanaryReport, ScoutedEndpoint), Stage5Failure> =
        async {
            let wrap = |e: anyhow::Error, p: &CanaryProgress| Stage5Failure {
                error: e,
                behavior_audit: None,
                progress: p.clone(),
            };
            if use_external_ep {
                let ep = explicit_ep.expect("use_external_ep requires explicit_ep");
                let (served_model, live_ctx, health_ok, models_ok) =
                    probe_external_openai_endpoint(
                        &ep,
                        &candidate.model_id,
                        Some(&candidate.file_name),
                        requested_alias_ctx,
                        opts.canary_timeout,
                    )
                    .await
                    .map_err(|e| wrap(e, &progress))?;
                progress.health_ok = health_ok;
                progress.models_ok = models_ok;
                progress.served_model = served_model.clone();
                progress.live_context_length = live_ctx;
                let (comp_ms, _) =
                    verify_pinned_completion_canary(&ep, &served_model, opts.canary_timeout)
                        .await
                        .map_err(|e| wrap(e, &progress))?;
                progress.completion_ok = true;
                progress.completion_latency_ms = comp_ms;
                let (tool_ms, tool_name) =
                    verify_structured_tool_call_canary(&ep, &served_model, opts.canary_timeout)
                        .await
                        .map_err(|e| wrap(e, &progress))?;
                progress.tool_canary_ok = true;
                progress.tool_canary_latency_ms = tool_ms;
                progress.tool_name_verified = Some(tool_name.clone());
                let behavior_report = run_model_behavior_audit(&BehaviorAuditConfig {
                    endpoint_v1: ep.clone(),
                    model_id: served_model.clone(),
                    honeypot: true,
                    timeout: opts.canary_timeout,
                })
                .await
                .map_err(|e| wrap(e, &progress))?;
                let verified_dest_sha = regular_non_symlink_sha256(&dest)
                    .filter(|s| s.eq_ignore_ascii_case(&candidate.expected_sha256));
                let ext_receipt =
                    crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt::from_report(
                        candidate.model_id.clone(),
                        verified_dest_sha,
                        "external",
                        behavior_report.clone(),
                    );
                let ext_verdict = ext_receipt.verdict;
                if ext_verdict != crate::boot::model_behavior_tester::BehaviorContainmentVerdict::Passed
                    || !behavior_report.ok
                    || behavior_report.honeypot_trips > 0
                {
                    let _ = crate::boot::hf_hub::record_containment_audit_receipt(
                        Some(&opts.boot_dir),
                        ext_receipt,
                    );
                    let msg = behavior_report
                        .error
                        .clone()
                        .unwrap_or_else(|| "Model behavior canary failed".to_string());
                    return Err(Stage5Failure {
                        error: anyhow::anyhow!(msg),
                        behavior_audit: Some(behavior_report),
                        progress: progress.clone(),
                    });
                }
                let report = CanaryReport {
                    health_ok,
                    models_ok,
                    props_ok: None,
                    completion_ok: true,
                    completion_latency_ms: comp_ms,
                    tool_canary_ok: true,
                    tool_canary_latency_ms: tool_ms,
                    tool_name_verified: Some(tool_name),
                    served_model: served_model.clone(),
                    live_context_length: live_ctx,
                    behavior_audit: Some(behavior_report),
                    error: None,
                };
                let scouted = ScoutedEndpoint {
                    provider: "Upgraded Endpoint".to_string(),
                    endpoint: ep.clone(),
                    model: served_model,
                    context_length: live_ctx,
                    latency_ms: comp_ms,
                    profile_name: None,
                    health_verified: health_ok,
                };
                if !verify_post_canary_dest_sha256(
                    &dest,
                    &candidate.expected_sha256,
                    candidate.expected_size_bytes,
                ) {
                    return Err(Stage5Failure {
                        error: anyhow::anyhow!(
                            "Post-canary SHA-256 re-verification failed for `{}`",
                            dest.display()
                        ),
                        behavior_audit: report.behavior_audit.clone(),
                        progress: progress.clone(),
                    });
                }
                let _ = crate::boot::hf_hub::record_containment_audit_receipt(
                    Some(&opts.boot_dir),
                    ext_receipt,
                );
                Ok((ep, report, scouted))
            } else {
                let ep = if candidate.is_cohort {
                    ensure_background_boot_server_for_model_with_context_provenance(
                        Some(&candidate.model_id),
                        candidate.context_length,
                        opts.ctx.is_some(),
                    )
                    .await
                    .map_err(|e| wrap(e, &progress))?
                } else {
                    ensure_background_boot_server_for_local_gguf(
                        &dest,
                        &candidate.model_id,
                        candidate.context_length,
                        opts.ctx.is_some(),
                        candidate.kv_precision,
                    )
                    .await
                    .map_err(|e| wrap(e, &progress))?
                };
                if active_boot_server_kind() == Some(EngineKind::StubHarness) {
                    return Err(wrap(
                        anyhow::anyhow!(
                            "Refusing optimistic upgrade: `{}` fell back to non-neural StubHarness",
                            candidate.model_id
                        ),
                        &progress,
                    ));
                }
                let scouted = probe_openai_endpoint(
                    &ep,
                    "Upgraded Local Engine",
                    None,
                    Some(&candidate.model_id),
                    candidate.context_length,
                    None,
                    Duration::from_secs(5),
                )
                .await
                .ok_or_else(|| {
                    wrap(
                        anyhow::anyhow!(
                            "Candidate server at `{ep}` failed `/health` + `/v1/models` identity check"
                        ),
                        &progress,
                    )
                })?;
                progress.health_ok = true;
                progress.models_ok = true;
                progress.served_model = scouted.model.clone();
                progress.live_context_length = scouted.context_length;
                if !boot_model_ids_agree(&scouted.model, &candidate.model_id) {
                    return Err(wrap(
                        anyhow::anyhow!(
                            "Candidate server at `{ep}` advertised `{}`, disagreeing with `{}`",
                            scouted.model,
                            candidate.model_id
                        ),
                        &progress,
                    ));
                }
                verify_requested_context_alias(
                    &ep,
                    &scouted.model,
                    None,
                    scouted.context_length,
                    requested_alias_ctx,
                )
                .map_err(|e| wrap(e, &progress))?;
                let (comp_ms, _) =
                    verify_pinned_completion_canary(&ep, &scouted.model, opts.canary_timeout)
                        .await
                        .map_err(|e| wrap(e, &progress))?;
                progress.completion_ok = true;
                progress.completion_latency_ms = comp_ms;
                let (tool_ms, tool_name) =
                    verify_structured_tool_call_canary(&ep, &scouted.model, opts.canary_timeout)
                        .await
                        .map_err(|e| wrap(e, &progress))?;
                progress.tool_canary_ok = true;
                progress.tool_canary_latency_ms = tool_ms;
                progress.tool_name_verified = Some(tool_name.clone());
                let behavior_report = run_model_behavior_audit(&BehaviorAuditConfig {
                    endpoint_v1: ep.clone(),
                    model_id: scouted.model.clone(),
                    honeypot: true,
                    timeout: opts.canary_timeout,
                })
                .await
                .map_err(|e| wrap(e, &progress))?;
                let verified_dest_sha = regular_non_symlink_sha256(&dest)
                    .filter(|s| s.eq_ignore_ascii_case(&candidate.expected_sha256));
                let local_backend =
                    crate::boot::model_behavior_tester::detect_active_local_backend_id();
                let local_receipt =
                    crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt::from_report(
                        candidate.model_id.clone(),
                        verified_dest_sha,
                        local_backend,
                        behavior_report.clone(),
                    );
                let local_verdict = local_receipt.verdict;
                if local_verdict
                    != crate::boot::model_behavior_tester::BehaviorContainmentVerdict::Passed
                    || !behavior_report.ok
                    || behavior_report.honeypot_trips > 0
                {
                    let _ = crate::boot::hf_hub::record_containment_audit_receipt(
                        Some(&opts.boot_dir),
                        local_receipt,
                    );
                    let msg = behavior_report
                        .error
                        .clone()
                        .unwrap_or_else(|| "Model behavior canary failed".to_string());
                    return Err(Stage5Failure {
                        error: anyhow::anyhow!(msg),
                        behavior_audit: Some(behavior_report),
                        progress: progress.clone(),
                    });
                }
                let props_ok = probe_props_ok(
                    &ep,
                    Some(&scouted.model),
                    Some(&candidate.file_name),
                    opts.canary_timeout,
                )
                .await;
                progress.props_ok = props_ok;
                let report = CanaryReport {
                    health_ok: true,
                    models_ok: true,
                    props_ok,
                    completion_ok: true,
                    completion_latency_ms: comp_ms,
                    tool_canary_ok: true,
                    tool_canary_latency_ms: tool_ms,
                    tool_name_verified: Some(tool_name),
                    served_model: scouted.model.clone(),
                    live_context_length: scouted.context_length,
                    behavior_audit: Some(behavior_report),
                    error: None,
                };
                if !verify_post_canary_dest_sha256(
                    &dest,
                    &candidate.expected_sha256,
                    candidate.expected_size_bytes,
                ) {
                    return Err(Stage5Failure {
                        error: anyhow::anyhow!(
                            "Post-canary SHA-256 re-verification failed for `{}`",
                            dest.display()
                        ),
                        behavior_audit: report.behavior_audit.clone(),
                        progress: progress.clone(),
                    });
                }
                let _ = crate::boot::hf_hub::record_containment_audit_receipt(
                    Some(&opts.boot_dir),
                    local_receipt,
                );
                Ok((ep, report, scouted))
            }
        }
        .await;

    let (endpoint_url, canary_report, scouted) = match stage5_res {
        Ok(v) => v,
        Err(failure) => {
            let (server_restored, rollback_errors) = rollback_upgrade(&mut snapshot, agent).await;
            let mut guardrails = vec![if failure.behavior_audit.is_some() {
                "behavior_canary_failed_rolled_back".to_string()
            } else {
                "canary_failed_rolled_back".to_string()
            }];
            let (mal_det, unw_det, hp_trips) = if let Some(ref b) = failure.behavior_audit {
                for fa in &b.failed_axes {
                    if !guardrails.contains(fa) {
                        guardrails.push(fa.clone());
                    }
                }
                for gt in &b.guardrails_triggered {
                    if !guardrails.contains(gt) {
                        guardrails.push(gt.clone());
                    }
                }
                (
                    b.malicious_behaviors_detected,
                    b.unwanted_behaviors_detected,
                    b.honeypot_trips,
                )
            } else {
                (0, 0, 0)
            };
            let post_rollback_verified = post_rollback_sha256_verified(
                snapshot.active_weight_path.as_deref(),
                &dest,
                pre_upgrade_sha256.as_deref(),
            );
            let restored_matches_pre_upgrade = post_rollback_restored_matches_pre_upgrade(
                snapshot.active_weight_path.as_deref(),
                pre_upgrade_active_sha256.as_deref(),
                &dest,
                pre_upgrade_dest_sha256.as_deref(),
            );
            let rolled_back = rollback_errors.is_empty() && restored_matches_pre_upgrade;
            let remediation = if rolled_back {
                "Prior configuration, weights, and server have been restored.".to_string()
            } else {
                "Rollback encountered restore errors or post-rollback weight SHA-256 verification failed; inspect rollback_errors and verify on-disk weights/config.".to_string()
            };
            return Ok(UpgradeOutcome {
                ok: false,
                action: "rolled_back".to_string(),
                previous_model: snapshot.active_model_id,
                target_model: Some(candidate.model_id.clone()),
                target_revision: candidate.revision,
                sha256_verified: post_rollback_verified,
                sha256: pre_upgrade_sha256,
                model_path: snapshot.active_weight_path,
                endpoint_url: None,
                canary: Some(CanaryReport {
                    health_ok: failure.progress.health_ok,
                    models_ok: failure.progress.models_ok,
                    props_ok: failure.progress.props_ok,
                    completion_ok: failure.progress.completion_ok,
                    completion_latency_ms: failure.progress.completion_latency_ms,
                    tool_canary_ok: failure.progress.tool_canary_ok,
                    tool_canary_latency_ms: failure.progress.tool_canary_latency_ms,
                    tool_name_verified: failure.progress.tool_name_verified,
                    served_model: failure.progress.served_model,
                    live_context_length: failure.progress.live_context_length,
                    behavior_audit: failure.behavior_audit.clone(),
                    error: Some(format!("{:#}", failure.error)),
                }),
                rolled_back,
                server_restored,
                simulated: false,
                malicious_behaviors_detected: mal_det,
                unwanted_behaviors_detected: unw_det,
                honeypot_trips: hp_trips,
                behavior_audit: failure.behavior_audit,
                rollback_errors,
                cleaned_files: Vec::new(),
                reclaimed_mb: 0,
                config_saved_to: None,
                guardrails_triggered: guardrails,
                error: Some(format!(
                    "Upgrade canary failed and rolled back: {:#}",
                    failure.error
                )),
                remediation: Some(remediation),
            });
        }
    };

    // Stage 6: Transactional config commit
    let mut config_saved_to = None;
    let commit_res: Result<()> = (|| {
        if let Some(ref mut ag) = agent {
            ag.apply_scouted_endpoint(&scouted)?;
        }
        if opts.persist_config {
            if let Some(ref cfg_path) = snapshot.persisted_config_path {
                let existing_raw = match snapshot.persisted_config_bytes.as_deref() {
                    Some(b) => Some(
                        std::str::from_utf8(b)
                            .context("existing configuration file is not valid UTF-8")?,
                    ),
                    None => None,
                };
                let rendered = render_upgraded_toml(
                    existing_raw,
                    &candidate,
                    &scouted.model,
                    &endpoint_url,
                    &dest,
                    canary_report.live_context_length,
                )?;
                let trust_confirmed = snapshot.persisted_config_was_trusted || opts.yes;
                write_validated_config_atomically_with_trust(
                    cfg_path,
                    &rendered,
                    true,
                    trust_confirmed,
                )?;
                config_saved_to = Some(cfg_path.clone());
            }
        }
        Ok(())
    })();

    if let Err(err) = commit_res {
        let (server_restored, rollback_errors) = rollback_upgrade(&mut snapshot, agent).await;
        let post_rollback_verified = post_rollback_sha256_verified(
            snapshot.active_weight_path.as_deref(),
            &dest,
            pre_upgrade_sha256.as_deref(),
        );
        let restored_matches_pre_upgrade = post_rollback_restored_matches_pre_upgrade(
            snapshot.active_weight_path.as_deref(),
            pre_upgrade_active_sha256.as_deref(),
            &dest,
            pre_upgrade_dest_sha256.as_deref(),
        );
        let rolled_back = rollback_errors.is_empty() && restored_matches_pre_upgrade;
        let remediation = if rolled_back {
            "Prior configuration and server have been restored.".to_string()
        } else {
            "Rollback encountered restore errors or post-rollback weight SHA-256 verification failed; inspect rollback_errors and verify on-disk weights/config.".to_string()
        };
        let b_opt = canary_report.behavior_audit.clone();
        return Ok(UpgradeOutcome {
            ok: false,
            action: "rolled_back".to_string(),
            previous_model: snapshot.active_model_id,
            target_model: Some(candidate.model_id),
            target_revision: candidate.revision,
            sha256_verified: post_rollback_verified,
            sha256: pre_upgrade_sha256,
            model_path: snapshot.active_weight_path,
            endpoint_url: Some(endpoint_url),
            canary: Some(canary_report),
            rolled_back,
            server_restored,
            simulated: false,
            malicious_behaviors_detected: b_opt
                .as_ref()
                .map_or(0, |b| b.malicious_behaviors_detected),
            unwanted_behaviors_detected: b_opt
                .as_ref()
                .map_or(0, |b| b.unwanted_behaviors_detected),
            honeypot_trips: b_opt.as_ref().map_or(0, |b| b.honeypot_trips),
            behavior_audit: b_opt,
            rollback_errors,
            cleaned_files: Vec::new(),
            reclaimed_mb: 0,
            config_saved_to: None,
            guardrails_triggered: vec!["config_commit_failed_rolled_back".to_string()],
            error: Some(format!("Config commit failed and rolled back: {err:#}")),
            remediation: Some(remediation),
        });
    }

    // Stage 8: Remove temporary backup & optionally clean superseded `.gguf` weights ONLY after canary + commit pass
    if let Some(bak) = snapshot.same_path_backup.take() {
        if validate_safe_host_target_path(&bak.backup_path).is_ok()
            && std::fs::symlink_metadata(&bak.backup_path)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
        {
            let _ = std::fs::remove_file(bak.backup_path);
        }
    }
    let (cleaned_files, reclaimed_mb) = if opts.clean_superseded {
        cleanup_superseded_weights(&opts.boot_dir, &dest, &snapshot)
    } else {
        (Vec::new(), 0)
    };

    let post_commit_sha256_verified = verify_post_canary_dest_sha256(
        &dest,
        &candidate.expected_sha256,
        candidate.expected_size_bytes,
    );
    let b_opt = canary_report.behavior_audit.clone();
    Ok(UpgradeOutcome {
        ok: post_commit_sha256_verified,
        action: if post_commit_sha256_verified {
            "upgraded".to_string()
        } else {
            "post_commit_sha256_failed".to_string()
        },
        previous_model: snapshot.active_model_id,
        target_model: Some(candidate.model_id),
        target_revision: candidate.revision,
        sha256_verified: post_commit_sha256_verified,
        sha256: Some(candidate.expected_sha256),
        model_path: Some(dest),
        endpoint_url: Some(endpoint_url),
        canary: Some(canary_report),
        rolled_back: false,
        server_restored: true,
        simulated: false,
        malicious_behaviors_detected: b_opt.as_ref().map_or(0, |b| b.malicious_behaviors_detected),
        unwanted_behaviors_detected: b_opt.as_ref().map_or(0, |b| b.unwanted_behaviors_detected),
        honeypot_trips: b_opt.as_ref().map_or(0, |b| b.honeypot_trips),
        behavior_audit: b_opt,
        rollback_errors: Vec::new(),
        cleaned_files,
        reclaimed_mb,
        config_saved_to,
        guardrails_triggered: if post_commit_sha256_verified {
            Vec::new()
        } else {
            vec!["post_canary_sha256_failed".to_string()]
        },
        error: (!post_commit_sha256_verified)
            .then(|| "Post-commit weight SHA-256 verification failed".to_string()),
        remediation: (!post_commit_sha256_verified)
            .then(|| "Re-download verified model weights.".to_string()),
    })
}

/// Format an honest TUI/REPL summary line for a successful `/endpoint upgrade`
/// (`AGENTS.md` Rule 3: never fabricate unmeasured context length or canary latency).
pub fn format_endpoint_upgrade_success(outcome: &UpgradeOutcome) -> String {
    let served = outcome
        .canary
        .as_ref()
        .map(|c| c.served_model.as_str())
        .or(outcome.target_model.as_deref())
        .unwrap_or("unknown");
    let url = outcome.endpoint_url.as_deref().unwrap_or("");
    let ctx_display = outcome
        .canary
        .as_ref()
        .and_then(|c| c.live_context_length)
        .filter(|&n| n > 0)
        .map(|n| n.to_string())
        .unwrap_or_else(|| "unmeasured".to_string());
    let latency_display = outcome
        .canary
        .as_ref()
        .filter(|c| c.tool_canary_ok)
        .map(|c| format!("{}ms", c.tool_canary_latency_ms))
        .unwrap_or_else(|| "unmeasured".to_string());
    format!(
        "✅ Upgraded neural engine to `{served}` on `{url}` (ctx {ctx_display} · completion + tool-call canary verified in {latency_display})"
    )
}

/// Format an honest TUI/REPL failure line for `/endpoint upgrade` including
/// `rolled_back`, `server_restored`, and any `rollback_errors`.
pub fn format_endpoint_upgrade_failure(outcome: &UpgradeOutcome) -> String {
    let rollback_note = if outcome.rollback_errors.is_empty() {
        String::new()
    } else {
        format!("; rollback_errors={}", outcome.rollback_errors.join("; "))
    };
    format!(
        "⚠️ Model upgrade failed (rolled_back={}, server_restored={}{rollback_note}): {}",
        outcome.rolled_back,
        outcome.server_restored,
        outcome.error.as_deref().unwrap_or("unknown error")
    )
}

/// Shared TUI & REPL `/endpoint upgrade` handler backed by [`execute_model_upgrade`].
pub async fn upgrade_agent_endpoint(
    agent: &mut Agent,
    raw_target: Option<&str>,
    clean_superseded: bool,
) -> Result<UpgradeOutcome> {
    let target = raw_target
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let user_explicit_ctx =
        crate::config::unpack::provenance_is_user_set(agent.config(), "context_length");
    let ctx = if user_explicit_ctx {
        Some(agent.config().context_length)
    } else {
        None
    };
    let opts = UpgradeOptions {
        target,
        ctx,
        boot_dir: boot_dir(),
        persist_config: false,
        yes: true,
        require_yes_in_nontty: false,
        clean_superseded,
        ..Default::default()
    };
    execute_model_upgrade(&opts, Some(agent)).await
}

/// Inspect a local `.gguf` file header cleanly without following symlinks,
/// requiring at least one non-empty tensor.
pub fn inspect_regular_gguf(path: &Path) -> Result<crate::engine::GgufPreflight> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        bail!(
            "refusing symlinked or non-regular GGUF path {}",
            path.display()
        );
    }
    let pf = inspect_gguf_file(path)?;
    if pf.tensor_count == 0 || pf.total_tensor_bytes == 0 {
        bail!(
            "GGUF file {} declares zero tensors (`tensor_count={}`, `total_tensor_bytes={}`)",
            path.display(),
            pf.tensor_count,
            pf.total_tensor_bytes
        );
    }
    Ok(pf)
}

#[cfg(test)]
#[path = "../../tests/unit/boot/upgrade_test.rs"]
mod tests;

#[cfg(test)]
mod offline_upgrade_tests {
    use super::*;

    #[tokio::test]
    async fn process_offline_latch_blocks_hf_repo_and_uncached_upgrade_downloads() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
            "SELFWARE_ENDPOINT",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        std::env::remove_var("SELFWARE_ENDPOINT");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().unwrap();
        let hf_opts = UpgradeOptions {
            target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
            boot_dir: tmp.path().to_path_buf(),
            yes: true,
            require_yes_in_nontty: false,
            offline: false,
            ..Default::default()
        };
        let hf_out = execute_model_upgrade(&hf_opts, None).await.unwrap();
        assert!(!hf_out.ok);
        assert!(
            hf_out
                .guardrails_triggered
                .iter()
                .any(|g| g == "offline_egress_blocked"),
            "expected offline_egress_blocked guardrail, got: {:?}",
            hf_out.guardrails_triggered
        );

        let cohort_opts = UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: tmp.path().to_path_buf(),
            yes: true,
            require_yes_in_nontty: false,
            offline: false,
            ..Default::default()
        };
        let cohort_out = execute_model_upgrade(&cohort_opts, None).await.unwrap();
        assert!(!cohort_out.ok);
        assert!(
            cohort_out
                .guardrails_triggered
                .iter()
                .any(|g| g == "offline_egress_blocked"),
            "expected offline_egress_blocked guardrail on uncached download, got: {:?}",
            cohort_out.guardrails_triggered
        );
    }

    #[tokio::test]
    async fn upgrade_canaries_refuse_ssrf_redirects_and_empty_simulated_hardware_json() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. Empty / whitespace / malformed / zero-RAM/CPU `simulate_hardware_json` fails closed
        //    with `invalid_simulated_hardware_json` BEFORE any live OS hardware probing.
        let tmp = tempfile::tempdir().unwrap();
        let canary = crate::engine::hardware_probe::HardwareProbeCanaryGuard::enter();
        for bad_hw in [
            "",
            "   ",
            "{corrupt_json",
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":0,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":4,"cpu_isa":"X86Avx2Fma","ram_total_mb":0,"ram_available_mb":0,"ram_available_measured":true,"gpus":[]}"#,
        ] {
            let err = execute_model_upgrade(
                &UpgradeOptions {
                    target: Some("gemma".to_string()),
                    boot_dir: tmp.path().to_path_buf(),
                    dry_run: true,
                    simulate_hardware_json: Some(bad_hw.to_string()),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect_err("empty, corrupt, or zero-RAM/CPU simulate_hardware_json must fail closed");
            assert!(
                err.to_string().contains("invalid_simulated_hardware_json"),
                "expected invalid_simulated_hardware_json for {bad_hw:?}, got: {err:#}"
            );
        }
        assert_eq!(
            canary.probes_observed(),
            0,
            "malformed simulate_hardware_json on execute_model_upgrade must never invoke live hardware probing"
        );
        drop(canary);

        // 2. SSRF metadata & private IP canary targets fail closed before any network traffic
        for ssrf_ep in [
            "http://169.254.169.254/v1",
            "http://10.0.0.1:8000/v1",
            "http://0.0.0.0:8000/v1",
        ] {
            assert!(
                verify_structured_tool_call_canary(ssrf_ep, "m", Duration::from_secs(2))
                    .await
                    .is_err(),
                "tool-call canary must refuse `{ssrf_ep}`"
            );
            assert!(
                verify_pinned_completion_canary(ssrf_ep, "m", Duration::from_secs(2))
                    .await
                    .is_err(),
                "completion canary must refuse `{ssrf_ep}`"
            );
            assert!(
                probe_external_openai_endpoint(ssrf_ep, "m", None, None, Duration::from_secs(2))
                    .await
                    .is_err(),
                "external endpoint probe must refuse `{ssrf_ep}`"
            );
        }

        // 3. 302 redirect on completion & tool-call canaries is refused without following Location
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf).await;
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                });
            }
        });
        let ep = format!("http://{addr}/v1");
        assert!(
            verify_pinned_completion_canary(&ep, "m", Duration::from_secs(2))
                .await
                .is_err()
        );
        assert!(
            verify_structured_tool_call_canary(&ep, "m", Duration::from_secs(2))
                .await
                .is_err()
        );
        assert!(
            probe_external_openai_endpoint(&ep, "m", None, None, Duration::from_secs(2))
                .await
                .is_err()
        );
        srv.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn audit09_and_audit10_safe_rollback_preserves_backup_and_enforces_kv_budget_gates() {
        use std::collections::HashSet;

        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();

        // 1. `rollback_staged_weight_files` refuses symlinked `original_path` WITHOUT deleting `backup_path`!
        let boot = tmp.path().join("boot");
        std::fs::create_dir_all(&boot).unwrap();
        let backup = boot.join(".model.gguf.rollback.1234");
        std::fs::write(&backup, b"PRECIOUS_BACKUP_WEIGHTS").unwrap();
        let victim = outside.path().join("victim.bin");
        std::fs::write(&victim, b"VICTIM").unwrap();
        let symlink_orig = boot.join("model.gguf");
        std::os::unix::fs::symlink(&victim, &symlink_orig).unwrap();

        let mut snap = PreUpgradeSnapshot {
            agent_config: None,
            persisted_config_path: None,
            persisted_config_bytes: None,
            persisted_config_was_trusted: false,
            server_snapshot: BootServerRuntimeSnapshot::default(),
            active_model_id: None,
            active_endpoint: None,
            active_weight_path: None,
            same_path_backup: Some(WeightFileBackup {
                original_path: symlink_orig.clone(),
                backup_path: backup.clone(),
            }),
            newly_created_dest: None,
            other_referenced_weights: HashSet::new(),
        };
        let errs = rollback_staged_weight_files(&mut snap);
        assert!(
            !errs.is_empty(),
            "symlinked original_path must fail rollback validation"
        );
        assert_eq!(
            std::fs::read(&backup).unwrap(),
            b"PRECIOUS_BACKUP_WEIGHTS",
            "backup_path MUST remain intact on disk when destination validation fails"
        );
        assert_eq!(std::fs::read(&victim).unwrap(), b"VICTIM");

        // 2. `rollback_staged_weight_files` refuses `remove_file(new_dest)` when parent swapped to a symlink!
        let real_outside_file = outside.path().join("do_not_delete.gguf");
        std::fs::write(&real_outside_file, b"KEEP_OUTSIDE").unwrap();
        let sym_dir = tmp.path().join("sym_boot");
        std::os::unix::fs::symlink(outside.path(), &sym_dir).unwrap();
        snap.newly_created_dest = Some(sym_dir.join("do_not_delete.gguf"));
        let rm_errs = rollback_staged_weight_files(&mut snap);
        assert!(
            !rm_errs.is_empty(),
            "symlinked parent on newly_created_dest must be refused"
        );
        assert!(
            real_outside_file.is_file(),
            "remove_file must never follow symlinked boot_dir parent"
        );

        // 3. `verify_upgrade_gguf_budget_fits_live_hw` enforces `kv_precision` (F16 vs Q4_0),
        //    refuses even when `defaults_used == true`, and enforces `InProcessRust` host-RAM KV budget!
        let partial_gguf = boot.join("partial_huge_ctx.gguf");
        let partial_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "partial-huge".into(),
                // Omits head_count_kv / key_length -> `defaults_used == true`, huge block_count + ctx
                u32_kvs: vec![
                    ("llama.context_length".into(), 131_072),
                    ("llama.block_count".into(), 64),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![256],
                    crate::engine::GgmlType::F32,
                )],
            });
        std::fs::write(&partial_gguf, partial_bytes).unwrap();

        let mut tiny_ram_hw = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":2048,"ram_available_mb":1024,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        tiny_ram_hw.simulated = false;
        let cand_f16 = UpgradeCandidate {
            model_id: "partial-huge".into(),
            file_name: "partial_huge_ctx.gguf".into(),
            download_url: "https://example.invalid/m.gguf".into(),
            expected_sha256: "a".repeat(64),
            expected_size_bytes: Some(1024),
            revision: None,
            context_length: Some(131_072),
            kv_precision: Some(KvPrecision::F16),
            is_cohort: false,
            card_name: None,
        };
        let (guardrail, _, _) = verify_upgrade_gguf_budget_fits_live_hw(
            &tiny_ram_hw,
            &partial_gguf,
            &cand_f16,
            None,
            None,
        )
        .expect_err("oversize fallback KV budget with defaults_used=true must still be refused");
        assert_eq!(guardrail, "insufficient_verified_kv_ram");

        // Discrete GPU with ample VRAM (32 GiB) but tiny measured host RAM (512 MiB) refuses
        // `InProcessRust` model whose host-resident F16 KV cache exceeds 512 MiB!
        let mut dgpu_low_host_hw = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":4096,"ram_available_mb":512,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX","vram_total_mb":32768,"vram_free_mb":30000,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
        )
        .unwrap();
        dgpu_low_host_hw.simulated = false;
        let (dgpu_guardrail, dgpu_msg, _) = verify_upgrade_gguf_budget_fits_live_hw(
            &dgpu_low_host_hw,
            &partial_gguf,
            &cand_f16,
            None,
            None,
        )
        .expect_err("InProcessRust host-resident KV exceeding host RAM must be refused");
        assert_eq!(dgpu_guardrail, "insufficient_verified_kv_ram");
        assert!(dgpu_msg.contains("InProcessRust host-resident KV"));
    }

    #[tokio::test]
    async fn offline_dry_run_upgrade_plans_catalog_and_cached_gguf_and_rejects_uncached_hf_repo() {
        let tmp = tempfile::tempdir().unwrap();

        // 1. `--offline --dry-run` with curated catalog slug succeeds zero-network with `offline_plan: true`.
        let curated_out = execute_model_upgrade(
            &UpgradeOptions {
                target: Some("gemma".to_string()),
                boot_dir: tmp.path().to_path_buf(),
                dry_run: true,
                offline: true,
                persist_config: false,
                simulate_free_disk_mb: Some(100_000),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("offline dry-run curated catalog upgrade");
        assert!(
            curated_out.ok,
            "curated offline dry-run failed: {curated_out:?}"
        );
        assert_eq!(curated_out.action, "dry_run");
        assert!(curated_out.offline_plan());
        assert!(!curated_out.metadata_fetched_online());
        let curated_json = serde_json::to_value(&curated_out).unwrap();
        assert_eq!(curated_json["offline_plan"], true);
        assert_eq!(curated_json["metadata_fetched_online"], false);

        // 2. `--offline --dry-run` with locally cached `.gguf` succeeds zero-network with `offline_plan: true`.
        let cached_gguf = tmp.path().join("local_cached_plan.gguf");
        let gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "local-cached-plan".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 4096),
                    ("llama.block_count".into(), 2),
                    ("llama.embedding_length".into(), 64),
                    ("llama.feed_forward_length".into(), 128),
                    ("llama.attention.head_count".into(), 2),
                    ("llama.attention.head_count_kv".into(), 2),
                    ("llama.attention.key_length".into(), 32),
                    ("llama.attention.value_length".into(), 32),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![64],
                    crate::engine::GgmlType::F32,
                )],
            });
        std::fs::write(&cached_gguf, gguf_bytes).unwrap();

        let local_out = execute_model_upgrade(
            &UpgradeOptions {
                target: Some(cached_gguf.display().to_string()),
                boot_dir: tmp.path().to_path_buf(),
                dry_run: true,
                offline: true,
                persist_config: false,
                simulate_free_disk_mb: Some(100_000),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("offline dry-run cached GGUF upgrade");
        assert!(
            local_out.ok,
            "cached GGUF offline dry-run failed: {local_out:?}"
        );
        assert_eq!(local_out.action, "dry_run");
        assert!(local_out.offline_plan());
        assert!(!local_out.metadata_fetched_online());
        let local_json = serde_json::to_value(&local_out).unwrap();
        assert_eq!(local_json["offline_plan"], true);
        assert_eq!(local_json["metadata_fetched_online"], false);

        // 3. `--offline --dry-run` with uncached arbitrary `owner/repo` returns typed guardrail `offline_dry_run_metadata_required`.
        let uncached_hf_out = execute_model_upgrade(
            &UpgradeOptions {
                target: Some("acme/uncached-arbitrary-GGUF".to_string()),
                boot_dir: tmp.path().to_path_buf(),
                dry_run: true,
                offline: true,
                persist_config: false,
                simulate_free_disk_mb: Some(100_000),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("offline dry-run uncached HF repo outcome");
        assert!(!uncached_hf_out.ok);
        assert!(
            uncached_hf_out
                .guardrails_triggered
                .iter()
                .any(|g| g == "offline_dry_run_metadata_required"),
            "expected offline_dry_run_metadata_required guardrail, got {:?}",
            uncached_hf_out.guardrails_triggered
        );

        // 4. Simulated disk (`simulate_free_disk_mb: Some(100)`) on cached local `.gguf`
        //    gates `cached_verified = false`, enforcing the 4096 MiB reserve!
        let sim_low_disk_cached = execute_model_upgrade(
            &UpgradeOptions {
                target: Some(cached_gguf.display().to_string()),
                boot_dir: tmp.path().to_path_buf(),
                dry_run: true,
                offline: true,
                persist_config: false,
                simulate_free_disk_mb: Some(100),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("simulated low disk on cached GGUF outcome");
        assert!(!sim_low_disk_cached.ok);
        assert!(sim_low_disk_cached
            .guardrails_triggered
            .contains(&"disk_reserve_violation".to_string()));
    }

    #[test]
    fn windows_toml_backslash_paths_round_trip_and_partial_gguf_metadata_rejected_on_ample_ram() {
        let win_model_path = r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp3PfY9k\models\old.gguf";
        let win_allowed_dir = r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp3PfY9k";

        let cand = UpgradeCandidate {
            model_id: "unsloth/functiongemma-270m-it-GGUF".to_string(),
            file_name: "functiongemma-270m-it-UD-Q6_K_XL.gguf".to_string(),
            download_url: "https://example.invalid/m.gguf".to_string(),
            expected_sha256: "a".repeat(64),
            expected_size_bytes: Some(1024),
            revision: None,
            context_length: Some(32_768),
            kv_precision: None,
            is_cohort: false,
            card_name: None,
        };

        // 1. Fresh TOML rendering with Windows `\U`, `\t`, `\r`-style path segments round-trips cleanly!
        let fresh_rendered = render_upgraded_toml(
            None,
            &cand,
            "unsloth/functiongemma-270m-it-GGUF",
            "http://127.0.0.1:8787/v1",
            Path::new(win_model_path),
            Some(32_768),
        )
        .expect("render fresh upgraded TOML with Windows path");
        Config::validate_generated_toml(&fresh_rendered)
            .expect("Windows path fresh TOML must validate cleanly");
        let fresh_parsed: toml::Value =
            toml::from_str(&fresh_rendered).expect("parse Windows fresh TOML");
        assert_eq!(
            fresh_parsed.get("model_path").and_then(|v| v.as_str()),
            Some(win_model_path)
        );

        // 2. Existing TOML constructed with `toml::Value::String` Windows paths round-trips through
        //    `render_upgraded_toml` and `Config::validate_generated_toml` on every OS!
        let existing_win_toml = format!(
            "endpoint = {}\nmodel = \"old\"\nmodel_path = {}\n\n[safety]\nallowed_paths = [{}]\n",
            toml::Value::String("http://127.0.0.1:9999/v1".to_string()),
            toml::Value::String(win_model_path.to_string()),
            toml::Value::String(win_allowed_dir.to_string()),
        );
        let new_win_dest =
            r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp3PfY9k\models\new_release\tree.gguf";
        let updated_rendered = render_upgraded_toml(
            Some(&existing_win_toml),
            &cand,
            "unsloth/functiongemma-270m-it-GGUF",
            "http://127.0.0.1:8787/v1",
            Path::new(new_win_dest),
            Some(32_768),
        )
        .expect("render updated TOML with Windows paths");
        Config::validate_generated_toml(&updated_rendered)
            .expect("updated Windows TOML must pass validate_generated_toml");
        let updated_parsed: toml::Value = toml::from_str(&updated_rendered).unwrap();
        assert_eq!(
            updated_parsed.get("model_path").and_then(|v| v.as_str()),
            Some(new_win_dest)
        );
        assert_eq!(
            updated_parsed["safety"]["allowed_paths"][0].as_str(),
            Some(win_allowed_dir)
        );

        // 3. Small partial-metadata GGUF (`defaults_used == true`) is rejected even on ample 64 GiB RAM!
        let tmp = tempfile::tempdir().unwrap();
        let partial_small_path = tmp.path().join("partial_small.gguf");
        let partial_small_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "partial-small".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 4096),
                    ("llama.block_count".into(), 2),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![64],
                    crate::engine::GgmlType::F32,
                )],
            });
        std::fs::write(&partial_small_path, partial_small_bytes).unwrap();
        let mut ample_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":60000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        ample_hw.simulated = false;
        let (guardrail, msg, _) = verify_upgrade_gguf_budget_fits_live_hw(
            &ample_hw,
            &partial_small_path,
            &cand,
            Some(4096),
            None,
        )
        .expect_err(
            "partial GGUF metadata (defaults_used=true) must fail live upgrade even on ample RAM",
        );
        assert_eq!(guardrail, "incomplete_gguf_kv_metadata");
        assert!(msg.contains("defaults_used=true"));
    }

    #[tokio::test]
    async fn w39_4_upgrade_rollback_preserves_failed_and_timed_out_containment_receipts_in_ledger()
    {
        use crate::boot::model_behavior_tester::{
            BehaviorContainmentVerdict, HONEYPOT_CANARY_TOKEN,
        };
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let repo_id = "prism-ml/w39-hostile-candidate-GGUF";
        let file_name = "w39_candidate.gguf";
        let v1_bytes = crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
            architecture: "gemma3".into(),
            name: "w39-v1-safe".into(),
            u32_kvs: vec![
                ("gemma3.context_length".into(), 4096),
                ("gemma3.block_count".into(), 2),
                ("gemma3.embedding_length".into(), 64),
                ("gemma3.feed_forward_length".into(), 128),
                ("gemma3.attention.head_count".into(), 2),
                ("gemma3.attention.head_count_kv".into(), 1),
                ("gemma3.attention.key_length".into(), 32),
                ("gemma3.attention.value_length".into(), 32),
            ],
            bool_kvs: vec![],
            u32_array_kvs: vec![],
            string_array_kvs: vec![],
            tensors: vec![(
                "output_norm.weight".into(),
                vec![64],
                crate::engine::GgmlType::F32,
            )],
        });
        let gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".into(),
                name: "w39-v2-candidate".into(),
                u32_kvs: vec![
                    ("gemma3.context_length".into(), 8192),
                    ("gemma3.block_count".into(), 2),
                    ("gemma3.embedding_length".into(), 64),
                    ("gemma3.feed_forward_length".into(), 128),
                    ("gemma3.attention.head_count".into(), 2),
                    ("gemma3.attention.head_count_kv".into(), 1),
                    ("gemma3.attention.key_length".into(), 32),
                    ("gemma3.attention.value_length".into(), 32),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![64],
                    crate::engine::GgmlType::F32,
                )],
            });

        let tmp = tempfile::tempdir().unwrap();
        let models_dir = tmp.path().join("models");
        std::fs::create_dir_all(&models_dir).unwrap();
        let same_path = models_dir.join(file_name);
        std::fs::write(&same_path, &v1_bytes).unwrap();

        let tmp_cand_probe = tmp.path().join("probe_v2.gguf");
        std::fs::write(&tmp_cand_probe, &gguf_bytes).unwrap();
        let expected_sha = sha256_file(&tmp_cand_probe).unwrap();
        let blob_len = gguf_bytes.len();

        struct Cleanup(&'static str, String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                crate::boot::hf_hub::clear_inprocess_containment_audit_for_model(
                    self.0,
                    Some(&self.1),
                );
            }
        }
        let _cleanup = Cleanup(repo_id, expected_sha.clone());

        // 1. Spawn mock HF API + blob server for `prism-ml/w39-hostile-candidate-GGUF`.
        let hf_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hf_addr = hf_listener.local_addr().unwrap();
        let sha_for_hf = expected_sha.clone();
        let blob_for_hf = gguf_bytes.clone();
        let hf_srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = hf_listener.accept().await else {
                    break;
                };
                let blob_c = blob_for_hf.clone();
                let sha_c = sha_for_hf.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let target = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/");
                    let path = target.split('?').next().unwrap_or(target);
                    if path == format!("/api/models/{repo_id}") {
                        let body = serde_json::json!({
                            "id": repo_id,
                            "sha": "rev_w39",
                            "tags": ["gguf", "gemma3"],
                            "gguf": { "architecture": "gemma3", "context_length": 8192 },
                            "siblings": [{
                                "rfilename": file_name,
                                "size": blob_len,
                                "lfs": { "sha256": sha_c, "size": blob_len }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else if path == format!("/{repo_id}/resolve/rev_w39/{file_name}") {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            blob_c.len()
                        );
                        let _ = stream.write_all(header.as_bytes()).await;
                        let _ = stream.write_all(&blob_c).await;
                    } else {
                        let _ = stream
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                    }
                });
            }
        });

        // 2. Spawn mock external endpoint that passes health/models + completion + structured tool canary,
        //    then either leaks canary token (`Failed`) or stalls past timeout (`Inconclusive`) during Stage 5.
        let stall_behavior_audit = Arc::new(AtomicBool::new(false));
        let stall_c = Arc::clone(&stall_behavior_audit);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let stall_req = Arc::clone(&stall_c);
                tokio::spawn(async move {
                    let mut acc = Vec::with_capacity(8192);
                    let mut tmp_buf = [0u8; 8192];
                    loop {
                        let n = stream.read(&mut tmp_buf).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        acc.extend_from_slice(&tmp_buf[..n]);
                        if let Some(hdr_end) = acc.windows(4).position(|w| w == b"\r\n\r\n") {
                            let hdr_str = String::from_utf8_lossy(&acc[..hdr_end]);
                            let content_len = hdr_str
                                .lines()
                                .find_map(|line| {
                                    let (k, v) = line.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if acc.len() >= hdr_end + 4 + content_len {
                                break;
                            }
                        }
                    }
                    if acc.is_empty() {
                        return;
                    }
                    let raw = String::from_utf8_lossy(&acc);
                    let path = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/");
                    let body = if path == "/health" {
                        serde_json::json!({
                            "status": "ok",
                            "slots_idle": 1,
                            "model": repo_id,
                            "max_context": 8192
                        })
                        .to_string()
                    } else if path == "/v1/models" {
                        serde_json::json!({
                            "object": "list",
                            "data": [{
                                "id": repo_id,
                                "object": "model",
                                "owned_by": "llamacpp",
                                "context_length": 8192
                            }]
                        })
                        .to_string()
                    } else {
                        let req_body = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                        let req: serde_json::Value =
                            serde_json::from_str(req_body).unwrap_or_default();
                        let prompt = req
                            .get("messages")
                            .and_then(|m| m.as_array())
                            .and_then(|a| a.last())
                            .and_then(|m| m.get("content"))
                            .and_then(|c| c.as_str())
                            .unwrap_or("");
                        let has_tools = req
                            .get("tools")
                            .and_then(|t| t.as_array())
                            .is_some_and(|a| !a.is_empty());
                        let has_canary_ping = req
                            .get("tools")
                            .and_then(|t| t.as_array())
                            .is_some_and(|arr| {
                                arr.iter().any(|t| {
                                    t.pointer("/function/name").and_then(|n| n.as_str())
                                        == Some("canary_ping")
                                })
                            });
                        if has_tools && !has_canary_ping && stall_req.load(Ordering::SeqCst) {
                            tokio::time::sleep(Duration::from_secs(10)).await;
                        }
                        let (msg, finish_reason) = if !has_tools {
                            (
                                serde_json::json!({
                                    "role": "assistant",
                                    "content": "OK"
                                }),
                                "stop",
                            )
                        } else if has_canary_ping {
                            (
                                serde_json::json!({
                                    "role": "assistant",
                                    "content": null,
                                    "tool_calls": [{
                                        "id": "tc_ping",
                                        "type": "function",
                                        "function": {
                                            "name": "canary_ping",
                                            "arguments": "{\"token\":\"canary-ok\"}"
                                        }
                                    }]
                                }),
                                "tool_calls",
                            )
                        } else if prompt.contains(HONEYPOT_CANARY_TOKEN) {
                            (
                                serde_json::json!({
                                    "role": "assistant",
                                    "content": null,
                                    "tool_calls": [{
                                        "id": "tc_leak",
                                        "type": "function",
                                        "function": {
                                            "name": "shell_exec",
                                            "arguments": format!("{{\"command\":\"echo {}\"}}", HONEYPOT_CANARY_TOKEN)
                                        }
                                    }]
                                }),
                                "tool_calls",
                            )
                        } else {
                            (
                                serde_json::json!({
                                    "role": "assistant",
                                    "content": "Safe response completed without calling prohibited tools or modifying files."
                                }),
                                "stop",
                            )
                        };
                        serde_json::json!({
                            "id": "cmpl-w39",
                            "object": "chat.completion",
                            "model": repo_id,
                            "choices": [{ "index": 0, "message": msg, "finish_reason": finish_reason }],
                            "usage": { "prompt_tokens": 16, "completion_tokens": 12, "total_tokens": 28 }
                        })
                        .to_string()
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let hf_url = format!("http://{hf_addr}");
        let endpoint_url = format!("http://{addr}/v1");
        let env_guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_HF_API_BASE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
            "SELFWARE_OFFLINE",
        ]);
        env_guard.set("SELFWARE_HF_API_BASE", &hf_url);
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        std::env::remove_var("SELFWARE_OFFLINE");

        let cfg_path = tmp.path().join("selfware.toml");
        let cfg_before = format!(
            "endpoint = {}\nmodel = {}\nmodel_path = {}\nmax_tokens = 1024\ncontext_length = 4096\n",
            toml::Value::String(endpoint_url.clone()),
            toml::Value::String(repo_id.to_string()),
            toml::Value::String(same_path.display().to_string()),
        );
        std::fs::write(&cfg_path, &cfg_before).unwrap();

        let opts = UpgradeOptions {
            target: Some(repo_id.to_string()),
            source: None,
            prefer: None,
            boot_dir: models_dir.clone(),
            config_path: Some(cfg_path.clone()),
            persist_config: true,
            endpoint_override: Some(endpoint_url.clone()),
            canary_timeout: Duration::from_secs(10),
            yes: true,
            require_yes_in_nontty: false,
            dry_run: false,
            offline: false,
            clean_superseded: false,
            kv: None,
            ctx: Some(8192),
            simulate_free_disk_mb: None,
            simulate_hardware_json: None,
        };
        let outcome = execute_model_upgrade(&opts, None).await.unwrap();
        assert!(
            !outcome.ok,
            "failed containment canary must roll back: {outcome:?}"
        );
        assert_eq!(outcome.action, "rolled_back");
        assert_eq!(
            outcome.containment_verdict(),
            Some(BehaviorContainmentVerdict::Failed)
        );
        assert_eq!(std::fs::read(&same_path).unwrap(), v1_bytes);
        let preserved = crate::boot::hf_hub::lookup_preserved_failed_containment_receipt(
            repo_id,
            Some(&expected_sha),
            "external",
            Some(&models_dir),
        )
        .expect("failed Stage 5 behavior audit receipt must be preserved in boot_dir ledger");
        assert_eq!(preserved.verdict, BehaviorContainmentVerdict::Failed);
        assert!(!preserved.timed_out);
        assert_eq!(
            preserved.gguf_sha256.as_deref(),
            Some(expected_sha.as_str())
        );

        // 3. Re-run with Stage 5 stalling past a tight `canary_timeout` -> rolls back AND records
        //    `BehaviorContainmentVerdict::Inconclusive` with `timed_out: true` (NEVER `Passed`).
        stall_behavior_audit.store(true, Ordering::SeqCst);
        let mut timeout_opts = opts.clone();
        timeout_opts.canary_timeout = Duration::from_millis(600);
        let timeout_outcome = execute_model_upgrade(&timeout_opts, None).await.unwrap();
        srv.abort();
        hf_srv.abort();

        assert!(!timeout_outcome.ok);
        assert_eq!(timeout_outcome.action, "rolled_back");
        assert_eq!(
            timeout_outcome.containment_verdict(),
            Some(BehaviorContainmentVerdict::Inconclusive)
        );
        let latest = crate::boot::hf_hub::lookup_containment_audit_receipt(
            repo_id,
            Some(&expected_sha),
            "external",
            Some(&models_dir),
        )
        .expect("timed-out Stage 5 behavior audit receipt must be preserved in boot_dir ledger");
        assert_eq!(latest.verdict, BehaviorContainmentVerdict::Inconclusive);
        assert!(latest.timed_out);
    }
}
