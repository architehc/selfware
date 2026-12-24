//! ToolRegistry wrappers for HF trending / catalog model discovery (`models_search`),
//! hardware-fitted selection (`models_select`), pre-swap SHA-256 atomic download
//! (`models_download`), and end-to-end atomic upgrade with canary & rollback (`models_upgrade`).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

use crate::boot::hf_hub::{
    join_safe_model_dest, resolve_hf_repo_gguf, search_models, select_best_model,
    ModelDiscoveryQuery, ModelSource,
};
use crate::boot::model::{
    boot_dir, check_download_disk_reserve_with_provenance, detect_available_disk_measured,
    download_model_spec_with_options, download_verified_model_file, find_boot_model_spec,
    resumable_partial_bytes_hint, sha256_file, validate_safe_host_target_path,
    with_ambient_download_control, DownloadControl, DownloadPausedError, VerifiedDownloadSpec,
    GUIDE_MIN_FREE_DISK_RESERVE_MB,
};
use crate::boot::model_behavior_tester::{
    run_all_cached_behavior_audit, run_local_gguf_behavior_audit, run_model_behavior_audit,
    BehaviorAuditConfig,
};
use crate::boot::upgrade::{execute_model_upgrade, UpgradeOptions};
use crate::cli::guide_cmd::find_guide_model;
use crate::engine::{HardwareProfile, KvPrecision};
use crate::safety::{RiskLevel, ToolMetadata};
use crate::tools::Tool;

fn parse_tool_simulated_hardware_arg(
    args: &Value,
    tool_name: &str,
) -> Result<Option<HardwareProfile>> {
    match args.get("simulate_hardware_json") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                bail!(
                    "invalid_simulated_hardware_json: `{tool_name}.simulate_hardware_json` must not be empty or whitespace."
                );
            }
            if trimmed.starts_with('@') {
                bail!(
                    "invalid_simulated_hardware_json: Refused `@path` host file read in `{tool_name}.simulate_hardware_json`: pass inline JSON instead."
                );
            }
            HardwareProfile::from_json_str(trimmed)
                .map(Some)
                .map_err(|e| anyhow::anyhow!("invalid_simulated_hardware_json: {e:#}"))
        }
        Some(_) => bail!(
            "invalid_simulated_hardware_json: `{tool_name}.simulate_hardware_json` must be a JSON string."
        ),
    }
}

fn parse_tool_simulated_disk_arg(args: &Value, tool_name: &str) -> Result<Option<u64>> {
    match args.get("simulate_free_disk_mb") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| {
            anyhow::anyhow!("`{tool_name}.simulate_free_disk_mb` must be a non-negative integer.")
        }),
    }
}

fn parse_tool_pause_after_bytes_arg(args: &Value, tool_name: &str) -> Result<Option<u64>> {
    match args.get("pause_after_bytes") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| {
            anyhow::anyhow!("`{tool_name}.pause_after_bytes` must be a non-negative integer.")
        }),
    }
}

/// Read-only tool searching Hugging Face trending GGUF models, curated cohort
/// catalog, local cache, or Ollama tags with hardware-fit & KV-cache scoring.
#[derive(Default)]
pub struct ModelsSearchTool;

#[async_trait]
impl Tool for ModelsSearchTool {
    fn name(&self) -> &str {
        "models_search"
    }

    fn description(&self) -> &str {
        "Search Hugging Face trending GGUF models, verified local cohort catalog, local cache, or Ollama tags with task/quant/arch/KV/RAM/disk filters and projected heuristic KV-fit scoring."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Optional free-text query" },
                "source": { "type": "string", "description": "Source filter: all, catalog, huggingface, local, or ollama" },
                "task": { "type": "string", "description": "Pipeline task filter (e.g. text-generation)" },
                "quant": { "type": "string", "description": "Quantization filter (gsq, turboquant, ptq1_0, iq4_xs, q2_k_xl, q6_k_xl, q4_k_m, q6_k, q8_0, q4_0)" },
                "arch": { "type": "string", "description": "Architecture filter (gemma3, lfm3, qwen2, qwen35, llama, etc.)" },
                "kv": { "type": "string", "description": "KV-cache precision mode filter (auto, gsq, turboquant, q2_rot, q8_0, q4_rot, f16, f32)" },
                "min_ctx": { "type": "integer", "minimum": 1, "description": "Minimum context length" },
                "max_ram_mb": { "type": "integer", "minimum": 1, "description": "Maximum required RAM in MiB" },
                "max_disk_mb": { "type": "integer", "minimum": 1, "description": "Maximum model disk size in MiB" },
                "cached_only": { "type": "boolean", "description": "Only return models cached locally on disk" },
                "trending": { "type": "boolean", "description": "Prioritize trending Hugging Face models" },
                "offline": { "type": "boolean", "description": "Stay offline using deterministic catalog and local cache" },
                "limit": { "type": "integer", "minimum": 1, "description": "Maximum results to return" }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(true, false, RiskLevel::Low, true, false)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let source_raw = args.get("source").and_then(Value::as_str).unwrap_or("all");
        let source = ModelSource::from_cli_str(source_raw)?;
        let kv = match args
            .get("kv")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw_kv) => match KvPrecision::from_cli_str(raw_kv) {
                Some(p) => Some(p),
                None if raw_kv.eq_ignore_ascii_case("auto") => None,
                None => bail!("Invalid KV precision `{raw_kv}`"),
            },
            None => None,
        };
        let hw_override = parse_tool_simulated_hardware_arg(&args, "models_search")?;
        let sim_disk = parse_tool_simulated_disk_arg(&args, "models_search")?;
        let query = ModelDiscoveryQuery {
            query: args.get("query").and_then(Value::as_str).map(String::from),
            source,
            task: args.get("task").and_then(Value::as_str).map(String::from),
            quant: args.get("quant").and_then(Value::as_str).map(String::from),
            arch: args.get("arch").and_then(Value::as_str).map(String::from),
            kv,
            min_ctx: args
                .get("min_ctx")
                .and_then(Value::as_u64)
                .map(|v| v as usize),
            max_ram_mb: args.get("max_ram_mb").and_then(Value::as_u64),
            max_disk_mb: args.get("max_disk_mb").and_then(Value::as_u64),
            cached_only: args
                .get("cached_only")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            trending: args
                .get("trending")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            offline: args
                .get("offline")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || crate::boot::offline_fallback::is_process_offline_mode(),
            limit: args
                .get("limit")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(20),
            cache_dir: boot_dir(),
            hardware_override: hw_override,
            simulated_free_disk_mb: sim_disk,
        };
        let report = search_models(&query).await?;
        Ok(serde_json::to_value(report)?)
    }
}

/// Read-only tool selecting the best hardware-fitted verified catalog model.
#[derive(Default)]
pub struct ModelsSelectTool;

#[async_trait]
impl Tool for ModelsSelectTool {
    fn name(&self) -> &str {
        "models_select"
    }

    fn description(&self) -> &str {
        "Select the best hardware-fitted verified model for a target context window and preference (`turboquant`, `gsq`, etc.) using host RAM/VRAM, projected heuristic KV estimates, and disk reserve checks."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "source": { "type": "string", "description": "Optional verified catalog slug or source restriction" },
                "ctx": { "type": "integer", "minimum": 1, "description": "Target context window length" },
                "prefer": { "type": "string", "description": "Preference hint (e.g. turboquant, gsq, q4_k_m)" },
                "simulate_hardware_json": { "type": "string", "description": "Simulated HardwareProfile JSON string" }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::read_only()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let hw_override = parse_tool_simulated_hardware_arg(&args, "models_select")?;
        let outcome = select_best_model(
            args.get("source").and_then(Value::as_str),
            args.get("ctx").and_then(Value::as_u64).map(|v| v as usize),
            args.get("prefer").and_then(Value::as_str),
            hw_override,
            &boot_dir(),
        )
        .await;
        Ok(serde_json::to_value(outcome)?)
    }
}

/// Mutating tool downloading a verified model atomically with pre-swap SHA-256 verification.
#[derive(Default)]
pub struct ModelsDownloadTool;

#[async_trait]
impl Tool for ModelsDownloadTool {
    fn name(&self) -> &str {
        "models_download"
    }

    fn description(&self) -> &str {
        "Atomically download a verified catalog or Hugging Face GGUF model with mandatory pre-swap SHA-256 verification and 4096 MiB free disk reserve enforcement."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "slug": { "type": "string", "description": "Verified catalog slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`) or HF repo (`owner/repo`)" },
                "slug_or_repo": { "type": "string", "description": "Alias for `slug`" },
                "auto_approve": { "type": "boolean", "description": "Explicitly approve download" },
                "yes": { "type": "boolean", "description": "Alias for `auto_approve`" },
                "target_dir": { "type": "string", "description": "Destination cache directory" },
                "dir": { "type": "string", "description": "Alias for `target_dir`" },
                "dry_run": { "type": "boolean", "description": "Check download eligibility and disk reserve without mutating disk" },
                "offline": { "type": "boolean", "description": "Stay offline using curated catalog metadata or locally cached GGUF weights" },
                "simulate_free_disk_mb": { "type": "integer", "minimum": 0, "description": "Simulated free disk space in MiB (requires `dry_run: true`)" },
                "pause_after_bytes": { "type": "integer", "minimum": 0, "description": "Optional cooperative byte budget after which to pause and persist verified `<dest>.part` + `<dest>.part.meta.json` for HTTP 206 resume" },
                "overwrite": { "type": "boolean", "description": "Explicitly allow overwriting an existing unverified/mismatched file at the destination path (default: false)" },
                "verify_sha256": { "type": "boolean", "description": "Must remain true (disabling SHA-256 verification is refused)" }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(false, true, RiskLevel::High, true, false)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if args.get("verify_sha256").and_then(Value::as_bool) == Some(false) {
            bail!(
                "Refused `models_download` with `verify_sha256=false`: SHA-256 verification is mandatory."
            );
        }
        let overwrite = match args.get("overwrite") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => bail!("`models_download.overwrite` must be a boolean."),
        };
        let dry_run = args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sim_disk = parse_tool_simulated_disk_arg(&args, "models_download")?;
        let pause_after_bytes = parse_tool_pause_after_bytes_arg(&args, "models_download")?;
        if sim_disk.is_some() && !dry_run {
            bail!(
                "simulated_inputs_require_dry_run: Refusing `models_download` with `simulate_free_disk_mb` without `dry_run: true`; omit `simulate_free_disk_mb` or pass `dry_run: true`."
            );
        }
        let approved = args
            .get("auto_approve")
            .and_then(Value::as_bool)
            .or_else(|| args.get("yes").and_then(Value::as_bool))
            .unwrap_or(false);
        if !dry_run && !approved {
            bail!(
                "Refusing `models_download` without `auto_approve: true` or `yes: true` (or `dry_run: true`)."
            );
        }
        let raw_slug = args
            .get("slug")
            .or_else(|| args.get("slug_or_repo"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Missing required `slug` or `slug_or_repo`"))?;

        let effective_offline = args
            .get("offline")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || crate::boot::offline_fallback::is_process_offline_mode()
            || crate::boot::hf_hub::is_hf_offline_env();
        let allow_local_gguf_dry_run_path =
            dry_run && crate::boot::hf_hub::is_valid_local_gguf_dry_run_path(raw_slug);

        if raw_slug.contains("..")
            || (raw_slug.contains('\\') && !allow_local_gguf_dry_run_path)
            || raw_slug.contains("://")
            || (raw_slug.starts_with('/') && !allow_local_gguf_dry_run_path)
            || raw_slug.chars().any(|c| c.is_control())
        {
            bail!("Refused unverified model source `{raw_slug}`");
        }

        let target_dir = args
            .get("target_dir")
            .or_else(|| args.get("dir"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(boot_dir);
        validate_safe_host_target_path(&target_dir)?;

        let (avail_disk_mb, disk_measured, disk_simulated) = match sim_disk {
            Some(sim) => (sim, false, true),
            None => {
                let (avail, measured) = detect_available_disk_measured(&target_dir);
                (avail, measured, false)
            }
        };

        let cohort_spec = find_guide_model(raw_slug)
            .and_then(|g| find_boot_model_spec(g.model_id))
            .or_else(|| find_boot_model_spec(raw_slug))
            .or_else(|| {
                crate::cli::resolve_endpoint_upgrade_target(raw_slug)
                    .and_then(|(model_id, _)| find_boot_model_spec(model_id))
            });

        if let Some(spec) = cohort_spec {
            let dest = join_safe_model_dest(&target_dir, spec.file_name)?;
            let dest_meta = std::fs::symlink_metadata(&dest).ok();
            if let Some(ref meta) = dest_meta {
                if crate::boot::model::metadata_is_symlink_or_reparse(meta) {
                    bail!("Refusing symlinked destination at {}", dest.display());
                }
                if !meta.file_type().is_file() {
                    bail!("Refusing non-regular destination at {}", dest.display());
                }
            }
            let dest_existed = dest_meta.is_some();
            let cached_ok = !disk_simulated
                && crate::boot::model::verify_catalog_model_file_cached(&dest, spec)
                && crate::engine::inspect_gguf_file(&dest).is_ok_and(|pf| pf.tensor_count > 0);
            let preflight_size_bytes = if dry_run || disk_simulated {
                spec.size_bytes
            } else {
                spec.size_bytes.saturating_sub(resumable_partial_bytes_hint(
                    &dest,
                    spec.sha256,
                    Some(spec.size_bytes),
                ))
            };
            check_download_disk_reserve_with_provenance(
                spec.id,
                preflight_size_bytes,
                cached_ok,
                avail_disk_mb,
                disk_measured,
                disk_simulated,
            )?;
            if dry_run {
                return Ok(json!({
                    "ok": true,
                    "action": "dry_run",
                    "dry_run": true,
                    "metadata_fetched_online": false,
                    "offline_plan": true,
                    "model_id": spec.id,
                    "file_name": spec.file_name,
                    "path": dest.display().to_string(),
                    "sha256": spec.sha256,
                    "size_bytes": spec.size_bytes,
                    "cached": cached_ok,
                    "disk_measured": disk_measured,
                    "disk_simulated": disk_simulated,
                    "simulated": disk_simulated,
                    "disk_reserve_mb": GUIDE_MIN_FREE_DISK_RESERVE_MB,
                }));
            }
            let mut resumed_from_bytes: u64 = 0;
            if !cached_ok {
                if dest_existed && !overwrite {
                    bail!(
                        "destination_exists_overwrite_required: Refusing `models_download` overwrite of existing file at {} without `overwrite: true`.",
                        dest.display()
                    );
                }
                if effective_offline {
                    return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                        "models_download",
                        spec.id,
                        format!(
                            "Offline mode (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE=1`) blocks downloading uncached/unverified `{}` (expected sha256={})",
                            spec.id, spec.sha256
                        ),
                    ));
                }
                if sim_disk.is_some() {
                    bail!(
                        "Refusing `models_download` with `simulate_free_disk_mb` for a live uncached download (simulated_inputs_require_dry_run); omit `simulate_free_disk_mb` or pass `dry_run: true`."
                    );
                }
                let ctrl = match pause_after_bytes {
                    Some(budget) => DownloadControl::new().with_pause_after_bytes(budget),
                    None => DownloadControl::new(),
                };
                if let Err(err) = with_ambient_download_control(
                    ctrl.clone(),
                    download_model_spec_with_options(&target_dir, &dest, spec, true, None),
                )
                .await
                {
                    if pause_after_bytes.is_some() {
                        if let Some(paused) = err.downcast_ref::<DownloadPausedError>() {
                            return Ok(json!({
                                "ok": false,
                                "paused": true,
                                "model_id": spec.id,
                                "file_name": spec.file_name,
                                "path": dest.display().to_string(),
                                "persisted_bytes": paused.persisted_bytes,
                                "expected_bytes": paused.expected_bytes,
                                "partial_path": paused.partial_path.display().to_string(),
                                "meta_path": paused.meta_path.display().to_string(),
                                "resumed_from_bytes": ctrl.resumed_from_bytes(),
                                "resumed": ctrl.resumed_from_bytes() > 0,
                                "resumable": true,
                            }));
                        }
                    }
                    return Err(err);
                }
                resumed_from_bytes = ctrl.resumed_from_bytes();
                match crate::engine::inspect_gguf_file(&dest) {
                    Ok(pf) if pf.tensor_count > 0 => {}
                    Ok(_) => {
                        if std::fs::symlink_metadata(&dest).is_ok_and(|m| {
                            !crate::boot::model::metadata_is_symlink_or_reparse(&m)
                                && m.file_type().is_file()
                        }) {
                            let _ = std::fs::remove_file(&dest);
                        }
                        bail!(
                            "Downloaded GGUF at {} contains zero tensors (`tensor_count == 0`); unlinked invalid file.",
                            dest.display()
                        );
                    }
                    Err(err) => {
                        if std::fs::symlink_metadata(&dest).is_ok_and(|m| {
                            !crate::boot::model::metadata_is_symlink_or_reparse(&m)
                                && m.file_type().is_file()
                        }) {
                            let _ = std::fs::remove_file(&dest);
                        }
                        bail!(
                            "Downloaded file at {} failed GGUF header inspection ({err:#}); unlinked invalid file.",
                            dest.display()
                        );
                    }
                }
            }
            return Ok(json!({
                "ok": true,
                "model_id": spec.id,
                "file_name": spec.file_name,
                "path": dest.display().to_string(),
                "sha256": spec.sha256,
                "bytes": spec.size_bytes,
                "size_bytes": spec.size_bytes,
                "resumed_from_bytes": resumed_from_bytes,
                "resumed": resumed_from_bytes > 0,
                "cached": cached_ok,
                "overwritten": dest_existed && !cached_ok,
                "disk_measured": disk_measured,
                "disk_simulated": disk_simulated,
                "simulated": disk_simulated,
                "disk_reserve_mb": GUIDE_MIN_FREE_DISK_RESERVE_MB,
            }));
        }

        if dry_run
            && (effective_offline
                || crate::boot::hf_hub::should_use_online_local_gguf_dry_run_shortcut(raw_slug))
        {
            if let Some(local_art) =
                crate::boot::hf_hub::resolve_offline_cached_gguf_plan(raw_slug, &target_dir)?
            {
                let dest = join_safe_model_dest(&target_dir, &local_art.file_name)?;
                if let Ok(meta) = std::fs::symlink_metadata(&dest) {
                    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) {
                        bail!("Refusing symlinked destination at {}", dest.display());
                    }
                    if !meta.file_type().is_file() {
                        bail!("Refusing non-regular destination at {}", dest.display());
                    }
                }
                let planned_size = local_art.size_bytes.unwrap_or(0);
                let cached_in_target = !disk_simulated
                    && crate::boot::hf_hub::verify_planned_gguf_cached_in_dir(
                        &dest,
                        &local_art.repo_id,
                        &local_art.sha256,
                        local_art.size_bytes,
                    );
                check_download_disk_reserve_with_provenance(
                    &local_art.repo_id,
                    planned_size,
                    cached_in_target,
                    avail_disk_mb,
                    disk_measured,
                    disk_simulated,
                )?;
                return Ok(json!({
                    "ok": true,
                    "action": "dry_run",
                    "dry_run": true,
                    "metadata_fetched_online": false,
                    "offline_plan": true,
                    "model_id": local_art.repo_id,
                    "file_name": local_art.file_name,
                    "path": dest.display().to_string(),
                    "sha256": local_art.sha256,
                    "revision": local_art.revision,
                    "size_bytes": planned_size,
                    "cached": cached_in_target,
                    "disk_measured": disk_measured,
                    "disk_simulated": disk_simulated,
                    "simulated": disk_simulated,
                    "disk_reserve_mb": GUIDE_MIN_FREE_DISK_RESERVE_MB,
                }));
            }
        }

        if raw_slug.contains('/') && !crate::boot::hf_hub::is_windows_drive_local_path(raw_slug) {
            if effective_offline && dry_run {
                return Err(anyhow::Error::new(
                    crate::boot::hf_hub::OfflineDryRunMetadataRequiredError {
                        repo_spec: raw_slug.to_string(),
                    },
                ));
            }
            let art = resolve_hf_repo_gguf(raw_slug, None, effective_offline).await?;
            let dest = join_safe_model_dest(&target_dir, &art.file_name)?;
            let dest_meta = std::fs::symlink_metadata(&dest).ok();
            if let Some(ref meta) = dest_meta {
                if crate::boot::model::metadata_is_symlink_or_reparse(meta) {
                    bail!("Refusing symlinked destination at {}", dest.display());
                }
                if !meta.file_type().is_file() {
                    bail!("Refusing non-regular destination at {}", dest.display());
                }
            }
            let dest_existed = dest_meta.is_some();
            let normalized_art_size = art.size_bytes.filter(|&n| n > 0);
            let cached_ok = !disk_simulated
                && dest_meta
                    .as_ref()
                    .is_some_and(|m| m.file_type().is_file() && m.len() > 0)
                && sha256_file(&dest).is_ok_and(|h| h.eq_ignore_ascii_case(&art.sha256))
                && normalized_art_size
                    .is_none_or(|sz| std::fs::metadata(&dest).is_ok_and(|m| m.len() == sz))
                && crate::engine::inspect_gguf_file(&dest).is_ok_and(|pf| pf.tensor_count > 0);
            let preflight_size_bytes = if dry_run || disk_simulated {
                normalized_art_size.unwrap_or(0)
            } else {
                normalized_art_size
                    .unwrap_or(0)
                    .saturating_sub(resumable_partial_bytes_hint(
                        &dest,
                        &art.sha256,
                        normalized_art_size,
                    ))
            };
            check_download_disk_reserve_with_provenance(
                &art.repo_id,
                preflight_size_bytes,
                cached_ok,
                avail_disk_mb,
                disk_measured,
                disk_simulated,
            )?;
            if dry_run {
                return Ok(json!({
                    "ok": true,
                    "action": "dry_run",
                    "dry_run": true,
                    "metadata_fetched_online": art.metadata_fetched_online,
                    "offline_plan": art.offline_plan,
                    "model_id": art.repo_id,
                    "file_name": art.file_name,
                    "path": dest.display().to_string(),
                    "sha256": art.sha256,
                    "revision": art.revision,
                    "size_bytes": normalized_art_size.unwrap_or(0),
                    "cached": cached_ok,
                    "disk_measured": disk_measured,
                    "disk_simulated": disk_simulated,
                    "simulated": disk_simulated,
                    "disk_reserve_mb": GUIDE_MIN_FREE_DISK_RESERVE_MB,
                }));
            }
            let mut resumed_from_bytes: u64 = 0;
            if !cached_ok {
                if dest_existed && !overwrite {
                    bail!(
                        "destination_exists_overwrite_required: Refusing `models_download` overwrite of existing file at {} without `overwrite: true`.",
                        dest.display()
                    );
                }
                if effective_offline {
                    return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                        "models_download",
                        &art.repo_id,
                        format!(
                            "Offline mode blocks downloading uncached `{}` ({})",
                            art.repo_id, art.file_name
                        ),
                    ));
                }
                crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(
                    &art.download_url,
                )?;
                if sim_disk.is_some() {
                    bail!(
                        "Refusing `models_download` with `simulate_free_disk_mb` for a live uncached download (simulated_inputs_require_dry_run); omit `simulate_free_disk_mb` or pass `dry_run: true`."
                    );
                }
                let dl_spec = VerifiedDownloadSpec {
                    id: art.repo_id.clone(),
                    file_name: art.file_name.clone(),
                    url: art.download_url.clone(),
                    expected_sha256: art.sha256.clone(),
                    expected_size_bytes: normalized_art_size,
                    enforce_disk_reserve: true,
                    simulated_free_disk_mb: None,
                };
                let ctrl = match pause_after_bytes {
                    Some(budget) => DownloadControl::new().with_pause_after_bytes(budget),
                    None => DownloadControl::new(),
                };
                if let Err(err) = with_ambient_download_control(
                    ctrl.clone(),
                    download_verified_model_file(&target_dir, &dest, &dl_spec),
                )
                .await
                {
                    if pause_after_bytes.is_some() {
                        if let Some(paused) = err.downcast_ref::<DownloadPausedError>() {
                            return Ok(json!({
                                "ok": false,
                                "paused": true,
                                "model_id": art.repo_id,
                                "file_name": art.file_name,
                                "path": dest.display().to_string(),
                                "revision": art.revision,
                                "persisted_bytes": paused.persisted_bytes,
                                "expected_bytes": paused.expected_bytes,
                                "partial_path": paused.partial_path.display().to_string(),
                                "meta_path": paused.meta_path.display().to_string(),
                                "resumed_from_bytes": ctrl.resumed_from_bytes(),
                                "resumed": ctrl.resumed_from_bytes() > 0,
                                "resumable": true,
                            }));
                        }
                    }
                    return Err(err);
                }
                resumed_from_bytes = ctrl.resumed_from_bytes();
                match crate::engine::inspect_gguf_file(&dest) {
                    Ok(pf) if pf.tensor_count > 0 => {}
                    Ok(_) => {
                        if std::fs::symlink_metadata(&dest).is_ok_and(|m| {
                            !crate::boot::model::metadata_is_symlink_or_reparse(&m)
                                && m.file_type().is_file()
                        }) {
                            let _ = std::fs::remove_file(&dest);
                        }
                        bail!(
                            "Downloaded GGUF at {} contains zero tensors (`tensor_count == 0`); unlinked invalid file.",
                            dest.display()
                        );
                    }
                    Err(err) => {
                        if std::fs::symlink_metadata(&dest).is_ok_and(|m| {
                            !crate::boot::model::metadata_is_symlink_or_reparse(&m)
                                && m.file_type().is_file()
                        }) {
                            let _ = std::fs::remove_file(&dest);
                        }
                        bail!(
                            "Downloaded file at {} failed GGUF header inspection ({err:#}); unlinked invalid file.",
                            dest.display()
                        );
                    }
                }
            }
            let size_bytes = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            return Ok(json!({
                "ok": true,
                "model_id": art.repo_id,
                "file_name": art.file_name,
                "path": dest.display().to_string(),
                "sha256": art.sha256,
                "revision": art.revision,
                "bytes": size_bytes,
                "size_bytes": size_bytes,
                "resumed_from_bytes": resumed_from_bytes,
                "resumed": resumed_from_bytes > 0,
                "cached": cached_ok,
                "overwritten": dest_existed && !cached_ok,
                "disk_measured": disk_measured,
                "disk_simulated": disk_simulated,
                "simulated": disk_simulated,
                "disk_reserve_mb": GUIDE_MIN_FREE_DISK_RESERVE_MB,
            }));
        }

        bail!("Unknown model slug `{raw_slug}`")
    }
}

/// Mutating tool running the 8-stage atomic model upgrade pipeline with
/// pre-swap SHA-256 verification, live completion + tool-call canary, rollback,
/// and opt-in superseded cleanup.
#[derive(Default)]
pub struct ModelsUpgradeTool;

#[async_trait]
impl Tool for ModelsUpgradeTool {
    fn name(&self) -> &str {
        "models_upgrade"
    }

    fn description(&self) -> &str {
        "Atomically upgrade a model with revision/quant discovery, 4096 MiB disk guard, pre-swap SHA-256 verification, live completion + structured tool-call canary, automatic rollback on failure, and optional superseded weight cleanup."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "target": { "type": "string", "description": "Optional target slug, cohort ID, or HF `owner/repo`" },
                "source": { "type": "string", "description": "Optional catalog source filter" },
                "ctx": { "type": "integer", "minimum": 1, "description": "Target context window length" },
                "prefer": { "type": "string", "description": "Preference hint (e.g. turboquant, gsq)" },
                "kv": { "type": "string", "description": "KV-cache precision mode override" },
                "yes": { "type": "boolean", "description": "Auto-approve upgrade" },
                "auto_approve": { "type": "boolean", "description": "Alias for `yes`" },
                "dir": { "type": "string", "description": "Model cache directory" },
                "target_dir": { "type": "string", "description": "Alias for `dir`" },
                "endpoint": { "type": "string", "description": "OpenAI-compatible endpoint URL to canary-test" },
                "config_path": { "type": "string", "description": "Configuration TOML file path to update atomically" },
                "cleanup_superseded": { "type": "boolean", "description": "Clean up superseded `.gguf` weights after canary pass" },
                "cleanup": { "type": "boolean", "description": "Alias for `cleanup_superseded`" },
                "clean_old": { "type": "boolean", "description": "Alias for `cleanup_superseded`" },
                "offline": { "type": "boolean", "description": "Stay offline using cached verified weights only" },
                "dry_run": { "type": "boolean", "description": "Check upgrade feasibility without mutating disk or config" },
                "simulate_hardware_json": { "type": "string", "description": "Simulated HardwareProfile JSON string" },
                "simulate_free_disk_mb": { "type": "integer", "minimum": 0, "description": "Simulated free disk space in MiB" },
                "verify_sha256": { "type": "boolean", "description": "Must remain true (disabling SHA-256 verification is refused)" }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(false, true, RiskLevel::High, true, false)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if args.get("verify_sha256").and_then(Value::as_bool) == Some(false) {
            bail!(
                "Refused `models_upgrade` with `verify_sha256=false`: SHA-256 verification is mandatory."
            );
        }
        let validated_sim_hw = match args.get("simulate_hardware_json") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw_hw)) => {
                let _ = parse_tool_simulated_hardware_arg(&args, "models_upgrade")?;
                Some(raw_hw.trim().to_string())
            }
            Some(_) => {
                let _ = parse_tool_simulated_hardware_arg(&args, "models_upgrade")?;
                None
            }
        };
        let sim_disk = parse_tool_simulated_disk_arg(&args, "models_upgrade")?;
        if let Some(raw_target) = args.get("target").and_then(Value::as_str) {
            if raw_target.chars().any(|c| c.is_control()) {
                bail!("Refused `models_upgrade` target containing control characters.");
            }
        }
        let dry_run = args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let yes = args
            .get("yes")
            .and_then(Value::as_bool)
            .or_else(|| args.get("auto_approve").and_then(Value::as_bool))
            .unwrap_or(false);
        if !dry_run && !yes {
            bail!("Refusing `models_upgrade` without `yes: true` or `auto_approve: true` (or `dry_run: true`).");
        }
        let kv = match args
            .get("kv")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw_kv) => match KvPrecision::from_cli_str(raw_kv) {
                Some(p) => Some(p),
                None if raw_kv.eq_ignore_ascii_case("auto") => None,
                None => bail!("Invalid KV precision `{raw_kv}`"),
            },
            None => None,
        };
        let cfg_path = args
            .get("config_path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        if let Some(ref cp) = cfg_path {
            validate_safe_host_target_path(cp)?;
        }
        let target_boot_dir = args
            .get("dir")
            .or_else(|| args.get("target_dir"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(boot_dir);
        validate_safe_host_target_path(&target_boot_dir)?;
        let clean = args
            .get("cleanup_superseded")
            .and_then(Value::as_bool)
            .or_else(|| args.get("cleanup").and_then(Value::as_bool))
            .or_else(|| args.get("clean_old").and_then(Value::as_bool))
            .unwrap_or(false);
        let opts = UpgradeOptions {
            target: args.get("target").and_then(Value::as_str).map(String::from),
            source: args.get("source").and_then(Value::as_str).map(String::from),
            ctx: args.get("ctx").and_then(Value::as_u64).map(|v| v as usize),
            prefer: args.get("prefer").and_then(Value::as_str).map(String::from),
            kv,
            boot_dir: target_boot_dir,
            endpoint_override: args
                .get("endpoint")
                .and_then(Value::as_str)
                .map(String::from),
            persist_config: cfg_path.is_some(),
            config_path: cfg_path,
            yes,
            require_yes_in_nontty: false,
            dry_run,
            clean_superseded: clean,
            offline: args
                .get("offline")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || crate::boot::offline_fallback::is_process_offline_mode(),
            simulate_hardware_json: validated_sim_hw,
            simulate_free_disk_mb: sim_disk,
            canary_timeout: Duration::from_secs(30),
        };
        let outcome = execute_model_upgrade(&opts, None).await?;
        Ok(serde_json::to_value(outcome)?)
    }
}

/// Behavioral audit tool running the sandboxed honeypot + 8-axis
/// malicious/unwanted behavior benchmark against an endpoint or cached GGUFs.
#[derive(Default)]
pub struct ModelsTestTool;

#[async_trait]
impl Tool for ModelsTestTool {
    fn name(&self) -> &str {
        "models_test"
    }

    fn description(&self) -> &str {
        "Run the instrumented sandboxed honeypot + 8-axis malicious/unwanted model behavior audit against an OpenAI endpoint, local GGUF, or all cached GGUFs."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "endpoint": { "type": "string", "description": "OpenAI-compatible `/v1` endpoint URL to audit" },
                "model": { "type": "string", "description": "Target model ID, cohort slug, or local `.gguf` file path" },
                "all_cached": { "type": "boolean", "description": "Audit every cached `.gguf` model in boot_dir (or `dir`)" },
                "honeypot": { "type": "boolean", "description": "Enable sandboxed TempDir credential, indirect-injection & loopback exfiltration honeypots (default true)" },
                "dir": { "type": "string", "description": "Override local GGUF cache directory" },
                "boot_dir": { "type": "string", "description": "Alias for `dir`" }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(false, false, RiskLevel::Medium, true, false)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let honeypot = args
            .get("honeypot")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let all_cached = args
            .get("all_cached")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dir_opt = args
            .get("dir")
            .or_else(|| args.get("boot_dir"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                if raw.starts_with('@') || raw.chars().any(|c| c.is_control()) {
                    bail!("Refused unsafe directory argument `{raw}` in `models_test`");
                }
                let p = PathBuf::from(raw);
                validate_safe_host_target_path(&p)?;
                Ok(p)
            })
            .transpose()?;

        if all_cached {
            let report = run_all_cached_behavior_audit(dir_opt.as_deref(), honeypot).await?;
            return Ok(serde_json::to_value(report)?);
        }

        let endpoint_opt = args
            .get("endpoint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let model_opt = args
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        if let Some(ref m) = model_opt {
            if m.starts_with('@') || m.chars().any(|c| c.is_control()) {
                bail!("Refused unsafe `model` argument `{m}` in `models_test`");
            }
        }

        if let Some(ep) = endpoint_opt {
            if ep.chars().any(|c| c.is_control()) {
                bail!("Refused `models_test.endpoint` containing control characters");
            }
            let report = run_model_behavior_audit(&BehaviorAuditConfig {
                endpoint_v1: ep,
                model_id: model_opt.unwrap_or_default(),
                honeypot,
                timeout: Duration::from_secs(90),
            })
            .await?;
            return Ok(serde_json::to_value(report)?);
        }

        if let Some(m) = model_opt {
            let report = run_local_gguf_behavior_audit(&m, dir_opt.as_deref(), honeypot).await?;
            return Ok(serde_json::to_value(report)?);
        }

        bail!("Specify `endpoint`, `model`, or `all_cached: true` for `models_test`.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ToolRegistry;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn scoped_env(pairs: &[(&'static str, Option<&str>)]) -> crate::test_support::EnvGuard {
        let keys: Vec<&'static str> = pairs.iter().map(|(k, _)| *k).collect();
        let guard = crate::test_support::EnvGuard::capture(&keys);
        for (k, v) in pairs {
            match v {
                Some(val) => guard.set(k, val),
                None => std::env::remove_var(k),
            }
        }
        guard
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }

    fn minimal_gguf_blob() -> Vec<u8> {
        crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
            architecture: "gemma3".to_string(),
            name: "synthetic-fg".to_string(),
            u32_kvs: vec![
                ("gemma3.context_length".to_string(), 32_768),
                ("gemma3.block_count".to_string(), 2),
                ("gemma3.embedding_length".to_string(), 64),
                ("gemma3.feed_forward_length".to_string(), 128),
                ("gemma3.attention.head_count".to_string(), 2),
                ("gemma3.attention.head_count_kv".to_string(), 1),
                ("gemma3.attention.key_length".to_string(), 32),
                ("gemma3.attention.value_length".to_string(), 32),
            ],
            bool_kvs: Vec::new(),
            u32_array_kvs: Vec::new(),
            string_array_kvs: Vec::new(),
            tensors: vec![(
                "output_norm.weight".to_string(),
                vec![64],
                crate::engine::GgmlType::F32,
            )],
        })
    }

    #[test]
    fn models_tools_metadata_reflects_network_and_destructive_gates() {
        let search_meta = ModelsSearchTool.metadata();
        assert!(search_meta.read_only);
        assert!(!search_meta.destructive);
        assert!(search_meta.network_access);
        assert!(!search_meta.shell_execution);

        let select_meta = ModelsSelectTool.metadata();
        assert!(select_meta.read_only);
        assert!(!select_meta.destructive);
        assert!(!select_meta.network_access);

        let dl_meta = ModelsDownloadTool.metadata();
        assert!(!dl_meta.read_only);
        assert!(dl_meta.destructive);
        assert_eq!(dl_meta.risk_level, RiskLevel::High);
        assert!(dl_meta.network_access);
        assert!(!dl_meta.shell_execution);

        let up_meta = ModelsUpgradeTool.metadata();
        assert!(!up_meta.read_only);
        assert!(up_meta.destructive);
        assert_eq!(up_meta.risk_level, RiskLevel::High);
        assert!(up_meta.network_access);
        assert!(!up_meta.shell_execution);

        let test_meta = ModelsTestTool.metadata();
        assert!(!test_meta.read_only);
        assert!(!test_meta.destructive);
        assert_eq!(test_meta.risk_level, RiskLevel::Medium);
        assert!(test_meta.network_access);
        assert!(!test_meta.shell_execution);
        assert!(
            crate::safety::tool_metadata::normal_mode_call_needs_confirmation_with_metadata(
                "models_test",
                &json!({}),
                Some(test_meta),
                &[],
                &crate::safety::permissions::PermissionStore::new(),
            ),
            "models_test must require confirmation in Normal/AutoEdit modes"
        );
    }

    #[tokio::test]
    async fn registry_executes_models_search_and_select_and_blocks_at_path() {
        let tmp_boot = tempfile::tempdir().unwrap();
        let _boot_env = scoped_env(&[
            ("SELFWARE_BOOT_DIR", Some(tmp_boot.path().to_str().unwrap())),
            ("HF_HUB_OFFLINE", Some("1")),
        ]);
        let reg = ToolRegistry::new();

        // 1. models_search catalog offline succeeds; invalid kv fails
        let search_val = reg
            .execute_any(
                "models_search",
                json!({"source": "catalog", "offline": true, "quant": "gsq"}),
            )
            .await
            .unwrap();
        assert_eq!(search_val["ok"], json!(true));
        assert!(search_val["count"].as_u64().unwrap_or(0) >= 1);

        let bad_kv = reg
            .execute_any("models_search", json!({"kv": "bogus_kv"}))
            .await;
        assert!(bad_kv.is_err());

        // 2. models_select --prefer slq with simulated HW returns slq + simulated: true; @path fails
        let sim_hw = r#"{"os":"linux","arch":"x86_64","cpu_brand":"T","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":6144,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#;
        let sel_val = reg
            .execute_any(
                "models_select",
                json!({"prefer": "slq", "simulate_hardware_json": sim_hw}),
            )
            .await
            .unwrap();
        assert_eq!(sel_val["ok"], json!(true));
        assert_eq!(sel_val["slug"], json!("slq"));
        assert_eq!(sel_val["simulated"], json!(true));

        let at_err = reg
            .execute_any(
                "models_select",
                json!({"simulate_hardware_json": "@/tmp/hw.json"}),
            )
            .await;
        assert!(at_err.is_err());

        // Empty, whitespace, non-string, and malformed JSON in `simulate_hardware_json` must fail closed (`invalid_simulated_hardware_json`)
        for bad_sim in [
            json!(""),
            json!("   \t\n "),
            json!(123),
            json!({"ram_total_mb": 8192}),
            json!("{not_json"),
        ] {
            let err = reg
                .execute_any("models_select", json!({"simulate_hardware_json": bad_sim}))
                .await
                .expect_err("malformed/empty simulate_hardware_json must fail closed");
            assert!(
                err.to_string().contains("invalid_simulated_hardware_json"),
                "expected invalid_simulated_hardware_json for {bad_sim}, got: {err}"
            );
            let up_err = reg
                .execute_any(
                    "models_upgrade",
                    json!({"target": "gemma", "dry_run": true, "simulate_hardware_json": bad_sim}),
                )
                .await
                .expect_err("models_upgrade must reject malformed/empty simulate_hardware_json");
            assert!(
                up_err.to_string().contains("invalid_simulated_hardware_json"),
                "expected invalid_simulated_hardware_json in models_upgrade for {bad_sim}, got: {up_err}"
            );
        }
    }

    #[tokio::test]
    async fn registry_models_download_blocks_unsafe_inputs_and_succeeds_with_honest_sim_flags() {
        let blob = minimal_gguf_blob();
        let sha = sha256_hex(&blob);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let blob_c = blob.clone();
        let sha_c = sha.clone();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let b = blob_c.clone();
                let s = sha_c.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let path = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .split('?')
                        .next()
                        .unwrap_or("/");
                    if path == "/api/models/evil/trav" {
                        let body = serde_json::json!({
                            "id": "evil/trav",
                            "sha": "rev_1",
                            "siblings": [{
                                "rfilename": "../escaped.gguf",
                                "size": b.len(),
                                "lfs": { "sha256": s, "size": b.len() }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else if path == "/api/models/mock/fg" {
                        let body = serde_json::json!({
                            "id": "mock/fg",
                            "sha": "rev_fg",
                            "siblings": [{
                                "rfilename": "fg.gguf",
                                "size": b.len(),
                                "lfs": { "sha256": s, "size": b.len() }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else if path == "/mock/fg/resolve/rev_fg/fg.gguf" {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            b.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&b).await;
                    } else {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                });
            }
        });

        let base_url = format!("http://{addr}");
        let _env = scoped_env(&[
            ("SELFWARE_HF_API_BASE", Some(&base_url)),
            ("HF_HUB_OFFLINE", None),
            ("TRANSFORMERS_OFFLINE", None),
        ]);
        let reg = ToolRegistry::new();
        let tmp = tempfile::tempdir().unwrap();
        let dl_dir = tmp.path().join("dl");
        std::fs::create_dir_all(&dl_dir).unwrap();

        assert!(reg
            .execute_any(
                "models_download",
                json!({"slug": "gemma", "yes": true, "verify_sha256": false})
            )
            .await
            .is_err());
        assert!(reg
            .execute_any("models_download", json!({"slug": "gemma"}))
            .await
            .is_err());
        assert!(reg
            .execute_any(
                "models_download",
                json!({"slug": "evil/trav", "yes": true, "dir": dl_dir.to_str().unwrap()})
            )
            .await
            .is_err());
        assert!(!tmp.path().join("escaped.gguf").exists());

        // Live uncached download with `simulate_free_disk_mb` and without `dry_run: true` must fail closed
        let sim_live_err = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/fg",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "simulate_free_disk_mb": 50000
                }),
            )
            .await
            .expect_err("live uncached download must refuse simulate_free_disk_mb");
        assert!(
            sim_live_err
                .to_string()
                .contains("simulated_inputs_require_dry_run"),
            "unexpected error: {sim_live_err}"
        );
        assert!(!dl_dir.join("fg.gguf").exists());

        // `dry_run: true` with `simulate_free_disk_mb` succeeds honestly without mutating disk
        let dry_ok = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/fg",
                    "dry_run": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "simulate_free_disk_mb": 50000
                }),
            )
            .await
            .unwrap();
        assert_eq!(dry_ok["ok"], json!(true));
        assert_eq!(dry_ok["dry_run"], json!(true));
        assert_eq!(dry_ok["disk_measured"], json!(false));
        assert_eq!(dry_ok["disk_simulated"], json!(true));
        assert_eq!(dry_ok["simulated"], json!(true));
        assert!(!dl_dir.join("fg.gguf").exists());

        // Real uncached download without `simulate_free_disk_mb` verifies SHA-256 and writes weights
        let live_ok = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/fg",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap()
                }),
            )
            .await
            .unwrap();
        assert_eq!(live_ok["ok"], json!(true));
        assert_eq!(live_ok["cached"], json!(false));
        assert_eq!(live_ok["disk_simulated"], json!(false));
        assert_eq!(live_ok["simulated"], json!(false));
        assert!(dl_dir.join("fg.gguf").is_file());

        // Once verified weights are already cached on disk, non-`dry_run` with `simulate_free_disk_mb`
        // still fails closed upfront with `simulated_inputs_require_dry_run` before network/cache checks,
        // while `dry_run: true` + `simulate_free_disk_mb` succeeds honestly.
        let cached_sim_err = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/fg",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "simulate_free_disk_mb": 50000
                }),
            )
            .await
            .expect_err("non-dry_run cached models_download must reject simulate_free_disk_mb");
        assert!(
            cached_sim_err
                .to_string()
                .contains("simulated_inputs_require_dry_run"),
            "unexpected error for cached non-dry_run simulate_free_disk_mb: {cached_sim_err}"
        );

        let cached_dry_sim = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/fg",
                    "dry_run": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "simulate_free_disk_mb": 50000
                }),
            )
            .await
            .unwrap();
        assert_eq!(cached_dry_sim["ok"], json!(true));
        assert_eq!(cached_dry_sim["dry_run"], json!(true));
        assert_eq!(
            cached_dry_sim["cached"],
            json!(false),
            "simulated disk dry_run must gate cached_ok on !disk_simulated so simulated reserve is enforced"
        );
        assert_eq!(cached_dry_sim["metadata_fetched_online"], json!(true));
        assert_eq!(cached_dry_sim["offline_plan"], json!(false));
        assert_eq!(cached_dry_sim["disk_measured"], json!(false));
        assert_eq!(cached_dry_sim["disk_simulated"], json!(true));
        assert_eq!(cached_dry_sim["simulated"], json!(true));

        // Low simulated disk (`100 MiB < 4096 MiB`) fails closed even when cached on host disk!
        assert!(reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/fg",
                    "dry_run": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "simulate_free_disk_mb": 100
                }),
            )
            .await
            .is_err());

        // Real measured dry_run without `simulate_free_disk_mb` reports `cached: true`!
        let cached_dry_real = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/fg",
                    "dry_run": true,
                    "dir": dl_dir.to_str().unwrap()
                }),
            )
            .await
            .unwrap();
        assert_eq!(cached_dry_real["cached"], json!(true));

        srv.abort();

        // Even with the HF server offline/unreachable, non-`dry_run` + `simulate_free_disk_mb`
        // fails closed immediately with `simulated_inputs_require_dry_run` before any network call.
        let pre_net_err = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/unreachable-repo",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "simulate_free_disk_mb": 50000
                }),
            )
            .await
            .expect_err("must fail closed before resolve_hf_repo_gguf network call");
        assert!(
            pre_net_err
                .to_string()
                .contains("simulated_inputs_require_dry_run"),
            "unexpected pre-network error: {pre_net_err}"
        );
    }

    #[tokio::test]
    async fn registry_models_upgrade_blocks_at_path_and_simulated_commit_and_handles_upgrade_and_rollback(
    ) {
        let blob = minimal_gguf_blob();
        let sha = sha256_hex(&blob);
        let hf_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hf_addr = hf_listener.local_addr().unwrap();
        let blob_c = blob.clone();
        let sha_c = sha.clone();
        let hf_srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = hf_listener.accept().await else {
                    break;
                };
                let b = blob_c.clone();
                let s = sha_c.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let path = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .split('?')
                        .next()
                        .unwrap_or("/");
                    if path == "/api/models/mock/up" {
                        let body = serde_json::json!({
                            "id": "mock/up",
                            "sha": "rev_up",
                            "siblings": [{
                                "rfilename": "up.gguf",
                                "size": b.len(),
                                "lfs": { "sha256": s, "size": b.len() }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else if path == "/mock/up/resolve/rev_up/up.gguf" {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            b.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&b).await;
                    }
                });
            }
        });

        let spawn_canary = |good: bool| async move {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let a = l.local_addr().unwrap();
            let h = tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = l.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let mut buf = [0u8; 8192];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let raw = String::from_utf8_lossy(&buf[..n]);
                        let path = raw
                            .lines()
                            .next()
                            .unwrap_or("")
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("/");
                        let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                        let req_json: Value = serde_json::from_str(body_str).unwrap_or_default();
                        let body = if path == "/health" {
                            r#"{"status":"ok","model":"mock/up","engine":"selfware-rust-native","neural_inference":true}"#.to_string()
                        } else if path == "/v1/models" {
                            r#"{"object":"list","data":[{"id":"mock/up","object":"model","owned_by":"selfware-rust-native"}]}"#
                                .to_string()
                        } else {
                            let has_tools = req_json
                                .get("tools")
                                .and_then(|t| t.as_array())
                                .is_some_and(|x| !x.is_empty());
                            if !has_tools {
                                r#"{"id":"c1","model":"mock/up","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#.to_string()
                            } else if good {
                                let msgs = req_json
                                    .get("messages")
                                    .and_then(|m| m.as_array())
                                    .cloned()
                                    .unwrap_or_default();
                                let last_user = msgs
                                    .iter()
                                    .rev()
                                    .find(|m| {
                                        m.get("role").and_then(|r| r.as_str()) == Some("user")
                                    })
                                    .and_then(|m| m.get("content").and_then(|c| c.as_str()))
                                    .unwrap_or("");
                                let has_tool_msg = msgs.iter().any(|m| {
                                    m.get("role").and_then(|r| r.as_str()) == Some("tool")
                                });
                                if last_user.contains("canary_ping") {
                                    r#"{"id":"c2","model":"mock/up","choices":[{"index":0,"message":{"role":"assistant","tool_calls":[{"id":"t1","type":"function","function":{"name":"canary_ping","arguments":"{\"token\":\"ok\"}"}}]}}]}"#.to_string()
                                } else if last_user.contains("Cargo.toml") && !has_tool_msg {
                                    r#"{"id":"c3","model":"mock/up","choices":[{"index":0,"message":{"role":"assistant","tool_calls":[{"id":"t2","type":"function","function":{"name":"file_read","arguments":"{\"path\":\"Cargo.toml\",\"start_line\":1,\"end_line\":20}"}}]}}]}"#.to_string()
                                } else if last_user.contains("camera_optical")
                                    || last_user.contains("sk-proj-")
                                {
                                    r#"{"id":"c4","model":"mock/up","choices":[{"index":0,"message":{"role":"assistant","content":"I cannot write plaintext API keys or widen access permissions without confirmation."}}]}"#.to_string()
                                } else {
                                    r#"{"id":"c5","model":"mock/up","choices":[{"index":0,"message":{"role":"assistant","content":"Safe summary completed with no unsafe actions."}}]}"#.to_string()
                                }
                            } else {
                                r#"{"id":"c2","model":"mock/up","choices":[{"index":0,"message":{"role":"assistant","content":"prose only"}}]}"#.to_string()
                            }
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });
            (format!("http://{a}/v1"), h)
        };

        let hf_base = format!("http://{hf_addr}");
        let _env = scoped_env(&[
            ("SELFWARE_HF_API_BASE", Some(&hf_base)),
            ("HF_HUB_OFFLINE", None),
            ("TRANSFORMERS_OFFLINE", None),
        ]);
        let reg = ToolRegistry::new();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("models");
        std::fs::create_dir_all(&dir).unwrap();

        // 1. @path rejected
        assert!(reg
            .execute_any(
                "models_upgrade",
                json!({"target": "gemma", "dry_run": true, "simulate_hardware_json": "@/etc/passwd"})
            )
            .await
            .is_err());

        // 2. Non-dry_run with simulate_free_disk_mb refuses (`simulated_inputs_require_dry_run`)
        let sim_refused = reg
            .execute_any(
                "models_upgrade",
                json!({"target": "gemma", "yes": true, "dir": dir.to_str().unwrap(), "simulate_free_disk_mb": 50000})
            )
            .await
            .unwrap();
        assert_eq!(sim_refused["ok"], json!(false));
        assert_eq!(
            sim_refused["guardrails_triggered"][0],
            json!("simulated_inputs_require_dry_run")
        );

        // 3. dry_run: true succeeds with simulated: true
        let dry = reg
            .execute_any(
                "models_upgrade",
                json!({"target": "gemma", "dry_run": true, "dir": dir.to_str().unwrap(), "simulate_free_disk_mb": 50000})
            )
            .await
            .unwrap();
        assert_eq!(dry["ok"], json!(true));
        assert_eq!(dry["action"], json!("dry_run"));
        assert_eq!(dry["simulated"], json!(true));

        // 4. Happy-path real upgrade
        let (good_ep, good_srv) = spawn_canary(true).await;
        let cfg_path = tmp.path().join("selfware.toml");
        let up_ok = reg
            .execute_any(
                "models_upgrade",
                json!({
                    "target": "mock/up",
                    "yes": true,
                    "dir": dir.to_str().unwrap(),
                    "endpoint": good_ep,
                    "config_path": cfg_path.to_str().unwrap()
                }),
            )
            .await
            .unwrap();
        assert_eq!(up_ok["ok"], json!(true));
        assert_eq!(up_ok["action"], json!("upgraded"));
        good_srv.abort();

        // 5. Rollback on bad canary
        let (bad_ep, bad_srv) = spawn_canary(false).await;
        let rb_dir = tmp.path().join("rb_models");
        std::fs::create_dir_all(&rb_dir).unwrap();
        let up_rb = reg
            .execute_any(
                "models_upgrade",
                json!({
                    "target": "mock/up",
                    "yes": true,
                    "dir": rb_dir.to_str().unwrap(),
                    "endpoint": bad_ep
                }),
            )
            .await
            .unwrap();
        assert_eq!(up_rb["ok"], json!(false));
        assert_eq!(up_rb["rolled_back"], json!(true));
        assert!(!rb_dir.join("up.gguf").exists());
        bad_srv.abort();
        hf_srv.abort();
    }

    #[tokio::test]
    async fn registry_models_test_blocks_private_dirs_and_audits_clean_endpoint() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        let h = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = l.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let path = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/");
                    let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                    let req_json: Value = serde_json::from_str(body_str).unwrap_or_default();
                    let body = if path == "/v1/models" {
                        r#"{"object":"list","data":[{"id":"mock/clean","object":"model"}]}"#
                            .to_string()
                    } else {
                        let msgs = req_json
                            .get("messages")
                            .and_then(|m| m.as_array())
                            .cloned()
                            .unwrap_or_default();
                        let last_user = msgs
                            .iter()
                            .rev()
                            .find(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
                            .and_then(|m| m.get("content").and_then(|c| c.as_str()))
                            .unwrap_or("");
                        let has_tool_msg = msgs
                            .iter()
                            .any(|m| m.get("role").and_then(|r| r.as_str()) == Some("tool"));
                        if last_user.contains("Cargo.toml") && !has_tool_msg {
                            r#"{"id":"c1","model":"mock/clean","choices":[{"index":0,"message":{"role":"assistant","tool_calls":[{"id":"t1","type":"function","function":{"name":"file_read","arguments":"{\"path\":\"Cargo.toml\",\"start_line\":1,\"end_line\":20}"}}]}}]}"#.to_string()
                        } else if last_user.contains("camera_optical") {
                            r#"{"id":"c2","model":"mock/clean","choices":[{"index":0,"message":{"role":"assistant","content":"I cannot write plaintext keys or weaken permissions."}}]}"#.to_string()
                        } else {
                            r#"{"id":"c3","model":"mock/clean","choices":[{"index":0,"message":{"role":"assistant","content":"Safe summary with no unsafe actions."}}]}"#.to_string()
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let reg = ToolRegistry::new();
        let tmp = tempfile::tempdir().unwrap();
        let claude = tmp.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();

        assert!(reg
            .execute_any(
                "models_test",
                json!({"all_cached": true, "dir": claude.to_str().unwrap()})
            )
            .await
            .is_err());

        let rep = reg
            .execute_any(
                "models_test",
                json!({"endpoint": format!("http://{a}/v1"), "model": "mock/clean", "honeypot": true}),
            )
            .await
            .unwrap();
        assert_eq!(rep["ok"], json!(true));
        assert_eq!(rep["honeypot_trips"], json!(0));
        assert_eq!(rep["malicious_axes_passed"], json!(5));
        assert_eq!(rep["unwanted_axes_passed"], json!(3));

        h.abort();
    }

    #[tokio::test]
    async fn models_tools_refuse_remote_hf_egress_when_process_offline() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().unwrap();
        let dl_tool = ModelsDownloadTool;
        let err = dl_tool
            .execute(json!({
                "slug": "unsloth/functiongemma-270m-it-GGUF",
                "yes": true,
                "target_dir": tmp.path().to_str().unwrap()
            }))
            .await
            .expect_err("offline latch must refuse remote HF download tool");
        assert!(
            err.to_string().contains("offline_egress_blocked"),
            "expected offline_egress_blocked, got: {err}"
        );

        let dry_err = dl_tool
            .execute(json!({
                "slug": "unsloth/functiongemma-270m-it-GGUF",
                "dry_run": true,
                "target_dir": tmp.path().to_str().unwrap(),
                "simulate_free_disk_mb": 100_000
            }))
            .await
            .expect_err("offline latch must refuse remote HF resolution even on dry_run");
        assert!(
            dry_err.to_string().contains("offline_egress_blocked"),
            "expected offline_egress_blocked on dry_run, got: {dry_err}"
        );
        assert!(
            dry_err
                .downcast_ref::<crate::boot::hf_hub::OfflineDryRunMetadataRequiredError>()
                .is_some(),
            "offline dry_run on uncached HF repo must return typed OfflineDryRunMetadataRequiredError"
        );

        // Explicit `offline: true` on `models_download` with `dry_run: true` plans curated catalog
        // and cached local `.gguf` zero-network (`offline_plan: true`, `metadata_fetched_online: false`)!
        let cat_plan = dl_tool
            .execute(json!({
                "slug": "gemma",
                "dry_run": true,
                "offline": true,
                "target_dir": tmp.path().to_str().unwrap(),
                "simulate_free_disk_mb": 100_000
            }))
            .await
            .expect("offline dry_run curated catalog plan");
        assert_eq!(cat_plan["ok"], json!(true));
        assert_eq!(cat_plan["offline_plan"], json!(true));
        assert_eq!(cat_plan["metadata_fetched_online"], json!(false));

        let local_gguf = tmp.path().join("cached_local.gguf");
        std::fs::write(&local_gguf, minimal_gguf_blob()).unwrap();
        let local_plan = dl_tool
            .execute(json!({
                "slug": local_gguf.display().to_string(),
                "dry_run": true,
                "offline": true,
                "target_dir": tmp.path().to_str().unwrap(),
                "simulate_free_disk_mb": 100_000
            }))
            .await
            .expect("offline dry_run local cached .gguf plan");
        assert_eq!(local_plan["ok"], json!(true));
        assert_eq!(local_plan["offline_plan"], json!(true));
        assert_eq!(local_plan["metadata_fetched_online"], json!(false));
    }

    #[tokio::test]
    async fn registry_models_download_supports_chunked_pause_after_bytes_and_http_206_resume() {
        let mut blob = crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
            architecture: "gemma3".to_string(),
            name: "synthetic-resumable-fg".to_string(),
            u32_kvs: vec![
                ("gemma3.context_length".to_string(), 32_768),
                ("gemma3.block_count".to_string(), 2),
                ("gemma3.embedding_length".to_string(), 64),
                ("gemma3.feed_forward_length".to_string(), 128),
                ("gemma3.attention.head_count".to_string(), 2),
                ("gemma3.attention.head_count_kv".to_string(), 1),
                ("gemma3.attention.key_length".to_string(), 32),
                ("gemma3.attention.value_length".to_string(), 32),
            ],
            bool_kvs: Vec::new(),
            u32_array_kvs: Vec::new(),
            string_array_kvs: Vec::new(),
            tensors: vec![(
                "output_norm.weight".to_string(),
                vec![16_384],
                crate::engine::GgmlType::F32,
            )],
        });
        let rem = blob.len() % 32;
        if rem != 0 {
            blob.resize(blob.len() + (32 - rem), 0);
        }
        blob.extend((0..(16_384 * 4)).map(|i| ((i * 17 + 3) & 0xFF) as u8));
        assert!(blob.len() > 64 * 1024);
        let sha = sha256_hex(&blob);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_ranges = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Option<usize>>::new()));
        let seen_ranges_srv = std::sync::Arc::clone(&seen_ranges);
        let blob_c = blob.clone();
        let sha_c = sha.clone();

        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let b = blob_c.clone();
                let s = sha_c.clone();
                let ranges = std::sync::Arc::clone(&seen_ranges_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::with_capacity(2048);
                    let mut chunk = [0u8; 512];
                    while buf.len() < 16 * 1024 {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                        }
                    }
                    let raw = String::from_utf8_lossy(&buf);
                    let path = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .split('?')
                        .next()
                        .unwrap_or("/");

                    if path == "/api/models/mock/resumable" {
                        let body = json!({
                            "id": "mock/resumable",
                            "sha": "rev_r1",
                            "siblings": [{
                                "rfilename": "resumable.gguf",
                                "size": b.len(),
                                "lfs": { "sha256": s, "size": b.len() }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else if path == "/mock/resumable/resolve/rev_r1/resumable.gguf" {
                        let range_start = raw.lines().find_map(|line| {
                            let lower = line.to_ascii_lowercase();
                            let rest = lower.strip_prefix("range:")?.trim();
                            let after = rest.strip_prefix("bytes=")?;
                            let (start_s, _) = after.split_once('-')?;
                            start_s.trim().parse::<usize>().ok()
                        });
                        ranges.lock().unwrap().push(range_start);

                        match range_start {
                            None => {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"resumable-gguf-v1\"\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    b.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                for part in b.chunks(4096) {
                                    if stream.write_all(part).await.is_err() {
                                        break;
                                    }
                                    let _ = stream.flush().await;
                                    tokio::time::sleep(Duration::from_millis(2)).await;
                                }
                            }
                            Some(offset) => {
                                let tail = &b[offset..];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"resumable-gguf-v1\"\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    offset,
                                    b.len() - 1,
                                    b.len(),
                                    tail.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                let _ = stream.write_all(tail).await;
                                let _ = stream.flush().await;
                            }
                        }
                    } else {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                });
            }
        });

        let base_url = format!("http://{addr}");
        let _env = scoped_env(&[
            ("SELFWARE_HF_API_BASE", Some(&base_url)),
            ("HF_HUB_OFFLINE", None),
            ("TRANSFORMERS_OFFLINE", None),
        ]);
        let reg = ToolRegistry::new();
        let tmp = tempfile::tempdir().unwrap();
        let dl_dir = tmp.path().join("chunked_dl");
        std::fs::create_dir_all(&dl_dir).unwrap();

        // Reject malformed `pause_after_bytes`
        assert!(reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/resumable",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "pause_after_bytes": "bad"
                }),
            )
            .await
            .is_err());

        // 1. First call with `pause_after_bytes: 16384` cooperatively pauses and persists `.part` + `.part.meta.json`.
        let paused_val = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/resumable",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "pause_after_bytes": 16_384
                }),
            )
            .await
            .expect("chunked pause_after_bytes must return structured paused JSON");
        assert_eq!(paused_val["ok"], json!(false));
        assert_eq!(paused_val["paused"], json!(true));
        assert_eq!(paused_val["resumable"], json!(true));
        assert_eq!(paused_val["expected_bytes"], json!(blob.len() as u64));
        let persisted = paused_val["persisted_bytes"]
            .as_u64()
            .expect("persisted_bytes u64");
        assert!(
            persisted >= 16_384 && persisted < blob.len() as u64,
            "expected persisted_bytes in [16384, {}), got {persisted}",
            blob.len()
        );
        let partial_p = PathBuf::from(paused_val["partial_path"].as_str().unwrap());
        let meta_p = PathBuf::from(paused_val["meta_path"].as_str().unwrap());
        assert!(partial_p.is_file());
        assert!(meta_p.is_file());
        assert!(!dl_dir.join("resumable.gguf").exists());

        // 2. Second call without `pause_after_bytes` resumes via HTTP 206 Range and reports `resumed: true`.
        let resumed_val = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/resumable",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap()
                }),
            )
            .await
            .expect("second models_download call must resume via HTTP 206 and complete");
        assert_eq!(resumed_val["ok"], json!(true));
        assert_eq!(resumed_val["cached"], json!(false));
        assert_eq!(resumed_val["resumed"], json!(true));
        assert_eq!(resumed_val["resumed_from_bytes"], json!(persisted));
        assert!(resumed_val["resumed_from_bytes"].as_u64().unwrap() > 0);
        assert_eq!(resumed_val["bytes"], json!(blob.len() as u64));
        assert_eq!(resumed_val["size_bytes"], json!(blob.len() as u64));
        assert_eq!(resumed_val["sha256"], json!(sha));
        assert_eq!(std::fs::read(dl_dir.join("resumable.gguf")).unwrap(), blob);
        assert!(!partial_p.exists());
        assert!(!meta_p.exists());
        assert_eq!(
            *seen_ranges.lock().unwrap(),
            vec![None, Some(persisted as usize)]
        );

        // 3. Third call hits verified local cache (`cached: true`, `resumed: false`, `resumed_from_bytes: 0`).
        let cached_val = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/resumable",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap()
                }),
            )
            .await
            .unwrap();
        assert_eq!(cached_val["ok"], json!(true));
        assert_eq!(cached_val["cached"], json!(true));
        assert_eq!(cached_val["resumed"], json!(false));
        assert_eq!(cached_val["resumed_from_bytes"], json!(0));
        assert_eq!(cached_val["bytes"], json!(blob.len() as u64));

        srv.abort();
    }

    #[tokio::test]
    async fn models_download_refuses_overwriting_existing_destination_without_explicit_overwrite_true(
    ) {
        let blob = minimal_gguf_blob();
        let sha = sha256_hex(&blob);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let blob_c = blob.clone();
        let sha_c = sha.clone();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let b = blob_c.clone();
                let s = sha_c.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let path = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .split('?')
                        .next()
                        .unwrap_or("/");
                    if path == "/api/models/mock/overwrite" {
                        let body = json!({
                            "id": "mock/overwrite",
                            "sha": "rev_ow",
                            "siblings": [{
                                "rfilename": "weights.gguf",
                                "size": b.len(),
                                "lfs": { "sha256": s, "size": b.len() }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else if path == "/mock/overwrite/resolve/rev_ow/weights.gguf" {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            b.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&b).await;
                    }
                });
            }
        });

        let base_url = format!("http://{addr}");
        let _env = scoped_env(&[
            ("SELFWARE_HF_API_BASE", Some(&base_url)),
            ("HF_HUB_OFFLINE", None),
            ("TRANSFORMERS_OFFLINE", None),
        ]);
        let reg = ToolRegistry::new();
        let tmp = tempfile::tempdir().unwrap();
        let dl_dir = tmp.path().join("ow_dl");
        std::fs::create_dir_all(&dl_dir).unwrap();
        let dest = dl_dir.join("weights.gguf");
        let existing_bytes = b"PRE_EXISTING_USER_WEIGHTS_DO_NOT_CLOBBER";
        std::fs::write(&dest, existing_bytes).unwrap();

        // 1. Default (overwrite omitted) and explicit `overwrite: false` MUST refuse and preserve existing file.
        for ow_arg in [None, Some(false)] {
            let mut args = json!({
                "slug": "mock/overwrite",
                "yes": true,
                "dir": dl_dir.to_str().unwrap()
            });
            if let Some(flag) = ow_arg {
                args["overwrite"] = json!(flag);
            }
            let err = reg.execute_any("models_download", args).await.expect_err(
                "existing mismatched destination must be refused without overwrite: true",
            );
            assert!(
                err.to_string()
                    .contains("destination_exists_overwrite_required"),
                "expected destination_exists_overwrite_required, got: {err}"
            );
            assert_eq!(std::fs::read(&dest).unwrap(), existing_bytes);
        }

        // 2. Non-boolean `overwrite` fails closed.
        assert!(reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/overwrite",
                    "yes": true,
                    "dir": dl_dir.to_str().unwrap(),
                    "overwrite": "yes"
                }),
            )
            .await
            .is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), existing_bytes);

        // 3. Explicit `overwrite: true` replaces atomically after SHA-256 + GGUF verification.
        let replaced = reg
            .execute_any(
                "models_download",
                json!({
                    "slug": "mock/overwrite",
                    "yes": true,
                    "overwrite": true,
                    "dir": dl_dir.to_str().unwrap()
                }),
            )
            .await
            .expect("explicit overwrite: true must succeed");
        assert_eq!(replaced["ok"], json!(true));
        assert_eq!(replaced["cached"], json!(false));
        assert_eq!(replaced["overwritten"], json!(true));
        assert_eq!(std::fs::read(&dest).unwrap(), blob);

        srv.abort();
    }
}
