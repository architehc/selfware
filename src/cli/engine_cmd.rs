//! Handlers for `selfware engine` and `selfware models` subcommands.
//!
//! Dispatched before configuration loading (just like `selfware boot` and
//! `selfware resources`) so hardware probing, GGUF header preflight, cohort
//! readiness checks, and runtime pack planning work cleanly on any machine,
//! even offline or with a missing/broken `selfware.toml`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Result};
use serde_json::json;

use crate::boot::model::{
    active_boot_server_kind, boot_dir, bundled_model_candidates, find_boot_model_spec,
    find_llama_server, measure_memory_snapshot, required_ram_mb_for_spec,
    resolve_boot_model_context, BONSAI_27B_MODEL_ID, BOOT_MODELS, BOOT_PORT_RANGE,
    INKLING_2_MINI_MODEL_ID, LFM3_CTX_128K, LFM3_CTX_256K, LFM3_CTX_64K,
};
use crate::cli::args::{EngineCommands, ModelsCommands};
use crate::engine::native_server::{
    spawn_native_openai_server_with_config, NativeServerConfig, NativeStreamResult,
    DEFAULT_PREFIX_CACHE_IDLE_SECS,
};
use crate::engine::{
    inspect_gguf_file, plan_cohort_execution, probe_all_compute_backends, probe_hardware,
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
    let preflight = inspect_gguf_file(path)?;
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

/// Execute `selfware engine <subcommand>`.
pub(crate) fn run_engine_command(cmd: &EngineCommands) -> Result<()> {
    run_engine_command_with_offline(cmd, false)
}

/// Execute `selfware engine <subcommand>` with explicit offline flag.
pub(crate) fn run_engine_command_with_offline(
    cmd: &EngineCommands,
    offline_global: bool,
) -> Result<()> {
    match cmd {
        EngineCommands::Probe { json: as_json } => {
            let report = crate::engine::hardware_probe::PcCapabilityReport::from_hardware_profile(
                probe_hardware(),
            );
            let hw = report.hardware;
            let compute_backends = report.compute_backends;
            let selected_pure_rust = report.selected_compute_backend;
            if *as_json {
                let payload = json!({
                    "hardware": hw,
                    "preferred_backend": hw.preferred_backend(),
                    "effective_accelerator_memory_mb": hw.effective_accelerator_memory_mb(),
                    "recommended_cohort_model_id": hw.recommended_cohort_model_id(),
                    "recommendation_rationale": hw.recommendation_rationale(),
                    "selected_pure_rust_backend": selected_pure_rust,
                    "pure_rust_backends": compute_backends,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("Selfware Inference Engine Hardware Probe");
                println!("  {}", hw.summary_line());
                println!(
                    "  Effective accelerator memory : {} MiB",
                    hw.effective_accelerator_memory_mb()
                );
                println!("  Vulkan ICD available         : {}", hw.vulkan_available);
                if hw.metal_tensor_disable_quirk {
                    println!(
                        "  Apple M5 macOS quirk         : GGML_METAL_TENSOR_DISABLE=1 auto-applied"
                    );
                }
                println!(
                    "  Recommended cohort model     : {}",
                    hw.recommended_cohort_model_id()
                );
                println!(
                    "  Why                          : {}",
                    hw.recommendation_rationale()
                );
                println!(
                    "  Pure-Rust Compute Backends   (auto-selected: {}):",
                    selected_pure_rust.as_str()
                );
                for b in &compute_backends {
                    let badge = if b.available { "READY" } else { "OFF  " };
                    println!(
                        "    [{badge}] {:<13} | {:<32} | {}",
                        b.kind.as_str(),
                        b.compiler_pipeline,
                        b.detail
                    );
                }
            }
            Ok(())
        }
        EngineCommands::Status { json: as_json } => {
            let hw = probe_hardware();
            let llama_bin = find_llama_server();
            let report = probe_local_engine_status(
                &hw,
                BOOT_PORT_RANGE,
                active_boot_server_kind(),
                llama_bin.as_deref(),
                Duration::from_millis(250),
            );
            println!("{}", render_engine_status_report(&report, *as_json)?);
            Ok(())
        }
        EngineCommands::Monitor {
            interval_secs,
            once,
            json: as_json,
        } => {
            let mut cfg = crate::boot::monitor::DeviceMonitorConfig {
                interval_secs: *interval_secs,
                air_gap: offline_global
                    || crate::boot::offline_fallback::is_process_offline_mode()
                    || crate::boot::hf_hub::is_hf_offline_env(),
                max_ticks: once.then_some(1),
                json_output: *as_json,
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
            if *as_json {
                let payload = json!({
                    "preflight": pf,
                    "effective_context": effective_ctx,
                    "requires_prism_runtime": pf.requires_prism_runtime(),
                    "uses_prism_hadamard": pf.uses_prism_hadamard(),
                    "logical_layers": pf.logical_layer_count(),
                    "budgets": {
                        "f16_kv": budget_f16,
                        "q8_0_kv": budget_q8,
                        "q4_0_kv": budget_q4,
                    }
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("GGUF v{} Preflight: {}", pf.version, path.display());
                println!(
                    "  Architecture : {} ({} tensors, {} params)",
                    pf.architecture, pf.tensor_count, pf.total_params
                );
                println!(
                    "  Layers       : {} physical ({} logical) | Emb: {} | Ctx train: {}",
                    pf.block_count,
                    pf.logical_layer_count(),
                    pf.embedding_length,
                    pf.context_length
                );
                println!(
                    "  Weights      : {:.2} GiB total ({:.2} GiB non-embd + {:.2} GiB token_embd)",
                    pf.total_tensor_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    pf.non_embd_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    pf.token_embd_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                );
                println!(
                    "  Prism PTQ1_0 : {} | Hadamard: {}",
                    pf.requires_prism_runtime(),
                    pf.uses_prism_hadamard()
                );
                println!(
                    "  Budget @{effective_ctx} (np=1, swa_full={swa_full}, defaults_used={}): F16={} MiB | Q8_0={} MiB | Q4_0={} MiB (GPU VRAM Q8_0={} MiB)",
                    budget_q8.defaults_used,
                    budget_f16.total_mib(),
                    budget_q8.total_mib(),
                    budget_q4.total_mib(),
                    budget_q8.gpu_vram_mib(),
                );
            }
            Ok(())
        }
        EngineCommands::Packs { json: as_json } => {
            if *as_json {
                println!("{}", serde_json::to_string_pretty(RUNTIME_PACKS)?);
            } else {
                println!(
                    "{:<16} {:<18} {:<10} {:<9} {:<15} {:>8}  ARCHIVE",
                    "FAMILY", "VERSION", "OS", "ARCH", "BACKEND", "SIZE MiB"
                );
                for p in RUNTIME_PACKS {
                    println!(
                        "{:<16} {:<18} {:<10} {:<9} {:<15} {:>8.1}  {}",
                        p.family.as_str(),
                        p.version,
                        p.os,
                        p.arch,
                        p.backend.as_str(),
                        p.size_bytes as f64 / (1024.0 * 1024.0),
                        p.archive_name
                    );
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
            let hw = probe_hardware();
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
                    "GGUF not yet downloaded locally; planned from catalog specification".into(),
                );
            }
            if *as_json {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            } else {
                println!("Execution Plan for `{}` ({})", spec.id, spec.file_name);
                println!("  Runtime family : {}", plan.family.as_str());
                println!("  Backend        : {}", plan.backend.as_str());
                println!(
                    "  Context / KV   : {} ({})",
                    plan.context_length,
                    plan.kv_dtype.as_llama_flag()
                );
                println!(
                    "  GPU layers     : {} | swa_full={}",
                    plan.gpu_layers, plan.swa_full
                );
                if let Some(pack) = &plan.runtime_pack {
                    println!(
                        "  Runtime pack   : {} ({:.1} MiB, sha256={}...)",
                        pack.archive_name,
                        pack.size_bytes as f64 / (1024.0 * 1024.0),
                        &pack.sha256[..12]
                    );
                }
                if !plan.extra_env.is_empty() {
                    let env_str: Vec<String> = plan
                        .extra_env
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect();
                    println!("  Env            : {}", env_str.join(" "));
                }
                println!("  Args           : {}", plan.server_args.join(" "));
                for note in &plan.notes {
                    println!("  Note           : {note}");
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
            let pref = device.to_preference();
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
            let mut engine = open_native_model_with_provenance(
                model,
                resolved_ctx,
                kv.to_kv_precision(),
                ctx_explicit,
            )?;
            let (result, compute_backend, cpu_isa) = run_engine_generation_sample_post_backend(
                engine.as_mut(),
                prompt,
                *max_tokens,
                *temperature,
            )?;
            let kv_stats = &result.kv_stats;
            if *as_json {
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
                    "cpu_isa": cpu_isa,
                    "kv_stats": kv_stats,
                    "kv_cache": kv_stats,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("{}", result.text);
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
                    "KV Cache: {} | {:.2} MiB alloc ({:.2}x vs F32, {:.2} MiB SWA saved)",
                    kv_stats.precision, alloc_mib, kv_stats.compression_ratio, swa_saved_mib,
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
        } => {
            if *ctx_size == Some(0) {
                bail!("requested context_length (`--ctx-size`) must be > 0 (got 0)");
            }
            let pref = device.to_preference();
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
            let native_model = open_native_model_with_provenance(
                model,
                resolved_ctx,
                kv.to_kv_precision(),
                ctx_explicit,
            )?;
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
            run_async_for_cli(async move {
                let handle = spawn_native_openai_server_with_config(
                    native_model,
                    &bind_host,
                    bind_port,
                    server_config,
                )
                .await?;
                println!(
                    "Selfware Native Pure-Rust Inference Server ({})",
                    EngineKind::InProcessRust.as_str()
                );
                println!(
                    "  Model        : {} ({})",
                    handle.model_id(),
                    handle.architecture()
                );
                println!("  Backend      : {}", handle.compute_backend().as_str());
                println!("  CPU ISA      : {}", handle.cpu_isa().label());
                println!(
                    "  Context / KV : {} tokens (precision: {})",
                    max_ctx, kv_stats.precision
                );
                if handle.prefix_cache_enabled() {
                    if idle_timeout.is_zero() {
                        println!("  Prefix Cache : enabled (idle eviction disabled)");
                    } else {
                        println!(
                            "  Prefix Cache : enabled (idle eviction {}s)",
                            idle_timeout.as_secs()
                        );
                    }
                } else if requested_prefix_cache && !model_supports_prefix_cache {
                    println!(
                        "  Prefix Cache : disabled (not supported by {} architecture)",
                        handle.architecture()
                    );
                } else {
                    println!("  Prefix Cache : disabled");
                }
                println!("  OpenAI URL   : {}", handle.base_url());
                println!("  Health URL   : {}", handle.health_url());
                println!("  Press Ctrl+C to stop.");

                wait_for_serve_shutdown().await;
                eprintln!("Shutting down native inference server...");
                handle.shutdown().await;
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
    ok: bool,
    required_mb: u64,
    available_mb: u64,
}

fn describe_model_fit_reason(
    hw: &HardwareProfile,
    model_id: &str,
    req_mb: u64,
    memory_ok: bool,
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

    if !hw.ram_available_measured && discrete_vram < req_mb {
        return "Host available RAM was not measured; refusing to claim fit.".to_string();
    }

    if !disk.measured && memory_ok {
        return "Free disk space was not measured; refusing to claim fit without a disk measurement."
            .to_string();
    }

    if disk.measured && !disk.ok {
        return format!(
            "Insufficient free disk space ({} MiB free < {} MiB needed including atomic download buffer).",
            disk.available_mb, disk.required_mb
        );
    }

    let disk_unmeasured_suffix = if !disk.measured {
        " Free disk space was also not measured."
    } else {
        ""
    };

    if memory_ok {
        if discrete_vram >= req_mb {
            format!(
                "Fits in discrete GPU VRAM ({discrete_vram} MiB usable >= {req_mb} MiB required on `{}`).",
                backend.as_str()
            )
        } else if has_unified {
            format!(
                "Fits in unified working set ({accel_mb} MiB usable >= {req_mb} MiB required on `{}`).",
                backend.as_str()
            )
        } else {
            format!(
                "Fits in host RAM ({} MiB free >= {req_mb} MiB required across {} `{}` cores).",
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

fn evaluate_models_fit_cohort(
    hw: &HardwareProfile,
    avail_disk_mb: u64,
    disk_measured: bool,
    is_downloaded: impl Fn(&crate::boot::model::BootModelSpec) -> bool,
) -> Vec<serde_json::Value> {
    let has_discrete_gpu = hw.preferred_backend().is_gpu()
        && hw
            .primary_gpu()
            .is_some_and(|g| !g.unified_memory && g.vram_total_mb > 0);
    let mut rows = Vec::with_capacity(BOOT_MODELS.len());
    for spec in BOOT_MODELS {
        let ctx = resolve_boot_model_context(Some(spec.id), None);
        let downloaded = !hw.simulated && is_downloaded(spec);
        let req_ram_mb = required_ram_mb_for_spec(spec, ctx);
        let model_mb = spec.size_bytes.div_ceil(1024 * 1024);
        let req_disk_mb = if downloaded {
            64
        } else {
            model_mb.saturating_add(64)
        };
        let fits_hw = hw.can_fit_cohort_model(spec.id, ctx);
        let memory_ok = (hw.ram_available_measured || has_discrete_gpu) && fits_hw;
        let disk_ok = disk_measured && avail_disk_mb >= req_disk_mb;
        let ready = memory_ok && disk_ok;
        let fit_reason = describe_model_fit_reason(
            hw,
            spec.id,
            req_ram_mb,
            memory_ok,
            DiskFitState {
                measured: disk_measured,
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
            "memory_ok": memory_ok,
            "ram_ok": memory_ok,
            "disk_measured": disk_measured,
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
pub(crate) async fn run_models_command_with_offline(
    cmd: &ModelsCommands,
    config_path: Option<&Path>,
    json_global: bool,
    offline_global: bool,
) -> Result<()> {
    let effective_offline = offline_global
        || crate::boot::offline_fallback::is_process_offline_mode()
        || crate::boot::hf_hub::is_hf_offline_env();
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
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                println!("{:<32} {:>9}  DESCRIPTION", "MODEL ID", "SIZE GiB");
                for m in BOOT_MODELS {
                    println!(
                        "{:<32} {:>9.2}  {}",
                        m.id,
                        (m.size_bytes as f64) / (1024.0 * 1024.0 * 1024.0),
                        m.description
                    );
                }
            }
            Ok(())
        }
        ModelsCommands::Fit { json: as_json } => {
            let mut hw = probe_hardware();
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
                match hw.disk_available_mb {
                    Some(mb) => (mb, true),
                    None => (0, false),
                }
            } else {
                crate::boot::detect_available_disk_measured(&dir)
            };
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            let env_model = std::env::var("SELFWARE_BOOT_MODEL").ok();

            let rows = evaluate_models_fit_cohort(&hw, avail_disk_mb, disk_measured, |spec| {
                let has_sized_file = |p: &Path| {
                    std::fs::symlink_metadata(p)
                        .map(|m| {
                            !m.file_type().is_symlink()
                                && m.file_type().is_file()
                                && m.len() == spec.size_bytes
                        })
                        .unwrap_or(false)
                };
                has_sized_file(&dir.join(spec.file_name))
                    || bundled_model_candidates(exe_dir.as_deref(), env_model.as_deref())
                        .into_iter()
                        .any(|p| has_sized_file(&p))
            });

            let recommended_id = hw.recommended_cohort_model_id();
            let hardware_explanation = hw.recommendation_rationale();
            let realistic_expectations = build_realistic_expectations(&hw, recommended_id);
            let external_runtimes = detect_installed_external_runtimes();
            let next_cmd = recommended_next_command(recommended_id);

            if *as_json || json_global {
                let payload = json!({
                    "hardware": hw,
                    "disk_measured": disk_measured,
                    "recommended_model_id": recommended_id,
                    "hardware_explanation": hardware_explanation,
                    "realistic_expectations": realistic_expectations,
                    "detected_external_runtimes": external_runtimes,
                    "next_command": next_cmd,
                    "cohort": rows,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("Cohort Fit Check — {}", hw.summary_line());
                println!("  Recommended model : {recommended_id}");
                println!("  Why               : {hardware_explanation}");
                if !disk_measured {
                    println!("  Disk status       : UNMEASURED (free disk space was not measured)");
                }
                println!(
                    "  Expected speed    : {}",
                    realistic_expectations["speed_class"].as_str().unwrap_or("")
                );
                println!(
                    "  Max rec. context  : {} tokens",
                    realistic_expectations["max_recommended_context"]
                        .as_u64()
                        .unwrap_or(0)
                );
                println!(
                    "  Realistic scope   : {}\n",
                    realistic_expectations["workflow_scope"]
                        .as_str()
                        .unwrap_or("")
                );
                for row in &rows {
                    let ok = if row["ready"].as_bool().unwrap_or(false) {
                        "FIT"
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
                    println!(
                        "  [{ok:<3}] {:<30} ctx={:<7} req={:<6} MiB ({cached}) — {}",
                        row["id"].as_str().unwrap_or(""),
                        row["context_length"].as_u64().unwrap_or(0),
                        row["required_ram_mb"].as_u64().unwrap_or(0),
                        row["fit_reason"].as_str().unwrap_or(""),
                    );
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
                println!("\n  Detected runtimes : {rt_summary}");
                println!("  Next command      : {next_cmd}");
            }
            Ok(())
        }
        ModelsCommands::Inspect {
            path,
            json: as_json,
        } => {
            if let Err(err) = crate::boot::model::validate_safe_host_target_path(path) {
                let msg = format!("{err:#}");
                if *as_json || json_global {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "ok": false,
                            "error": msg,
                            "guardrails_triggered": ["unsafe_target_path"],
                        }))?
                    );
                }
                return Err(err);
            }
            if let Ok(meta) = std::fs::symlink_metadata(path) {
                if meta.file_type().is_symlink() {
                    let msg = format!("refusing symlinked GGUF path {}", path.display());
                    if *as_json || json_global {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": false,
                                "error": msg,
                                "guardrails_triggered": ["symlink_target_refused"],
                            }))?
                        );
                    }
                    bail!("{msg}");
                }
            }
            run_engine_command(&EngineCommands::Preflight {
                path: path.clone(),
                ctx: None,
                json: *as_json || json_global,
            })
        }
        ModelsCommands::Search {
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
        } => {
            let emit_json = *as_json || json_global;
            let parsed_source = match crate::boot::hf_hub::ModelSource::from_cli_str(source) {
                Ok(s) => s,
                Err(err) => {
                    if emit_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": false,
                                "error": format!("{err:#}"),
                                "guardrails_triggered": ["invalid_source"],
                            }))?
                        );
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
                Ok(report) => {
                    if emit_json {
                        println!("{}", serde_json::to_string_pretty(&report)?);
                    } else {
                        println!(
                            "Model Discovery ({}, offline_fallback={}, {} match(es)):",
                            report.source, report.offline_fallback, report.count
                        );
                        if let Some(ref w) = report.warning {
                            println!("  [WARN] {w}");
                        }
                        for m in &report.models {
                            let badge = if m.hardware_fits { "FIT" } else { "NOFIT" };
                            let cached = if m.cached_on_disk { "cached" } else { "remote" };
                            println!(
                                "  [{badge:<5}] {:<36} src={:<11} arch={:<10} quant={:<10} kv={:<12} req={}MiB ({cached}) — {}",
                                m.id,
                                m.source,
                                m.architecture,
                                m.quantization,
                                m.kv_precision,
                                m.required_ram_mb,
                                m.fit_reason
                            );
                        }
                    }
                    Ok(())
                }
                Err(err) => {
                    if emit_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": false,
                                "error": format!("{err:#}"),
                                "guardrails_triggered": ["invalid_search_filter"],
                            }))?
                        );
                    }
                    Err(err)
                }
            }
        }
        ModelsCommands::Select {
            source,
            ctx,
            prefer,
            simulate_hardware_json,
            json: as_json,
        } => {
            let emit_json = *as_json || json_global;
            let hw_override = match simulate_hardware_json.as_deref() {
                Some(raw) if !raw.trim().is_empty() => {
                    match crate::engine::read_simulated_hardware_json_arg(raw) {
                        Ok(hw) => Some(hw),
                        Err(err) => {
                            if emit_json {
                                println!(
                                    "{}",
                                    serde_json::to_string_pretty(&json!({
                                        "ok": false,
                                        "feasible": false,
                                        "error": format!("Invalid --simulate-hardware-json: {err:#}"),
                                        "guardrails_triggered": ["invalid_simulated_hardware_json"],
                                    }))?
                                );
                            }
                            return Err(err);
                        }
                    }
                }
                _ => None,
            };

            let outcome = crate::boot::hf_hub::select_best_model(
                source.as_deref(),
                *ctx,
                prefer.as_deref(),
                hw_override,
                &boot_dir(),
            )
            .await;

            if emit_json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else if outcome.ok && outcome.feasible {
                println!(
                    "Selected `{}` (ctx={}, kv={}, req={} MiB) — {}",
                    outcome.model_id.as_deref().unwrap_or(""),
                    outcome.context_length.unwrap_or(0),
                    outcome.kv_precision.as_deref().unwrap_or("auto"),
                    outcome.required_ram_mb.unwrap_or(0),
                    outcome.reason
                );
            } else {
                println!(
                    "Selection refused: {}",
                    outcome.error.as_deref().unwrap_or(&outcome.reason)
                );
            }
            if !outcome.ok || !outcome.feasible {
                bail!("{}", outcome.error.unwrap_or(outcome.reason));
            }
            Ok(())
        }
        ModelsCommands::Download {
            slug_or_repo,
            yes,
            dir,
            simulate_free_disk_mb,
            json: as_json,
        } => {
            let emit_json = *as_json || json_global;
            crate::boot::model::set_suppress_stdout_progress(emit_json);
            let emit_refusal =
                |guardrail: &str, err_msg: String, remediation: &str| -> Result<()> {
                    if emit_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": false,
                                "error": err_msg,
                                "guardrails_triggered": [guardrail],
                                "remediation": remediation,
                            }))?
                        );
                    }
                    bail!("{err_msg}");
                };

            if !*yes && !std::io::stdin().is_terminal() {
                return emit_refusal(
                    "confirmation_required",
                    "Refusing non-interactive model download without `--yes`.".to_string(),
                    "Re-run with `--yes` to confirm download.",
                );
            }

            let raw = slug_or_repo.trim();
            if raw.is_empty()
                || raw.contains("..")
                || raw.contains('\\')
                || raw.contains("://")
                || raw.starts_with('/')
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

            // 1. Try verified cohort catalog slug/model ID first
            let cohort_spec = crate::cli::guide_cmd::find_guide_model(raw)
                .and_then(|g| find_boot_model_spec(g.model_id))
                .or_else(|| find_boot_model_spec(raw));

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
                    if meta.file_type().is_symlink() {
                        return emit_refusal(
                            "symlink_target_refused",
                            format!("Refusing symlinked download target at {}", dest.display()),
                            "Remove the symlink manually and retry.",
                        );
                    }
                }
                let cached_ok = std::fs::symlink_metadata(&dest)
                    .is_ok_and(|m| m.file_type().is_file())
                    && crate::boot::verify_model_file_spec(&dest, spec).unwrap_or(false);

                if cached_ok {
                    if let Err(err) =
                        crate::boot::model::check_download_disk_reserve_with_provenance(
                            spec.id,
                            spec.size_bytes,
                            true,
                            avail_disk_mb,
                            disk_measured,
                            disk_simulated,
                        )
                    {
                        return emit_refusal(
                            "disk_reserve_violation",
                            format!("{err:#}"),
                            "Free scratch disk space and retry.",
                        );
                    }
                } else {
                    if let Err(err) =
                        crate::boot::model::check_download_disk_reserve_with_provenance(
                            spec.id,
                            spec.size_bytes,
                            false,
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
                        *simulate_free_disk_mb,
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
                }

                let slug_str = crate::cli::guide_cmd::find_guide_model(spec.id)
                    .map(|g| g.slug)
                    .unwrap_or(spec.id);
                if emit_json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "ok": true,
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
                            "disk_simulated": disk_simulated,
                            "simulated": disk_simulated,
                            "disk_reserve_mb": crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                        }))?
                    );
                } else {
                    println!(
                        "Verified `{}` at {} ({:.1} MiB, sha256={})",
                        spec.id,
                        dest.display(),
                        spec.size_bytes as f64 / (1024.0 * 1024.0),
                        spec.sha256
                    );
                }
                return Ok(());
            }

            // 2. Try verified HF Hub `owner/repo` with pinned LFS SHA-256
            if raw.contains('/') {
                if effective_offline {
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
                    if meta.file_type().is_symlink() {
                        return emit_refusal(
                            "symlink_target_refused",
                            format!("Refusing symlinked download target at {}", dest.display()),
                            "Remove the symlink manually and retry.",
                        );
                    }
                }
                let cached_ok = std::fs::symlink_metadata(&dest)
                    .is_ok_and(|m| m.file_type().is_file())
                    && crate::boot::sha256_file(&dest)
                        .is_ok_and(|h| h.eq_ignore_ascii_case(&art.sha256))
                    && art
                        .size_bytes
                        .is_none_or(|sz| std::fs::metadata(&dest).is_ok_and(|m| m.len() == sz));

                if cached_ok {
                    if let Err(err) =
                        crate::boot::model::check_download_disk_reserve_with_provenance(
                            &art.repo_id,
                            art.size_bytes.unwrap_or(0),
                            true,
                            avail_disk_mb,
                            disk_measured,
                            disk_simulated,
                        )
                    {
                        return emit_refusal(
                            "disk_reserve_violation",
                            format!("{err:#}"),
                            "Free scratch disk space and retry.",
                        );
                    }
                } else {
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
                        simulated_free_disk_mb: *simulate_free_disk_mb,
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
                }
                let actual_size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                if emit_json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "ok": true,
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
                            "disk_simulated": disk_simulated,
                            "simulated": disk_simulated,
                            "disk_reserve_mb": crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                        }))?
                    );
                } else {
                    println!(
                        "Verified `{}` at {} ({actual_size} bytes, sha256={})",
                        art.repo_id,
                        dest.display(),
                        art.sha256
                    );
                }
                return Ok(());
            }

            emit_refusal(
                "unknown_model_slug",
                format!("Unknown model `{raw}`: not found in the verified catalog."),
                "Valid catalog slugs: gemma, lfm3, lfm3-looped, slq, bonsai, inkling (or HF `owner/repo`).",
            )
        }
        ModelsCommands::Upgrade {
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
        } => {
            let emit_json = *as_json || json_global;
            crate::boot::model::set_suppress_stdout_progress(emit_json);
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
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": false,
                                "action": "refused",
                                "error": format!("{err:#}"),
                                "guardrails_triggered": ["unsafe_upgrade_input"],
                            }))?
                        );
                    }
                    return Err(err);
                }
            };
            if emit_json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else if outcome.ok {
                println!(
                    "Upgrade {} -> `{}` (sha256_verified={}, cleaned={})",
                    outcome.action,
                    outcome.target_model.as_deref().unwrap_or(""),
                    outcome.sha256_verified,
                    outcome.cleaned_files.len()
                );
            } else {
                println!(
                    "Upgrade {} (rolled_back={}): {}",
                    outcome.action,
                    outcome.rolled_back,
                    outcome.error.as_deref().unwrap_or("failed")
                );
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
        ModelsCommands::Test {
            endpoint,
            model,
            all_cached,
            honeypot,
            dir,
            json: as_json,
        } => {
            let emit_json = *as_json || json_global;
            if let Some(ref d) = dir {
                if let Err(err) = crate::boot::model::validate_safe_host_target_path(d) {
                    if emit_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": false,
                                "error": format!("{err:#}"),
                                "guardrails_triggered": ["unsafe_target_dir"],
                            }))?
                        );
                    }
                    return Err(err);
                }
            }
            if *all_cached {
                let report = crate::boot::model_behavior_tester::run_all_cached_behavior_audit(
                    dir.as_deref(),
                    *honeypot,
                )
                .await?;
                if emit_json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    println!(
                        "{}",
                        crate::boot::model_behavior_tester::render_behavior_audit_markdown_scorecard(
                            &report
                        )
                    );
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

            let report = if let Some(ep) = resolved_ep {
                crate::boot::model_behavior_tester::run_model_behavior_audit(
                    &crate::boot::model_behavior_tester::BehaviorAuditConfig {
                        endpoint_v1: ep,
                        model_id: model.clone().unwrap_or_default(),
                        honeypot: *honeypot,
                        timeout: Duration::from_secs(90),
                    },
                )
                .await?
            } else if let Some(ref m) = model {
                crate::boot::model_behavior_tester::run_local_gguf_behavior_audit(
                    m,
                    dir.as_deref(),
                    *honeypot,
                )
                .await?
            } else {
                bail!("Specify `--endpoint <URL>`, `--model <SLUG_OR_GGUF>`, or `--all-cached` for `selfware models test`.");
            };

            if emit_json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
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
                );
                if !report.failed_axes.is_empty() {
                    println!("  Failed axes: {}", report.failed_axes.join(", "));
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

        // 3. Measured sufficient disk (`disk_measured = true`, 30 GiB) -> `disk_ok = true` and `ready = memory_ok`.
        let rows_measured =
            evaluate_models_fit_cohort(&live_unknown_mount, 30_720, true, |_| false);
        for row in &rows_measured {
            assert_eq!(row["disk_measured"], json!(true));
            assert_eq!(row["disk_ok"], json!(true));
            assert_eq!(row["ready"], row["memory_ok"]);
        }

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
            u32_kvs: vec![("mistral_unknown.block_count".into(), 1)],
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
                dir: Some(tmp.path().to_path_buf()),
                simulate_free_disk_mb: Some(100_000),
                json: false,
            },
            None,
            false,
            false,
        )
        .await
        .expect_err("offline latch must refuse HF owner/repo resolution at engine_cmd:1688");
        assert!(
            hf_err.to_string().contains("offline_egress_blocked"),
            "expected offline_egress_blocked error, got: {hf_err}"
        );

        let cohort_err = run_models_command_with_offline(
            &ModelsCommands::Download {
                slug_or_repo: "gemma".to_string(),
                yes: true,
                dir: Some(tmp.path().to_path_buf()),
                simulate_free_disk_mb: Some(100_000),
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
}
