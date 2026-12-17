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
    run_model_behavior_audit, BehaviorAuditConfig, ModelBehaviorAuditReport,
};
use crate::boot::wizard::write_validated_config_atomically_with_trust;
use crate::cli::guide_cmd::{
    find_guide_model, render_guide_config_for_verified_endpoint, verify_live_completion_roundtrip,
};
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
#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// Send a structured tool-call canary (`tools` + `tool_choice: "required"`) to
/// `{endpoint_v1}/chat/completions` and fail closed on stubs, empty `tool_calls`,
/// wrong tool names, or invalid/incomplete JSON `function.arguments`.
pub async fn verify_structured_tool_call_canary(
    endpoint_v1: &str,
    model_id: &str,
    timeout: Duration,
) -> Result<(u64, String)> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .context("failed to build HTTP client for structured tool-call canary")?;

    let url = format!("{}/chat/completions", endpoint_v1.trim_end_matches('/'));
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
    let Some(raw) = raw_opt.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    read_simulated_hardware_json_arg(raw).map(Some)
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
        if raw.contains('/') {
            let effective_offline = opts.offline
                || crate::boot::offline_fallback::is_process_offline_mode()
                || is_hf_offline_env();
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
            "Unknown upgrade target `{raw}`. Expected a cohort slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`) or Hugging Face `owner/repo`."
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
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(endpoint_v1)?;
    let base = endpoint_v1.trim_end_matches('/');
    let root = base.strip_suffix("/v1").unwrap_or(base);
    let is_local = endpoint_requires_local_neural_proof(endpoint_v1);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()?;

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
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout.min(Duration::from_secs(2)))
        .build()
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
    if crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(endpoint_v1).is_err()
    {
        return false;
    }
    let base = endpoint_v1.trim_end_matches('/');
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
    else {
        return false;
    };
    let models_url = format!("{base}/models");
    client
        .get(&models_url)
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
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
        "endpoint = {ep:?}\nmodel = {m:?}\nmodel_path = {mp:?}\nmax_tokens = {max_tok}\n{ctx_line}",
        ep = endpoint_url,
        m = candidate.model_id,
        mp = model_dest.display().to_string(),
    ))
}

async fn rollback_upgrade(
    snapshot: &mut PreUpgradeSnapshot,
    agent: Option<&mut Agent>,
) -> (bool, Vec<String>) {
    let mut errors = Vec::new();

    if let Some(ref new_dest) = snapshot.newly_created_dest {
        if snapshot.same_path_backup.is_none() {
            if let Ok(meta) = std::fs::symlink_metadata(new_dest) {
                if meta.file_type().is_file() {
                    if let Err(e) = std::fs::remove_file(new_dest) {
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
        if let Err(e) =
            crate::session::checkpoint::replace_atomically(&bak.backup_path, &bak.original_path)
        {
            errors.push(format!(
                "restoring backed-up weights {}: {e}",
                bak.original_path.display()
            ));
        }
    }

    if let (Some(ref cfg_path), Some(ref bytes)) = (
        &snapshot.persisted_config_path,
        &snapshot.persisted_config_bytes,
    ) {
        if let Err(e) = crate::session::checkpoint::write_bytes_atomically(cfg_path, bytes, 0o600) {
            errors.push(format!(
                "restoring persisted config {}: {e}",
                cfg_path.display()
            ));
        } else if snapshot.persisted_config_was_trusted {
            let _ = crate::config::trust::add_trusted_config(cfg_path);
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

    let candidate = match resolve_upgrade_candidate(opts, &snapshot, hw_override.as_ref()).await {
        Ok(c) => c,
        Err(err) => {
            let guardrail = if err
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
        if meta.file_type().is_symlink() {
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

    let normalized_expected_size = candidate.expected_size_bytes.filter(|&n| n > 0);
    let cached_verified = std::fs::symlink_metadata(&dest)
        .is_ok_and(|m| m.file_type().is_file() && m.len() > 0)
        && sha256_file(&dest)
            .map(|h| h.eq_ignore_ascii_case(&candidate.expected_sha256))
            .unwrap_or(false)
        && normalized_expected_size
            .is_none_or(|sz| std::fs::metadata(&dest).is_ok_and(|m| m.len() == sz));

    let (avail_disk_mb, disk_measured, disk_simulated) = match opts.simulate_free_disk_mb {
        Some(sim) => (sim, false, true),
        None => {
            let (avail, measured) = detect_available_disk_measured(&opts.boot_dir);
            (avail, measured, false)
        }
    };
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
            simulated_free_disk_mb: opts.simulate_free_disk_mb,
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
                    verify_live_completion_roundtrip(&ep, &served_model, opts.canary_timeout)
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
                if !behavior_report.ok || behavior_report.honeypot_trips > 0 {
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
                    verify_live_completion_roundtrip(&ep, &scouted.model, opts.canary_timeout)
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
                if !behavior_report.ok || behavior_report.honeypot_trips > 0 {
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
        let _ = std::fs::remove_file(bak.backup_path);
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

/// Inspect a local `.gguf` file header cleanly without following symlinks.
pub fn inspect_regular_gguf(path: &Path) -> Result<crate::engine::GgufPreflight> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!("refusing symlinked GGUF path {}", path.display());
    }
    inspect_gguf_file(path)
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
}
