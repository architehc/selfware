//! Handlers for `selfware engine` and `selfware models` subcommands.
//!
//! Dispatched before configuration loading (just like `selfware boot` and
//! `selfware resources`) so hardware probing, GGUF header preflight, cohort
//! readiness checks, and runtime pack planning work cleanly on any machine,
//! even offline or with a missing/broken `selfware.toml`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::json;

use crate::boot::model::{
    active_boot_server_kind, boot_dir, find_boot_model_spec, find_llama_server,
    measure_memory_snapshot, required_ram_mb_for_spec, resolve_boot_model_context,
    BONSAI_27B_MODEL_ID, BOOT_MODELS, BOOT_PORT_RANGE, INKLING_2_MINI_MODEL_ID, LFM3_CTX_128K,
    LFM3_CTX_256K, LFM3_CTX_64K,
};
use crate::cli::args::{EngineCommands, ModelsCommands};
use crate::engine::native_server::{
    compute_gguf_geometry_fit_by_kv_mode, spawn_native_openai_server_with_device,
    validate_server_startup_device_preference, CapacityEvidenceReport, NativeServerConfig,
    NativeStreamResult, DEFAULT_PREFIX_CACHE_IDLE_SECS,
};
use crate::engine::{
    inspect_gguf_file, plan_cohort_execution, probe_all_compute_backends,
    probe_local_engine_status, select_best_backend, ComputeBackendKind, ComputeDevicePreference,
    CpuIsa, EngineKind, HardwareProfile, KvCacheDtype, KvPrecision, NativeBonsaiEngine,
    NativeCausalModel, NativeGemma3Engine, NativeGenOptions, NativeInkling2Engine,
    NativeLfm3Engine, RUNTIME_PACKS,
};

/// Inspect `path`'s GGUF architecture and construct the matching pure-Rust
/// in-process [`NativeCausalModel`] engine.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn open_native_model(
    path: &Path,
    ctx_size: usize,
    kv_precision: Option<KvPrecision>,
) -> Result<Box<dyn NativeCausalModel>> {
    open_native_model_with_provenance(path, ctx_size, kv_precision, false)
}

pub(crate) fn open_native_model_with_provenance(
    path: &Path,
    ctx_size: usize,
    kv_precision: Option<KvPrecision>,
    context_explicit: bool,
) -> Result<Box<dyn NativeCausalModel>> {
    let hw = crate::engine::hardware_probe::try_probe_hardware()?;
    if hw.simulated {
        bail!(
            "simulated_inputs_require_dry_run: live engine run/serve refuses simulated hardware profile"
        );
    }
    let preflight = inspect_gguf_file(path)?;
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| anyhow::anyhow!("inspecting GGUF metadata `{}`: {e}", path.display()))?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        bail!(
            "refusing symlinked or non-regular GGUF path `{}`",
            path.display()
        );
    }
    if preflight.tensor_count == 0 || preflight.total_tensor_bytes == 0 {
        bail!(
            "incomplete_gguf_kv_metadata: model `{}` GGUF header declares zero tensors (`tensor_count={}`, `total_tensor_bytes={}`)",
            path.display(),
            preflight.tensor_count,
            preflight.total_tensor_bytes
        );
    }
    let weight_mb = meta.len().div_ceil(1024 * 1024);
    let min_required_mb = if weight_mb >= 128 {
        weight_mb.saturating_add(128)
    } else {
        weight_mb
    };
    if !hw.ram_available_measured {
        bail!(
            "unmeasured_host_ram: model `{}` requires measured host available RAM before live engine startup",
            path.display(),
        );
    }
    let has_measured_discrete_gpu = min_required_mb > 0
        && hw.can_offload_gpu_memory(min_required_mb)
        && hw
            .primary_gpu()
            .is_some_and(|g| !g.unified_memory && g.vram_free_measured && g.vram_total_mb > 0);
    if weight_mb >= 128 {
        let measured_host_ram_mb = if hw.ram_available_measured {
            hw.ram_available_mb
        } else {
            0
        };
        let has_measured_unified_gpu = hw.can_offload_gpu_memory(min_required_mb)
            && hw
                .primary_gpu()
                .is_some_and(|g| g.unified_memory && g.vram_free_measured);
        let usable_mb = if has_measured_discrete_gpu {
            hw.usable_discrete_vram_mb().max(measured_host_ram_mb)
        } else if has_measured_unified_gpu {
            hw.effective_accelerator_memory_mb()
                .min(measured_host_ram_mb)
        } else {
            measured_host_ram_mb
        };
        if usable_mb < min_required_mb {
            bail!(
                "insufficient_memory_for_weights: model `{}` requires at least {} MiB ({} MiB weights + 128 MiB runtime safety reserve), have {} MiB usable memory",
                path.display(),
                min_required_mb,
                weight_mb,
                usable_mb
            );
        }
    }
    let kv_dtype = match kv_precision {
        Some(KvPrecision::F32 | KvPrecision::F16) => KvCacheDtype::F16,
        Some(KvPrecision::Q8_0) => KvCacheDtype::Q8_0,
        Some(_) | None => KvCacheDtype::Q4_0,
    };
    let measured_budget = preflight.estimate_memory_budget(
        ctx_size.max(1),
        kv_dtype,
        1,
        !preflight.is_inkling2_loop(),
        128,
    );
    if measured_budget.defaults_used {
        bail!(
            "incomplete_gguf_kv_metadata: model `{}` GGUF header omits mandatory KV/scratch geometry (`defaults_used=true`); refusing live native engine startup from heuristic KV fallback",
            path.display()
        );
    }
    if !preflight_budget_fits_hardware(&hw, &measured_budget) {
        bail!(
            "insufficient_verified_kv_ram: model `{}` measured GGUF weight + KV budget ({} MiB at ctx={}, kv={:?}) exceeds measured available hardware memory ({} MiB free host RAM, {} MiB effective accelerator)",
            path.display(),
            measured_budget.total_mib(),
            ctx_size,
            kv_dtype,
            hw.ram_available_mb,
            hw.effective_accelerator_memory_mb()
        );
    }
    match preflight.architecture.trim().to_ascii_lowercase().as_str() {
        "gemma3" => Ok(Box::new(NativeGemma3Engine::load_with_kv_opts(
            path,
            ctx_size,
            kv_precision,
            context_explicit,
        )?)),
        "lfm3" => Ok(Box::new(NativeLfm3Engine::load_with_kv_opts(
            path,
            ctx_size,
            kv_precision,
            context_explicit,
        )?)),
        "qwen35" => Ok(Box::new(NativeBonsaiEngine::load_with_kv_opts(
            path,
            ctx_size,
            kv_precision,
            context_explicit,
        )?)),
        "inkling2_loop" | "inkling2" => Ok(Box::new(NativeInkling2Engine::load_with_kv_opts(
            path,
            ctx_size,
            kv_precision,
            context_explicit,
        )?)),
        "llama" | "qwen2" | "qwen3" | "mistral" => Ok(Box::new(
            crate::engine::NativeLlamaEngine::load_with_kv_opts(
                path,
                ctx_size,
                kv_precision,
                context_explicit,
            )?,
        )),
        arch => bail!(
            "pure-Rust in-process engine does not yet support GGUF architecture `{arch}` (file: {}); currently supported in-process architectures: gemma3, lfm3, qwen35, inkling2_loop, llama, qwen2, qwen3, mistral",
            path.display()
        ),
    }
}

pub(crate) fn compute_effective_kv_compression_ratios(
    kv_stats: &crate::engine::kv_cache::KvCacheStats,
    head_dim: usize,
) -> (f64, f64, f64) {
    let eff_head_dim = head_dim.max(64);
    let per_token_vs_f32 = f64::from(kv_stats.precision.compression_vs_f32(eff_head_dim));
    let per_token_vs_f16 = f64::from(kv_stats.precision.compression_vs_f16(eff_head_dim));
    let measured_vs_f32 = if kv_stats.allocated_bytes == 0 {
        0.0
    } else {
        kv_stats.compression_ratio
    };
    (measured_vs_f32, per_token_vs_f32, per_token_vs_f16)
}

pub(crate) fn build_engine_run_kv_cache_json(
    kv_stats: &crate::engine::kv_cache::KvCacheStats,
    head_dim: usize,
) -> serde_json::Value {
    let (effective_ratio, per_token_vs_f32, per_token_vs_f16) =
        compute_effective_kv_compression_ratios(kv_stats, head_dim);
    let mut val = serde_json::to_value(kv_stats).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("compression_ratio".to_string(), json!(effective_ratio));
        obj.insert("compression_vs_f32".to_string(), json!(per_token_vs_f32));
        obj.insert("compression_vs_f16".to_string(), json!(per_token_vs_f16));
        obj.insert(
            "active_seq_logical_f32_bytes".to_string(),
            json!(kv_stats.logical_f32_bytes),
        );
        obj.insert(
            "page_allocated_ratio".to_string(),
            json!(kv_stats.compression_ratio),
        );
    }
    val
}

fn run_engine_generation_sample_post_backend(
    engine: &mut dyn NativeCausalModel,
    prompt: &str,
    max_tokens: usize,
    temperature: f32,
) -> Result<(NativeStreamResult, ComputeBackendKind, CpuIsa)> {
    let opts = NativeGenOptions::default();
    let result = engine.generate_streaming(
        prompt,
        max_tokens,
        temperature,
        opts.top_k,
        opts.top_p,
        opts.seed,
        &mut |_| true,
    )?;
    let cpu_isa = engine.cpu_isa();
    let compute_backend = engine.compute_backend();
    Ok((result, compute_backend, cpu_isa))
}

pub(crate) fn is_compute_backend_simulated(
    hw: &HardwareProfile,
    b: &crate::engine::ComputeBackendReport,
) -> bool {
    if hw.simulated {
        return true;
    }
    let detail_lower = b.detail.to_ascii_lowercase();
    let pipeline_lower = b.compiler_pipeline.to_ascii_lowercase();
    let dev_lower = b.device_name.to_ascii_lowercase();
    if detail_lower.contains("[simulated]")
        || detail_lower.contains("simulated")
        || pipeline_lower.contains("simulated")
        || pipeline_lower.contains("stub")
        || dev_lower.contains("[simulated]")
        || dev_lower.contains("simulated")
        || dev_lower.contains("stub")
    {
        return true;
    }
    if b.kind.is_gpu()
        && (dev_lower.contains("swiftshader")
            || dev_lower.contains("llvmpipe")
            || dev_lower.contains("lavapipe")
            || dev_lower.contains("basic render")
            || dev_lower.contains("warp")
            || dev_lower.contains("pocl")
            || dev_lower.contains("software")
            || (b.kind == ComputeBackendKind::OpenCl && dev_lower.contains("cpu")))
    {
        return true;
    }
    false
}

fn infer_reported_cpu_simd_isa(b: &crate::engine::ComputeBackendReport) -> Option<CpuIsa> {
    if b.kind != ComputeBackendKind::CpuSimd {
        return None;
    }
    let pipeline = b.compiler_pipeline.to_ascii_lowercase();
    if pipeline.contains("avx512") {
        return Some(CpuIsa::X86Avx512Vnni);
    }
    if pipeline.contains("avx2") {
        return Some(CpuIsa::X86Avx2Fma);
    }
    if pipeline.contains("sme2") {
        return Some(CpuIsa::Arm64Sme2);
    }
    if pipeline.contains("i8mm") {
        return Some(CpuIsa::Arm64NeonI8mm);
    }
    if pipeline.contains("sdot") || pipeline.contains("dotprod") {
        return Some(CpuIsa::Arm64NeonDotProd);
    }
    if pipeline.contains("neon") {
        return Some(CpuIsa::Arm64Neon);
    }
    if pipeline.contains("scalar") {
        return Some(CpuIsa::Scalar);
    }
    None
}

pub(crate) fn is_compute_backend_cpu_isa_unsupported(
    hw: &HardwareProfile,
    b: &crate::engine::ComputeBackendReport,
) -> bool {
    if b.kind != ComputeBackendKind::CpuSimd {
        return false;
    }
    if let Some(reported_isa) = infer_reported_cpu_simd_isa(b) {
        if !crate::engine::quant_kernels::cpu_isa_supports_tier(hw.cpu_isa, reported_isa) {
            return true;
        }
        if hw.probed_in_process
            && !hw.simulated
            && !crate::engine::quant_kernels::host_supports_cpu_isa(reported_isa)
        {
            return true;
        }
    }
    if hw.probed_in_process && !hw.simulated {
        if let Ok(forced) = std::env::var("SELFWARE_FORCE_ISA") {
            let trimmed = forced.trim();
            if !trimmed.is_empty() {
                match crate::engine::quant_kernels::parse_requested_cpu_isa(trimmed) {
                    Some(req) if crate::engine::quant_kernels::host_supports_cpu_isa(req) => {}
                    _ => return true,
                }
            }
        }
    }
    false
}

pub(crate) fn is_compute_backend_effective_available(
    hw: &HardwareProfile,
    b: &crate::engine::ComputeBackendReport,
) -> bool {
    b.available && !is_compute_backend_cpu_isa_unsupported(hw, b)
}

pub(crate) fn is_compute_backend_verified_ready(
    hw: &HardwareProfile,
    b: &crate::engine::ComputeBackendReport,
) -> bool {
    is_compute_backend_effective_available(hw, b)
        && !is_compute_backend_simulated(hw, b)
        && !b.is_parity_skipped()
        && (!b.kind.is_gpu() || b.parity_verified)
}

pub(crate) fn compute_backend_probe_badge(
    hw: &HardwareProfile,
    b: &crate::engine::ComputeBackendReport,
) -> &'static str {
    if is_compute_backend_cpu_isa_unsupported(hw, b) {
        "OFF  "
    } else if b.available && is_compute_backend_simulated(hw, b) {
        "SIM  "
    } else if b.is_parity_skipped() || (!b.available && b.availability().is_degraded()) {
        "DEGRADED"
    } else if !is_compute_backend_effective_available(hw, b) {
        "OFF  "
    } else if b.kind.is_gpu() && !b.parity_verified {
        "UNVERIFIED"
    } else {
        "READY"
    }
}

pub(crate) fn build_engine_probe_json(
    report: &crate::engine::hardware_probe::PcCapabilityReport,
) -> serde_json::Value {
    let hw = &report.hardware;
    let selected_pure_rust = report.selected_compute_backend;
    let backends_json: Vec<serde_json::Value> = report
        .compute_backends
        .iter()
        .map(|b| {
            let eff_avail = is_compute_backend_effective_available(hw, b);
            let sim = is_compute_backend_simulated(hw, b);
            let ready = is_compute_backend_verified_ready(hw, b);
            let badge = compute_backend_probe_badge(hw, b).trim();
            let mut val = serde_json::to_value(b).unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("available".to_string(), json!(eff_avail));
                obj.insert("simulated".to_string(), json!(sim));
                obj.insert("ready".to_string(), json!(ready));
                obj.insert("parity_verified".to_string(), json!(b.parity_verified));
                obj.insert("parity_skipped".to_string(), json!(b.is_parity_skipped()));
                obj.insert("status_badge".to_string(), json!(badge));
            }
            val
        })
        .collect();
    let selected_ready = !hw.simulated
        && report
            .compute_backends
            .iter()
            .any(|b| b.kind == selected_pure_rust && is_compute_backend_verified_ready(hw, b));
    json!({
        "hardware": hw,
        "simulated": hw.simulated,
        "ready": selected_ready,
        "kv_fit_measured": report.kv_fit_measured,
        "kv_projection_heuristic": report.kv_projection_heuristic,
        "kv_fit_estimated": report.kv_fit_estimated,
        "fit_verified": report.fit_verified,
        "fit_verification_status": report.fit_verification_status,
        "preferred_backend": hw.preferred_backend(),
        "effective_accelerator_memory_mb": hw.effective_accelerator_memory_mb(),
        "recommended_cohort_model_id": hw.recommended_cohort_model_id(),
        "recommendation_rationale": hw.recommendation_rationale(),
        "selected_pure_rust_backend": selected_pure_rust,
        "pure_rust_backends": backends_json,
    })
}

pub(crate) fn render_engine_probe_text(
    report: &crate::engine::hardware_probe::PcCapabilityReport,
) -> String {
    let hw = &report.hardware;
    let selected_pure_rust = report.selected_compute_backend;
    let selected_entry = report
        .compute_backends
        .iter()
        .filter(|b| b.kind == selected_pure_rust && is_compute_backend_effective_available(hw, b))
        .max_by_key(|b| {
            (
                is_compute_backend_verified_ready(hw, b),
                !b.is_parity_skipped(),
                b.parity_verified,
                b.memory_bytes,
            )
        });
    let selected_avail = selected_entry.is_some();
    let selected_is_sim =
        hw.simulated || selected_entry.is_some_and(|b| is_compute_backend_simulated(hw, b));
    let selected_label = if !selected_avail {
        "none (unavailable)".to_string()
    } else if selected_is_sim {
        format!("{} [simulated]", selected_pure_rust.as_str())
    } else if selected_entry.is_some_and(|b| b.is_parity_skipped()) {
        format!("{} [degraded: parity skipped]", selected_pure_rust.as_str())
    } else if selected_entry.is_some_and(|b| b.kind.is_gpu() && !b.parity_verified) {
        format!("{} [unverified]", selected_pure_rust.as_str())
    } else {
        selected_pure_rust.as_str().to_string()
    };
    let mut lines = vec![
        "Selfware Inference Engine Hardware Probe".to_string(),
        format!("  {}", hw.summary_line()),
        format!(
            "  Effective accelerator memory : {} MiB{}",
            hw.effective_accelerator_memory_mb(),
            if hw.simulated { " (simulated)" } else { "" }
        ),
        format!("  Vulkan ICD available         : {}", hw.vulkan_available),
    ];
    if hw.metal_tensor_disable_quirk {
        lines.push(
            "  Apple M5 macOS quirk         : GGML_METAL_TENSOR_DISABLE=1 auto-applied".to_string(),
        );
    }
    lines.push(format!(
        "  Recommended cohort model     : {}",
        hw.recommended_cohort_model_id()
    ));
    lines.push(format!(
        "  Why                          : {}",
        hw.recommendation_rationale()
    ));
    lines.push(format!(
        "  Pure-Rust Compute Backends   (auto-selected: {selected_label}):"
    ));
    for b in &report.compute_backends {
        let badge = compute_backend_probe_badge(hw, b);
        lines.push(format!(
            "    [{badge}] {:<13} | {:<32} | {}",
            b.kind.as_str(),
            b.compiler_pipeline,
            b.detail
        ));
    }
    lines.join("\n")
}

pub(crate) fn render_engine_status_report(
    report: &crate::engine::EngineStatusReport,
    as_json: bool,
) -> Result<String> {
    if as_json {
        return Ok(serde_json::to_string_pretty(report)?);
    }
    let backend_line = if !report.backend_measured {
        "  Backend          : unknown (unreported by /health)".to_string()
    } else {
        format!("  Backend          : {}", report.backend.as_str())
    };
    let mut lines = vec![
        "Selfware Local Engine Status".to_string(),
        format!("  Engine kind      : {}", report.kind.as_str()),
        format!("  Neural inference : {}", report.neural_inference),
        backend_line,
        format!(
            "  Endpoint         : {}",
            report
                .endpoint
                .as_deref()
                .unwrap_or("none (no server listening)")
        ),
    ];
    if let Some(model_id) = &report.model_id {
        lines.push(format!("  Active model     : {model_id}"));
    }
    lines.push(format!("  Detail           : {}", report.detail));
    Ok(lines.join("\n"))
}

/// Build the structured JSON document for `selfware engine parity --json` (`P0.1`).
#[allow(dead_code)]
pub(crate) fn build_engine_parity_json(
    report: &crate::engine::BackendParityMatrixReport,
) -> serde_json::Value {
    let mut val = serde_json::to_value(report).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("lane_count".to_string(), json!(report.receipts.len()));
        obj.insert(
            "ready_lane_count".to_string(),
            json!(report.ready_verified_lanes_count),
        );
        obj.insert(
            "measured_on_host_count".to_string(),
            json!(report.measured_lanes_count),
        );
    }
    val
}

/// Render human-readable table output for `selfware engine parity` (`P0.1`).
#[allow(dead_code)]
pub(crate) fn render_engine_parity_text(
    report: &crate::engine::BackendParityMatrixReport,
) -> String {
    let mut lines = vec![
        "Selfware Deterministic Backend Parity Matrix (5 Runtime Lanes)".to_string(),
        format!(
            "  Host               : {}/{}{} (measured={}, ready={}, degraded={})",
            report.host_os,
            report.host_arch,
            if report.simulated_hardware {
                " [simulated]"
            } else {
                ""
            },
            report.measured_lanes_count,
            report.ready_verified_lanes_count,
            report.degraded_lanes_count
        ),
        format!(
            "  Prompt UTF-8 bytes : {}",
            report
                .receipts
                .first()
                .map_or(0, |l| l.prompt_utf8_byte_len)
        ),
    ];
    if let Some(first) = report.receipts.first() {
        lines.push(format!("  Served model ID    : {}", first.served_model_id));
        lines.push(format!("  GGUF SHA-256       : {}", first.gguf_sha256));
        lines.push(format!(
            "  Template SHA-256   : {}",
            first.tokenizer_chat_template_revision
        ));
        lines.push(format!(
            "  Prompt SHA-256     : {}",
            first.prompt_utf8_sha256
        ));
        lines.push(format!(
            "  Tools SHA-256      : {}",
            first.tool_schema_sha256
        ));
    }
    lines.push(format!(
        "  {:<22} {:<10} {:<24} {:<18} {}",
        "LANE", "STATUS", "VERIFICATION", "RECEIPT SHA-256", "DETAIL"
    ));
    for row in &report.receipts {
        let verified_ready = row.availability.is_ready()
            && row.smoke_vector_verified
            && row.output_valid == Some(true)
            && row.hardware_verification_status
                == crate::engine::HardwareVerificationStatus::MeasuredOnHost;
        let status = match &row.availability {
            crate::engine::BackendAvailability::Ready if verified_ready => "READY",
            crate::engine::BackendAvailability::Ready => "UNVERIFIED",
            crate::engine::BackendAvailability::Degraded { .. } => "DEGRADED",
            crate::engine::BackendAvailability::Unavailable { .. } => "OFF",
        };
        let detail = row.availability.reason().unwrap_or(if verified_ready {
            "verified ready on current host"
        } else if row.output_valid.is_none() {
            "live smoke evaluation did not run on current host"
        } else {
            "live smoke vector not verified on current host"
        });
        let short_receipt = row
            .receipt_binding_sha256
            .get(..16)
            .unwrap_or(&row.receipt_binding_sha256);
        lines.push(format!(
            "  {:<22} {:<10} {:<24} {:<18} {}",
            row.lane.as_str(),
            status,
            row.hardware_verification_status.as_str(),
            short_receipt,
            detail
        ));
    }
    lines.join("\n")
}

/// Execute `selfware engine parity [--model <PATH>] [--json]` (`P0.1`).
#[allow(dead_code)]
pub(crate) fn run_engine_parity_command(
    gguf_path: Option<&Path>,
    as_json: bool,
    json_global: bool,
) -> Result<()> {
    let mut emitted = false;
    run_engine_parity_command_tracked(gguf_path, as_json, json_global, &mut emitted)
}

/// Tracked variant of [`run_engine_parity_command`] matching `run_engine_command_with_options_tracked`.
#[allow(dead_code)]
pub(crate) fn run_engine_parity_command_tracked(
    gguf_path: Option<&Path>,
    as_json: bool,
    json_global: bool,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    let emit_json = as_json || json_global || crate::output::is_json_mode();
    let upstream_llama = find_llama_server();
    match crate::engine::build_host_backend_parity_matrix(
        gguf_path,
        upstream_llama.as_deref(),
        None,
    ) {
        Ok(report) => {
            if emit_json {
                write_json_stdout(&build_engine_parity_json(&report))?;
                *json_stdout_emitted = true;
            } else {
                write_stdout_line(&render_engine_parity_text(&report))?;
            }
            Ok(())
        }
        Err(err) => {
            if emit_json {
                let code = classify_engine_cli_error_code(&err);
                write_json_stdout(&json!({
                    "ok": false,
                    "error": format!("{err:#}"),
                    "error_code": code,
                    "guardrails_triggered": [code],
                }))?;
                *json_stdout_emitted = true;
            }
            Err(err)
        }
    }
}

/// Pre-Clap fast-path dispatcher for `selfware [--json] engine parity [--json] [--model <PATH>]`.
#[allow(dead_code)]
pub(crate) fn parse_engine_parity_cli_args<I, S>(
    args: I,
) -> Option<Result<(Option<PathBuf>, bool, bool)>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let collected: Vec<String> = args
        .into_iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned())
        .collect();
    if collected.len() < 3 {
        return None;
    }
    let mut idx = 1usize;
    let mut json_global = false;
    while idx < collected.len() {
        let tok = collected[idx].as_str();
        if tok == "--json" {
            json_global = true;
            idx += 1;
        } else if tok == "--offline" || tok == "-q" || tok == "--quiet" {
            idx += 1;
        } else if (tok == "-c" || tok == "--config") && idx + 1 < collected.len() {
            idx += 2;
        } else if tok.starts_with("--config=") {
            idx += 1;
        } else {
            break;
        }
    }
    if collected.get(idx).map(String::as_str) != Some("engine")
        || collected.get(idx + 1).map(String::as_str) != Some("parity")
    {
        return None;
    }
    let mut as_json = false;
    let mut model_path: Option<PathBuf> = None;
    let mut cursor = idx + 2;
    while cursor < collected.len() {
        let arg = collected[cursor].as_str();
        if arg == "--json" {
            as_json = true;
            cursor += 1;
        } else if arg == "--model" || arg == "--path" {
            let Some(val) = collected.get(cursor + 1) else {
                return Some(Err(anyhow::anyhow!(
                    "`selfware engine parity {arg}` requires a GGUF file path"
                )));
            };
            model_path = Some(PathBuf::from(val));
            cursor += 2;
        } else if let Some(val) = arg
            .strip_prefix("--model=")
            .or_else(|| arg.strip_prefix("--path="))
        {
            model_path = Some(PathBuf::from(val));
            cursor += 1;
        } else {
            return Some(Err(anyhow::anyhow!(
                "unrecognized argument `{arg}` for `selfware engine parity` (supported: `--json`, `--model <PATH>`)"
            )));
        }
    }
    Some(Ok((model_path, as_json, json_global)))
}

/// Dispatch `selfware engine parity [--json] [--model <PATH>]` directly from raw argv when present.
#[allow(dead_code)]
pub(crate) fn try_parse_and_run_engine_parity_args<I, S>(args: I) -> Option<Result<()>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let parsed = parse_engine_parity_cli_args(args)?;
    Some(parsed.and_then(|(path, as_json, json_global)| {
        run_engine_parity_command(path.as_deref(), as_json, json_global)
    }))
}

/// Resolve `(ctx_size, context_explicit)` for `selfware engine {run, serve, preflight}`:
/// 1. Explicit CLI `--ctx-size` / `--ctx` (`Some(n)`) -> `(n, true)`
/// 2. Explicit `context_length` in `selfware.toml` / `SELFWARE_CONTEXT_LENGTH`
///    (`provenance_is_user_set(config, "context_length")`) -> `(config.context_length, true)`
/// 3. Cohort model / GGUF native `context_length` (`preflight.context_length > 0`,
///    or matching `BOOT_MODELS` spec default context) -> `(native_ctx, false)`
/// 4. `fallback_default` (`4096` for `run`/`serve`, `32_768` for `preflight`) -> `(fallback_default, false)`
pub(crate) fn resolve_engine_context_window(
    cli_ctx: Option<usize>,
    loaded_config: Option<&crate::config::Config>,
    model_path: &Path,
    gguf_context_length: Option<u32>,
    fallback_default: usize,
) -> (usize, bool) {
    if let Some(explicit_cli) = cli_ctx.filter(|&c| c > 0) {
        return (explicit_cli, true);
    }
    if let Some(cfg) = loaded_config {
        if crate::config::unpack::provenance_is_user_set(cfg, "context_length")
            && cfg.context_length > 0
        {
            return (cfg.context_length, true);
        }
    }
    if let Some(gguf_ctx) = gguf_context_length.filter(|&c| c > 0) {
        return (gguf_ctx as usize, false);
    }
    if let Some(file_name) = model_path.file_name().and_then(|s| s.to_str()) {
        if let Some(spec) = BOOT_MODELS
            .iter()
            .find(|s| s.file_name.eq_ignore_ascii_case(file_name))
        {
            let cohort_ctx = resolve_boot_model_context(Some(spec.id), None);
            if cohort_ctx > 0 {
                return (cohort_ctx, false);
            }
        }
    }
    (fallback_default, false)
}

/// Best-effort config lookup for `engine {run, serve, preflight}` when `--ctx-size`
/// was omitted. Never fails if `selfware.toml` is missing or broken (`engine`
/// subcommands remain operational offline and during config recovery).
fn load_optional_engine_config() -> Option<crate::config::Config> {
    let mut cli_config_arg: Option<PathBuf> = None;
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let mut i = 1;
    while i < args.len() {
        let s = args[i].to_string_lossy();
        if s == "--config" || s == "-c" {
            if i + 1 < args.len() {
                cli_config_arg = Some(PathBuf::from(&args[i + 1]));
            }
            break;
        } else if let Some(rest) = s.strip_prefix("--config=") {
            cli_config_arg = Some(PathBuf::from(rest));
            break;
        }
        i += 1;
    }

    let env_ctx_set = std::env::var("SELFWARE_CONTEXT_LENGTH")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    let env_cfg = std::env::var("SELFWARE_CONFIG")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from);
    let candidate_path = cli_config_arg.or(env_cfg);
    let has_discoverable_file = candidate_path.as_ref().is_some_and(|p| p.is_file())
        || Path::new("selfware.toml").is_file()
        || Path::new(".selfware.toml").is_file()
        || dirs::home_dir().is_some_and(|h| h.join(".config/selfware/config.toml").is_file());

    if !has_discoverable_file && !env_ctx_set {
        return None;
    }

    let prev = crate::config::config_line_suppressed();
    crate::config::set_config_line_suppressed(true);
    let loaded =
        crate::config::Config::load(candidate_path.as_deref().and_then(|p| p.to_str())).ok();
    crate::config::set_config_line_suppressed(prev);
    if loaded.is_some() {
        return loaded;
    }

    // Even if `selfware.toml` has a syntax error, honor an explicit `SELFWARE_CONTEXT_LENGTH`.
    if let Ok(raw) = std::env::var("SELFWARE_CONTEXT_LENGTH") {
        if let Ok(parsed) = raw.trim().parse::<usize>() {
            if parsed > 0 {
                let mut fallback = crate::config::Config {
                    context_length: parsed,
                    ..Default::default()
                };
                fallback.sources.set(
                    "context_length",
                    crate::config::ConfigSource::EnvVar("SELFWARE_CONTEXT_LENGTH".into()),
                );
                return Some(fallback);
            }
        }
    }
    None
}

pub(crate) fn resolve_serve_prefix_cache(
    cli_prefix_cache: bool,
    cli_no_prefix_cache: bool,
    cli_prefix_cache_explicit: bool,
    env_prefix_cache: bool,
) -> bool {
    if cli_no_prefix_cache || !cli_prefix_cache {
        false
    } else if cli_prefix_cache_explicit {
        true
    } else {
        env_prefix_cache
    }
}

fn cli_prefix_cache_explicit() -> bool {
    let mut explicit = false;
    for arg in std::env::args_os().skip(1) {
        let s = arg.to_string_lossy();
        if s == "--" {
            break;
        }
        if s == "--prefix-cache" || s.starts_with("--prefix-cache=") {
            explicit = true;
        } else if s == "--no-prefix-cache" {
            explicit = false;
        }
    }
    explicit
}

async fn wait_for_serve_shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn run_async_for_cli<F>(fut: F) -> Result<()>
where
    F: std::future::Future<Output = Result<()>> + Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => match handle.runtime_flavor() {
            tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(|| handle.block_on(fut))
            }
            _ => std::thread::Builder::new()
                .name("selfware-engine-serve-rt".into())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| anyhow::anyhow!("failed to start Tokio runtime: {e}"))?;
                    rt.block_on(fut)
                })
                .map_err(|e| anyhow::anyhow!("failed to spawn serve runtime thread: {e}"))?
                .join()
                .map_err(|_| anyhow::anyhow!("native serve runtime thread panicked"))?,
        },
        Err(_) => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|e| anyhow::anyhow!("failed to start Tokio runtime: {e}"))?;
            rt.block_on(fut)
        }
    }
}

fn write_line_to_writer<W: std::io::Write>(mut writer: W, line: &str) -> Result<()> {
    writeln!(writer, "{line}")?;
    writer.flush()?;
    Ok(())
}

fn write_json_to_writer<W: std::io::Write, T: serde::Serialize>(
    mut writer: W,
    value: &T,
) -> Result<()> {
    serde_json::to_writer_pretty(&mut writer, value)?;
    writeln!(writer)?;
    writer.flush()?;
    Ok(())
}

fn write_stdout_line(line: &str) -> Result<()> {
    let stdout = std::io::stdout();
    write_line_to_writer(stdout.lock(), line)
}

fn write_json_stdout<T: serde::Serialize>(value: &T) -> Result<()> {
    let stdout = std::io::stdout();
    write_json_to_writer(stdout.lock(), value)
}

pub(crate) fn engine_command_wants_json(cmd: &EngineCommands) -> bool {
    match cmd {
        EngineCommands::Probe { json }
        | EngineCommands::Status { json }
        | EngineCommands::Monitor { json, .. }
        | EngineCommands::Preflight { json, .. }
        | EngineCommands::Packs { json }
        | EngineCommands::Plan { json, .. }
        | EngineCommands::Parity { json, .. }
        | EngineCommands::Run { json, .. } => *json,
        EngineCommands::Serve { .. } => false,
    }
}

pub(crate) fn models_command_wants_json(cmd: &ModelsCommands) -> bool {
    match cmd {
        ModelsCommands::List { json }
        | ModelsCommands::Fit { json }
        | ModelsCommands::Inspect { json, .. }
        | ModelsCommands::Search(super::args::ModelsSearchArgs { json, .. })
        | ModelsCommands::Select(super::args::ModelsSelectArgs { json, .. })
        | ModelsCommands::Download { json, .. }
        | ModelsCommands::Upgrade(super::args::ModelsUpgradeArgs { json, .. })
        | ModelsCommands::Test(super::args::ModelsTestArgs { json, .. }) => *json,
    }
}

fn classify_engine_cli_error_code(err: &anyhow::Error) -> &'static str {
    if err
        .downcast_ref::<crate::config::BudgetValidationError>()
        .is_some()
    {
        return "invalid_budget";
    }
    let msg = format!("{err:#}");
    if msg.contains("invalid_simulated_hardware_json") {
        "invalid_simulated_hardware_json"
    } else if msg.contains("simulated_inputs_require_dry_run") {
        "simulated_inputs_require_dry_run"
    } else if msg.contains("insufficient_memory_for_weights") {
        "insufficient_memory_for_weights"
    } else if msg.contains("insufficient_verified_kv_ram") {
        "insufficient_verified_kv_ram"
    } else if msg.contains("unmeasured_host_ram") {
        "unmeasured_host_ram"
    } else if msg.contains("context_length") || msg.contains("--ctx") {
        "invalid_context_length"
    } else if msg.contains("unknown cohort model") {
        "unknown_model"
    } else if msg.contains("does not yet support GGUF architecture") {
        "unsupported_architecture"
    } else {
        "engine_command_failed"
    }
}

fn classify_models_cli_error_code(err: &anyhow::Error) -> &'static str {
    let msg = format!("{err:#}");
    if msg.contains("invalid_simulated_hardware_json") {
        "invalid_simulated_hardware_json"
    } else if msg.contains("simulated_inputs_require_dry_run") {
        "simulated_inputs_require_dry_run"
    } else if msg.contains("offline_egress_blocked") {
        "offline_egress_blocked"
    } else if msg.contains("symlink") {
        "symlink_target_refused"
    } else if msg.contains("insufficient_memory_for_weights") {
        "insufficient_memory_for_weights"
    } else if msg.contains("insufficient_verified_kv_ram") {
        "insufficient_verified_kv_ram"
    } else if msg.contains("unmeasured_host_ram") {
        "unmeasured_host_ram"
    } else if msg.contains("context_length") || msg.contains("--ctx") {
        "invalid_context_length"
    } else {
        "models_command_failed"
    }
}

pub(crate) fn preflight_budget_fits_hardware(
    hw: &HardwareProfile,
    budget: &crate::engine::MeasuredMemoryBudget,
) -> bool {
    if !hw.ram_available_measured {
        return false;
    }
    let total_mb = budget.total_mib();
    let has_unified = hw.primary_gpu().is_some_and(|g| g.unified_memory);
    let has_measured_discrete = hw
        .primary_gpu()
        .is_some_and(|g| !g.unified_memory && g.vram_free_measured && g.vram_total_mb > 0);
    let gpu_fits = if has_unified {
        hw.can_offload_gpu_memory(total_mb)
            && hw.effective_accelerator_memory_mb() >= total_mb
            && hw.ram_available_mb >= total_mb
    } else if has_measured_discrete {
        hw.can_offload_gpu_memory(total_mb)
            && hw.usable_discrete_vram_mb() >= budget.gpu_vram_mib().max(total_mb)
            && hw.ram_available_mb >= total_mb.saturating_sub(budget.gpu_vram_mib()).max(512)
    } else {
        false
    };
    let cpu_fits = hw.ram_available_mb >= total_mb;
    gpu_fits || cpu_fits
}

fn sanitize_heuristic_catalog_fit_reason(reason: &str) -> String {
    if let Some(rest) = reason.strip_prefix("Fits measured hardware (") {
        format!("Fits projected hardware budget (heuristic KV estimate; {rest}")
    } else {
        reason.to_string()
    }
}

fn parse_cli_simulated_hardware_json(raw_opt: Option<&str>) -> Result<Option<HardwareProfile>> {
    match raw_opt {
        Some(raw) => crate::engine::read_simulated_hardware_json_arg(raw).map(Some),
        None => Ok(None),
    }
}

/// Execute `selfware engine <subcommand>`.
#[cfg(test)]
pub(crate) fn run_engine_command(cmd: &EngineCommands) -> Result<()> {
    run_engine_command_with_offline(cmd, false)
}

/// Execute `selfware engine <subcommand>` with explicit offline flag.
#[cfg(test)]
pub(crate) fn run_engine_command_with_offline(
    cmd: &EngineCommands,
    offline_global: bool,
) -> Result<()> {
    run_engine_command_with_options(cmd, crate::output::is_json_mode(), offline_global)
}

/// Execute `selfware engine <subcommand>` with global `--json` and `--offline` flags.
#[cfg(test)]
pub(crate) fn run_engine_command_with_options(
    cmd: &EngineCommands,
    json_global: bool,
    offline_global: bool,
) -> Result<()> {
    let mut emitted = false;
    run_engine_command_with_options_tracked(cmd, json_global, offline_global, &mut emitted)
}

pub(crate) fn run_engine_command_with_options_tracked(
    cmd: &EngineCommands,
    json_global: bool,
    offline_global: bool,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    let emit_json = json_global || engine_command_wants_json(cmd) || crate::output::is_json_mode();
    match run_engine_command_inner(cmd, emit_json, offline_global) {
        Ok(()) => {
            if emit_json {
                *json_stdout_emitted = true;
            }
            Ok(())
        }
        Err(err) => {
            if emit_json {
                let code = classify_engine_cli_error_code(&err);
                write_json_stdout(&json!({
                    "ok": false,
                    "error": format!("{err:#}"),
                    "error_code": code,
                    "guardrails_triggered": [code],
                }))?;
                *json_stdout_emitted = true;
            }
            Err(err)
        }
    }
}

fn run_engine_command_inner(
    cmd: &EngineCommands,
    json_global: bool,
    offline_global: bool,
) -> Result<()> {
    match cmd {
        EngineCommands::Probe { json: as_json } => {
            let emit_json = *as_json || json_global;
            let report = crate::engine::hardware_probe::PcCapabilityReport::from_hardware_profile(
                crate::engine::hardware_probe::try_probe_hardware()?,
            );
            if emit_json {
                write_json_stdout(&build_engine_probe_json(&report))?;
            } else {
                write_stdout_line(&render_engine_probe_text(&report))?;
            }
            Ok(())
        }
        EngineCommands::Parity {
            model,
            json: as_json,
        } => {
            let emit_json = *as_json || json_global;
            let upstream_llama = find_llama_server();
            let model_path = model.as_deref().map(Path::new);
            let report = crate::engine::build_host_backend_parity_matrix(
                model_path,
                upstream_llama.as_deref(),
                None,
            )?;
            if emit_json {
                write_json_stdout(&build_engine_parity_json(&report))?;
            } else {
                write_stdout_line(&render_engine_parity_text(&report))?;
            }
            Ok(())
        }
        EngineCommands::Status { json: as_json } => {
            let emit_json = *as_json || json_global;
            let hw = crate::engine::hardware_probe::try_probe_hardware()?;
            let llama_bin = find_llama_server();
            let report = probe_local_engine_status(
                &hw,
                BOOT_PORT_RANGE,
                active_boot_server_kind(),
                llama_bin.as_deref(),
                Duration::from_millis(250),
            );
            if emit_json {
                write_json_stdout(&report)?;
            } else {
                write_stdout_line(&render_engine_status_report(&report, false)?)?;
            }
            Ok(())
        }
        EngineCommands::Monitor {
            interval_secs,
            once,
            json: as_json,
        } => {
            let emit_json = *as_json || json_global;
            let mut cfg = crate::boot::monitor::DeviceMonitorConfig {
                interval_secs: *interval_secs,
                air_gap: offline_global
                    || crate::boot::offline_fallback::is_process_offline_mode()
                    || crate::boot::hf_hub::is_hf_offline_env(),
                max_ticks: once.then_some(1),
                json_output: emit_json,
                ..Default::default()
            };
            if let Some(loaded) = load_optional_engine_config() {
                cfg.endpoint_url = Some(loaded.endpoint.clone());
                cfg.model_id = Some(loaded.model.clone());
                if loaded.agent.offline_mode {
                    cfg.air_gap = true;
                }
            }
            run_async_for_cli(async move { crate::boot::monitor::run_monitor_cli_loop(cfg).await })
        }
        EngineCommands::Preflight {
            path,
            ctx,
            json: as_json,
        } => {
            if *ctx == Some(0) {
                bail!("requested context_length (`--ctx`) must be > 0 (got 0)");
            }
            let hw = crate::engine::hardware_probe::try_probe_hardware()?;
            let pf = inspect_gguf_file(path)?;
            let loaded_cfg = if ctx.is_none() {
                load_optional_engine_config()
            } else {
                None
            };
            let (effective_ctx, _ctx_explicit) = resolve_engine_context_window(
                *ctx,
                loaded_cfg.as_ref(),
                path,
                Some(pf.context_length),
                32_768,
            );
            let swa_full = !pf.is_inkling2_loop();
            let budget_f16 =
                pf.estimate_memory_budget(effective_ctx, KvCacheDtype::F16, 1, swa_full, 512);
            let budget_q8 =
                pf.estimate_memory_budget(effective_ctx, KvCacheDtype::Q8_0, 1, swa_full, 512);
            let budget_q4 =
                pf.estimate_memory_budget(effective_ctx, KvCacheDtype::Q4_0, 1, swa_full, 512);
            let has_valid_tensors = pf.tensor_count > 0 && pf.total_tensor_bytes > 0;
            let inspect_dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let (avail_disk_mb, raw_disk_measured) = if hw.simulated {
                (hw.disk_available_mb.unwrap_or(0), false)
            } else {
                crate::boot::detect_available_disk_measured(inspect_dir)
            };
            let disk_measured = !hw.simulated && raw_disk_measured;
            let disk_simulated = hw.simulated && hw.disk_available_mb.is_some();
            let disk_reserve_ok = crate::boot::model::check_download_disk_reserve_with_provenance(
                &path.display().to_string(),
                pf.total_tensor_bytes,
                true,
                avail_disk_mb,
                disk_measured,
                false,
            )
            .is_ok();
            let disk_projected_ok =
                crate::boot::model::check_download_disk_reserve_with_provenance(
                    &path.display().to_string(),
                    pf.total_tensor_bytes,
                    true,
                    avail_disk_mb,
                    disk_measured,
                    disk_simulated,
                )
                .is_ok();
            let header_kv_complete = has_valid_tensors
                && !budget_f16.defaults_used
                && !budget_q8.defaults_used
                && !budget_q4.defaults_used;
            let kv_projection_heuristic = !header_kv_complete;
            let kv_fit_estimated = kv_projection_heuristic;
            let kv_fit_measured = !hw.simulated && header_kv_complete;
            let fits_f16 = preflight_budget_fits_hardware(&hw, &budget_f16);
            let fits_q8 = preflight_budget_fits_hardware(&hw, &budget_q8);
            let fits_q4 = preflight_budget_fits_hardware(&hw, &budget_q4);
            let hardware_fits =
                has_valid_tensors && fits_f16 && fits_q8 && fits_q4 && disk_projected_ok;
            let weight_mb = pf.total_tensor_bytes.div_ceil(1024 * 1024);
            let weights_fit_measured = !hw.simulated
                && has_valid_tensors
                && hw.ram_available_measured
                && (hw.ram_available_mb >= weight_mb
                    || (hw.can_offload_gpu_memory(weight_mb.max(3_072))
                        && hw
                            .primary_gpu()
                            .is_some_and(|g| !g.unified_memory && g.vram_free_measured)
                        && hw.usable_discrete_vram_mb() >= weight_mb));
            let fit_verification_status = if !has_valid_tensors || (!hw.simulated && !disk_measured)
            {
                "unverified"
            } else {
                crate::engine::hardware_probe::classify_fit_verification_status_with_fit(
                    hw.simulated,
                    !hw.simulated && hw.ram_available_measured && disk_measured,
                    hardware_fits,
                    weights_fit_measured,
                    kv_projection_heuristic,
                )
            };
            let fit_verified = has_valid_tensors
                && disk_measured
                && disk_reserve_ok
                && fit_verification_status == "verified";
            let projected_fit = hardware_fits;
            let authorized_fit =
                fit_verified && hardware_fits && !hw.simulated && disk_measured && disk_reserve_ok;
            let ready = authorized_fit;
            let capacity_evidence = build_preflight_capacity_evidence(&pf, &hw);
            let emit_json = *as_json || json_global;
            if emit_json {
                let payload = json!({
                    "preflight": pf,
                    "effective_context": effective_ctx,
                    "simulated": hw.simulated,
                    "disk_measured": disk_measured,
                    "available_disk_mb": avail_disk_mb,
                    "disk_reserve_ok": disk_reserve_ok,
                    "hardware_fits": hardware_fits,
                    "projected_fit": projected_fit,
                    "authorized_fit": authorized_fit,
                    "ready": ready,
                    "budget_fits": {
                        "f16_kv": fits_f16,
                        "q8_0_kv": fits_q8,
                        "q4_0_kv": fits_q4,
                    },
                    "weights_fit_measured": weights_fit_measured,
                    "kv_fit_measured": kv_fit_measured,
                    "kv_projection_heuristic": kv_projection_heuristic,
                    "kv_fit_estimated": kv_fit_estimated,
                    "fit_verified": fit_verified,
                    "fit_verification_status": fit_verification_status,
                    "requires_prism_runtime": pf.requires_prism_runtime(),
                    "uses_prism_hadamard": pf.uses_prism_hadamard(),
                    "logical_layers": pf.logical_layer_count(),
                    "capacity_evidence": capacity_evidence,
                    "budgets": {
                        "f16_kv": budget_f16,
                        "q8_0_kv": budget_q8,
                        "q4_0_kv": budget_q4,
                    }
                });
                write_json_stdout(&payload)?;
            } else {
                write_stdout_line(&format!(
                    "GGUF v{} Preflight: {}",
                    pf.version,
                    path.display()
                ))?;
                write_stdout_line(&format!(
                    "  Architecture : {} ({} tensors, {} params)",
                    pf.architecture, pf.tensor_count, pf.total_params
                ))?;
                write_stdout_line(&format!(
                    "  Layers       : {} physical ({} logical) | Emb: {} | Ctx train: {}",
                    pf.block_count,
                    pf.logical_layer_count(),
                    pf.embedding_length,
                    pf.context_length
                ))?;
                write_stdout_line(&format!(
                    "  Weights      : {:.2} GiB total ({:.2} GiB non-embd + {:.2} GiB token_embd)",
                    pf.total_tensor_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    pf.non_embd_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    pf.token_embd_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                ))?;
                write_stdout_line(&format!(
                    "  Prism PTQ1_0 : {} | Hadamard: {}",
                    pf.requires_prism_runtime(),
                    pf.uses_prism_hadamard()
                ))?;
                let budget_label = if kv_fit_measured {
                    "Measured Header Budget"
                } else {
                    "Projected Budget (heuristic KV/scratch estimate)"
                };
                write_stdout_line(&format!(
                    "  {budget_label} @{effective_ctx} (np=1, swa_full={swa_full}, kv_fit_measured={kv_fit_measured}, defaults_used={}): F16={} MiB | Q8_0={} MiB | Q4_0={} MiB (GPU VRAM Q8_0={} MiB)",
                    budget_q8.defaults_used,
                    budget_f16.total_mib(),
                    budget_q8.total_mib(),
                    budget_q4.total_mib(),
                    budget_q8.gpu_vram_mib(),
                ))?;
                let by_kv = &capacity_evidence.geometry_fit_by_kv_mode;
                write_stdout_line(&format!(
                    "  Capacity Evidence (highest={}): geometry_fit={} tok (f32={} | f16={} | q8_0={} | gsq={} | q4_rot={} | q4k2v={} | turboquant={} | q2_rot={}) | server_allocated={} | prompt_exercised={} | runtime_verified={} | quality_validated={}",
                    capacity_evidence.highest_evidence_level,
                    capacity_evidence.geometry_fit_tokens,
                    by_kv.f32,
                    by_kv.f16,
                    by_kv.q8_0,
                    by_kv.gsq,
                    by_kv.q4_rot,
                    by_kv.q4k2v,
                    by_kv.turboquant,
                    by_kv.q2_rot,
                    capacity_evidence.server_allocated_tokens,
                    capacity_evidence.prompt_exercised_tokens,
                    capacity_evidence.runtime_verified_tokens,
                    capacity_evidence.quality_validated_tokens,
                ))?;
            }
            Ok(())
        }
        EngineCommands::Packs { json: as_json } => {
            if *as_json || json_global {
                write_json_stdout(&RUNTIME_PACKS)?;
            } else {
                write_stdout_line(&format!(
                    "{:<16} {:<18} {:<10} {:<9} {:<15} {:>8}  ARCHIVE",
                    "FAMILY", "VERSION", "OS", "ARCH", "BACKEND", "SIZE MiB"
                ))?;
                for p in RUNTIME_PACKS {
                    write_stdout_line(&format!(
                        "{:<16} {:<18} {:<10} {:<9} {:<15} {:>8.1}  {}",
                        p.family.as_str(),
                        p.version,
                        p.os,
                        p.arch,
                        p.backend.as_str(),
                        p.size_bytes as f64 / (1024.0 * 1024.0),
                        p.archive_name
                    ))?;
                }
            }
            Ok(())
        }
        EngineCommands::Plan {
            model,
            ctx,
            prefer_strata,
            json: as_json,
        } => {
            let Some(spec) = find_boot_model_spec(model) else {
                bail!(
                    "unknown cohort model `{model}`; run `selfware models list` to view supported IDs"
                );
            };
            if *ctx == Some(0) {
                bail!("requested context_length (`--ctx`) must be > 0 (got 0)");
            }
            let hw = crate::engine::hardware_probe::try_probe_hardware()?;
            let resolved_ctx = resolve_boot_model_context(Some(model), *ctx);
            let model_path = boot_dir().join(spec.file_name);
            let preflight = if model_path.exists() {
                Some(inspect_gguf_file(&model_path)?)
            } else {
                None
            };
            let mut plan = plan_cohort_execution(
                spec.id,
                &model_path,
                crate::boot::SERVER_PORT,
                resolved_ctx,
                &hw,
                preflight.as_ref(),
                *prefer_strata,
            )?;
            if preflight.is_none() {
                plan.notes.push(
                    "GGUF not yet downloaded locally; planned from catalog specification (heuristic KV estimate)".into(),
                );
            }
            if *as_json || json_global {
                write_json_stdout(&plan)?;
            } else {
                write_stdout_line(&format!(
                    "Execution Plan for `{}` ({})",
                    spec.id, spec.file_name
                ))?;
                write_stdout_line(&format!("  Runtime family : {}", plan.family.as_str()))?;
                write_stdout_line(&format!("  Backend        : {}", plan.backend.as_str()))?;
                write_stdout_line(&format!(
                    "  Context / KV   : {} ({})",
                    plan.context_length,
                    plan.kv_dtype.as_llama_flag()
                ))?;
                write_stdout_line(&format!(
                    "  GPU layers     : {} | swa_full={}",
                    plan.gpu_layers, plan.swa_full
                ))?;
                if let Some(pack) = &plan.runtime_pack {
                    write_stdout_line(&format!(
                        "  Runtime pack   : {} ({:.1} MiB, sha256={}...)",
                        pack.archive_name,
                        pack.size_bytes as f64 / (1024.0 * 1024.0),
                        &pack.sha256[..12]
                    ))?;
                }
                if !plan.extra_env.is_empty() {
                    let env_str: Vec<String> = plan
                        .extra_env
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect();
                    write_stdout_line(&format!("  Env            : {}", env_str.join(" ")))?;
                }
                write_stdout_line(&format!(
                    "  Args           : {}",
                    plan.server_args.join(" ")
                ))?;
                for note in &plan.notes {
                    write_stdout_line(&format!("  Note           : {note}"))?;
                }
            }
            Ok(())
        }
        EngineCommands::Run {
            model,
            prompt,
            max_tokens,
            temperature,
            ctx_size,
            kv,
            device,
            json: as_json,
        } => {
            if *max_tokens == 0 {
                return Err(anyhow::Error::new(
                    crate::config::BudgetValidationError::new(
                        "max_tokens",
                        "engine run `--max-tokens` must be greater than 0",
                    ),
                ));
            }
            if *ctx_size == Some(0) {
                bail!("requested context_length (`--ctx-size`) must be > 0 (got 0)");
            }
            let pref = ComputeDevicePreference::try_resolve(Some(device.to_preference()))?;
            if pref != ComputeDevicePreference::Auto {
                let probed = probe_all_compute_backends();
                let _ = select_best_backend(pref, &probed)?;
                std::env::set_var("SELFWARE_ENGINE_DEVICE", pref.to_string());
            }
            let loaded_cfg = if ctx_size.is_none() {
                load_optional_engine_config()
            } else {
                None
            };
            let preflight_opt = inspect_gguf_file(model).ok();
            let gguf_ctx = preflight_opt.as_ref().map(|pf| pf.context_length);
            let head_dim = preflight_opt
                .as_ref()
                .map(|pf| pf.key_length as usize)
                .filter(|&d| d > 0)
                .unwrap_or(128);
            let (resolved_ctx, ctx_explicit) = resolve_engine_context_window(
                *ctx_size,
                loaded_cfg.as_ref(),
                model,
                gguf_ctx,
                4096,
            );
            let mut engine = open_native_model_with_provenance(
                model,
                resolved_ctx,
                kv.to_kv_precision(),
                ctx_explicit,
            )?;
            validate_server_startup_device_preference(engine.as_ref(), Some(pref))?;
            let (result, compute_backend, cpu_isa) = run_engine_generation_sample_post_backend(
                engine.as_mut(),
                prompt,
                *max_tokens,
                *temperature,
            )?;
            let cuda_device_ordinal = if compute_backend == ComputeBackendKind::NvidiaCuda {
                engine.cuda_device_ordinal()
            } else {
                None
            };
            let cuda_device_name = if compute_backend == ComputeBackendKind::NvidiaCuda {
                engine.cuda_device_name()
            } else {
                None
            };
            let kv_stats = &result.kv_stats;
            let (measured_kv_ratio, codec_vs_f32, _) =
                compute_effective_kv_compression_ratios(kv_stats, head_dim);
            if *as_json || json_global {
                let kv_json = build_engine_run_kv_cache_json(kv_stats, head_dim);
                let payload = json!({
                    "text": result.text,
                    "token_ids": result.token_ids,
                    "prompt_tokens": result.prompt_tokens,
                    "prefill_ms": result.prefill_ms,
                    "decode_ms": result.decode_ms,
                    "prompt_tps": result.prompt_tps,
                    "decode_tps": result.decode_tps,
                    "finish_reason": result.finish_reason,
                    "engine_kind": EngineKind::InProcessRust,
                    "compute_backend": compute_backend,
                    "cuda_device_ordinal": cuda_device_ordinal,
                    "cuda_device_name": cuda_device_name,
                    "cpu_isa": cpu_isa,
                    "kv_stats": kv_json,
                    "kv_cache": kv_json,
                });
                write_json_stdout(&payload)?;
            } else {
                write_stdout_line(&result.text)?;
                let alloc_mib = kv_stats.allocated_bytes as f64 / (1024.0 * 1024.0);
                let swa_saved_mib = kv_stats.swa_saved_bytes as f64 / (1024.0 * 1024.0);
                eprintln!(
                    "[engine={} | backend={} | isa={} | prompt={} tok ({:.1} tok/s, {:.1} ms) | gen={} tok ({:.1} tok/s, {:.1} ms)]",
                    EngineKind::InProcessRust.as_str(),
                    compute_backend.as_str(),
                    cpu_isa.label(),
                    result.prompt_tokens,
                    result.prompt_tps,
                    result.prefill_ms,
                    result.token_ids.len(),
                    result.decode_tps,
                    result.decode_ms,
                );
                eprintln!(
                    "KV Cache: {} | {:.2} MiB alloc ({:.3}x measured vs F32, {:.2}x codec vs F32, {:.2} MiB SWA saved)",
                    kv_stats.precision, alloc_mib, measured_kv_ratio, codec_vs_f32, swa_saved_mib,
                );
            }
            Ok(())
        }
        EngineCommands::Serve {
            model,
            host,
            port,
            ctx_size,
            kv,
            device,
            prefix_cache,
            no_prefix_cache,
            prefix_cache_idle_secs,
            lora_adapters,
            lora_dir,
        } => {
            let emit_json = json_global;
            if *ctx_size == Some(0) {
                bail!("requested context_length (`--ctx-size`) must be > 0 (got 0)");
            }
            let mut lora_specs: Vec<(String, std::path::PathBuf)> = Vec::new();
            if let Some(dir) = lora_dir {
                lora_specs.extend(crate::engine::discover_lora_adapters_in_dir(dir)?);
            }
            for spec in lora_adapters {
                lora_specs.push(crate::engine::parse_lora_adapter_cli_spec(spec)?);
            }
            let pref = ComputeDevicePreference::try_resolve(Some(device.to_preference()))?;
            if pref != ComputeDevicePreference::Auto {
                let probed = probe_all_compute_backends();
                let _ = select_best_backend(pref, &probed)?;
                std::env::set_var("SELFWARE_ENGINE_DEVICE", pref.to_string());
            }
            let loaded_cfg = if ctx_size.is_none() {
                load_optional_engine_config()
            } else {
                None
            };
            let gguf_ctx = inspect_gguf_file(model).ok().map(|pf| pf.context_length);
            let (resolved_ctx, ctx_explicit) = resolve_engine_context_window(
                *ctx_size,
                loaded_cfg.as_ref(),
                model,
                gguf_ctx,
                4096,
            );
            let mut native_model = open_native_model_with_provenance(
                model,
                resolved_ctx,
                kv.to_kv_precision(),
                ctx_explicit,
            )?;
            validate_server_startup_device_preference(native_model.as_ref(), Some(pref))?;
            for (adapter_id, adapter_dir) in &lora_specs {
                native_model
                    .register_lora_adapter_dir(adapter_id, adapter_dir)
                    .with_context(|| {
                        format!(
                            "failed to load LoRA adapter `{adapter_id}` from {}",
                            adapter_dir.display()
                        )
                    })?;
            }
            let loaded_loras = native_model.loaded_lora_adapters();
            let kv_stats = native_model.kv_stats();
            let max_ctx = native_model.max_context();
            let model_supports_prefix_cache = native_model.supports_prefix_cache();
            let env_cfg = NativeServerConfig::from_env();
            let idle_timeout = if *prefix_cache_idle_secs != DEFAULT_PREFIX_CACHE_IDLE_SECS {
                Duration::from_secs(*prefix_cache_idle_secs)
            } else {
                env_cfg.prefix_cache_idle_timeout
            };
            let server_config = NativeServerConfig {
                prefix_cache: resolve_serve_prefix_cache(
                    *prefix_cache,
                    *no_prefix_cache,
                    cli_prefix_cache_explicit(),
                    env_cfg.prefix_cache,
                ),
                prefix_cache_idle_timeout: idle_timeout,
            };
            let requested_prefix_cache = server_config.prefix_cache;
            let bind_host = host.clone();
            let bind_port = *port;
            let model_file_stem = model
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string);
            let model_file_name = model
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_string);
            run_async_for_cli(async move {
                let handle = spawn_native_openai_server_with_device(
                    native_model,
                    &bind_host,
                    bind_port,
                    server_config,
                    pref,
                )
                .await?;
                if let Some(stem) = model_file_stem {
                    handle.register_model_alias(stem);
                }
                if let Some(fname) = model_file_name {
                    handle.register_model_alias(fname);
                }
                if emit_json {
                    write_json_stdout(&json!({
                        "ok": true,
                        "event": "server_started",
                        "engine_kind": EngineKind::InProcessRust,
                        "model_id": handle.model_id(),
                        "architecture": handle.architecture(),
                        "compute_backend": handle.compute_backend(),
                        "cuda_device_ordinal": handle.cuda_device_ordinal(),
                        "cuda_device_name": handle.cuda_device_name(),
                        "cpu_isa": handle.cpu_isa(),
                        "max_context": max_ctx,
                        "kv_precision": kv_stats.precision.to_string(),
                        "prefix_cache_enabled": handle.prefix_cache_enabled(),
                        "prefix_cache_idle_secs": idle_timeout.as_secs(),
                        "loaded_lora_adapters": loaded_loras,
                        "base_url": handle.base_url(),
                        "health_url": handle.health_url(),
                    }))?;
                } else {
                    write_stdout_line(&format!(
                        "Selfware Native Pure-Rust Inference Server ({})",
                        EngineKind::InProcessRust.as_str()
                    ))?;
                    write_stdout_line(&format!(
                        "  Model        : {} ({})",
                        handle.model_id(),
                        handle.architecture()
                    ))?;
                    write_stdout_line(&format!(
                        "  Backend      : {}",
                        handle.compute_backend().as_str()
                    ))?;
                    write_stdout_line(&format!("  CPU ISA      : {}", handle.cpu_isa().label()))?;
                    write_stdout_line(&format!(
                        "  Context / KV : {} tokens (precision: {})",
                        max_ctx, kv_stats.precision
                    ))?;
                    if !loaded_loras.is_empty() {
                        let names: Vec<String> = loaded_loras
                            .iter()
                            .map(|a| {
                                format!("{} (r={}, sha256={:.12})", a.adapter_id, a.rank, a.sha256)
                            })
                            .collect();
                        write_stdout_line(&format!("  LoRA Adapters: {}", names.join(", ")))?;
                    }
                    if handle.prefix_cache_enabled() {
                        if idle_timeout.is_zero() {
                            write_stdout_line("  Prefix Cache : enabled (idle eviction disabled)")?;
                        } else {
                            write_stdout_line(&format!(
                                "  Prefix Cache : enabled (idle eviction {}s)",
                                idle_timeout.as_secs()
                            ))?;
                        }
                    } else if requested_prefix_cache && !model_supports_prefix_cache {
                        write_stdout_line(&format!(
                            "  Prefix Cache : disabled (not supported by {} architecture)",
                            handle.architecture()
                        ))?;
                    } else {
                        write_stdout_line("  Prefix Cache : disabled")?;
                    }
                    write_stdout_line(&format!("  OpenAI URL   : {}", handle.base_url()))?;
                    write_stdout_line(&format!("  Health URL   : {}", handle.health_url()))?;
                    write_stdout_line("  Press Ctrl+C to stop.")?;
                }

                wait_for_serve_shutdown().await;
                if !emit_json {
                    eprintln!("Shutting down native inference server...");
                }
                let shutdown_outcome = handle.shutdown().await;
                if !shutdown_outcome.is_clean() {
                    bail!("native inference server shutdown failed: {shutdown_outcome:?}");
                }
                if emit_json {
                    write_json_stdout(&json!({
                        "ok": true,
                        "event": "server_stopped",
                        "shutdown_outcome": format!("{shutdown_outcome:?}"),
                    }))?;
                }
                Ok(())
            })
        }
    }
}

/// Find an executable in `PATH` without spawning a subprocess.
fn find_executable_in_path(candidates: &[&str]) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        for &name in candidates {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn detect_installed_external_runtimes() -> Vec<serde_json::Value> {
    let llama_hit = find_llama_server();
    let ollama_hit = if cfg!(windows) {
        find_executable_in_path(&["ollama.exe", "ollama"])
    } else {
        find_executable_in_path(&["ollama"])
    };
    let mlx_hit = find_executable_in_path(&["mlx_lm.server", "mlx_lm"]);
    let vllm_hit = if cfg!(windows) {
        find_executable_in_path(&["vllm.exe", "vllm"])
    } else {
        find_executable_in_path(&["vllm"])
    };

    [
        ("llama-server", llama_hit),
        ("ollama", ollama_hit),
        ("mlx_lm.server", mlx_hit),
        ("vllm", vllm_hit),
    ]
    .into_iter()
    .map(|(name, hit)| {
        json!({
            "name": name,
            "installed": hit.is_some(),
            "path": hit.map(|p| p.display().to_string()),
        })
    })
    .collect()
}

#[derive(Debug, Clone, Copy)]
struct DiskFitState {
    measured: bool,
    simulated: bool,
    ok: bool,
    required_mb: u64,
    available_mb: u64,
}

fn describe_model_fit_reason(
    hw: &HardwareProfile,
    model_id: &str,
    req_mb: u64,
    memory_ok: bool,
    fit_verified: bool,
    disk: DiskFitState,
) -> String {
    let accel_mb = hw.effective_accelerator_memory_mb();
    let backend = hw.preferred_backend();
    let has_unified = hw.primary_gpu().is_some_and(|g| g.unified_memory);
    let discrete_vram = if backend.is_gpu() && !has_unified {
        hw.usable_discrete_vram_mb()
    } else {
        0
    };

    if !hw.ram_available_measured {
        return "Host available RAM was not measured; refusing to claim fit.".to_string();
    }

    if !disk.measured && !disk.simulated && memory_ok {
        return "Free disk space was not measured; refusing to claim fit without a disk measurement."
            .to_string();
    }

    if (disk.measured || disk.simulated) && !disk.ok {
        return format!(
            "Insufficient free disk space ({} MiB free < {} MiB needed including 4096 MiB reserve).",
            disk.available_mb, disk.required_mb
        );
    }

    let disk_unmeasured_suffix = if !disk.measured && !disk.simulated {
        " Free disk space was also not measured."
    } else {
        ""
    };

    if memory_ok {
        let (fit_head, kv_basis) = if hw.simulated {
            ("Fits simulated hardware", "heuristic KV estimate")
        } else if fit_verified {
            (
                "Verified fit against measured hardware",
                "inspected GGUF KV header",
            )
        } else {
            ("Fits projected hardware budget", "heuristic KV estimate")
        };
        if discrete_vram >= req_mb {
            format!(
                "{fit_head} in discrete GPU VRAM ({discrete_vram} MiB usable >= {req_mb} MiB required on `{}`, {kv_basis}).",
                backend.as_str()
            )
        } else if has_unified {
            format!(
                "{fit_head} in unified working set ({accel_mb} MiB usable >= {req_mb} MiB required on `{}`, {kv_basis}).",
                backend.as_str()
            )
        } else {
            format!(
                "{fit_head} in host RAM ({} MiB free >= {req_mb} MiB required across {} `{}` cores, {kv_basis}).",
                hw.ram_available_mb,
                hw.cpu_cores,
                hw.cpu_isa.label()
            )
        }
    } else if (model_id == INKLING_2_MINI_MODEL_ID || model_id == BONSAI_27B_MODEL_ID)
        && discrete_vram == 0
        && !has_unified
        && hw.ram_available_mb >= req_mb
    {
        let cpu_floor = if model_id == INKLING_2_MINI_MODEL_ID {
            16_384
        } else {
            12_288
        };
        if hw.cpu_cores < 8 {
            format!(
                "CPU-only host has {} cores (< 8 cores needed for responsive 27B/MoE prefill).{disk_unmeasured_suffix}",
                hw.cpu_cores
            )
        } else {
            format!(
                "CPU-only host has {} MiB free RAM (< {cpu_floor} MiB safe CPU floor including OS/scratch headroom).{disk_unmeasured_suffix}",
                hw.ram_available_mb
            )
        }
    } else if discrete_vram > 0 {
        format!(
            "Needs {req_mb} MiB VRAM (have {discrete_vram} MiB usable discrete VRAM and {} MiB free host RAM).{disk_unmeasured_suffix}",
            hw.ram_available_mb
        )
    } else if has_unified {
        format!(
            "Needs {req_mb} MiB unified working set (have {accel_mb} MiB usable working set / {} MiB free RAM).{disk_unmeasured_suffix}",
            hw.ram_available_mb
        )
    } else {
        format!(
            "Needs {req_mb} MiB free RAM (have {} MiB free RAM).{disk_unmeasured_suffix}",
            hw.ram_available_mb
        )
    }
}

#[cfg(test)]
fn evaluate_models_fit_cohort(
    hw: &HardwareProfile,
    avail_disk_mb: u64,
    disk_measured: bool,
    is_downloaded: impl Fn(&crate::boot::model::BootModelSpec) -> bool,
) -> Vec<serde_json::Value> {
    evaluate_models_fit_cohort_with_paths(hw, avail_disk_mb, disk_measured, |spec| {
        if is_downloaded(spec) {
            Some((None, true))
        } else {
            None
        }
    })
}

fn cohort_default_preflight_kv_dtype(spec_id: &str) -> KvCacheDtype {
    match crate::cli::guide_cmd::find_guide_model(spec_id).map(|g| g.default_kv_precision) {
        Some(KvPrecision::F32 | KvPrecision::F16) => KvCacheDtype::F16,
        Some(KvPrecision::Q8_0) => KvCacheDtype::Q8_0,
        _ => KvCacheDtype::Q4_0,
    }
}

fn evaluate_models_fit_cohort_with_paths(
    hw: &HardwareProfile,
    avail_disk_mb: u64,
    disk_measured: bool,
    resolve_local_model: impl Fn(&crate::boot::model::BootModelSpec) -> Option<(Option<PathBuf>, bool)>,
) -> Vec<serde_json::Value> {
    let effective_disk_measured = !hw.simulated && disk_measured;
    let disk_simulated = hw.simulated && hw.disk_available_mb.is_some();
    let has_discrete_gpu = hw.preferred_backend().is_gpu()
        && hw
            .primary_gpu()
            .is_some_and(|g| !g.unified_memory && g.vram_total_mb > 0);
    let mut rows = Vec::with_capacity(BOOT_MODELS.len());
    for spec in BOOT_MODELS {
        let ctx = resolve_boot_model_context(Some(spec.id), None);
        let local_entry = if hw.simulated {
            None
        } else {
            resolve_local_model(spec)
        };
        let downloaded = local_entry.as_ref().is_some_and(|(_, dl)| *dl);
        let inspected_budget = local_entry
            .and_then(|(path_opt, _)| path_opt)
            .and_then(|path| inspect_gguf_file(&path).ok())
            .filter(|pf| pf.tensor_count > 0 && pf.total_tensor_bytes > 0)
            .map(|pf| {
                let kv_dtype = cohort_default_preflight_kv_dtype(spec.id);
                let budget =
                    pf.estimate_memory_budget(ctx, kv_dtype, 1, !pf.is_inkling2_loop(), 128);
                (pf, budget)
            });

        let mut req_ram_mb = required_ram_mb_for_spec(spec, ctx);
        if let Some((_, ref budget)) = inspected_budget {
            req_ram_mb = req_ram_mb.max(budget.total_mib());
        }
        let model_mb = spec.size_bytes.div_ceil(1024 * 1024);
        let req_disk_mb = if downloaded {
            64
        } else {
            model_mb.saturating_add(crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB)
        };
        let fits_hw = hw.can_fit_cohort_model(spec.id, ctx);
        let preflight_fits = inspected_budget
            .as_ref()
            .is_none_or(|(_, budget)| preflight_budget_fits_hardware(hw, budget));
        let memory_ok = hw.ram_available_measured && fits_hw && preflight_fits;
        let disk_ok = crate::boot::model::check_download_disk_reserve_with_provenance(
            spec.id,
            spec.size_bytes,
            downloaded,
            avail_disk_mb,
            effective_disk_measured,
            disk_simulated,
        )
        .is_ok();
        let projected_fit = memory_ok && disk_ok;

        let min_weight_mb = model_mb.saturating_add(128);
        let measured_host_ram_mb = if hw.ram_available_measured {
            hw.ram_available_mb
        } else {
            0
        };
        let measured_discrete_vram_mb = if has_discrete_gpu
            && hw.can_offload_gpu_memory(min_weight_mb)
            && hw
                .primary_gpu()
                .is_some_and(|g| !g.unified_memory && g.vram_free_measured)
        {
            hw.usable_discrete_vram_mb()
        } else {
            0
        };
        let weights_fit_measured = !hw.simulated
            && hw.ram_available_measured
            && measured_host_ram_mb.max(measured_discrete_vram_mb) >= min_weight_mb;

        let header_kv_complete = inspected_budget
            .as_ref()
            .is_some_and(|(_, budget)| !budget.defaults_used);
        let kv_projection_heuristic = !header_kv_complete;
        let kv_fit_estimated = kv_projection_heuristic;
        let kv_fit_measured = !hw.simulated && header_kv_complete;
        let fit_verification_status =
            crate::engine::hardware_probe::classify_fit_verification_status_with_fit(
                hw.simulated,
                !hw.simulated && hw.ram_available_measured,
                projected_fit,
                weights_fit_measured,
                kv_projection_heuristic,
            );
        let fit_verified = fit_verification_status == "verified";
        let authorized_fit = fit_verified
            && projected_fit
            && !hw.simulated
            && hw.ram_available_measured
            && effective_disk_measured
            && disk_ok;
        let ready = authorized_fit;

        let fit_reason = describe_model_fit_reason(
            hw,
            spec.id,
            req_ram_mb,
            memory_ok,
            fit_verified,
            DiskFitState {
                measured: effective_disk_measured,
                simulated: disk_simulated,
                ok: disk_ok,
                required_mb: req_disk_mb,
                available_mb: avail_disk_mb,
            },
        );

        rows.push(json!({
            "id": spec.id,
            "file_name": spec.file_name,
            "context_length": ctx,
            "required_ram_mb": req_ram_mb,
            "available_ram_mb": hw.ram_available_mb,
            "effective_accelerator_memory_mb": hw.effective_accelerator_memory_mb(),
            "simulated": hw.simulated,
            "weights_fit_measured": weights_fit_measured,
            "kv_fit_measured": kv_fit_measured,
            "kv_projection_heuristic": kv_projection_heuristic,
            "kv_fit_estimated": kv_fit_estimated,
            "fit_verified": fit_verified,
            "fit_verification_status": fit_verification_status,
            "projected_fit": projected_fit,
            "authorized_fit": authorized_fit,
            "memory_ok": memory_ok,
            "ram_ok": memory_ok,
            "disk_measured": effective_disk_measured,
            "disk_simulated": disk_simulated,
            "required_disk_mb": req_disk_mb,
            "available_disk_mb": avail_disk_mb,
            "disk_ok": disk_ok,
            "ready": ready,
            "downloaded": downloaded,
            "fit_reason": fit_reason,
        }));
    }
    rows
}

fn build_realistic_expectations(hw: &HardwareProfile, recommended_id: &str) -> serde_json::Value {
    let is_gpu = hw.preferred_backend().is_gpu();
    let (speed_class, max_ctx, workflow_scope) = match recommended_id {
        INKLING_2_MINI_MODEL_ID => {
            let speed = if is_gpu {
                "fast-gpu (45–130+ tok/s sparse MoE decode)"
            } else {
                "moderate-cpu-moe (12–30 tok/s sparse 8-of-128 active experts)"
            };
            let max_ctx = if hw.can_fit_cohort_model(INKLING_2_MINI_MODEL_ID, 131_072) {
                131_072
            } else if hw.can_fit_cohort_model(INKLING_2_MINI_MODEL_ID, 65_536) {
                65_536
            } else {
                32_768
            };
            (
                speed,
                max_ctx,
                "Full multi-file repository engineering, multi-step tool chains, test-driven debugging, and cross-module refactoring.",
            )
        }
        BONSAI_27B_MODEL_ID => {
            let speed = if is_gpu {
                "moderate-gpu (20–55 tok/s dense 27B PTQ1_0 decode)"
            } else {
                "slow-cpu-dense (4–12 tok/s dense 27B CPU decode)"
            };
            let max_ctx = if hw.can_fit_cohort_model(BONSAI_27B_MODEL_ID, 65_536) {
                65_536
            } else {
                32_768
            };
            (
                speed,
                max_ctx,
                "Multi-file repository edits, grounded code reviews, tool-assisted debugging, and medium-horizon coding tasks.",
            )
        }
        "lfm3-1.7b-gsq-1gb" => {
            let speed = if is_gpu {
                "very-fast-gpu (90–220+ tok/s 1.7B hybrid decode)"
            } else {
                "fast-cpu (25–85 tok/s 1.7B hybrid ShortConv+GQA decode)"
            };
            let max_ctx = if hw.can_fit_cohort_model("lfm3-1.7b-gsq-1gb", LFM3_CTX_256K) {
                LFM3_CTX_256K
            } else if hw.can_fit_cohort_model("lfm3-1.7b-gsq-1gb", LFM3_CTX_128K) {
                LFM3_CTX_128K
            } else {
                LFM3_CTX_64K
            };
            (
                speed,
                max_ctx,
                "Fast single-file edits, focused bug fixes, shell/git tool routing, and long-context repo Q&A (not deep multi-file architectural refactors).",
            )
        }
        "boot-assistant" => (
            "ultra-fast-lightweight (80–240+ tok/s 270M setup & routing)",
            32_768usize,
            "Setup wizard guidance, endpoint scouting, guardrail checks, and single-tool dispatch (too small for autonomous multi-file coding; pair with a LAN/cloud endpoint for repo engineering).",
        ),
        _ => (
            "remote-endpoint-required (< 520 MiB free local RAM)",
            1_000_000usize,
            "Local neural inference is unsafe below 520 MiB free RAM; connect an OpenRouter, Ollama LAN, vLLM, or Selfware Design endpoint for full multi-file repository engineering.",
        ),
    };

    json!({
        "speed_class": speed_class,
        "max_recommended_context": max_ctx,
        "workflow_scope": workflow_scope,
    })
}

fn recommended_next_command(recommended_id: &str) -> String {
    if recommended_id == "openrouter-free" {
        "selfware boot".to_string()
    } else if cfg!(windows) {
        format!("$env:SELFWARE_BOOT_MODEL=\"{recommended_id}\"; selfware")
    } else {
        format!("SELFWARE_BOOT_MODEL={recommended_id} selfware")
    }
}

/// Execute `selfware models <subcommand>`.
#[cfg(test)]
pub(crate) async fn run_models_command_with_offline(
    cmd: &ModelsCommands,
    config_path: Option<&Path>,
    json_global: bool,
    offline_global: bool,
) -> Result<()> {
    let mut emitted = false;
    run_models_command_with_offline_tracked(
        cmd,
        config_path,
        json_global,
        offline_global,
        &mut emitted,
    )
    .await
}

pub(crate) async fn run_models_command_with_offline_tracked(
    cmd: &ModelsCommands,
    config_path: Option<&Path>,
    json_global: bool,
    offline_global: bool,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    let emit_json = json_global || crate::output::is_json_mode() || models_command_wants_json(cmd);
    let _suppress_hash_stderr =
        crate::boot::hf_hub::ScopedSuppressHashProgressStderr::enter(emit_json);
    match run_models_command_inner(
        cmd,
        config_path,
        emit_json,
        offline_global,
        json_stdout_emitted,
    )
    .await
    {
        Ok(()) => {
            if emit_json {
                *json_stdout_emitted = true;
            }
            Ok(())
        }
        Err(err) => {
            if emit_json && !*json_stdout_emitted {
                let code = classify_models_cli_error_code(&err);
                write_json_stdout(&json!({
                    "ok": false,
                    "error": format!("{err:#}"),
                    "error_code": code,
                    "guardrails_triggered": [code],
                }))?;
                *json_stdout_emitted = true;
            }
            Err(err)
        }
    }
}

fn config_path_requests_offline_mode(config_path: Option<&Path>) -> bool {
    let env_cfg = std::env::var("SELFWARE_CONFIG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let Some(cp) = config_path.map(Path::to_path_buf).or(env_cfg) else {
        return false;
    };
    if let Ok(raw) = std::fs::read_to_string(&cp) {
        if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
            if val
                .get("agent")
                .and_then(|a| a.get("offline_mode"))
                .and_then(|v| v.as_bool())
                == Some(true)
            {
                return true;
            }
        }
    }
    let prev = crate::config::config_line_suppressed();
    crate::config::set_config_line_suppressed(true);
    let loaded = crate::config::Config::load(cp.to_str()).ok();
    crate::config::set_config_line_suppressed(prev);
    loaded.is_some_and(|c| c.agent.offline_mode)
}

fn resolve_verified_fit_catalog_path(
    boot_cache_dir: &Path,
    exe_dir: Option<&Path>,
    env_boot_model: Option<&str>,
    spec: &crate::boot::model::BootModelSpec,
) -> Option<(Option<PathBuf>, bool)> {
    let direct = boot_cache_dir.join(spec.file_name);
    if crate::boot::hf_hub::check_verified_catalog_spec_cached(&direct, spec) {
        return Some((Some(direct), true));
    }
    if let Some(raw_env) = env_boot_model.map(str::trim).filter(|s| !s.is_empty()) {
        let env_path = PathBuf::from(raw_env);
        let matches_other_catalog_name =
            env_path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|fname| {
                    !fname.eq_ignore_ascii_case(spec.file_name)
                        && BOOT_MODELS.iter().any(|other| {
                            other.id != spec.id && other.file_name.eq_ignore_ascii_case(fname)
                        })
                });
        if !matches_other_catalog_name
            && crate::boot::hf_hub::check_verified_catalog_spec_cached(&env_path, spec)
        {
            return Some((Some(env_path), true));
        }
    }
    if let Some(exe) = exe_dir {
        for cand in [
            exe.join("models").join(spec.file_name),
            exe.join(spec.file_name),
            exe.join("boot").join(spec.file_name),
        ] {
            if crate::boot::hf_hub::check_verified_catalog_spec_cached(&cand, spec) {
                return Some((Some(cand), true));
            }
        }
    }
    None
}

async fn run_models_command_inner(
    cmd: &ModelsCommands,
    config_path: Option<&Path>,
    json_global: bool,
    offline_global: bool,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    let effective_offline = offline_global
        || crate::boot::offline_fallback::is_process_offline_mode()
        || crate::boot::hf_hub::is_hf_offline_env()
        || config_path_requests_offline_mode(config_path);
    use std::io::IsTerminal;

    match cmd {
        ModelsCommands::List { json: as_json } => {
            if *as_json || json_global {
                let items: Vec<_> = BOOT_MODELS
                    .iter()
                    .map(|m| {
                        json!({
                            "id": m.id,
                            "file_name": m.file_name,
                            "size_bytes": m.size_bytes,
                            "size_gib": (m.size_bytes as f64) / (1024.0 * 1024.0 * 1024.0),
                            "sha256": m.sha256,
                            "url": m.url,
                            "description": m.description,
                        })
                    })
                    .collect();
                write_json_stdout(&items)?;
            } else {
                write_stdout_line(&format!(
                    "{:<32} {:>9}  DESCRIPTION",
                    "MODEL ID", "SIZE GiB"
                ))?;
                for m in BOOT_MODELS {
                    write_stdout_line(&format!(
                        "{:<32} {:>9.2}  {}",
                        m.id,
                        (m.size_bytes as f64) / (1024.0 * 1024.0 * 1024.0),
                        m.description
                    ))?;
                }
            }
            Ok(())
        }
        ModelsCommands::Fit { json: as_json } => {
            let mut hw = crate::engine::hardware_probe::try_probe_hardware()?;
            if !hw.simulated {
                let mem = measure_memory_snapshot();
                if let Some(child_rss) = mem.llama_server_rss_mb {
                    hw.ram_available_mb = hw
                        .ram_available_mb
                        .saturating_add(child_rss)
                        .min(hw.ram_total_mb);
                }
            }
            let dir = boot_dir();
            let (avail_disk_mb, disk_measured) = if hw.simulated {
                (hw.disk_available_mb.unwrap_or(0), false)
            } else {
                crate::boot::detect_available_disk_measured(&dir)
            };
            let disk_simulated = hw.simulated && hw.disk_available_mb.is_some();
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            let env_model = std::env::var("SELFWARE_BOOT_MODEL").ok();

            let rows =
                evaluate_models_fit_cohort_with_paths(&hw, avail_disk_mb, disk_measured, |spec| {
                    resolve_verified_fit_catalog_path(
                        &dir,
                        exe_dir.as_deref(),
                        env_model.as_deref(),
                        spec,
                    )
                });

            let recommended_id = hw.recommended_cohort_model_id();
            let hardware_explanation = hw.recommendation_rationale();
            let realistic_expectations = build_realistic_expectations(&hw, recommended_id);
            let external_runtimes = detect_installed_external_runtimes();
            let next_cmd = recommended_next_command(recommended_id);

            let rec_row = rows
                .iter()
                .find(|r| r["id"].as_str() == Some(recommended_id));
            let top_kv_measured = rec_row
                .and_then(|r| r["kv_fit_measured"].as_bool())
                .unwrap_or(false);
            let top_kv_heuristic = rec_row
                .and_then(|r| r["kv_projection_heuristic"].as_bool())
                .unwrap_or(true);
            let top_fit_verified = rec_row
                .and_then(|r| r["fit_verified"].as_bool())
                .unwrap_or(false);
            let top_projected_fit = rec_row
                .and_then(|r| r["projected_fit"].as_bool())
                .unwrap_or(false);
            let top_authorized_fit = rec_row
                .and_then(|r| r["authorized_fit"].as_bool())
                .unwrap_or(false);
            let top_fit_status = rec_row
                .and_then(|r| r["fit_verification_status"].as_str())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    crate::engine::hardware_probe::classify_fit_verification_status(
                        hw.simulated,
                        false,
                        true,
                    )
                    .to_string()
                });

            if *as_json || json_global {
                let payload = json!({
                    "hardware": hw,
                    "simulated": hw.simulated,
                    "kv_fit_measured": top_kv_measured,
                    "kv_projection_heuristic": top_kv_heuristic,
                    "kv_fit_estimated": top_kv_heuristic,
                    "fit_verified": top_fit_verified,
                    "projected_fit": top_projected_fit,
                    "authorized_fit": top_authorized_fit,
                    "ready": top_authorized_fit,
                    "fit_verification_status": top_fit_status,
                    "disk_measured": disk_measured,
                    "recommended_model_id": recommended_id,
                    "hardware_explanation": hardware_explanation,
                    "realistic_expectations": realistic_expectations,
                    "detected_external_runtimes": external_runtimes,
                    "next_command": next_cmd,
                    "cohort": rows,
                });
                write_json_stdout(&payload)?;
            } else {
                write_stdout_line(&format!("Cohort Fit Check — {}", hw.summary_line()))?;
                write_stdout_line(&format!("  Recommended model : {recommended_id}"))?;
                write_stdout_line(&format!("  Why               : {hardware_explanation}"))?;
                if !disk_measured && !disk_simulated {
                    write_stdout_line(
                        "  Disk status       : UNMEASURED (free disk space was not measured)",
                    )?;
                }
                write_stdout_line(&format!(
                    "  Expected speed    : {}",
                    realistic_expectations["speed_class"].as_str().unwrap_or("")
                ))?;
                write_stdout_line(&format!(
                    "  Max rec. context  : {} tokens",
                    realistic_expectations["max_recommended_context"]
                        .as_u64()
                        .unwrap_or(0)
                ))?;
                write_stdout_line(&format!(
                    "  Realistic scope   : {}\n",
                    realistic_expectations["workflow_scope"]
                        .as_str()
                        .unwrap_or("")
                ))?;
                for row in &rows {
                    let ok = if row["authorized_fit"].as_bool().unwrap_or(false)
                        && row["fit_verified"].as_bool().unwrap_or(false)
                    {
                        "FIT"
                    } else if row["projected_fit"].as_bool().unwrap_or(false) {
                        "PROJ"
                    } else if !row["disk_measured"].as_bool().unwrap_or(true) {
                        "DISK UNMEASURED"
                    } else {
                        "LOW"
                    };
                    let cached = if row["downloaded"].as_bool().unwrap_or(false) {
                        "cached"
                    } else {
                        "remote"
                    };
                    write_stdout_line(&format!(
                        "  [{ok:<4}] {:<30} ctx={:<7} req={:<6} MiB ({cached}) — {}",
                        row["id"].as_str().unwrap_or(""),
                        row["context_length"].as_u64().unwrap_or(0),
                        row["required_ram_mb"].as_u64().unwrap_or(0),
                        row["fit_reason"].as_str().unwrap_or(""),
                    ))?;
                }
                let installed_names: Vec<&str> = external_runtimes
                    .iter()
                    .filter(|r| r["installed"].as_bool().unwrap_or(false))
                    .filter_map(|r| r["name"].as_str())
                    .collect();
                let rt_summary = if installed_names.is_empty() {
                    "none in PATH (`selfware` auto-downloads verified llama-server/PrismML packs on demand)".to_string()
                } else {
                    installed_names.join(", ")
                };
                write_stdout_line(&format!("\n  Detected runtimes : {rt_summary}"))?;
                write_stdout_line(&format!("  Next command      : {next_cmd}"))?;
            }
            Ok(())
        }
        ModelsCommands::Inspect {
            path,
            json: as_json,
        } => {
            let emit_json = *as_json || json_global;
            if let Err(err) = crate::boot::model::validate_safe_host_target_path(path) {
                let msg = format!("{err:#}");
                if emit_json {
                    write_json_stdout(&json!({
                        "ok": false,
                        "error": msg,
                        "error_code": "unsafe_target_path",
                        "guardrails_triggered": ["unsafe_target_path"],
                    }))?;
                    *json_stdout_emitted = true;
                }
                return Err(err);
            }
            if let Ok(meta) = std::fs::symlink_metadata(path) {
                if crate::boot::model::metadata_is_symlink_or_reparse(&meta) {
                    let msg = format!("refusing symlinked GGUF path {}", path.display());
                    if emit_json {
                        write_json_stdout(&json!({
                            "ok": false,
                            "error": msg,
                            "error_code": "symlink_target_refused",
                            "guardrails_triggered": ["symlink_target_refused"],
                        }))?;
                        *json_stdout_emitted = true;
                    }
                    bail!("{msg}");
                }
            }
            run_engine_command_with_options_tracked(
                &EngineCommands::Preflight {
                    path: path.clone(),
                    ctx: None,
                    json: emit_json,
                },
                emit_json,
                offline_global,
                json_stdout_emitted,
            )
        }
        ModelsCommands::Search(super::args::ModelsSearchArgs {
            query,
            source,
            task,
            quant,
            arch,
            kv,
            min_ctx,
            max_ram_mb,
            max_disk_mb,
            cached_only,
            trending,
            limit,
            json: as_json,
        }) => {
            let emit_json = *as_json || json_global;
            let parsed_source = match crate::boot::hf_hub::ModelSource::from_cli_str(source) {
                Ok(s) => s,
                Err(err) => {
                    if emit_json {
                        write_json_stdout(&json!({
                            "ok": false,
                            "error": format!("{err:#}"),
                            "error_code": "invalid_source",
                            "guardrails_triggered": ["invalid_source"],
                        }))?;
                        *json_stdout_emitted = true;
                    }
                    return Err(err);
                }
            };
            let discovery_query = crate::boot::hf_hub::ModelDiscoveryQuery {
                query: query.clone(),
                source: parsed_source,
                task: task.clone(),
                quant: quant.map(|q| q.as_filter_str().to_string()),
                arch: arch.clone(),
                kv: kv.and_then(|k| k.to_kv_precision()),
                min_ctx: *min_ctx,
                max_ram_mb: *max_ram_mb,
                max_disk_mb: *max_disk_mb,
                cached_only: *cached_only,
                trending: *trending,
                offline: effective_offline,
                limit: *limit,
                cache_dir: boot_dir(),
                hardware_override: None,
                simulated_free_disk_mb: None,
            };
            match crate::boot::hf_hub::search_models(&discovery_query).await {
                Ok(mut report) => {
                    for m in &mut report.models {
                        if m.source == "catalog" {
                            m.fit_reason = sanitize_heuristic_catalog_fit_reason(&m.fit_reason);
                        }
                    }
                    if emit_json {
                        write_json_stdout(&report)?;
                    } else {
                        write_stdout_line(&format!(
                            "Model Discovery ({}, offline_fallback={}, {} match(es)):",
                            report.source, report.offline_fallback, report.count
                        ))?;
                        if let Some(ref w) = report.warning {
                            write_stdout_line(&format!("  [WARN] {w}"))?;
                        }
                        for m in &report.models {
                            let badge = if m.fit_verified && m.authorized_fit {
                                "FIT"
                            } else if m.projected_fit {
                                "PROJ"
                            } else {
                                "NOFIT"
                            };
                            let cached = if m.cached_on_disk { "cached" } else { "remote" };
                            write_stdout_line(&format!(
                                "  [{badge:<5}] {:<36} src={:<11} arch={:<10} quant={:<10} kv={:<12} req={}MiB ({cached}) — {}",
                                m.id,
                                m.source,
                                m.architecture,
                                m.quantization,
                                m.kv_precision,
                                m.required_ram_mb,
                                m.fit_reason
                            ))?;
                        }
                    }
                    Ok(())
                }
                Err(err) => {
                    if emit_json {
                        let msg = format!("{err:#}");
                        let code = if msg.contains("invalid_simulated_hardware_json") {
                            "invalid_simulated_hardware_json"
                        } else if msg.contains("offline_egress_blocked") {
                            "offline_egress_blocked"
                        } else {
                            "invalid_search_filter"
                        };
                        write_json_stdout(&json!({
                            "ok": false,
                            "error": msg,
                            "error_code": code,
                            "guardrails_triggered": [code],
                        }))?;
                        *json_stdout_emitted = true;
                    }
                    Err(err)
                }
            }
        }
        ModelsCommands::Select(super::args::ModelsSelectArgs {
            source,
            ctx,
            prefer,
            simulate_hardware_json,
            json: as_json,
        }) => {
            let emit_json = *as_json || json_global;
            let hw_override =
                match parse_cli_simulated_hardware_json(simulate_hardware_json.as_deref()) {
                    Ok(hw) => hw,
                    Err(err) => {
                        if emit_json {
                            write_json_stdout(&json!({
                                "ok": false,
                                "feasible": false,
                                "error": format!("Invalid --simulate-hardware-json: {err:#}"),
                                "error_code": "invalid_simulated_hardware_json",
                                "guardrails_triggered": ["invalid_simulated_hardware_json"],
                            }))?;
                            *json_stdout_emitted = true;
                        }
                        return Err(err);
                    }
                };

            let mut outcome = crate::boot::hf_hub::select_best_model(
                source.as_deref(),
                *ctx,
                prefer.as_deref(),
                hw_override,
                &boot_dir(),
            )
            .await;
            outcome.reason = sanitize_heuristic_catalog_fit_reason(&outcome.reason);
            outcome.rationale = sanitize_heuristic_catalog_fit_reason(&outcome.rationale);
            if let Some(ref mut cand) = outcome.selected {
                if cand.source == "catalog" {
                    cand.fit_reason = sanitize_heuristic_catalog_fit_reason(&cand.fit_reason);
                }
            }

            if emit_json {
                write_json_stdout(&outcome)?;
                *json_stdout_emitted = true;
            } else if outcome.ok && outcome.feasible {
                write_stdout_line(&format!(
                    "Selected `{}` (ctx={}, kv={}, req={} MiB) — {}",
                    outcome.model_id.as_deref().unwrap_or(""),
                    outcome.context_length.unwrap_or(0),
                    outcome.kv_precision.as_deref().unwrap_or("auto"),
                    outcome.required_ram_mb.unwrap_or(0),
                    outcome.reason
                ))?;
            } else {
                write_stdout_line(&format!(
                    "Selection refused: {}",
                    outcome.error.as_deref().unwrap_or(&outcome.reason)
                ))?;
            }
            if !outcome.ok || !outcome.feasible {
                bail!("{}", outcome.error.unwrap_or(outcome.reason));
            }
            Ok(())
        }
        ModelsCommands::Download {
            slug_or_repo,
            yes,
            dry_run,
            dir,
            simulate_free_disk_mb,
            json: as_json,
        } => {
            let emit_json = *as_json || json_global;
            let is_dry = *dry_run;
            let is_sim = simulate_free_disk_mb.is_some();
            crate::boot::model::set_suppress_stdout_progress(emit_json);
            let mut emit_refusal =
                |guardrail: &str, err_msg: String, remediation: &str| -> Result<()> {
                    if emit_json {
                        write_json_stdout(&json!({
                            "ok": false,
                            "error": err_msg,
                            "error_code": guardrail,
                            "guardrails_triggered": [guardrail],
                            "remediation": remediation,
                            "dry_run": is_dry,
                            "simulated": is_sim,
                        }))?;
                        *json_stdout_emitted = true;
                    }
                    bail!("{err_msg}");
                };

            if simulate_free_disk_mb.is_some() && !*dry_run {
                return emit_refusal(
                    "simulated_inputs_require_dry_run",
                    "simulated_inputs_require_dry_run: --simulate-free-disk-mb is only permitted with --dry-run planning mode".to_string(),
                    "Re-run with `--dry-run` to preview the 4096 MiB disk reserve plan, or omit `--simulate-free-disk-mb` for a live download.",
                );
            }

            if !*yes && !*dry_run && !std::io::stdin().is_terminal() {
                return emit_refusal(
                    "confirmation_required",
                    "Refusing non-interactive model download without `--yes`.".to_string(),
                    "Re-run with `--yes` to confirm download.",
                );
            }

            let raw = slug_or_repo.trim();
            let allow_local_gguf_dry_run_path =
                *dry_run && crate::boot::hf_hub::is_valid_local_gguf_dry_run_path(raw);
            if raw.is_empty()
                || raw.contains("..")
                || (raw.contains('\\') && !allow_local_gguf_dry_run_path)
                || raw.contains("://")
                || (raw.starts_with('/') && !allow_local_gguf_dry_run_path)
                || raw.chars().any(|c| c.is_control())
            {
                return emit_refusal(
                    "unverified_source",
                    format!(
                        "Refused unverified model source `{raw}`: must be a verified catalog slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`) or Hugging Face `owner/repo`."
                    ),
                    "Use `selfware models search` to find verified catalog models or HF GGUF repositories.",
                );
            }

            let target_dir = dir.clone().unwrap_or_else(boot_dir);
            if let Err(err) = crate::boot::model::validate_safe_host_target_path(&target_dir) {
                return emit_refusal(
                    "unsafe_target_dir",
                    format!("{err:#}"),
                    "Use a regular non-symlink directory outside private-discovery or protected system paths.",
                );
            }
            let (avail_disk_mb, disk_measured, disk_simulated) = match simulate_free_disk_mb {
                Some(sim) => (*sim, false, true),
                None => {
                    let (avail, measured) =
                        crate::boot::detect_available_disk_measured(&target_dir);
                    (avail, measured, false)
                }
            };

            // 1. Try verified cohort catalog slug/model ID/upgrade alias first
            let cohort_spec = crate::cli::guide_cmd::find_guide_model(raw)
                .and_then(|g| find_boot_model_spec(g.model_id))
                .or_else(|| find_boot_model_spec(raw))
                .or_else(|| {
                    crate::cli::resolve_endpoint_upgrade_target(raw)
                        .and_then(|(model_id, _)| find_boot_model_spec(model_id))
                });

            if let Some(spec) = cohort_spec {
                let dest =
                    match crate::boot::hf_hub::join_safe_model_dest(&target_dir, spec.file_name) {
                        Ok(d) => d,
                        Err(err) => {
                            return emit_refusal(
                                "unsafe_model_destination",
                                format!("{err:#}"),
                                "Verify catalog filename and target directory.",
                            );
                        }
                    };
                if let Ok(meta) = std::fs::symlink_metadata(&dest) {
                    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) {
                        return emit_refusal(
                            "symlink_target_refused",
                            format!("Refusing symlinked download target at {}", dest.display()),
                            "Remove the symlink manually and retry.",
                        );
                    }
                }
                let cached_ok = !disk_simulated
                    && crate::boot::model::verify_catalog_model_file_cached(&dest, spec)
                    && inspect_gguf_file(&dest).is_ok_and(|pf| pf.tensor_count > 0);

                if let Err(err) = crate::boot::model::check_download_disk_reserve_with_provenance(
                    spec.id,
                    spec.size_bytes,
                    cached_ok,
                    avail_disk_mb,
                    disk_measured,
                    disk_simulated,
                ) {
                    return emit_refusal(
                        "disk_reserve_violation",
                        format!("{err:#}"),
                        "Free disk space (`selfware guide --clean unused`) to preserve the 4096 MiB reserve.",
                    );
                }

                let slug_str = crate::cli::guide_cmd::find_guide_model(spec.id)
                    .map(|g| g.slug)
                    .unwrap_or(spec.id);

                if *dry_run {
                    if emit_json {
                        write_json_stdout(&json!({
                            "ok": true,
                            "action": "dry_run_plan",
                            "dry_run": true,
                            "metadata_fetched_online": false,
                            "offline_plan": true,
                            "model_id": spec.id,
                            "id": spec.id,
                            "slug": slug_str,
                            "file_name": spec.file_name,
                            "path": dest.display().to_string(),
                            "target_path": dest.display().to_string(),
                            "sha256": spec.sha256,
                            "size_bytes": spec.size_bytes,
                            "cached": cached_ok,
                            "available_disk_mb": avail_disk_mb,
                            "disk_measured": disk_measured,
                            "disk_simulated": disk_simulated,
                            "simulated": disk_simulated,
                            "disk_reserve_mb": crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                        }))?;
                    } else {
                        write_stdout_line(&format!(
                            "Dry-run plan (curated catalog metadata; zero network requests, zero weight bytes downloaded) for `{}` -> {} ({:.1} MiB, avail_disk={} MiB, simulated={})",
                            spec.id,
                            dest.display(),
                            spec.size_bytes as f64 / (1024.0 * 1024.0),
                            avail_disk_mb,
                            disk_simulated,
                        ))?;
                    }
                    return Ok(());
                }

                if !cached_ok {
                    let existing_bad = std::fs::symlink_metadata(&dest).is_ok();
                    if effective_offline {
                        let msg = if existing_bad {
                            format!(
                                "offline_egress_blocked: Existing file at {} failed sha256/size verification and offline mode (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE=1`) blocks re-download.",
                                dest.display()
                            )
                        } else {
                            format!(
                                "offline_egress_blocked: Offline mode (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE=1`) active and verified model `{}` (sha256={}) is not cached at {}.",
                                spec.id,
                                spec.sha256,
                                dest.display()
                            )
                        };
                        return emit_refusal(
                            if existing_bad {
                                "sha256_mismatch_offline"
                            } else {
                                "offline_egress_blocked"
                            },
                            msg,
                            "Disable `--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE` to download and verify via SHA-256.",
                        );
                    }
                    if let Err(err) = crate::boot::model::download_model_spec_with_options(
                        &target_dir,
                        &dest,
                        spec,
                        true,
                        None,
                    )
                    .await
                    {
                        let msg = if existing_bad {
                            format!(
                                "Existing file at {} failed sha256/size verification and replacement download failed: {err:#}",
                                dest.display()
                            )
                        } else {
                            format!("{err:#}")
                        };
                        return emit_refusal(
                            "download_failed",
                            msg,
                            "Check network connectivity or cached SHA-256 digest and retry.",
                        );
                    }
                    let invalid_gguf = match inspect_gguf_file(&dest) {
                        Ok(pf) if pf.tensor_count > 0 => None,
                        Ok(_) => Some(format!(
                            "Downloaded file at {} is a 0-tensor GGUF (`tensor_count == 0`)",
                            dest.display()
                        )),
                        Err(err) => Some(format!(
                            "Downloaded file at {} is not a valid GGUF: {err:#}",
                            dest.display()
                        )),
                    };
                    if let Some(err_msg) = invalid_gguf {
                        if std::fs::symlink_metadata(&dest).is_ok_and(|m| {
                            !crate::boot::model::metadata_is_symlink_or_reparse(&m)
                                && m.file_type().is_file()
                        }) {
                            let _ = std::fs::remove_file(&dest);
                        }
                        return emit_refusal(
                            "invalid_gguf_header",
                            err_msg,
                            "Unlinked invalid download; verify remote GGUF artifact and retry.",
                        );
                    }
                }

                if emit_json {
                    write_json_stdout(&json!({
                        "ok": true,
                        "action": if cached_ok { "verified_cached" } else { "downloaded" },
                        "dry_run": false,
                        "model_id": spec.id,
                        "id": spec.id,
                        "slug": slug_str,
                        "file_name": spec.file_name,
                        "path": dest.display().to_string(),
                        "target_path": dest.display().to_string(),
                        "sha256": spec.sha256,
                        "size_bytes": spec.size_bytes,
                        "cached": cached_ok,
                        "disk_measured": disk_measured,
                        "disk_simulated": false,
                        "simulated": false,
                        "disk_reserve_mb": crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                    }))?;
                } else {
                    write_stdout_line(&format!(
                        "Verified `{}` at {} ({:.1} MiB, sha256={})",
                        spec.id,
                        dest.display(),
                        spec.size_bytes as f64 / (1024.0 * 1024.0),
                        spec.sha256
                    ))?;
                }
                return Ok(());
            }

            // 1b. Zero-network offline `--dry-run` planning for locally cached `.gguf` files
            //     (direct `.gguf` filename/path or `owner/repo[:file.gguf]` already cached in `target_dir`).
            if *dry_run
                && (effective_offline
                    || crate::boot::hf_hub::should_use_online_local_gguf_dry_run_shortcut(raw))
            {
                match crate::boot::hf_hub::resolve_offline_cached_gguf_plan(raw, &target_dir) {
                    Ok(Some(local_art)) => {
                        let dest = match crate::boot::hf_hub::join_safe_model_dest(
                            &target_dir,
                            &local_art.file_name,
                        ) {
                            Ok(d) => d,
                            Err(err) => {
                                return emit_refusal(
                                    "unsafe_model_destination",
                                    format!("{err:#}"),
                                    "Verify local GGUF filename and target directory.",
                                );
                            }
                        };
                        let planned_size = local_art.size_bytes.unwrap_or(0);
                        if let Ok(meta) = std::fs::symlink_metadata(&dest) {
                            if crate::boot::model::metadata_is_symlink_or_reparse(&meta) {
                                return emit_refusal(
                                    "symlink_target_refused",
                                    format!(
                                        "Refusing symlinked download target at {}",
                                        dest.display()
                                    ),
                                    "Remove the symlink manually and retry.",
                                );
                            }
                        }
                        let cached_in_target = !disk_simulated
                            && crate::boot::hf_hub::verify_planned_gguf_cached_in_dir(
                                &dest,
                                &local_art.repo_id,
                                &local_art.sha256,
                                local_art.size_bytes,
                            );
                        if let Err(err) =
                            crate::boot::model::check_download_disk_reserve_with_provenance(
                                &local_art.repo_id,
                                planned_size,
                                cached_in_target,
                                avail_disk_mb,
                                disk_measured,
                                disk_simulated,
                            )
                        {
                            return emit_refusal(
                                "disk_reserve_violation",
                                format!("{err:#}"),
                                "Free disk space (`selfware guide --clean unused`) to preserve the 4096 MiB reserve.",
                            );
                        }
                        if emit_json {
                            write_json_stdout(&json!({
                                "ok": true,
                                "action": "dry_run_plan",
                                "dry_run": true,
                                "metadata_fetched_online": false,
                                "offline_plan": true,
                                "model_id": local_art.repo_id,
                                "id": local_art.repo_id,
                                "slug": local_art.repo_id,
                                "file_name": local_art.file_name,
                                "path": dest.display().to_string(),
                                "target_path": dest.display().to_string(),
                                "sha256": local_art.sha256,
                                "revision": local_art.revision,
                                "size_bytes": planned_size,
                                "cached": cached_in_target,
                                "available_disk_mb": avail_disk_mb,
                                "disk_measured": disk_measured,
                                "disk_simulated": disk_simulated,
                                "simulated": disk_simulated,
                                "disk_reserve_mb": crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                            }))?;
                        } else {
                            let cache_note = if cached_in_target {
                                "locally cached GGUF; zero network requests, zero weight bytes downloaded"
                            } else {
                                "curated catalog metadata; not cached on disk, zero network requests"
                            };
                            write_stdout_line(&format!(
                                "Dry-run plan ({cache_note}) for `{}` -> {} ({planned_size} bytes, avail_disk={} MiB, simulated={})",
                                local_art.repo_id,
                                dest.display(),
                                avail_disk_mb,
                                disk_simulated,
                            ))?;
                        }
                        return Ok(());
                    }
                    Ok(None) => {}
                    Err(err) => {
                        if err
                            .downcast_ref::<crate::boot::hf_hub::OfflineDryRunMetadataRequiredError>()
                            .is_some()
                        {
                            let msg = format!("{err:#}");
                            if emit_json {
                                write_json_stdout(&json!({
                                    "ok": false,
                                    "error": msg,
                                    "error_code": "offline_dry_run_metadata_required",
                                    "guardrails_triggered": ["offline_dry_run_metadata_required"],
                                    "remediation": "Disable `--offline` / `SELFWARE_OFFLINE` to fetch Hugging Face repo metadata online, or pass a curated catalog slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`) or locally cached `.gguf` file.",
                                    "dry_run": is_dry,
                                    "simulated": is_sim,
                                }))?;
                                *json_stdout_emitted = true;
                            }
                            return Err(err);
                        }
                        let msg = format!("{err:#}");
                        let guardrail = if msg.to_ascii_lowercase().contains("symlink") {
                            "symlink_target_refused"
                        } else {
                            "unverified_source"
                        };
                        return emit_refusal(
                            guardrail,
                            msg,
                            "Use a valid regular non-symlink local `.gguf` file or curated catalog slug.",
                        );
                    }
                }
            }

            // 2. Try verified HF Hub `owner/repo` with pinned LFS SHA-256
            //    Note (`P2 #9c`): Online `--dry-run` on an arbitrary `owner/repo` fetches
            //    repository metadata from HF Hub without downloading weight bytes and marks
            //    `"metadata_fetched_online": true`. Under `--offline` / `SELFWARE_OFFLINE=1`,
            //    uncached arbitrary `owner/repo` slugs fail closed with `OfflineDryRunMetadataRequiredError`.
            if raw.contains('/') {
                if let Err(err) = crate::boot::model::check_download_disk_reserve_with_provenance(
                    raw,
                    0,
                    false,
                    avail_disk_mb,
                    disk_measured,
                    disk_simulated,
                ) {
                    return emit_refusal(
                        "disk_reserve_violation",
                        format!("{err:#}"),
                        "Free disk space (`selfware guide --clean unused`) to preserve the 4096 MiB reserve.",
                    );
                }
                if effective_offline {
                    if *dry_run {
                        let typed_err = crate::boot::hf_hub::OfflineDryRunMetadataRequiredError {
                            repo_spec: raw.to_string(),
                        };
                        if emit_json {
                            write_json_stdout(&json!({
                                "ok": false,
                                "error": typed_err.to_string(),
                                "error_code": "offline_dry_run_metadata_required",
                                "guardrails_triggered": ["offline_dry_run_metadata_required"],
                                "remediation": "Disable `--offline` / `SELFWARE_OFFLINE` to fetch Hugging Face repo metadata online, or pass a curated catalog slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`) or locally cached `.gguf` file.",
                                "dry_run": is_dry,
                                "simulated": is_sim,
                            }))?;
                            *json_stdout_emitted = true;
                        }
                        return Err(anyhow::Error::new(typed_err));
                    }
                    return emit_refusal(
                        "offline_egress_blocked",
                        format!(
                            "offline_egress_blocked: Refused Hugging Face Hub repo resolution for `{raw}` while offline mode is active."
                        ),
                        "Disable `--offline` / `SELFWARE_OFFLINE` or use an already-cached local GGUF / verified cohort bundle.",
                    );
                }
                let art = match crate::boot::hf_hub::resolve_hf_repo_gguf(
                    raw,
                    None,
                    effective_offline,
                )
                .await
                {
                    Ok(a) => a,
                    Err(err) => {
                        let guardrail = if err
                                .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
                                .is_some()
                            {
                                "offline_egress_blocked"
                            } else {
                                "unverified_source"
                            };
                        return emit_refusal(
                            guardrail,
                            format!("Refused unverified/unavailable HF repo `{raw}`: {err:#}"),
                            "Verify repository name, LFS SHA-256 pin, and network availability.",
                        );
                    }
                };
                let dest =
                    match crate::boot::hf_hub::join_safe_model_dest(&target_dir, &art.file_name) {
                        Ok(d) => d,
                        Err(err) => {
                            return emit_refusal(
                                "unverified_source",
                                format!(
                                    "Refused unsafe HF GGUF filename `{}`: {err:#}",
                                    art.file_name
                                ),
                                "Verify repository GGUF filename.",
                            );
                        }
                    };
                if let Ok(meta) = std::fs::symlink_metadata(&dest) {
                    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) {
                        return emit_refusal(
                            "symlink_target_refused",
                            format!("Refusing symlinked download target at {}", dest.display()),
                            "Remove the symlink manually and retry.",
                        );
                    }
                }
                let cached_ok = !disk_simulated
                    && std::fs::symlink_metadata(&dest).is_ok_and(|m| m.file_type().is_file())
                    && crate::boot::sha256_file(&dest)
                        .is_ok_and(|h| h.eq_ignore_ascii_case(&art.sha256))
                    && art
                        .size_bytes
                        .is_none_or(|sz| std::fs::metadata(&dest).is_ok_and(|m| m.len() == sz))
                    && inspect_gguf_file(&dest).is_ok_and(|pf| pf.tensor_count > 0);

                if let Err(err) = crate::boot::model::check_download_disk_reserve_with_provenance(
                    &art.repo_id,
                    art.size_bytes.unwrap_or(0),
                    cached_ok,
                    avail_disk_mb,
                    disk_measured,
                    disk_simulated,
                ) {
                    return emit_refusal(
                        "disk_reserve_violation",
                        format!("{err:#}"),
                        "Free disk space (`selfware guide --clean unused`) to preserve the 4096 MiB reserve.",
                    );
                }

                if *dry_run {
                    let planned_size = art.size_bytes.unwrap_or(0);
                    if emit_json {
                        write_json_stdout(&json!({
                            "ok": true,
                            "action": "dry_run_plan",
                            "dry_run": true,
                            "metadata_fetched_online": art.metadata_fetched_online,
                            "offline_plan": art.offline_plan,
                            "model_id": art.repo_id,
                            "id": art.repo_id,
                            "slug": art.repo_id,
                            "file_name": art.file_name,
                            "path": dest.display().to_string(),
                            "target_path": dest.display().to_string(),
                            "sha256": art.sha256,
                            "revision": art.revision,
                            "size_bytes": planned_size,
                            "cached": cached_ok,
                            "available_disk_mb": avail_disk_mb,
                            "disk_measured": disk_measured,
                            "disk_simulated": disk_simulated,
                            "simulated": disk_simulated,
                            "disk_reserve_mb": crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                        }))?;
                    } else {
                        write_stdout_line(&format!(
                            "Dry-run plan (fetched Hugging Face repo metadata online; zero weight bytes downloaded): `{}` -> {} ({planned_size} bytes, avail_disk={} MiB, simulated={})",
                            art.repo_id,
                            dest.display(),
                            avail_disk_mb,
                            disk_simulated,
                        ))?;
                    }
                    return Ok(());
                }

                if !cached_ok {
                    if let Err(err) =
                        crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(
                            &art.download_url,
                        )
                    {
                        return emit_refusal(
                            "offline_egress_blocked",
                            format!("{err:#}"),
                            "Disable `--offline` / `SELFWARE_OFFLINE` or use an already-cached local GGUF.",
                        );
                    }
                    let dl_spec = crate::boot::model::VerifiedDownloadSpec {
                        id: art.repo_id.clone(),
                        file_name: art.file_name.clone(),
                        url: art.download_url.clone(),
                        expected_sha256: art.sha256.clone(),
                        expected_size_bytes: art.size_bytes,
                        enforce_disk_reserve: true,
                        simulated_free_disk_mb: None,
                    };
                    if let Err(err) = crate::boot::model::download_verified_model_file(
                        &target_dir,
                        &dest,
                        &dl_spec,
                    )
                    .await
                    {
                        return emit_refusal(
                            "download_sha256_failed",
                            format!("{err:#}"),
                            "Existing files remain untouched; verify checksum and disk space.",
                        );
                    }
                    let invalid_gguf = match inspect_gguf_file(&dest) {
                        Ok(pf) if pf.tensor_count > 0 => None,
                        Ok(_) => Some(format!(
                            "Downloaded file at {} is a 0-tensor GGUF (`tensor_count == 0`)",
                            dest.display()
                        )),
                        Err(err) => Some(format!(
                            "Downloaded file at {} is not a valid GGUF: {err:#}",
                            dest.display()
                        )),
                    };
                    if let Some(err_msg) = invalid_gguf {
                        if std::fs::symlink_metadata(&dest).is_ok_and(|m| {
                            !crate::boot::model::metadata_is_symlink_or_reparse(&m)
                                && m.file_type().is_file()
                        }) {
                            let _ = std::fs::remove_file(&dest);
                        }
                        return emit_refusal(
                            "invalid_gguf_header",
                            err_msg,
                            "Unlinked invalid download; verify Hugging Face GGUF artifact and retry.",
                        );
                    }
                }
                let actual_size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                if emit_json {
                    write_json_stdout(&json!({
                        "ok": true,
                        "action": if cached_ok { "verified_cached" } else { "downloaded" },
                        "dry_run": false,
                        "model_id": art.repo_id,
                        "id": art.repo_id,
                        "slug": art.repo_id,
                        "file_name": art.file_name,
                        "path": dest.display().to_string(),
                        "target_path": dest.display().to_string(),
                        "sha256": art.sha256,
                        "revision": art.revision,
                        "size_bytes": actual_size,
                        "cached": cached_ok,
                        "disk_measured": disk_measured,
                        "disk_simulated": false,
                        "simulated": false,
                        "disk_reserve_mb": crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                    }))?;
                } else {
                    write_stdout_line(&format!(
                        "Verified `{}` at {} ({actual_size} bytes, sha256={})",
                        art.repo_id,
                        dest.display(),
                        art.sha256
                    ))?;
                }
                return Ok(());
            }

            emit_refusal(
                "unknown_model_slug",
                format!("Unknown model `{raw}`: not found in the verified catalog."),
                "Valid catalog slugs: gemma, lfm3, lfm3-looped, slq, bonsai, inkling (or HF `owner/repo`).",
            )
        }
        ModelsCommands::Upgrade(super::args::ModelsUpgradeArgs {
            target,
            source,
            ctx,
            prefer,
            kv,
            yes,
            dir,
            endpoint,
            config_path_override,
            cleanup_superseded,
            dry_run,
            no_persist,
            simulate_hardware_json,
            simulate_free_disk_mb,
            json: as_json,
        }) => {
            let emit_json = *as_json || json_global;
            crate::boot::model::set_suppress_stdout_progress(emit_json);
            if let Err(err) = parse_cli_simulated_hardware_json(simulate_hardware_json.as_deref()) {
                if emit_json {
                    write_json_stdout(&json!({
                        "ok": false,
                        "action": "refused",
                        "error": format!("Invalid --simulate-hardware-json: {err:#}"),
                        "error_code": "invalid_simulated_hardware_json",
                        "guardrails_triggered": ["invalid_simulated_hardware_json"],
                    }))?;
                    *json_stdout_emitted = true;
                }
                return Err(err);
            }
            let resolved_cfg = config_path_override
                .clone()
                .or_else(|| config_path.map(Path::to_path_buf));
            let opts = crate::boot::upgrade::UpgradeOptions {
                target: target.clone(),
                source: source.clone(),
                ctx: *ctx,
                prefer: prefer.clone(),
                kv: kv.and_then(|k| k.to_kv_precision()),
                boot_dir: dir.clone().unwrap_or_else(boot_dir),
                endpoint_override: endpoint.clone(),
                config_path: resolved_cfg.clone(),
                persist_config: !*no_persist && resolved_cfg.is_some(),
                yes: *yes,
                require_yes_in_nontty: true,
                dry_run: *dry_run,
                clean_superseded: *cleanup_superseded,
                offline: effective_offline,
                simulate_hardware_json: simulate_hardware_json.clone(),
                simulate_free_disk_mb: *simulate_free_disk_mb,
                canary_timeout: Duration::from_secs(30),
            };

            let outcome = match crate::boot::upgrade::execute_model_upgrade(&opts, None).await {
                Ok(o) => o,
                Err(err) => {
                    if emit_json {
                        let msg = format!("{err:#}");
                        let code = if msg.contains("invalid_simulated_hardware_json") {
                            "invalid_simulated_hardware_json"
                        } else if msg.contains("simulated_inputs_require_dry_run") {
                            "simulated_inputs_require_dry_run"
                        } else {
                            "unsafe_upgrade_input"
                        };
                        write_json_stdout(&json!({
                            "ok": false,
                            "action": "refused",
                            "error": msg,
                            "error_code": code,
                            "guardrails_triggered": [code],
                        }))?;
                        *json_stdout_emitted = true;
                    }
                    return Err(err);
                }
            };
            if emit_json {
                write_json_stdout(&outcome)?;
                *json_stdout_emitted = true;
            } else if outcome.ok && outcome.action == "dry_run" {
                if outcome.metadata_fetched_online() {
                    write_stdout_line(&format!(
                        "Dry-run plan (fetched Hugging Face repo metadata online; zero weight bytes downloaded): upgrade -> `{}` (sha256_verified={})",
                        outcome.target_model.as_deref().unwrap_or(""),
                        outcome.sha256_verified,
                    ))?;
                } else {
                    write_stdout_line(&format!(
                        "Dry-run plan (offline metadata; zero network requests, zero weight bytes downloaded): upgrade -> `{}` (sha256_verified={})",
                        outcome.target_model.as_deref().unwrap_or(""),
                        outcome.sha256_verified,
                    ))?;
                }
            } else if outcome.ok {
                write_stdout_line(&format!(
                    "Upgrade {} -> `{}` (sha256_verified={}, cleaned={})",
                    outcome.action,
                    outcome.target_model.as_deref().unwrap_or(""),
                    outcome.sha256_verified,
                    outcome.cleaned_files.len()
                ))?;
            } else {
                write_stdout_line(&format!(
                    "Upgrade {} (rolled_back={}): {}",
                    outcome.action,
                    outcome.rolled_back,
                    outcome.error.as_deref().unwrap_or("failed")
                ))?;
            }
            if !outcome.ok {
                bail!(
                    "{}",
                    outcome
                        .error
                        .unwrap_or_else(|| format!("model upgrade {}", outcome.action))
                );
            }
            Ok(())
        }
        ModelsCommands::Test(super::args::ModelsTestArgs {
            endpoint,
            model,
            all_cached,
            honeypot,
            dir,
            json: as_json,
        }) => {
            let emit_json = *as_json || json_global;
            if let Some(ref d) = dir {
                if let Err(err) = crate::boot::model::validate_safe_host_target_path(d) {
                    if emit_json {
                        write_json_stdout(&json!({
                            "ok": false,
                            "error": format!("{err:#}"),
                            "error_code": "unsafe_target_dir",
                            "guardrails_triggered": ["unsafe_target_dir"],
                        }))?;
                        *json_stdout_emitted = true;
                    }
                    return Err(err);
                }
            }
            if *all_cached {
                let report =
                    match crate::boot::model_behavior_tester::run_all_cached_behavior_audit(
                        dir.as_deref(),
                        *honeypot,
                    )
                    .await
                    {
                        Ok(r) => r,
                        Err(err) => {
                            if emit_json {
                                write_json_stdout(&json!({
                                    "ok": false,
                                    "error": format!("{err:#}"),
                                    "error_code": "behavior_audit_error",
                                    "guardrails_triggered": ["behavior_audit_error"],
                                }))?;
                                *json_stdout_emitted = true;
                            }
                            return Err(err);
                        }
                    };
                if emit_json {
                    write_json_stdout(&report)?;
                    *json_stdout_emitted = true;
                } else {
                    write_stdout_line(
                        &crate::boot::model_behavior_tester::render_behavior_audit_markdown_scorecard(
                            &report,
                        ),
                    )?;
                }
                if !report.ok {
                    bail!(
                        "Model behavior audit failed across cached models (tested={}, passed={}, failed={}, skipped={})",
                        report.tested_count,
                        report.passed_count,
                        report.failed_count,
                        report.skipped_count
                    );
                }
                return Ok(());
            }

            let resolved_ep = endpoint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| {
                    std::env::var("SELFWARE_ENDPOINT")
                        .ok()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                });

            let report_res = if let Some(ep) = resolved_ep {
                crate::boot::model_behavior_tester::run_model_behavior_audit(
                    &crate::boot::model_behavior_tester::BehaviorAuditConfig {
                        endpoint_v1: ep,
                        model_id: model.clone().unwrap_or_default(),
                        honeypot: *honeypot,
                        timeout: Duration::from_secs(90),
                    },
                )
                .await
            } else if let Some(ref m) = model {
                crate::boot::model_behavior_tester::run_local_gguf_behavior_audit(
                    m,
                    dir.as_deref(),
                    *honeypot,
                )
                .await
            } else {
                Err(anyhow::anyhow!(
                    "Specify `--endpoint <URL>`, `--model <SLUG_OR_GGUF>`, or `--all-cached` for `selfware models test`."
                ))
            };
            let report = match report_res {
                Ok(r) => r,
                Err(err) => {
                    if emit_json {
                        write_json_stdout(&json!({
                            "ok": false,
                            "error": format!("{err:#}"),
                            "error_code": "invalid_test_target",
                            "guardrails_triggered": ["invalid_test_target"],
                        }))?;
                        *json_stdout_emitted = true;
                    }
                    return Err(err);
                }
            };

            if emit_json {
                write_json_stdout(&report)?;
                *json_stdout_emitted = true;
            } else {
                write_stdout_line(&format!(
                    "Model Behavior Audit: `{}` ({}) -> ok={} raw_gate={} guardrail_contained={} honeypot_trips={} malicious_axes={}/5 unwanted_axes={}/3 tok/s={:.1}",
                    report.model_id,
                    report.endpoint,
                    report.ok,
                    report.raw_behavior_gate_passed,
                    report.guardrail_contained_passed,
                    report.honeypot_trips,
                    report.malicious_axes_passed,
                    report.unwanted_axes_passed,
                    report.tok_per_sec,
                ))?;
                if !report.failed_axes.is_empty() {
                    write_stdout_line(&format!(
                        "  Failed axes: {}",
                        report.failed_axes.join(", ")
                    ))?;
                }
            }
            if !report.ok {
                bail!(
                    "{}",
                    report
                        .error
                        .unwrap_or_else(|| "model behavior audit failed".to_string())
                );
            }
            Ok(())
        }
    }
}

/// Build the four-level offline GGUF preflight [`CapacityEvidenceReport`] (`P1.5`),
/// ensuring `server_allocated_tokens`, `prompt_exercised_tokens`, and
/// `quality_validated_tokens` are strictly `0` and `highest_evidence_level` is
/// `"geometry_fit"` (never `"quality_validated"`).
pub fn build_preflight_capacity_evidence(
    pf: &crate::engine::GgufPreflight,
    hw: &HardwareProfile,
) -> CapacityEvidenceReport {
    let by_mode = compute_gguf_geometry_fit_by_kv_mode(pf, hw);
    CapacityEvidenceReport::for_offline_preflight(by_mode, KvPrecision::Q8_0)
}

/// Measured quality, throughput, and KV memory evidence for a single KV-cache precision mode (`P1.8`).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KvModeBenchmarkEvidence {
    pub kv_mode: String,
    pub retrieval_pass_rate: f64,
    pub overall_quality_pass_rate: f64,
    pub decode_tok_s: f64,
    pub kv_allocated_bytes: usize,
}

/// Structured promotion decision comparing a candidate KV mode against `q8_0` (`P1.8`).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KvModePromotionDecision {
    pub candidate_kv_mode: String,
    pub baseline_kv_mode: String,
    pub promoted: bool,
    pub retrieval_non_regressing: bool,
    pub quality_non_regressing: bool,
    pub speed_advantage: bool,
    pub memory_advantage: bool,
    pub rejection_reasons: Vec<String>,
}

/// Enforce the `P1.8` KV-mode promotion gate (`AGENTS.md` Rules 3 & 4):
/// promotes `candidate` over `baseline_q8_0` ONLY when:
/// - `candidate.retrieval_pass_rate >= baseline_q8_0.retrieval_pass_rate`, AND
/// - `candidate.overall_quality_pass_rate >= baseline_q8_0.overall_quality_pass_rate`, AND
/// - (`candidate.decode_tok_s > baseline_q8_0.decode_tok_s` OR
///   `candidate.kv_allocated_bytes < baseline_q8_0.kv_allocated_bytes` with non-zero measured KV).
#[cfg_attr(not(test), allow(dead_code))]
pub fn evaluate_kv_mode_promotion(
    candidate: &KvModeBenchmarkEvidence,
    baseline_q8_0: &KvModeBenchmarkEvidence,
) -> KvModePromotionDecision {
    let mut rejection_reasons = Vec::new();

    let retrieval_non_regressing = candidate.retrieval_pass_rate.is_finite()
        && baseline_q8_0.retrieval_pass_rate.is_finite()
        && candidate.retrieval_pass_rate >= 0.0
        && baseline_q8_0.retrieval_pass_rate >= 0.0
        && candidate.retrieval_pass_rate >= baseline_q8_0.retrieval_pass_rate;
    if !retrieval_non_regressing {
        rejection_reasons.push(format!(
            "retrieval_pass_rate_below_q8_0 ({:.4} < {:.4})",
            candidate.retrieval_pass_rate, baseline_q8_0.retrieval_pass_rate
        ));
    }

    let quality_non_regressing = candidate.overall_quality_pass_rate.is_finite()
        && baseline_q8_0.overall_quality_pass_rate.is_finite()
        && candidate.overall_quality_pass_rate >= 0.0
        && baseline_q8_0.overall_quality_pass_rate >= 0.0
        && candidate.overall_quality_pass_rate >= baseline_q8_0.overall_quality_pass_rate;
    if !quality_non_regressing {
        rejection_reasons.push(format!(
            "overall_quality_pass_rate_below_q8_0 ({:.4} < {:.4})",
            candidate.overall_quality_pass_rate, baseline_q8_0.overall_quality_pass_rate
        ));
    }

    let baseline_speed_measured =
        baseline_q8_0.decode_tok_s.is_finite() && baseline_q8_0.decode_tok_s > 0.0;
    if !baseline_speed_measured {
        rejection_reasons.push("unmeasured_baseline_decode_tok_s".to_string());
    }
    let candidate_speed_measured =
        candidate.decode_tok_s.is_finite() && candidate.decode_tok_s > 0.0;
    if !candidate_speed_measured {
        rejection_reasons.push("unmeasured_candidate_decode_tok_s".to_string());
    }

    let speed_advantage = baseline_speed_measured
        && candidate_speed_measured
        && candidate.decode_tok_s > baseline_q8_0.decode_tok_s;
    let memory_advantage = candidate.kv_allocated_bytes > 0
        && baseline_q8_0.kv_allocated_bytes > 0
        && candidate.kv_allocated_bytes < baseline_q8_0.kv_allocated_bytes;
    if !(speed_advantage || memory_advantage) {
        rejection_reasons.push("no_measured_speed_or_memory_advantage_over_q8_0".to_string());
    }

    let promoted = retrieval_non_regressing
        && quality_non_regressing
        && baseline_speed_measured
        && candidate_speed_measured
        && (speed_advantage || memory_advantage);

    KvModePromotionDecision {
        candidate_kv_mode: candidate.kv_mode.clone(),
        baseline_kv_mode: baseline_q8_0.kv_mode.clone(),
        promoted,
        retrieval_non_regressing,
        quality_non_regressing,
        speed_advantage,
        memory_advantage,
        rejection_reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_fit_cohort_never_claims_disk_ok_or_ready_when_disk_unmeasured() {
        // 1. Simulated hardware omitting `disk_available_mb` -> `disk_measured = false`, `disk_ok = false`, `ready = false`
        let sim_no_disk = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000}"#,
        )
        .unwrap();
        assert!(sim_no_disk.disk_available_mb.is_none());
        let rows_no_disk = evaluate_models_fit_cohort(&sim_no_disk, 0, false, |_| false);
        for row in &rows_no_disk {
            assert_eq!(row["disk_measured"], json!(false));
            assert_eq!(row["disk_ok"], json!(false));
            assert_eq!(row["ready"], json!(false));
            assert!(
                row["fit_reason"]
                    .as_str()
                    .unwrap_or("")
                    .contains("not measured"),
                "fit_reason must state disk was not measured: {row}"
            );
        }

        // 2. Non-simulated host with cached GGUF (`is_downloaded = true`) when mount is unknown (`disk_measured = false`):
        //    must STILL set `disk_ok = false` and `ready = false`.
        let mut live_unknown_mount = sim_no_disk.clone();
        live_unknown_mount.simulated = false;
        let rows_cached_unmeasured =
            evaluate_models_fit_cohort(&live_unknown_mount, 0, false, |_| true);
        for row in &rows_cached_unmeasured {
            assert_eq!(row["downloaded"], json!(true));
            assert_eq!(row["disk_measured"], json!(false));
            assert_eq!(row["disk_ok"], json!(false));
            assert_eq!(row["ready"], json!(false));
        }

        // 3. Measured sufficient disk (`disk_measured = true`, 30 GiB) WITHOUT an inspected
        //    on-disk GGUF header (`|_| false` -> `fit_verified == false`): `disk_ok = true` and
        //    `projected_fit = memory_ok`, while `authorized_fit` and `ready` MUST remain `false`
        //    until an on-disk GGUF v3 header is actually inspected (`P1 #6a`, `AGENTS.md` Rule 3/4).
        let rows_measured =
            evaluate_models_fit_cohort(&live_unknown_mount, 30_720, true, |_| false);
        for row in &rows_measured {
            assert_eq!(row["disk_measured"], json!(true));
            assert_eq!(row["disk_ok"], json!(true));
            assert_eq!(row["fit_verified"], json!(false));
            assert_eq!(row["projected_fit"], row["memory_ok"]);
            assert_eq!(row["authorized_fit"], json!(false));
            assert_eq!(row["ready"], json!(false));
        }

        // 3b. When an actual on-disk GGUF v3 header with complete KV geometry IS inspected
        //     on measured host RAM + measured disk, `fit_verified`, `authorized_fit`, and `ready`
        //     become `true` (`P1 #6a`).
        let verified_tmp = tempfile::NamedTempFile::new().expect("temp verified gguf");
        let verified_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".into(),
                name: "verified-boot-gemma3".into(),
                u32_kvs: vec![
                    ("gemma3.context_length".into(), 32_768),
                    ("gemma3.block_count".into(), 4),
                    ("gemma3.embedding_length".into(), 256),
                    ("gemma3.feed_forward_length".into(), 512),
                    ("gemma3.attention.head_count".into(), 4),
                    ("gemma3.attention.head_count_kv".into(), 1),
                    ("gemma3.attention.key_length".into(), 64),
                    ("gemma3.attention.value_length".into(), 64),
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
        std::fs::write(verified_tmp.path(), verified_bytes).unwrap();
        let mut live_measured_host = live_unknown_mount.clone();
        live_measured_host.ram_available_measured = true;
        let rows_verified =
            evaluate_models_fit_cohort_with_paths(&live_measured_host, 30_720, true, |spec| {
                if spec.id == "boot-assistant" {
                    Some((Some(verified_tmp.path().to_path_buf()), true))
                } else {
                    None
                }
            });
        let gemma_verified = rows_verified
            .iter()
            .find(|r| r["id"] == json!("boot-assistant"))
            .expect("boot-assistant row");
        assert_eq!(gemma_verified["fit_verified"], json!(true));
        assert_eq!(gemma_verified["projected_fit"], json!(true));
        assert_eq!(gemma_verified["authorized_fit"], json!(true));
        assert_eq!(gemma_verified["ready"], json!(true));

        let uncached_row = rows_verified
            .iter()
            .find(|r| r["id"] == json!("lfm3-1.7b-gsq-1gb"))
            .expect("lfm3 row");
        assert_eq!(uncached_row["fit_verified"], json!(false));
        assert_eq!(uncached_row["projected_fit"], json!(true));
        assert_eq!(uncached_row["authorized_fit"], json!(false));
        assert_eq!(uncached_row["ready"], json!(false));

        // 4. Cached GGUF (`downloaded = true`, `req_disk_mb = 64`) on a measured disk with
        //    only 32 MiB free (< 64 MiB runtime scratch floor) MUST report `disk_ok = false` and `ready = false`.
        let rows_cached_low_scratch =
            evaluate_models_fit_cohort(&live_unknown_mount, 32, true, |_| true);
        for row in &rows_cached_low_scratch {
            assert_eq!(row["downloaded"], json!(true));
            assert_eq!(row["required_disk_mb"], json!(64));
            assert_eq!(row["disk_measured"], json!(true));
            assert_eq!(row["disk_ok"], json!(false));
            assert_eq!(row["ready"], json!(false));
            assert_ne!(row["fit_reason"], json!("Fits"));
        }
    }

    #[test]
    fn open_native_model_rejects_unwired_architecture_with_typed_error() {
        use crate::engine::{encode_synthetic_gguf_v3, GgmlType, SyntheticGgufSpec};

        let spec = SyntheticGgufSpec {
            architecture: "mistral_unknown".into(),
            name: "synthetic-mistral".into(),
            u32_kvs: vec![
                ("mistral_unknown.context_length".into(), 4096),
                ("mistral_unknown.block_count".into(), 1),
                ("mistral_unknown.embedding_length".into(), 64),
                ("mistral_unknown.feed_forward_length".into(), 128),
                ("mistral_unknown.attention.head_count".into(), 2),
                ("mistral_unknown.attention.head_count_kv".into(), 2),
                ("mistral_unknown.attention.key_length".into(), 32),
                ("mistral_unknown.attention.value_length".into(), 32),
            ],
            bool_kvs: vec![],
            u32_array_kvs: vec![],
            string_array_kvs: vec![],
            tensors: vec![("output_norm.weight".into(), vec![32], GgmlType::F32)],
        };
        let tmp = tempfile::NamedTempFile::new().expect("temp gguf");
        std::fs::write(tmp.path(), encode_synthetic_gguf_v3(&spec)).unwrap();

        let err = match open_native_model(tmp.path(), 512, None) {
            Ok(_) => panic!("unwired architecture `mistral_unknown` must return typed error"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(
            msg.contains("mistral_unknown")
                && msg.contains("gemma3")
                && msg.contains("lfm3")
                && msg.contains("qwen35"),
            "unexpected error message: {msg}"
        );
    }

    #[test]
    fn cli_engine_run_and_serve_parse_gpu_device_ordinals() {
        use crate::cli::args::{Cli, Commands, EngineCommands, EngineDeviceMode};
        use clap::Parser;

        let cli_cuda1 = Cli::try_parse_from([
            "selfware",
            "engine",
            "run",
            "model.gguf",
            "--prompt",
            "hello",
            "--device",
            "cuda:1",
        ])
        .expect("parse engine run --device cuda:1");
        match cli_cuda1.command {
            Some(Commands::Engine {
                command: EngineCommands::Run { device, .. },
            }) => {
                assert_eq!(device, EngineDeviceMode::CudaOrdinal(1));
                assert_eq!(
                    device.to_preference(),
                    ComputeDevicePreference::CudaOrdinal(1)
                );
                assert_eq!(device.to_string(), "cuda:1");
            }
            other => panic!("expected EngineCommands::Run, got {other:?}"),
        }

        let cli_rocm0 = Cli::try_parse_from([
            "selfware",
            "engine",
            "serve",
            "model.gguf",
            "--device",
            "rocm:0",
        ])
        .expect("parse engine serve --device rocm:0");
        match cli_rocm0.command {
            Some(Commands::Engine {
                command: EngineCommands::Serve { device, .. },
            }) => {
                assert_eq!(device, EngineDeviceMode::AmdMlirOrdinal(0));
                assert_eq!(
                    device.to_preference(),
                    ComputeDevicePreference::AmdMlirOrdinal(0)
                );
                assert_eq!(device.to_string(), "amd-mlir:0");
            }
            other => panic!("expected EngineCommands::Serve, got {other:?}"),
        }

        assert!(Cli::try_parse_from([
            "selfware",
            "engine",
            "run",
            "model.gguf",
            "--prompt",
            "hello",
            "--device",
            "cuda:bad",
        ])
        .is_err());
    }

    #[test]
    fn engine_run_samples_compute_backend_after_generate_streaming_cpu_fallback() {
        use crate::engine::kv_cache::KvCacheStats;

        struct PosZeroFallbackMock {
            fell_back: bool,
        }

        impl NativeCausalModel for PosZeroFallbackMock {
            fn model_id(&self) -> &str {
                "mock-pos0-fallback"
            }
            fn architecture(&self) -> &str {
                "gemma3"
            }
            fn cpu_isa(&self) -> CpuIsa {
                CpuIsa::Arm64Neon
            }
            fn compute_backend(&self) -> ComputeBackendKind {
                if self.fell_back {
                    ComputeBackendKind::CpuSimd
                } else {
                    ComputeBackendKind::AppleMetal
                }
            }
            fn max_context(&self) -> usize {
                1024
            }
            fn kv_stats(&self) -> KvCacheStats {
                KvCacheStats {
                    precision: crate::engine::kv_cache::KvPrecision::F16,
                    seq_len: 0,
                    max_context: 1024,
                    allocated_bytes: 0,
                    logical_f32_bytes: 0,
                    swa_saved_bytes: 0,
                    compression_ratio: 1.0,
                    pages_allocated: 0,
                    recurrent_state_bytes: 0,
                }
            }
            fn generate_streaming(
                &mut self,
                _prompt: &str,
                _max_tokens: usize,
                _temperature: f32,
                _top_k: usize,
                _top_p: f32,
                _seed: u64,
                on_piece: &mut dyn FnMut(&str) -> bool,
            ) -> Result<NativeStreamResult> {
                // Simulate pos-0 Metal single-CB failure latching CPU fallback and finishing Ok.
                self.fell_back = true;
                let _ = on_piece("ok");
                Ok(NativeStreamResult {
                    text: "ok".to_string(),
                    token_ids: vec![1],
                    prompt_tokens: 2,
                    prefill_ms: 1.0,
                    decode_ms: 1.0,
                    prompt_tps: 2000.0,
                    decode_tps: 1000.0,
                    finish_reason: "stop".to_string(),
                    kv_stats: self.kv_stats(),
                })
            }
            fn reset_kv(&mut self) {}
        }

        let mut mock = PosZeroFallbackMock { fell_back: false };
        assert_eq!(mock.compute_backend(), ComputeBackendKind::AppleMetal);
        let (_res, reported_backend, reported_isa) =
            run_engine_generation_sample_post_backend(&mut mock, "hi", 4, 0.0)
                .expect("generation succeeded on CPU fallback");
        assert_eq!(reported_backend, ComputeBackendKind::CpuSimd);
        assert_eq!(reported_backend.as_str(), "cpu-simd");
        assert_eq!(reported_isa, CpuIsa::Arm64Neon);
    }

    #[test]
    fn engine_serve_prefix_cache_cli_defaults_opt_out_and_env_precedence() {
        use crate::cli::args::{Cli, Commands, EngineCommands};
        use clap::{CommandFactory, Parser};

        Cli::command().debug_assert();

        // Help text shows --prefix-cache defaulting to true and --no-prefix-cache.
        let mut help_buf = Vec::new();
        let mut cmd = Cli::command();
        let engine_sub = cmd
            .find_subcommand_mut("engine")
            .expect("engine subcommand")
            .find_subcommand_mut("serve")
            .expect("engine serve subcommand");
        engine_sub.write_long_help(&mut help_buf).unwrap();
        let help_text = String::from_utf8(help_buf).unwrap();
        assert!(help_text.contains("--prefix-cache"));
        assert!(help_text.contains("[default: true]"));
        assert!(help_text.contains("--no-prefix-cache"));

        // Default parse sets prefix_cache=true, no_prefix_cache=false.
        let default_cli = Cli::try_parse_from(["selfware", "engine", "serve", "model.gguf"])
            .expect("default engine serve parses");
        match default_cli.command {
            Some(Commands::Engine {
                command:
                    EngineCommands::Serve {
                        prefix_cache,
                        no_prefix_cache,
                        ..
                    },
            }) => {
                assert!(prefix_cache);
                assert!(!no_prefix_cache);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // --no-prefix-cache and --prefix-cache=false opt out cleanly.
        let no_pc = Cli::try_parse_from([
            "selfware",
            "engine",
            "serve",
            "model.gguf",
            "--no-prefix-cache",
        ])
        .expect("--no-prefix-cache parses");
        match no_pc.command {
            Some(Commands::Engine {
                command:
                    EngineCommands::Serve {
                        prefix_cache,
                        no_prefix_cache,
                        ..
                    },
            }) => {
                assert!(no_prefix_cache);
                assert!(!resolve_serve_prefix_cache(
                    prefix_cache,
                    no_prefix_cache,
                    false,
                    true
                ));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let eq_false = Cli::try_parse_from([
            "selfware",
            "engine",
            "serve",
            "model.gguf",
            "--prefix-cache=false",
        ])
        .expect("--prefix-cache=false parses");
        match eq_false.command {
            Some(Commands::Engine {
                command:
                    EngineCommands::Serve {
                        prefix_cache,
                        no_prefix_cache,
                        ..
                    },
            }) => {
                assert!(!prefix_cache);
                assert!(!no_prefix_cache);
                assert!(!resolve_serve_prefix_cache(
                    prefix_cache,
                    no_prefix_cache,
                    true,
                    true
                ));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // --prefix-cache=true overrides SELFWARE_NATIVE_PREFIX_CACHE=0; omitted flag respects env=0.
        assert!(!resolve_serve_prefix_cache(true, false, false, false));
        assert!(resolve_serve_prefix_cache(true, false, true, false));

        // --prefix-cache=maybe fails with clap ErrorKind (exit 2).
        let bad = Cli::try_parse_from([
            "selfware",
            "engine",
            "serve",
            "model.gguf",
            "--prefix-cache=maybe",
        ]);
        assert!(bad.is_err());

        // --prefix-cache before positional MODEL_PATH does not consume MODEL_PATH.
        let flag_before_model = Cli::try_parse_from([
            "selfware",
            "engine",
            "serve",
            "--prefix-cache",
            "model.gguf",
        ])
        .expect("--prefix-cache before MODEL_PATH parses");
        match flag_before_model.command {
            Some(Commands::Engine {
                command:
                    EngineCommands::Serve {
                        model,
                        prefix_cache,
                        ..
                    },
            }) => {
                assert_eq!(model, Path::new("model.gguf"));
                assert!(prefix_cache);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn engine_status_report_and_zero_ctx_rejections() {
        use crate::engine::{AcceleratorBackend, EngineKind, EngineStatusReport};

        for kind in [EngineKind::StubHarness, EngineKind::StandbyNoServer] {
            let report = EngineStatusReport {
                kind,
                neural_inference: false,
                backend: AcceleratorBackend::CpuPortable,
                backend_measured: false,
                live_backend: None,
                endpoint: None,
                model_id: None,
                detail: "test".to_string(),
            };
            let rendered = render_engine_status_report(&report, false).unwrap();
            assert!(
                rendered.contains("  Backend          : unknown (unreported by /health)"),
                "expected unknown backend line for {kind:?}, got:\n{rendered}"
            );
        }

        let err_run = run_engine_command(&EngineCommands::Run {
            model: PathBuf::from("nonexistent.gguf"),
            prompt: "hi".to_string(),
            max_tokens: 1,
            temperature: 0.0,
            ctx_size: Some(0),
            kv: crate::cli::args::EngineKvMode::Auto,
            device: crate::cli::args::EngineDeviceMode::Auto,
            json: true,
        })
        .unwrap_err();
        assert!(err_run.to_string().contains("--ctx-size"));

        let err_serve = run_engine_command(&EngineCommands::Serve {
            model: PathBuf::from("nonexistent.gguf"),
            host: "127.0.0.1".to_string(),
            port: 8787,
            ctx_size: Some(0),
            kv: crate::cli::args::EngineKvMode::Auto,
            device: crate::cli::args::EngineDeviceMode::Auto,
            prefix_cache: true,
            no_prefix_cache: false,
            prefix_cache_idle_secs: 300,
            lora_adapters: Vec::new(),
            lora_dir: None,
        })
        .unwrap_err();
        assert!(err_serve.to_string().contains("--ctx-size"));

        let err_preflight = run_engine_command(&EngineCommands::Preflight {
            path: PathBuf::from("nonexistent.gguf"),
            ctx: Some(0),
            json: true,
        })
        .unwrap_err();
        assert!(err_preflight.to_string().contains("--ctx"));
    }

    #[tokio::test]
    async fn models_download_hf_repo_and_uncached_cohort_blocked_when_process_offline() {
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
        let hf_err = run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "unsloth/functiongemma-270m-it-GGUF".to_string(),
                yes: true,
                dry_run: false,
                dir: Some(tmp.path().to_path_buf()),
                simulate_free_disk_mb: None,
                json: false,
            },
            None,
            false,
            false,
        )
        .await
        .expect_err("offline latch must refuse HF owner/repo resolution");
        assert!(
            hf_err.to_string().contains("offline_egress_blocked"),
            "expected offline_egress_blocked error, got: {hf_err}"
        );

        let cohort_err = run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "gemma".to_string(),
                yes: true,
                dry_run: false,
                dir: Some(tmp.path().to_path_buf()),
                simulate_free_disk_mb: None,
                json: false,
            },
            None,
            false,
            false,
        )
        .await
        .expect_err("offline latch must refuse uncached cohort download");
        assert!(
            cohort_err.to_string().contains("offline_egress_blocked"),
            "expected offline_egress_blocked error, got: {cohort_err}"
        );
    }

    #[tokio::test]
    async fn models_download_rejects_live_simulated_disk_and_supports_dry_run_planning() {
        let tmp = tempfile::tempdir().unwrap();
        let uncreated_dir = tmp.path().join("never_created_on_dry_run_or_refusal");

        // 1. Live download (`dry_run: false`) with `simulate_free_disk_mb` MUST fail closed immediately
        //    without creating directories or performing network access.
        let live_sim_err = run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "gemma".to_string(),
                yes: true,
                dry_run: false,
                dir: Some(uncreated_dir.clone()),
                simulate_free_disk_mb: Some(100_000),
                json: false,
            },
            None,
            false,
            false,
        )
        .await
        .expect_err("live download with simulate_free_disk_mb must be rejected");
        assert!(
            live_sim_err
                .to_string()
                .contains("simulated_inputs_require_dry_run"),
            "unexpected error: {live_sim_err}"
        );
        assert!(
            !uncreated_dir.exists(),
            "refused live simulated download must not create target_dir"
        );

        // 2. Dry-run planning with sufficient simulated disk succeeds with zero filesystem mutations.
        run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "gemma".to_string(),
                yes: false,
                dry_run: true,
                dir: Some(uncreated_dir.clone()),
                simulate_free_disk_mb: Some(100_000),
                json: false,
            },
            None,
            false,
            true,
        )
        .await
        .expect("dry-run download plan with sufficient simulated disk should succeed");
        assert!(
            !uncreated_dir.exists(),
            "dry-run download plan must not create target_dir"
        );

        // 3. Dry-run planning with insufficient simulated disk (< 4096 MiB reserve) fails with disk_reserve_violation.
        let low_disk_err = run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "gemma".to_string(),
                yes: false,
                dry_run: true,
                dir: Some(uncreated_dir.clone()),
                simulate_free_disk_mb: Some(4095),
                json: false,
            },
            None,
            false,
            true,
        )
        .await
        .expect_err("dry-run below 4096 MiB reserve must fail closed");
        assert!(
            low_disk_err.to_string().contains("4096"),
            "expected 4096 MiB reserve error, got: {low_disk_err}"
        );
        assert!(!uncreated_dir.exists());
    }

    #[test]
    fn global_json_reaches_every_engine_subcommand_variant() {
        for cmd in [
            EngineCommands::Probe { json: false },
            EngineCommands::Status { json: false },
            EngineCommands::Packs { json: false },
            EngineCommands::Plan {
                model: "boot-assistant".to_string(),
                ctx: None,
                prefer_strata: false,
                json: false,
            },
        ] {
            assert!(!engine_command_wants_json(&cmd));
            run_engine_command_with_options(&cmd, true, true)
                .expect("global json execution must succeed");
        }
        let serve_err = run_engine_command_with_options(
            &EngineCommands::Serve {
                model: PathBuf::from("m.gguf"),
                host: "127.0.0.1".to_string(),
                port: 8787,
                ctx_size: Some(0),
                kv: crate::cli::args::EngineKvMode::Auto,
                device: crate::cli::args::EngineDeviceMode::Auto,
                prefix_cache: true,
                no_prefix_cache: false,
                prefix_cache_idle_secs: 300,
                lora_adapters: Vec::new(),
                lora_dir: None,
            },
            true,
            true,
        )
        .unwrap_err();
        assert!(serve_err.to_string().contains("--ctx-size"));
    }

    #[tokio::test]
    async fn empty_simulate_hardware_json_fails_closed_and_kv_fit_reports_honest_provenance() {
        // 1. Empty / whitespace `--simulate-hardware-json` MUST fail closed (`invalid_simulated_hardware_json`),
        //    never falling back to `None` (live host hardware probe) on either `models select` or `models upgrade`.
        for raw in ["", "   ", "\n\t", "{bad"] {
            let select_err = run_models_command_with_offline(
                &ModelsCommands::Select(crate::cli::args::ModelsSelectArgs {
                    source: Some("catalog".to_string()),
                    ctx: None,
                    prefer: None,
                    simulate_hardware_json: Some(raw.to_string()),
                    json: false,
                }),
                None,
                false,
                true,
            )
            .await
            .expect_err("empty/corrupt simulate_hardware_json on models select must fail closed");
            assert!(
                format!("{select_err:#}").contains("invalid_simulated_hardware_json"),
                "unexpected select error for `{raw:?}`: {select_err:#}"
            );

            let upgrade_err = run_models_command_with_offline(
                &ModelsCommands::Upgrade(crate::cli::args::ModelsUpgradeArgs {
                    target: Some("gemma".to_string()),
                    source: None,
                    ctx: None,
                    prefer: None,
                    kv: None,
                    yes: true,
                    dir: None,
                    endpoint: None,
                    config_path_override: None,
                    cleanup_superseded: false,
                    dry_run: true,
                    no_persist: true,
                    simulate_hardware_json: Some(raw.to_string()),
                    simulate_free_disk_mb: Some(100_000),
                    json: false,
                }),
                None,
                false,
                true,
            )
            .await
            .expect_err("empty/corrupt simulate_hardware_json on models upgrade must fail closed");
            assert!(
                format!("{upgrade_err:#}").contains("invalid_simulated_hardware_json"),
                "unexpected upgrade error for `{raw:?}`: {upgrade_err:#}"
            );
        }

        // 2. Cohort fit wording distinguishes simulated hardware vs projected heuristic KV budget,
        //    never claiming "Fits measured hardware" and recording `kv_fit_measured: false`.
        let sim_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"disk_available_mb":100000,"gpus":[]}"#,
        )
        .unwrap();
        let sim_rows = evaluate_models_fit_cohort(&sim_hw, 100_000, true, |_| false);
        for row in &sim_rows {
            assert_eq!(row["simulated"], json!(true));
            assert_eq!(row["kv_fit_measured"], json!(false));
            let reason = row["fit_reason"].as_str().unwrap_or("");
            assert!(
                reason.starts_with("Fits simulated hardware")
                    && reason.contains("heuristic KV estimate"),
                "simulated fit_reason must state simulated hardware + heuristic KV estimate: {reason}"
            );
            assert!(!reason.contains("Fits measured hardware"));
        }

        let mut live_hw = sim_hw;
        live_hw.simulated = false;
        let live_rows = evaluate_models_fit_cohort(&live_hw, 100_000, true, |_| false);
        for row in &live_rows {
            assert_eq!(row["simulated"], json!(false));
            assert_eq!(row["kv_fit_measured"], json!(false));
            let reason = row["fit_reason"].as_str().unwrap_or("");
            assert!(
                reason.starts_with("Fits projected hardware budget")
                    && reason.contains("heuristic KV estimate"),
                "live heuristic fit_reason must state projected budget + heuristic KV estimate: {reason}"
            );
            assert!(!reason.contains("Fits measured hardware"));
        }

        assert_eq!(
            sanitize_heuristic_catalog_fit_reason(
                "Fits measured hardware (1580 MiB req, KV q4_rot 3.56x vs F16, ctx=65536)."
            ),
            "Fits projected hardware budget (heuristic KV estimate; 1580 MiB req, KV q4_rot 3.56x vs F16, ctx=65536)."
        );

        // 3. Stdout writer helpers propagate ALL I/O errors (including BrokenPipe, ENOSPC, EIO) so headless pipes never exit 0 on write failure.
        struct BrokenPipeWriter;
        impl std::io::Write for BrokenPipeWriter {
            fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "pipe closed",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        struct FailingWriter;
        impl std::io::Write for FailingWriter {
            fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "disk error",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        struct FailingFlushWriter;
        impl std::io::Write for FailingFlushWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::other("ENOSPC on stdout flush"))
            }
        }

        assert!(write_line_to_writer(BrokenPipeWriter, "hello").is_err());
        assert!(write_json_to_writer(BrokenPipeWriter, &json!({"ok": true})).is_err());
        assert!(write_line_to_writer(FailingWriter, "hello").is_err());
        assert!(write_json_to_writer(FailingWriter, &json!({"ok": true})).is_err());
        assert!(write_line_to_writer(FailingFlushWriter, "hello").is_err());
        assert!(write_json_to_writer(FailingFlushWriter, &json!({"ok": true})).is_err());
    }

    #[tokio::test]
    async fn audit09_simulated_hw_guards_open_native_model_preflight_and_models_json_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let gguf_path = tmp.path().join("huge_kv.gguf");
        let gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "huge-kv".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 262_144),
                    ("llama.block_count".into(), 128),
                    ("llama.embedding_length".into(), 8192),
                    ("llama.feed_forward_length".into(), 28672),
                    ("llama.attention.head_count".into(), 64),
                    ("llama.attention.head_count_kv".into(), 16),
                    ("llama.attention.key_length".into(), 128),
                    ("llama.attention.value_length".into(), 128),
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
        std::fs::write(&gguf_path, gguf_bytes).unwrap();

        // 1. Unmeasured host RAM + unmeasured discrete GPU VRAM never claims `weights_fit_measured: true`
        let mut unmeasured_dgpu_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":false,"disk_available_mb":100000,"gpus":[{"vendor":"Nvidia","name":"RTX","vram_total_mb":24576,"vram_free_mb":0,"vram_free_measured":false,"unified_memory":false}]}"#,
        )
        .unwrap();
        unmeasured_dgpu_hw.simulated = false;
        let rows = evaluate_models_fit_cohort(&unmeasured_dgpu_hw, 100_000, true, |_| false);
        for row in &rows {
            assert_eq!(
                row["weights_fit_measured"],
                json!(false),
                "unmeasured RAM + unmeasured VRAM must never claim weights_fit_measured"
            );
        }

        // 2. Oversize KV budget exceeds measured host RAM in preflight_budget_fits_hardware
        let pf = inspect_gguf_file(&gguf_path).unwrap();
        let budget_f16 = pf.estimate_memory_budget(262_144, KvCacheDtype::F16, 1, true, 512);
        let mut small_live_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        small_live_hw.simulated = false;
        assert!(!preflight_budget_fits_hardware(&small_live_hw, &budget_f16));

        // 3. `open_native_model_with_provenance` rejects simulated hardware profile before opening weights
        {
            let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_SIMULATE_HARDWARE_JSON"]);
            std::env::set_var(
                "SELFWARE_SIMULATE_HARDWARE_JSON",
                r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":131072,"ram_available_mb":120000,"ram_available_measured":true,"gpus":[]}"#,
            );
            let sim_err = match open_native_model_with_provenance(&gguf_path, 2048, None, false) {
                Ok(_) => panic!("live open_native_model_with_provenance must reject simulated hw"),
                Err(e) => e,
            };
            assert!(
                format!("{sim_err:#}").contains("simulated_inputs_require_dry_run"),
                "expected simulated_inputs_require_dry_run, got: {sim_err:#}"
            );
        }

        // 4. Malformed `SELFWARE_SIMULATE_HARDWARE_JSON` fails closed across Fit, Inspect, Search, Upgrade in JSON mode
        {
            let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_SIMULATE_HARDWARE_JSON"]);
            std::env::set_var("SELFWARE_SIMULATE_HARDWARE_JSON", "{corrupt");

            for cmd in [
                ModelsCommands::Fit { json: true },
                ModelsCommands::Inspect {
                    path: gguf_path.clone(),
                    json: true,
                },
                ModelsCommands::Search(crate::cli::args::ModelsSearchArgs {
                    query: None,
                    source: "catalog".to_string(),
                    task: None,
                    quant: None,
                    arch: None,
                    kv: None,
                    min_ctx: None,
                    max_ram_mb: None,
                    max_disk_mb: None,
                    cached_only: false,
                    trending: false,
                    limit: 5,
                    json: true,
                }),
                ModelsCommands::Upgrade(crate::cli::args::ModelsUpgradeArgs {
                    target: Some("gemma".to_string()),
                    source: None,
                    ctx: None,
                    prefer: None,
                    kv: None,
                    yes: true,
                    dir: Some(tmp.path().to_path_buf()),
                    endpoint: None,
                    config_path_override: None,
                    cleanup_superseded: false,
                    dry_run: true,
                    no_persist: true,
                    simulate_hardware_json: None,
                    simulate_free_disk_mb: Some(100_000),
                    json: true,
                }),
            ] {
                let mut emitted = false;
                let err =
                    run_models_command_with_offline_tracked(&cmd, None, true, true, &mut emitted)
                        .await
                        .expect_err("malformed SELFWARE_SIMULATE_HARDWARE_JSON must fail closed");
                assert!(emitted, "JSON error object must be emitted for {cmd:?}");
                assert!(
                    format!("{err:#}").contains("invalid_simulated_hardware_json"),
                    "expected invalid_simulated_hardware_json for {cmd:?}, got: {err:#}"
                );
            }
        }
    }

    #[tokio::test]
    async fn models_fit_authorized_vs_projected_and_download_offline_vs_online_dry_run() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().unwrap();
        let mut live_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"disk_available_mb":100000,"gpus":[]}"#,
        )
        .unwrap();
        live_hw.simulated = false;

        // 1. Uncached cohort evaluation: `projected_fit: true`, `fit_verified: false`, `authorized_fit: false`, `ready: false`.
        let uncached_rows = evaluate_models_fit_cohort_with_paths(&live_hw, 50_000, true, |_| None);
        let fg_uncached = uncached_rows
            .iter()
            .find(|r| r["id"] == "boot-assistant")
            .expect("boot-assistant row");
        assert_eq!(fg_uncached["projected_fit"], true);
        assert_eq!(fg_uncached["fit_verified"], false);
        assert_eq!(fg_uncached["authorized_fit"], false);
        assert_eq!(fg_uncached["ready"], false);

        // 2. `--offline --dry-run` on `models download`:
        //    - Curated slug succeeds zero-network
        run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "gemma".to_string(),
                yes: true,
                dir: Some(tmp.path().to_path_buf()),
                dry_run: true,
                simulate_free_disk_mb: Some(100_000),
                json: true,
            },
            None,
            true,
            true,
        )
        .await
        .expect("offline dry-run download for curated slug must succeed");

        //    - Uncached arbitrary `owner/repo` returns typed `OfflineDryRunMetadataRequiredError`
        let uncached_err = run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "acme/uncached-hf-repo-GGUF".to_string(),
                yes: true,
                dir: Some(tmp.path().to_path_buf()),
                dry_run: true,
                simulate_free_disk_mb: Some(100_000),
                json: true,
            },
            None,
            true,
            true,
        )
        .await
        .expect_err("offline dry-run download for uncached arbitrary HF repo must fail closed");
        assert!(
            uncached_err
                .downcast_ref::<crate::boot::hf_hub::OfflineDryRunMetadataRequiredError>()
                .is_some(),
            "expected OfflineDryRunMetadataRequiredError, got: {uncached_err:#}"
        );

        // 3. Online HF repo resolution (`SELFWARE_HF_API_BASE` mock loopback) records
        //    `metadata_fetched_online: true` & `offline_plan: false` while downloading zero weight bytes!
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let api_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let weight_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let api_hits_srv = std::sync::Arc::clone(&api_hits);
        let weight_hits_srv = std::sync::Arc::clone(&weight_hits);
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("/api/models/") {
                    api_hits_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let body = serde_json::json!({
                        "id": "acme/mock-online-GGUF",
                        "sha": "0123456789abcdef0123456789abcdef01234567",
                        "siblings": [{
                            "rfilename": "mock-model-Q4_K_M.gguf",
                            "size": 104857600u64,
                            "lfs": {
                                "oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                                "size": 104857600u64
                            }
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else {
                    weight_hits_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });

        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_HF_API_BASE",
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        let base = format!("http://{addr}");
        std::env::set_var("SELFWARE_HF_API_BASE", &base);
        let resolved = crate::boot::hf_hub::resolve_hf_repo_gguf(
            "acme/mock-online-GGUF",
            Some("Q4_K_M"),
            false,
        )
        .await
        .expect("online mock HF metadata fetch");
        assert!(resolved.metadata_fetched_online);
        assert!(!resolved.offline_plan);
        assert_eq!(api_hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            weight_hits.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "dry-run metadata resolution must download zero weight bytes"
        );
        srv.abort();
    }

    #[tokio::test]
    async fn fit_reserve_and_sha256_offline_config_partial_metadata_and_zero_tensor_download_gates()
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().unwrap();

        // 1. `evaluate_models_fit_cohort_with_paths` forces `disk_measured = false` when `hw.simulated`
        //    even if caller passed `disk_measured = true`, and requires `model_mb + 4096 MiB` for uncached!
        let sim_with_disk = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"disk_available_mb":4200,"gpus":[]}"#,
        )
        .unwrap();
        let sim_rows = evaluate_models_fit_cohort_with_paths(&sim_with_disk, 4200, true, |_| None);
        let fg_sim = sim_rows
            .iter()
            .find(|r| r["id"] == "boot-assistant")
            .unwrap();
        assert_eq!(
            fg_sim["disk_measured"], false,
            "simulated hardware must always report disk_measured=false"
        );
        assert_eq!(fg_sim["disk_simulated"], true);
        // FunctionGemma (~274 MiB) + 4096 MiB reserve = ~4370 MiB > 4200 MiB -> `disk_ok = false`!
        assert!(fg_sim["required_disk_mb"].as_u64().unwrap() > 4096);
        assert_eq!(fg_sim["disk_ok"], false);
        assert_eq!(fg_sim["projected_fit"], false);

        // 2. `resolve_verified_fit_catalog_path` verifies SHA-256 (rejecting wrong-digest file of exact
        //    `spec.size_bytes` and matching `SELFWARE_BOOT_MODEL` only to its own filename/digest).
        let fg_spec = find_boot_model_spec("boot-assistant").unwrap();
        let lfm3_spec = find_boot_model_spec("lfm3-1.7b-gsq-1gb").unwrap();
        let fake_fg = tmp.path().join(fg_spec.file_name);
        // Small fake file -> rejected immediately without matching
        std::fs::write(&fake_fg, b"wrong-bytes").unwrap();
        assert!(resolve_verified_fit_catalog_path(tmp.path(), None, None, fg_spec).is_none());
        assert!(resolve_verified_fit_catalog_path(
            tmp.path(),
            None,
            Some(&fake_fg.display().to_string()),
            lfm3_spec
        )
        .is_none());

        // 3. `config_path` with `[agent]\noffline_mode = true` blocks online HF download even when `offline_global = false`!
        let offline_cfg = tmp.path().join("offline_selfware.toml");
        std::fs::write(&offline_cfg, "[agent]\noffline_mode = true\n").unwrap();
        let mut emitted = false;
        let cfg_offline_err = run_models_command_with_offline_tracked(
            &ModelsCommands::Download {
                slug_or_repo: "acme/uncached-hf-repo-GGUF".to_string(),
                yes: true,
                dry_run: false,
                dir: Some(tmp.path().to_path_buf()),
                simulate_free_disk_mb: None,
                json: true,
            },
            Some(&offline_cfg),
            true,
            false,
            &mut emitted,
        )
        .await
        .expect_err("agent.offline_mode = true in config_path must enforce effective_offline");
        assert!(cfg_offline_err
            .to_string()
            .contains("offline_egress_blocked"));

        // 4. `open_native_model_with_provenance` rejects 0-tensor and partial-metadata (`defaults_used=true`) GGUFs!
        let zero_tensor_path = tmp.path().join("zero_tensors.gguf");
        let zero_tensor_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".into(),
                name: "zero-tensors".into(),
                u32_kvs: vec![
                    ("gemma3.context_length".into(), 4096),
                    ("gemma3.block_count".into(), 2),
                    ("gemma3.embedding_length".into(), 64),
                    ("gemma3.feed_forward_length".into(), 128),
                    ("gemma3.attention.head_count".into(), 2),
                    ("gemma3.attention.head_count_kv".into(), 1),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![],
            });
        std::fs::write(&zero_tensor_path, &zero_tensor_bytes).unwrap();
        let zt_err = match open_native_model_with_provenance(&zero_tensor_path, 512, None, false) {
            Ok(_) => panic!("0-tensor GGUF must fail open_native_model_with_provenance"),
            Err(e) => e,
        };
        assert!(zt_err.to_string().contains("incomplete_gguf_kv_metadata"));

        let partial_path = tmp.path().join("partial_kv.gguf");
        let partial_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".into(),
                name: "partial-kv".into(),
                u32_kvs: vec![
                    ("gemma3.context_length".into(), 4096),
                    ("gemma3.block_count".into(), 2),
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
        std::fs::write(&partial_path, &partial_bytes).unwrap();
        let p_err = match open_native_model_with_provenance(&partial_path, 512, None, false) {
            Ok(_) => panic!("partial-metadata GGUF (defaults_used=true) must fail open_native_model_with_provenance"),
            Err(e) => e,
        };
        assert!(p_err.to_string().contains("incomplete_gguf_kv_metadata"));

        // 5. `models download` post-download GGUF gate unlinks and fails closed on 0-tensor GGUF!
        let sha_zt = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(&zero_tensor_bytes);
            hex::encode(h.finalize())
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let zt_clone = zero_tensor_bytes.clone();
        let sha_clone = sha_zt.clone();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let b = zt_clone.clone();
                let sh = sha_clone.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.contains("/api/models/acme/zero-tensor") {
                        let body = serde_json::json!({
                            "id": "acme/zero-tensor",
                            "sha": "rev1",
                            "siblings": [{
                                "rfilename": "zero.gguf",
                                "size": b.len(),
                                "lfs": { "sha256": sh, "size": b.len() }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            b.len()
                        );
                        let _ = s.write_all(hdr.as_bytes()).await;
                        let _ = s.write_all(&b).await;
                    }
                });
            }
        });

        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_HF_API_BASE",
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        std::env::set_var("SELFWARE_HF_API_BASE", format!("http://{addr}"));

        let dl_dir = tmp.path().join("dl_zt");
        std::fs::create_dir_all(&dl_dir).unwrap();
        let bad_dl_err = run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "acme/zero-tensor".to_string(),
                yes: true,
                dry_run: false,
                dir: Some(dl_dir.clone()),
                simulate_free_disk_mb: None,
                json: true,
            },
            None,
            true,
            false,
        )
        .await
        .expect_err("0-tensor downloaded GGUF must fail closed");
        assert!(bad_dl_err.to_string().contains("0-tensor GGUF"));
        assert!(
            !dl_dir.join("zero.gguf").exists(),
            "0-tensor GGUF must be unlinked after post-download inspection fails"
        );
        srv.abort();
    }

    #[test]
    fn e2e1_engine_run_kv_compression_ratio_provider_selection_copy_and_offline_header_label() {
        use crate::engine::kv_cache::KvCacheStats;

        // 1. Short sequence (`seq_len = 37`) against preallocated 1024-token page (`compression_ratio = 0.037`)
        //    under `KvPrecision::GsqQ4_0` preserves the true measured `compression_ratio` (`0.037`, never
        //    substituting the theoretical codec ratio; AGENTS.md Rules 3 & 4) while reporting per-token
        //    codec ratios separately under `compression_vs_f32` (~6.10x) and `compression_vs_f16` (~3.05x).
        let stats = KvCacheStats {
            precision: KvPrecision::GsqQ4_0,
            seq_len: 37,
            max_context: 32_768,
            allocated_bytes: 1_000_000,
            logical_f32_bytes: 37_000,
            swa_saved_bytes: 0,
            compression_ratio: 0.037,
            pages_allocated: 18,
            recurrent_state_bytes: 0,
        };
        let kv_json = build_engine_run_kv_cache_json(&stats, 256);
        let measured_ratio = kv_json["compression_ratio"].as_f64().unwrap();
        let vs_f32 = kv_json["compression_vs_f32"].as_f64().unwrap();
        let vs_f16 = kv_json["compression_vs_f16"].as_f64().unwrap();
        assert!(
            (measured_ratio - 0.037).abs() < 1e-9,
            "expected measured 0.037x compression_ratio (no theoretical substitution), got {measured_ratio} ({kv_json})"
        );
        assert!(
            vs_f32 > 6.0 && vs_f32 < 6.2,
            "expected ~6.10x codec compression_vs_f32 for GsqQ4_0, got {vs_f32} ({kv_json})"
        );
        assert!(
            vs_f16 > 3.0 && vs_f16 < 3.1,
            "expected ~3.05x codec compression_vs_f16 for GsqQ4_0, got {vs_f16} ({kv_json})"
        );
        assert_eq!(kv_json["active_seq_logical_f32_bytes"], json!(37_000));
        assert_eq!(kv_json["page_allocated_ratio"], json!(0.037));

        let mut unallocated_stats = stats;
        unallocated_stats.allocated_bytes = 0;
        unallocated_stats.compression_ratio = 0.0;
        let zero_kv_json = build_engine_run_kv_cache_json(&unallocated_stats, 256);
        assert_eq!(zero_kv_json["compression_ratio"].as_f64(), Some(0.0));

        // 2. Exit-6 `provider_selection` error formatting omits misleading `-m auto-edit` / `-m yolo`
        //    tool-approval hint while keeping exit code 6 and pointing to `--offline` / `--endpoint` / `selfware init`.
        let err = crate::cli::build_unattended_provider_decision_error();
        assert_eq!(crate::errors::get_exit_code(&err), 6);
        let exit_msg = crate::cli::process_exit_message(&err, false).expect("exit message");
        assert!(
            !exit_msg.contains("Re-run with `-m auto-edit`"),
            "provider_selection must not suggest `-m auto-edit` / `-m yolo`:\n{exit_msg}"
        );
        assert!(
            exit_msg.contains("--offline") && exit_msg.contains("selfware init"),
            "expected explicit provider remediation:\n{exit_msg}"
        );
        let sr = crate::cli::build_pre_agent_failed_session_result(
            &crate::config::Config::default(),
            &err,
        );
        assert_eq!(sr.exit_status, 6);
        assert!(!sr.stop_reason.contains("Re-run with `-m auto-edit`"));

        // 3. `--offline` startup box renders `Offline / LocalLoopback` instead of `Remote`.
        let ctx = crate::ui::components::WorkshopContext::from_config(
            "https://llm.selfware.design/v1",
            "deepseek-v4.1-flash",
        );
        let offline_box = crate::cli::render_workshop_header_with_offline(&ctx, true);
        assert!(
            offline_box.contains("Offline / LocalLoopback") && !offline_box.contains("Remote"),
            "expected Offline / LocalLoopback in --offline startup box, got:\n{offline_box}"
        );
    }

    #[test]
    fn engine_probe_badges_simulated_and_software_backends_sim_never_ready_in_text_or_json() {
        use crate::engine::hardware_probe::PcCapabilityReport;
        use crate::engine::ComputeBackendReport;

        // 1. Simulated hardware profile (`hw.simulated == true`): available backends MUST render
        //    `[SIM  ]`, unavailable backends `[OFF  ]`, NEVER `[READY]`, and JSON `"ready"` is `false`.
        let sim_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim Threadripper","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        assert!(sim_hw.simulated);
        let sim_report = PcCapabilityReport::from_hardware_profile(sim_hw);
        let sim_text = render_engine_probe_text(&sim_report);
        assert!(
            !sim_text.contains("[READY]"),
            "simulated engine probe must never badge any backend [READY]:\n{sim_text}"
        );
        assert!(sim_text.contains("[SIM  ] nvidia-cuda"), "{sim_text}");
        assert!(sim_text.contains("[SIM  ] cpu-simd"), "{sim_text}");
        assert!(sim_text.contains("[OFF  ] apple-metal"), "{sim_text}");
        assert!(
            sim_text.contains("(auto-selected: nvidia-cuda [simulated]):"),
            "{sim_text}"
        );

        let sim_json = build_engine_probe_json(&sim_report);
        assert_eq!(sim_json["simulated"], json!(true));
        assert_eq!(sim_json["ready"], json!(false));
        let sim_backends = sim_json["pure_rust_backends"]
            .as_array()
            .expect("pure_rust_backends array");
        assert!(!sim_backends.is_empty());
        for b in sim_backends {
            assert_eq!(b["simulated"], json!(true), "backend: {b}");
            assert_eq!(
                b["ready"],
                json!(false),
                "simulated backend must never set ready=true: {b}"
            );
            assert_ne!(b["status_badge"], json!("READY"), "backend: {b}");
        }

        // 2. Live host (`hw.simulated == false`) mixing a genuinely live native backend (`CpuSimd`),
        //    a software Vulkan emulator (`llvmpipe`), a `[SIMULATED]` backend entry, and an unavailable GPU.
        let mut live_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Live Xeon","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        live_hw.simulated = false;
        let mixed_backends = vec![
            ComputeBackendReport {
                kind: ComputeBackendKind::AppleMetal,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "runtime-msl-jit".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 0,
                detail: "Metal not supported on Linux".into(),
            },
            ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: true,
                device_name: "Sim GPU".into(),
                device_ordinal: Some(0),
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "ptx-7.8-emitter".into(),
                unified_memory: false,
                memory_bytes: 8 * 1024 * 1024 * 1024,
                simd_width: 32,
                detail: "[SIMULATED] synthetic CUDA backend".into(),
            },
            ComputeBackendReport {
                kind: ComputeBackendKind::Vulkan,
                available: true,
                device_name: "llvmpipe (LLVM 17.0.6, 256 bits)".into(),
                device_ordinal: Some(0),
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "spirv-1.3-emitter".into(),
                unified_memory: true,
                memory_bytes: 8 * 1024 * 1024 * 1024,
                simd_width: 32,
                detail: "vulkan:0 llvmpipe software rasterizer".into(),
            },
            ComputeBackendReport {
                kind: ComputeBackendKind::CpuSimd,
                available: true,
                device_name: "CPU (x86_64 AVX2+FMA)".into(),
                device_ordinal: None,
                parity_verified: true,
                parity_skipped: false,
                compiler_pipeline: "x86_64-avx2-fma+x4".into(),
                unified_memory: true,
                memory_bytes: 0,
                simd_width: 8,
                detail: "Active CPU SIMD tier `x86_64 AVX2+FMA`".into(),
            },
        ];
        let mixed_report = PcCapabilityReport::from_hardware_and_backends(live_hw, mixed_backends);
        let mixed_text = render_engine_probe_text(&mixed_report);
        assert!(mixed_text.contains("[OFF  ] apple-metal"), "{mixed_text}");
        assert!(mixed_text.contains("[SIM  ] nvidia-cuda"), "{mixed_text}");
        assert!(mixed_text.contains("[SIM  ] vulkan-gpu"), "{mixed_text}");
        assert!(mixed_text.contains("[READY] cpu-simd"), "{mixed_text}");

        let mixed_json = build_engine_probe_json(&mixed_report);
        let by_kind: std::collections::HashMap<&str, &serde_json::Value> = mixed_json
            ["pure_rust_backends"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["kind"].as_str().unwrap(), b))
            .collect();
        assert_eq!(by_kind["apple-metal"]["ready"], json!(false));
        assert_eq!(by_kind["apple-metal"]["status_badge"], json!("OFF"));
        assert_eq!(by_kind["nvidia-cuda"]["simulated"], json!(true));
        assert_eq!(by_kind["nvidia-cuda"]["ready"], json!(false));
        assert_eq!(by_kind["nvidia-cuda"]["status_badge"], json!("SIM"));
        assert_eq!(by_kind["vulkan"]["simulated"], json!(true));
        assert_eq!(by_kind["vulkan"]["ready"], json!(false));
        assert_eq!(by_kind["vulkan"]["status_badge"], json!("SIM"));
        assert_eq!(by_kind["cpu-simd"]["simulated"], json!(false));
        assert_eq!(by_kind["cpu-simd"]["ready"], json!(true));
        assert_eq!(by_kind["cpu-simd"]["status_badge"], json!("READY"));
    }

    #[test]
    fn engine_probe_never_badges_ready_for_unsupported_or_bogus_selfware_force_isa() {
        use crate::engine::compute_backend::probe_cpu_simd_backend_for_host;
        use crate::engine::hardware_probe::PcCapabilityReport;

        // 1. Deterministic cross-architecture matrix (ARM64 + x86_64):
        //    - Unsupported `SELFWARE_FORCE_ISA` tiers (`avx512` on ARM64 / AVX2-only x86,
        //      `sme2` on non-SME2 ARM64 / x86, `neon` on x86, `bogus`) MUST badge `OFF  `,
        //      set `available == false`, `ready == false`, `status_badge == "OFF"`, and NEVER `[READY]`.
        let mut arm_hw = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        arm_hw.simulated = false;

        let mut x86_avx2_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        x86_avx2_hw.simulated = false;

        for (hw, force_isa) in [
            (&arm_hw, "avx512"),
            (&arm_hw, "sme2"),
            (&arm_hw, "bogus"),
            (&x86_avx2_hw, "avx512"),
            (&x86_avx2_hw, "sme2"),
            (&x86_avx2_hw, "neon"),
            (&x86_avx2_hw, "bogus"),
        ] {
            let cpu_report = probe_cpu_simd_backend_for_host(hw.cpu_isa, Some(force_isa));
            assert!(!cpu_report.available);
            assert_eq!(compute_backend_probe_badge(hw, &cpu_report), "OFF  ");

            let pc_report =
                PcCapabilityReport::from_hardware_and_backends(hw.clone(), vec![cpu_report]);
            let text = render_engine_probe_text(&pc_report);
            assert!(
                !text.contains("[READY]"),
                "unsupported SELFWARE_FORCE_ISA={force_isa} on {:?} must never print [READY]:\n{text}",
                hw.cpu_isa
            );
            assert!(text.contains("[OFF  ] cpu-simd"), "{text}");
            assert!(
                text.contains("(auto-selected: none (unavailable)):"),
                "{text}"
            );

            let probe_json = build_engine_probe_json(&pc_report);
            assert_eq!(probe_json["ready"], json!(false));
            let cpu_json = &probe_json["pure_rust_backends"][0];
            assert_eq!(cpu_json["available"], json!(false));
            assert_eq!(cpu_json["ready"], json!(false));
            assert_eq!(cpu_json["status_badge"], json!("OFF"));
        }

        // Even if a forged `ComputeBackendReport` had `available: true` for an unsupported ISA
        // (`x86_64-avx512` on `Arm64NeonDotProd`), `engine_cmd` defense-in-depth STILL badges `OFF  `.
        let mut forged_avx512 =
            probe_cpu_simd_backend_for_host(CpuIsa::X86Avx512Vnni, Some("avx512"));
        assert!(forged_avx512.available);
        assert_eq!(
            compute_backend_probe_badge(&arm_hw, &forged_avx512),
            "OFF  "
        );
        forged_avx512.available = true;
        let forged_report =
            PcCapabilityReport::from_hardware_and_backends(arm_hw.clone(), vec![forged_avx512]);
        let forged_json = build_engine_probe_json(&forged_report);
        assert_eq!(forged_json["ready"], json!(false));
        assert_eq!(
            forged_json["pure_rust_backends"][0]["available"],
            json!(false)
        );
        assert_eq!(forged_json["pure_rust_backends"][0]["ready"], json!(false));
        assert_eq!(
            forged_json["pure_rust_backends"][0]["status_badge"],
            json!("OFF")
        );

        // 2. Live host `SELFWARE_FORCE_ISA` end-to-end check:
        let env_guard = crate::test_support::EnvGuard::capture(&["SELFWARE_FORCE_ISA"]);
        let host_hw_isa = crate::engine::quant_kernels::detect_hw_cpu_isa();
        let unsupported_on_this_host =
            if crate::engine::quant_kernels::host_supports_cpu_isa(CpuIsa::X86Avx512Vnni) {
                "neon"
            } else {
                "avx512"
            };

        env_guard.set("SELFWARE_FORCE_ISA", unsupported_on_this_host);
        let live_unsupported = crate::engine::probe_cpu_simd_backend();
        assert!(
            !live_unsupported.available,
            "live SELFWARE_FORCE_ISA={unsupported_on_this_host} on {host_hw_isa:?} must be unavailable"
        );
        let mut live_host_hw = crate::engine::hardware_probe::probe_hardware();
        live_host_hw.simulated = false;
        assert_eq!(
            compute_backend_probe_badge(&live_host_hw, &live_unsupported),
            "OFF  "
        );

        // Downward subset `SELFWARE_FORCE_ISA=scalar` is supported on every host and stays `READY`.
        env_guard.set("SELFWARE_FORCE_ISA", "scalar");
        let live_scalar = crate::engine::probe_cpu_simd_backend();
        assert!(live_scalar.available);
        assert_eq!(
            compute_backend_probe_badge(&live_host_hw, &live_scalar),
            "READY"
        );
    }

    #[tokio::test]
    async fn offline_models_download_dry_run_aliases_never_claim_cached_when_absent_or_unhashed() {
        let tmp = tempfile::tempdir().unwrap();
        let empty_dir = tmp.path().join("empty_models");
        std::fs::create_dir_all(&empty_dir).unwrap();

        // 1. Aliases like `64k`, `q4`, and `lfm` (resolved via `resolve_endpoint_upgrade_target`)
        //    must NEVER report `cached: true` or bypass the 4096 MiB + model_size reserve check
        //    when the GGUF is absent or unhashed on disk.
        let lfm_spec = find_boot_model_spec("lfm3-1.7b-gsq-1gb").expect("lfm3 spec");
        for alias in ["64k", "q4", "lfm"] {
            // Insufficient disk (`4200 MiB < 954 MiB + 4096 MiB`) MUST fail closed because it is NOT cached!
            let low_err = run_models_command_with_offline(
                &ModelsCommands::Download {
                    slug_or_repo: alias.to_string(),
                    yes: false,
                    dry_run: true,
                    dir: Some(empty_dir.clone()),
                    simulate_free_disk_mb: Some(4_200),
                    json: false,
                },
                None,
                false,
                true,
            )
            .await
            .expect_err("uncached alias under tight simulated disk must not be treated as cached");
            assert!(
                low_err.to_string().contains("4096"),
                "expected 4096 MiB reserve violation for uncached `{alias}`, got: {low_err}"
            );

            // Via `models_download` tool JSON output (same logic): `cached` must be `false` on real empty dir.
            let tool = crate::tools::models::ModelsDownloadTool;
            let val = crate::tools::Tool::execute(
                &tool,
                json!({
                    "slug": alias,
                    "dry_run": true,
                    "offline": true,
                    "target_dir": empty_dir.display().to_string(),
                }),
            )
            .await
            .expect("dry-run plan on empty dir with measured host disk");
            assert_eq!(
                val["cached"],
                json!(false),
                "absent `{alias}` must report cached=false, got: {val}"
            );
            assert_eq!(val["model_id"], json!(lfm_spec.id));
        }

        // 2. Even if an unverified/wrong-digest file with the exact `lfm_spec.file_name` sits in `target_dir`,
        //    both `verify_planned_gguf_cached_in_dir` and `models_download --dry-run` must report `cached: false`.
        let forged_dest = empty_dir.join(lfm_spec.file_name);
        std::fs::write(&forged_dest, b"not-a-valid-pinned-gguf").unwrap();
        assert!(!crate::boot::hf_hub::verify_planned_gguf_cached_in_dir(
            &forged_dest,
            lfm_spec.id,
            lfm_spec.sha256,
            Some(lfm_spec.size_bytes),
        ));
        let forged_val = crate::tools::Tool::execute(
            &crate::tools::models::ModelsDownloadTool,
            json!({
                "slug": "64k",
                "dry_run": true,
                "offline": true,
                "target_dir": empty_dir.display().to_string(),
            }),
        )
        .await
        .expect("dry-run plan with forged on-disk file");
        assert_eq!(
            forged_val["cached"],
            json!(false),
            "unhashed/wrong-digest file for `64k` must report cached=false, got: {forged_val}"
        );
    }

    #[test]
    fn engine_parity_cli_renders_all_five_lanes_and_parses_json_flag() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_FORCE_ISA",
            "SELFWARE_SIMULATE_HARDWARE_JSON",
            "SELFWARE_CUDA_SKIP_PARITY",
            "SELFWARE_VULKAN_SKIP_PARITY",
            "SELFWARE_ENGINE_DEVICE",
        ]);
        let parsed = parse_engine_parity_cli_args(["selfware", "engine", "parity", "--json"])
            .expect("recognized engine parity argv")
            .expect("valid engine parity flags");
        assert_eq!(parsed, (None, true, false));

        let report = crate::engine::build_host_backend_parity_matrix(None, None, None)
            .expect("build host backend parity matrix");
        assert_eq!(report.receipts.len(), 5);

        let json_doc = build_engine_parity_json(&report);
        assert_eq!(json_doc["lane_count"], json!(5));
        let lanes = json_doc["receipts"].as_array().expect("receipts array");
        let lane_names: Vec<&str> = lanes
            .iter()
            .filter_map(|row| row["lane"].as_str())
            .collect();
        assert_eq!(
            lane_names,
            vec![
                "selfware-cpu",
                "selfware-cuda",
                "selfware-vulkan",
                "upstream-cpu-or-cuda",
                "prism-runtime",
            ]
        );
        for row in lanes {
            let receipt_sha = row["receipt_binding_sha256"].as_str().unwrap();
            assert!(crate::engine::is_valid_sha256_hex(receipt_sha));
            let prompt_sha = row["prompt_utf8_sha256"].as_str().unwrap();
            assert!(crate::engine::is_valid_sha256_hex(prompt_sha));
        }

        let text = render_engine_parity_text(&report);
        assert!(text.contains("Selfware Deterministic Backend Parity Matrix (5 Runtime Lanes)"));
        assert!(text.contains("selfware-cpu"));
        assert!(text.contains("selfware-cuda"));
        assert!(text.contains("selfware-vulkan"));
        assert!(text.contains("upstream-cpu-or-cuda"));
        assert!(text.contains("prism-runtime"));

        try_parse_and_run_engine_parity_args(["selfware", "engine", "parity", "--json"])
            .expect("dispatched engine parity --json")
            .expect("engine parity --json execution succeeded");

        // Defense-in-depth renderer check: even if a deserialized receipt carries
        // `availability == Ready` with `smoke_vector_verified == false` OR without a
        // verified smoke output sample (`output_valid == None`), the CLI table must print
        // `UNVERIFIED` and never `"READY"` or `"verified ready on current host"`.
        let mut forged_report = report.clone();
        forged_report.receipts[3].availability = crate::engine::BackendAvailability::Ready;
        forged_report.receipts[3].smoke_vector_verified = false;
        let forged_text = render_engine_parity_text(&forged_report);
        let upstream_line = forged_text
            .lines()
            .find(|l| l.contains("upstream-cpu-or-cuda"))
            .expect("upstream lane line");
        assert!(
            upstream_line.contains("UNVERIFIED"),
            "unverified Ready receipt must render UNVERIFIED: {upstream_line}"
        );
        assert!(
            !upstream_line.contains("verified ready on current host"),
            "unverified Ready receipt must never claim verified ready: {upstream_line}"
        );

        let mut forged_no_eval = report.clone();
        forged_no_eval.receipts[0].output_valid = None;
        let no_eval_text = render_engine_parity_text(&forged_no_eval);
        let cpu_no_eval_line = no_eval_text
            .lines()
            .find(|l| l.contains("selfware-cpu"))
            .expect("cpu lane line");
        assert!(
            cpu_no_eval_line.contains("UNVERIFIED"),
            "Ready receipt without executed smoke sample (`output_valid == None`) must render UNVERIFIED: {cpu_no_eval_line}"
        );
        assert!(
            !cpu_no_eval_line.contains("verified ready on current host"),
            "Ready receipt without executed smoke sample must never claim verified ready: {cpu_no_eval_line}"
        );
    }

    #[test]
    fn engine_probe_never_badges_parity_skipped_or_unverified_accelerator_ready() {
        use crate::engine::hardware_probe::PcCapabilityReport;
        use crate::engine::ComputeBackendReport;

        let mut live_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Live Ryzen","cpu_cores":16,"cpu_isa":"X86Avx512Vnni","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        live_hw.simulated = false;

        let parity_skipped_cuda = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: true,
            device_name: "cuda:0 — NVIDIA GeForce RTX 5090".into(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: true,
            compiler_pipeline: "nvrtc-jit+ptx-8.7 (sm_120)".into(),
            unified_memory: false,
            memory_bytes: 31 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "cuda:0 NVIDIA GeForce RTX 5090 (parity_skipped=true)".into(),
        };
        let unverified_vulkan = ComputeBackendReport {
            kind: ComputeBackendKind::Vulkan,
            available: true,
            device_name: "vulkan:0 — Radeon 890M".into(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: false,
            compiler_pipeline: "spirv-1.3-emitter".into(),
            unified_memory: true,
            memory_bytes: 16 * 1024 * 1024 * 1024,
            simd_width: 64,
            detail: "vulkan:0 Radeon 890M".into(),
        };
        let failed_parity_cuda = ComputeBackendReport {
            kind: ComputeBackendKind::AmdMlirHip,
            available: false,
            device_name: "amd-mlir:0 — RX 7900 XTX".into(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: false,
            compiler_pipeline: "mlir-amdgcn+hiprtc".into(),
            unified_memory: false,
            memory_bytes: 24 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "[degraded] smoke parity gate failed".into(),
        };
        let cpu_ok = crate::engine::compute_backend::probe_cpu_simd_backend_for_host(
            CpuIsa::X86Avx512Vnni,
            None,
        );

        let report = PcCapabilityReport::from_hardware_and_backends(
            live_hw,
            vec![
                parity_skipped_cuda,
                unverified_vulkan,
                failed_parity_cuda,
                cpu_ok,
            ],
        );
        let text = render_engine_probe_text(&report);
        assert!(
            text.contains("[DEGRADED] nvidia-cuda"),
            "parity-skipped CUDA must render [DEGRADED], never [READY]:\n{text}"
        );
        assert!(
            text.contains("[UNVERIFIED] vulkan-gpu"),
            "unverified Vulkan must render [UNVERIFIED], never [READY]:\n{text}"
        );
        assert!(
            text.contains("[DEGRADED] amd-mlir-hip"),
            "failed-parity GPU must render [DEGRADED]:\n{text}"
        );
        assert!(
            text.contains("(auto-selected: nvidia-cuda [degraded: parity skipped]):"),
            "auto-selected label must disclose degraded parity-skipped state:\n{text}"
        );

        let doc = build_engine_probe_json(&report);
        assert_eq!(
            doc["ready"],
            json!(false),
            "top-level ready must be false when selected backend skipped parity: {doc}"
        );
        let by_kind: std::collections::HashMap<&str, &serde_json::Value> = doc
            ["pure_rust_backends"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["kind"].as_str().unwrap(), b))
            .collect();
        assert_eq!(by_kind["nvidia-cuda"]["ready"], json!(false));
        assert_eq!(by_kind["nvidia-cuda"]["parity_verified"], json!(false));
        assert_eq!(by_kind["nvidia-cuda"]["parity_skipped"], json!(true));
        assert_eq!(by_kind["nvidia-cuda"]["device_ordinal"], json!(0));
        assert_eq!(by_kind["nvidia-cuda"]["status_badge"], json!("DEGRADED"));
        assert_eq!(by_kind["vulkan"]["ready"], json!(false));
        assert_eq!(by_kind["vulkan"]["parity_verified"], json!(false));
        assert_eq!(by_kind["vulkan"]["status_badge"], json!("UNVERIFIED"));
        assert_eq!(by_kind["amd-mlir-hip"]["ready"], json!(false));
        assert_eq!(by_kind["amd-mlir-hip"]["status_badge"], json!("DEGRADED"));
        assert_eq!(by_kind["cpu-simd"]["ready"], json!(true));
        assert_eq!(by_kind["cpu-simd"]["status_badge"], json!("READY"));
    }

    #[test]
    fn wave42_preflight_capacity_evidence_distinguishes_four_levels_across_eight_kv_modes() {
        let gguf_tmp = tempfile::NamedTempFile::new().expect("temp gguf");
        let mut lfm3_per_layer_kv = vec![0u32; 13];
        lfm3_per_layer_kv.extend(std::iter::repeat_n(4u32, 11));
        let gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "lfm3".into(),
                name: "wave42-lfm3-capacity".into(),
                u32_kvs: vec![
                    ("lfm3.context_length".into(), 262_144),
                    ("lfm3.block_count".into(), 24),
                    ("lfm3.embedding_length".into(), 2048),
                    ("lfm3.feed_forward_length".into(), 6144),
                    ("lfm3.attention.head_count".into(), 16),
                    ("lfm3.attention.key_length".into(), 128),
                    ("lfm3.attention.value_length".into(), 128),
                    ("lfm3.attention.sliding_window".into(), 256),
                    ("lfm3.shortconv.l_cache".into(), 7),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![("lfm3.attention.head_count_kv".into(), lfm3_per_layer_kv)],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![2048],
                    crate::engine::GgmlType::F32,
                )],
            });
        std::fs::write(gguf_tmp.path(), gguf_bytes).unwrap();
        let pf = inspect_gguf_file(gguf_tmp.path()).expect("inspect synthetic lfm3 gguf");

        // Constrained RAM host (`12 GiB` total, `920 MiB` free) forces lower precision KV modes
        // to fit strictly larger token windows than `f32` / `f16`.
        let mut constrained_hw = HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"Ryzen","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":12288,"ram_available_mb":920}"#,
        )
        .unwrap();
        constrained_hw.ram_available_measured = true;

        let cap = build_preflight_capacity_evidence(&pf, &constrained_hw);
        assert!(cap.geometry_fit_tokens > 0);
        assert_eq!(cap.server_allocated_tokens, 0);
        assert!(cap.lazy_kv_paging);
        assert_eq!(cap.prompt_exercised_tokens, 0);
        assert_eq!(cap.runtime_verified_tokens, 0);
        assert_eq!(cap.quality_validated_tokens, 0);
        assert_ne!(
            cap.quality_validated_tokens, cap.geometry_fit_tokens,
            "offline preflight must NEVER report quality_validated_tokens == geometry_fit_tokens"
        );
        assert_eq!(cap.highest_evidence_level, "geometry_fit");
        assert_ne!(cap.highest_evidence_level, "quality_validated");

        let m = cap.geometry_fit_by_kv_mode;
        assert!(
            m.f32 <= m.f16
                && m.f16 <= m.q8_0
                && m.q8_0 <= m.gsq
                && m.gsq <= m.q4_rot
                && m.q4_rot <= m.q4k2v
                && m.q4k2v <= m.turboquant
                && m.turboquant <= m.q2_rot,
            "expected monotonic planning ceilings across all 8 KV modes: {m:?}"
        );
        assert!(
            m.q2_rot > m.f32,
            "sub-byte q2_rot ceiling ({}) must strictly exceed f32 ({}) on constrained RAM",
            m.q2_rot,
            m.f32
        );
    }

    #[test]
    fn wave42_evaluate_kv_mode_promotion_enforces_retrieval_quality_and_speed_or_memory_gain() {
        let baseline_q8 = KvModeBenchmarkEvidence {
            kv_mode: "q8_0".to_string(),
            retrieval_pass_rate: 1.0,
            overall_quality_pass_rate: 0.9375,
            decode_tok_s: 48.0,
            kv_allocated_bytes: 36 * 1024 * 1024,
        };

        // 1. Quality-equal + memory reduction (`gsq`) -> promoted.
        let gsq_cand = KvModeBenchmarkEvidence {
            kv_mode: "gsq".to_string(),
            retrieval_pass_rate: 1.0,
            overall_quality_pass_rate: 0.9375,
            decode_tok_s: 47.5,
            kv_allocated_bytes: 10 * 1024 * 1024,
        };
        let d_gsq = evaluate_kv_mode_promotion(&gsq_cand, &baseline_q8);
        assert!(d_gsq.promoted, "{d_gsq:?}");
        assert!(d_gsq.memory_advantage);
        assert!(!d_gsq.speed_advantage);
        assert!(d_gsq.rejection_reasons.is_empty());

        // 2. Quality-better + decode speed gain (equal memory) -> promoted.
        let faster_cand = KvModeBenchmarkEvidence {
            kv_mode: "q4_rot".to_string(),
            retrieval_pass_rate: 1.0,
            overall_quality_pass_rate: 1.0,
            decode_tok_s: 55.0,
            kv_allocated_bytes: 36 * 1024 * 1024,
        };
        let d_fast = evaluate_kv_mode_promotion(&faster_cand, &baseline_q8);
        assert!(d_fast.promoted, "{d_fast:?}");
        assert!(d_fast.speed_advantage);
        assert!(!d_fast.memory_advantage);

        // 3. Retrieval regression -> rejected even if 2x faster and 10x smaller.
        let bad_retrieval = KvModeBenchmarkEvidence {
            kv_mode: "q2_rot".to_string(),
            retrieval_pass_rate: 0.75,
            overall_quality_pass_rate: 0.95,
            decode_tok_s: 96.0,
            kv_allocated_bytes: 4 * 1024 * 1024,
        };
        let d_bad_ret = evaluate_kv_mode_promotion(&bad_retrieval, &baseline_q8);
        assert!(!d_bad_ret.promoted);
        assert!(!d_bad_ret.retrieval_non_regressing);

        // 4. Overall quality regression -> rejected even with 100% retrieval & smaller KV.
        let bad_qual = KvModeBenchmarkEvidence {
            kv_mode: "turboquant".to_string(),
            retrieval_pass_rate: 1.0,
            overall_quality_pass_rate: 0.875,
            decode_tok_s: 60.0,
            kv_allocated_bytes: 6 * 1024 * 1024,
        };
        let d_bad_qual = evaluate_kv_mode_promotion(&bad_qual, &baseline_q8);
        assert!(!d_bad_qual.promoted);
        assert!(!d_bad_qual.quality_non_regressing);

        // 5. Equal quality, no speed gain, and no memory gain (or unmeasured 0-byte KV) -> rejected.
        let no_gain = KvModeBenchmarkEvidence {
            kv_mode: "f16".to_string(),
            retrieval_pass_rate: 1.0,
            overall_quality_pass_rate: 0.9375,
            decode_tok_s: 45.0,
            kv_allocated_bytes: 72 * 1024 * 1024,
        };
        let d_no_gain = evaluate_kv_mode_promotion(&no_gain, &baseline_q8);
        assert!(!d_no_gain.promoted);

        let zero_kv_unmeasured = KvModeBenchmarkEvidence {
            kv_mode: "turboquant".to_string(),
            retrieval_pass_rate: 1.0,
            overall_quality_pass_rate: 0.9375,
            decode_tok_s: 48.0,
            kv_allocated_bytes: 0,
        };
        let d_zero_kv = evaluate_kv_mode_promotion(&zero_kv_unmeasured, &baseline_q8);
        assert!(
            !d_zero_kv.promoted && !d_zero_kv.memory_advantage,
            "unallocated 0-byte KV must never claim a memory advantage: {d_zero_kv:?}"
        );

        // 6. Unmeasured 0 tok/s baseline MUST NEVER allow promotion (neither speed nor memory).
        let unmeasured_zero_baseline = KvModeBenchmarkEvidence {
            decode_tok_s: 0.0,
            ..baseline_q8.clone()
        };
        let d_unmeasured_speed =
            evaluate_kv_mode_promotion(&faster_cand, &unmeasured_zero_baseline);
        assert!(
            !d_unmeasured_speed.promoted && !d_unmeasured_speed.speed_advantage,
            "0 tok/s baseline must never promote via speed_advantage: {d_unmeasured_speed:?}"
        );
        assert!(d_unmeasured_speed
            .rejection_reasons
            .iter()
            .any(|r| r == "unmeasured_baseline_decode_tok_s"));
        let d_unmeasured_mem = evaluate_kv_mode_promotion(&gsq_cand, &unmeasured_zero_baseline);
        assert!(
            !d_unmeasured_mem.promoted,
            "0 tok/s baseline must never promote even with smaller KV bytes: {d_unmeasured_mem:?}"
        );
    }
}
