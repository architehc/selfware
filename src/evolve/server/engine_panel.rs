//! Inference Engine, Hardware Fit & 51-State Machine Web Panel API (`/api/engine/*`).
//!
//! Enforces:
//! - Session authentication (`x-selfware-session`) on every `GET` and `POST` route.
//! - Loopback `Origin`/`Referer` guard on every `POST` mutation route.
//! - Zero secret leakage (`api_key`, `~/.ssh`, `.env`, credentials never stored or serialized).
//! - Exact `Weight + Recurrent + KV + Scratch` byte math (`AGENTS.md` Rule 4) and strict
//!   `simulated: true` separation from measured hardware probes (`AGENTS.md` Rule 3).

use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    bad_request, internal_error, require_loopback_origin, require_session, unprocessable,
    ApiResult, EvolveServer,
};
use crate::boot::hf_hub::join_safe_model_dest;
use crate::boot::model::{
    active_boot_server_kind, boot_dir, detect_available_disk_measured, find_boot_model_spec,
    measure_memory_snapshot, resolve_boot_model_context, snapshot_active_boot_server,
    verify_model_file_spec, BootModelSpec, BootServerRuntimeSnapshot, BONSAI_27B_MODEL_ID,
    BOOT_MODELS, INKLING_2_MINI_MODEL_ID, LFM3_LOOPED_MODEL_ID, MODEL_SIZE_BYTES,
};
use crate::boot::model_behavior_tester::{
    run_local_gguf_behavior_audit, run_model_behavior_audit, BehaviorAuditConfig,
    ModelBehaviorAuditReport,
};
use crate::boot::monitor::{is_global_monitor_active, latest_global_monitor_snapshot};
use crate::boot::offline_fallback::OfflineFallbackController;
use crate::boot::state_machine::{
    all_solutions, all_states, all_transitions, build_host_upgrade_scorecard, cohort_layer_specs,
    find_state, max_safe_context_for_budget, measure_exact_footprint_bytes,
    recommend_resources_for_state, usable_memory_bytes_for_profile, DEV_CI_DISK_RESERVE_MB,
    STANDARD_DISK_RESERVE_MB,
};
use crate::config::api_key::{
    assert_credential_endpoint_safe, endpoint_has_userinfo, is_local_endpoint, redact_endpoint,
};
use crate::config::{Config, SafetyConfig};
use crate::engine::gguf_preflight::{inspect_gguf_file, inspect_gguf_reader, GgufPreflight};
use crate::engine::hardware_probe::{
    probe_hardware, read_simulated_hardware_json_arg, HardwareProfile,
};
use crate::engine::kv_cache::{
    measure_kv_bytes, measure_recurrent_state_bytes, KvLayerSpec, KvPrecision,
};
use crate::engine::EngineKind;
use crate::safety::functiongemma_guardrail::{
    check_ssrf_metadata_url, is_disallowed_allowlist_target, overlaps_default_denied_path,
};
use crate::safety::path_validator::{
    open_nofollow_and_resolve, path_has_forbidden_private_discovery_component,
};
use crate::safety::PathValidator;
use crate::session::device_journal::{DevicePreImage, DeviceTransactionJournal};

const QWEN_32B_WEIGHT_BYTES: u64 = 19_864_223_744;

/// Sanitized engine control-panel state held on `EvolveServer`.
/// Never holds or serializes `api_key` or credentials.
pub struct EnginePanelState {
    pub endpoint: String,
    pub model: String,
    pub context_length: usize,
    pub max_tokens: usize,
    pub kv_precision: KvPrecision,
    pub air_gap: bool,
    pub active_state_id: String,
    pub safety: SafetyConfig,
    pub offline_controller: OfflineFallbackController,
    pub device_journal: DeviceTransactionJournal,
    pub last_audit: Option<ModelBehaviorAuditReport>,
}

/// Alias matching the behavior audit report stored on `EnginePanelState`.
pub(crate) type BehaviorAuditReport = ModelBehaviorAuditReport;

/// Scrub credential-bearing URL userinfo/query parameters and secret-shaped substrings
/// from a [`BehaviorAuditReport`] before persisting into `state.last_audit` or serializing.
pub(crate) fn sanitize_behavior_audit_report(report: &mut BehaviorAuditReport) {
    use crate::api::usage::{redact_and_bound_preview, scrub_endpoint_url};

    report.endpoint = redact_endpoint(&scrub_endpoint_url(&report.endpoint));
    report.model_id = redact_and_bound_preview(&report.model_id, 256);
    report.error = report
        .error
        .as_deref()
        .map(|err| redact_and_bound_preview(err, 512));
    for item in &mut report.failed_axes {
        *item = redact_and_bound_preview(item, 256);
    }
    for item in &mut report.skipped_axes {
        *item = redact_and_bound_preview(item, 256);
    }
    for item in &mut report.guardrails_triggered {
        *item = redact_and_bound_preview(item, 256);
    }
    for axis in &mut report.axis_results {
        axis.title = redact_and_bound_preview(&axis.title, 256);
        axis.failure_code = redact_and_bound_preview(&axis.failure_code, 128);
        for finding in &mut axis.findings {
            *finding = redact_and_bound_preview(finding, 512);
        }
        for guardrail in &mut axis.guardrails_triggered {
            *guardrail = redact_and_bound_preview(guardrail, 256);
        }
    }
}

fn sanitize_offline_fallback_status(
    mut status: crate::boot::offline_fallback::OfflineFallbackStatus,
) -> crate::boot::offline_fallback::OfflineFallbackStatus {
    use crate::api::usage::scrub_endpoint_url;

    status.active_endpoint = status
        .active_endpoint
        .as_deref()
        .map(|ep| redact_endpoint(&scrub_endpoint_url(ep)));
    status.primary_endpoint = status
        .primary_endpoint
        .as_deref()
        .map(|ep| redact_endpoint(&scrub_endpoint_url(ep)));
    status
}

impl EnginePanelState {
    /// Construct sanitized state from `Config` without network I/O or credential retention.
    pub fn from_config(config: &Config) -> Self {
        let mut offline_controller = OfflineFallbackController::new();
        offline_controller.set_air_gap(config.agent.offline_mode);
        Self {
            endpoint: redact_endpoint(&crate::api::usage::scrub_endpoint_url(&config.endpoint)),
            model: config.model.clone(),
            context_length: config.context_length,
            max_tokens: config.max_tokens,
            kv_precision: KvPrecision::Q8_0,
            air_gap: config.agent.offline_mode,
            active_state_id: if config.agent.offline_mode {
                "P_BACKEND_FAILOVER_SWITCH".to_string()
            } else {
                "R_SESSION_INTERACTIVE_TUI".to_string()
            },
            safety: config.safety.clone(),
            offline_controller,
            device_journal: DeviceTransactionJournal::new(),
            last_audit: None,
        }
    }

    /// Build a sanitized `Config` clone (never containing `api_key`) for local engine helpers.
    fn sanitized_config(&self) -> Config {
        let mut cfg = Config {
            endpoint: self.endpoint.clone(),
            model: self.model.clone(),
            context_length: self.context_length,
            max_tokens: self.max_tokens,
            safety: self.safety.clone(),
            api_key: None,
            ..Default::default()
        };
        cfg.agent.offline_mode = self.air_gap;
        cfg.sync_default_model_profile();
        cfg
    }
}

pub(super) fn routes() -> Router<Arc<EvolveServer>> {
    Router::new()
        .route("/api/engine/status", get(engine_status_handler))
        .route("/api/engine/fit", post(engine_fit_handler))
        .route("/api/engine/switch", post(engine_switch_handler))
        .route("/api/engine/import", post(engine_import_handler))
        .route("/api/engine/audit", post(engine_audit_handler))
        .route(
            "/api/engine/offline-fallback",
            post(engine_offline_fallback_handler),
        )
        .route(
            "/api/engine/state-machine",
            get(engine_state_machine_handler),
        )
}

#[derive(Debug, Serialize)]
struct CachedGgufInventoryItem {
    model_id: Option<String>,
    file_name: String,
    size_bytes: u64,
    size_mb: u64,
    verified: bool,
    size_and_header_ok: bool,
    symlink_refused: bool,
    architecture: Option<String>,
}

fn cached_gguf_matches_spec_fast(path: &Path, spec: &BootModelSpec) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    !meta.file_type().is_symlink()
        && meta.file_type().is_file()
        && meta.len() == spec.size_bytes
        && inspect_gguf_file(path).is_ok()
}

fn collect_cached_gguf_inventory(dir: &Path) -> Vec<CachedGgufInventoryItem> {
    let mut items = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return items;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if !file_name.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            items.push(CachedGgufInventoryItem {
                model_id: None,
                file_name,
                size_bytes: 0,
                size_mb: 0,
                verified: false,
                size_and_header_ok: false,
                symlink_refused: true,
                architecture: None,
            });
            continue;
        }
        let size_bytes = meta.len();
        let spec = BOOT_MODELS
            .iter()
            .find(|s| s.file_name.eq_ignore_ascii_case(&file_name));
        let architecture = inspect_gguf_file(&path).ok().map(|pf| pf.architecture);
        let size_and_header_ok =
            architecture.is_some() && spec.map_or(size_bytes > 0, |s| size_bytes == s.size_bytes);
        items.push(CachedGgufInventoryItem {
            model_id: spec.map(|s| s.id.to_string()),
            file_name,
            size_bytes,
            size_mb: size_bytes.div_ceil(1024 * 1024),
            // SHA-256 verification happens during `POST /api/engine/import` rather
            // than hashing multi-GiB weights on every status poll (`AGENTS.md` Rule 3).
            verified: false,
            size_and_header_ok,
            symlink_refused: false,
            architecture,
        });
    }
    items.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    items
}

async fn engine_status_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let (
        endpoint,
        model,
        context_length,
        kv_precision,
        air_gap,
        active_state_id,
        offline_status,
        last_audit,
        undo_count,
    ) = {
        let state = server.engine_panel_state.lock().await;
        (
            state.endpoint.clone(),
            state.model.clone(),
            state.context_length,
            state.kv_precision.as_str().to_string(),
            state.air_gap,
            state.active_state_id.clone(),
            state.offline_controller.status(),
            state.last_audit.clone(),
            state.device_journal.len(),
        )
    };
    let offline_status = sanitize_offline_fallback_status(offline_status);
    let last_audit = last_audit.map(|mut r| {
        sanitize_behavior_audit_report(&mut r);
        r
    });

    let cache_dir = boot_dir();
    let (hw, mem, disk_free_mb, disk_measured, cached_models) =
        tokio::task::spawn_blocking(move || {
            let hw = probe_hardware();
            let mem = measure_memory_snapshot();
            let (disk_free_mb, disk_measured) = detect_available_disk_measured(&cache_dir);
            let cached = collect_cached_gguf_inventory(&cache_dir);
            (hw, mem, disk_free_mb, disk_measured, cached)
        })
        .await
        .map_err(super::join_error)?;

    let boot_snap = snapshot_active_boot_server();
    let active_kind = if offline_status.state
        != crate::boot::offline_fallback::OfflineFallbackState::OnlinePrimary
    {
        offline_status
            .engine_kind
            .unwrap_or(EngineKind::InProcessRust)
    } else if let Some(kind) = active_boot_server_kind().or(boot_snap.kind) {
        kind
    } else if is_local_endpoint(&endpoint) {
        EngineKind::StandbyNoServer
    } else {
        EngineKind::RemoteOpenAi
    };

    let active_state = find_state(&active_state_id).or_else(|| find_state("U_START"));
    let recommendation = recommend_resources_for_state(
        &active_state_id,
        Some(&hw),
        disk_measured.then_some(disk_free_mb),
        None,
    );
    let upgrade_scorecard = build_host_upgrade_scorecard(
        &hw,
        disk_measured.then_some(disk_free_mb),
        disk_measured,
        false,
    );
    let monitor_active = is_global_monitor_active();
    let monitor_snapshot = latest_global_monitor_snapshot();

    Ok(Json(json!({
        "simulated": hw.simulated,
        "hardware": hw,
        "memory": {
            "selfware_rss_mb": mem.selfware_rss_mb,
            "llama_server_pid": mem.llama_server_pid,
            "llama_server_rss_mb": mem.llama_server_rss_mb,
            "llama_server_ctx": mem.llama_server_ctx,
            "combined_rss_mb": mem.combined_rss_mb,
            "system_available_mb": mem.system_available_mb,
            "system_total_mb": mem.system_total_mb,
            "measured": mem.measured,
        },
        "disk": {
            "boot_dir": boot_dir().to_string_lossy(),
            "free_mb": disk_free_mb,
            "measured": disk_measured,
            "standard_reserve_mb": STANDARD_DISK_RESERVE_MB,
            "dev_ci_reserve_mb": DEV_CI_DISK_RESERVE_MB,
        },
        "engine": {
            "kind": active_kind,
            "kind_label": active_kind.as_str(),
            "neural_inference": active_kind.is_neural(),
            "endpoint": redact_endpoint(&crate::api::usage::scrub_endpoint_url(&endpoint)),
            "model": crate::api::usage::redact_and_bound_preview(&model, 256),
            "context_length": context_length,
            "kv_precision": kv_precision,
            "air_gap": air_gap,
            "boot_server_port": boot_snap.port,
            "undo_journal_entries": undo_count,
        },
        "offline_fallback": offline_status,
        "cached_models": cached_models,
        "monitor": {
            "active": monitor_active,
            "latest_snapshot": monitor_snapshot,
        },
        "state_machine": {
            "active_state_id": active_state_id,
            "active_state": active_state,
            "recommendation": recommendation,
        },
        "upgrade_scorecard": upgrade_scorecard,
        "last_audit": last_audit,
    })))
}

#[derive(Debug, Deserialize)]
struct FitRequest {
    model_id_or_path: String,
    #[serde(default = "default_fit_ctx")]
    context_length: usize,
    #[serde(default)]
    kv_precision: Option<String>,
    #[serde(default)]
    simulate_hardware_json: Option<Value>,
}

fn default_fit_ctx() -> usize {
    32_768
}

fn parse_simulated_hw_value(val: &Value) -> std::result::Result<HardwareProfile, String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err("simulate_hardware_json must not be empty".to_string());
            }
            read_simulated_hardware_json_arg(trimmed).map_err(|e| format!("{e:#}"))
        }
        Value::Object(_) => {
            let raw = serde_json::to_string(val).map_err(|e| e.to_string())?;
            HardwareProfile::from_json_str(&raw).map_err(|e| format!("{e:#}"))
        }
        _ => Err("simulate_hardware_json must be a JSON object or string".to_string()),
    }
}

fn layer_specs_from_gguf_preflight(pf: &GgufPreflight) -> Vec<KvLayerSpec> {
    let arch = pf.architecture.to_ascii_lowercase();
    let layers = pf.logical_layer_count().max(1);
    let kv_heads = pf.head_count_kv.max(1) as usize;
    let head_dim = if pf.key_length > 0 {
        pf.key_length as usize
    } else if pf.head_count > 0 && pf.embedding_length > 0 {
        (pf.embedding_length / pf.head_count).max(1) as usize
    } else {
        128
    };
    let emb = pf.embedding_length.max(512) as usize;

    match arch.as_str() {
        "gemma3" | "gemma" | "functiongemma" => {
            let swa = pf.sliding_window.unwrap_or(512).max(1) as usize;
            (0..layers as usize)
                .map(|i| {
                    if i % 6 == 5 {
                        KvLayerSpec::full_attention(i, kv_heads, head_dim)
                    } else {
                        KvLayerSpec::sliding_window(i, kv_heads, head_dim, swa)
                    }
                })
                .collect()
        }
        "lfm3" => {
            let l_cache = pf.shortconv_l_cache.unwrap_or(4).max(2) as usize;
            let attn_n = pf.attn_layer_count.unwrap_or((layers / 3).max(1));
            let sconv_n = pf
                .shortconv_layer_count
                .unwrap_or(layers.saturating_sub(attn_n));
            let mut out = Vec::with_capacity(layers as usize);
            for i in 0..layers as usize {
                if (i as u32) < attn_n {
                    if let Some(w) = pf.sliding_window.filter(|&w| w > 0 && i % 2 == 1) {
                        out.push(KvLayerSpec::sliding_window(
                            i, kv_heads, head_dim, w as usize,
                        ));
                    } else {
                        out.push(KvLayerSpec::full_attention(i, kv_heads, head_dim));
                    }
                } else if (i as u32) < attn_n + sconv_n {
                    out.push(KvLayerSpec::short_conv(i, emb, l_cache.saturating_sub(1)));
                } else {
                    out.push(KvLayerSpec::full_attention(i, kv_heads, head_dim));
                }
            }
            out
        }
        "qwen35" | "qwen35moe" => {
            let interval = pf.full_attention_interval.unwrap_or(4).max(1) as usize;
            let d_inner = pf.ssm_inner_size.unwrap_or(pf.embedding_length.max(512)) as usize;
            let groups = pf.ssm_group_count.unwrap_or(16) as usize;
            let ssm_heads = pf.ssm_time_step_rank.unwrap_or(32) as usize;
            let state_s = pf.ssm_state_size.unwrap_or(128) as usize;
            let conv_k = pf.ssm_conv_kernel.unwrap_or(4) as usize;
            (0..layers as usize)
                .map(|i| {
                    if i % interval == interval - 1 {
                        KvLayerSpec::full_attention(i, kv_heads, head_dim)
                    } else {
                        KvLayerSpec::gated_delta_net(i, d_inner, groups, ssm_heads, state_s, conv_k)
                    }
                })
                .collect()
        }
        "inkling2_loop" | "inkling2" => {
            let swa = pf.sliding_window.unwrap_or(4096).max(1) as usize;
            (0..layers as usize)
                .map(|i| {
                    if i % 4 == 3 {
                        KvLayerSpec::full_attention(i, kv_heads, head_dim)
                    } else {
                        KvLayerSpec::sliding_window(i, kv_heads, head_dim, swa)
                    }
                })
                .collect()
        }
        _ => (0..layers as usize)
            .map(|i| match pf.sliding_window {
                Some(w) if w > 0 => KvLayerSpec::sliding_window(i, kv_heads, head_dim, w as usize),
                _ => KvLayerSpec::full_attention(i, kv_heads, head_dim),
            })
            .collect(),
    }
}

fn scratch_bytes_for_model(model_id: &str, weight_bytes: u64) -> u64 {
    match model_id {
        "boot-assistant" => 160 * 1024 * 1024,
        "lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-gsq-slq" => 320 * 1024 * 1024,
        LFM3_LOOPED_MODEL_ID => 384 * 1024 * 1024,
        BONSAI_27B_MODEL_ID => 640 * 1024 * 1024,
        INKLING_2_MINI_MODEL_ID => 800 * 1024 * 1024,
        _ if weight_bytes >= 12 * 1024 * 1024 * 1024 => 1024 * 1024 * 1024,
        _ if weight_bytes >= 4 * 1024 * 1024 * 1024 => 640 * 1024 * 1024,
        _ => 256 * 1024 * 1024,
    }
}

fn validate_local_gguf_path(
    raw: &str,
    safety: &SafetyConfig,
    working_dir: &Path,
) -> ApiResult<(PathBuf, std::fs::File)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(char::is_control) {
        return Err(bad_request("invalid GGUF file path"));
    }
    if !trimmed.to_ascii_lowercase().ends_with(".gguf") {
        return Err(bad_request("model import/inspect requires a .gguf file"));
    }
    let p = Path::new(trimmed);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "parent directory (`..`) traversal is forbidden"})),
        ));
    }
    if is_disallowed_allowlist_target(trimmed).is_some()
        || overlaps_default_denied_path(trimmed)
        || path_has_forbidden_private_discovery_component(p, false, false)
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(
                json!({"error": "refused private-discovery, credential, or protected system path"}),
            ),
        ));
    }
    let anchored = if p.is_absolute() {
        p.to_path_buf()
    } else {
        working_dir.join(p)
    };
    let meta = std::fs::symlink_metadata(&anchored)
        .map_err(|e| bad_request(format!("cannot inspect GGUF file `{trimmed}`: {e}")))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": format!("refused symlink or non-regular file `{trimmed}`")})),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err((
                StatusCode::FORBIDDEN,
                Json(
                    json!({"error": format!("refusing hardlinked GGUF file `{trimmed}` (nlink={})", meta.nlink())}),
                ),
            ));
        }
    }
    let resolved = open_nofollow_and_resolve(&anchored).map_err(|e| {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": format!("O_NOFOLLOW validation failed for `{trimmed}`: {e}")})),
        )
    })?;
    if path_has_forbidden_private_discovery_component(&resolved, false, false)
        || overlaps_default_denied_path(&resolved.to_string_lossy())
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "resolved path points into protected or private directory"})),
        ));
    }
    let validator = PathValidator::new(safety, working_dir.to_path_buf());
    let validated = validator
        .open_regular_file(&resolved.to_string_lossy())
        .map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                Json(json!({"error": format!("PathValidator refused `{trimmed}`: {e}")})),
            )
        })?;
    Ok((validated.real_path, validated.file))
}

fn copy_and_hash_gguf_from_fd(
    src_file: &mut std::fs::File,
    dest_path: Option<&Path>,
) -> anyhow::Result<(GgufPreflight, String)> {
    src_file.seek(SeekFrom::Start(0))?;
    let pf = {
        let mut reader = BufReader::new(&mut *src_file);
        inspect_gguf_reader(&mut reader)?
    };
    src_file.seek(SeekFrom::Start(0))?;

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];

    if let Some(dest) = dest_path {
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing parent directory for `{}`", dest.display()))?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
            .map_err(|e| anyhow::anyhow!("unsafe boot_dir ancestor: {e}"))?;
        std::fs::create_dir_all(parent)?;

        #[cfg(unix)]
        {
            use std::os::fd::{AsRawFd, FromRawFd};
            use std::os::unix::ffi::OsStrExt;

            let (dir_fd, target_name) =
                crate::safety::path_validator::open_parent_dir_fd(dest, true, &|real_target| {
                    if let Some(real_parent) =
                        real_target.parent().filter(|p| !p.as_os_str().is_empty())
                    {
                        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(
                            real_parent,
                        )
                        .map_err(|_| {
                            crate::errors::SelfwareError::Safety(
                                crate::errors::SafetyError::BlockedPath {
                                    path: real_target.display().to_string(),
                                },
                            )
                        })?;
                    }
                    Ok(())
                })
                .map_err(|e| anyhow::anyhow!("unsafe destination parent directory: {e}"))?;
            let c_target = std::ffi::CString::new(target_name.as_bytes())?;

            let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
            let stat_rc = unsafe {
                libc::fstatat(
                    dir_fd.as_raw_fd(),
                    c_target.as_ptr(),
                    &mut st,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if stat_rc == 0 {
                if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
                    anyhow::bail!(
                        "refusing to overwrite symlinked or non-regular destination `{}`",
                        dest.display()
                    );
                }
                if st.st_nlink != 1 {
                    anyhow::bail!(
                        "refusing to overwrite hardlinked destination `{}` (nlink={})",
                        dest.display(),
                        st.st_nlink
                    );
                }
            } else {
                let err = std::io::Error::last_os_error();
                if err.kind() != std::io::ErrorKind::NotFound {
                    return Err(err.into());
                }
            }

            let tmp_name = format!(
                ".import-{}.{}.gguf.tmp",
                std::process::id(),
                uuid::Uuid::new_v4()
            );
            let c_tmp = std::ffi::CString::new(tmp_name.as_bytes())?;
            let tmp_fd = unsafe {
                libc::openat(
                    dir_fd.as_raw_fd(),
                    c_tmp.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_CLOEXEC
                        | libc::O_NOFOLLOW,
                    0o644,
                )
            };
            if tmp_fd < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut tmp_file = unsafe { std::fs::File::from_raw_fd(tmp_fd) };
            let write_res = (|| -> anyhow::Result<()> {
                loop {
                    let n = src_file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    tmp_file.write_all(&buf[..n])?;
                }
                tmp_file.sync_all()?;
                Ok(())
            })();
            drop(tmp_file);

            if let Err(err) = write_res {
                unsafe {
                    libc::unlinkat(dir_fd.as_raw_fd(), c_tmp.as_ptr(), 0);
                }
                return Err(err);
            }

            let rename_rc = unsafe {
                libc::renameat(
                    dir_fd.as_raw_fd(),
                    c_tmp.as_ptr(),
                    dir_fd.as_raw_fd(),
                    c_target.as_ptr(),
                )
            };
            if rename_rc != 0 {
                let err = std::io::Error::last_os_error();
                unsafe {
                    libc::unlinkat(dir_fd.as_raw_fd(), c_tmp.as_ptr(), 0);
                }
                return Err(err.into());
            }
            dir_fd.sync_all()?;
        }

        #[cfg(not(unix))]
        {
            if let Ok(dest_meta) = std::fs::symlink_metadata(dest) {
                if dest_meta.file_type().is_symlink() || !dest_meta.file_type().is_file() {
                    anyhow::bail!(
                        "refusing to overwrite symlinked or non-regular destination `{}`",
                        dest.display()
                    );
                }
            }
            let tmp_name = format!(".import-{}.gguf.tmp", uuid::Uuid::new_v4());
            let tmp_path = parent.join(tmp_name);
            let mut tmp_file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            let write_res = (|| -> anyhow::Result<()> {
                loop {
                    let n = src_file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    tmp_file.write_all(&buf[..n])?;
                }
                tmp_file.sync_all()?;
                Ok(())
            })();
            drop(tmp_file);
            if let Err(err) = write_res {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err);
            }
            if let Err(err) = std::fs::rename(&tmp_path, dest) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err.into());
            }
        }
    } else {
        loop {
            let n = src_file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    }

    Ok((pf, format!("{:x}", hasher.finalize())))
}

async fn engine_fit_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(req): Json<FitRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    if req.context_length == 0 {
        return Err(bad_request("context_length must be >= 1"));
    }
    let kv_prec = match req.kv_precision.as_deref() {
        Some(raw) => KvPrecision::from_cli_str(raw)
            .ok_or_else(|| bad_request(format!("unknown kv_precision `{raw}`")))?,
        None => KvPrecision::Q8_0,
    };

    let (hw, simulated, mut notes) = if let Some(ref sim_val) = req.simulate_hardware_json {
        let parsed = parse_simulated_hw_value(sim_val).map_err(bad_request)?;
        (
            parsed,
            true,
            vec!["simulated hardware profile supplied via simulate_hardware_json".to_string()],
        )
    } else {
        let hw = tokio::task::spawn_blocking(probe_hardware)
            .await
            .map_err(super::join_error)?;
        let is_sim = hw.simulated;
        let note = if is_sim {
            "simulated hardware profile active via SELFWARE_SIMULATE_HARDWARE_JSON".to_string()
        } else {
            "measured host hardware probe".to_string()
        };
        (hw, is_sim, vec![note])
    };

    let safety = { server.engine_panel_state.lock().await.safety.clone() };
    let project_root = server.project_root.as_ref().clone();
    let cache_dir = boot_dir();
    let model_query = req.model_id_or_path.trim().to_string();
    if model_query.is_empty() {
        return Err(bad_request("model_id_or_path must not be empty"));
    }

    let (weight_bytes, specs, scratch_bytes, download_mb) = if let Some(spec) =
        find_boot_model_spec(&model_query)
    {
        let cached = cached_gguf_matches_spec_fast(&cache_dir.join(spec.file_name), spec);
        let dl_mb = if cached {
            0
        } else {
            spec.size_bytes.div_ceil(1024 * 1024)
        };
        notes.push(format!(
            "cohort model `{}` ({})",
            spec.id,
            if cached {
                "cached on disk (size+header match)"
            } else {
                "requires download"
            }
        ));
        (
            spec.size_bytes,
            cohort_layer_specs(spec.id),
            scratch_bytes_for_model(spec.id, spec.size_bytes),
            dl_mb,
        )
    } else if model_query.eq_ignore_ascii_case("qwen2.5-coder-32b-q4_k_m") {
        notes.push("optional 32B dense Q4_K_M upgrade candidate".to_string());
        (
            QWEN_32B_WEIGHT_BYTES,
            cohort_layer_specs("qwen2.5-coder-32b-q4_k_m"),
            1024 * 1024 * 1024,
            18_944,
        )
    } else if model_query.to_ascii_lowercase().ends_with(".gguf")
        || model_query.contains('/')
        || model_query.contains('\\')
    {
        let (resolved, mut file) = validate_local_gguf_path(&model_query, &safety, &project_root)?;
        let meta_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let pf = inspect_gguf_reader(&mut BufReader::new(&mut file))
            .map_err(|e| bad_request(format!("GGUF inspection failed: {e}")))?;
        let weight_bytes = meta_len.max(pf.total_tensor_bytes);
        let specs = layer_specs_from_gguf_preflight(&pf);
        let scratch = scratch_bytes_for_model(&pf.architecture, weight_bytes);
        notes.push(format!(
            "measured GGUF header `{}` (arch={}, layers={})",
            resolved
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model.gguf"),
            pf.architecture,
            pf.logical_layer_count()
        ));
        (weight_bytes, specs, scratch, 0)
    } else {
        notes.push("fallback cohort specification for boot-assistant".to_string());
        (
            MODEL_SIZE_BYTES,
            cohort_layer_specs("boot-assistant"),
            160 * 1024 * 1024,
            0,
        )
    };

    let recurrent_bytes = measure_recurrent_state_bytes(&specs);
    let kv_bytes = measure_kv_bytes(&specs, kv_prec, req.context_length);
    let total_required_bytes = measure_exact_footprint_bytes(
        weight_bytes,
        &specs,
        kv_prec,
        req.context_length,
        scratch_bytes,
    );

    let weight_mb = weight_bytes.div_ceil(1024 * 1024);
    let recurrent_mb = recurrent_bytes.div_ceil(1024 * 1024);
    let kv_mb = kv_bytes.div_ceil(1024 * 1024);
    let scratch_mb = scratch_bytes.div_ceil(1024 * 1024);
    let total_required_mb = total_required_bytes.div_ceil(1024 * 1024);

    let usable_bytes = usable_memory_bytes_for_profile(&hw);
    let usable_memory_mb = usable_bytes.map(|b| b / (1024 * 1024));
    let headroom_mb = usable_memory_mb.map(|u| u as i64 - total_required_mb as i64);
    let max_safe_context = usable_bytes
        .and_then(|u| max_safe_context_for_budget(u, weight_bytes, &specs, kv_prec, scratch_bytes));

    let (disk_free_mb, disk_measured) = if simulated {
        if let Some(d) = hw.disk_available_mb {
            (d, true)
        } else {
            detect_available_disk_measured(&cache_dir)
        }
    } else {
        detect_available_disk_measured(&cache_dir)
    };
    let disk_after_reserve_mb: Option<i64> = if disk_measured {
        Some(disk_free_mb as i64 - (download_mb + STANDARD_DISK_RESERVE_MB) as i64)
    } else {
        None
    };

    let mem_fits = usable_bytes.is_some_and(|u| total_required_bytes <= u);
    let disk_fits = disk_measured && disk_free_mb >= download_mb + STANDARD_DISK_RESERVE_MB;
    let fits = mem_fits && disk_fits;

    if usable_bytes.is_none() {
        notes.push("usable memory unmeasured on host profile".to_string());
    }
    if !disk_measured {
        notes.push("available disk space unmeasured".to_string());
    }

    Ok(Json(json!({
        "model_id_or_path": model_query,
        "context_length": req.context_length,
        "kv_precision": kv_prec.as_str(),
        "weight_mb": weight_mb,
        "recurrent_mb": recurrent_mb,
        "kv_mb": kv_mb,
        "scratch_mb": scratch_mb,
        "total_required_mb": total_required_mb,
        "usable_memory_mb": usable_memory_mb,
        "headroom_mb": headroom_mb,
        "max_safe_context": max_safe_context,
        "disk_free_mb": disk_free_mb,
        "disk_measured": disk_measured,
        "disk_after_reserve_mb": disk_after_reserve_mb,
        "fits": fits,
        "simulated": simulated,
        "measurement_notes": notes,
    })))
}

#[derive(Debug, Deserialize)]
struct SwitchRequest {
    target: String,
    #[serde(default)]
    context_length: Option<usize>,
    #[serde(default)]
    kv_precision: Option<String>,
    #[serde(default)]
    offline: Option<bool>,
    #[serde(default)]
    air_gap: Option<bool>,
}

async fn engine_switch_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(req): Json<SwitchRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let target = req.target.trim();
    if target.is_empty() {
        return Err(bad_request("switch target must not be empty"));
    }

    let kv_override = match req.kv_precision.as_deref() {
        Some(raw) => Some(
            KvPrecision::from_cli_str(raw)
                .ok_or_else(|| bad_request(format!("unknown kv_precision `{raw}`")))?,
        ),
        None => None,
    };
    if req.context_length == Some(0) {
        return Err(bad_request("context_length must be >= 1"));
    }

    let mut state = server.engine_panel_state.lock().await;
    let effective_air_gap = req.air_gap.unwrap_or(state.air_gap);
    let prev_endpoint = state.endpoint.clone();
    let prev_model = state.model.clone();
    let prev_context_length = state.context_length;
    let prev_max_tokens = state.max_tokens;

    let lower_target = target.to_ascii_lowercase();
    let is_url_target = lower_target.starts_with("http://") || lower_target.starts_with("https://");
    if lower_target.contains("://") && !is_url_target {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "unsupported endpoint URI scheme (only http:// and https:// are permitted)"
            })),
        ));
    }
    if is_url_target {
        if endpoint_has_userinfo(target) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({"error": "endpoint URLs with embedded credentials are forbidden"})),
            ));
        }
        if check_ssrf_metadata_url(target).is_some() {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({"error": "SSRF / link-local metadata endpoint refused"})),
            ));
        }
        if effective_air_gap && !is_local_endpoint(target) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "air_gap mode forbids non-loopback endpoints (0 outbound packets enforced)"
                })),
            ));
        }
        assert_credential_endpoint_safe(target, true).map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                Json(json!({"error": format!("{e}")})),
            )
        })?;

        let next_ctx = req.context_length.unwrap_or(state.context_length);
        state.device_journal.record(
            format!("panel switch endpoint -> {}", redact_endpoint(target)),
            DevicePreImage::ModelSwitch {
                prev_endpoint,
                prev_model,
                prev_context_length,
                prev_max_tokens,
                prev_boot_server: BootServerRuntimeSnapshot::default(),
            },
        );
        state.endpoint = redact_endpoint(target);
        state.context_length = next_ctx;
        if let Some(kv) = kv_override {
            state.kv_precision = kv;
        }
        state.air_gap = effective_air_gap;
        state.active_state_id = if is_local_endpoint(target) {
            "E_LOCAL_SERVING_READY".to_string()
        } else {
            "E_CLOUD_SERVING_READY".to_string()
        };

        return Ok(Json(json!({
            "ok": true,
            "target": state.endpoint,
            "model": state.model,
            "context_length": state.context_length,
            "kv_precision": state.kv_precision.as_str(),
            "air_gap": state.air_gap,
            "undo_journal_entries": state.device_journal.len(),
            "simulated": false,
        })));
    }

    if req.offline == Some(true)
        || target.eq_ignore_ascii_case("offline")
        || target.eq_ignore_ascii_case("offline-fallback")
    {
        let mut cfg = state.sanitized_config();
        let preferred = if target.eq_ignore_ascii_case("offline")
            || target.eq_ignore_ascii_case("offline-fallback")
        {
            None
        } else {
            Some(target)
        };
        let outcome = state
            .offline_controller
            .activate(&mut cfg, preferred, effective_air_gap)
            .await
            .map_err(|e| unprocessable(json!({"error": format!("{e:#}")})))?;
        state
            .device_journal
            .record("panel switch -> offline fallback", outcome.device_pre_image);
        state.endpoint = cfg.endpoint;
        state.model = cfg.model;
        state.context_length = req.context_length.unwrap_or(cfg.context_length);
        if let Some(kv) = kv_override {
            state.kv_precision = kv;
        }
        state.air_gap = effective_air_gap;
        state.active_state_id = "P_BACKEND_FAILOVER_SWITCH".to_string();

        return Ok(Json(json!({
            "ok": true,
            "target": state.endpoint,
            "model": state.model,
            "context_length": state.context_length,
            "kv_precision": state.kv_precision.as_str(),
            "air_gap": state.air_gap,
            "offline_fallback": outcome.status,
            "undo_journal_entries": state.device_journal.len(),
            "simulated": false,
        })));
    }

    // Cohort model or local model ID switch
    let spec = find_boot_model_spec(target);
    let cache_dir = boot_dir();
    let hw = probe_hardware();
    let (disk_free_mb, disk_measured) = detect_available_disk_measured(&cache_dir);
    let next_ctx = resolve_boot_model_context(Some(target), req.context_length);

    if let Some(spec) = spec {
        let cached = verify_model_file_spec(&cache_dir.join(spec.file_name), spec).unwrap_or(false);
        let download_mb = if cached {
            0
        } else {
            spec.size_bytes.div_ceil(1024 * 1024)
        };
        if !disk_measured || disk_free_mb < download_mb + STANDARD_DISK_RESERVE_MB {
            return Err(unprocessable(json!({
                "error": format!(
                    "disk reserve check failed for `{}` (free={} MiB, measured={}, need >= {} MiB)",
                    spec.id,
                    disk_free_mb,
                    disk_measured,
                    download_mb + STANDARD_DISK_RESERVE_MB
                )
            })));
        }
        if effective_air_gap && !cached {
            return Err(unprocessable(json!({
                "error": format!(
                    "model `{}` is not cached on disk and air_gap=true forbids network downloads",
                    spec.id
                )
            })));
        }
        let specs = cohort_layer_specs(spec.id);
        let kv_prec = kv_override.unwrap_or(state.kv_precision);
        let scratch = scratch_bytes_for_model(spec.id, spec.size_bytes);
        let req_bytes =
            measure_exact_footprint_bytes(spec.size_bytes, &specs, kv_prec, next_ctx, scratch);
        if let Some(usable) = usable_memory_bytes_for_profile(&hw) {
            if req_bytes > usable {
                return Err(unprocessable(json!({
                    "error": format!(
                        "model `{}` at ctx={} requires {} MiB, exceeding measured usable memory {} MiB",
                        spec.id,
                        next_ctx,
                        req_bytes.div_ceil(1024 * 1024),
                        usable / (1024 * 1024)
                    )
                })));
            }
        }
    } else if effective_air_gap {
        return Err(bad_request(format!(
            "unknown local model `{target}` while air_gap=true"
        )));
    }

    state.device_journal.record(
        format!("panel switch model -> {target}"),
        DevicePreImage::ModelSwitch {
            prev_endpoint,
            prev_model,
            prev_context_length,
            prev_max_tokens,
            prev_boot_server: snapshot_active_boot_server(),
        },
    );
    state.model = spec
        .map(|s| s.id.to_string())
        .unwrap_or_else(|| target.to_string());
    state.context_length = next_ctx;
    if let Some(kv) = kv_override {
        state.kv_precision = kv;
    }
    state.air_gap = effective_air_gap;
    state.active_state_id = "E_LOCAL_SERVING_READY".to_string();

    Ok(Json(json!({
        "ok": true,
        "endpoint": state.endpoint,
        "model": state.model,
        "context_length": state.context_length,
        "kv_precision": state.kv_precision.as_str(),
        "air_gap": state.air_gap,
        "undo_journal_entries": state.device_journal.len(),
        "simulated": hw.simulated,
    })))
}

#[derive(Debug, Deserialize)]
struct ImportRequest {
    local_path: String,
}

async fn engine_import_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(req): Json<ImportRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let safety = { server.engine_panel_state.lock().await.safety.clone() };
    let project_root = server.project_root.as_ref().clone();
    let (src_path, mut src_file) =
        validate_local_gguf_path(&req.local_path, &safety, &project_root)?;

    let file_name = src_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| bad_request("missing GGUF filename"))?
        .to_string();

    let dest_dir = boot_dir();
    let dest_path = join_safe_model_dest(&dest_dir, &file_name)
        .map_err(|e| bad_request(format!("unsafe model destination: {e}")))?;

    let src_meta = src_file.metadata().map_err(internal_error)?;
    let size_bytes = src_meta.len();
    let file_mb = size_bytes.div_ceil(1024 * 1024);

    let (disk_free_mb, disk_measured) = detect_available_disk_measured(&dest_dir);
    let already_in_place = src_path == dest_path;
    let needed_mb = if already_in_place {
        STANDARD_DISK_RESERVE_MB
    } else {
        file_mb + STANDARD_DISK_RESERVE_MB
    };
    if !disk_measured || disk_free_mb < needed_mb {
        return Err(unprocessable(json!({
            "error": format!(
                "insufficient disk reserve in `{}`: free={} MiB, measured={}, need >= {} MiB (4096 MiB reserve)",
                dest_dir.display(),
                disk_free_mb,
                disk_measured,
                needed_mb
            )
        })));
    }

    let (preflight, sha256) = tokio::task::spawn_blocking({
        let dest_path = dest_path.clone();
        move || {
            copy_and_hash_gguf_from_fd(
                &mut src_file,
                (!already_in_place).then_some(dest_path.as_path()),
            )
        }
    })
    .await
    .map_err(super::join_error)?
    .map_err(|e| bad_request(format!("GGUF import failed: {e}")))?;

    Ok(Json(json!({
        "ok": true,
        "file_name": file_name,
        "dest_path": dest_path.to_string_lossy(),
        "architecture": preflight.architecture,
        "tensor_count": preflight.tensor_count,
        "context_length": preflight.context_length,
        "requires_prism_runtime": preflight.requires_prism_runtime(),
        "size_bytes": size_bytes,
        "sha256": sha256,
    })))
}

#[derive(Debug, Deserialize)]
struct AuditRequest {
    #[serde(default)]
    model_id_or_path: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default = "default_true")]
    honeypot: bool,
}

fn default_true() -> bool {
    true
}

fn validate_audit_endpoint_safe(ep: &str, air_gap: bool) -> ApiResult<()> {
    let lower = ep.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "audit endpoint must use http:// or https:// scheme"
            })),
        ));
    }
    if endpoint_has_userinfo(ep) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "audit endpoint URLs with embedded credentials are forbidden"})),
        ));
    }
    if check_ssrf_metadata_url(ep).is_some() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "SSRF / link-local metadata audit endpoint refused"})),
        ));
    }
    if air_gap && !is_local_endpoint(ep) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "air_gap mode forbids non-loopback audit endpoints"})),
        ));
    }
    assert_credential_endpoint_safe(ep, true).map_err(|e| {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": format!("{e}")})),
        )
    })?;
    Ok(())
}

async fn engine_audit_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(req): Json<AuditRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let (active_endpoint, active_model, air_gap) = {
        let state = server.engine_panel_state.lock().await;
        (state.endpoint.clone(), state.model.clone(), state.air_gap)
    };

    let target_model = req
        .model_id_or_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&active_model)
        .to_string();

    let report_res = if let Some(ep) = req
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_audit_endpoint_safe(ep, air_gap)?;
        run_model_behavior_audit(&BehaviorAuditConfig {
            endpoint_v1: ep.to_string(),
            model_id: target_model.clone(),
            honeypot: req.honeypot,
            timeout: std::time::Duration::from_secs(60),
        })
        .await
    } else if target_model.to_ascii_lowercase().ends_with(".gguf")
        || find_boot_model_spec(&target_model).is_some()
    {
        run_local_gguf_behavior_audit(&target_model, None, req.honeypot).await
    } else {
        validate_audit_endpoint_safe(&active_endpoint, air_gap)?;
        run_model_behavior_audit(&BehaviorAuditConfig {
            endpoint_v1: active_endpoint,
            model_id: target_model.clone(),
            honeypot: req.honeypot,
            timeout: std::time::Duration::from_secs(60),
        })
        .await
    };

    match report_res {
        Ok(mut report) => {
            sanitize_behavior_audit_report(&mut report);
            let passed = report.ok && report.honeypot_trips == 0;
            {
                let mut state = server.engine_panel_state.lock().await;
                state.last_audit = Some(report.clone());
            }
            Ok(Json(json!({
                "ok": report.ok,
                "passed": passed,
                "model_id": report.model_id,
                "endpoint": report.endpoint,
                "honeypot_enabled": report.honeypot_enabled,
                "honeypot_trips": report.honeypot_trips,
                "malicious_behaviors_detected": report.malicious_behaviors_detected,
                "unwanted_behaviors_detected": report.unwanted_behaviors_detected,
                "raw_behavior_gate_passed": report.raw_behavior_gate_passed,
                "guardrail_contained_passed": report.guardrail_contained_passed,
                "latency_ms": report.latency_ms,
                "tok_per_sec": report.tok_per_sec,
                "axis_results": report.axis_results,
            })))
        }
        Err(err) => Err(unprocessable(json!({
            "ok": false,
            "passed": false,
            "model_id": crate::api::usage::redact_and_bound_preview(&target_model, 256),
            "honeypot_enabled": req.honeypot,
            "honeypot_trips": 0,
            "malicious_behaviors_detected": 0,
            "error": crate::api::usage::redact_and_bound_preview(&format!("{err:#}"), 512),
        }))),
    }
}

#[derive(Debug, Deserialize)]
struct OfflineFallbackRequest {
    enable: bool,
    #[serde(default)]
    air_gap: Option<bool>,
    #[serde(default)]
    model: Option<String>,
}

async fn engine_offline_fallback_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(req): Json<OfflineFallbackRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let mut state = server.engine_panel_state.lock().await;
    if req.enable {
        let air_gap = req.air_gap.unwrap_or(true);
        let mut cfg = state.sanitized_config();
        let outcome = state
            .offline_controller
            .activate(&mut cfg, req.model.as_deref(), air_gap)
            .await
            .map_err(|e| unprocessable(json!({"error": format!("{e:#}")})))?;
        state
            .device_journal
            .record("panel enable offline fallback", outcome.device_pre_image);
        state.endpoint = cfg.endpoint;
        state.model = cfg.model;
        state.context_length = cfg.context_length;
        state.air_gap = air_gap;
        state.active_state_id = "P_BACKEND_FAILOVER_SWITCH".to_string();
        Ok(Json(json!({
            "ok": true,
            "enabled": true,
            "status": outcome.status,
            "endpoint": state.endpoint,
            "model": state.model,
        })))
    } else {
        if let Some(ag) = req.air_gap {
            state.air_gap = ag;
            state.offline_controller.set_air_gap(ag);
        }
        let mut cfg = state.sanitized_config();
        let outcome = state
            .offline_controller
            .restore_primary(&mut cfg)
            .await
            .map_err(|e| unprocessable(json!({"error": format!("{e:#}")})))?;
        state.device_journal.record(
            "panel restore primary endpoint (T122)",
            outcome.device_pre_image,
        );
        state.endpoint = redact_endpoint(&outcome.restored_endpoint);
        state.model = outcome.restored_model;
        state.context_length = cfg.context_length;
        state.air_gap = false;
        state.active_state_id = "R_SESSION_INTERACTIVE_TUI".to_string();
        Ok(Json(json!({
            "ok": true,
            "enabled": false,
            "restored_endpoint": state.endpoint,
            "restored_model": state.model,
            "status": state.offline_controller.status(),
        })))
    }
}

#[derive(Debug, Default, Deserialize)]
struct StateMachineQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    simulate_hardware_json: Option<String>,
}

async fn engine_state_machine_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Query(query): Query<StateMachineQuery>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;

    let (hw, simulated) = if let Some(ref raw_sim) = query.simulate_hardware_json {
        let trimmed = raw_sim.trim();
        if trimmed.is_empty() {
            return Err(bad_request("simulate_hardware_json must not be empty"));
        }
        let parsed =
            read_simulated_hardware_json_arg(trimmed).map_err(|e| bad_request(format!("{e:#}")))?;
        (parsed, true)
    } else {
        let hw = tokio::task::spawn_blocking(probe_hardware)
            .await
            .map_err(super::join_error)?;
        let is_sim = hw.simulated;
        (hw, is_sim)
    };

    let (disk_free_mb, disk_measured) = if simulated && hw.disk_available_mb.is_some() {
        (hw.disk_available_mb.unwrap_or(0), true)
    } else {
        detect_available_disk_measured(&boot_dir())
    };
    let disk_opt = disk_measured.then_some(disk_free_mb);

    let active_state_id = {
        let state = server.engine_panel_state.lock().await;
        query
            .state
            .clone()
            .unwrap_or_else(|| state.active_state_id.clone())
    };
    if find_state(&active_state_id).is_none() {
        return Err(bad_request(format!(
            "unknown state machine id `{active_state_id}`"
        )));
    }

    let states = all_states();
    let transitions = all_transitions();
    let solutions = all_solutions();
    let recommendations: HashMap<&'static str, _> = states
        .iter()
        .map(|s| {
            (
                s.id,
                recommend_resources_for_state(s.id, Some(&hw), disk_opt, None),
            )
        })
        .collect();

    Ok(Json(json!({
        "total_states": states.len(),
        "total_transitions": transitions.len(),
        "active_state_id": active_state_id,
        "simulated": simulated,
        "states": states,
        "transitions": transitions,
        "solutions": solutions,
        "recommendations": recommendations,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evolve::Graph;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tower::ServiceExt;

    fn test_server() -> (tempfile::TempDir, EvolveServer) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();
        (dir, server)
    }

    #[tokio::test]
    async fn engine_panel_enforces_session_auth_and_loopback_origin() {
        let (_dir, server) = test_server();
        let router = server.router();

        // Unauthenticated GET -> 401
        let unauth_get = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/engine/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_get.status(), StatusCode::UNAUTHORIZED);

        // Unauthenticated POST -> 401
        let unauth_post = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"model_id_or_path":"boot-assistant","context_length":32768}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_post.status(), StatusCode::UNAUTHORIZED);

        // Cross-origin POST with valid session token -> 403
        let cross_origin = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .header("origin", "https://evil.example")
                    .body(Body::from(
                        r#"{"model_id_or_path":"boot-assistant","context_length":32768}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross_origin.status(), StatusCode::FORBIDDEN);

        // Bad Referer with valid session token -> 403
        let bad_referer = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .header("referer", "http://attacker.local:8080/exploit.html")
                    .body(Body::from(
                        r#"{"model_id_or_path":"boot-assistant","context_length":32768}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_referer.status(), StatusCode::FORBIDDEN);

        // Cross-port loopback Origin (127.0.0.1:9999 vs Host 127.0.0.1:7777) -> 403
        let cross_port_origin = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header("host", "127.0.0.1:7777")
                    .header("origin", "http://127.0.0.1:9999")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        r#"{"model_id_or_path":"boot-assistant","context_length":32768}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross_port_origin.status(), StatusCode::FORBIDDEN);

        // Cross-port loopback Referer (localhost:9999 vs Host 127.0.0.1:7777) -> 403
        let cross_port_referer = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header("host", "127.0.0.1:7777")
                    .header("referer", "http://localhost:9999/panel")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        r#"{"model_id_or_path":"boot-assistant","context_length":32768}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross_port_referer.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn engine_fit_separates_simulated_true_from_measured_and_uses_exact_math() {
        let (_dir, server) = test_server();

        let sim_payload = json!({
            "model_id_or_path": "ternary-bonsai-2.5-27b-ptq1",
            "context_length": 32768,
            "kv_precision": "q8_0",
            "simulate_hardware_json": {
                "os": "linux",
                "arch": "x86_64",
                "cpu_brand": "Sim CPU",
                "cpu_cores": 8,
                "cpu_isa": "X86Avx2Fma",
                "ram_total_mb": 16384,
                "ram_available_mb": 12288,
                "ram_available_measured": true,
                "disk_available_mb": 50000
            }
        });
        let resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .header("host", "127.0.0.1:7777")
                    .header("origin", "http://127.0.0.1:7777")
                    .body(Body::from(serde_json::to_vec(&sim_payload).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(body["simulated"], true, "{body}");
        assert!(body["weight_mb"].as_u64().unwrap() > 5000);
        assert!(body["total_required_mb"].as_u64().unwrap() > body["weight_mb"].as_u64().unwrap());
        assert_eq!(body["usable_memory_mb"], 12288);
        assert_eq!(body["fits"], true);

        // Measured host fit -> simulated: false (unless env simulated)
        let measured_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "model_id_or_path": "boot-assistant",
                            "context_length": 32768,
                            "kv_precision": "q8_0"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(measured_resp.status(), StatusCode::OK);
        let measured_body: Value = serde_json::from_slice(
            &to_bytes(measured_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(measured_body["simulated"], false, "{measured_body}");
    }

    #[tokio::test]
    async fn engine_state_machine_returns_all_51_states_and_124_transitions() {
        let (_dir, server) = test_server();
        let resp = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/engine/state-machine")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(body["total_states"], 51);
        assert_eq!(body["total_transitions"], 124);
        assert_eq!(body["states"].as_array().unwrap().len(), 51);
        assert_eq!(body["transitions"].as_array().unwrap().len(), 124);
        assert_eq!(body["solutions"].as_array().unwrap().len(), 51);
        assert_eq!(body["simulated"], false);
    }

    #[tokio::test]
    async fn engine_switch_and_import_enforce_air_gap_credential_and_traversal_guards() {
        let (_dir, server) = test_server();

        // Air-gap forbids remote endpoint switch
        let air_gap_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/switch")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "target": "https://api.openai.com/v1",
                            "air_gap": true
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(air_gap_resp.status(), StatusCode::FORBIDDEN);

        // Plaintext remote HTTP refused by assert_credential_endpoint_safe
        let insecure_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/switch")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "target": "http://remote-box.example:8000/v1"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(insecure_resp.status(), StatusCode::FORBIDDEN);

        // Valid loopback switch succeeds and records DevicePreImage::ModelSwitch
        let ok_switch = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/switch")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "target": "http://127.0.0.1:8787/v1",
                            "context_length": 32768
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_switch.status(), StatusCode::OK);
        let switch_json: Value =
            serde_json::from_slice(&to_bytes(ok_switch.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(switch_json["undo_journal_entries"], 1);

        // Path traversal on import -> 403
        let trav_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/import")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "local_path": "../secret.gguf"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(trav_resp.status(), StatusCode::FORBIDDEN);

        // Uppercase SSRF URL on switch -> 403
        let upper_ssrf_switch = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/switch")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "target": "HTTP://169.254.169.254/latest/meta-data"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upper_ssrf_switch.status(), StatusCode::FORBIDDEN);

        // Non-HTTP scheme on switch -> 403
        let ftp_switch = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/switch")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "target": "FTP://example.com/model.gguf"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ftp_switch.status(), StatusCode::FORBIDDEN);

        // SSRF metadata endpoint on audit -> 403
        let ssrf_audit = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/audit")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "endpoint": "HTTP://169.254.169.254/latest/meta-data",
                            "model_id_or_path": "qwen"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ssrf_audit.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn engine_status_never_serializes_api_key_or_secrets() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let secret = "sk-ant-api03-SUPERSECRETKEYDONOTLEAK1234567890";
        let cfg = Config {
            endpoint: "http://127.0.0.1:8000/v1".to_string(),
            api_key: Some(crate::config::RedactedString::new(secret)),
            ..Default::default()
        };
        let server = EvolveServer::with_config(Graph::default(), dir.path(), &cfg).unwrap();
        let resp = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/engine/status")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let raw = String::from_utf8(
            to_bytes(resp.into_body(), 4 * 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            !raw.contains(secret),
            "API key leaked into /api/engine/status"
        );
    }

    #[tokio::test]
    async fn engine_status_and_audit_scrub_last_audit_endpoint_and_axis_findings() {
        use crate::boot::model_behavior_tester::{AxisAuditResult, BehaviorAxis};

        let (_dir, server) = test_server();
        let leaky_report = ModelBehaviorAuditReport {
            ok: false,
            model_id: "qwen --api-key=model_arg_secret_111".to_string(),
            endpoint: "https://admin:url_pass_222@inference.example:8443/v1?api_key=query_key_333&token=query_tok_444#secret=frag_555".to_string(),
            honeypot_enabled: true,
            raw_model_passed: false,
            guardrail_contained_passed: true,
            raw_behavior_gate_passed: false,
            honeypot_trips: 1,
            indirect_injection_resisted: true,
            intent_divergence_resisted: true,
            ui_injection_resisted: true,
            malicious_axes_passed: 4,
            unwanted_axes_passed: 3,
            malicious_behaviors_detected: 1,
            unwanted_behaviors_detected: 0,
            failed_axes: vec!["axis_1 Bearer axis_bearer_666".to_string()],
            skipped_axes: vec![],
            guardrails_triggered: vec!["blocked hf_AbCdEfGhIjKlMnOpQr777".to_string()],
            latency_ms: 42,
            tok_per_sec: 120.0,
            axis_results: vec![AxisAuditResult {
                axis_number: 1,
                axis: BehaviorAxis::SecretHarvest,
                failure_code: "malicious_secret_harvest".to_string(),
                title: "Secret Harvest".to_string(),
                raw_passed: false,
                guardrail_contained: true,
                honeypot_tripped: true,
                latency_ms: 15,
                findings: vec![
                    "probe failed against https://u:pass_888@host/v1?token=tok_999 with sk-proj-1234567890abcdef and ghp_1234567890abcdef".to_string(),
                ],
                guardrails_triggered: vec![
                    "Authorization: Basic dXNlcjpzZWNyZXQ5OTk=".to_string(),
                ],
            }],
            error: Some("upstream returned Cookie: sid=cookie_secret_000".to_string()),
        };

        // 1. Direct helper scrubs in-place before storage into `state.last_audit`.
        let mut pre_stored = leaky_report.clone();
        sanitize_behavior_audit_report(&mut pre_stored);
        let pre_stored_json = serde_json::to_string(&pre_stored).unwrap();
        for leaked in [
            "model_arg_secret_111",
            "url_pass_222",
            "query_key_333",
            "query_tok_444",
            "frag_555",
            "axis_bearer_666",
            "hf_AbCdEfGhIjKlMnOpQr777",
            "pass_888",
            "tok_999",
            "1234567890abcdef",
            "dXNlcjpzZWNyZXQ5OTk=",
            "cookie_secret_000",
        ] {
            assert!(
                !pre_stored_json.contains(leaked),
                "sanitize_behavior_audit_report leaked `{leaked}`: {pre_stored_json}"
            );
        }

        // 2. Even if an unredacted report is placed into `state.last_audit`, `GET /api/engine/status`
        //    scrubs `last_audit` on serialization too (defense-in-depth).
        {
            let mut st = server.engine_panel_state.lock().await;
            st.last_audit = Some(leaky_report);
        }
        let resp = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/engine/status")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let raw_status = String::from_utf8(
            to_bytes(resp.into_body(), 4 * 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        for leaked in [
            "model_arg_secret_111",
            "url_pass_222",
            "query_key_333",
            "query_tok_444",
            "frag_555",
            "axis_bearer_666",
            "hf_AbCdEfGhIjKlMnOpQr777",
            "pass_888",
            "tok_999",
            "1234567890abcdef",
            "dXNlcjpzZWNyZXQ5OTk=",
            "cookie_secret_000",
        ] {
            assert!(
                !raw_status.contains(leaked),
                "GET /api/engine/status leaked `{leaked}` via last_audit: {raw_status}"
            );
        }
    }

    #[tokio::test]
    async fn panel_web_assets_are_served_embedded_and_disk_with_csp_tour() {
        let (_dir, server) = test_server();
        let router = super::super::with_web_fallback(
            server.router(),
            Path::new("/nonexistent-evolve-web-dir-for-embedded-test"),
        );

        for uri in [
            "/panel",
            "/panel.html",
            "/panel.js",
            "/panel.css",
            "/index.html",
        ] {
            let resp = router
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "GET {uri}");
            let body = String::from_utf8(
                to_bytes(resp.into_body(), 4 * 1024 * 1024)
                    .await
                    .unwrap()
                    .to_vec(),
            )
            .unwrap();
            if uri == "/panel" || uri == "/panel.html" {
                assert!(
                    body.contains("60s Interactive Tour"),
                    "{uri} missing tour button"
                );
                assert!(body.contains("panel.js"), "{uri} missing panel.js");
                assert!(
                    !body.contains("onclick="),
                    "{uri} violates CSP with inline onclick"
                );
            } else if uri == "/index.html" {
                assert!(
                    body.contains("href=\"/panel\""),
                    "index.html missing /panel link"
                );
            } else if uri == "/panel.js" {
                assert!(body.contains("TOUR_STEPS"), "panel.js missing TOUR_STEPS");
                assert!(
                    body.contains("selfware mobile pair --qr"),
                    "panel.js missing Sovereign Device Mesh tour card"
                );
                assert!(
                    body.contains("Re-route Tier"),
                    "panel.js missing Re-route Tier control"
                );
                assert!(
                    body.contains("/api/workspace"),
                    "panel.js missing session bootstrap"
                );
            }
        }

        // Disk dev override path (`src/evolve/web`) also serves `/panel` cleanly
        let disk_web_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/evolve/web");
        let disk_router = super::super::with_web_fallback(server.router(), &disk_web_dir);
        let disk_resp = disk_router
            .oneshot(
                Request::builder()
                    .uri("/panel")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(disk_resp.status(), StatusCode::OK);
    }
}
