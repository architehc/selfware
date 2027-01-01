//! Selfware Workshop - Your Personal AI Companion
//!
//! Software you own. Software that knows you. Software that lasts.

pub(crate) mod access_cmd;
pub(crate) mod args;
mod bench_cmd;
pub(crate) mod engine_cmd;
pub(crate) mod guide_cmd;
pub(crate) mod headless;
#[cfg(feature = "self-improvement")]
mod improve_cmd;
pub(crate) mod init_wizard;
pub(crate) mod mobile_cmd;
pub mod orchestrate_cmd;
pub(crate) mod schedule_cmd;
pub mod subagent_cmd;
mod subcommands;
mod task_cmd;
pub(crate) mod tools_cmd;
pub(crate) mod tour_cmd;
mod workflow_cmd;

#[allow(unused_imports)]
pub(crate) use bench_cmd::*;
#[cfg(feature = "self-improvement")]
#[allow(unused_imports)]
pub(crate) use improve_cmd::*;
pub use subcommands::parse_task_file;
#[allow(unused_imports)]
pub(crate) use subcommands::*;
#[allow(unused_imports)]
pub(crate) use workflow_cmd::*;

#[cfg(feature = "tui")]
use std::sync::mpsc;

use anyhow::Result;
use clap::Parser;
use colored::Colorize;
use std::path::Path;
use tracing::warn;

// Use library exports instead of redeclaring modules
// This avoids duplicate compilation and maintains consistency
use crate::agent::Agent;
use crate::checkpoint;
use crate::cli::args::HeadlessOutputFormat;
pub use crate::config::{
    requires_explicit_unattended_provider_decision,
    requires_explicit_unattended_provider_decision_with_boot_env,
};
use crate::config::{Config, ExecutionMode};
use crate::multiagent;
use crate::output;
use crate::telemetry::init_tracing;
use crate::ui;
use crate::ui::components::{
    render_header, render_task_complete, render_task_start, WorkshopContext,
};
use crate::ui::style::{Glyphs, SelfwareStyle};
use crate::ui::theme::{self, ThemeId};

use args::*;

const JOURNAL_DESC_MAX_CHARS: usize = 50;
const COMMIT_HASH_PREFIX_CHARS: usize = 8;
const MAX_JOURNAL_ERRORS_DISPLAY: usize = 3;

/// Resolve the config file path relative to the original working directory.
///
/// When `-C <dir>` is used, the process changes its cwd *after* this function
/// runs.  That way an explicit `--config my.toml` or the implicit
/// `selfware.toml` default are always resolved against the directory the user
/// was in when they invoked the command.
///
/// Precedence (highest to lowest):
/// 1. Explicit `--config` path → expand `~`, then absolutify against `original_cwd`.
/// 2. `SELFWARE_CONFIG` env var → use as-is (must be absolute or resolvable).
///    This MUST be honoured before falling back to scanning original cwd —
///    otherwise `-C /workdir` combined with `SELFWARE_CONFIG=/abs/path.toml`
///    silently loads `./selfware.toml` from the original cwd instead of the
///    explicitly requested env-var path.
/// 3. No `--config` but `-C` is active → check `original_cwd/selfware.toml`.
///    If it exists, return its absolute path.  Otherwise return `None` so that
///    `Config::load` does its normal search (in the new cwd + home dir).
/// 4. Neither flag → return `None` (normal search).
fn resolve_config_path(
    config_flag: Option<&str>,
    has_workdir: bool,
    original_cwd: Option<&std::path::Path>,
) -> Option<String> {
    if let Some(p) = config_flag {
        // Expand ~ to home directory
        let expanded = if let Some(rest) = p.strip_prefix("~/") {
            match dirs::home_dir() {
                Some(home) => home.join(rest).to_string_lossy().to_string(),
                None => {
                    warn!(
                        "Could not resolve home directory for config path '{}'; using raw value",
                        p
                    );
                    p.to_string()
                }
            }
        } else {
            p.to_string()
        };

        // Make relative paths absolute against the original cwd
        return Some(if std::path::Path::new(&expanded).is_absolute() {
            expanded
        } else if let Some(cwd) = original_cwd {
            cwd.join(&expanded).to_string_lossy().to_string()
        } else {
            warn!(
                "Could not resolve current directory for config path '{}'; using raw value",
                expanded
            );
            expanded
        });
    }

    // SELFWARE_CONFIG must take precedence over scanning original_cwd.
    // Returning `None` here lets `Config::load` consult the env var on its
    // own; if we returned an absolute path from `original_cwd/selfware.toml`
    // here, it would override SELFWARE_CONFIG inside the loader.
    if std::env::var_os("SELFWARE_CONFIG").is_some() {
        return None;
    }

    if has_workdir {
        // No explicit --config and no SELFWARE_CONFIG, but -C is being used:
        // check for selfware.toml in the ORIGINAL directory first.  If found,
        // pass its absolute path so Config::load doesn't accidentally pick up
        // a different file in the -C target directory.
        if let Some(cwd) = original_cwd {
            let candidate = cwd.join("selfware.toml");
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().to_string());
            }
        }
    }

    None
}

/// Decide whether `selfware init --config <path>` should bootstrap from
/// `Config::default()` because `<path>` does not exist yet on disk (while its
/// parent directory exists or can be created and `<path>` itself is not a
/// directory or symlink/broken symlink).
///
/// If `<path>` ALREADY exists as a regular file, returns `Ok(false)` so
/// `Config::load_async_explicit_cli_path` loads and validates it (failing
/// closed on malformed TOML).
pub(crate) fn can_bootstrap_missing_init_config_path(
    cli: &Cli,
    resolved_path: &str,
) -> anyhow::Result<bool> {
    if !matches!(cli.command, Some(Commands::Init(_))) || cli.validate_config {
        return Ok(false);
    }
    let target = std::path::Path::new(resolved_path);
    match std::fs::symlink_metadata(target) {
        Ok(meta) => {
            if crate::boot::model::metadata_is_symlink_or_reparse(&meta) {
                return Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
                    format!(
                        "Refusing symlinked `--config` target '{}' for `selfware init`.",
                        target.display()
                    ),
                )));
            }
            if !meta.file_type().is_file() {
                return Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
                    format!(
                        "Refusing non-regular `--config` target '{}' (is a directory or special file) for `selfware init`.",
                        target.display()
                    ),
                )));
            }
            Ok(false)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            crate::boot::model::validate_safe_host_target_path(target).map_err(|err| {
                anyhow::Error::new(crate::errors::SelfwareError::Config(format!("{err:#}")))
            })?;
            for ancestor in target.ancestors().skip(1) {
                if ancestor.as_os_str().is_empty() {
                    break;
                }
                match std::fs::symlink_metadata(ancestor) {
                    Ok(anc_meta) => {
                        if !anc_meta.file_type().is_dir() {
                            return Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
                                format!(
                                    "Cannot create config '{}' because ancestor '{}' is not a directory.",
                                    target.display(),
                                    ancestor.display()
                                ),
                            )));
                        }
                        break;
                    }
                    Err(ae) if ae.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(ae) => {
                        return Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
                            format!(
                                "Cannot inspect parent directory '{}' for '{}': {}",
                                ancestor.display(),
                                target.display(),
                                ae
                            ),
                        )));
                    }
                }
            }
            Ok(true)
        }
        Err(e) => Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
            format!("Cannot inspect config path '{}': {}", target.display(), e),
        ))),
    }
}

/// Load the config for `run()`, recording operator-explicit provenance when
/// the path came from an explicit `--config`/`-c` flag.
///
/// The untrusted-repo endpoint gate (`config::loader`) exempts config FILEs
/// the operator chose explicitly — `SELFWARE_CONFIG` and an explicit
/// `--config` path — from the checkout-local refusal: the operator pointed at
/// that file by name, so it is not repository content smuggled past them. The
/// default-name `selfware.toml` (auto-discovery, or the `-C` original-cwd
/// probe) carries NO explicit provenance and stays untrusted. See
/// `Config::load_async_explicit_cli_path` / `Config::load_async`.
async fn load_async_config_with_provenance(
    cli: &Cli,
    config_path: &Option<String>,
) -> anyhow::Result<Config> {
    if cli.config.is_some() {
        let path = config_path
            .as_deref()
            .expect("an explicit --config path is always resolved to a concrete path");
        if can_bootstrap_missing_init_config_path(cli, path)? {
            return Ok(Config::default());
        }
        crate::config::Config::load_async_explicit_cli_path(path).await
    } else {
        crate::config::Config::load_async_with_cli_endpoint(
            config_path.as_deref(),
            cli.endpoint.as_deref(),
        )
        .await
    }
}

/// Decide whether auto-calibration should be skipped for the current CLI
/// invocation.
///
/// Retarget a config (typically bare defaults or StubHarness fallback) onto
/// the bundled `boot-assistant` profile while preserving any user-explicit
/// fields and synchronizing `models["default"]`.
pub(crate) fn retarget_config_to_boot_assistant(config: &mut Config, endpoint: String) {
    config.endpoint = endpoint;
    config.apply_cli_model_override(crate::boot::model::SHIPPED_BOOT_MODEL_ID.to_string());
    if !crate::config::unpack::provenance_is_user_set(config, "context_length") {
        config.context_length = crate::boot::model::FUNCTIONGEMMA_CTX_32K;
    }
    config.sync_default_model_profile();
}

/// Render the initial workshop header box, labeling `--offline` startups honestly as
/// `[>] Offline / LocalLoopback` instead of `[>] Remote`.
pub(crate) fn render_workshop_header_with_offline(
    ctx: &WorkshopContext,
    offline_mode: bool,
) -> String {
    if !offline_mode {
        return render_header(ctx);
    }
    let hosting = format!("{} Offline / LocalLoopback", Glyphs::compass()).garden_healthy();
    let mode_str = match ctx.execution_mode {
        ExecutionMode::Normal => format!("[{}]", "normal".muted()),
        ExecutionMode::AutoEdit => format!("[{}]", "auto-edit".garden_healthy()),
        ExecutionMode::Yolo => format!("[{}]", "YOLO".garden_wilting()),
        ExecutionMode::Daemon => format!("[{}]", "DAEMON".tool_name()),
    };
    let rows = vec![
        format!("SELFWARE WORKSHOP {}", mode_str),
        format!(
            "{} Tending: {}",
            Glyphs::sprout(),
            ctx.project_name.as_str().emphasis()
        ),
        format!(
            "{} · {} tasks completed",
            hosting,
            ctx.tasks_completed.to_string().garden_healthy()
        ),
    ];
    let border = if colored::control::SHOULD_COLORIZE.should_colorize() {
        "\x1b[2m"
    } else {
        ""
    };
    let reset = if border.is_empty() { "" } else { "\x1b[0m" };
    format!(
        "\n{}\n",
        crate::ui::components::frame_box("", &rows, 63, border, reset).join("\n")
    )
}

pub(crate) fn render_workshop_header(ctx: &WorkshopContext) -> String {
    render_workshop_header_with_offline(
        ctx,
        crate::boot::offline_fallback::is_process_offline_mode(),
    )
}

/// Apply safe offline execution defaults (`native_function_calling = true`, clamped `max_tokens`,
/// and thinking disabled for non-thinking local models like FunctionGemma 270M and non-looped
/// `LFM3-1.7B`) when running `--offline` against a local loopback endpoint, while honoring
/// explicit user overrides.
pub(crate) fn apply_offline_local_model_runtime_guards(config: &mut Config) {
    let m = config.model.trim().to_ascii_lowercase();
    let is_functiongemma = m.contains("functiongemma") || m == "boot-assistant";
    let is_non_looped_lfm3 = m.contains("lfm3")
        && !m.contains("looped")
        && !m.contains("latent")
        && !m.contains("omni-2b");
    if !is_functiongemma && !is_non_looped_lfm3 {
        return;
    }
    let arch = if is_functiongemma { "gemma3" } else { "lfm3" };
    if !crate::config::unpack::provenance_is_user_set(config, "agent.native_function_calling") {
        config.agent.native_function_calling = true;
    }
    if !crate::config::unpack::provenance_is_user_set(config, "max_tokens")
        || config.max_tokens >= config.context_length
    {
        config.max_tokens = crate::boot::offline_fallback::clamp_offline_model_max_tokens(
            &config.model,
            arch,
            config.context_length,
            config.max_tokens,
        );
    }
    let user_pinned_thinking =
        crate::config::unpack::provenance_is_user_set(config, "extra_body.enable_thinking")
            || crate::config::unpack::provenance_is_user_set(
                config,
                "extra_body.chat_template_kwargs",
            );
    if !user_pinned_thinking {
        let model_id = config.model.clone();
        crate::boot::offline_fallback::sanitize_offline_model_thinking_and_workloads(
            config, &model_id, arch,
        );
    }
    config.sync_default_model_profile();
    if config.agent.native_function_calling {
        if let Some(def) = config.models.get_mut("default") {
            if def.native_function_calling.is_none() {
                def.native_function_calling = Some(true);
            }
        }
    }
}

/// When `--offline` is active and `config.endpoint` came from a config file pointing at
/// Selfware's local boot server port (`127.0.0.1:8787`), verify that port `8787` is actually
/// serving a live neural model (`!is_stub`). If port `8787` is unreachable or running a stale
/// non-neural `EngineKind::StubHarness` and a cached offline GGUF exists, reset `endpoint` to
/// [`crate::config::ConfigSource::Default`] so `Agent::new` immediately boots the in-process
/// `NativeServer` (`OfflineFallbackController`) instead of hitting `StubHarness` or dead `8787`.
pub(crate) async fn ensure_offline_boot_endpoint_not_stale_or_stub(config: &mut Config) {
    let explicit_cli_or_env_endpoint = matches!(
        config.source_of("endpoint"),
        crate::config::ConfigSource::CliArg(_) | crate::config::ConfigSource::EnvVar(_)
    );
    if explicit_cli_or_env_endpoint
        || !crate::boot::model::is_boot_server_endpoint(&config.endpoint)
    {
        return;
    }
    let live_neural = crate::boot::endpoint_scout::probe_openai_endpoint_observed(
        &config.endpoint,
        "Offline Boot Server Check",
        config.api_key.as_ref().map(|k| k.expose()),
        None,
        None,
        None,
        std::time::Duration::from_millis(800),
        None,
    )
    .await;
    match live_neural {
        Some(scouted) => {
            let explicit_cli_or_env_model = matches!(
                config.source_of("model"),
                crate::config::ConfigSource::CliArg(_) | crate::config::ConfigSource::EnvVar(_)
            );
            if !explicit_cli_or_env_model {
                config.model = scouted.model;
                config.sync_default_model_profile();
            }
        }
        None => {
            if crate::boot::offline_fallback::has_cached_offline_gguf_for_host() {
                config.endpoint = crate::config::default_endpoint();
                config
                    .sources
                    .set("endpoint", crate::config::ConfigSource::Default);
                config.sync_default_model_profile();
            }
        }
    }
}

/// Format an `anyhow::Error` chain compactly without misleading `-m auto-edit` / `-m yolo`
/// tool-confirmation copy when the underlying confirmation gate is `provider_selection`.
pub(crate) fn format_cli_error_chain_compact(e: &anyhow::Error) -> String {
    if crate::errors::confirmation_required_tool(e).as_deref() == Some("provider_selection") {
        format!(
            "{e}: explicit provider confirmation required (`provider_selection`) in non-interactive/unattended mode (`-m yolo` and `-m auto-edit` do not bypass provider selection; pass `--offline`, `--endpoint <url>`, `--config <path>`, or run `selfware init`)"
        )
    } else {
        format!("{e:#}")
    }
}

/// Format an `anyhow::Error` debug/Caused-by chain without misleading `-m auto-edit` / `-m yolo`
/// tool-confirmation copy when the underlying confirmation gate is `provider_selection`.
pub(crate) fn format_cli_error_chain_debug(e: &anyhow::Error) -> String {
    if crate::errors::confirmation_required_tool(e).as_deref() == Some("provider_selection") {
        format!(
            "{e}\n\nCaused by:\n    Explicit provider confirmation required (`provider_selection`) in non-interactive/unattended mode (`-m yolo` and `-m auto-edit` do not bypass provider selection; pass `--offline`, `--endpoint <url>`, `--config <path>`, or run `selfware init`)."
        )
    } else {
        format!("{e:?}")
    }
}

/// Format deterministic, ASCII-safe, `NO_COLOR`-safe offline setup & diagnostic help (`P0.1`).
///
/// Never references or invokes `EngineKind::StubHarness`.
pub fn format_deterministic_offline_setup_help(config: &Config) -> String {
    let boot_cache = crate::boot::model::boot_dir();
    format!(
        "Selfware Local / Offline Setup Help (no non-neural stub backend started):\n\
         - Active config target: endpoint={} | model={}\n\
         - Local GGUF cache directory: {}\n\
         - Next-step commands:\n\
           1. selfware guide --models   (inspect hardware-ranked local GGUF models & 4,096 MiB disk reserve)\n\
           2. selfware boot             (verified recipe-card setup wizard for local or hosted backends)\n\
           3. selfware doctor           (diagnose local server health, ports, and disk/RAM readiness)\n\
           4. selfware tour             (run the interactive local workshop walkthrough)",
        crate::config::redact_endpoint(&config.endpoint),
        config.model,
        boot_cache.display()
    )
}

/// Fail-closed local-backend startup error builder (`P0.1`):
/// Preserves `config`'s local endpoint/model intent without EVER reverting to
/// [`crate::config::default_endpoint`] (`https://llm.selfware.design/v1`) or starting `StubHarness`.
pub fn resolve_failed_local_startup(config: &Config, err: &anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(
        "Local backend startup failed for `{}` (`{}`): {err:#}\n\
         Refusing to fall back silently to hosted cloud endpoint `{}`.\n\n{}",
        crate::config::redact_endpoint(&config.endpoint),
        config.model,
        crate::config::default_endpoint(),
        format_deterministic_offline_setup_help(config)
    )
}

/// User's explicit 5-option informed first-run provisioning decision (`P0.1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisioningChoice {
    /// `[1] Use existing local server` (`127.0.0.1:11434`, `8000`, `8080`, `8787`, or custom local URL).
    UseExistingLocalServer {
        endpoint: String,
        model: String,
        context_length: usize,
        save_config: bool,
    },
    /// `[2] Prepare local model` (verify/download into `boot_dir()`, enforce 4,096 MiB reserve, start neural engine).
    PrepareLocalModel { model_id: String },
    /// `[3] Import/cache only` (stage/import & SHA-256-verify weights in `boot_dir()`; 0 servers, 0 prompts, exit `Ok(())`).
    ImportOrCacheOnly {
        model_id: String,
        local_gguf_source: Option<std::path::PathBuf>,
    },
    /// `[4] Use hosted endpoint` (`https://llm.selfware.design/v1` or `https://openrouter.ai/api/v1`).
    UseHostedEndpoint { endpoint: String, model: String },
    /// `[5] Cancel` (0 downloads, 0 config writes, 0 server spawns; print deterministic offline help & exit `Ok(())`).
    Cancel,
}

/// Outcome after executing a [`ProvisioningChoice`] (`P0.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisioningExecutionOutcome {
    /// Session configuration is ready; continue launching the interactive session.
    ContinueSession { boot_server_started: bool },
    /// User chose `[3] Import/cache only` or `[5] Cancel`; exit `Ok(())` cleanly.
    ExitCleanly,
}

/// Pre-probed measured host, cache, loopback-server, and credential context presented up front
/// by [`prompt_informed_provisioning_choice_io`] before taking any provisioning action (`P0.1`).
#[derive(Debug, Clone)]
pub struct ProvisioningPromptContext {
    pub boot_cache_dir: std::path::PathBuf,
    pub local_servers: Vec<crate::config::DiscoveredEndpoint>,
    pub recommended_spec: &'static crate::boot::model::BootModelSpec,
    pub model_cached_verified: bool,
    pub readiness: crate::boot::model::ModelResourceReadiness,
    pub vram_summary: String,
    pub projected_fit: bool,
    pub authorized_fit: bool,
    pub credential_status: String,
}

impl ProvisioningPromptContext {
    /// Probe loopback servers (`127.0.0.1:11434`, `8000`, `8080`, `8787`, rejecting `StubHarness`),
    /// local GGUF cache SHA-256 verification, measured RAM/VRAM + 4,096 MiB disk reserve, and
    /// API key presence without downloading weights, spawning servers, or writing config files.
    pub async fn probe_live(config: &Config) -> Self {
        let boot_cache_dir = crate::boot::model::boot_dir();
        let local_servers = crate::config::unpack::probe_existing_local_loopback_servers().await;
        let hw = crate::engine::probe_hardware();
        let vram_summary = match hw.primary_gpu() {
            Some(g) if g.unified_memory => {
                format!("{} ({} MiB unified)", g.name, g.vram_total_mb)
            }
            Some(g) if g.vram_free_measured => {
                format!(
                    "{} ({}/{} MiB free VRAM)",
                    g.name, g.vram_free_mb, g.vram_total_mb
                )
            }
            Some(g) => format!("{} ({} MiB VRAM)", g.name, g.vram_total_mb),
            None => format!("CPU SIMD ({}, 0 MiB dedicated VRAM)", hw.cpu_isa.label()),
        };

        let base_readiness =
            crate::boot::model::check_model_resource_readiness(None, None, &boot_cache_dir);
        let recommended_spec =
            crate::boot::model::find_boot_model_spec(base_readiness.recommended_model_id)
                .unwrap_or_else(crate::boot::model::shipped_boot_model_spec);
        let rec_readiness = crate::boot::model::check_model_resource_readiness(
            Some(recommended_spec.id),
            None,
            &boot_cache_dir,
        );
        let (recommended_spec, readiness) = if rec_readiness.ram_ok
            && (rec_readiness.model_already_downloaded || rec_readiness.disk_ok)
        {
            (recommended_spec, rec_readiness)
        } else {
            (
                crate::boot::model::shipped_boot_model_spec(),
                base_readiness,
            )
        };

        let dest_file = boot_cache_dir.join(recommended_spec.file_name);
        let model_cached_verified =
            crate::boot::model::verify_model_file_spec(&dest_file, recommended_spec)
                .unwrap_or(false);
        let projected_fit = readiness.ram_ok && (model_cached_verified || readiness.disk_ok);
        let authorized_fit = readiness.ram_measured && readiness.disk_measured && projected_fit;

        let credential_status = if std::env::var("SELFWARE_API_KEY")
            .ok()
            .is_some_and(|k| !k.trim().is_empty())
        {
            "present (SELFWARE_API_KEY)".to_string()
        } else if std::env::var("OPENROUTER_API_KEY")
            .ok()
            .is_some_and(|k| !k.trim().is_empty())
        {
            "present (OPENROUTER_API_KEY)".to_string()
        } else if config
            .api_key
            .as_ref()
            .is_some_and(|k| !k.expose().trim().is_empty())
        {
            "present (configured api_key)".to_string()
        } else {
            "not detected (set SELFWARE_API_KEY or `selfware config set-key` if required)"
                .to_string()
        };

        Self {
            boot_cache_dir,
            local_servers,
            recommended_spec,
            model_cached_verified,
            readiness,
            vram_summary,
            projected_fit,
            authorized_fit,
            credential_status,
        }
    }
}

/// Present the 5-option informed first-run provisioning choice (`P0.1`) over [`crate::boot::wizard::BootIo`]
/// (ASCII-safe, `NO_COLOR`-safe, narrow-terminal-friendly, testable via `ScriptedIo`).
///
/// Displays destination, host, exact bytes, measured resource fit (RAM/VRAM + 4,096 MiB disk reserve,
/// `projected_fit`, `authorized_fit`), and privacy implications up front before acting.
pub fn prompt_informed_provisioning_choice_io(
    io: &mut dyn crate::boot::wizard::BootIo,
    ctx: &ProvisioningPromptContext,
) -> Result<ProvisioningChoice> {
    let spec = ctx.recommended_spec;
    let dest_model_path = ctx.boot_cache_dir.join(spec.file_name);
    let ram_measure_tag = if ctx.readiness.ram_measured {
        "measured"
    } else {
        "unmeasured"
    };
    let disk_measure_tag = if ctx.readiness.disk_measured {
        "measured"
    } else {
        "unmeasured"
    };
    let (dl_host_label, dl_bytes_label) = if ctx.model_cached_verified {
        (
            "local cache (0 network requests)".to_string(),
            format!(
                "0 bytes download (cached & SHA-256 verified; {} bytes on disk)",
                spec.size_bytes
            ),
        )
    } else {
        (
            "huggingface.co".to_string(),
            format!(
                "{} bytes ({:.1} MiB)",
                spec.size_bytes,
                spec.size_bytes as f64 / (1024.0 * 1024.0)
            ),
        )
    };
    let fit_line = format!(
        "RAM {}/{} MiB ({ram_measure_tag}) | VRAM: {} | Disk {}/{} MiB ({disk_measure_tag}, incl. {} MiB reserve) | projected_fit={} | authorized_fit={}",
        ctx.readiness.available_ram_mb,
        ctx.readiness.required_ram_mb,
        ctx.vram_summary,
        ctx.readiness.available_disk_mb,
        ctx.readiness.required_disk_mb,
        crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
        ctx.projected_fit,
        ctx.authorized_fit,
    );
    let detected_local_note = if ctx.local_servers.is_empty() {
        "none detected on 127.0.0.1:11434, 8000, 8080, 8787 (custom local URL accepted)".to_string()
    } else {
        let items: Vec<String> = ctx
            .local_servers
            .iter()
            .map(|s| format!("{} -> {} ({})", s.provider, s.endpoint, s.model))
            .collect();
        format!("detected: {}", items.join("; "))
    };

    io.say("==========================================================================");
    io.say("Selfware First-Run Setup -- Informed Provisioning Choice");
    io.say("No downloads, server spawns, or config writes have occurred yet.");
    io.say(&format!("Measured Fit: {fit_line}"));
    io.say("--------------------------------------------------------------------------");
    io.say("[1] Use existing local server");
    io.say("    Destination : in-memory session (or optional save to global config)");
    io.say(&format!(
        "    Host        : 127.0.0.1 ({detected_local_note})"
    ));
    io.say("    Bytes       : 0 bytes download");
    io.say(&format!(
        "    Resource Fit: host RAM {} MiB ({ram_measure_tag}); 0 MiB new disk ({} MiB reserve intact)",
        ctx.readiness.available_ram_mb,
        crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB
    ));
    io.say("    Privacy     : Local loopback -- 0 prompt/code bytes sent off-device");
    io.say("");
    io.say(&format!("[2] Prepare local model (`{}`)", spec.id));
    io.say(&format!("    Destination : {}", dest_model_path.display()));
    io.say(&format!("    Host        : {dl_host_label}"));
    io.say(&format!("    Bytes       : {dl_bytes_label}"));
    io.say(&format!("    Resource Fit: {fit_line}"));
    io.say("    Privacy     : One-time HTTPS weight download from huggingface.co; all prompts and code stay 100% on-device");
    io.say("");
    io.say("[3] Import/cache only");
    io.say(&format!(
        "    Destination : {} ({})",
        ctx.boot_cache_dir.display(),
        dest_model_path.display()
    ));
    io.say("    Host        : local .gguf file path (0 network bytes) or huggingface.co");
    io.say(&format!(
        "    Bytes       : {} (or 0 download bytes when importing local .gguf)",
        dl_bytes_label
    ));
    io.say(&format!("    Resource Fit: {fit_line}"));
    io.say("    Privacy     : Stages & SHA-256-verifies weights in local cache only; starts 0 servers and sends 0 prompts");
    io.say("");
    io.say("[4] Use hosted endpoint");
    io.say("    Destination : in-memory session");
    io.say("    Host        : https://llm.selfware.design/v1 or https://openrouter.ai/api/v1");
    io.say("    Bytes       : 0 bytes local weights");
    io.say(&format!("    Credentials : {}", ctx.credential_status));
    io.say("    Privacy     : Prompts and selected workspace context are transmitted over HTTPS to the remote provider");
    io.say("");
    io.say("[5] Cancel");
    io.say("    Destination : none (0 downloads, 0 config writes, 0 server spawns)");
    io.say("    Next Steps  : selfware guide --models | selfware boot | selfware doctor | selfware tour");
    io.say("==========================================================================");

    let answer = io.ask("Choose provisioning option [1-5] (default 5 = Cancel): ")?;
    let trimmed = answer.trim();
    let lower = trimmed.to_ascii_lowercase();

    match lower.as_str() {
        "" | "5" | "c" | "cancel" | "q" | "quit" | "n" | "no" => Ok(ProvisioningChoice::Cancel),
        "1" => {
            let (endpoint, model, context_length) = if !ctx.local_servers.is_empty() {
                for (idx, srv) in ctx.local_servers.iter().enumerate() {
                    io.say(&format!(
                        "  [{}] {} | {} | model `{}` | ctx {}",
                        idx + 1,
                        srv.provider,
                        srv.endpoint,
                        srv.model,
                        srv.context_length
                    ));
                }
                let pick = io.ask(
                    "Select detected local server [Enter=1] or type custom local loopback URL: ",
                )?;
                let pick_trim = pick.trim();
                if pick_trim.is_empty() {
                    let s = &ctx.local_servers[0];
                    (s.endpoint.clone(), s.model.clone(), s.context_length)
                } else if let Ok(idx) = pick_trim.parse::<usize>() {
                    if idx == 0 || idx > ctx.local_servers.len() {
                        anyhow::bail!(
                            "Local server selection `{idx}` out of range (1..={})",
                            ctx.local_servers.len()
                        );
                    }
                    let s = &ctx.local_servers[idx - 1];
                    (s.endpoint.clone(), s.model.clone(), s.context_length)
                } else {
                    if !crate::config::is_local_endpoint(pick_trim)
                        && !crate::boot::offline_fallback::is_offline_loopback_url(pick_trim)
                    {
                        anyhow::bail!(
                            "Option [1] accepts local loopback URLs only (`127.0.0.1`, `localhost`, `[::1]`); got `{}`. Use option [4] for remote hosted endpoints.",
                            crate::config::redact_endpoint(pick_trim)
                        );
                    }
                    let custom_model =
                        io.ask("Enter model ID served by local endpoint [default: local-model]: ")?;
                    let model_id = if custom_model.trim().is_empty() {
                        "local-model".to_string()
                    } else {
                        custom_model.trim().to_string()
                    };
                    (
                        pick_trim.to_string(),
                        model_id,
                        crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH,
                    )
                }
            } else {
                let raw_url = io.ask(
                    "Enter local loopback server URL (e.g. http://127.0.0.1:11434/v1, or 'c' to cancel): ",
                )?;
                let url_trim = raw_url.trim();
                if url_trim.is_empty()
                    || matches!(url_trim.to_ascii_lowercase().as_str(), "c" | "cancel" | "q")
                {
                    return Ok(ProvisioningChoice::Cancel);
                }
                if !crate::config::is_local_endpoint(url_trim)
                    && !crate::boot::offline_fallback::is_offline_loopback_url(url_trim)
                {
                    anyhow::bail!(
                        "Option [1] accepts local loopback URLs only (`127.0.0.1`, `localhost`, `[::1]`); got `{}`. Use option [4] for remote hosted endpoints.",
                        crate::config::redact_endpoint(url_trim)
                    );
                }
                let custom_model =
                    io.ask("Enter model ID served by local endpoint [default: local-model]: ")?;
                let model_id = if custom_model.trim().is_empty() {
                    "local-model".to_string()
                } else {
                    custom_model.trim().to_string()
                };
                (
                    url_trim.to_string(),
                    model_id,
                    crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH,
                )
            };
            let save_ans = io.ask(
                "Save this local server to global config (~/.config/selfware/config.toml)? [y/N]: ",
            )?;
            let save_config = matches!(save_ans.trim().to_ascii_lowercase().as_str(), "y" | "yes");
            Ok(ProvisioningChoice::UseExistingLocalServer {
                endpoint,
                model,
                context_length,
                save_config,
            })
        }
        "2" => {
            let slug_ans = io.ask(&format!(
                "Model slug to prepare [Enter for `{}`]: ",
                spec.id
            ))?;
            let chosen_spec = if slug_ans.trim().is_empty() {
                spec
            } else {
                crate::boot::model::find_boot_model_spec(slug_ans.trim()).ok_or_else(|| {
                    anyhow::anyhow!(
                        "Unknown local GGUF model slug `{}` (run `selfware guide --models` for catalog slugs)",
                        slug_ans.trim()
                    )
                })?
            };
            Ok(ProvisioningChoice::PrepareLocalModel {
                model_id: chosen_spec.id.to_string(),
            })
        }
        "3" => {
            let src_ans = io.ask(&format!(
                "Enter local .gguf file path to import, or press Enter to stage `{}` in cache: ",
                spec.id
            ))?;
            let src_trim = src_ans.trim();
            if src_trim.is_empty() {
                Ok(ProvisioningChoice::ImportOrCacheOnly {
                    model_id: spec.id.to_string(),
                    local_gguf_source: None,
                })
            } else if src_trim.ends_with(".gguf")
                || src_trim.contains('/')
                || src_trim.contains('\\')
            {
                Ok(ProvisioningChoice::ImportOrCacheOnly {
                    model_id: spec.id.to_string(),
                    local_gguf_source: Some(std::path::PathBuf::from(src_trim)),
                })
            } else {
                let chosen_spec =
                    crate::boot::model::find_boot_model_spec(src_trim).ok_or_else(|| {
                        anyhow::anyhow!(
                            "Input `{src_trim}` is neither a `.gguf` path nor a known catalog model slug"
                        )
                    })?;
                Ok(ProvisioningChoice::ImportOrCacheOnly {
                    model_id: chosen_spec.id.to_string(),
                    local_gguf_source: None,
                })
            }
        }
        "4" => {
            let host_ans = io.ask(
                "Select hosted provider [1 = https://llm.selfware.design/v1, 2 = https://openrouter.ai/api/v1] (default 1): ",
            )?;
            let host_trim = host_ans.trim();
            let (endpoint, model) = if host_trim == "2"
                || host_trim.eq_ignore_ascii_case("openrouter")
            {
                (
                    "https://openrouter.ai/api/v1".to_string(),
                    "qwen/qwen3-coder:free".to_string(),
                )
            } else if host_trim.is_empty() || host_trim == "1" {
                (
                    crate::config::default_endpoint(),
                    crate::config::default_model(),
                )
            } else if host_trim.starts_with("https://") {
                if crate::config::endpoint_has_userinfo(host_trim) {
                    anyhow::bail!("Refusing hosted endpoint URL containing embedded credentials");
                }
                let custom_m = io.ask(&format!(
                    "Enter remote model ID [default: {}]: ",
                    crate::config::default_model()
                ))?;
                let model_id = if custom_m.trim().is_empty() {
                    crate::config::default_model()
                } else {
                    custom_m.trim().to_string()
                };
                (host_trim.to_string(), model_id)
            } else {
                anyhow::bail!(
                    "Invalid hosted provider choice `{host_trim}` (enter 1, 2, or an https:// URL)"
                );
            };
            Ok(ProvisioningChoice::UseHostedEndpoint { endpoint, model })
        }
        other => {
            anyhow::bail!("Unrecognized provisioning choice `{other}` (expected 1, 2, 3, 4, or 5)")
        }
    }
}

pub(crate) fn gguf_prev_backup_path(dest: &std::path::Path) -> std::path::PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".prev.bak");
    std::path::PathBuf::from(os)
}

fn open_regular_read_nofollow_cli(path: &std::path::Path) -> Result<std::fs::File> {
    use anyhow::Context;

    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("inspect file `{}`", path.display()))?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        anyhow::bail!(
            "Refusing symlinked or non-regular file `{}`",
            path.display()
        );
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = opts
        .open(path)
        .with_context(|| format!("open `{}`", path.display()))?;
    let handle_meta = file
        .metadata()
        .with_context(|| format!("read handle metadata `{}`", path.display()))?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&handle_meta)
        || !handle_meta.file_type().is_file()
    {
        anyhow::bail!("Refusing non-regular file handle for `{}`", path.display());
    }
    Ok(file)
}

fn copy_regular_file_atomically_nofollow(
    src: &std::path::Path,
    dst: &std::path::Path,
    unix_mode: u32,
) -> Result<()> {
    use anyhow::Context;

    if let Ok(dst_meta) = std::fs::symlink_metadata(dst) {
        if crate::boot::model::metadata_is_symlink_or_reparse(&dst_meta)
            || !dst_meta.file_type().is_file()
        {
            anyhow::bail!(
                "Refusing symlinked or non-regular destination `{}`",
                dst.display()
            );
        }
    }
    let mut reader = open_regular_read_nofollow_cli(src)?;
    let (tmp_path, mut tmp_file) =
        crate::session::checkpoint::create_atomic_temp_file(dst, unix_mode)
            .with_context(|| format!("create atomic temp file beside `{}`", dst.display()))?;
    let copy_res = (|| -> Result<()> {
        std::io::copy(&mut reader, &mut tmp_file)?;
        tmp_file.sync_all()?;
        drop(tmp_file);
        crate::session::checkpoint::replace_atomically(&tmp_path, dst)?;
        Ok(())
    })();
    if copy_res.is_err() {
        let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&tmp_path);
    }
    copy_res.with_context(|| format!("atomic copy `{}` -> `{}`", src.display(), dst.display()))
}

pub(crate) fn import_local_gguf_into_boot_cache(
    src_path: &std::path::Path,
    boot_cache_dir: &std::path::Path,
) -> Result<(std::path::PathBuf, String, u64, Option<std::path::PathBuf>)> {
    import_local_gguf_into_boot_cache_with_verifier(
        src_path,
        boot_cache_dir,
        |dest, matched_spec, expected_sha256| {
            if let Some(spec) = matched_spec {
                if !crate::boot::model::verify_model_file_spec(dest, spec)? {
                    anyhow::bail!(
                        "Staged GGUF `{}` failed post-copy SHA-256 verification",
                        dest.display()
                    );
                }
            }
            let dest_sha256 = crate::boot::model::sha256_file(dest)?;
            if dest_sha256 != expected_sha256 {
                anyhow::bail!(
                    "Imported GGUF `{}` failed post-copy SHA-256 check",
                    dest.display()
                );
            }
            Ok(dest_sha256)
        },
    )
}

pub(crate) fn import_local_gguf_into_boot_cache_with_verifier<V>(
    src_path: &std::path::Path,
    boot_cache_dir: &std::path::Path,
    verify_post_copy: V,
) -> Result<(std::path::PathBuf, String, u64, Option<std::path::PathBuf>)>
where
    V: FnOnce(
        &std::path::Path,
        Option<&'static crate::boot::model::BootModelSpec>,
        &str,
    ) -> Result<String>,
{
    use anyhow::Context;

    let meta = std::fs::symlink_metadata(src_path)
        .with_context(|| format!("inspect local GGUF `{}`", src_path.display()))?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        anyhow::bail!(
            "Refusing symlinked or non-regular GGUF import source `{}`",
            src_path.display()
        );
    }
    let header = crate::engine::inspect_gguf_file(src_path)
        .with_context(|| format!("parse GGUF header `{}`", src_path.display()))?;
    if header.tensor_count == 0 {
        anyhow::bail!("Refusing GGUF `{}` with zero tensors", src_path.display());
    }
    let size_bytes = meta.len();
    let src_sha256 = crate::boot::model::sha256_file(src_path)?;
    let matched_spec = crate::boot::model::verify_any_boot_model_file(src_path)?;
    let target_filename = if let Some(spec) = matched_spec {
        spec.file_name
    } else {
        src_path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| n.ends_with(".gguf"))
            .ok_or_else(|| anyhow::anyhow!("GGUF import file must have a `.gguf` filename"))?
    };

    crate::boot::model::validate_safe_host_target_path(boot_cache_dir)?;
    std::fs::create_dir_all(boot_cache_dir)?;
    let cache_meta = std::fs::symlink_metadata(boot_cache_dir).with_context(|| {
        format!(
            "inspect boot cache directory `{}`",
            boot_cache_dir.display()
        )
    })?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&cache_meta) || !cache_meta.is_dir() {
        anyhow::bail!(
            "Refusing symlinked or non-directory GGUF boot cache `{}`",
            boot_cache_dir.display()
        );
    }

    let dest = crate::boot::hf_hub::join_safe_model_dest(boot_cache_dir, target_filename)?;
    let tmp_dest = dest.with_extension("gguf.import.part");
    let bak_dest = gguf_prev_backup_path(&dest);

    for (label, candidate) in [
        ("destination", &dest),
        ("staging temp", &tmp_dest),
        ("rollback backup", &bak_dest),
    ] {
        match std::fs::symlink_metadata(candidate) {
            Ok(cmeta) => {
                if crate::boot::model::metadata_is_symlink_or_reparse(&cmeta)
                    || !cmeta.file_type().is_file()
                {
                    anyhow::bail!(
                        "Refusing symlinked or non-regular GGUF import {label} `{}`",
                        candidate.display()
                    );
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("inspect GGUF import {label} `{}`", candidate.display())
                });
            }
        }
    }

    let same_physical_path = src_path == dest
        || (std::fs::canonicalize(src_path).ok() == std::fs::canonicalize(&dest).ok()
            && dest.exists());
    let dest_preexisted = std::fs::symlink_metadata(&dest).is_ok();
    let mut backup_created: Option<std::path::PathBuf> = None;

    if same_physical_path {
        let verified_sha256 = verify_post_copy(&dest, matched_spec, &src_sha256)?;
        return Ok((dest, verified_sha256, size_bytes, backup_created));
    }

    let existing_sha256 = if dest_preexisted {
        Some(crate::boot::model::sha256_file(&dest)?)
    } else {
        None
    };

    copy_regular_file_atomically_nofollow(src_path, &tmp_dest, 0o600)?;
    let verified_sha256 = match verify_post_copy(&tmp_dest, matched_spec, &src_sha256) {
        Ok(sha) => sha,
        Err(verify_err) => {
            let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&tmp_dest);
            return Err(verify_err);
        }
    };

    if let Some(ref prev_sha) = existing_sha256 {
        if prev_sha != &src_sha256 {
            if let Err(bak_err) = copy_regular_file_atomically_nofollow(&dest, &bak_dest, 0o600) {
                let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&tmp_dest);
                return Err(bak_err);
            }
            backup_created = Some(bak_dest.clone());
        }
    }

    if let Err(replace_err) = crate::session::checkpoint::replace_atomically(&tmp_dest, &dest) {
        let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&tmp_dest);
        if !dest_preexisted {
            let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&dest);
        } else if let Some(ref bak) = backup_created {
            if std::fs::symlink_metadata(&dest).is_err() {
                let _ = copy_regular_file_atomically_nofollow(bak, &dest, 0o600);
            }
        }
        return Err(replace_err).with_context(|| {
            format!(
                "publish verified GGUF `{}` -> `{}`",
                tmp_dest.display(),
                dest.display()
            )
        });
    }

    Ok((dest, verified_sha256, size_bytes, backup_created))
}

fn resolve_provisioning_api_key_for_endpoint(
    config: &Config,
    endpoint: &str,
    check_keyring: bool,
) -> Option<crate::config::RedactedString> {
    if crate::config::endpoints_share_origin(endpoint, &config.endpoint) {
        if let Some(existing) = config
            .api_key
            .as_ref()
            .map(|k| k.expose().trim().to_string())
            .filter(|k| !k.is_empty())
        {
            return Some(crate::config::RedactedString::new(existing));
        }
    }
    if let Some((host_key, _)) = crate::config::host_scoped_env_api_key(endpoint) {
        return Some(crate::config::RedactedString::new(host_key));
    }
    if !crate::config::is_keyless_endpoint(endpoint)
        && !crate::boot::model::is_boot_server_endpoint(endpoint)
    {
        if let Some(env_key) = std::env::var("SELFWARE_API_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
        {
            return Some(crate::config::RedactedString::new(env_key));
        }
    }
    if let Some(fb) = crate::boot::endpoint_scout::fallback_env_api_key_for_endpoint(endpoint) {
        let trimmed = fb.trim();
        if !trimmed.is_empty() {
            return Some(crate::config::RedactedString::new(trimmed));
        }
    }
    if check_keyring {
        if let Ok(Some(kr)) = crate::config::load_api_key_from_keyring(endpoint) {
            let trimmed = kr.trim();
            if !trimmed.is_empty() {
                return Some(crate::config::RedactedString::new(trimmed));
            }
        }
    }
    None
}

fn build_readiness_failure_api_error(
    target_label: &str,
    endpoint: &str,
    model: &str,
    outcome: &crate::boot::wizard::ReadinessVerificationOutcome,
) -> anyhow::Error {
    let notes_suffix = if outcome.stage_notes.is_empty() {
        String::new()
    } else {
        format!(" [notes: {}]", outcome.stage_notes.join(" | "))
    };
    let msg = format!(
        "{target_label} `{}` (model `{model}`) failed live coding readiness verification at ReadinessEvidenceLevel::{:?} ({}) — required ReadinessEvidenceLevel::FirstTaskVerified (first_task_verified): {}{notes_suffix}. Run `selfware llm-doctor` to diagnose endpoint, authentication, and tool-calling support.",
        crate::config::redact_endpoint(endpoint),
        outcome.level,
        outcome.level.as_str(),
        outcome.detail,
    );
    let lower = outcome.detail.to_ascii_lowercase();
    if lower.contains("401") || lower.contains("403") || lower.contains("unauthorized") {
        anyhow::Error::new(crate::errors::ApiError::Authentication(msg))
    } else {
        anyhow::Error::new(crate::errors::ApiError::Network(msg))
    }
}

/// Execute an informed [`ProvisioningChoice`] with injectable async hooks (synthesizing
/// `FirstTaskVerified` readiness once probe/start hooks succeed while enforcing synchronous
/// credential and local-safety invariants). Call [`execute_informed_provisioning_choice_with_readiness_hook`]
/// to inject explicit multi-stage [`crate::boot::wizard::ReadinessVerificationOutcome`] probes (`P0.1`).
pub async fn execute_informed_provisioning_choice_with_hooks<
    ProbeFn,
    ProbeFut,
    StageFn,
    StageFut,
    StartFn,
    StartFut,
>(
    io: &mut dyn crate::boot::wizard::BootIo,
    choice: ProvisioningChoice,
    config: &mut Config,
    boot_cache_dir: &std::path::Path,
    global_config_save_path: Option<&std::path::Path>,
    probe_local_fn: ProbeFn,
    stage_model_fn: StageFn,
    start_local_fn: StartFn,
) -> Result<ProvisioningExecutionOutcome>
where
    ProbeFn: FnOnce(String, String) -> ProbeFut,
    ProbeFut: std::future::Future<Output = Result<crate::boot::endpoint_scout::ScoutedEndpoint>>,
    StageFn: FnOnce(std::path::PathBuf, &'static crate::boot::model::BootModelSpec) -> StageFut,
    StageFut: std::future::Future<Output = Result<std::path::PathBuf>>,
    StartFn: FnOnce(String, usize, bool) -> StartFut,
    StartFut: std::future::Future<
        Output = Result<(String, Option<crate::engine::EngineKind>, Option<usize>)>,
    >,
{
    execute_informed_provisioning_choice_with_readiness_hook(
        io,
        choice,
        config,
        boot_cache_dir,
        global_config_save_path,
        probe_local_fn,
        stage_model_fn,
        start_local_fn,
        |_ep, model, _api_key| async move {
            crate::boot::wizard::ReadinessVerificationOutcome {
                level: crate::boot::ReadinessEvidenceLevel::FirstTaskVerified,
                served_model: Some(model),
                context_length: None,
                endpoint_verified: true,
                tool_use_verified: true,
                first_task_verified: true,
                stub_rejected: false,
                latency_ms: 0,
                detail: "synthetic hook readiness verified".to_string(),
                stage_notes: Vec::new(),
            }
        },
    )
    .await
}

/// Execute an informed [`ProvisioningChoice`] enforcing `ReadinessEvidenceLevel::FirstTaskVerified`
/// across `UseExistingLocalServer`, `PrepareLocalModel`, and `UseHostedEndpoint` (`P0.1`, `P1.1`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_informed_provisioning_choice_with_readiness_hook<
    ProbeFn,
    ProbeFut,
    StageFn,
    StageFut,
    StartFn,
    StartFut,
    VerifyFn,
    VerifyFut,
>(
    io: &mut dyn crate::boot::wizard::BootIo,
    choice: ProvisioningChoice,
    config: &mut Config,
    boot_cache_dir: &std::path::Path,
    global_config_save_path: Option<&std::path::Path>,
    probe_local_fn: ProbeFn,
    stage_model_fn: StageFn,
    start_local_fn: StartFn,
    verify_readiness_fn: VerifyFn,
) -> Result<ProvisioningExecutionOutcome>
where
    ProbeFn: FnOnce(String, String) -> ProbeFut,
    ProbeFut: std::future::Future<Output = Result<crate::boot::endpoint_scout::ScoutedEndpoint>>,
    StageFn: FnOnce(std::path::PathBuf, &'static crate::boot::model::BootModelSpec) -> StageFut,
    StageFut: std::future::Future<Output = Result<std::path::PathBuf>>,
    StartFn: FnOnce(String, usize, bool) -> StartFut,
    StartFut: std::future::Future<
        Output = Result<(String, Option<crate::engine::EngineKind>, Option<usize>)>,
    >,
    VerifyFn: FnOnce(String, String, Option<String>) -> VerifyFut,
    VerifyFut: std::future::Future<Output = crate::boot::wizard::ReadinessVerificationOutcome>,
{
    execute_informed_provisioning_choice_inner(
        io,
        choice,
        config,
        boot_cache_dir,
        global_config_save_path,
        false,
        probe_local_fn,
        stage_model_fn,
        start_local_fn,
        verify_readiness_fn,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_informed_provisioning_choice_inner<
    ProbeFn,
    ProbeFut,
    StageFn,
    StageFut,
    StartFn,
    StartFut,
    VerifyFn,
    VerifyFut,
>(
    io: &mut dyn crate::boot::wizard::BootIo,
    choice: ProvisioningChoice,
    config: &mut Config,
    boot_cache_dir: &std::path::Path,
    global_config_save_path: Option<&std::path::Path>,
    check_keyring: bool,
    probe_local_fn: ProbeFn,
    stage_model_fn: StageFn,
    start_local_fn: StartFn,
    verify_readiness_fn: VerifyFn,
) -> Result<ProvisioningExecutionOutcome>
where
    ProbeFn: FnOnce(String, String) -> ProbeFut,
    ProbeFut: std::future::Future<Output = Result<crate::boot::endpoint_scout::ScoutedEndpoint>>,
    StageFn: FnOnce(std::path::PathBuf, &'static crate::boot::model::BootModelSpec) -> StageFut,
    StageFut: std::future::Future<Output = Result<std::path::PathBuf>>,
    StartFn: FnOnce(String, usize, bool) -> StartFut,
    StartFut: std::future::Future<
        Output = Result<(String, Option<crate::engine::EngineKind>, Option<usize>)>,
    >,
    VerifyFn: FnOnce(String, String, Option<String>) -> VerifyFut,
    VerifyFut: std::future::Future<Output = crate::boot::wizard::ReadinessVerificationOutcome>,
{
    use crate::boot::ReadinessEvidenceLevel;

    match choice {
        ProvisioningChoice::UseExistingLocalServer {
            endpoint,
            model,
            context_length,
            save_config,
        } => {
            if !crate::config::is_local_endpoint(&endpoint)
                && !crate::boot::offline_fallback::is_offline_loopback_url(&endpoint)
            {
                anyhow::bail!(
                    "Refusing non-local URL `{}` in UseExistingLocalServer",
                    crate::config::redact_endpoint(&endpoint)
                );
            }
            let user_explicit_ctx =
                crate::config::unpack::provenance_is_user_set(config, "context_length");
            let user_explicit_max_tok =
                crate::config::unpack::provenance_is_user_set(config, "max_tokens");
            config.endpoint = endpoint.clone();
            config.model = model.clone();
            if !user_explicit_ctx {
                config.context_length = context_length;
            }
            if !user_explicit_max_tok && config.max_tokens > config.context_length / 2 {
                config.max_tokens = (config.context_length / 4).max(1024);
                config
                    .sources
                    .set("max_tokens", crate::config::ConfigSource::AutoConfig);
            }
            config
                .sources
                .set("endpoint", crate::config::ConfigSource::AutoConfig);
            config
                .sources
                .set("model", crate::config::ConfigSource::AutoConfig);
            config.sync_default_model_profile();

            let scouted = match probe_local_fn(endpoint.clone(), model.clone()).await {
                Ok(s) => s,
                Err(err) => return Err(resolve_failed_local_startup(config, &err)),
            };
            config.endpoint = scouted.endpoint;
            config.model = scouted.model;
            if !user_explicit_ctx {
                if let Some(live_ctx) = scouted.context_length.filter(|&c| c > 0) {
                    config.context_length = live_ctx;
                }
            }

            config.resolve_credentials_for_switched_endpoint_with_keyring(check_keyring);
            let local_key = config.api_key.clone();
            let readiness = verify_readiness_fn(
                config.endpoint.clone(),
                config.model.clone(),
                local_key.as_ref().map(|k| k.expose().to_string()),
            )
            .await;
            if readiness.level != ReadinessEvidenceLevel::FirstTaskVerified
                || !readiness.first_task_verified
            {
                let api_err = build_readiness_failure_api_error(
                    "Local server",
                    &config.endpoint,
                    &config.model,
                    &readiness,
                );
                let full_msg = resolve_failed_local_startup(config, &api_err).to_string();
                return Err(api_err.context(full_msg));
            }
            if let Some(served) = readiness.served_model.filter(|s| !s.trim().is_empty()) {
                config.model = served;
            }
            if !user_explicit_ctx {
                if let Some(verified_ctx) = readiness.context_length.filter(|&c| c > 0) {
                    config.context_length = verified_ctx;
                }
            }
            if !user_explicit_max_tok && config.max_tokens > config.context_length / 2 {
                config.max_tokens = (config.context_length / 4).max(1024);
                config
                    .sources
                    .set("max_tokens", crate::config::ConfigSource::AutoConfig);
            }
            config.sync_default_model_profile();

            if save_config {
                let target_cfg_path = global_config_save_path
                    .map(std::path::Path::to_path_buf)
                    .unwrap_or_else(crate::boot::wizard::default_config_path);
                let had_prior_config = std::fs::symlink_metadata(&target_cfg_path).is_ok();
                let preserve_existing_trust =
                    crate::config::trust::is_config_trusted(&target_cfg_path);
                let body = format!(
                    "# Saved by Selfware first-run local server selection\nendpoint = {}\nmodel = {}\ncontext_length = {}\nmax_tokens = {}\n",
                    init_wizard::toml_quote(&config.endpoint),
                    init_wizard::toml_quote(&config.model),
                    config.context_length,
                    config.max_tokens,
                );
                crate::boot::wizard::write_validated_config_atomically_with_trust(
                    &target_cfg_path,
                    &body,
                    true,
                    preserve_existing_trust,
                )?;
                io.say(&format!(
                    "Saved local server configuration to {}",
                    target_cfg_path.display()
                ));
                if had_prior_config {
                    let bak_path =
                        crate::boot::wizard::previous_config_backup_path(&target_cfg_path);
                    io.say(&format!("Rollback backup: {}", bak_path.display()));
                }
                let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
                let shadow = Config::inspect_config_shadowing(&target_cfg_path, None, &cwd);
                if shadow.shadowed {
                    let detail = format!(
                        "Saved local server config `{}` is shadowed in this directory by [{}] ({}). Re-run with `--config ./selfware.toml` or clear the shadowing override.",
                        target_cfg_path.display(),
                        shadow.shadowed_by.join(", "),
                        shadow.remediation_commands.join(" | "),
                    );
                    io.say(&format!("Warning: {detail}"));
                    return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                        readiness_level: ReadinessEvidenceLevel::ConfigWrittenUnverified
                            .as_str()
                            .to_string(),
                        shadowed: true,
                        live_endpoint_failure: false,
                        detail,
                    }));
                }
            }
            io.say(&format!(
                "Using FirstTaskVerified local server `{}` (model `{}`, 0 bytes off-device).",
                crate::config::redact_endpoint(&config.endpoint),
                config.model
            ));
            Ok(ProvisioningExecutionOutcome::ContinueSession {
                boot_server_started: false,
            })
        }
        ProvisioningChoice::PrepareLocalModel { model_id } => {
            let spec = crate::boot::model::find_boot_model_spec(&model_id)
                .ok_or_else(|| anyhow::anyhow!("Unknown local model slug `{model_id}`"))?;
            let user_explicit_ctx =
                crate::config::unpack::provenance_is_user_set(config, "context_length");
            let user_explicit_max_tok =
                crate::config::unpack::provenance_is_user_set(config, "max_tokens");
            let target_ctx = if user_explicit_ctx {
                config.context_length
            } else {
                crate::boot::model::resolve_boot_model_context(Some(spec.id), None)
            };
            config.endpoint = format!("http://127.0.0.1:{}/v1", crate::boot::model::SERVER_PORT);
            config.model = spec.id.to_string();
            if !user_explicit_ctx {
                config.context_length = target_ctx;
            }
            if !user_explicit_max_tok && config.max_tokens > config.context_length / 2 {
                config.max_tokens = (config.context_length / 4).max(1024);
                config
                    .sources
                    .set("max_tokens", crate::config::ConfigSource::AutoConfig);
            }
            config
                .sources
                .set("endpoint", crate::config::ConfigSource::AutoConfig);
            config
                .sources
                .set("model", crate::config::ConfigSource::AutoConfig);
            config.sync_default_model_profile();

            let readiness = crate::boot::model::check_model_resource_readiness(
                Some(spec.id),
                Some(config.context_length),
                boot_cache_dir,
            );
            if !readiness.model_already_downloaded && readiness.disk_measured && !readiness.disk_ok
            {
                let disk_err = anyhow::anyhow!(
                    "Insufficient free disk space to prepare `{}`: {} MiB free, {} MiB required (includes {} MiB protected reserve)",
                    spec.file_name,
                    readiness.available_disk_mb,
                    readiness.required_disk_mb,
                    crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                );
                return Err(resolve_failed_local_startup(config, &disk_err));
            }

            match start_local_fn(
                spec.id.to_string(),
                config.context_length,
                user_explicit_ctx,
            )
            .await
            {
                Ok((_url, Some(crate::engine::EngineKind::StubHarness), _)) => {
                    let stub_err = anyhow::anyhow!(
                        "Refusing non-neural EngineKind::StubHarness as a coding backend"
                    );
                    Err(resolve_failed_local_startup(config, &stub_err))
                }
                Ok((base_url, _kind, actual_ctx_opt)) => {
                    config.endpoint = base_url;
                    if !user_explicit_ctx {
                        if let Some(actual_ctx) = actual_ctx_opt.filter(|&c| c > 0) {
                            config.context_length = actual_ctx;
                        }
                    }
                    config.resolve_credentials_for_switched_endpoint_with_keyring(check_keyring);
                    let local_key = config.api_key.clone();
                    let coding_readiness = verify_readiness_fn(
                        config.endpoint.clone(),
                        config.model.clone(),
                        local_key.as_ref().map(|k| k.expose().to_string()),
                    )
                    .await;
                    if coding_readiness.level != ReadinessEvidenceLevel::FirstTaskVerified
                        || !coding_readiness.first_task_verified
                    {
                        let api_err = build_readiness_failure_api_error(
                            "Prepared local neural model",
                            &config.endpoint,
                            &config.model,
                            &coding_readiness,
                        );
                        let full_msg = resolve_failed_local_startup(config, &api_err).to_string();
                        return Err(api_err.context(full_msg));
                    }
                    if !user_explicit_ctx {
                        if let Some(v_ctx) = coding_readiness.context_length.filter(|&c| c > 0) {
                            config.context_length = v_ctx;
                        }
                    }
                    config.sync_default_model_profile();
                    io.say(&format!(
                        "Prepared, started & FirstTaskVerified local neural model `{}` at `{}` (ctx {}).",
                        config.model,
                        crate::config::redact_endpoint(&config.endpoint),
                        config.context_length
                    ));
                    Ok(ProvisioningExecutionOutcome::ContinueSession {
                        boot_server_started: true,
                    })
                }
                Err(err) => Err(resolve_failed_local_startup(config, &err)),
            }
        }
        ProvisioningChoice::ImportOrCacheOnly {
            model_id,
            local_gguf_source,
        } => {
            let (staged_path, sha256, size_bytes, backup_path) = if let Some(src_path) =
                local_gguf_source
            {
                import_local_gguf_into_boot_cache(&src_path, boot_cache_dir)?
            } else {
                let spec = crate::boot::model::find_boot_model_spec(&model_id)
                    .ok_or_else(|| anyhow::anyhow!("Unknown catalog model slug `{model_id}`"))?;
                let readiness = crate::boot::model::check_model_resource_readiness(
                    Some(spec.id),
                    None,
                    boot_cache_dir,
                );
                if !readiness.model_already_downloaded
                    && readiness.disk_measured
                    && !readiness.disk_ok
                {
                    anyhow::bail!(
                            "Insufficient free disk space to stage `{}` in `{}`: {} MiB free, {} MiB required (includes {} MiB reserve)",
                            spec.file_name,
                            boot_cache_dir.display(),
                            readiness.available_disk_mb,
                            readiness.required_disk_mb,
                            crate::boot::model::GUIDE_MIN_FREE_DISK_RESERVE_MB
                        );
                }
                let path = stage_model_fn(boot_cache_dir.to_path_buf(), spec).await?;
                let digest = crate::boot::model::sha256_file(&path)?;
                let len = std::fs::metadata(&path)?.len();
                (path, digest, len, None)
            };
            let rollback_line = backup_path
                .as_ref()
                .map(|bp| format!("  Rollback backup: {}\n", bp.display()))
                .unwrap_or_default();
            io.say(&format!(
                "Staged & SHA-256-verified local GGUF weights (0 servers started, 0 prompts sent):\n  Path   : {}\n  Size   : {} bytes\n  SHA-256: {}\n{}Next steps:\n  selfware --offline\n  selfware --model {}\n  selfware guide --models",
                staged_path.display(),
                size_bytes,
                sha256,
                rollback_line,
                model_id
            ));
            Ok(ProvisioningExecutionOutcome::ExitCleanly)
        }
        ProvisioningChoice::UseHostedEndpoint { endpoint, model } => {
            crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
                &endpoint,
                config.agent.offline_mode,
            )?;
            if crate::config::endpoint_has_userinfo(&endpoint) {
                return Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
                    "Refusing hosted endpoint URL containing embedded credentials".to_string(),
                )));
            }
            let candidate_key =
                resolve_provisioning_api_key_for_endpoint(config, &endpoint, check_keyring);
            if let Err(transport_err) =
                crate::config::assert_credential_endpoint_safe(&endpoint, candidate_key.is_some())
            {
                return Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
                    transport_err.to_string(),
                )));
            }
            config.endpoint = endpoint;
            config.model = model;
            config
                .sources
                .set("endpoint", crate::config::ConfigSource::AutoConfig);
            config
                .sources
                .set("model", crate::config::ConfigSource::AutoConfig);
            config.resolve_credentials_for_switched_endpoint_with_keyring(check_keyring);
            let effective_key = config.api_key.clone();

            if effective_key.is_none()
                && !crate::config::is_local_endpoint(&config.endpoint)
                && !crate::config::is_keyless_endpoint(&config.endpoint)
            {
                let env_hint = if crate::config::is_openrouter_endpoint(&config.endpoint) {
                    "export SELFWARE_API_KEY=<your-key> (or export OPENROUTER_API_KEY=<your-key>)"
                } else {
                    "export SELFWARE_API_KEY=<your-key>"
                };
                return Err(anyhow::Error::new(crate::errors::SelfwareError::Config(
                    format!(
                        "Hosted provider `{}` (model `{}`) requires an API key, but none is configured (ReadinessEvidenceLevel::Unconfigured / config_written_unverified). Configure credentials first (`{env_hint}` or `selfware config set-key`), then run `selfware llm-doctor`.",
                        crate::config::redact_endpoint(&config.endpoint),
                        config.model,
                    ),
                )));
            }

            let readiness = verify_readiness_fn(
                config.endpoint.clone(),
                config.model.clone(),
                effective_key.as_ref().map(|k| k.expose().to_string()),
            )
            .await;
            if readiness.level != ReadinessEvidenceLevel::FirstTaskVerified
                || !readiness.first_task_verified
            {
                return Err(build_readiness_failure_api_error(
                    "Hosted endpoint",
                    &config.endpoint,
                    &config.model,
                    &readiness,
                ));
            }
            if let Some(served) = readiness.served_model.filter(|s| !s.trim().is_empty()) {
                config.model = served;
            }
            let user_explicit_ctx =
                crate::config::unpack::provenance_is_user_set(config, "context_length");
            let user_explicit_max_tok =
                crate::config::unpack::provenance_is_user_set(config, "max_tokens");
            if !user_explicit_ctx {
                if let Some(v_ctx) = readiness.context_length.filter(|&c| c > 0) {
                    config.context_length = v_ctx;
                    config
                        .sources
                        .set("context_length", crate::config::ConfigSource::AutoConfig);
                    if !user_explicit_max_tok && config.max_tokens > config.context_length / 2 {
                        config.max_tokens = (config.context_length / 2).max(1024);
                        config
                            .sources
                            .set("max_tokens", crate::config::ConfigSource::AutoConfig);
                    }
                }
            }
            config.sync_default_model_profile();

            io.say(&format!(
                "Verified hosted endpoint `{}` (model `{}`, ReadinessEvidenceLevel::FirstTaskVerified). Privacy: prompts and selected workspace context are transmitted over HTTPS to this provider.",
                crate::config::redact_endpoint(&config.endpoint),
                config.model
            ));
            Ok(ProvisioningExecutionOutcome::ContinueSession {
                boot_server_started: false,
            })
        }
        ProvisioningChoice::Cancel => {
            io.say(&format_deterministic_offline_setup_help(config));
            Ok(ProvisioningExecutionOutcome::ExitCleanly)
        }
    }
}

async fn run_live_informed_provisioning_choice(
    config: &mut Config,
) -> Result<ProvisioningExecutionOutcome> {
    let ctx = ProvisioningPromptContext::probe_live(config).await;
    let boot_cache_dir = ctx.boot_cache_dir.clone();
    let mut io = crate::boot::wizard::StdinIo;
    let choice = prompt_informed_provisioning_choice_io(&mut io, &ctx)?;
    execute_informed_provisioning_choice_inner(
        &mut io,
        choice,
        config,
        &boot_cache_dir,
        None,
        true,
        |endpoint, model| async move {
            crate::boot::endpoint_scout::probe_openai_endpoint(
                &endpoint,
                "Existing Local Server",
                crate::boot::endpoint_scout::fallback_env_api_key_for_endpoint(&endpoint)
                    .as_deref()
                    .map(String::as_str),
                Some(&model),
                None,
                None,
                std::time::Duration::from_secs(3),
            )
            .await
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Local server `{}` did not respond to `/v1/models` with a verified non-stub chat model",
                    crate::config::redact_endpoint(&endpoint)
                )
            })
        },
        |cache_dir, spec| async move {
            crate::boot::model::ensure_pinned_model_spec(&cache_dir, spec).await
        },
        |model_id, ctx_len, user_explicit_ctx| async move {
            let url =
                crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
                    Some(&model_id),
                    Some(ctx_len),
                    user_explicit_ctx,
                )
                .await?;
            Ok((
                url,
                crate::boot::model::active_boot_server_kind(),
                crate::boot::model::active_native_boot_server_context(),
            ))
        },
        |endpoint, model, api_key| async move {
            crate::boot::verify_coding_readiness_evidence(
                &endpoint,
                &model,
                api_key.as_deref(),
                std::time::Duration::from_secs(20),
            )
            .await
        },
    )
    .await
}

/// Returns `true` (skip calibration) when:
/// - The command is purely diagnostic (`config show`, `bench`, `doctor`, …).
/// - The user explicitly pointed at a config file (`--config`) — they know
///   what they want.
/// - The loaded config already looks configured (non-default endpoint or model).
///
/// Returns `false` (run calibration) only when the install appears to be
/// completely fresh (bare defaults, no CLI overrides). `autoconfig` and
/// `unpack` run their own calibration in `handle_command` (honoring flags
/// such as `--scan` and `--save`), so startup calibration is skipped for them.
/// Returns `true` for diagnostic, setup, inspection, codegen, editor-server,
/// and `--dry-run` CLI invocations that do not start an interactive/agentic LLM
/// turn and therefore must never auto-start a background local boot server or
/// block on startup `sglang` capability probes before dispatching the subcommand.
pub(crate) fn command_skips_boot_autostart(cli: &Cli) -> bool {
    if cli.validate_config {
        return true;
    }
    match &cli.command {
        Some(
            Commands::Boot { .. }
            | Commands::Guide { .. }
            | Commands::Init { .. }
            | Commands::Config { .. }
            | Commands::Trust { .. }
            | Commands::AutoConfig { .. }
            | Commands::Unpack { .. }
            | Commands::Doctor { .. }
            | Commands::LlmDoctor
            | Commands::Test { .. }
            | Commands::Status
            | Commands::Review { .. }
            | Commands::Garden { .. }
            | Commands::Graph { .. }
            | Commands::Journal { .. }
            | Commands::JournalEntry { .. }
            | Commands::JournalDelete { .. }
            | Commands::Skill { .. }
            | Commands::Mcp { .. }
            | Commands::McpServer
            | Commands::Lsp
            | Commands::State { .. }
            | Commands::Runs { .. }
            | Commands::Resources { .. }
            | Commands::Killswitch { .. }
            | Commands::Tasks { .. }
            | Commands::Agents { .. }
            | Commands::Task { .. }
            | Commands::Engine { .. }
            | Commands::Models { .. }
            | Commands::Mobile { .. }
            | Commands::Access { .. }
            | Commands::Schedule { .. }
            | Commands::Tools { .. }
            | Commands::Tour { .. }
            | Commands::Probe { .. }
            | Commands::Phi { .. },
        ) => true,
        #[cfg(feature = "tui")]
        Some(Commands::Demo { .. }) => true,
        Some(Commands::Workflow { command }) => {
            !matches!(command, args::WorkflowCommands::Run { dry_run: false, .. })
        }
        #[cfg(feature = "self-improvement")]
        Some(Commands::Improve { dry_run: true, .. }) => true,
        #[cfg(feature = "self-improvement")]
        Some(Commands::Evolve(EvolveArgs { dry_run: true, .. })) => true,
        _ => false,
    }
}

fn should_skip_calibration(cli: &Cli, config: &Config) -> bool {
    // Commands that run their own calibration pass in handle_command.
    let is_opt_in = matches!(
        cli.command,
        Some(Commands::AutoConfig { .. } | Commands::Unpack { .. })
    );
    if is_opt_in {
        return true;
    }

    // Diagnostic / read-only / setup commands should never trigger port scans or
    // backend auto-starts.
    let is_diagnostic = matches!(
        cli.command,
        Some(
            Commands::Init { .. }
                | Commands::Config { .. }
                | Commands::Bench { .. }
                | Commands::Doctor { .. }
                | Commands::LlmDoctor
                | Commands::Boot { .. }
                | Commands::Test { .. }
                | Commands::Status
                | Commands::ArtifactHarness { .. }
                | Commands::Review { .. }
                | Commands::Analyze { .. }
                | Commands::Garden { .. }
                | Commands::Graph { .. }
                | Commands::Journal { .. }
                | Commands::JournalEntry { .. }
                | Commands::JournalDelete { .. }
                | Commands::Skill { .. }
                | Commands::Mcp { .. }
                | Commands::State { .. }
                | Commands::Workflow { .. }
                | Commands::Runs { .. }
                | Commands::Resources { .. }
                | Commands::Killswitch { .. }
                | Commands::Tasks { .. }
                | Commands::Agents { .. }
                | Commands::Task { .. }
                | Commands::Trust { .. }
                | Commands::Engine { .. }
                | Commands::Models { .. }
                | Commands::Mobile { .. }
                | Commands::Access { .. }
                | Commands::Schedule { .. }
                | Commands::Guide { .. }
                | Commands::Tools { .. }
                | Commands::Tour { .. }
                | Commands::Probe { .. }
                | Commands::Phi { .. }
        )
    );
    if is_diagnostic || cli.offline || crate::boot::offline_fallback::is_offline_forced(config) {
        return true;
    }

    // User pointed at a specific config file (flag or env) → respect their choice.
    if cli.config.is_some() || std::env::var_os("SELFWARE_CONFIG").is_some() {
        return true;
    }

    // A config file exists on disk — an auto-discovered `./selfware.toml` or the
    // global `~/.config/selfware/config.toml`. Its presence means the user has
    // configured selfware, even if some values happen to equal the built-in
    // defaults. Calibration would port-scan for a local backend and overwrite
    // their endpoint/model, so skip it. (Without this, a project selfware.toml
    // that sets model = the default value is mistaken for a bare install and
    // silently clobbered by a locally-detected backend.)
    let cwd_config_exists = std::path::Path::new("selfware.toml").is_file();
    let global_config_exists = dirs::home_dir()
        .map(|h| h.join(".config/selfware/config.toml").is_file())
        .unwrap_or(false);
    if cwd_config_exists || global_config_exists {
        return true;
    }

    // Config already looks configured (non-default endpoint or model).
    let is_default_endpoint = config.endpoint == crate::config::default_endpoint();
    let is_default_model = config.model == crate::config::default_model();
    if !is_default_endpoint || !is_default_model {
        return true;
    }

    // A remote (non-localhost) endpoint other than the built-in uncalibrated
    // default cannot be calibrated by scanning local ports.
    if !is_default_endpoint && !endpoint_is_local(&config.endpoint) {
        return true;
    }

    // Skip if the user explicitly set endpoint or model via env/CLI even when
    // the value matches the built-in default.
    if config.source_of("endpoint") != crate::config::ConfigSource::Default
        || config.source_of("model") != crate::config::ConfigSource::Default
    {
        return true;
    }

    // Fresh install with bare defaults → allow calibration to run.
    false
}

/// Whether an endpoint URL points at the local machine (calibration only makes
/// sense for a local backend it can port-scan / auto-start).
fn endpoint_is_local(endpoint: &str) -> bool {
    // URL-parsed (the loader's predicate), never a substring match.
    crate::config::is_local_endpoint(endpoint)
}

/// Reject global entry modes that would otherwise swallow subcommands and
/// silently run a different agent surface.
fn artifact_harness_flag_conflict(cli: &Cli) -> Option<&'static str> {
    if matches!(cli.command, Some(Commands::ArtifactHarness { .. })) {
        if cli.prompt.is_some() {
            return Some(
                "-p/--prompt cannot be combined with `artifact-harness`; pass the task as the subcommand's TASK argument",
            );
        }
        if cli.tui {
            return Some(
                "--tui cannot be combined with `artifact-harness`; the artifact harness is a bounded headless command",
            );
        }
        return None;
    }
    if matches!(cli.command, Some(Commands::Orchestrate { .. })) {
        if cli.tui {
            return Some(
                "--tui cannot be combined with `orchestrate`; run `selfware` for the TUI dashboard or omit --tui",
            );
        }
        return None;
    }
    if cli.prompt.is_some()
        && cli.command.is_some()
        && !matches!(
            cli.command,
            Some(Commands::MultiChat { .. } | Commands::Orchestrate { .. })
        )
    {
        return Some(
            "-p/--prompt cannot be combined with a subcommand; pass either `-p <PROMPT>` or a subcommand",
        );
    }
    None
}

/// Whether the `-C/--workdir` "Entering garden" banner may be printed.
///
/// Suppressed in quiet mode and whenever a machine-readable output format is
/// selected: with `--output-format json`/`stream-json`, a decorative banner on
/// stdout precedes the JSON object and breaks `json.load(stdout)`.
fn should_print_garden_banner(quiet: bool, output_format: HeadlessOutputFormat) -> bool {
    if quiet {
        return false;
    }
    !matches!(
        output_format,
        HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
    )
}

/// Whether a specific parsed [`Cli`] command requests machine-readable JSON output
/// (including `--schemas-json`, `--format json`, `--json`, and subcommand JSON flags),
/// in which case the `-C/--workdir` decorative garden banner must be suppressed.
fn cli_subcommand_requests_json(cli: &Cli) -> bool {
    match &cli.command {
        Some(Commands::Access { command }) => access_cmd::access_command_wants_json(command),
        Some(Commands::Engine { command }) => engine_cmd::engine_command_wants_json(command),
        Some(Commands::Models { command }) => engine_cmd::models_command_wants_json(command),
        Some(Commands::Mobile { command }) => mobile_cmd::mobile_command_wants_json(command),
        Some(Commands::Tools(args)) => args.schemas_json || args.verify_batch.is_some(),
        Some(Commands::Probe(args)) => args.json,
        Some(Commands::Boot(BootArgs {
            json,
            schemas_json,
            eval_sim,
            ..
        })) => *json || *schemas_json || *eval_sim,
        Some(Commands::Test { format, .. }) => format.trim().eq_ignore_ascii_case("json"),
        Some(Commands::Graph { format, .. }) => matches!(format, GraphFormat::Json),
        Some(Commands::Review { json, .. }) => *json,
        Some(Commands::Tour { json, .. }) => *json,
        Some(Commands::Guide { command, json, .. }) => {
            *json
                || matches!(
                    command,
                    Some(args::GuideCommands::Enable { json: true, .. })
                )
        }
        Some(Commands::Resources { command, json, .. }) => {
            *json
                || matches!(
                    command,
                    Some(args::ResourcesCommand::Reap { json: true, .. })
                )
        }
        Some(Commands::Phi {
            command:
                args::PhiCommands::Policy {
                    command:
                        args::PhiPolicyCommands::Show { json: true }
                        | args::PhiPolicyCommands::Set { json: true, .. },
                }
                | args::PhiCommands::Project {
                    command:
                        args::PhiProjectCommands::Status { json: true, .. }
                        | args::PhiProjectCommands::Add { json: true, .. }
                        | args::PhiProjectCommands::Milestone { json: true, .. }
                        | args::PhiProjectCommands::Task { json: true, .. }
                        | args::PhiProjectCommands::Tick { json: true, .. },
                },
        }) => true,
        Some(Commands::Config {
            command:
                args::ConfigCommands::Show { json: true }
                | args::ConfigCommands::Validate { json: true }
                | args::ConfigCommands::Path { json: true },
        }) => true,
        Some(Commands::Schedule {
            command:
                args::ScheduleCommands::List { json: true, .. }
                | args::ScheduleCommands::Check { json: true, .. }
                | args::ScheduleCommands::Add { json: true, .. }
                | args::ScheduleCommands::Update { json: true, .. }
                | args::ScheduleCommands::Enable { json: true, .. }
                | args::ScheduleCommands::Disable { json: true, .. }
                | args::ScheduleCommands::Remove { json: true, .. }
                | args::ScheduleCommands::RunDue { json: true, .. }
                | args::ScheduleCommands::Daemon { json: true, .. },
        }) => true,
        Some(Commands::State {
            command:
                args::StateCommands::Show {
                    format: args::StateOutputFormat::Json,
                    ..
                },
        }) => true,
        _ => false,
    }
}

fn should_print_garden_banner_for_cli(cli: &Cli, json_mode_active: bool) -> bool {
    let quiet_conversational_prompt = !cli.verbose
        && cli.command.is_none()
        && cli
            .prompt
            .as_deref()
            .is_some_and(crate::agent::chat_turn::is_pure_chat);
    !json_mode_active
        && !quiet_conversational_prompt
        && should_print_garden_banner(cli.quiet, cli.output_format)
        && !cli_subcommand_requests_json(cli)
}

/// Merge the headless limit flags onto the loaded config.
///
/// A flag only wins when it was actually passed: clap leaves the `Option` at
/// `None` when the flag is absent, and writing that `None` over the config
/// would silently erase budgets set in `selfware.toml` (a TOML-only
/// `max_wall_secs = 60` never applied until this guard was added).
fn apply_cli_limit_overrides(cli: &Cli, config: &mut Config) {
    if let Some(max_turns) = cli.max_turns {
        config.agent.max_iterations = max_turns;
    }
    if let Some(max_budget_tokens) = cli.max_budget_tokens {
        config.agent.max_budget_tokens = Some(max_budget_tokens);
    }
    if let Some(max_wall_secs) = cli.max_wall_secs {
        config.agent.max_wall_secs = Some(max_wall_secs);
    }
    if let Some(max_cost_usd) = cli.max_cost_usd {
        config.agent.max_cost_usd = Some(max_cost_usd);
    }
}

/// Why the interactive TUI cannot launch, or `None` when it can.
///
/// The default no-subcommand launch opens the TUI dashboard, which needs a
/// real terminal on both stdin (keys) and stdout (raw-mode drawing). On a
/// pipe/CI run the previous behavior was to silently exit 0 having done
/// nothing — indistinguishable from success in automation.
// Only the TUI launch path calls this; the unit tests exercise it in every
// feature configuration.
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
fn tui_launch_block_reason(stdin_is_tty: bool, stdout_is_tty: bool) -> Option<&'static str> {
    if stdin_is_tty && stdout_is_tty {
        None
    } else {
        Some("interactive TUI requires a terminal; use -p/--prompt for headless")
    }
}

fn apply_session_model_overrides(cli: &Cli, config: &mut Config) -> Result<()> {
    // ── Global --endpoint override ──
    if let Some(ref endpoint) = cli.endpoint {
        let endpoint = endpoint.trim();
        anyhow::ensure!(
            !endpoint.is_empty(),
            "--endpoint must not be empty — it overrides the `endpoint` key in the configuration"
        );
        if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(endpoint).is_some() {
            anyhow::bail!(
                "Refused link-local, metadata, zone-ID, or nonstandard-loopback SSRF endpoint URL: {}",
                crate::config::redact_endpoint(endpoint)
            );
        }
        config.endpoint = endpoint.to_string();
        config.sources.set(
            "endpoint",
            crate::config::ConfigSource::CliArg("--endpoint".into()),
        );
        crate::config::normalize_legacy_model_override(&config.endpoint, &mut config.model);
        config.resolve_credentials_for_switched_endpoint();
    }

    // ── Global --model override (Claude Code / Codex / Gemini parity) ──
    // Overrides the config `model` key for this session. Long-only on
    // purpose: `-m` stays --mode for existing scripts. Applied before
    // `--profile` so the named session profile overrides the new model's
    // built-in defaults cleanly.
    if let Some(ref model) = cli.model {
        let model = model.trim();
        anyhow::ensure!(
            !model.is_empty(),
            "--model must not be empty — it overrides the `model` key in the configuration"
        );
        config.apply_cli_model_override(model.to_string());
    }

    // ── Apply named configuration profile (if requested) ──
    // `--profile architect|swarm-8|batch-16|batch-32|visual|quick|mobile` applies
    // built-in overrides from `ProfileManager` and records `--profile <name>`
    // provenance for every modified field.
    if let Some(ref profile_name) = cli.profile {
        let pm = crate::profiles::ProfileManager::new();
        match pm.apply_profile(config, profile_name) {
            Ok(()) => {
                config.sync_default_model_profile();
                tracing::info!(
                    "Applied configuration profile '{}' (max_tokens={}, \
                     temperature={})",
                    profile_name,
                    config.max_tokens,
                    config.temperature
                );
            }
            Err(e) => {
                anyhow::bail!(
                    "Unknown --profile '{}': {}. Available profiles: architect, swarm-8, batch-16, batch-32, visual, quick, mobile.",
                    profile_name, e
                );
            }
        }
    }

    if cli.endpoint.is_some() || cli.profile.is_some() || cli.model.is_some() {
        config.validate()?;
    }

    Ok(())
}

/// Decide whether `--autocontinue` should run at startup, given which
/// explicit task/resume arguments are present.
///
/// Auto-resume is an implicit fallback (resume whatever long task was left
/// unfinished after a crash/restart) and must never override explicit intent:
/// a subcommand or `-p` prompt names a concrete task, while `--continue` and
/// `--resume-session` name a concrete session to resume. Returns `false`
/// (suppress auto-resume) when any of them is present, `true` otherwise.
pub(crate) fn autocontinue_should_run(
    has_subcommand: bool,
    has_prompt: bool,
    has_continue_flag: bool,
    has_resume_session: bool,
) -> bool {
    !(has_subcommand || has_prompt || has_continue_flag || has_resume_session)
}

/// Progress emitter for a RESUMED run (`--continue`, `--autocontinue`,
/// `selfware resume`), mirroring the fresh-headless wiring:
/// `stream-json` gets the JSONL emitter on stdout, plain text mode gets the
/// stderr emitter, and quiet / single-object `--output-format json` get none
/// so machine-readable stdout stays clean. A resumed run's execution loop
/// emits the same [`crate::agent::progress::ProgressEvent`]s as a fresh one —
/// without an attached emitter they fired into the no-op default and the
/// resume looked silent (2026-09-22 long-horizon finding).
fn resume_progress_emitter(
    quiet: bool,
    verbose: bool,
    output_format: HeadlessOutputFormat,
) -> Option<ResumeEmitters> {
    use crate::agent::progress::ProgressEmitter;
    let emitter: std::sync::Arc<dyn ProgressEmitter> = match output_format {
        HeadlessOutputFormat::StreamJson => {
            let jsonl = std::sync::Arc::new(headless::JsonlProgressEmitter::new());
            return Some((jsonl.clone(), Some(jsonl)));
        }
        // Structured `kind=…` lines are diagnostics: `--verbose` only. By
        // default the spinner (with the waiting status), the run summary and
        // the failure banner carry what a user needs; the raw lines split
        // the streamed answer mid-line (UX field test, 0.9.0).
        HeadlessOutputFormat::Text if !quiet && verbose => {
            std::sync::Arc::new(crate::agent::progress::StderrProgressEmitter::new())
        }
        _ => return None,
    };
    Some((emitter, None))
}

/// The progress emitter for a resumed run, plus the stream-json writer when
/// that is what it is (its assistant-text half is wired separately).
type ResumeEmitters = (
    std::sync::Arc<dyn crate::agent::progress::ProgressEmitter>,
    Option<std::sync::Arc<headless::JsonlProgressEmitter>>,
);

/// The event emitter for a headless run: the answer capture, fronted in
/// stream-json mode by the writer's assistant-text half so the answer
/// streams live as `text_delta` lines (0.9.1 field finding: IDE clients saw
/// only lifecycle events and no answer until the final result object).
fn answer_event_emitter(
    capture: &headless::AnswerCapture,
    jsonl: Option<&headless::JsonlProgressEmitter>,
) -> std::sync::Arc<dyn crate::agent::tui_events::EventEmitter> {
    let inner = std::sync::Arc::new(capture.emitter());
    match jsonl {
        Some(jsonl) => std::sync::Arc::new(jsonl.text_emitter(inner)),
        None => inner,
    }
}

pub(crate) fn write_headless_line_to<W: std::io::Write>(mut writer: W, line: &str) -> Result<()> {
    writeln!(writer, "{line}").map_err(crate::errors::map_output_io_error)?;
    writer.flush().map_err(crate::errors::map_output_io_error)?;
    Ok(())
}

pub(crate) fn write_headless_stdout_line(line: &str) -> Result<()> {
    let stdout = std::io::stdout();
    write_headless_line_to(stdout.lock(), line)
}

pub(crate) fn session_result_json_with_verification(
    result: &headless::SessionResult,
    grounding: Option<&crate::agent::citation_check::GroundingStatus>,
    verification: Option<&crate::agent::VerificationSummary>,
) -> Option<String> {
    let base = headless::session_result_json(result, grounding)?;
    let line = if let Some(ver) = verification {
        let ver_json = serde_json::to_string(ver).ok()?;
        let head = base.strip_suffix('}')?;
        let sep = if head.ends_with('{') { "" } else { "," };
        format!("{head}{sep}\"verification\":{ver_json}}}")
    } else {
        base
    };
    if line.contains('\n') || line.contains('\r') {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(&line).ok()?;
    Some(line)
}

fn non_git_measured_changed_files(
    agent: &Agent,
    effects: &crate::errors::TaskEffectsTelemetry,
) -> (usize, Vec<String>) {
    let has_hash_baseline =
        agent.last_task_outcome().is_some() || agent.has_workspace_hash_baseline();
    let mut changed: Vec<String> = effects.files_changed_by_hash.clone();
    for entry in &effects.files_changed {
        if entry.ends_with(crate::agent::RESTORED_FILE_NOTE) {
            continue;
        }
        let clean = entry
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim()
            .to_string();
        if clean.is_empty() || changed.iter().any(|c| c == &clean) {
            continue;
        }
        // When a pre-task SHA-256 baseline exists and proves `clean` is back to its
        // exact pre-task bytes on disk, do not count a net-zero edit as changed;
        // otherwise (no baseline captured, or file exceeded hash-baseline caps)
        // include the file-tracker evidence.
        if has_hash_baseline && agent.is_unchanged_in_hash_baseline(&clean) {
            continue;
        }
        changed.push(clean);
    }
    changed.sort();
    changed.dedup();
    let count = if !changed.is_empty() {
        changed.len()
    } else if !has_hash_baseline && effects.filesystem_mutations_observed > 0 {
        effects.filesystem_mutations_observed
    } else {
        0
    };
    (count, changed)
}

fn session_result_json_with_non_git_effects(
    base_line: String,
    effects: &crate::errors::TaskEffectsTelemetry,
    measured_files: &[String],
) -> Option<String> {
    if effects.git_diff_available {
        return Some(base_line);
    }
    let extra = serde_json::json!({
        "git_diff_available": false,
        "git_baseline_status": effects.git_baseline_status,
        "git_patch_bytes": serde_json::Value::Null,
        "git_patch_lines": serde_json::Value::Null,
        "files_changed_by_hash": measured_files,
        "filesystem_mutations_observed": effects.filesystem_mutations_observed,
    });
    let extra_str = serde_json::to_string(&extra).ok()?;
    let extra_inner = extra_str.strip_prefix('{')?.strip_suffix('}')?;
    let head = base_line.strip_suffix('}')?;
    let sep = if head.ends_with('{') { "" } else { "," };
    let line = format!("{head}{sep}{extra_inner}}}");
    if line.contains('\n') || line.contains('\r') {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(&line).ok()?;
    Some(line)
}

fn classify_execution_failure_category(
    agent: &Agent,
    run_result: &Result<()>,
    stop_reason: &str,
) -> Option<&'static str> {
    let is_clean = run_result.is_ok()
        && agent
            .last_run_failure_mode()
            .is_none_or(|fm| fm.kind.is_nonfailure());
    if is_clean {
        return None;
    }
    let combined = format!(
        "{} | {} | {}",
        stop_reason,
        agent
            .last_run_failure_mode()
            .map(|fm| format!("{}: {}", fm.kind.tag(), fm.evidence))
            .unwrap_or_default(),
        agent.last_call_error_text().unwrap_or("")
    )
    .to_ascii_lowercase();

    let is_timeout = combined.contains("timeout")
        || combined.contains("timed out")
        || combined.contains("wall-clock")
        || combined.contains("deadline");
    if !agent.backend_changes().is_empty() && is_timeout {
        return Some("fallback_followed_by_timeout");
    }
    if agent.client_saw_unreachable_connect()
        || crate::boot::endpoint_scout::is_endpoint_down_error(&combined)
        || combined.contains("connection refused")
        || combined.contains("dns error")
        || combined.contains("failed to connect")
        || combined.contains("tls handshake")
        || combined.contains("unreachable")
    {
        return Some("unreachable_endpoint");
    }
    if is_timeout {
        if agent.requested_model_turns_completed() == 0 && agent.turn_attributions().is_empty() {
            return Some("slow_prefill");
        }
        return Some("generation_timeout");
    }
    if combined.contains("unsupportedcapability:") {
        return Some("capability_refusal");
    }
    if combined.contains("tool")
        && (combined.contains("failed")
            || combined.contains("invalid")
            || combined.contains("safety")
            || combined.contains("denied")
            || combined.contains("schema"))
    {
        return Some("tool_failure");
    }
    Some("controller_failure")
}

fn session_result_json_with_execution_truth(
    base_line: String,
    agent: &Agent,
    run_result: &Result<()>,
    session: &headless::SessionResult,
) -> Option<String> {
    let requested_model = agent.requested_model().to_string();
    let actual_model = agent.actual_runtime_model();
    let requested_turns = agent.requested_model_turns_completed();
    let backend_changes = agent.backend_changes();
    let has_fallback = !backend_changes.is_empty();
    let all_fallbacks_approved = has_fallback && {
        match crate::boot::offline_fallback::HostFallbackApprovalStore::active_host_store() {
            Ok(store) => {
                let mut seen_ids = std::collections::BTreeSet::new();
                backend_changes.iter().all(|ev| {
                    store.verify_consumed_event(ev, Some(&session.session_id), &mut seen_ids)
                })
            }
            Err(_) => false,
        }
    };
    let fallback_classification = if !has_fallback {
        "none"
    } else if all_fallbacks_approved {
        "approved_digest_bound_fallback"
    } else {
        "unapproved_fallback"
    };
    let failure_cat = classify_execution_failure_category(agent, run_result, &session.stop_reason);
    let is_capability_refusal = failure_cat == Some("capability_refusal");
    let host_assisted = agent.is_host_assisted();
    let eval_validity = if is_capability_refusal {
        "capability_refusal_not_coding_tier"
    } else if requested_turns == 0 {
        "integration_aborted_not_model_eval"
    } else if has_fallback && !all_fallbacks_approved {
        "invalid_unapproved_fallback"
    } else if has_fallback {
        "contaminated_by_approved_fallback"
    } else if host_assisted {
        "host_assisted_not_independent_model_eval"
    } else {
        "valid_model_eval"
    };
    let independent_model_capability = eval_validity == "valid_model_eval" && !host_assisted;
    let readback_verified = agent.post_mutation_readback_verified();
    let project_tests_status = agent.project_tests_status();
    let mutation_receipts = agent.reconciled_mutation_receipts();

    let mut map = serde_json::Map::new();
    map.insert(
        "requested_model".to_string(),
        serde_json::Value::String(requested_model.clone()),
    );
    map.insert(
        "actual_model".to_string(),
        serde_json::Value::String(actual_model),
    );
    map.insert(
        "requested_model_turns_completed".to_string(),
        serde_json::json!(requested_turns),
    );
    map.insert(
        "eval_validity".to_string(),
        serde_json::Value::String(eval_validity.to_string()),
    );
    map.insert(
        "host_assisted".to_string(),
        serde_json::Value::Bool(host_assisted),
    );
    map.insert(
        "independent_model_capability".to_string(),
        serde_json::Value::Bool(independent_model_capability),
    );
    if !agent.host_assistance_reasons().is_empty() {
        map.insert(
            "host_assistance_reasons".to_string(),
            serde_json::json!(agent.host_assistance_reasons()),
        );
    }
    map.insert(
        "fallback_classification".to_string(),
        serde_json::Value::String(fallback_classification.to_string()),
    );
    if let Some(cat) = failure_cat {
        map.insert(
            "execution_failure_category".to_string(),
            serde_json::Value::String(cat.to_string()),
        );
    }
    if is_capability_refusal {
        map.insert(
            "capability_refusal".to_string(),
            serde_json::json!({
                "refused": true,
                "model": requested_model,
                "reason": "multifile_or_open_ended_code_edit",
                "recommended_model": "lfm3",
                "route_commands": [
                    "selfware guide --use lfm3",
                    "selfware --model lfm3"
                ]
            }),
        );
    }
    if !agent.turn_attributions().is_empty() {
        if let Ok(v) = serde_json::to_value(agent.turn_attributions()) {
            map.insert("turn_attributions".to_string(), v);
        }
    }
    map.insert(
        "readback_verified".to_string(),
        serde_json::Value::Bool(readback_verified),
    );
    map.insert(
        "project_tests_status".to_string(),
        serde_json::Value::String(project_tests_status.to_string()),
    );
    map.insert(
        "checkpoint_filesystem_reconciled".to_string(),
        serde_json::Value::Bool(true),
    );
    if !mutation_receipts.is_empty() {
        if let Ok(v) = serde_json::to_value(mutation_receipts) {
            map.insert("mutation_receipts".to_string(), v);
        }
    }

    let extra_str = serde_json::to_string(&serde_json::Value::Object(map)).ok()?;
    let extra_inner = extra_str.strip_prefix('{')?.strip_suffix('}')?;
    if extra_inner.is_empty() {
        return Some(base_line);
    }
    let head = base_line.strip_suffix('}')?;
    let sep = if head.ends_with('{') { "" } else { "," };
    let line = format!("{head}{sep}{extra_inner}}}");
    if line.contains('\n') || line.contains('\r') {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(&line).ok()?;
    Some(line)
}

pub(crate) fn emit_structured_result_to<W: std::io::Write>(
    writer: W,
    agent: &Agent,
    run_result: &Result<()>,
    duration_ms: u64,
    answer: Option<String>,
    baseline: &headless::PatchBaseline,
) -> Result<Option<String>> {
    let _ = headless::emit_result;
    let effects = agent
        .last_task_outcome()
        .cloned()
        .unwrap_or_else(|| agent.task_effects_telemetry(Some(run_result)));
    let (_, measured_files) = non_git_measured_changed_files(agent, &effects);
    let result = build_session_result(agent, run_result, duration_ms, answer, baseline);
    let ver_summary = agent.verification_summary();
    let line = session_result_json_with_verification(
        &result,
        agent.grounding_status().as_ref(),
        ver_summary.as_ref(),
    )
    .and_then(|l| session_result_json_with_non_git_effects(l, &effects, &measured_files))
    .and_then(|l| session_result_json_with_execution_truth(l, agent, run_result, &result))
    .ok_or_else(|| anyhow::anyhow!("failed to serialize headless structured session result"))?;
    write_headless_line_to(writer, &line)?;
    if run_result.is_err() {
        crate::mark_failure_reported();
    }
    Ok(Some(line))
}

/// Emit the final structured result object (`--output-format json` /
/// `stream-json`) for an agent run. The ONE emitter shared by fresh runs
/// (`-p`, `run`) and resumed runs (`resume <id>`, `--continue`,
/// `--autocontinue`), so every path reports the same keys, an `exit_status`
/// equal to the process exit code, and `grounding` when present. Returns
/// the emitted line and propagates stdout write/flush failures.
fn emit_structured_result(
    agent: &Agent,
    run_result: &Result<()>,
    duration_ms: u64,
    answer: Option<String>,
    baseline: &headless::PatchBaseline,
) -> Result<Option<String>> {
    let stdout = std::io::stdout();
    emit_structured_result_to(
        stdout.lock(),
        agent,
        run_result,
        duration_ms,
        answer,
        baseline,
    )
}

/// Continue a resumed agent to completion and report it like a fresh run:
/// the progress emitter, the answer capture, the human summary (text
/// formats) and the final structured result (json / stream-json). Shared by
/// `resume <id>`, `--continue` and `--autocontinue`.
///
/// 0.8.2 validation D8: `--output-format stream-json resume <id>` ended with
/// `task_failed` and no result object (no exit_status, no grounding).
async fn run_resumed_agent(
    mut agent: Agent,
    quiet: bool,
    output_format: HeadlessOutputFormat,
) -> Result<()> {
    let start = std::time::Instant::now();
    let mut jsonl = None;
    if let Some((emitter, stream)) =
        resume_progress_emitter(quiet, crate::output::is_verbose(), output_format)
    {
        agent = agent.with_progress_emitter(emitter);
        jsonl = stream;
    }
    let answer_capture = headless::AnswerCapture::new();
    agent = agent.with_event_emitter(answer_event_emitter(&answer_capture, jsonl.as_deref()));
    let baseline = patch_baseline_for(output_format);
    let run_result = agent.continue_execution().await;
    if let Some(jsonl) = &jsonl {
        jsonl.flush_text();
    }
    let emit_res = finish_resumed_run(
        &agent,
        &run_result,
        start.elapsed().as_millis() as u64,
        answer_capture.take(),
        quiet,
        output_format,
        &baseline,
    );
    let stream_io_err = jsonl.as_ref().and_then(|j| j.take_io_error().err());
    if let Err(write_err) = emit_res {
        if run_result.is_ok() {
            return Err(write_err);
        }
    }
    if let Some(io_err) = stream_io_err {
        if run_result.is_ok() {
            return Err(io_err);
        }
    }
    run_result
}

/// Report a finished resumed run: the human summary for text formats, the
/// shared structured result for json / stream-json. Returns the structured
/// line when one was emitted.
fn finish_resumed_run(
    agent: &Agent,
    run_result: &Result<()>,
    duration_ms: u64,
    answer: Option<String>,
    quiet: bool,
    output_format: HeadlessOutputFormat,
    baseline: &headless::PatchBaseline,
) -> Result<Option<String>> {
    print_resume_run_summary(agent, run_result, quiet, output_format)?;
    if is_structured_format(output_format) {
        emit_structured_result(agent, run_result, duration_ms, answer, baseline)
    } else {
        Ok(None)
    }
}

/// The task-start working-tree snapshot the structured result's patch is
/// measured against. Only json / stream-json report a patch, so text runs
/// skip the git work.
fn patch_baseline_for(output_format: HeadlessOutputFormat) -> headless::PatchBaseline {
    if is_structured_format(output_format) {
        headless::PatchBaseline::capture()
    } else {
        headless::PatchBaseline::none()
    }
}

fn is_structured_format(output_format: HeadlessOutputFormat) -> bool {
    matches!(
        output_format,
        HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
    )
}

/// Map a follow-up [`crate::boot::env_doctor::EndpointDiagnostic`] to an honest
/// `(error_kind, root_cause)` pair (`AGENTS.md` Rule 3), never reporting
/// `"endpoint_unreachable"` when the server actually responded with an auth,
/// stub, or model-mismatch error, and never emitting contradictory
/// `"Root cause: healthy"` text when a follow-up probe recovered after a
/// transient failure.
pub(crate) fn classify_preflight_endpoint_diagnostic(
    diag: &crate::boot::env_doctor::EndpointDiagnostic,
) -> (&'static str, &'static str) {
    use crate::boot::env_doctor::EndpointFailureClass;
    match diag.failure_class {
        EndpointFailureClass::Healthy => {
            ("endpoint_preflight_failed", "transient_preflight_failure")
        }
        EndpointFailureClass::StubNotNeural => {
            ("endpoint_stub_not_neural", diag.failure_class.as_str())
        }
        EndpointFailureClass::AuthUnauthorized => {
            ("endpoint_auth_error", diag.failure_class.as_str())
        }
        EndpointFailureClass::ModelMismatch => {
            ("endpoint_model_mismatch", diag.failure_class.as_str())
        }
        _ if !diag.reachable => ("endpoint_unreachable", diag.failure_class.as_str()),
        EndpointFailureClass::MissingV1Path404 => {
            ("endpoint_missing_v1_path", diag.failure_class.as_str())
        }
        EndpointFailureClass::RateLimited429 => {
            ("endpoint_rate_limited", diag.failure_class.as_str())
        }
        EndpointFailureClass::TunnelBadGateway5xx => {
            ("endpoint_bad_gateway", diag.failure_class.as_str())
        }
        EndpointFailureClass::HtmlInterstitial => {
            ("endpoint_html_interstitial", diag.failure_class.as_str())
        }
        EndpointFailureClass::ProxyLocalhostTrap => {
            ("endpoint_proxy_trap", diag.failure_class.as_str())
        }
        EndpointFailureClass::TlsOrCertError => ("endpoint_tls_error", diag.failure_class.as_str()),
        EndpointFailureClass::ConnectionRefused | EndpointFailureClass::DnsOrNetworkUnreachable => {
            ("endpoint_unreachable", diag.failure_class.as_str())
        }
        EndpointFailureClass::Unknown => ("endpoint_preflight_failed", diag.failure_class.as_str()),
    }
}

pub(crate) fn format_preflight_endpoint_error(
    err: &impl std::fmt::Display,
    diag: &crate::boot::env_doctor::EndpointDiagnostic,
) -> String {
    let (_, root_cause) = classify_preflight_endpoint_diagnostic(diag);
    let root_detail =
        if diag.failure_class == crate::boot::env_doctor::EndpointFailureClass::Healthy {
            format!(
                "initial preflight failed, follow-up probe succeeded: {}",
                diag.detail
            )
        } else {
            diag.detail.clone()
        };
    format!(
        "{err}\nRoot cause: {root_cause} ({root_detail})\nRemediation: run `selfware guide --use lfm3 --yes` or `selfware boot --auto` to provision local inference, or `selfware llm-doctor` to diagnose."
    )
}

pub(crate) fn cold_offline_fallback_unready_notice(
    config: &Config,
    primary_err_text: &str,
) -> Option<String> {
    cold_offline_fallback_unready_notice_with_cache(
        config,
        primary_err_text,
        crate::boot::offline_fallback::has_cached_offline_gguf_for_host(),
        &crate::boot::model::boot_dir(),
    )
}

fn cold_offline_fallback_unready_notice_with_cache(
    config: &Config,
    primary_err_text: &str,
    has_cached_gguf: bool,
    cache_dir: &std::path::Path,
) -> Option<String> {
    if !crate::boot::offline_fallback::is_explicit_offline_fallback_allowed_for_endpoint(config)
        || !crate::boot::offline_fallback::is_offline_connectivity_error(primary_err_text)
        || has_cached_gguf
    {
        return None;
    }
    Some(format!(
        "`--allow-offline-fallback` was requested, but no verified offline FunctionGemma GGUF is cached in `{}` (headless preflight does not download models automatically). Provision it with `selfware models download gemma --yes` or `selfware boot --auto`, or point `SELFWARE_BOOT_DIR` to an existing cache.",
        cache_dir.display()
    ))
}

async fn emit_preflight_endpoint_failure(config: &Config, err: anyhow::Error) -> Result<()> {
    let diag = crate::boot::env_doctor::diagnose_endpoint_live(
        &config.endpoint,
        Some(&config.model),
        config.api_key.as_ref().map(|k| k.expose()),
        false,
        std::time::Duration::from_millis(1200),
    )
    .await;
    let (error_kind, root_cause) = classify_preflight_endpoint_diagnostic(&diag);
    let err_text = format!("{err:#}");
    let cold_fallback_notice = cold_offline_fallback_unready_notice(config, &err_text);
    let mut remediation = vec![
        "selfware guide --use lfm3 --yes",
        "selfware boot --auto",
        "selfware llm-doctor",
    ];
    if cold_fallback_notice.is_some() {
        remediation.insert(0, "selfware models download gemma --yes");
    }
    if crate::output::is_json_mode() {
        let mut payload = serde_json::json!({
            "status": "error",
            "error_kind": error_kind,
            "endpoint": diag.endpoint,
            "model": config.model,
            "root_cause": root_cause,
            "detail": diag.detail,
            "message": err.to_string(),
            "remediation": remediation,
            "doctor_remediation": diag.remediation,
        });
        if let (Some(obj), Some(notice)) =
            (payload.as_object_mut(), cold_fallback_notice.as_deref())
        {
            obj.insert(
                "offline_fallback_notice".to_string(),
                serde_json::Value::String(notice.to_string()),
            );
        }
        println!("{payload}");
        crate::mark_failure_reported();
    }
    let mut formatted_msg = format_preflight_endpoint_error(&err, &diag);
    if let Some(notice) = cold_fallback_notice {
        formatted_msg.push_str("\nOffline fallback: ");
        formatted_msg.push_str(&notice);
    }
    let clean_msg = formatted_msg
        .strip_prefix("API error: Network error: ")
        .or_else(|| formatted_msg.strip_prefix("Network error: "))
        .unwrap_or(&formatted_msg)
        .to_string();
    Err(anyhow::Error::new(crate::errors::SelfwareError::Api(
        crate::errors::ApiError::Network(clean_msg),
    )))
}

/// Fail a headless run before it starts when nothing is listening on the
/// configured endpoint. These are the unattended entry points (systemd timers,
/// CI, batch files), where a dead local backend otherwise costs five streaming
/// retries per turn and reports a "Network error" that never names the
/// endpoint.
///
/// The advisory goes to stderr: structured modes reserve stdout for the JSON
/// result, so a human-oriented line there would corrupt it.
pub(crate) async fn preflight_llm_endpoint(config: &Config) -> Result<()> {
    if crate::boot::offline_fallback::is_offline_forced(config) {
        if let Err(offline_err) =
            crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
                &config.endpoint,
                config.agent.offline_mode,
            )
        {
            if config.source_of("endpoint") == crate::config::ConfigSource::Default
                && crate::boot::offline_fallback::has_cached_offline_gguf_for_host()
            {
                return Ok(());
            }
            return Err(offline_err);
        }
    }
    let preflight = match crate::llm_doctor::preflight_endpoint(config).await {
        Ok(preflight) => preflight,
        Err(err) => return emit_preflight_endpoint_failure(config, err).await,
    };
    if let Some(skip_note) = preflight.skip_notice(config) {
        eprintln!("{skip_note}");
    }
    if let Some(advisory) = preflight.advisory(config) {
        eprintln!("{advisory}");
    }
    Ok(())
}

#[allow(dead_code)]
fn env_flag_truthy(name: &str) -> bool {
    std::env::var(name).ok().is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

#[allow(dead_code)]
pub(crate) fn endpoint_scout_opted_in() -> bool {
    env_flag_truthy("SELFWARE_FUNCTIONGEMMA_SCOUT") || env_flag_truthy("SELFWARE_ENDPOINT_FALLBACK")
}

#[allow(dead_code)]
pub(crate) fn apply_scouted_endpoint_to_config(
    config: &mut Config,
    scouted: &crate::boot::endpoint_scout::ScoutedEndpoint,
) {
    let defaults = Config::default();
    let user_explicit_ctx = crate::config::unpack::provenance_is_user_set(config, "context_length");
    let user_explicit_max_tok = crate::config::unpack::provenance_is_user_set(config, "max_tokens");
    let live_ctx = scouted.context_length.filter(|&c| c > 0);
    let matched = crate::config::match_profile(&scouted.model);
    let mut profile = if let Some(existing) = scouted
        .profile_name
        .as_deref()
        .and_then(|name| config.models.get(name))
        .cloned()
    {
        let mut p = existing;
        p.endpoint = scouted.endpoint.clone();
        p.model = scouted.model.clone();
        if let Some(ctx) = live_ctx {
            p.context_length = ctx;
        } else {
            p.context_length = crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH;
        }
        if (!user_explicit_max_tok || live_ctx.is_none()) && p.max_tokens > p.context_length / 2 {
            p.max_tokens = (p.context_length / 2).max(1024);
        }
        let has_nonempty_key = p
            .api_key
            .as_ref()
            .is_some_and(|k| !k.expose().trim().is_empty());
        if !has_nonempty_key {
            p.api_key =
                crate::boot::endpoint_scout::fallback_env_api_key_for_endpoint(&scouted.endpoint)
                    .map(|z| crate::config::RedactedString::new(z.as_str()));
        }
        p
    } else {
        let context_length = live_ctx.unwrap_or(crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH);
        let max_tokens = matched
            .as_ref()
            .and_then(|p| p.max_tokens)
            .unwrap_or(8192)
            .min(context_length / 2)
            .max(1024);
        let temperature = matched
            .as_ref()
            .and_then(|p| p.temperature)
            .unwrap_or(defaults.temperature);
        let native_function_calling = matched.and_then(|p| p.native_function_calling);
        let api_key =
            crate::boot::endpoint_scout::fallback_env_api_key_for_endpoint(&scouted.endpoint)
                .map(|z| crate::config::RedactedString::new(z.as_str()));
        crate::config::ModelProfile {
            endpoint: scouted.endpoint.clone(),
            model: scouted.model.clone(),
            api_key,
            max_tokens,
            temperature,
            context_length,
            modalities: vec!["text".to_string()],
            extra_body: None,
            native_function_calling,
            max_retries: None,
            response_timeout_floor_secs: None,
        }
    };

    if user_explicit_ctx && live_ctx.is_some() {
        profile.context_length = config.context_length;
    }
    if user_explicit_max_tok {
        profile.max_tokens = config.max_tokens;
    }
    if live_ctx.is_none() && profile.max_tokens > profile.context_length / 2 {
        profile.max_tokens = (profile.context_length / 2).max(1024);
    }

    config.endpoint = profile.endpoint.clone();
    config.model = profile.model.clone();
    if profile.api_key.is_some() {
        config.api_key = profile.api_key.clone();
    } else {
        config.resolve_credentials_for_switched_endpoint();
        profile.api_key = config.api_key.clone();
    }
    config.max_tokens = profile.max_tokens;
    config.temperature = profile.temperature;
    config.context_length = profile.context_length;
    config
        .sources
        .set("endpoint", crate::config::ConfigSource::AutoConfig);
    config
        .sources
        .set("model", crate::config::ConfigSource::AutoConfig);
    if live_ctx.is_none() {
        config
            .sources
            .set("context_length", crate::config::ConfigSource::Default);
    } else if !user_explicit_ctx {
        config
            .sources
            .set("context_length", crate::config::ConfigSource::AutoConfig);
    }
    config.extra_body = profile.extra_body.clone();
    config.agent.native_function_calling =
        profile.effective_native_function_calling(config.agent.native_function_calling);
    if let Some(ref name) = scouted.profile_name {
        if config.models.contains_key(name) {
            config.models.insert(name.clone(), profile.clone());
        }
    }
    config.models.insert("default".to_string(), profile);
    crate::token_count::set_configured_model(&config.model);
}

/// Day-0 headless preflight (`P1.1`):
/// - When `--offline` / `SELFWARE_OFFLINE=1` (`is_offline_forced`) is active, enforces
///   zero non-loopback egress (letting `Agent::new` activate `OfflineFallbackController`
///   when a cached local GGUF exists).
/// - When `--allow-offline-fallback` (`is_explicit_offline_fallback_opt_in`) is explicitly
///   active and the primary endpoint fails preflight with a connectivity error, returns
///   `Ok(true)` if a verified local offline GGUF is cached so the caller immediately
///   activates `OfflineFallbackController` on `Agent` and records a structured
///   [`crate::boot::offline_fallback::BackendChangeEvent`].
/// - Otherwise NEVER silently switches backends in headless runs! Fails closed honestly.
pub(crate) async fn preflight_or_rescue_llm_endpoint_with_fallback_intent(
    config: &mut Config,
    quiet: bool,
) -> Result<bool> {
    if crate::boot::offline_fallback::is_offline_forced(config) {
        if let Err(offline_err) =
            crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
                &config.endpoint,
                config.agent.offline_mode,
            )
        {
            if config.source_of("endpoint") == crate::config::ConfigSource::Default
                && crate::boot::offline_fallback::has_cached_offline_gguf_for_host()
            {
                return Ok(false);
            }
            return Err(offline_err);
        }
        if crate::boot::offline_fallback::is_offline_loopback_url(&config.endpoint)
            && config.source_of("model") == crate::config::ConfigSource::Default
        {
            if let Some(scouted) = crate::boot::endpoint_scout::probe_openai_endpoint_observed(
                &config.endpoint,
                "Offline Loopback Endpoint",
                config.api_key.as_ref().map(|k| k.expose()),
                None,
                None,
                None,
                std::time::Duration::from_millis(1500),
                None,
            )
            .await
            {
                let served_lower = scouted.model.to_ascii_lowercase();
                if served_lower.contains("functiongemma")
                    || served_lower == "boot-assistant"
                    || served_lower.contains("lfm3")
                    || served_lower.contains("bonsai")
                    || served_lower.contains("inkling")
                {
                    config.apply_cli_model_override(scouted.model);
                    apply_offline_local_model_runtime_guards(config);
                }
            }
        }
        // When an explicit custom loopback URL is configured under `--offline`
        // (i.e. NOT the default/boot-managed endpoint where `Agent::new` starts
        // an in-process offline server), run fast preflight so a dead loopback
        // port fails in ~1.5s instead of hanging 90s+ in streaming retries.
        let uses_inprocess_offline_gguf = (config.source_of("endpoint")
            == crate::config::ConfigSource::Default
            || crate::boot::model::is_boot_server_endpoint(&config.endpoint))
            && crate::boot::offline_fallback::has_cached_offline_gguf_for_host();
        if uses_inprocess_offline_gguf {
            return Ok(false);
        }
    }
    let primary_err = match crate::llm_doctor::preflight_endpoint(config).await {
        Ok(preflight) => {
            if !quiet {
                if let Some(skip_note) = preflight.skip_notice(config) {
                    eprintln!("{skip_note}");
                }
            }
            if let Some(advisory) = preflight.advisory(config) {
                eprintln!("{advisory}");
            }
            return Ok(false);
        }
        Err(err) => err,
    };

    let err_text = format!("{primary_err:#}");
    if crate::boot::offline_fallback::is_explicit_offline_fallback_allowed_for_endpoint(config)
        && crate::boot::offline_fallback::is_offline_connectivity_error(&err_text)
        && crate::boot::offline_fallback::has_cached_offline_gguf_for_host()
    {
        if !quiet {
            eprintln!(
                "Primary endpoint `{}` unreachable ({primary_err}); `--allow-offline-fallback` active -- switching to local zero-egress FunctionGemma 270M neural fallback.",
                crate::config::redact_endpoint(&config.endpoint),
            );
        }
        return Ok(true);
    }

    if env_flag_truthy("SELFWARE_ENDPOINT_FALLBACK")
        && ["SELFWARE_FALLBACK_ENDPOINT", "SELFWARE_LOCAL_ENDPOINT"]
            .iter()
            .any(|k| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty()))
    {
        let report = crate::boot::endpoint_scout::scout_and_select_endpoint(config, true).await;
        if let Some(chosen) = report
            .selected()
            .filter(|c| c.provider.starts_with("Env ("))
            .cloned()
        {
            apply_scouted_endpoint_to_config(config, &chosen);
            if !quiet {
                eprintln!(
                    "Day-0 endpoint rescue: `{}` unreachable ({primary_err}); switched to explicit fallback `{}` (`{}`)",
                    crate::config::redact_endpoint(&report.failed_endpoint),
                    crate::config::redact_endpoint(&config.endpoint),
                    config.model,
                );
            }
            if let Ok(preflight) = crate::llm_doctor::preflight_endpoint(config).await {
                if preflight.is_verified() {
                    if let Some(advisory) = preflight.advisory(config) {
                        eprintln!("{advisory}");
                    }
                    return Ok(false);
                }
            }
        }
    }

    emit_preflight_endpoint_failure(config, primary_err).await?;
    Ok(false)
}

#[allow(dead_code)]
pub(crate) async fn preflight_or_rescue_llm_endpoint(
    config: &mut Config,
    quiet: bool,
) -> Result<()> {
    let _ = preflight_or_rescue_llm_endpoint_with_fallback_intent(config, quiet).await?;
    Ok(())
}

/// Print the end-of-run summary for a resumed run — the same block a fresh
/// headless run prints. The iteration figure is chain-wide
/// (`chain_run_summary`): token/cost totals, the budget caps, and the
/// files-changed list already accumulate across segments via the checkpoint
/// restore, and the per-segment loop counter alone would under-report a
/// resumed task's work. Suppressed in quiet mode and in machine-readable
/// output formats, exactly like the fresh-run summary.
fn print_resume_run_summary(
    agent: &Agent,
    run_result: &Result<()>,
    quiet: bool,
    output_format: HeadlessOutputFormat,
) -> Result<()> {
    if quiet
        || matches!(
            output_format,
            HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
        )
    {
        return Ok(());
    }
    write_headless_stdout_line(&crate::output::hyperlink::linkify_for_terminal(
        &render_text_run_summary_for_agent(agent, &agent.chain_run_summary(), run_result),
    ))?;
    if let Err(e) = run_result {
        report_text_run_error(agent, e);
    }
    Ok(())
}

/// Canonical, absolute identity of the current workspace, used by
/// `--autocontinue` to match a checkpoint's recorded `project_root`.
///
/// Mirrors how `TaskCheckpoint::new` records the identity (both canonicalize),
/// so two processes in the same physical directory — even reached via a
/// symlink — produce the same string, and a different directory always
/// produces a different one. A checkpoint from another workspace is never
/// auto-resumed.
fn current_workspace_identity() -> Result<String> {
    let cwd = std::env::current_dir()?;
    let canonical = cwd.canonicalize().unwrap_or(cwd);
    Ok(canonical.to_string_lossy().into_owned())
}

/// Resume a named session for the CLI run paths, or BAIL instead of silently
/// continuing with a fresh EMPTY session.
///
/// `--resume-session` explicitly asks to continue a specific conversation.
/// Previously a typo'd (or purged) name printed "Failed to resume session" and
/// then ran the task/chat on an empty context — burning a full run on a
/// session that never existed. Named-chat resume now fails closed, mirroring
/// the task-resume path (missing checkpoint = hard error). When the session
/// exists and loads, behaviour is unchanged: the resume is announced (when
/// `announce`) and the run proceeds with the restored messages.
///
/// The session-not-found vs load-failure distinction is mirrored from the
/// chat store, which strings a missing file as "Chat '<name>' not found"
/// (`fs::read` context) and everything else (corrupt / undecryptable /
/// malformed JSON) as a load error. Both bail, with different diagnostics.
fn resume_named_session_or_bail(
    resume: impl FnOnce() -> anyhow::Result<usize>,
    session_name: &str,
    announce: bool,
) -> Result<()> {
    match resume() {
        Ok(msg_count) => {
            if announce {
                println!(
                    "▶ Resumed session '{}' ({} messages)",
                    session_name, msg_count
                );
            }
            Ok(())
        }
        Err(e) => {
            let detail = crate::observability::telemetry::redact_secrets(&e.to_string());
            if detail.contains("not found") {
                anyhow::bail!(
                    "cannot resume session '{}': it does not exist ({}) — \
                     refusing to start with an empty session",
                    session_name,
                    detail
                );
            }
            anyhow::bail!(
                "cannot resume session '{}': load failed ({})",
                session_name,
                detail
            );
        }
    }
}

fn raw_args_detect_subcommand<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        let s = arg.as_ref().to_string_lossy();
        if s == "--" {
            break;
        }
        if matches!(
            s.as_ref(),
            "-p" | "--prompt"
                | "-c"
                | "--config"
                | "-C"
                | "--workdir"
                | "-m"
                | "--mode"
                | "--endpoint"
                | "--model"
                | "--sandbox-image"
                | "--theme"
                | "--max-turns"
                | "--max-iterations"
                | "--max-budget-tokens"
                | "--max-wall-secs"
                | "--max-cost-usd"
                | "--resume-session"
                | "--output-format"
                | "--profile"
                | "--format"
        ) {
            let _ = iter.next();
            continue;
        }
        if s.starts_with('-') {
            continue;
        }
        return Some(s.into_owned());
    }
    None
}

fn raw_args_scan_json_flags<I, S>(args: I) -> (bool, Option<HeadlessOutputFormat>)
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let collected: Vec<std::ffi::OsString> = args
        .into_iter()
        .map(|a| a.as_ref().to_os_string())
        .collect();
    let is_graph_subcmd = raw_args_detect_subcommand(&collected).as_deref() == Some("graph");

    let mut wants_json = false;
    let mut headless_fmt: Option<HeadlessOutputFormat> = None;
    let mut iter = collected.iter().skip(1);
    while let Some(arg) = iter.next() {
        let s = arg.to_string_lossy();
        if s == "--" {
            break;
        }
        if s == "--schemas-json" {
            wants_json = true;
            continue;
        }
        if s == "--json" || s == "--output-format=json" {
            wants_json = true;
            if headless_fmt != Some(HeadlessOutputFormat::StreamJson) {
                headless_fmt = Some(HeadlessOutputFormat::Json);
            }
            continue;
        }
        if s == "--output-format=stream-json" {
            wants_json = true;
            headless_fmt = Some(HeadlessOutputFormat::StreamJson);
            continue;
        }
        if !is_graph_subcmd {
            if s.eq_ignore_ascii_case("--format=json") {
                wants_json = true;
                if headless_fmt != Some(HeadlessOutputFormat::StreamJson) {
                    headless_fmt = Some(HeadlessOutputFormat::Json);
                }
                continue;
            }
            if s.eq_ignore_ascii_case("--format=stream-json") {
                wants_json = true;
                headless_fmt = Some(HeadlessOutputFormat::StreamJson);
                continue;
            }
        }
        if s == "--output-format" {
            if let Some(next_val) = iter.next() {
                let v = next_val.to_string_lossy();
                if v == "stream-json" {
                    wants_json = true;
                    headless_fmt = Some(HeadlessOutputFormat::StreamJson);
                } else if v == "json" {
                    wants_json = true;
                    if headless_fmt != Some(HeadlessOutputFormat::StreamJson) {
                        headless_fmt = Some(HeadlessOutputFormat::Json);
                    }
                }
            }
        } else if s == "--format" {
            if let Some(next_val) = iter.next() {
                if !is_graph_subcmd {
                    let v = next_val.to_string_lossy();
                    if v.eq_ignore_ascii_case("stream-json") {
                        wants_json = true;
                        headless_fmt = Some(HeadlessOutputFormat::StreamJson);
                    } else if v.eq_ignore_ascii_case("json") {
                        wants_json = true;
                        if headless_fmt != Some(HeadlessOutputFormat::StreamJson) {
                            headless_fmt = Some(HeadlessOutputFormat::Json);
                        }
                    }
                }
            }
        }
    }
    (wants_json, headless_fmt)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn raw_args_request_json<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    raw_args_scan_json_flags(args).0
}

pub(crate) fn raw_args_request_stream_json<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    raw_args_scan_json_flags(args).1 == Some(HeadlessOutputFormat::StreamJson)
}

pub(crate) fn format_cli_json_payload<T: serde::Serialize + ?Sized>(
    payload: &T,
    stream_json_compact: bool,
) -> serde_json::Result<String> {
    if stream_json_compact {
        serde_json::to_string(payload)
    } else {
        serde_json::to_string_pretty(payload)
    }
}

pub(crate) fn build_version_json_payload() -> serde_json::Value {
    use clap::CommandFactory;
    let cmd = Cli::command();
    let short_line = cmd.render_version().trim().to_string();
    let long_line = cmd.render_long_version().trim().to_string();
    let version = short_line
        .strip_prefix("selfware ")
        .unwrap_or(&short_line)
        .to_string();
    serde_json::json!({
        "ok": true,
        "name": "selfware",
        "version": version,
        "package_version": env!("CARGO_PKG_VERSION"),
        "display": short_line,
        "long_version": long_line,
        "git_sha": option_env!("SELFWARE_GIT_SHA"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CliErrorGuidance {
    pub why: &'static str,
    pub fix: &'static str,
}

/// Map common user-facing CLI/runtime failures into plain-language, blame-free
/// root-cause explanations and copy-pasteable remediation commands.
pub(crate) fn actionable_cli_error_guidance(raw_message: &str) -> Option<CliErrorGuidance> {
    let lower = raw_message.to_ascii_lowercase();

    if lower.contains("does not support chat")
        || (lower.contains("embed") && lower.contains("chat"))
    {
        return Some(CliErrorGuidance {
            why: "The configured model is an embedding or reranker model and cannot serve `/v1/chat/completions`.",
            fix: "Run `selfware config show` to see which config set `model`, `selfware --offline` for local FunctionGemma, or `selfware boot` to pick a chat model.",
        });
    }
    if lower.contains("offline_egress_blocked")
        || lower.contains("while offline mode")
        || lower.contains("zero-egress")
    {
        return Some(CliErrorGuidance {
            why: "Offline mode (`--offline` or `SELFWARE_OFFLINE=1`) blocked an outbound network request to protect zero-egress privacy.",
            fix: "Use a cached local GGUF (`selfware models list` / `selfware --offline`), or omit `--offline` and `unset SELFWARE_OFFLINE` to allow network access.",
        });
    }
    if lower.contains("untrusted") && lower.contains("selfware.toml") {
        return Some(CliErrorGuidance {
            why: "Selfware isolates privileged settings and API keys from unreviewed repository-local `selfware.toml` files.",
            fix: "Inspect `./selfware.toml`, preview with `selfware trust --dry-run`, then run `selfware trust ./selfware.toml` if safe.",
        });
    }
    if lower.contains("connection refused")
        || lower.contains("error trying to connect")
        || lower.contains("failed to connect")
    {
        return Some(CliErrorGuidance {
            why: "The configured inference server is not reachable (or a local `./selfware.toml` points to a stopped server).",
            fix: "Run `selfware config path` to check active config precedence, pass `--allow-offline-fallback` to fail over to local FunctionGemma, or run `selfware guide --use lfm3 --yes` / `selfware llm-doctor`.",
        });
    }
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("authentication failed")
        || lower.contains("missing api key")
    {
        return Some(CliErrorGuidance {
            why: "The model endpoint rejected or is missing authentication credentials.",
            fix: "Store your key securely with `selfware config set-key` (OS keyring) or set `export SELFWARE_API_KEY=<your-key>`.",
        });
    }
    if lower.contains("model not found") || (lower.contains("404") && lower.contains("model")) {
        return Some(CliErrorGuidance {
            why: "The configured `model` identifier is not served by the target endpoint.",
            fix: "Run `selfware llm-doctor` to list served models, or override for one command with `selfware --model <MODEL_ID> ...`.",
        });
    }
    if lower.contains("provider_selection") || lower.contains("explicit host/provider choice") {
        return Some(CliErrorGuidance {
            why: "Unconfigured unattended/headless execution refuses to send workspace prompts to the compiled hosted default without an explicit provider choice.",
            fix: "Pass `--offline` (local neural engine), `--endpoint <url> --model <id>`, `--config <path>`, or run `selfware guide --use <slug> --yes` first.",
        });
    }
    if lower.contains("requires confirmation")
        && (lower.contains("non-interactive") || lower.contains("nobody can approve"))
    {
        return Some(CliErrorGuidance {
            why: "A file-editing or shell tool required interactive approval while running non-interactively.",
            fix: "Re-run with `-m auto-edit` to approve workspace file edits (e.g. `selfware run \"...\" -m auto-edit`), or run interactively without `-p`.",
        });
    }
    None
}

pub(crate) fn extract_clap_suggestions(err: &clap::Error) -> Vec<String> {
    use clap::error::{ContextKind, ContextValue};
    let mut out = Vec::new();
    for (kind, value) in err.context() {
        if matches!(
            kind,
            ContextKind::SuggestedSubcommand
                | ContextKind::SuggestedArg
                | ContextKind::SuggestedValue
                | ContextKind::Suggested
        ) {
            match value {
                ContextValue::String(s) if !s.trim().is_empty() => out.push(s.trim().to_string()),
                ContextValue::Strings(list) => {
                    for s in list {
                        if !s.trim().is_empty() {
                            out.push(s.trim().to_string());
                        }
                    }
                }
                ContextValue::StyledStr(styled) => {
                    let s = styled.to_string();
                    if !s.trim().is_empty() {
                        out.push(s.trim().to_string());
                    }
                }
                ContextValue::StyledStrs(list) => {
                    for styled in list {
                        let s = styled.to_string();
                        if !s.trim().is_empty() {
                            out.push(s.trim().to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

pub(crate) fn build_cli_error_json(
    kind: &str,
    command: Option<&str>,
    raw_message: &str,
) -> serde_json::Value {
    build_cli_error_json_with_suggestions(kind, command, raw_message, &[])
}

pub(crate) fn build_cli_error_json_with_suggestions(
    kind: &str,
    command: Option<&str>,
    raw_message: &str,
    suggestions: &[String],
) -> serde_json::Value {
    let message = crate::observability::telemetry::redact_secrets(raw_message.trim());
    let mut obj = serde_json::Map::new();
    obj.insert("ok".into(), serde_json::Value::Bool(false));
    obj.insert("status".into(), serde_json::Value::String("error".into()));
    obj.insert("kind".into(), serde_json::Value::String(kind.into()));
    obj.insert(
        "command".into(),
        command
            .map(|c| serde_json::Value::String(c.into()))
            .unwrap_or(serde_json::Value::Null),
    );
    obj.insert(
        "offline".into(),
        serde_json::Value::Bool(crate::boot::offline_fallback::is_process_offline_mode()),
    );
    obj.insert("error".into(), serde_json::Value::String(message.clone()));
    if !suggestions.is_empty() {
        obj.insert(
            "suggestions".into(),
            serde_json::Value::Array(
                suggestions
                    .iter()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect(),
            ),
        );
    }
    if let Some(guidance) = actionable_cli_error_guidance(&message) {
        obj.insert(
            "why".into(),
            serde_json::Value::String(guidance.why.to_string()),
        );
        obj.insert(
            "fix".into(),
            serde_json::Value::String(guidance.fix.to_string()),
        );
    }
    serde_json::Value::Object(obj)
}

pub(crate) enum EarlyCliParseOutcome {
    Parsed {
        cli: Box<Cli>,
        json_requested: bool,
    },
    VersionJson(serde_json::Value),
    DisplayExit(clap::Error),
    ParseErrorJson {
        err: clap::Error,
        payload: serde_json::Value,
    },
}

static DOCTOR_REPORT_ONLY_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_doctor_report_only_requested(enabled: bool) {
    DOCTOR_REPORT_ONLY_REQUESTED.store(enabled, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn is_doctor_report_only_requested() -> bool {
    DOCTOR_REPORT_ONLY_REQUESTED.load(std::sync::atomic::Ordering::Acquire)
        || env_flag_truthy("SELFWARE_DOCTOR_REPORT_ONLY")
}

fn strip_doctor_report_only_arg(
    raw_args: &[std::ffi::OsString],
) -> (Vec<std::ffi::OsString>, bool) {
    let mut has_doctor_cmd = false;
    let mut has_report_only = false;
    for arg in raw_args.iter().skip(1).take_while(|a| *a != "--") {
        let s = arg.to_string_lossy();
        if s == "doctor" || s == "llm-doctor" {
            has_doctor_cmd = true;
        } else if s == "--report-only" {
            has_report_only = true;
        }
    }
    if !has_doctor_cmd || !has_report_only {
        return (raw_args.to_vec(), false);
    }
    let mut stripped = Vec::with_capacity(raw_args.len());
    let mut after_double_dash = false;
    for (idx, arg) in raw_args.iter().enumerate() {
        if idx > 0 && !after_double_dash {
            let s = arg.to_string_lossy();
            if s == "--" {
                after_double_dash = true;
            } else if s == "--report-only" {
                continue;
            }
        }
        stripped.push(arg.clone());
    }
    (stripped, true)
}

pub(crate) fn parse_cli_with_early_json_args<I, T>(itr: I) -> EarlyCliParseOutcome
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let raw_os_args: Vec<std::ffi::OsString> = itr.into_iter().map(Into::into).collect();
    let (os_args, report_only_flag) = strip_doctor_report_only_arg(&raw_os_args);
    set_doctor_report_only_requested(report_only_flag);
    let (raw_wants_json, raw_headless_format) = raw_args_scan_json_flags(&os_args);

    match Cli::try_parse_from(&os_args) {
        Ok(mut cli) => {
            if let Some(fmt) = raw_headless_format {
                if !is_structured_format(cli.output_format) {
                    cli.output_format = fmt;
                }
            }
            let json_requested = raw_wants_json || is_structured_format(cli.output_format);
            EarlyCliParseOutcome::Parsed {
                cli: Box::new(cli),
                json_requested,
            }
        }
        Err(err) => {
            use clap::error::ErrorKind;
            if err.kind() == ErrorKind::DisplayVersion && raw_wants_json {
                return EarlyCliParseOutcome::VersionJson(build_version_json_payload());
            }
            if matches!(
                err.kind(),
                ErrorKind::DisplayHelp
                    | ErrorKind::DisplayVersion
                    | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ) {
                return EarlyCliParseOutcome::DisplayExit(err);
            }

            let rewrite_validate_subcmd = err.kind() == ErrorKind::InvalidSubcommand
                && err.to_string().contains("'validate-config'");
            let raw_has_format_alias = os_args.iter().skip(1).take_while(|a| *a != "--").any(|a| {
                let s = a.to_string_lossy();
                s == "--format"
                    || s.eq_ignore_ascii_case("--format=text")
                    || s.eq_ignore_ascii_case("--format=json")
                    || s.eq_ignore_ascii_case("--format=stream-json")
            });
            let can_rewrite_json = (raw_wants_json || raw_has_format_alias)
                && matches!(
                    err.kind(),
                    ErrorKind::UnknownArgument | ErrorKind::InvalidSubcommand
                );

            if can_rewrite_json || rewrite_validate_subcmd {
                let mut rewritten = Vec::with_capacity(os_args.len() + 2);
                let mut after_double_dash = false;
                let mut replaced_validate = false;
                let mut idx = 0usize;
                while idx < os_args.len() {
                    let item = &os_args[idx];
                    if idx > 0 && !after_double_dash {
                        let s = item.to_string_lossy();
                        if s == "--" {
                            after_double_dash = true;
                            rewritten.push(item.clone());
                            idx += 1;
                            continue;
                        }
                        if can_rewrite_json && s == "--json" {
                            rewritten.push(std::ffi::OsString::from("--output-format"));
                            rewritten.push(std::ffi::OsString::from("json"));
                            idx += 1;
                            continue;
                        }
                        if can_rewrite_json {
                            if let Some(fmt_val) = s.strip_prefix("--format=") {
                                let lower_fmt = fmt_val.to_ascii_lowercase();
                                if matches!(lower_fmt.as_str(), "text" | "json" | "stream-json") {
                                    rewritten.push(std::ffi::OsString::from("--output-format"));
                                    rewritten.push(std::ffi::OsString::from(lower_fmt));
                                    idx += 1;
                                    continue;
                                }
                            } else if s == "--format" && idx + 1 < os_args.len() {
                                let next_fmt =
                                    os_args[idx + 1].to_string_lossy().to_ascii_lowercase();
                                if matches!(next_fmt.as_str(), "text" | "json" | "stream-json") {
                                    rewritten.push(std::ffi::OsString::from("--output-format"));
                                    rewritten.push(std::ffi::OsString::from(next_fmt));
                                    idx += 2;
                                    continue;
                                }
                            }
                        }
                        if rewrite_validate_subcmd && !replaced_validate && s == "validate-config" {
                            replaced_validate = true;
                            rewritten.push(std::ffi::OsString::from("--validate-config"));
                            idx += 1;
                            continue;
                        }
                    }
                    rewritten.push(item.clone());
                    idx += 1;
                }

                if rewritten != os_args {
                    match Cli::try_parse_from(&rewritten) {
                        Ok(mut cli) => {
                            if let Some(fmt) = raw_headless_format {
                                if !is_structured_format(cli.output_format) {
                                    cli.output_format = fmt;
                                }
                            }
                            let json_requested =
                                raw_wants_json || is_structured_format(cli.output_format);
                            return EarlyCliParseOutcome::Parsed {
                                cli: Box::new(cli),
                                json_requested,
                            };
                        }
                        Err(err2) => {
                            if err2.kind() == ErrorKind::DisplayVersion && raw_wants_json {
                                return EarlyCliParseOutcome::VersionJson(
                                    build_version_json_payload(),
                                );
                            }
                            if matches!(
                                err2.kind(),
                                ErrorKind::DisplayHelp
                                    | ErrorKind::DisplayVersion
                                    | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                            ) {
                                return EarlyCliParseOutcome::DisplayExit(err2);
                            }
                            if raw_wants_json {
                                let suggestions = extract_clap_suggestions(&err2);
                                let payload = build_cli_error_json_with_suggestions(
                                    "cli_parse_error",
                                    None,
                                    &err2.to_string(),
                                    &suggestions,
                                );
                                return EarlyCliParseOutcome::ParseErrorJson { err: err2, payload };
                            }
                            return EarlyCliParseOutcome::DisplayExit(err2);
                        }
                    }
                }
            }

            if raw_wants_json {
                let suggestions = extract_clap_suggestions(&err);
                let payload = build_cli_error_json_with_suggestions(
                    "cli_parse_error",
                    None,
                    &err.to_string(),
                    &suggestions,
                );
                EarlyCliParseOutcome::ParseErrorJson { err, payload }
            } else {
                EarlyCliParseOutcome::DisplayExit(err)
            }
        }
    }
}

fn cli_command_name(cli: &Cli) -> &'static str {
    if cli.validate_config {
        return "validate-config";
    }
    match &cli.command {
        Some(Commands::Doctor { .. }) => "doctor",
        Some(Commands::LlmDoctor) => "llm-doctor",
        Some(Commands::Status) => "status",
        Some(Commands::Config { .. }) => "config",
        Some(Commands::Trust { .. }) => "trust",
        Some(Commands::Killswitch { .. }) => "killswitch",
        Some(Commands::Resources { .. }) => "resources",
        Some(Commands::Tasks { .. }) => "tasks",
        Some(Commands::Agents { .. }) => "agents",
        Some(Commands::Task { .. }) => "task",
        Some(Commands::Boot { .. }) => "boot",
        Some(Commands::Guide { .. }) => "guide",
        Some(Commands::Tour { .. }) => "tour",
        Some(Commands::Tools(_)) => "tools",
        Some(Commands::Probe(_)) => "probe",
        Some(Commands::Graph { .. }) => "graph",
        Some(Commands::Models { .. }) => "models",
        Some(Commands::Engine { .. }) => "engine",
        Some(Commands::Access { .. }) => "access",
        Some(Commands::Schedule { .. }) => "schedule",
        Some(Commands::Mobile { .. }) => "mobile",
        Some(Commands::AutoConfig(_)) => "auto-config",
        Some(Commands::Unpack { .. }) => "unpack",
        Some(Commands::Run { .. }) => "run",
        Some(_) => "subcommand",
        None if cli.prompt.is_some() => "prompt",
        None => "selfware",
    }
}

pub async fn run() -> Result<()> {
    let raw_os_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let stream_json_requested = raw_args_request_stream_json(&raw_os_args);
    let (cli, json_requested) = match parse_cli_with_early_json_args(raw_os_args) {
        EarlyCliParseOutcome::Parsed {
            cli,
            json_requested,
        } => (*cli, json_requested),
        EarlyCliParseOutcome::VersionJson(payload) => {
            write_headless_stdout_line(&format_cli_json_payload(&payload, stream_json_requested)?)?;
            return Ok(());
        }
        EarlyCliParseOutcome::DisplayExit(err) => err.exit(),
        EarlyCliParseOutcome::ParseErrorJson { err, payload } => {
            write_headless_stdout_line(&format_cli_json_payload(&payload, stream_json_requested)?)?;
            eprintln!("{err}");
            std::process::exit(err.exit_code());
        }
    };

    if cli.quiet {
        output::set_quiet(true);
    }
    if json_requested {
        output::set_json_mode(true);
    }
    let is_quiet = cli.quiet;
    let stream_compact =
        stream_json_requested || matches!(cli.output_format, HeadlessOutputFormat::StreamJson);
    let cmd_label = cli_command_name(&cli);
    let mut json_stdout_emitted = false;
    let res = run_cli_dispatched_boxed(cli, &mut json_stdout_emitted).await;
    if let Err(ref err) = res {
        if json_stdout_emitted {
            crate::mark_failure_reported();
        } else if json_requested
            && !crate::failure_reported()
            && !crate::errors::is_broken_output_pipe_error(err)
        {
            let err_text = format_cli_error_chain_compact(err);
            let kind = if err_text.contains("offline_egress_blocked") {
                "offline_egress_blocked"
            } else {
                "command_error"
            };
            let payload = build_cli_error_json(kind, Some(cmd_label), &err_text);
            let _ = write_headless_stdout_line(&format_cli_json_payload(&payload, stream_compact)?);
            if is_quiet {
                crate::mark_failure_reported();
            }
        }
    }
    res
}

/// Fail closed with [`crate::errors::AgentError::ConfirmationRequired`] (`exit 6`)
/// whenever a destructive or secret-prompting CLI command lacks explicit confirmation
/// and cannot safely prompt an interactive human operator (`unattended || !stdin_is_tty || !stderr_is_tty`).
pub(crate) fn require_interactive_cli_confirmation(
    action_label: &str,
    remediation: &str,
    unattended: bool,
    stdin_is_tty: bool,
    stderr_is_tty: bool,
) -> Result<()> {
    if unattended || !stdin_is_tty || !stderr_is_tty {
        return Err(
            anyhow::Error::new(crate::errors::AgentError::ConfirmationRequired {
                tool_name: action_label.to_string(),
            })
            .context(remediation.to_string()),
        );
    }
    Ok(())
}

/// Returns `true` when `SELFWARE_OFFLINE` is set to a non-empty value that
/// fails closed to offline mode in `Config::load` (anything other than
/// `0` / `false` / `no` / `off` / `disabled`).
fn selfware_offline_env_latches_offline() -> bool {
    if let Ok(raw) = std::env::var("SELFWARE_OFFLINE") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return !matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "0" | "false" | "no" | "off" | "disabled"
            );
        }
    }
    false
}

/// Peek whether the active `selfware.toml` / `--config` file configures
/// `agent.offline_mode = true` so telemetry (`init_tracing()`) and early-dispatch
/// subcommands (`models`, `boot`, `engine`, `guide`) latch process-wide
/// zero-egress enforcement before running.
pub(crate) fn peek_config_offline_mode(
    explicit_cli_config: Option<&str>,
    resolved_config_path: Option<&str>,
    original_cwd: Option<&std::path::Path>,
) -> bool {
    peek_config_offline_mode_with_workdir(
        explicit_cli_config,
        resolved_config_path,
        original_cwd,
        None,
    )
}

/// Extended variant of [`peek_config_offline_mode`] that also inspects a `-C` / `--workdir`
/// target directory's `selfware.toml` before `std::env::set_current_dir` has executed.
pub(crate) fn peek_config_offline_mode_with_workdir(
    explicit_cli_config: Option<&str>,
    resolved_config_path: Option<&str>,
    original_cwd: Option<&std::path::Path>,
    workdir_target: Option<&std::path::Path>,
) -> bool {
    fn parse_valid_toml_offline_flag(path: &std::path::Path) -> Option<Option<bool>> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.file_type().is_file() || meta.len() > 1024 * 1024 {
            return None;
        }
        let raw = std::fs::read_to_string(path).ok()?;
        let parsed: toml::Value = toml::from_str(&raw).ok()?;
        let flag = parsed
            .get("agent")
            .and_then(|a| a.get("offline_mode"))
            .and_then(toml::Value::as_bool);
        Some(flag)
    }

    fn expand_and_anchor(
        raw: &std::path::Path,
        base_cwd: Option<&std::path::Path>,
    ) -> std::path::PathBuf {
        let expanded = if let Some(s) = raw.to_str() {
            if let Some(rest) = s.strip_prefix("~/") {
                dirs::home_dir()
                    .map(|h| h.join(rest))
                    .unwrap_or_else(|| raw.to_path_buf())
            } else {
                raw.to_path_buf()
            }
        } else {
            raw.to_path_buf()
        };
        if expanded.is_relative() {
            base_cwd.map(|c| c.join(&expanded)).unwrap_or(expanded)
        } else {
            expanded
        }
    }

    let resolved_workdir = workdir_target.map(|wd| expand_and_anchor(wd, original_cwd));

    if let Some(cli_cfg) = explicit_cli_config {
        let target = resolved_config_path
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| expand_and_anchor(std::path::Path::new(cli_cfg), original_cwd));
        return parse_valid_toml_offline_flag(&target)
            .flatten()
            .unwrap_or(false);
    }

    if let Ok(env_cfg) = std::env::var("SELFWARE_CONFIG") {
        let trimmed = env_cfg.trim();
        if !trimmed.is_empty() {
            let raw_p = std::path::Path::new(trimmed);
            if let Some(ref wd) = resolved_workdir {
                let wd_full = expand_and_anchor(raw_p, Some(wd.as_path()));
                if let Some(parsed_flag) = parse_valid_toml_offline_flag(&wd_full) {
                    if parsed_flag == Some(true) {
                        return true;
                    }
                    let orig_full = expand_and_anchor(raw_p, original_cwd);
                    let orig_true =
                        parse_valid_toml_offline_flag(&orig_full).flatten() == Some(true);
                    return parsed_flag.unwrap_or(false) || orig_true;
                }
            }
            let full = expand_and_anchor(raw_p, original_cwd);
            return parse_valid_toml_offline_flag(&full)
                .flatten()
                .unwrap_or(false);
        }
    }

    if let Some(p) = resolved_config_path {
        let path = std::path::Path::new(p);
        if let Some(parsed_flag) = parse_valid_toml_offline_flag(path) {
            if parsed_flag == Some(true) {
                return true;
            }
            if crate::config::trust::is_config_trusted(path) {
                return false;
            }
        }
    }

    if let Some(ref wd) = resolved_workdir {
        // When `-C <workdir>` is used without `original_cwd/selfware.toml` (`resolved_config_path == None`),
        // `Config::load` runs after `set_current_dir(workdir)` and discovers `<workdir>/selfware.toml`.
        if resolved_config_path.is_none() {
            if let Some(cwd) = original_cwd {
                let orig_local = cwd.join("selfware.toml");
                if let Some(parsed_flag) = parse_valid_toml_offline_flag(&orig_local) {
                    if parsed_flag == Some(true) {
                        return true;
                    }
                    if crate::config::trust::is_config_trusted(&orig_local) {
                        return false;
                    }
                }
            }
            let wd_local = wd.join("selfware.toml");
            if let Some(parsed_flag) = parse_valid_toml_offline_flag(&wd_local) {
                if parsed_flag == Some(true) {
                    return true;
                }
                if crate::config::trust::is_config_trusted(&wd_local) {
                    return false;
                }
            }
        }
    } else {
        let local = original_cwd
            .map(|c| c.join("selfware.toml"))
            .unwrap_or_else(|| std::path::PathBuf::from("selfware.toml"));
        if let Some(parsed_flag) = parse_valid_toml_offline_flag(&local) {
            if parsed_flag == Some(true) {
                return true;
            }
            if crate::config::trust::is_config_trusted(&local) {
                return false;
            }
        }
    }

    dirs::home_dir()
        .map(|h| h.join(".config/selfware/config.toml"))
        .and_then(|p| parse_valid_toml_offline_flag(&p).flatten())
        .unwrap_or(false)
}

/// Select a chat-capable model ID for `selfware auto-config`, failing closed
/// when the endpoint serves only embedding or reranker models.
pub(crate) fn select_autoconfig_chat_model_id(
    explicit_model: Option<String>,
    served_model_ids: &[String],
) -> Result<String> {
    if let Some(explicit) = explicit_model {
        return Ok(explicit);
    }
    if let Some(found) = served_model_ids
        .iter()
        .find(|id| !crate::config::unpack::is_non_chat_model_id(id))
    {
        return Ok(found.clone());
    }
    anyhow::bail!(
        "No chat-capable models found at endpoint (served models do not support chat: {})",
        served_model_ids.join(", ")
    )
}

#[inline(never)]
fn run_cli_dispatched_boxed(
    cli: Cli,
    json_stdout_emitted: &mut bool,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + '_>> {
    Box::pin(run_cli_dispatched(cli, json_stdout_emitted))
}

async fn run_cli_dispatched(cli: Cli, json_stdout_emitted: &mut bool) -> Result<()> {
    // Capture the original working directory BEFORE -C changes it and BEFORE `init_tracing()`.
    // This ensures config file paths (explicit, `SELFWARE_CONFIG`, original_cwd `selfware.toml`,
    // `-C <workdir>/selfware.toml`, and `~/.config/selfware/config.toml`) are resolved and
    // peeked for `[agent] offline_mode = true` prior to OTLP exporter setup (`Critical #3`).
    let original_cwd = std::env::current_dir().ok();

    // Resolve config path BEFORE changing directories so that relative paths
    // (including the implicit "selfware.toml") resolve against the original cwd.
    let config_path = resolve_config_path(
        cli.config.as_deref(),
        cli.workdir.is_some(),
        original_cwd.as_deref(),
    );

    let workdir_for_offline_peek =
        if cli.workdir.is_some() && !matches!(&cli.command, Some(Commands::Schedule { .. })) {
            cli.workdir.as_deref().map(std::path::Path::new)
        } else {
            None
        };

    // Latch process-wide `--offline` / config `offline_mode = true` zero-egress mode
    // immediately after CLI parsing, BEFORE telemetry/OTLP exporter initialization and
    // BEFORE any early-dispatch subcommand.
    if cli.offline || crate::boot::offline_fallback::is_process_offline_mode() {
        crate::boot::offline_fallback::set_process_offline_mode(true);
        std::env::set_var("SELFWARE_OFFLINE", "1");
    } else if selfware_offline_env_latches_offline() {
        crate::boot::offline_fallback::set_process_offline_mode(true);
    } else if peek_config_offline_mode_with_workdir(
        cli.config.as_deref(),
        config_path.as_deref(),
        original_cwd.as_deref(),
        workdir_for_offline_peek,
    ) {
        crate::boot::offline_fallback::set_process_offline_mode(true);
        std::env::set_var("SELFWARE_OFFLINE", "1");
    }
    if cli.allow_offline_fallback
        || crate::boot::offline_fallback::is_process_allow_offline_fallback()
    {
        crate::boot::offline_fallback::set_process_allow_offline_fallback(true);
    }

    // Initialize telemetry after latching offline mode so non-loopback OTLP export fails closed.
    init_tracing();

    if let Some(reason) = artifact_harness_flag_conflict(&cli) {
        anyhow::bail!(reason);
    }

    if cli.quiet {
        output::set_quiet(true);
    }

    let theme_explicitly_set = std::env::args_os().any(|arg| {
        arg.to_str()
            .map(|s| s == "--theme" || s.starts_with("--theme="))
            .unwrap_or(false)
    });

    // Apply CLI and environment accessibility settings immediately before early subcommands run.
    apply_production_ui_accessibility(&cli, None, theme_explicitly_set);

    // Load & apply saved `[ui]` accessibility settings (`ascii_only`, `no_color`,
    // `reduced_motion`, `keyboard_only`) BEFORE `-C` banners and early-return
    // subcommands (`trust`, `engine`, `models`, `guide`, `tour`, `boot`, `doctor`, `§3.5`).
    let early_ui_accessibility = peek_config_ui_accessibility(
        cli.config.as_deref(),
        config_path.as_deref(),
        original_cwd.as_deref(),
    );
    apply_production_ui_accessibility_with_peeked(
        &cli,
        early_ui_accessibility.ui.as_ref(),
        Some(&early_ui_accessibility),
        theme_explicitly_set,
    );

    // Change to working directory (skip for `Commands::Schedule`, which treats
    // global `-C/--workdir` as the safety-validated schedule job target or context)
    if let Some(ref workdir) = cli.workdir {
        if !matches!(&cli.command, Some(Commands::Schedule { .. })) {
            std::env::set_current_dir(workdir)
                .map_err(|e| anyhow::anyhow!("Cannot enter garden '{}': {}", workdir, e))?;

            // Machine-readable output (--output-format json/stream-json, --json,
            // --schemas-json, --format json) must stay valid: the garden banner
            // would precede the JSON object on stdout and break json.load(stdout).
            if should_print_garden_banner_for_cli(&cli, crate::output::is_json_mode()) {
                write_headless_stdout_line(&format!(
                    "{} Entering garden: {}",
                    Glyphs::sprout(),
                    workdir.as_str().path_local()
                ))?;
            }
        }
    }

    // `selfware trust` records or revokes repo trust and must run BEFORE Config::load
    // so it is not blocked by the very credential-origin gate it manages.
    if let Some(Commands::Trust {
        path,
        dry_run,
        revoke,
        yes,
    }) = &cli.command
    {
        let mut cfg_path = std::path::Path::new(path).to_path_buf();
        // Trust is per config FILE (config::trust matches exact canonical
        // paths only). A directory argument means that directory's
        // selfware.toml; a directory without one has nothing to trust, and
        // recording the bare directory would be a line that never matches.
        if cfg_path.is_dir() {
            let candidate = cfg_path.join("selfware.toml");
            if !candidate.is_file() {
                anyhow::bail!(
                    "No selfware.toml in '{}' to trust. Create it first (`selfware init`), then run \
                     `selfware trust {}`.",
                    path,
                    path
                );
            }
            cfg_path = candidate;
        }
        if !*revoke && !cfg_path.exists() {
            anyhow::bail!(
                "No config to trust at '{}'. Pass a path (`selfware trust <path>`) \
                 or create ./selfware.toml first (`selfware init`).",
                path
            );
        }
        let canon = std::fs::canonicalize(&cfg_path).unwrap_or_else(|_| cfg_path.clone());
        let currently_trusted = crate::config::trust::is_config_trusted(&cfg_path);

        if *revoke {
            if *dry_run {
                if is_structured_format(cli.output_format) {
                    let payload = serde_json::json!({
                        "ok": true,
                        "status": "dry_run",
                        "action": "revoke_trust",
                        "target_path": canon.display().to_string(),
                        "currently_trusted": currently_trusted,
                    });
                    write_headless_stdout_line(&format_cli_json_payload(
                        &payload,
                        matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                    )?)?;
                    *json_stdout_emitted = true;
                } else if !cli.quiet {
                    println!(
                        "[dry-run] Would revoke trust for {} (currently trusted: {}).",
                        canon.display(),
                        currently_trusted
                    );
                }
                return Ok(());
            }
            let confirmed = *yes || cli.yolo;
            if !confirmed {
                require_interactive_cli_confirmation(
                    "trust --revoke",
                    &format!(
                        "Refusing to revoke trust for '{}' without interactive confirmation. Re-run with `selfware trust {} --revoke --yes`.",
                        canon.display(),
                        path
                    ),
                    cli.unattended,
                    std::io::IsTerminal::is_terminal(&std::io::stdin()),
                    std::io::IsTerminal::is_terminal(&std::io::stderr()),
                )?;
                use std::io::Write;
                eprint!("Revoke trust for {}? [y/N]: ", canon.display());
                std::io::stderr().flush()?;
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    eprintln!("Aborted (trust unchanged).");
                    return Ok(());
                }
            }
            let removed = crate::config::trust::remove_trusted_config(&cfg_path)?;
            if is_structured_format(cli.output_format) {
                let payload = serde_json::json!({
                    "ok": true,
                    "status": if removed { "revoked" } else { "was_not_trusted" },
                    "target_path": canon.display().to_string(),
                });
                write_headless_stdout_line(&format_cli_json_payload(
                    &payload,
                    matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                )?)?;
                *json_stdout_emitted = true;
            } else if !cli.quiet {
                if removed {
                    println!("Revoked trust for {}", canon.display());
                } else {
                    println!(
                        "{} was not listed in trusted configs (no changes needed).",
                        canon.display()
                    );
                }
                println!("  Next step: run `selfware config show` to verify active settings.");
            }
            return Ok(());
        }

        if *dry_run {
            use sha2::{Digest, Sha256};
            let bytes = std::fs::read(&cfg_path)?;
            let sha256_hex = hex::encode(Sha256::digest(&bytes));
            if is_structured_format(cli.output_format) {
                let payload = serde_json::json!({
                    "ok": true,
                    "status": "dry_run",
                    "action": "trust",
                    "trusted_path": canon.display().to_string(),
                    "sha256": sha256_hex,
                    "already_trusted": currently_trusted,
                });
                write_headless_stdout_line(&format_cli_json_payload(
                    &payload,
                    matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                )?)?;
                *json_stdout_emitted = true;
            } else if !cli.quiet {
                println!(
                    "[dry-run] Would record SHA-256 trust for {} (digest: {}, already trusted: {}).",
                    canon.display(),
                    &sha256_hex[..16],
                    currently_trusted
                );
                println!("  Next step: run `selfware trust {}` to apply.", path);
            }
            return Ok(());
        }

        crate::config::trust::add_trusted_config(&cfg_path)?;
        if is_structured_format(cli.output_format) {
            let payload = serde_json::json!({
                "ok": true,
                "status": "trusted",
                "trusted_path": canon.display().to_string(),
            });
            write_headless_stdout_line(&format_cli_json_payload(
                &payload,
                matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
            )?)?;
            *json_stdout_emitted = true;
        } else if !cli.quiet {
            println!("Trusted {}", canon.display());
            println!(
                "  This repo's selfware.toml may now run its hooks, MCP servers, \
                 and post-edit command, apply its permission/yolo/safety settings, \
                 and use its endpoint with your API key. Trust covers the file as it \
                 is now: after it changes (a pull, a branch switch, an edit), review \
                 it and run `selfware trust` again."
            );
            println!(
                "  Next steps: `selfware config show` (inspect settings) or `selfware trust {} --revoke` (undo).",
                path
            );
        }
        return Ok(());
    }

    // `selfware config path` inspects filesystem config precedence without
    // loading credentials or executing untrusted repo hooks/endpoints, so it
    // must succeed (`exit 0`) even inside an untrusted repository before
    // `selfware trust` has been run.
    if let Some(Commands::Config {
        command: ConfigCommands::Path { json },
    }) = &cli.command
    {
        let want_json = *json || is_structured_format(cli.output_format);
        let precedence = inspect_config_precedence_for_explicit_path(
            cli.config.as_deref().map(std::path::Path::new),
        );
        let local_trusted = precedence.local_exists.then(|| {
            crate::config::trust::is_config_trusted(std::path::Path::new(&precedence.local_path))
        });
        if want_json {
            write_headless_stdout_line(&format_cli_json_payload(
                &serde_json::json!({
                    "ok": true,
                    "precedence": [
                        "cli_flags",
                        "environment_variables",
                        "local_selfware_toml",
                        "global_user_config_toml",
                        "builtin_defaults"
                    ],
                    "active_config_path": precedence.active_path,
                    "local_config_path": precedence.local_path,
                    "local_exists": precedence.local_exists,
                    "local_trusted": local_trusted,
                    "global_config_path": precedence.global_path,
                    "global_exists": precedence.global_exists,
                    "local_shadows_global": precedence.local_shadows_global,
                }),
                matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
            )?)?;
            *json_stdout_emitted = true;
        } else {
            println!("Configuration Precedence (highest to lowest):");
            println!("  1. CLI flags            (--model, --config, -m, --offline, ...)");
            println!("  2. Environment vars     (SELFWARE_CONFIG, SELFWARE_ENDPOINT, SELFWARE_MODEL, SELFWARE_API_KEY)");
            let trust_tag = match local_trusted {
                Some(true) => "present, trusted",
                Some(false) => "present, untrusted",
                None => "absent",
            };
            println!(
                "  3. Local project file   {} [{}]",
                precedence.local_path, trust_tag
            );
            println!(
                "  4. Global user file     {} [{}]",
                precedence
                    .global_path
                    .as_deref()
                    .unwrap_or("~/.config/selfware/config.toml"),
                if precedence.global_exists {
                    "present"
                } else {
                    "absent"
                }
            );
            println!("  5. Built-in defaults");
            println!(
                "\nActive config file: {}",
                precedence
                    .active_path
                    .as_deref()
                    .unwrap_or("(none — using defaults / env / CLI flags)")
            );
            if precedence.local_shadows_global {
                println!(
                    "Shadowing alert: ./selfware.toml is overriding your global config. Pass `--config ~/.config/selfware/config.toml` or move `./selfware.toml` to use your global defaults."
                );
            }
            if local_trusted == Some(false) {
                println!(
                    "Trust notice: ./selfware.toml is not yet trusted. Review it and run `selfware trust ./selfware.toml` to enable repo-scoped endpoints/hooks."
                );
            }
        }
        return Ok(());
    }

    // The lifecycle views only read the event log: no configuration needed,
    // so they work even when the configuration is invalid.
    match &cli.command {
        Some(Commands::Tasks { limit, tree }) => {
            let log = crate::lifecycle::EventLog::default_location();
            return match crate::lifecycle::projection::tasks_command_output(&log, *limit, *tree) {
                Ok(out) => {
                    if is_structured_format(cli.output_format) {
                        let payload = serde_json::json!({
                            "ok": true,
                            "command": "tasks",
                            "limit": limit,
                            "tree": tree,
                            "output": out.trim_end(),
                        });
                        println!(
                            "{}",
                            format_cli_json_payload(
                                &payload,
                                matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                            )?
                        );
                        *json_stdout_emitted = true;
                    } else {
                        print!("{out}");
                    }
                    Ok(())
                }
                Err(msg) => Err(anyhow::anyhow!(msg)),
            };
        }
        Some(Commands::Agents { limit }) => {
            let log = crate::lifecycle::EventLog::default_location();
            let unreleased: Vec<(String, Option<String>)> =
                crate::resources::ResourceRegistry::global()
                    .snapshot()
                    .resources
                    .into_iter()
                    .filter(|r| !r.state.is_released())
                    .map(|r| (r.owner_task, r.owner_agent))
                    .collect();
            let alive = |pid: u32| {
                crate::resources::driver::probe_pid(pid, None) != crate::resources::Probe::Gone
            };
            return match crate::lifecycle::projection::agents_command_output(
                &log,
                &unreleased,
                &alive,
                *limit,
            ) {
                Ok(out) => {
                    if is_structured_format(cli.output_format) {
                        let payload = serde_json::json!({
                            "ok": true,
                            "command": "agents",
                            "limit": limit,
                            "output": out.trim_end(),
                        });
                        println!(
                            "{}",
                            format_cli_json_payload(
                                &payload,
                                matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                            )?
                        );
                        *json_stdout_emitted = true;
                    } else {
                        print!("{out}");
                    }
                    Ok(())
                }
                Err(msg) => Err(anyhow::anyhow!(msg)),
            };
        }
        Some(Commands::Task { command }) => {
            let log = crate::lifecycle::EventLog::default_location();
            let alive = |pid: u32| crate::supervision::run_registry::owner_pid_alive(pid, None);
            let json_mode = is_structured_format(cli.output_format);
            let stream_json = matches!(cli.output_format, HeadlessOutputFormat::StreamJson);
            let verb = match command {
                args::TaskCommands::Show { id } => {
                    let description_of = |task_id: &str| {
                        Agent::task_status(task_id)
                            .ok()
                            .map(|c| (c.task_description, c.original_task_description))
                    };
                    return match crate::lifecycle::projection::task_show_output_with(
                        &log,
                        id,
                        &description_of,
                    ) {
                        Ok(out) => {
                            if json_mode {
                                println!(
                                    "{}",
                                    format_cli_json_payload(
                                        &serde_json::json!({
                                            "ok": true,
                                            "command": "task.show",
                                            "id": id,
                                            "output": out.trim_end(),
                                        }),
                                        stream_json,
                                    )?
                                );
                                *json_stdout_emitted = true;
                            } else {
                                print!("{out}");
                            }
                            Ok(())
                        }
                        Err(msg) => Err(anyhow::anyhow!(msg)),
                    };
                }
                args::TaskCommands::Edit { id, description } => {
                    let records = log.read_all_strict().map_err(|m| anyhow::anyhow!(m))?;
                    let description_of = |task_id: &str| {
                        Agent::task_status(task_id).ok().map(|c| c.task_description)
                    };
                    let (task, original) =
                        task_cmd::plan_edit(&records, &log, id, &description_of, &alive)
                            .map_err(|m| anyhow::anyhow!(m))?;
                    let new_description = match description {
                        Some(d) => d.trim().to_string(),
                        None => task_cmd::edit_in_editor(original.as_deref().unwrap_or(""))?,
                    };
                    if new_description.is_empty() {
                        anyhow::bail!("empty description: edit cancelled, nothing recorded");
                    }
                    let instructions = task_cmd::fork_instructions(&task, &new_description);
                    if json_mode {
                        println!(
                            "{}",
                            format_cli_json_payload(
                                &serde_json::json!({
                                    "ok": true,
                                    "command": "task.edit",
                                    "id": id,
                                    "new_description": new_description,
                                    "output": instructions.trim_end(),
                                }),
                                stream_json,
                            )?
                        );
                        *json_stdout_emitted = true;
                    } else {
                        print!("{instructions}");
                    }
                    return Ok(());
                }
                args::TaskCommands::Pause { id } => (id, task_cmd::ControlVerb::Pause),
                args::TaskCommands::Resume { id } => (id, task_cmd::ControlVerb::Resume),
                args::TaskCommands::Cancel { id } => (id, task_cmd::ControlVerb::Cancel),
            };
            let records = log.read_all_strict().map_err(|m| anyhow::anyhow!(m))?;
            return match task_cmd::control_output(&records, &log, verb.0, verb.1, &alive) {
                Ok(out) => {
                    if json_mode {
                        println!(
                            "{}",
                            format_cli_json_payload(
                                &serde_json::json!({
                                    "ok": true,
                                    "command": "task.control",
                                    "id": verb.0,
                                    "output": out.trim_end(),
                                }),
                                stream_json,
                            )?
                        );
                        *json_stdout_emitted = true;
                    } else {
                        print!("{out}");
                    }
                    Ok(())
                }
                Err(msg) => Err(anyhow::anyhow!(msg)),
            };
        }
        _ => {}
    }

    // Emergency killswitch management must run BEFORE Config::load so an operator
    // can check, trip, or reset the killswitch even when configuration is invalid.
    if let Some(Commands::Killswitch { command }) = &cli.command {
        use args::KillswitchCommands;
        let json_mode = is_structured_format(cli.output_format);
        let stream_json = matches!(cli.output_format, HeadlessOutputFormat::StreamJson);
        match command {
            KillswitchCommands::Status => {
                let status = crate::safety::killswitch::get_killswitch_status(None);
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": true,
                        "action": "status",
                        "active": status.is_active,
                        "error": status.error.as_ref().map(ToString::to_string),
                    });
                    println!("{}", format_cli_json_payload(&payload, stream_json)?);
                    *json_stdout_emitted = true;
                } else if status.is_active {
                    if let Some(err) = status.error {
                        println!("🛑 Killswitch is ACTIVE: {err}");
                    } else {
                        println!("🛑 Killswitch is ACTIVE");
                    }
                } else {
                    println!("✅ Killswitch is INACTIVE");
                }
            }
            KillswitchCommands::Trip { reason, global } => {
                let target_root = if *global {
                    dirs::home_dir()
                        .ok_or_else(|| anyhow::anyhow!("Could not determine home directory"))?
                } else {
                    std::env::current_dir()?
                };
                let outcome =
                    crate::safety::killswitch::trip_file_killswitch(&target_root, reason)?;
                match outcome {
                    crate::safety::killswitch::TripFileOutcome::Written { path } => {
                        if json_mode {
                            let payload = serde_json::json!({
                                "ok": true,
                                "action": "trip",
                                "active": true,
                                "preserved_existing": false,
                                "path": path.display().to_string(),
                                "reason": reason,
                            });
                            println!("{}", format_cli_json_payload(&payload, stream_json)?);
                            *json_stdout_emitted = true;
                        } else {
                            println!("🛑 Killswitch TRIPPED at {}: {reason}", path.display());
                        }
                    }
                    crate::safety::killswitch::TripFileOutcome::PreservedExisting {
                        path,
                        description,
                    } => {
                        if json_mode {
                            let payload = serde_json::json!({
                                "ok": true,
                                "action": "trip",
                                "active": true,
                                "preserved_existing": true,
                                "path": path.display().to_string(),
                                "existing_description": description,
                                "reason": reason,
                            });
                            println!("{}", format_cli_json_payload(&payload, stream_json)?);
                            *json_stdout_emitted = true;
                        } else {
                            println!(
                                "🛑 Killswitch already ACTIVE via existing sentinel at {} ({}); operator reason not written to disk: {reason}",
                                path.display(),
                                description
                            );
                        }
                    }
                }
            }
            KillswitchCommands::Reset { global } => {
                let target_root = if *global {
                    dirs::home_dir()
                        .ok_or_else(|| anyhow::anyhow!("Could not determine home directory"))?
                } else {
                    std::env::current_dir()?
                };
                let ks_path = target_root
                    .join(".selfware")
                    .join(crate::safety::killswitch::KILLSWITCH_FILE_NAME);
                let removed = crate::safety::killswitch::remove_file_killswitch(&target_root)?;
                let check_root = if *global {
                    None
                } else {
                    Some(target_root.as_path())
                };
                let still_active_err = crate::safety::killswitch::check_killswitch(check_root)
                    .err()
                    .map(|e| e.to_string());
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": true,
                        "action": "reset",
                        "removed": removed,
                        "path": ks_path.display().to_string(),
                        "active": still_active_err.is_some(),
                        "remaining_halt_reason": still_active_err,
                    });
                    println!("{}", format_cli_json_payload(&payload, stream_json)?);
                    *json_stdout_emitted = true;
                } else {
                    if removed {
                        println!("Killswitch file removed: {}", ks_path.display());
                    } else {
                        println!("Killswitch file not present at {}", ks_path.display());
                    }
                    match still_active_err {
                        None => {
                            println!("✅ Killswitch verified clear: system is operational.");
                        }
                        Some(e) => {
                            println!("⚠️  Note: System remains halted by killswitch: {e}");
                        }
                    }
                }
            }
        }
        return Ok(());
    }

    // `selfware resources` is an operator tool like the killswitch: it must
    // work without (or with a broken) configuration.
    if let Some(Commands::Resources {
        command,
        zombies,
        json,
        all,
    }) = &cli.command
    {
        let json_mode = *json
            || is_structured_format(cli.output_format)
            || crate::output::is_json_mode()
            || matches!(
                command,
                Some(args::ResourcesCommand::Reap { json: true, .. })
            );
        let stream_json = matches!(cli.output_format, HeadlessOutputFormat::StreamJson);
        let res =
            run_resources_command(command.as_ref(), *zombies, json_mode, stream_json, *all).await;
        if res.is_ok() && json_mode {
            *json_stdout_emitted = true;
        }
        return res;
    }

    // Check active `selfware.toml` / `--config` for `agent.offline_mode = true`
    // BEFORE early-dispatch subcommands (`engine`, `models`, `guide`, `boot`).
    if !crate::boot::offline_fallback::is_process_offline_mode()
        && peek_config_offline_mode(
            cli.config.as_deref(),
            config_path.as_deref(),
            original_cwd.as_deref(),
        )
    {
        crate::boot::offline_fallback::set_process_offline_mode(true);
        std::env::set_var("SELFWARE_OFFLINE", "1");
    }
    let effective_early_offline =
        cli.offline || crate::boot::offline_fallback::is_process_offline_mode();

    // `selfware engine` and `selfware models` inspect hardware, GGUF headers,
    // and cohort fit deterministically without requiring a valid config file.
    if let Some(Commands::Engine { command }) = &cli.command {
        let json_global = is_structured_format(cli.output_format) || crate::output::is_json_mode();
        return engine_cmd::run_engine_command_with_options_tracked(
            command,
            json_global,
            effective_early_offline,
            json_stdout_emitted,
        );
    }
    if let Some(Commands::Models { command }) = &cli.command {
        let json_global = is_structured_format(cli.output_format) || crate::output::is_json_mode();
        let env_config = std::env::var("SELFWARE_CONFIG")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let p = std::path::PathBuf::from(&s);
                if p.is_relative() {
                    original_cwd.as_deref().map(|c| c.join(&p)).unwrap_or(p)
                } else {
                    p
                }
            });
        let models_cfg = if cli.config.is_some() {
            config_path.as_deref().map(std::path::PathBuf::from)
        } else if env_config.is_some() {
            env_config
        } else if cli.workdir.is_none() {
            config_path.as_deref().map(std::path::PathBuf::from)
        } else {
            None
        };
        return engine_cmd::run_models_command_with_offline_tracked(
            command,
            models_cfg.as_deref(),
            json_global,
            effective_early_offline,
            json_stdout_emitted,
        )
        .await;
    }
    if let Some(Commands::Mobile { command }) = &cli.command {
        let json_global = is_structured_format(cli.output_format) || crate::output::is_json_mode();
        return mobile_cmd::run_mobile_command_with_options(
            command,
            json_global,
            json_stdout_emitted,
        )
        .await;
    }
    if let Some(Commands::Access { command }) = &cli.command {
        *json_stdout_emitted = true;
        let json_global = matches!(
            cli.output_format,
            HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
        );
        let env_config = std::env::var("SELFWARE_CONFIG")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let p = std::path::PathBuf::from(&s);
                if p.is_relative() {
                    original_cwd.as_deref().map(|c| c.join(&p)).unwrap_or(p)
                } else {
                    p
                }
            });
        let access_cfg = if cli.config.is_some() {
            config_path.as_deref().map(std::path::PathBuf::from)
        } else if env_config.is_some() {
            env_config
        } else if cli.workdir.is_none() {
            config_path.as_deref().map(std::path::PathBuf::from)
        } else {
            None
        };
        return access_cmd::run_access_command(command, access_cfg.as_deref(), json_global).await;
    }
    if let Some(Commands::Schedule { command }) = &cli.command {
        *json_stdout_emitted = true;
        let json_global = matches!(
            cli.output_format,
            HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
        );
        let env_config = std::env::var("SELFWARE_CONFIG")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let p = std::path::PathBuf::from(&s);
                if p.is_relative() {
                    original_cwd.as_deref().map(|c| c.join(&p)).unwrap_or(p)
                } else {
                    p
                }
            });
        let sched_cfg = if cli.config.is_some() {
            config_path.as_deref().map(std::path::PathBuf::from)
        } else if env_config.is_some() {
            env_config
        } else if cli.workdir.is_none() {
            config_path.as_deref().map(std::path::PathBuf::from)
        } else {
            None
        };
        return schedule_cmd::run_schedule_command_with_sandbox(
            command,
            sched_cfg.as_deref(),
            cli.workdir.as_deref(),
            json_global,
            cli.sandbox,
            cli.sandbox_image.as_deref(),
        )
        .await;
    }
    let mut guide_keep_warm_handoff: Option<guide_cmd::GuideCliRunReport> = None;
    if let Some(Commands::Guide {
        command,
        models,
        tour,
        disk,
        clean,
        use_model,
        yes,
        launch_chat,
        json,
    }) = &cli.command
    {
        let env_config = std::env::var("SELFWARE_CONFIG")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let p = std::path::PathBuf::from(&s);
                if p.is_relative() {
                    original_cwd.as_deref().map(|c| c.join(&p)).unwrap_or(p)
                } else {
                    p
                }
            });
        let guide_resolved_cfg = if cli.config.is_some() {
            config_path.as_deref().map(std::path::PathBuf::from)
        } else {
            env_config
        };
        let active_model = guide_cmd::peek_configured_model_id(
            guide_resolved_cfg
                .as_ref()
                .and_then(|p| p.to_str())
                .or(config_path.as_deref()),
        );
        let stream_json_mode = matches!(cli.output_format, HeadlessOutputFormat::StreamJson);
        let json_global = matches!(
            cli.output_format,
            HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
        );
        let (resolved_use_model, resolved_yes, resolved_json) = match command {
            Some(args::GuideCommands::Enable {
                slug,
                yes: sub_yes,
                json: sub_json,
            }) => (
                Some(slug.clone()),
                *yes || *sub_yes,
                *json || *sub_json || json_global,
            ),
            None => (use_model.clone(), *yes, *json || json_global),
        };
        if resolved_json {
            output::set_json_mode(true);
        }
        let opts = guide_cmd::GuideCliOptions {
            models_only: *models,
            tour_only: *tour,
            disk_only: *disk,
            clean_target: clean.clone(),
            use_model: resolved_use_model,
            yes: resolved_yes,
            launch_chat: *launch_chat,
            json: resolved_json,
            stream_json: stream_json_mode,
            config_path: guide_resolved_cfg,
        };
        let report = guide_cmd::run_guide_cli_with_report(opts, active_model.as_deref()).await?;
        if resolved_json {
            *json_stdout_emitted = true;
        }
        let ready_res = guide_cmd::ensure_guide_report_ready(&report);
        if ready_res.is_err() || !*launch_chat || !report.setup_ready || resolved_json {
            crate::boot::model::shutdown_all_boot_servers_async().await;
            ready_res?;
            return Ok(());
        }
        guide_keep_warm_handoff = Some(report);
    }
    if let Some(Commands::Tour { step, json }) = &cli.command {
        let peeked_ui = peek_config_ui_accessibility(
            cli.config.as_deref(),
            config_path.as_deref(),
            original_cwd.as_deref(),
        );
        apply_production_ui_accessibility_with_peeked(
            &cli,
            peeked_ui.ui.as_ref(),
            Some(&peeked_ui),
            theme_explicitly_set,
        );
        let json_mode = *json
            || matches!(
                cli.output_format,
                HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
            );
        let ws_root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        if json_mode {
            let payload = tour_cmd::format_walkthrough_json(*step, &ws_root);
            write_headless_stdout_line(&format_cli_json_payload(
                &payload,
                matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
            )?)?;
            *json_stdout_emitted = true;
        } else if step.is_none() && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            let mut io = crate::boot::wizard::StdinIo;
            tour_cmd::run_interactive_walkthrough_io(&mut io, &ws_root)?;
        } else {
            println!("{}", tour_cmd::format_walkthrough_text(*step, &ws_root));
        }
        return Ok(());
    }
    if let Some(Commands::Tools(tools_args)) = &cli.command {
        let res = tools_cmd::run_tools_command(tools_args, cli.output_format).await;
        match &res {
            Ok(()) => {
                *json_stdout_emitted = true;
            }
            Err(err)
                if tools_args.verify_batch.is_some()
                    && err.to_string().starts_with("verify-batch: ")
                    && err.to_string().ends_with(" record(s) failed") =>
            {
                *json_stdout_emitted = true;
            }
            Err(_) => {}
        }
        return res;
    }
    if let Some(Commands::Probe(probe_args)) = &cli.command {
        return tools_cmd::run_probe_command_tracked(
            probe_args,
            cli.output_format,
            json_stdout_emitted,
        );
    }

    // Recovery must remain reachable even when the selected configuration
    // cannot be parsed or trusted. Load it only for the diagnostic branch.
    if let Some(Commands::Boot(BootArgs {
        auto,
        chat,
        check,
        cards,
        bench,
        json,
        schemas_json,
        eval_sim,
        monitor,
        interval_secs,
        model_path,
        guide,
    })) = &cli.command
    {
        if *monitor {
            let json_mode = *json
                || matches!(
                    cli.output_format,
                    HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
                );
            let ws_root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            let cfg = crate::boot::monitor::DeviceMonitorConfig {
                interval_secs: *interval_secs,
                air_gap: cli.offline || crate::boot::offline_fallback::is_process_offline_mode(),
                json_output: json_mode,
                workspace_dir: ws_root,
                model_id: model_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                ..Default::default()
            };
            return crate::boot::monitor::run_monitor_cli_loop(cfg).await;
        }
        if *schemas_json {
            let schemas = crate::boot::chat::functiongemma_canonical_schemas_json();
            if matches!(
                cli.output_format,
                HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
            ) {
                println!("{}", serde_json::to_string(&schemas)?);
            } else {
                println!("{}", serde_json::to_string_pretty(&schemas)?);
            }
            return Ok(());
        }
        if *eval_sim {
            return crate::boot::sim::run_boot_env_sim_stdio().await;
        }
        if *bench {
            let mut bench_cfg = crate::boot::bench::BootstrapBenchConfig::for_host();
            if let Some(ref mp) = model_path {
                bench_cfg.model_path = Some(mp.clone());
            }
            let report = crate::boot::bench::run_bootstrap_benchmark(bench_cfg).await;
            if *json || is_structured_format(cli.output_format) {
                write_headless_stdout_line(&format_cli_json_payload(
                    &report,
                    matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                )?)?;
                *json_stdout_emitted = true;
            } else {
                println!(
                    "{}",
                    crate::boot::bench::render_bootstrap_bench_report(&report)
                );
            }
            if let Err(e) = crate::boot::bench::ensure_bootstrap_bench_passed(&report) {
                if *json_stdout_emitted {
                    crate::mark_failure_reported();
                }
                return Err(e);
            }
            return Ok(());
        }
        if *cards {
            if *json || is_structured_format(cli.output_format) {
                let cards_json: Vec<serde_json::Value> = crate::boot::cards::CARDS
                    .iter()
                    .map(|card| {
                        serde_json::json!({
                            "name": card.name,
                            "endpoint": card.endpoint,
                            "model": if card.model.is_empty() { None } else { Some(card.model) },
                            "context_length": card.context_length,
                            "notes": card.notes,
                        })
                    })
                    .collect();
                write_headless_stdout_line(&format_cli_json_payload(
                    &serde_json::json!({
                        "ok": true,
                        "cards": cards_json,
                    }),
                    matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                )?)?;
                *json_stdout_emitted = true;
            } else {
                for card in crate::boot::cards::CARDS {
                    println!(
                        "{:<28} {:<32} model={:<38} ctx={:<8} — {}",
                        card.name,
                        card.endpoint,
                        if card.model.is_empty() {
                            "<auto-detect>"
                        } else {
                            card.model
                        },
                        card.context_length,
                        card.notes
                    );
                }
            }
            return Ok(());
        }
        if *auto {
            let structured = *json || is_structured_format(cli.output_format);
            let stream_json = matches!(cli.output_format, HeadlessOutputFormat::StreamJson);
            if structured {
                output::set_json_mode(true);
            }
            let boot_report = crate::boot::wizard::run_boot_auto_with_report(
                config_path.as_ref().map(std::path::PathBuf::from),
                structured,
            )
            .await?;
            if !*guide {
                if structured {
                    write_headless_stdout_line(&format_cli_json_payload(
                        &boot_report,
                        stream_json,
                    )?)?;
                    *json_stdout_emitted = true;
                }
                return Ok(());
            }
            if structured && stream_json {
                write_headless_stdout_line(&serde_json::to_string(&serde_json::json!({
                    "type": "boot_auto",
                    "data": &boot_report,
                }))?)?;
                *json_stdout_emitted = true;
            }
            let active_model = guide_cmd::peek_configured_model_id(config_path.as_deref());
            let opts = guide_cmd::GuideCliOptions {
                models_only: false,
                tour_only: false,
                disk_only: false,
                clean_target: None,
                use_model: None,
                yes: false,
                launch_chat: false,
                json: structured,
                stream_json,
                config_path: config_path.as_ref().map(std::path::PathBuf::from),
            };
            match guide_cmd::run_guide_cli(opts, active_model.as_deref()).await {
                Ok(()) => {
                    if structured {
                        *json_stdout_emitted = true;
                    }
                    return Ok(());
                }
                Err(err) => {
                    if structured && stream_json && !crate::failure_reported() {
                        let err_text = format_cli_error_chain_compact(&err);
                        let payload =
                            build_cli_error_json("command_error", Some("boot"), &err_text);
                        let _ = write_headless_stdout_line(&serde_json::to_string(&payload)?);
                        crate::mark_failure_reported();
                    }
                    return Err(err);
                }
            }
        }
        if *check {
            if *json || is_structured_format(cli.output_format) {
                crate::config::set_config_line_suppressed(true);
            }
            let loaded = match load_async_config_with_provenance(&cli, &config_path).await {
                Ok(mut config) => {
                    if cli.offline || crate::boot::offline_fallback::is_process_offline_mode() {
                        config.agent.offline_mode = true;
                    }
                    apply_session_model_overrides(&cli, &mut config).map(|_| config)
                }
                Err(e) => Err(e),
            };
            if let Ok(ref cfg) = loaded {
                let boot_offline = cfg.agent.offline_mode
                    || crate::boot::offline_fallback::is_process_offline_mode();
                enforce_no_conflicting_boot_model_override(cfg, boot_offline)?;
            }
            let config_error = loaded.as_ref().err().map(|error| format!("{error:#}"));
            let current = loaded
                .as_ref()
                .map_err(|_| config_error.as_deref().unwrap());
            let (mut checks, _raw_ok) =
                crate::boot::check::run_boot_check_with_config(current).await;
            let native_engine_active = match loaded.as_ref().ok() {
                Some(cfg) => {
                    crate::boot::wizard::is_local_native_rust_endpoint_reachable(&cfg.endpoint)
                        .await
                }
                None => {
                    crate::boot::model::active_boot_server_kind()
                        == Some(crate::engine::EngineKind::InProcessRust)
                }
            };
            let ok = crate::boot::wizard::reconcile_boot_checks_for_native_engine_and_profile(
                &mut checks,
                loaded.as_ref().ok(),
                native_engine_active,
            );
            let offline_blocked = checks.iter().any(|c| {
                c.status == crate::boot::check::BootCheckStatus::Fail
                    && c.detail
                        .contains(crate::boot::offline_fallback::OFFLINE_EGRESS_BLOCKED_CODE)
            });
            let blocked_ep = loaded
                .as_ref()
                .ok()
                .map(|c| c.endpoint.as_str())
                .unwrap_or("");
            if *json || is_structured_format(cli.output_format) {
                let items: Vec<String> = checks.iter().map(|c| c.render()).collect();
                let payload = serde_json::json!({
                    "ok": ok,
                    "status": if ok { "ok" } else { "failed" },
                    "checks": items,
                });
                write_headless_stdout_line(&format_cli_json_payload(
                    &payload,
                    matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                )?)?;
                *json_stdout_emitted = true;
                if !ok {
                    crate::mark_failure_reported();
                    if offline_blocked {
                        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                            "boot --check",
                            blocked_ep,
                            "boot --check: non-loopback endpoint blocked while offline mode is active",
                        ));
                    }
                    anyhow::bail!("boot --check: one or more checks FAILED");
                }
            } else {
                println!();
                for check in checks {
                    println!("  {}", check.render());
                }
                if !ok {
                    if offline_blocked {
                        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                            "boot --check",
                            blocked_ep,
                            "boot --check: non-loopback endpoint blocked while offline mode is active",
                        ));
                    }
                    anyhow::bail!("boot --check: one or more checks FAILED");
                }
            }
        } else if *chat {
            crate::boot::chat::run_boot_chat_for_path(
                config_path.as_ref().map(std::path::PathBuf::from),
            )
            .await?;
        } else {
            crate::boot::wizard::run_boot_wizard_for_path(
                config_path.as_ref().map(std::path::PathBuf::from),
            )
            .await?;
            if *guide {
                let active_model = guide_cmd::peek_configured_model_id(config_path.as_deref());
                let opts = guide_cmd::GuideCliOptions {
                    models_only: false,
                    tour_only: false,
                    disk_only: false,
                    clean_target: None,
                    use_model: None,
                    yes: false,
                    launch_chat: false,
                    json: *json || is_structured_format(cli.output_format),
                    stream_json: matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                    config_path: config_path.as_ref().map(std::path::PathBuf::from),
                };
                guide_cmd::run_guide_cli(opts, active_model.as_deref()).await?;
            }
        }
        return Ok(());
    }

    // Diagnostic subcommands report the config file themselves (doctor's
    // "config file" row, llm-doctor's config sanity step): the loader's
    // startup `config:` line printed it a second (doctor: third) time.
    if matches!(
        cli.command,
        Some(Commands::Doctor { .. } | Commands::LlmDoctor)
    ) || is_structured_format(cli.output_format)
    {
        crate::config::set_config_line_suppressed(true);
    }

    // Dispatch `selfware doctor` BEFORE global `load_async_config_with_provenance`
    // so broken, unreadable, symlinked, or untrusted `-c` / `selfware.toml`
    // configurations are reported as explicit `[FAIL]` / `[WARN]` doctor checks
    // (both in text and `--output-format json` / `--json` modes) instead of
    // aborting before diagnostics run.
    if let Some(Commands::Doctor { all }) = &cli.command {
        if let Ok(mut pre_cfg) = load_async_config_with_provenance(&cli, &config_path).await {
            if cli.offline || crate::boot::offline_fallback::is_process_offline_mode() {
                pre_cfg.agent.offline_mode = true;
            }
            if apply_session_model_overrides(&cli, &mut pre_cfg).is_ok() {
                let pre_offline = pre_cfg.agent.offline_mode
                    || crate::boot::offline_fallback::is_process_offline_mode();
                enforce_no_conflicting_boot_model_override(&pre_cfg, pre_offline)?;
            }
        }
        let json_mode = is_structured_format(cli.output_format);
        let (mut report, mut loaded_cfg) = crate::doctor::run_doctor_scoped_with_provenance(
            config_path.as_deref(),
            cli.config.is_some(),
            *all,
        )
        .await;

        if let Some(ref mut cfg) = loaded_cfg {
            if cli.offline || crate::boot::offline_fallback::is_process_offline_mode() {
                cfg.agent.offline_mode = true;
            }
            if let Err(e) = apply_session_model_overrides(&cli, cfg) {
                report.checks.push(crate::doctor::DoctorCheck {
                    name: "cli model override".to_string(),
                    category: crate::doctor::Category::Configuration,
                    status: crate::doctor::CheckStatus::Missing,
                    version: None,
                    message: crate::observability::telemetry::redact_secrets(&format!("{e:#}")),
                    fix_hint: Some(
                        "Pass a valid `--model` / `--profile` name or verify `[models.*]` in selfware.toml."
                            .to_string(),
                    ),
                });
                report.health = crate::doctor::OverallHealth::Broken;
            }
        }

        let report_only = is_doctor_report_only_requested();
        let doctor_offline = cli.offline
            || crate::boot::offline_fallback::is_process_offline_mode()
            || loaded_cfg.as_ref().is_some_and(|c| c.agent.offline_mode);
        if let Some(ref cfg) = loaded_cfg {
            enforce_no_conflicting_boot_model_override(cfg, doctor_offline)?;
        }
        let offline_egress_err = loaded_cfg
            .as_ref()
            .filter(|cfg| !requires_explicit_unattended_provider_decision(cfg, doctor_offline))
            .and_then(|cfg| {
                crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
                    &cfg.endpoint,
                    cfg.agent.offline_mode,
                )
                .err()
            });
        if json_mode {
            let mut llm_ok = true;
            let llm_section = if let (Some(ref cfg), Some(ref off_err)) =
                (&loaded_cfg, &offline_egress_err)
            {
                llm_ok = false;
                Some(serde_json::json!({
                    "healthy": false,
                    "endpoint": crate::config::redact_endpoint(&cfg.endpoint),
                    "model": cfg.model,
                    "failure_class": "offline_egress_blocked",
                    "detail": crate::observability::telemetry::redact_secrets(&off_err.to_string()),
                }))
            } else if report.exit_code() == 0 {
                if let Some(ref cfg) = loaded_cfg {
                    if requires_explicit_unattended_provider_decision(cfg, doctor_offline) {
                        // Never contact the compiled hosted default on an unconfigured fresh install (`A-P2-23`).
                        llm_ok = false;
                        Some(serde_json::json!({
                            "healthy": false,
                            "status": "unconfigured",
                            "endpoint": crate::config::redact_endpoint(&cfg.endpoint),
                            "model": cfg.model,
                            "reachable": false,
                            "coding_ready": false,
                            "readiness_level": crate::boot::ReadinessEvidenceLevel::Unconfigured,
                            "failure_class": "unconfigured",
                            "detail": "No config file or explicit `--endpoint` configured; skipped contacting compiled hosted default.",
                            "remediation": "Run `selfware guide --use lfm3 --yes` or `selfware boot` to configure an explicit local or hosted provider.",
                        }))
                    } else {
                        let mut doctor_cfg = cfg.clone();
                        let started_diag_boot =
                            maybe_autostart_cached_boot_server_for_diagnostics(&mut doctor_cfg)
                                .await;
                        let (healthy, status_label, diag, llm_rep) = probe_llm_doctor_json_verdict(
                            &doctor_cfg,
                            std::time::Duration::from_secs(15),
                        )
                        .await;
                        if started_diag_boot {
                            crate::boot::model::shutdown_all_boot_servers_async().await;
                        }
                        llm_ok = healthy;
                        Some(serde_json::json!({
                            "healthy": healthy,
                            "status": status_label,
                            "endpoint": diag.endpoint,
                            "model": cfg.model,
                            "reachable": diag.reachable,
                            "coding_ready": llm_rep.as_ref().is_some_and(|r| r.coding_ready),
                            "readiness_level": llm_rep.as_ref().map(|r| r.readiness_level),
                            "failure_class": diag.failure_class,
                            "http_status": diag.http_status,
                            "latency_ms": llm_rep.as_ref().and_then(|r| r.latency_ms).or(diag.latency_ms),
                            "served_models": diag.served_models,
                            "connection_test": llm_rep.as_ref().and_then(|r| r.connection_test.as_ref()),
                            "detail": diag.detail,
                            "remediation": diag.remediation,
                        }))
                    }
                } else {
                    None
                }
            } else {
                None
            };

            let payload = report.to_json_value(llm_section);
            let combined_code = report.combined_exit_code(payload.get("llm_endpoint"));
            write_headless_stdout_line(&format_cli_json_payload(
                &payload,
                matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
            )?)?;
            *json_stdout_emitted = true;
            if let Some(off_err) = offline_egress_err {
                crate::mark_failure_reported();
                return Err(off_err);
            }
            if combined_code == i32::from(crate::errors::EXIT_SAFETY_ERROR) {
                crate::mark_failure_reported();
                let blocked_ep = loaded_cfg
                    .as_ref()
                    .map(|c| c.endpoint.as_str())
                    .unwrap_or("");
                return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                    "doctor",
                    blocked_ep,
                    "doctor: non-loopback LLM endpoint blocked while offline mode is active",
                ));
            }
            if report.exit_code() != 0 || !llm_ok {
                crate::mark_failure_reported();
                let is_live_endpoint_failure =
                    combined_code == i32::from(crate::errors::EXIT_ENDPOINT_ERROR);
                let readiness_level = payload
                    .get("llm_endpoint")
                    .and_then(|v| v.get("readiness_level"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(if is_live_endpoint_failure {
                        "config_written_unverified"
                    } else {
                        "unconfigured"
                    })
                    .to_string();
                let detail = payload
                    .get("llm_endpoint")
                    .and_then(|v| v.get("detail"))
                    .and_then(|v| v.as_str())
                    .filter(|_| report.exit_code() == 0)
                    .map(|d| format!("doctor: {d}"))
                    .unwrap_or_else(|| {
                        format!(
                            "doctor: one or more local setup or configuration checks failed (exit code {combined_code})"
                        )
                    });
                return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                    readiness_level,
                    shadowed: false,
                    live_endpoint_failure: is_live_endpoint_failure,
                    detail,
                }));
            }
            return Ok(());
        }

        report.print();
        if let Some(off_err) = offline_egress_err {
            return Err(off_err);
        }
        let code = report.exit_code();
        if code != 0 {
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured
                    .as_str()
                    .to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: format!(
                    "doctor: one or more local setup or configuration checks failed (exit code {code})"
                ),
            }));
        }
        let cfg = loaded_cfg.expect("loaded_cfg is Some when doctor exit_code == 0");
        if requires_explicit_unattended_provider_decision(&cfg, doctor_offline) {
            println!();
            println!(
                "  LLM Endpoint: unconfigured (skipped contacting compiled hosted default `{}` without explicit provider configuration).",
                crate::config::redact_endpoint(&cfg.endpoint)
            );
            println!(
                "  Next step: run `selfware guide --use lfm3 --yes` or `selfware boot` to configure a local or hosted backend."
            );
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured
                    .as_str()
                    .to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: "doctor: no explicit LLM provider configured (run `selfware guide --use lfm3 --yes` or `selfware boot`)".to_string(),
            }));
        }
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            &cfg.endpoint,
            cfg.agent.offline_mode,
        )?;
        let mut doctor_cfg = cfg;
        let started_diag_boot =
            maybe_autostart_cached_boot_server_for_diagnostics(&mut doctor_cfg).await;
        let llm_res =
            crate::llm_doctor::run_llm_doctor_with_options(&doctor_cfg, report_only).await;
        if started_diag_boot {
            crate::boot::model::shutdown_all_boot_servers_async().await;
        }
        llm_res?;
        return Ok(());
    }

    let effective_config_path = guide_keep_warm_handoff
        .as_ref()
        .and_then(|r| r.config_saved_to.as_ref())
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| config_path.clone());

    // Handle `--validate-config` explicitly so broken TOML / validation failures
    // emit structured JSON in `--output-format json` / `--json` mode.
    if cli.validate_config {
        let json_mode = is_structured_format(cli.output_format);
        let validation_outcome: Result<Config> = async {
            let mut cfg = load_async_config_with_provenance(&cli, &effective_config_path).await?;
            apply_session_model_overrides(&cli, &mut cfg)?;
            if cli.offline || crate::boot::offline_fallback::is_process_offline_mode() {
                cfg.agent.offline_mode = true;
            }
            enforce_no_conflicting_boot_model_override(
                &cfg,
                cfg.agent.offline_mode || crate::boot::offline_fallback::is_process_offline_mode(),
            )?;
            if let Some(spec) = cli.debug.as_deref() {
                let cli_dbg = crate::config::DebugConfig::from_channel_list(spec);
                cfg.debug.merge_cli(&cli_dbg);
                cfg.debug.apply_env_overrides();
            }
            apply_cli_limit_overrides(&cli, &mut cfg);
            cfg.validate_async().await?;
            Ok(cfg)
        }
        .await;

        return match validation_outcome {
            Ok(cfg) => {
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": true,
                        "valid": true,
                        "status": "valid",
                        "config_path": cfg.loaded_config_path().map(|p| p.display().to_string()),
                        "endpoint": crate::config::redact_endpoint(&cfg.endpoint),
                        "model": cfg.model,
                        "offline": cfg.agent.offline_mode || crate::boot::offline_fallback::is_process_offline_mode(),
                    });
                    write_headless_stdout_line(&format_cli_json_payload(
                        &payload,
                        matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                    )?)?;
                    *json_stdout_emitted = true;
                } else {
                    println!("{} Configuration is valid.", Glyphs::bloom());
                }
                Ok(())
            }
            Err(e) => {
                let redacted = crate::observability::telemetry::redact_secrets(&format!("{e:#}"));
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": false,
                        "valid": false,
                        "status": "invalid",
                        "config_path": effective_config_path,
                        "error": redacted,
                    });
                    write_headless_stdout_line(&format_cli_json_payload(
                        &payload,
                        matches!(cli.output_format, HeadlessOutputFormat::StreamJson),
                    )?)?;
                    *json_stdout_emitted = true;
                    crate::mark_failure_reported();
                } else {
                    eprintln!(
                        "{} Configuration validation failed: {}",
                        Glyphs::frost(),
                        redacted
                    );
                    crate::mark_failure_reported();
                }
                Err(e)
            }
        };
    }

    let mut config = load_async_config_with_provenance(&cli, &effective_config_path).await?;
    // `P1.4` / `§3.5`: Apply `[ui]` accessibility settings from config file immediately in production,
    // strictly honoring `CLI flags > Environment variables > Config file [ui] > Defaults`.
    let post_load_ui_accessibility = peek_config_ui_accessibility(
        cli.config.as_deref(),
        effective_config_path.as_deref(),
        original_cwd.as_deref(),
    );
    apply_production_ui_accessibility_with_peeked(
        &cli,
        Some(&config.ui),
        Some(&post_load_ui_accessibility),
        theme_explicitly_set,
    );

    crate::resources::teardown::configure_session_deadline(std::time::Duration::from_secs(
        config.resources.teardown_deadline_secs,
    ));

    // Report (never reap) resources earlier sessions left behind: one line
    // on stderr, registry only — no container runtime calls on startup.
    if !cli.quiet {
        if let Some(line) = crate::resources::reaper::startup_report(
            crate::resources::ResourceRegistry::global(),
            &crate::resources::SystemDriver::default(),
        ) {
            eprintln!("{line}");
        }
    }

    apply_session_model_overrides(&cli, &mut config)?;
    if let Some(ref handoff) = guide_keep_warm_handoff {
        handoff.apply_keep_warm_to_config(&mut config);
    }
    let skip_boot_autostart = command_skips_boot_autostart(&cli);
    let is_chat_or_dashboard = |cmd: &Option<Commands>| -> bool {
        match cmd {
            Some(Commands::Chat) => true,
            Some(Commands::Guide {
                launch_chat: true, ..
            }) => true,
            #[cfg(feature = "tui")]
            Some(Commands::Dashboard) => true,
            _ => false,
        }
    };
    let is_structured_output = matches!(
        cli.output_format,
        HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
    );
    let is_interactive_tui = cli.prompt.is_none()
        && !cli.continue_flag
        && cli.resume_session.is_none()
        && !cli.autocontinue
        && (cli.command.is_none() || is_chat_or_dashboard(&cli.command))
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout());
    let is_headless_prompt_or_run = !is_interactive_tui
        && (cli.prompt.is_some() || matches!(cli.command, Some(Commands::Run { .. })));
    let offline_forced_startup =
        cli.offline || crate::boot::offline_fallback::is_offline_forced(&config);
    if !matches!(cli.command, Some(Commands::Init { .. })) {
        if let Some(conflict_err) =
            check_conflicting_boot_model_override(&config, offline_forced_startup)
        {
            let emits_session_result = cli.prompt.is_some()
                || cli.continue_flag
                || cli.autocontinue
                || matches!(
                    cli.command,
                    Some(Commands::Run { .. } | Commands::Resume { .. })
                );
            if emits_session_result && is_structured_format(cli.output_format) {
                output::set_json_mode(true);
                emit_pre_agent_failed_session_result(
                    &config,
                    &conflict_err,
                    cli.output_format,
                    json_stdout_emitted,
                )?;
            }
            return Err(conflict_err);
        }
    }
    if cli.allow_offline_fallback {
        config.agent.auto_offline_fallback = true;
        config.sources.set(
            "agent.auto_offline_fallback",
            crate::config::ConfigSource::CliArg("--allow-offline-fallback".into()),
        );
    }
    let mut boot_server_started = guide_keep_warm_handoff
        .as_ref()
        .is_some_and(|r| r.warm_endpoint.is_some());
    let mut provisioning_choice_completed = false;
    let mut retargeted_bare_defaults = false;
    if !skip_boot_autostart {
        if !offline_forced_startup
            && crate::boot::model::find_boot_model_spec(&config.model).is_some()
            && config.source_of("endpoint") == crate::config::ConfigSource::Default
        {
            let user_explicit_ctx =
                crate::config::unpack::provenance_is_user_set(&config, "context_length");
            let target_ctx = if user_explicit_ctx {
                config.context_length
            } else if config.model.eq_ignore_ascii_case("boot-assistant") {
                crate::boot::model::FUNCTIONGEMMA_CTX_32K
            } else {
                crate::boot::model::resolve_boot_model_context(Some(&config.model), None)
            };
            config.endpoint = format!("http://127.0.0.1:{}/v1", crate::boot::model::SERVER_PORT);
            config
                .sources
                .set("endpoint", crate::config::ConfigSource::AutoConfig);
            if !user_explicit_ctx {
                config.context_length = target_ctx;
            }
            config.sync_default_model_profile();
        } else if is_interactive_tui
            && config.loaded_config_path().is_none()
            && config.source_of("endpoint") == crate::config::ConfigSource::Default
            && !should_skip_calibration(&cli, &config)
            && !offline_forced_startup
            && !cli.unattended
        {
            // `P0.1`: Present ONE informed 5-option choice BEFORE any retargeting,
            // model download/preparation, server spawn, or `auto_calibrate`.
            match run_live_informed_provisioning_choice(&mut config).await? {
                ProvisioningExecutionOutcome::ExitCleanly => return Ok(()),
                ProvisioningExecutionOutcome::ContinueSession {
                    boot_server_started: started,
                } => {
                    boot_server_started = boot_server_started || started;
                    provisioning_choice_completed = true;
                }
            }
        } else if !offline_forced_startup
            && (is_headless_prompt_or_run || !is_interactive_tui || cli.unattended)
            && config.loaded_config_path().is_none()
            && config.source_of("endpoint") == crate::config::ConfigSource::Default
            && config.source_of("model") == crate::config::ConfigSource::Default
            && !should_skip_calibration(&cli, &config)
            && std::env::var("SELFWARE_BOOT_MODEL")
                .ok()
                .is_some_and(|v| !v.trim().is_empty())
        {
            retarget_config_to_boot_assistant(
                &mut config,
                format!("http://127.0.0.1:{}/v1", crate::boot::model::SERVER_PORT),
            );
            retargeted_bare_defaults = true;
        }
    }
    if crate::config::unpack::is_non_chat_model_id(&config.model) {
        let src_note = config
            .loaded_config_path()
            .map(|p| format!(" (loaded from {})", p.display()))
            .unwrap_or_default();
        tracing::warn!(
            "Configured model '{}'{} appears to be an embedding/reranker model rather than a chat model",
            config.model,
            src_note
        );
        if is_interactive_tui && !cli.quiet && !is_structured_output {
            eprintln!(
                "Warning: Configured model '{}'{} is an embedding/reranker model and cannot serve chat completions.\n  Run `selfware boot` (or `-m boot-assistant` for local FunctionGemma, or remove stale `./selfware.toml`) to switch to a chat model.",
                config.model, src_note
            );
        }
    }
    if !skip_boot_autostart
        && !boot_server_started
        && !offline_forced_startup
        && crate::boot::model::is_boot_server_endpoint(&config.endpoint)
    {
        let user_explicit_ctx =
            crate::config::unpack::provenance_is_user_set(&config, "context_length");
        match crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
            Some(&config.model),
            Some(config.context_length),
            user_explicit_ctx,
        )
        .await
        {
            Ok(_url)
                if crate::boot::model::active_boot_server_kind()
                    == Some(crate::engine::EngineKind::StubHarness) =>
            {
                // `P0.1`: Never present `StubHarness` as a coding backend.
                let stub_err = anyhow::anyhow!(
                    "Refusing non-neural EngineKind::StubHarness as a coding backend"
                );
                return Err(resolve_failed_local_startup(&config, &stub_err));
            }
            Ok(base_url) => {
                config.endpoint = base_url;
                if !user_explicit_ctx {
                    if let Some(actual_ctx) =
                        crate::boot::model::active_native_boot_server_context()
                    {
                        config.context_length = actual_ctx;
                    }
                }
                config.sync_default_model_profile();
                boot_server_started = true;
            }
            Err(e) => {
                // `P0.1`: Never silently reset a local backend back to the hosted default
                // (`https://llm.selfware.design/v1`) and never spawn `StubHarness`.
                tracing::warn!(
                    "Failed to start local neural boot server for '{}': {e:#}",
                    config.model
                );
                return Err(resolve_failed_local_startup(&config, &e));
            }
        }
        if retargeted_bare_defaults && boot_server_started && !cli.quiet {
            let pc_caps = crate::engine::hardware_probe::probe_pc_capabilities();
            let notice = crate::boot::chat::format_cold_start_onboarding_notice(
                &pc_caps,
                crate::boot::model::active_boot_server_kind(),
            );
            eprintln!("{notice}");
        }
    }
    if cli.offline || crate::boot::offline_fallback::is_process_offline_mode() {
        config.agent.offline_mode = true;
    }
    if config.agent.offline_mode {
        crate::boot::offline_fallback::set_process_offline_mode(true);
    }
    if (offline_forced_startup || crate::boot::offline_fallback::is_offline_forced(&config))
        && !matches!(cli.command, Some(Commands::Config { .. }))
    {
        if !skip_boot_autostart {
            ensure_offline_boot_endpoint_not_stale_or_stub(&mut config).await;
        }
        apply_offline_local_model_runtime_guards(&mut config);
    }
    if !skip_boot_autostart
        && !crate::boot::offline_fallback::is_offline_forced(&config)
        && !requires_explicit_unattended_provider_decision(&config, offline_forced_startup)
    {
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(800),
            config.discover_sglang_capabilities(),
        )
        .await;
    }

    // Tell the tokenizer which model is configured so it can pick a matching
    // HF tokenizer. It must NOT reload the config itself: a mid-session
    // `Config::load(None)` ignores `-c` and prints a spurious
    // `config: <path>` line into the session output (P2-11).
    crate::token_count::set_configured_model(&config.model);

    // ── Merge CLI debug flag onto config + re-apply env overrides ──
    // Precedence: defaults < TOML < CLI flag < env vars.  `Config::load`
    // already applied env overrides once after TOML parse; merging CLI on
    // top and re-applying env keeps env strictly the highest priority.
    if let Some(spec) = cli.debug.as_deref() {
        let cli_dbg = crate::config::DebugConfig::from_channel_list(spec);
        config.debug.merge_cli(&cli_dbg);
        config.debug.apply_env_overrides();
    }

    // ── Wire headless limit flags into config ──
    apply_cli_limit_overrides(&cli, &mut config);
    if cli.max_turns.is_some()
        || cli.max_budget_tokens.is_some()
        || cli.max_wall_secs.is_some()
        || cli.max_cost_usd.is_some()
    {
        config.validate()?;
    }

    // ── Auto-calibration: strictly opt-in via `selfware autoconfig` / `selfware unpack` (`P0.1` / `P1.1`) ──
    // Bare interactive launches go through `prompt_informed_provisioning_choice_io` above,
    // and headless launches never silently port-scan, spawn daemons, pull models, or mutate `selfware.toml`.
    let _ = provisioning_choice_completed;

    // Resolve execution mode: explicit CLI flags > --mode > env var (from Config::load)
    let exec_mode = if cli.daemon {
        ExecutionMode::Daemon
    } else if cli.yolo {
        ExecutionMode::Yolo
    } else if let Some(mode) = cli.mode {
        mode
    } else {
        config.execution_mode // Preserve SELFWARE_MODE env var / default
    };

    // Apply execution mode to config — record provenance for `config show` and interactive gates.
    config.execution_mode = exec_mode;
    if cli.daemon || cli.yolo || cli.mode.is_some() {
        let flag = if cli.daemon {
            "--daemon"
        } else if cli.yolo {
            "--yolo"
        } else {
            "--mode"
        };
        config.sources.set(
            "execution_mode",
            crate::config::ConfigSource::CliArg(flag.into()),
        );
    }

    if cli.sandbox {
        config.yolo.sandbox = true;
        config.sources.set(
            "yolo.sandbox",
            crate::config::ConfigSource::CliArg("--sandbox".into()),
        );
    }
    if let Some(ref image) = cli.sandbox_image {
        let trimmed = image.trim();
        if !trimmed.is_empty() {
            config.yolo.sandbox_image = Some(trimmed.to_string());
            config.sources.set(
                "yolo.sandbox_image",
                crate::config::ConfigSource::CliArg("--sandbox-image".into()),
            );
        }
    }
    if cli.allow_destructive {
        config.yolo.allow_destructive_shell = true;
        config.sources.set(
            "yolo.allow_destructive_shell",
            crate::config::ConfigSource::CliArg("--allow-destructive".into()),
        );
    }
    if cli.unattended {
        config.yolo.unattended = true;
        config.sources.set(
            "yolo.unattended",
            crate::config::ConfigSource::CliArg("--unattended".into()),
        );
    }
    if config.yolo.sandbox {
        crate::tools::shell_exec::set_container_sandbox_enabled(true);
    }
    if let Some(ref image) = config.yolo.sandbox_image {
        crate::tools::shell_exec::set_container_sandbox_image(Some(image.clone()));
    }

    if config.execution_mode == ExecutionMode::Daemon {
        let addr = "127.0.0.1:9090"
            .parse()
            .map_err(|e| anyhow::anyhow!("Failed to parse Prometheus address: {}", e))?;
        if let Err(e) = crate::telemetry::start_prometheus_exporter(addr) {
            tracing::warn!("Failed to start prometheus exporter: {}", e);
        } else {
            tracing::info!("Prometheus metrics exporter started on {}", addr);
        }
    }

    // Start the resource monitor for all run modes: without this, `[resources]`
    // config (GPU temperature/memory thresholds, memory
    // warning/critical/emergency thresholds, disk max_usage_percent) is
    // parsed but nothing ever constructs a ResourceManager or ticks its
    // monitor loop, so the OOM circuit breaker, GPU overheat throttle, and
    // disk-full guard never actually run -- an operator configuring
    // conservative thresholds for a long autonomous run gets no protection
    // at all. `_resource_monitor_shutdown_tx` is held until `run()` returns;
    // dropping it then IS the shutdown signal — `monitor_loop` treats a
    // dropped sender (not only an explicit `true`) as stop, so the monitor
    // task exits promptly instead of busy-spinning /proc scans on every
    // command exit.
    let _resource_monitor_shutdown_tx = {
        match crate::resource::ResourceManager::new(&config.resources).await {
            Ok(manager) => {
                let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
                tokio::spawn(async move {
                    manager.monitor_loop(shutdown_rx).await;
                });
                tracing::info!(
                    "Resource monitor started (GPU/memory/disk thresholds now enforced)"
                );
                Some(shutdown_tx)
            }
            Err(e) => {
                tracing::warn!("Failed to start resource monitor: {}", e);
                None
            }
        }
    };

    // Apply UI settings from config file first, then enforce strict
    // `CLI flags > Environment variables > Config file [ui] > Defaults` accessibility precedence.
    config.apply_ui_settings();
    apply_production_ui_accessibility(&cli, Some(&config.ui), theme_explicitly_set);

    // CLI flags override config for compact/verbose/show_tokens
    let compact = cli.compact || config.ui.compact_mode;
    let verbose = cli.verbose || config.ui.verbose_mode;
    let show_tokens = cli.show_tokens || config.ui.show_tokens;

    config.compact_mode = compact;
    config.verbose_mode = verbose;
    config.show_tokens = show_tokens;

    // Record CLI-arg provenance for the override flags.
    if cli.compact {
        config.sources.set(
            "ui.compact_mode",
            crate::config::ConfigSource::CliArg("--compact".into()),
        );
    }
    if cli.verbose {
        config.sources.set(
            "ui.verbose_mode",
            crate::config::ConfigSource::CliArg("--verbose".into()),
        );
    }
    if cli.show_tokens {
        config.sources.set(
            "ui.show_tokens",
            crate::config::ConfigSource::CliArg("--show-tokens".into()),
        );
    }

    // Apply plan mode from CLI
    if cli.plan {
        config.plan_mode = true;
        config.sources.set(
            "plan_mode",
            crate::config::ConfigSource::CliArg("--plan".into()),
        );
    }
    // Record `--debug` provenance when the flag is present.
    if cli.debug.is_some() {
        config.sources.set(
            "debug",
            crate::config::ConfigSource::CliArg("--debug".into()),
        );
    }

    // Initialize output control with merged settings
    output::init(compact, verbose, show_tokens);
    output::set_quiet(cli.quiet);
    // Streaming responses are printed live, so final_answer must not re-print
    // the same content afterward (prevents the double-printed answer).
    output::set_streaming_mode(config.agent.streaming);
    // A structured output format applies to ALL commands (e.g.
    // `runs list --output-format json`), not only the headless prompt path, so
    // machine-readable output isn't polluted by human tables/prose.
    if matches!(
        cli.output_format,
        HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
    ) {
        output::set_json_mode(true);
    }

    let mut ctx =
        WorkshopContext::from_config(&config.endpoint, &config.model).with_mode(exec_mode);
    if offline_forced_startup || crate::boot::offline_fallback::is_offline_forced(&config) {
        ctx.is_local_model = true;
    }

    // `--coordinator` is global (so it can follow the subcommand) but only
    // means something to `multi-chat`; say so instead of silently ignoring it.
    if cli.coordinator && !matches!(cli.command, Some(Commands::MultiChat { .. })) {
        eprintln!("note: --coordinator only affects `multi-chat`; ignoring it for this command");
    }
    // `--max-turns` bounds the single-agent ReAct loop; multi-chat agents
    // each make exactly one completion, so the flag has no meaning there
    // (P0-3). Don't hard-fail — just say it.
    if cli.max_turns.is_some() && matches!(cli.command, Some(Commands::MultiChat { .. })) {
        eprintln!(
            "note: --max-turns has no effect in multi-chat mode \
             (each agent makes a single completion)"
        );
    }
    if cli.max_turns.is_some() && matches!(cli.command, Some(Commands::ArtifactHarness { .. })) {
        eprintln!(
            "note: --max-turns has no effect in artifact-harness mode; use --rounds to bound analysis and typed message reactivation"
        );
    }

    // --continue (claude -c parity, long-only so -c stays --config): resume
    // the MOST RECENT journal entry via the exact `resume <task-id>` path.
    if cli.continue_flag {
        if cli.command.is_some() || cli.prompt.is_some() {
            anyhow::bail!(
                "--continue cannot be combined with a subcommand or -p (it resumes the latest session)"
            );
        }
        // Only entries that carry a real user task are eligible: session-exit
        // placeholders ("interactive session exit" from earlier builds) and
        // step-0 saves with no user message have no instruction, and resuming
        // one ran an instruction-less agent turn that mutated files.
        let manager = anyhow::Context::context(
            crate::checkpoint::CheckpointManager::default_path(),
            "Failed to initialize checkpoint manager",
        )?;
        let selection = manager.latest_continuable_task()?;
        if !selection.skipped.is_empty() && !cli.quiet {
            eprintln!(
                "--continue: skipping {} newer journal entr{} with no user task to resume:",
                selection.skipped.len(),
                if selection.skipped.len() == 1 {
                    "y"
                } else {
                    "ies"
                }
            );
            for (summary, reason) in &selection.skipped {
                eprintln!("  {} ({})", summary.task_id, reason.describe());
            }
        }
        let Some(latest) = selection.selected.as_ref() else {
            if selection.skipped.is_empty() {
                anyhow::bail!("--continue: no sessions to continue (journal is empty)");
            }
            anyhow::bail!(
                "--continue: no session with a user task to continue ({} placeholder/empty \
                 entr{} skipped). Start a new task, or `selfware resume <task-id>` to \
                 resume a specific entry explicitly.",
                selection.skipped.len(),
                if selection.skipped.len() == 1 {
                    "y"
                } else {
                    "ies"
                }
            );
        };
        let is_structured = is_structured_format(cli.output_format);
        if is_structured {
            output::set_json_mode(true);
        }
        enforce_unattended_provider_decision_with_session_result(
            &config,
            offline_forced_startup,
            cli.output_format,
            json_stdout_emitted,
        )?;
        if !cli.quiet && !is_structured {
            println!(
                "{} Resuming latest session: {}{}",
                Glyphs::bookmark(),
                journal_title(&latest.task_description, 60),
                latest.edited_suffix()
            );
        }
        let agent = Agent::resume(config, &latest.task_id).await?;
        return run_resumed_agent(agent, cli.quiet, cli.output_format).await;
    }

    // --autocontinue: resume the most recent unfinished task of THIS workspace
    // at startup so a long task interrupted mid-run (crash/restart/machine
    // hiccup) survives via its checkpoint, using the exact same resume+continue
    // path as `selfware resume <id>`. Implicit and conservative on three axes:
    // an explicit subcommand, -p prompt, --continue, or --resume-session
    // argument always wins and suppresses the auto-resume; only checkpoints
    // recorded for the CURRENT working directory are eligible (a task from
    // another repository must never be pulled into this one); and eligibility
    // is InProgress checkpoints plus Failed checkpoints whose terminal stop is
    // the iteration-cap family (see terminal_stop_allows_autochain) — Paused
    // and every other failure class stay explicit-`resume` territory.
    // Nothing eligible → normal startup (announced).
    if cli.autocontinue {
        if !autocontinue_should_run(
            cli.command.is_some(),
            cli.prompt.is_some(),
            cli.continue_flag,
            cli.resume_session.is_some(),
        ) {
            if !cli.quiet {
                output::chrome_line(&format!(
                    "{} --autocontinue ignored — explicit task/resume argument given",
                    Glyphs::sprout()
                ));
            }
        } else {
            let workspace = current_workspace_identity()?;
            let checkpoint_manager = crate::checkpoint::CheckpointManager::default_path()?;
            match checkpoint_manager.latest_autoresumable_task(&workspace)? {
                Some(latest) => {
                    let is_structured = is_structured_format(cli.output_format);
                    if is_structured {
                        output::set_json_mode(true);
                    }
                    enforce_unattended_provider_decision_with_session_result(
                        &config,
                        offline_forced_startup,
                        cli.output_format,
                        json_stdout_emitted,
                    )?;
                    if !cli.quiet && !is_structured {
                        println!(
                            "{} Auto-resuming task {} from checkpoint — {}{}",
                            Glyphs::bookmark(),
                            latest.task_id.as_str().emphasis(),
                            journal_title(&latest.task_description, 60),
                            latest.edited_suffix()
                        );
                    }
                    tracing::info!(
                        task_id = %latest.task_id,
                        workspace = %workspace,
                        "auto-resuming in-progress task from this workspace"
                    );
                    let agent = Agent::resume(config, &latest.task_id).await?;
                    return run_resumed_agent(agent, cli.quiet, cli.output_format).await;
                }
                None => {
                    tracing::info!(
                        workspace = %workspace,
                        "no in-progress task from this workspace found; starting normally"
                    );
                    if !cli.quiet {
                        output::chrome_line(&format!(
                            "{} --autocontinue: no in-progress task in this workspace to resume — starting normally",
                            Glyphs::sprout()
                        ));
                    }
                }
            }
        }
    }

    // Headless mode: run prompt directly and exit (like qwen -p)
    if let Some(prompt) = cli.prompt {
        use std::io::IsTerminal;

        // Support reading from stdin with "-p -"
        let actual_prompt = if prompt == "-" {
            use std::io::{self, Read};
            let mut buffer = String::new();
            io::stdin().read_to_string(&mut buffer)?;
            buffer.trim().to_string()
        } else {
            prompt
        };

        if actual_prompt.is_empty() {
            anyhow::bail!("Empty prompt provided");
        }

        // `-p` combined with `multi-chat` is a multi-agent one-shot fan-out,
        // not the single-agent headless path below — previously this silently
        // degraded to single-agent, ignoring both multi-chat and
        // --coordinator (P1-4). Route it before the interactive-confirmation
        // guard: multi-chat agents make no tool calls, so there is nothing
        // to confirm even without a terminal on stdin.
        if let Some(Commands::MultiChat { concurrency, task }) = &cli.command {
            if let Some(positional) = task {
                anyhow::bail!(
                    "task supplied twice: via -p and as the `multi-chat` positional \
                     argument ('{}'); pass it once",
                    positional
                );
            }
            enforce_unattended_provider_decision(&config, offline_forced_startup)?;
            return run_multi_chat_one_shot(
                &config,
                &ctx,
                *concurrency,
                cli.coordinator,
                &actual_prompt,
                cli.output_format,
                cli.quiet,
            )
            .await;
        }
        if let Some(Commands::Orchestrate(OrchestrateArgs {
            task,
            roles,
            concurrency,
            max_depth,
            timeout,
        })) = &cli.command
        {
            if let Some(positional) = task {
                anyhow::bail!(
                    "task supplied twice: via -p and as the `orchestrate` positional \
                     argument ('{}'); pass it once",
                    positional
                );
            }
            enforce_unattended_provider_decision(&config, offline_forced_startup)?;
            return orchestrate_cmd::run_orchestrate_one_shot(
                config,
                &ctx,
                &actual_prompt,
                orchestrate_cmd::OrchestrateOptions {
                    roles: roles.clone(),
                    concurrency: *concurrency,
                    max_depth: *max_depth,
                    timeout_secs: *timeout,
                },
                cli.output_format,
                cli.quiet,
            )
            .await;
        }

        let is_json = cli.output_format == HeadlessOutputFormat::Json;
        let is_stream_json = cli.output_format == HeadlessOutputFormat::StreamJson;
        let is_structured = is_json || is_stream_json;

        // In JSON/stream-JSON modes, suppress all human-oriented stdout so
        // only valid machine-readable JSON is emitted.
        if is_structured {
            output::set_json_mode(true);
        }

        enforce_unattended_provider_decision_with_session_result(
            &config,
            offline_forced_startup,
            cli.output_format,
            json_stdout_emitted,
        )?;

        // Headless Normal mode runs read-only tools; the first call that
        // needs a confirmation nobody can give stops the run with the typed
        // ConfirmationRequired error before it executes (see
        // `headless::headless_normal_mode_notice`).
        if let Some(notice) =
            headless::headless_normal_mode_notice(exec_mode, std::io::stdin().is_terminal())
        {
            if !cli.quiet {
                eprintln!("{notice}");
            }
        }

        let compact_conversational_prompt =
            !cli.verbose && crate::agent::chat_turn::is_pure_chat(&actual_prompt);

        if !cli.quiet && !is_structured && !compact_conversational_prompt {
            write_headless_stdout_line(&render_workshop_header_with_offline(
                &ctx,
                offline_forced_startup,
            ))?;
            write_headless_stdout_line(&format!(
                "\n{} {}\n",
                Glyphs::gear(),
                "Headless Mode".workshop_title()
            ))?;
        }

        let activate_initial_offline_fallback =
            preflight_or_rescue_llm_endpoint_with_fallback_intent(&mut config, cli.quiet).await?;
        let start = std::time::Instant::now();
        let mut agent = Agent::new(config)
            .await?
            .with_confirmation_timeout(ONE_SHOT_CONFIRM_TIMEOUT);
        if activate_initial_offline_fallback {
            let banner = agent
                .activate_offline_fallback_live_with_reason(
                    None,
                    false,
                    "initial_startup_primary_unreachable",
                    Some(&actual_prompt),
                )
                .await?;
            if !cli.quiet {
                eprintln!("{banner}");
            }
        }
        // Resume named session if --resume-session was provided (headless path)
        if let Some(ref session_name) = cli.resume_session {
            resume_named_session_or_bail(
                || agent.resume_named_session(session_name),
                session_name,
                !cli.quiet && !is_structured,
            )?;
        }
        let mut emitters: Vec<std::sync::Arc<dyn crate::agent::progress::ProgressEmitter>> =
            Vec::new();
        let jsonl =
            is_stream_json.then(|| std::sync::Arc::new(headless::JsonlProgressEmitter::new()));
        if let Some(jsonl) = &jsonl {
            emitters.push(jsonl.clone());
        } else if !cli.quiet && !is_structured && crate::output::is_verbose() {
            // Structured event lines are `--verbose` diagnostics (see
            // `resume_progress_emitter`).
            emitters.push(std::sync::Arc::new(
                crate::agent::progress::StderrProgressEmitter::new(),
            ));
        }
        #[cfg(feature = "bench-harness")]
        {
            if let Ok(result_dir) = std::env::var("SELFWARE_RESULT_DIR") {
                let trace_path = std::path::PathBuf::from(result_dir).join("trace.jsonl");
                if let Ok(emitter) =
                    crate::bench_harness::swebench_pro::trace::TraceProgressEmitter::new(
                        &trace_path,
                    )
                {
                    emitters.push(std::sync::Arc::new(emitter));
                }
            }
        }
        if !emitters.is_empty() {
            agent = agent.with_progress_emitter(std::sync::Arc::new(
                crate::agent::progress::MultiProgressEmitter::new(emitters),
            ));
        }
        // Capture the agent's final answer for the structured result. The
        // answer text is only reachable through the terminal `Completed`
        // event (the public conduit to `last_assistant_response`), so the
        // capture emitter is attached before the run starts.
        let answer_capture = headless::AnswerCapture::new();
        agent = agent.with_event_emitter(answer_event_emitter(&answer_capture, jsonl.as_deref()));
        let baseline = patch_baseline_for(cli.output_format);
        let run_result = agent.run_task(&actual_prompt).await;
        let duration_ms = start.elapsed().as_millis() as u64;
        if let Some(jsonl) = &jsonl {
            jsonl.flush_text();
        }

        let run_summary = agent.run_summary();
        let finished_as_zero_tool_chat =
            compact_conversational_prompt && run_result.is_ok() && run_summary.turns == 0;
        let mut stdout_write_err: Option<anyhow::Error> =
            jsonl.as_ref().and_then(|j| j.take_io_error().err());
        if !cli.quiet && !is_structured && !finished_as_zero_tool_chat {
            if let Err(err) =
                write_headless_stdout_line(&crate::output::hyperlink::linkify_for_terminal(
                    &render_text_run_summary_for_agent(&agent, &run_summary, &run_result),
                ))
            {
                stdout_write_err = Some(err);
            }
            // A wall-clock TIMEOUT without a final answer: show what was
            // gathered, labelled PARTIAL — the run still fails below.
            if stdout_write_err.is_none() {
                if let Some(partial) = agent.partial_progress(&run_result) {
                    if let Err(err) = write_headless_stdout_line(&partial.render()) {
                        stdout_write_err = Some(err);
                    }
                }
            }
        }

        if is_structured {
            match emit_structured_result(
                &agent,
                &run_result,
                duration_ms,
                answer_capture.take(),
                &baseline,
            ) {
                Ok(_) => {
                    *json_stdout_emitted = true;
                }
                Err(err) => {
                    stdout_write_err = Some(err);
                }
            }
        } else if !cli.quiet
            && !finished_as_zero_tool_chat
            && stdout_write_err.is_none()
            && run_result.is_ok()
            && earns_task_complete_banner(&agent)
            && agent
                .grounding_status()
                .is_none_or(|g| g.warning_note().is_none())
        {
            if let Err(err) = write_headless_stdout_line(&render_task_complete(start.elapsed())) {
                stdout_write_err = Some(err);
            }
        }
        if let Err(e) = &run_result {
            if !cli.quiet && !is_structured {
                report_text_run_error(&agent, e);
            }
        }
        if let Some(write_err) = stdout_write_err {
            if run_result.is_ok() || crate::errors::is_broken_output_pipe_error(&write_err) {
                return Err(write_err);
            }
        }
        return run_result;
    }

    // Handle TUI dashboard mode
    #[cfg(feature = "tui")]
    {
        // `--tui multi-chat` opens the per-agent multi-chat TUI, not the
        // single-agent dashboard (which used to swallow the subcommand).
        if let Some(Commands::MultiChat { concurrency, task }) = &cli.command {
            if cli.tui && !cli.quiet {
                if let Some(reason) =
                    multi_chat_tui_block_reason(cli.coordinator, cli.output_format)
                {
                    eprintln!("note: {reason}; using the plain per-agent output instead");
                } else {
                    use std::io::IsTerminal;
                    if let Some(reason) = tui_launch_block_reason(
                        std::io::stdin().is_terminal(),
                        std::io::stdout().is_terminal(),
                    ) {
                        anyhow::bail!("{}", reason);
                    }
                    if cli.unattended {
                        enforce_unattended_provider_decision(&config, offline_forced_startup)?;
                    }
                    return run_multi_chat_tui(config, *concurrency, task.clone()).await;
                }
            }
        }
        let is_multi_chat = matches!(cli.command, Some(Commands::MultiChat { .. }));
        let is_orchestrate = matches!(cli.command, Some(Commands::Orchestrate { .. }));
        let should_use_tui = !cli.quiet
            && !is_multi_chat
            && !is_orchestrate
            && (cli.tui
                || ((cli.command.is_none() || guide_keep_warm_handoff.is_some()) && !cli.no_tui));
        if should_use_tui {
            // Fail loudly on a non-terminal launch: the interactive TUI needs
            // a TTY (crossterm raw mode), and previously a CI/pipe/script run
            // silently exited 0 having done nothing — the worst possible CI
            // signal. Headless automation belongs on -p/--prompt.
            use std::io::IsTerminal;
            if let Some(reason) = tui_launch_block_reason(
                std::io::stdin().is_terminal(),
                std::io::stdout().is_terminal(),
            ) {
                anyhow::bail!("{}", reason);
            }
            if cli.unattended {
                enforce_unattended_provider_decision(&config, offline_forced_startup)?;
            }
            return run_live_agent_tui(config).await;
        }
    }

    #[cfg(not(feature = "tui"))]
    if cli.tui {
        anyhow::bail!(
            "TUI dashboard requires the 'tui' feature (on by default; this build disabled it). \
             Rebuild with: cargo install selfware --features tui  or  cargo build --release --features tui"
        );
    }

    let command_config_path =
        if matches!(cli.command, Some(Commands::Init(_))) && cli.config.is_none() {
            None
        } else {
            config_path
        };

    // Default to Chat if no subcommand specified (or after `guide --launch-chat` handoff)
    let command = match cli.command {
        Some(Commands::Guide {
            launch_chat: true, ..
        })
        | None => Commands::Chat,
        Some(cmd) => cmd,
    };
    handle_command(
        command,
        cli.quiet,
        cli.coordinator,
        config,
        &ctx,
        exec_mode,
        cli.resume_session,
        cli.output_format,
        command_config_path,
        json_stdout_emitted,
    )
    .await
}

/// Construct the fail-closed `EXIT_CONFIRMATION_REQUIRED` (`exit 6`) error for unconfigured
/// unattended/headless execution against the compiled hosted default (`P0.2`).
pub fn build_unattended_provider_decision_error() -> anyhow::Error {
    anyhow::Error::new(crate::errors::AgentError::ConfirmationRequired {
        tool_name: "provider_selection".to_string(),
    })
    .context(
        "Refusing unattended execution against the compiled hosted default without an explicit host/provider choice (`provider_selection`). Pass `--offline` (local neural engine), `--endpoint <url> --model <id>`, `--config <path>`, or run `selfware init` / `selfware guide --use <slug> --yes` first.",
    )
}

/// Build a structured [`headless::SessionResult`] when a headless run fails closed
/// before an [`Agent`] is constructed (e.g. `P0.2` explicit provider decision gate),
/// ensuring JSON / NDJSON `SessionResult` emits `exit_status: 6` cleanly.
pub(crate) fn build_pre_agent_failed_session_result(
    config: &Config,
    err: &anyhow::Error,
) -> headless::SessionResult {
    let exit_status = i32::from(crate::errors::get_exit_code(err));
    let redacted_err =
        crate::observability::telemetry::redact_secrets(&format_cli_error_chain_compact(err));
    let outcome = crate::errors::RunEnd::classify_error(err)
        .as_str()
        .to_string();
    let failure_tag = if crate::errors::is_confirmation_error(err) {
        "PERMISSION_REQUIRED"
    } else {
        "PREFLIGHT_FAILED"
    };
    headless::SessionResult {
        session_id: String::new(),
        exit_status,
        stop_reason: format!("error: {redacted_err}"),
        num_turns: 0,
        patch_bytes: 0,
        patch_lines: 0,
        usage: crate::observability::dashboard::TokenUsage::default(),
        model: config.model.clone(),
        duration_ms: 0,
        failure_mode: Some(format!("{failure_tag}: {redacted_err}")),
        artifact_dir: std::env::var("SELFWARE_RESULT_DIR")
            .ok()
            .filter(|d| !d.is_empty())
            .map(std::path::PathBuf::from),
        outcome,
        files_changed: 0,
        patch_baseline: headless::PATCH_BASELINE_HEAD.to_string(),
        token_accounting_complete: true,
        answer: None,
        requirements_audit: None,
        partial: None,
        resources: None,
        task_edited: None,
        review_coverage: None,
        done_check: None,
        backend_changes: Vec::new(),
        queued_work_pending: Vec::new(),
        queued_work_restored: Vec::new(),
        completion_detail: None,
        partial_reconciled_timeout: None,
        llm_timing: None,
    }
}

/// Detect when `SELFWARE_BOOT_MODEL` is set alongside a conflicting non-boot `--model` /
/// `SELFWARE_MODEL` override while no config file is loaded and `endpoint` remains the
/// unconfigured non-loopback hosted default (`Critical #2`).
pub(crate) fn conflicting_boot_model_and_hosted_model_override_with_env<'a>(
    config: &Config,
    offline_forced: bool,
    boot_model_env: Option<&'a str>,
) -> Option<(&'a str, crate::config::ConfigSource)> {
    if offline_forced || crate::boot::offline_fallback::is_offline_forced(config) {
        return None;
    }
    let boot_model = boot_model_env.map(str::trim).filter(|s| !s.is_empty())?;
    if config.loaded_config_path().is_some() {
        return None;
    }
    if config.source_of("endpoint") != crate::config::ConfigSource::Default
        || crate::config::is_local_endpoint(&config.endpoint)
    {
        return None;
    }
    let model_source = config.source_of("model");
    if model_source == crate::config::ConfigSource::Default {
        return None;
    }
    if crate::boot::model::find_boot_model_spec(&config.model).is_some() {
        return None;
    }
    Some((boot_model, model_source))
}

/// Construct the fail-closed `EXIT_CONFIRMATION_REQUIRED` (`exit 6`) error when
/// `SELFWARE_BOOT_MODEL` conflicts with `--model` / `SELFWARE_MODEL` while `endpoint`
/// is still the unconfigured compiled hosted default (`Critical #2`).
pub fn build_conflicting_boot_model_override_error(
    boot_model_env: &str,
    overridden_model: &str,
    model_source: &crate::config::ConfigSource,
) -> anyhow::Error {
    let source_label = match model_source {
        crate::config::ConfigSource::CliArg(flag) => flag.clone(),
        crate::config::ConfigSource::EnvVar(var) => var.clone(),
        other => format!("{other:?}"),
    };
    let safe_boot_model = crate::observability::telemetry::redact_secrets(
        &crate::observability::telemetry::sanitize_for_log(boot_model_env),
    );
    let safe_overridden_model = crate::observability::telemetry::redact_secrets(
        &crate::observability::telemetry::sanitize_for_log(overridden_model),
    );
    anyhow::Error::new(crate::errors::AgentError::ConfirmationRequired {
        tool_name: "provider_selection".to_string(),
    })
    .context(format!(
        "Refusing execution with conflicting model overrides (`provider_selection`): `SELFWARE_BOOT_MODEL={safe_boot_model}` conflicts with `{source_label}` (`{safe_overridden_model}`) while `endpoint` is still the unconfigured compiled hosted default. Pass an explicit `--endpoint <url>`, unset `SELFWARE_BOOT_MODEL`, or remove the conflicting `--model` / `SELFWARE_MODEL` override (or run `selfware boot` / `selfware guide --use <slug> --yes`)."
    ))
}

pub(crate) fn check_conflicting_boot_model_override(
    config: &Config,
    offline_forced: bool,
) -> Option<anyhow::Error> {
    let boot_env = std::env::var("SELFWARE_BOOT_MODEL").ok();
    conflicting_boot_model_and_hosted_model_override_with_env(
        config,
        offline_forced,
        boot_env.as_deref(),
    )
    .map(|(boot_model, model_source)| {
        build_conflicting_boot_model_override_error(boot_model, &config.model, &model_source)
    })
}

pub(crate) fn enforce_no_conflicting_boot_model_override(
    config: &Config,
    offline_forced: bool,
) -> Result<()> {
    if let Some(err) = check_conflicting_boot_model_override(config, offline_forced) {
        return Err(err);
    }
    Ok(())
}

pub(crate) fn emit_pre_agent_failed_session_result(
    config: &Config,
    err: &anyhow::Error,
    output_format: HeadlessOutputFormat,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    if is_structured_format(output_format) {
        if output_format == HeadlessOutputFormat::StreamJson {
            let redacted = crate::observability::telemetry::redact_secrets(
                &format_cli_error_chain_compact(err),
            );
            headless::emit_event(&headless::HeadlessEvent::task_failed(redacted));
        }
        let sr = build_pre_agent_failed_session_result(config, err);
        headless::try_emit_result(&sr, None)?;
        *json_stdout_emitted = true;
        crate::mark_failure_reported();
    }
    Ok(())
}

pub(crate) fn enforce_unattended_provider_decision(
    config: &Config,
    offline_forced: bool,
) -> Result<()> {
    enforce_no_conflicting_boot_model_override(config, offline_forced)?;
    if requires_explicit_unattended_provider_decision(config, offline_forced) {
        return Err(build_unattended_provider_decision_error());
    }
    Ok(())
}

pub(crate) fn enforce_unattended_provider_decision_with_session_result(
    config: &Config,
    offline_forced: bool,
    output_format: HeadlessOutputFormat,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    if let Some(conflict_err) = check_conflicting_boot_model_override(config, offline_forced) {
        emit_pre_agent_failed_session_result(
            config,
            &conflict_err,
            output_format,
            json_stdout_emitted,
        )?;
        return Err(conflict_err);
    }
    if !requires_explicit_unattended_provider_decision(config, offline_forced) {
        return Ok(());
    }
    let err = build_unattended_provider_decision_error();
    emit_pre_agent_failed_session_result(config, &err, output_format, json_stdout_emitted)?;
    Err(err)
}

fn parse_accessibility_env_bool(name: &str) -> Option<bool> {
    let val = std::env::var(name).ok()?;
    match val.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" | "" => Some(false),
        _ => None,
    }
}

async fn probe_llm_doctor_json_verdict(
    cfg: &Config,
    models_timeout: std::time::Duration,
) -> (
    bool,
    &'static str,
    crate::boot::env_doctor::EndpointDiagnostic,
    Option<crate::llm_doctor::DoctorReport>,
) {
    output::set_json_mode(true);
    if let Err(off_err) = crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        &cfg.endpoint,
        cfg.agent.offline_mode,
    ) {
        let diag = crate::boot::env_doctor::EndpointDiagnostic {
            endpoint: crate::config::redact_endpoint(&cfg.endpoint),
            reachable: false,
            http_status: None,
            latency_ms: None,
            served_models: Vec::new(),
            failure_class: crate::boot::env_doctor::EndpointFailureClass::DnsOrNetworkUnreachable,
            detail: off_err.to_string(),
            remediation: Some(
                "Pass a loopback endpoint (`127.0.0.1` / `localhost` / `[::1]`) or omit `--offline`."
                    .to_string(),
            ),
        };
        return (false, "offline_egress_blocked", diag, None);
    }
    let diag = crate::boot::env_doctor::diagnose_endpoint_live(
        &cfg.endpoint,
        Some(&cfg.model),
        cfg.api_key.as_ref().map(|k| k.expose()),
        false,
        models_timeout,
    )
    .await;

    let models_ok = diag.reachable
        && diag.failure_class == crate::boot::env_doctor::EndpointFailureClass::Healthy;
    if !models_ok {
        return (false, "failed", diag, None);
    }

    match crate::llm_doctor::run_llm_doctor_report(cfg).await {
        Ok(rep) => {
            let healthy = !rep.had_failures && rep.coding_ready;
            let status = if healthy {
                "healthy"
            } else if !rep.had_failures {
                "degraded"
            } else {
                "failed"
            };
            (healthy, status, diag, Some(rep))
        }
        Err(_) => (false, "failed", diag, None),
    }
}

fn format_status_journal_line(
    tasks_len: usize,
    completed: usize,
    completed_with_caveat: usize,
    in_progress: usize,
    journal_err: Option<&str>,
) -> String {
    if let Some(err_msg) = journal_err {
        format!(
            "   {} Journal: {}",
            Glyphs::journal(),
            format!("corrupt/unreadable ({err_msg})").garden_wilting()
        )
    } else if completed_with_caveat > 0 {
        format!(
            "   {} Journal: {} entries ({} complete, {} with caveat, {} in progress)",
            Glyphs::journal(),
            tasks_len.to_string().emphasis(),
            completed.to_string().garden_healthy(),
            completed_with_caveat.to_string().garden_wilting(),
            in_progress.to_string().muted()
        )
    } else {
        format!(
            "   {} Journal: {} entries ({} complete, {} in progress)",
            Glyphs::journal(),
            tasks_len.to_string().emphasis(),
            completed.to_string().garden_healthy(),
            in_progress.to_string().muted()
        )
    }
}

fn emit_cli_secret_argv_warning(preferred_hint: &str) {
    eprintln!(
        "Security notice: passing secrets directly on the CLI command line exposes them in process listings and shell history. Prefer {preferred_hint}."
    );
}

fn read_secret_from_stdin(command_label: &str) -> Result<String> {
    use std::io::Read;
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw)?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        anyhow::bail!(
            "No API key received on stdin for `{command_label}`; refusing to use an empty secret."
        );
    }
    Ok(trimmed)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PeekedUiAccessibility {
    pub ui: Option<crate::config::UiConfig>,
    pub ascii_only: Option<bool>,
    pub no_color: Option<bool>,
    pub reduced_motion: Option<bool>,
    pub keyboard_only: Option<bool>,
}

/// Quietly read `[ui]` settings (including explicit `[ui]` accessibility keys
/// `ascii_only` / `ascii`, `no_color`, `reduced_motion`, `keyboard_only`) from the
/// active config file for early-dispatched commands (`engine`, `models`, `guide`, `tour`,
/// `boot`, `doctor`) without aborting if no config exists (`§3.5`).
pub(crate) fn peek_config_ui_accessibility(
    explicit_cli_config: Option<&str>,
    resolved_config_path: Option<&str>,
    original_cwd: Option<&std::path::Path>,
) -> PeekedUiAccessibility {
    fn toml_file_ui_accessibility(path: &std::path::Path) -> Option<PeekedUiAccessibility> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.file_type().is_file() || meta.len() > 1024 * 1024 {
            return None;
        }
        let raw = std::fs::read_to_string(path).ok()?;
        let parsed: toml::Value = toml::from_str(&raw).ok()?;
        let ui_val = parsed.get("ui")?;
        let ui: Option<crate::config::UiConfig> = ui_val.clone().try_into().ok();
        let ascii_only = ui_val
            .get("ascii_only")
            .and_then(toml::Value::as_bool)
            .or_else(|| ui_val.get("ascii").and_then(toml::Value::as_bool));
        let no_color = ui_val.get("no_color").and_then(toml::Value::as_bool);
        let reduced_motion = ui_val.get("reduced_motion").and_then(toml::Value::as_bool);
        let keyboard_only = ui_val.get("keyboard_only").and_then(toml::Value::as_bool);
        Some(PeekedUiAccessibility {
            ui,
            ascii_only,
            no_color,
            reduced_motion,
            keyboard_only,
        })
    }

    if explicit_cli_config.is_some() {
        return resolved_config_path
            .map(std::path::Path::new)
            .and_then(toml_file_ui_accessibility)
            .unwrap_or_default();
    }
    if let Ok(env_cfg) = std::env::var("SELFWARE_CONFIG") {
        let trimmed = env_cfg.trim();
        if !trimmed.is_empty() {
            let p = std::path::PathBuf::from(trimmed);
            let full = if p.is_relative() {
                original_cwd.map(|c| c.join(&p)).unwrap_or(p)
            } else {
                p
            };
            return toml_file_ui_accessibility(&full).unwrap_or_default();
        }
    }
    if let Some(p) = resolved_config_path {
        if let Some(ui_acc) = toml_file_ui_accessibility(std::path::Path::new(p)) {
            return ui_acc;
        }
    }
    let local = std::path::Path::new("selfware.toml");
    if let Some(ui_acc) = toml_file_ui_accessibility(local) {
        return ui_acc;
    }
    dirs::home_dir()
        .map(|h| h.join(".config/selfware/config.toml"))
        .and_then(|p| toml_file_ui_accessibility(&p))
        .unwrap_or_default()
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn peek_config_ui_settings(
    explicit_cli_config: Option<&str>,
    resolved_config_path: Option<&str>,
    original_cwd: Option<&std::path::Path>,
) -> Option<crate::config::UiConfig> {
    peek_config_ui_accessibility(explicit_cli_config, resolved_config_path, original_cwd).ui
}

/// Apply UI accessibility settings in production honoring strict precedence:
/// `CLI flags > Environment variables > Config file [ui] > Defaults` (`P1.4`, `§3.5`).
pub(crate) fn apply_production_ui_accessibility(
    cli: &Cli,
    ui_config: Option<&crate::config::UiConfig>,
    theme_explicitly_set: bool,
) {
    apply_production_ui_accessibility_with_peeked(cli, ui_config, None, theme_explicitly_set);
}

pub(crate) fn apply_production_ui_accessibility_with_peeked(
    cli: &Cli,
    ui_config: Option<&crate::config::UiConfig>,
    peeked: Option<&PeekedUiAccessibility>,
    theme_explicitly_set: bool,
) {
    // 1. Defaults baseline
    crate::ui::set_no_color_enabled(false);
    crate::ui::set_ascii_only_enabled(false);
    crate::ui::style::set_ascii_mode(false);
    crate::ui::set_reduced_motion_enabled(false);
    crate::ui::set_keyboard_only_enabled(false);

    // 2. Config file `[ui]` layer
    if let Some(ui) = ui_config {
        crate::ui::apply_ui_accessibility_config(ui);
        if crate::ui::is_no_color_enabled() {
            colored::control::set_override(false);
        }
    }
    if let Some(extra) = peeked {
        if let Some(ascii) = extra.ascii_only {
            crate::ui::set_ascii_only_enabled(ascii);
            crate::ui::style::set_ascii_mode(ascii);
        }
        if let Some(nc) = extra.no_color {
            crate::ui::set_no_color_enabled(nc);
            if nc {
                colored::control::set_override(false);
            }
        }
        if let Some(rm) = extra.reduced_motion {
            crate::ui::set_reduced_motion_enabled(rm);
        }
        if let Some(kb) = extra.keyboard_only {
            crate::ui::set_keyboard_only_enabled(kb);
        }
    }

    // 3. Environment variable overrides (`Environment variables > Config file [ui]`)
    let term_is_dumb = std::env::var("TERM")
        .ok()
        .is_some_and(|t| t.trim().eq_ignore_ascii_case("dumb"));
    if term_is_dumb {
        crate::ui::set_no_color_enabled(true);
        colored::control::set_override(false);
        crate::ui::set_ascii_only_enabled(true);
        crate::ui::style::set_ascii_mode(true);
        crate::ui::set_reduced_motion_enabled(true);
        crate::ui::set_keyboard_only_enabled(true);
    }
    if let Some(rm) = parse_accessibility_env_bool("SELFWARE_REDUCED_MOTION")
        .or_else(|| parse_accessibility_env_bool("REDUCE_MOTION"))
    {
        crate::ui::set_reduced_motion_enabled(rm || term_is_dumb);
    } else if parse_accessibility_env_bool("CI") == Some(true) {
        crate::ui::set_reduced_motion_enabled(true);
    }
    if let Some(ascii_env) = parse_accessibility_env_bool("SELFWARE_ASCII") {
        crate::ui::set_ascii_only_enabled(ascii_env || term_is_dumb);
        crate::ui::style::set_ascii_mode(ascii_env || term_is_dumb);
    }
    if let Some(kb_env) = parse_accessibility_env_bool("SELFWARE_KEYBOARD_ONLY") {
        crate::ui::set_keyboard_only_enabled(kb_env || term_is_dumb);
    }

    // 4. Explicit CLI flags + `NO_COLOR` (`CLI flags > Environment variables > Config file [ui] > Defaults`)
    if theme_explicitly_set {
        let theme_id = match cli.theme {
            Theme::Amber => ThemeId::Amber,
            Theme::Ocean => ThemeId::Ocean,
            Theme::Minimal => ThemeId::Minimal,
            Theme::HighContrast => ThemeId::HighContrast,
        };
        theme::set_theme(theme_id);
    }
    if cli.no_color || std::env::var_os("NO_COLOR").is_some() {
        crate::ui::set_no_color_enabled(true);
        colored::control::set_override(false);
    }
    if cli.ascii {
        crate::ui::set_ascii_only_enabled(true);
        crate::ui::style::set_ascii_mode(true);
    }
}

fn build_session_result(
    agent: &Agent,
    run_result: &Result<()>,
    duration_ms: u64,
    answer: Option<String>,
    baseline: &headless::PatchBaseline,
) -> headless::SessionResult {
    // The process exits with this same code (src/main.rs), so the structured
    // record never disagrees with `$?` (130 on interrupt, 143 on SIGTERM, ...).
    let raw_exit_status = i32::from(crate::errors::process_exit_code(
        run_result,
        crate::shutdown_reason(),
    ));
    let is_clean_success = agent
        .last_run_failure_mode()
        .is_some_and(|fm| fm.is_clean_success());
    let is_clean_readonly_completion = run_result.is_ok()
        && agent
            .last_run_failure_mode()
            .is_some_and(|fm| agent.is_clean_readonly_completion_mode(fm));
    let stop_reason = match run_result {
        Ok(()) if is_clean_readonly_completion => "COMPLETED_READ_ONLY".to_string(),
        Ok(()) => agent
            .last_run_failure_mode()
            .map(|fm| fm.kind.tag().to_string())
            .unwrap_or_else(|| "completed".to_string()),
        Err(e) => format!(
            "error: {}",
            crate::observability::telemetry::redact_secrets(&e.to_string())
        ),
    };
    // One per `step_started` event (see `SessionResult::num_turns`). The
    // iteration counter used before skipped the planning turn's tool batch
    // and reset on auto-continue, so it disagreed with the event stream
    // (1 vs 3 step_started in a 0.9.1 field run).
    let num_turns = agent.turns_run();
    let mut outcome = crate::errors::RunEnd::classify(run_result, crate::shutdown_reason())
        .session_outcome_str(is_clean_success)
        .to_string();
    let effects = agent
        .last_task_outcome()
        .cloned()
        .unwrap_or_else(|| agent.task_effects_telemetry(Some(run_result)));
    // P2.3 / AGENTS.md Rule 3: When no Git work-tree baseline exists (`!git_diff_available`),
    // derive `files_changed` from the agent's measured SHA-256 hash baseline and file-tracker
    // evidence instead of an empty fallback Git patch (`0`), while keeping Git patch/line
    // unavailability explicit (`patch_baseline: "unavailable: no Git baseline"`, 0 patch bytes/lines,
    // no spurious `patch_capture_failed` warning).
    let (patch_bytes, patch_lines, files_changed, patch_baseline, patch_capture_error) =
        if !effects.git_diff_available {
            let (measured_count, _) = non_git_measured_changed_files(agent, &effects);
            (
                0,
                0,
                measured_count,
                effects.git_baseline_status.clone(),
                None,
            )
        } else {
            // A capture failure must NOT masquerade as a clean empty patch (0 bytes),
            // which would fool automated success metrics. Surface it instead.
            // Measured from the task-start tree so pre-existing workspace edits are
            // not reported as this run's patch.
            let (patch, err) = match headless::capture_patch_since(baseline.tree()) {
                Ok(p) => (p, None),
                Err(e) => {
                    let scrubbed = crate::observability::telemetry::redact_secrets(&e.to_string());
                    eprintln!("warning: patch capture failed: {scrubbed}");
                    (
                        String::new(),
                        Some(format!("patch_capture_failed: {scrubbed}")),
                    )
                }
            };
            let pb = if baseline.tree().is_some() {
                headless::PATCH_BASELINE_TASK_START
            } else {
                headless::PATCH_BASELINE_HEAD
            }
            .to_string();
            (
                patch.len(),
                patch.lines().count(),
                headless::patch_file_count(&patch),
                pb,
                err,
            )
        };
    let usage = agent.cumulative_token_usage().clone();
    let token_accounting_complete = agent.current_task_usage().token_accounting_complete;
    let model = agent.model().to_string();
    // P1.1: A clean read-only completion is NOT a failure — omit `failure_mode` (`None`)
    // and populate `completion_detail` instead of `"NO_CHANGES: ... — no files changed"`.
    let (failure_mode, completion_detail) = if is_clean_readonly_completion {
        let detail = agent.last_run_failure_mode().map(|fm| {
            crate::observability::telemetry::redact_secrets(&format!(
                "COMPLETED_READ_ONLY: {}",
                fm.evidence
            ))
        });
        (patch_capture_error, detail)
    } else {
        let fm = agent
            .last_run_failure_mode()
            .map(|fm| {
                crate::observability::telemetry::redact_secrets(&format!(
                    "{}: {}",
                    fm.kind.tag(),
                    fm.evidence
                ))
            })
            .or(patch_capture_error);
        (fm, None)
    };

    // P0.5 & P1.5: Distinguish timeouts (`TIMEOUT` / `CALL_TIME_CAP`) after reconciled
    // filesystem mutations from both `"completed"` and 0-progress `"failed"`, keeping
    // `exit_status != 0` strictly enforced (`AGENTS.md` Rule 3).
    let is_timeout_failure = run_result.is_err()
        && (agent.last_run_failure_mode().is_some_and(|fm| {
            matches!(
                fm.kind,
                crate::agent::failure_mode::FailureKind::Timeout
                    | crate::agent::failure_mode::FailureKind::CallTimeCap
            )
        }) || run_result
            .as_ref()
            .err()
            .is_some_and(crate::errors::is_timeout_error_chain));
    let has_reconciled_mutations = files_changed > 0
        || effects.filesystem_mutations_observed > 0
        || !agent.reconciled_mutation_receipts().is_empty();
    let is_partial_reconciled_timeout = is_timeout_failure && has_reconciled_mutations;
    let exit_status = if is_partial_reconciled_timeout && raw_exit_status == 0 {
        1
    } else {
        raw_exit_status
    };
    let partial_reconciled_timeout = if is_partial_reconciled_timeout {
        outcome = "partial_reconciled_timeout".to_string();
        Some(true)
    } else {
        None
    };
    let mut partial = agent.partial_progress(run_result);
    if is_partial_reconciled_timeout {
        match partial.as_mut() {
            Some(p) => {
                p.label = crate::agent::deadline::PARTIAL_RECONCILED_TIMEOUT_LABEL.to_string();
            }
            None => {
                let err_reason = run_result
                    .as_ref()
                    .err()
                    .map(|e| crate::observability::telemetry::redact_secrets(&e.to_string()))
                    .unwrap_or_else(|| "Wall-clock timeout".to_string());
                partial = Some(crate::agent::deadline::PartialProgress {
                    label: crate::agent::deadline::PARTIAL_RECONCILED_TIMEOUT_LABEL.to_string(),
                    reason: err_reason,
                    last_assistant_text: None,
                    work_ledger: None,
                });
            }
        }
    }

    // P1.3: Always derive `artifact_dir` via `agent.checkpoint_artifact_dir()` so
    // `Path(checkpoint_source_path).with_extension("") == artifact_dir` holds 100% of the time.
    let artifact_dir = std::env::var("SELFWARE_RESULT_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| agent.checkpoint_artifact_dir());

    headless::SessionResult {
        session_id: agent
            .current_checkpoint
            .as_ref()
            .map(|c| c.task_id.clone())
            .unwrap_or_default(),
        exit_status,
        stop_reason,
        num_turns,
        patch_bytes,
        patch_lines,
        usage,
        model,
        duration_ms,
        failure_mode,
        artifact_dir,
        outcome,
        files_changed,
        patch_baseline,
        token_accounting_complete,
        answer,
        requirements_audit: agent.requirements_audit_status().map(|a| a.label()),
        partial,
        resources: agent.resource_teardown.clone(),
        task_edited: agent.edited_task_description(),
        review_coverage: agent.review_coverage(),
        done_check: agent.done_check_report(),
        backend_changes: agent.backend_changes(),
        queued_work_pending: agent.queued_work_pending(),
        queued_work_restored: agent.queued_work_restored(),
        completion_detail,
        partial_reconciled_timeout,
        llm_timing: agent.latest_llm_timing_breakdown(),
    }
}

/// Launch the live agent-driven TUI dashboard.
///
/// This is the single entry point used by the default no-subcommand path and
/// `selfware dashboard`. It builds an
/// `Agent` with an event sender, spawns the TUI in a blocking thread,
/// processes user input, and cleans up on exit.
/// Why `--tui multi-chat` must fall back to plain output, or `None` when the
/// per-agent TUI can run.
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
fn multi_chat_tui_block_reason(
    coordinator: bool,
    output_format: HeadlessOutputFormat,
) -> Option<&'static str> {
    if coordinator {
        Some("the multi-chat TUI does not support --coordinator")
    } else if output_format != HeadlessOutputFormat::Text {
        Some("--output-format json/stream-json is headless; the multi-chat TUI is not used")
    } else {
        None
    }
}

/// `selfware --tui multi-chat [task]`: per-agent tabs plus an "All" overview
/// (see [`crate::ui::tui::multichat`]). The summary table of the last run is
/// printed after the TUI closes so it survives the alternate screen.
#[cfg(feature = "tui")]
async fn run_multi_chat_tui(
    config: Config,
    concurrency: usize,
    task: Option<String>,
) -> Result<()> {
    let had_initial_task = task.as_deref().is_some_and(|t| !t.trim().is_empty());
    let agent_config = multiagent::MultiAgentConfig::default().with_concurrency(concurrency);
    let roles = agent_config.roles.clone();
    let chat = multiagent::MultiAgentChat::new(&config, agent_config)?;
    let results = crate::ui::tui::multichat::run_multichat_tui(chat, roles, task).await?;
    if !results.is_empty() {
        multiagent::print_agent_summary(&results);
    } else if had_initial_task {
        return Err(tui_mid_task_exit_error());
    }
    Ok(())
}

/// Interactive surfaces (TUI dashboard, `selfware chat`, and `selfware orchestrate`
/// REPL) honor confirmation-by-default (`ExecutionMode::Normal`) unless YOLO was
/// explicitly selected via CLI flag (`--yolo` / `-y` / `-m yolo`), `SELFWARE_MODE=yolo`,
/// or a trusted config file (`execution_mode = "yolo"` / `[yolo] enabled = true`).
///
/// An untrusted checkout-local `selfware.toml` can never activate `ExecutionMode::Yolo`.
pub(crate) fn ensure_interactive_execution_mode_honors_contract(config: &mut Config) {
    use crate::config::{ConfigSource, ExecutionMode};

    if config.execution_mode != ExecutionMode::Yolo {
        return;
    }

    // 1. Explicit CLI flag (`--yolo`, `-y`, `-m yolo`) or recorded env source.
    match config.source_of("execution_mode") {
        ConfigSource::CliArg(_) | ConfigSource::EnvVar(_) => return,
        ConfigSource::ConfigFile(ref path) => {
            let is_checkout_local =
                path.file_name().and_then(|n| n.to_str()) == Some("selfware.toml");
            if !is_checkout_local || crate::config::trust::is_config_trusted(path) {
                return;
            }
            config.execution_mode = ExecutionMode::Normal;
            config.yolo = crate::config::YoloFileConfig::default();
            return;
        }
        _ => {}
    }

    // 2. Explicit `SELFWARE_MODE=yolo` environment variable (which `Config::load`
    // applies without stamping `config.sources`).
    if std::env::var("SELFWARE_MODE")
        .ok()
        .is_some_and(|m| m.trim().eq_ignore_ascii_case("yolo"))
    {
        config.sources.set(
            "execution_mode",
            ConfigSource::EnvVar("SELFWARE_MODE".to_string()),
        );
        return;
    }

    // 3. Legacy `[yolo] enabled = true` from a trusted config file.
    for key in ["yolo.enabled", "yolo"] {
        if let Some(ConfigSource::ConfigFile(path)) = config.sources.get(key) {
            let is_checkout_local =
                path.file_name().and_then(|n| n.to_str()) == Some("selfware.toml");
            if !is_checkout_local || crate::config::trust::is_config_trusted(path) {
                return;
            }
        }
    }

    // Otherwise, default / untrusted YOLO is demoted to confirmation-by-default (`Normal`).
    config.execution_mode = ExecutionMode::Normal;
}

#[allow(dead_code)]
pub(crate) fn apply_interactive_default_yolo(config: &mut Config) {
    ensure_interactive_execution_mode_honors_contract(config);
}

/// Run a shell command inside a hardened, network-isolated container (`docker`
/// or `podman`) mounting the current workspace at `/workspace`.
#[cfg(feature = "tui")]
async fn execute_container_sandbox_command(shell_cmd: &str) -> String {
    let runtime = match crate::tools::shell_exec::resolve_container_runtime_checked_with_env(None) {
        Ok(Some((rt, _))) => rt,
        Ok(None) => {
            return "📦 Container sandbox error: no responsive `docker` or `podman` runtime was found (check daemon status or `SELFWARE_CONTAINER_RUNTIME`). Install/start Docker or Podman, or run `/sandbox off` to run commands on the host.".to_string();
        }
        Err(e) => {
            return format!("📦 Container sandbox error: {e}");
        }
    };
    let workspace_root = crate::tools::workspace_root::current_path();
    let mount_dir =
        match crate::tools::shell_exec::validate_sandbox_mount_dir(None, &workspace_root) {
            Ok(p) => p,
            Err(e) => return format!("📦 Container sandbox error: {e}"),
        };
    let image = crate::tools::shell_exec::container_sandbox_image();
    let (mut cmd, _mask_guard) = match crate::tools::shell_exec::build_sandbox_container_command(
        runtime,
        &image,
        &mount_dir,
        shell_cmd,
        &std::collections::HashMap::new(),
    ) {
        Ok(pair) => pair,
        Err(e) => return format!("📦 Container sandbox error: {e}"),
    };
    let output = cmd.output().await;

    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let status = out.status.code().unwrap_or(-1);
            let mut combined = format!(
                "📦 [{runtime} sandbox ({image}, net=none, 4GB, 2CPU) · exit {status}] $ {shell_cmd}"
            );
            if !stdout.trim().is_empty() {
                combined.push('\n');
                combined.push_str(stdout.trim_end());
            }
            if !stderr.trim().is_empty() {
                combined.push_str("\n[stderr]\n");
                combined.push_str(stderr.trim_end());
            }
            combined
        }
        Err(e) => format!("📦 Failed to launch {runtime} container sandbox: {e}"),
    }
}

/// Map `/endpoint upgrade <arg>` short names (`gemma`, `270m`, `boot-assistant`,
/// `lfm3`, `q4`, `rco`, `lfm3-256k`, `256k`, `slq`, `bonsai`, `27b`, `ptq1`,
/// `inkling`, `inkling2`) to canonical [`crate::boot::model::BOOT_MODELS`] IDs
/// and target context window sizes.
pub fn resolve_endpoint_upgrade_target(arg: &str) -> Option<(&'static str, usize)> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "gemma"
        | "270m"
        | "boot-assistant"
        | "functiongemma"
        | "functiongemma-270m"
        | "functiongemma-270m-it" => Some((
            crate::boot::model::SHIPPED_BOOT_MODEL_ID,
            crate::boot::model::FUNCTIONGEMMA_CTX_32K,
        )),
        "lfm3" | "lfm" | "q4" | "rco" | "1gb" | "64k" | "lfm3-64k" | "lfm3-1.7b-gsq"
        | "lfm3-1.7b-gsq-64k" | "lfm3-1.7b-gsq-1gb" => {
            Some(("lfm3-1.7b-gsq-1gb", crate::boot::model::LFM3_CTX_64K))
        }
        "128k" | "lfm3-128k" | "lfm3-1.7b-gsq-128k" => {
            Some(("lfm3-1.7b-gsq-1gb", crate::boot::model::LFM3_CTX_128K))
        }
        "lfm3-256k" | "256k" | "long" | "lfm3-1.7b-gsq-256k" => {
            Some(("lfm3-1.7b-gsq-1gb", crate::boot::model::LFM3_CTX_256K))
        }
        "slq" | "q6" | "lfm3-slq" | "lfm3-1.7b-gsq-slq" => {
            Some(("lfm3-1.7b-gsq-slq", crate::boot::model::LFM3_CTX_64K))
        }
        "lfm3-looped"
        | "lfm3-omni"
        | "lfm3-omni-2b"
        | "lfm3-omni-2b-looped-latent"
        | "local-lfm3-omni-looped-128k" => Some((
            crate::boot::model::LFM3_LOOPED_MODEL_ID,
            crate::boot::model::LFM3_LOOPED_CTX_128K,
        )),
        "bonsai" | "27b" | "ptq1" | "ptq1_0" | "ternary-bonsai-2.5-27b-ptq1" => Some((
            crate::boot::model::BONSAI_27B_MODEL_ID,
            crate::boot::model::BONSAI_CTX_32K,
        )),
        "inkling"
        | "inkling2"
        | "inkling-2"
        | "inkling-2-mini"
        | "inkling-2-mini-gsq-rco-q2k-xl" => Some((
            crate::boot::model::INKLING_2_MINI_MODEL_ID,
            crate::boot::model::INKLING_CTX_32K,
        )),
        _ => crate::boot::model::find_boot_model_spec(trimmed).map(|spec| {
            let ctx = crate::boot::model::resolve_boot_model_context(Some(trimmed), None);
            (spec.id, ctx)
        }),
    }
}

/// Compute the outer safety backstop for `Agent::teardown_session_resources` on
/// TUI exit: `(per_resource_deadline + force_grace + 1s) * live_resource_count.max(1) + 2s`,
/// so sequential per-resource drains (`TeardownPolicy::with_deadline`) are never cut off
/// inside their legitimate polite-stop + 3s force-grace window.
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub(crate) fn tui_session_teardown_backstop(
    teardown_deadline_secs: u64,
    drainable_resource_count: usize,
) -> std::time::Duration {
    let policy = crate::resources::TeardownPolicy::with_deadline(std::time::Duration::from_secs(
        teardown_deadline_secs,
    ));
    let per_resource = policy
        .deadline
        .saturating_add(policy.force_grace)
        .saturating_add(std::time::Duration::from_secs(1));
    let count = u32::try_from(drainable_resource_count.max(1)).unwrap_or(u32::MAX);
    per_resource
        .saturating_mul(count)
        .saturating_add(std::time::Duration::from_secs(2))
}

#[cfg(feature = "tui")]
async fn run_live_agent_tui(mut config: Config) -> Result<()> {
    ensure_interactive_execution_mode_honors_contract(&mut config);

    let (event_tx, event_rx) = mpsc::channel();
    let (user_input_tx, user_input_rx) = mpsc::channel();
    let (permission_tx, permission_rx) = mpsc::channel();
    let (async_input_tx, mut async_input_rx) = tokio::sync::mpsc::unbounded_channel::<String>();

    // Forward synchronous std::sync::mpsc TUI input on the blocking pool into
    // an async channel so tokio::select! never parks a worker in block_in_place.
    tokio::task::spawn_blocking(move || loop {
        if async_input_tx.is_closed() {
            break;
        }
        match user_input_rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(msg) => {
                if async_input_tx.send(msg).is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    });

    // Keep a sender copy so the bridge can surface honest "unsupported
    // command" messages to the TUI log panel instead of dropping them.
    let bridge_event_tx = event_tx.clone();

    let initial_tui_offline_fallback_due =
        !crate::boot::offline_fallback::is_offline_forced(&config)
            && crate::boot::offline_fallback::is_explicit_offline_fallback_allowed_for_endpoint(
                &config,
            )
            && crate::llm_doctor::preflight_endpoint(&config)
                .await
                .err()
                .is_some_and(|e| {
                    crate::boot::offline_fallback::is_offline_connectivity_error(&format!("{e:#}"))
                });

    let mut agent = Agent::new(config.clone())
        .await?
        .with_event_sender(event_tx)
        .with_permission_channel(permission_rx);

    if initial_tui_offline_fallback_due {
        if let Ok(banner) = agent
            .activate_offline_fallback_live_with_reason(
                None,
                false,
                "initial_startup_primary_unreachable",
                None,
            )
            .await
        {
            config = agent.config().clone();
            send_tui_log_line(&bridge_event_tx, banner);
        }
    }

    // Shared cancellation token: the TUI latches it on Esc to abort the
    // running task; the bridge resets it before each new task below.
    let cancel_token = agent.cancel_token();
    // Shared task control: the Tasks pane pauses, edits and cancels the
    // running task through it (acted on between steps).
    let task_control = agent.task_control();
    let tui_task_control = task_control.clone();

    let shared_state = crate::ui::tui::SharedDashboardState::default();
    if let Ok(mut state) = shared_state.lock() {
        state.model = config.model.clone();
        state.execution_mode = config.execution_mode;
    }
    let bridge_shared_state = std::sync::Arc::clone(&shared_state);
    let model = config.model.clone();

    // Suppress ALL direct stdout/stderr from the agent — the TUI
    // owns the terminal and renders from events only.
    crate::output::set_tui_active(true);

    // Run TUI using spawn_blocking to properly integrate with tokio runtime
    let exit_cancel_token = cancel_token.clone();
    let tui_supervisor_handle = crate::ui::tui::TuiSupervisorHandle {
        supervisor: agent.run_supervisor(),
        config: config.clone(),
    };
    let mut tui_handle = tokio::task::spawn_blocking(move || {
        crate::ui::tui::run_tui_dashboard_with_events_and_supervisor(
            &model,
            shared_state,
            event_rx,
            user_input_tx,
            permission_tx,
            cancel_token,
            tui_task_control,
            Some(tui_supervisor_handle),
        )
    });

    // Process user inputs from TUI via the async forwarder channel so TUI exit
    // cancels the select branch immediately without stalling in block_in_place.
    let skill_registry = crate::skills::SkillRegistry::discover();
    let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::Log {
        level: crate::ui::tui::LogLevel::Info,
        message: "type /help for commands · !cmd to run a shell command · @path to attach a file"
            .to_string(),
    });
    let mut tui_exited_early = false;
    let mut last_tui_run_outcome: Option<TuiLastRunOutcome> = None;
    tokio::select! {
        biased;
        _ = &mut tui_handle => {
            tui_exited_early = true;
            exit_cancel_token.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        _ = run_live_agent_tui_input_loop_with_outcome(
            &mut async_input_rx,
            &mut agent,
            &task_control,
            &bridge_event_tx,
            &bridge_shared_state,
            &skill_registry,
            &mut last_tui_run_outcome,
        ) => {}
    }
    drop(async_input_rx);

    exit_cancel_token.store(true, std::sync::atomic::Ordering::Relaxed);
    if !tui_handle.is_finished() {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), &mut tui_handle).await;
    }
    crate::output::set_tui_active(false);

    // If the TUI exited while a task was still running (its future was dropped
    // by tokio::select! before run_task's epilogue could run), complete the
    // interrupted lifecycle and drain task-owned resources cleanly.
    let _ = tui_exited_early;
    finalize_tui_session_exit(&mut agent, &mut last_tui_run_outcome).await
}

#[cfg(any(feature = "tui", test))]
pub(crate) fn tui_mid_task_exit_error() -> anyhow::Error {
    match crate::shutdown_reason() {
        Some(crate::ShutdownReason::UserInterrupt) => crate::errors::AgentError::Cancelled.into(),
        Some(crate::ShutdownReason::SignalTerminate) => {
            crate::errors::AgentError::Terminated("SIGTERM".to_string()).into()
        }
        Some(crate::ShutdownReason::Timeout) => {
            crate::errors::AgentError::CancelledWithReason("timeout".to_string()).into()
        }
        None => crate::errors::AgentError::CancelledWithReason(
            "TUI session exited while task was still running".to_string(),
        )
        .into(),
    }
}

#[cfg(any(feature = "tui", test))]
pub(crate) fn tui_already_stopped_task_exit_error(
    state: crate::lifecycle::TaskState,
    last_outcome: Option<&TuiLastRunOutcome>,
) -> anyhow::Error {
    match crate::shutdown_reason() {
        Some(crate::ShutdownReason::UserInterrupt) => crate::errors::AgentError::Cancelled.into(),
        Some(crate::ShutdownReason::SignalTerminate) => {
            crate::errors::AgentError::Terminated("SIGTERM".to_string()).into()
        }
        Some(crate::ShutdownReason::Timeout) => {
            crate::errors::AgentError::CancelledWithReason("timeout".to_string()).into()
        }
        None => {
            if let Some(outcome) = last_outcome {
                match outcome.end {
                    crate::errors::RunEnd::Interrupted => {
                        return crate::errors::SelfwareError::Interrupted.into();
                    }
                    crate::errors::RunEnd::Terminated => {
                        return crate::errors::AgentError::Terminated("SIGTERM".to_string()).into();
                    }
                    crate::errors::RunEnd::Failed | crate::errors::RunEnd::Completed => {
                        if let Some(reason) = outcome.failure_reason.as_deref() {
                            let trimmed = reason.trim();
                            if trimmed.is_empty() || trimmed == "Operation cancelled" {
                                return crate::errors::AgentError::Cancelled.into();
                            }
                            let clean = trimmed
                                .strip_prefix("Operation cancelled: ")
                                .unwrap_or(trimmed);
                            return crate::errors::AgentError::CancelledWithReason(
                                clean.to_string(),
                            )
                            .into();
                        }
                        return crate::errors::AgentError::Cancelled.into();
                    }
                }
            }
            let default_reason = match state {
                crate::lifecycle::TaskState::Interrupted => {
                    "task was interrupted before TUI session exit"
                }
                _ => "task was cancelled before TUI session exit",
            };
            crate::errors::AgentError::CancelledWithReason(default_reason.to_string()).into()
        }
    }
}

#[cfg(any(feature = "tui", test))]
pub(crate) async fn finalize_tui_session_exit(
    agent: &mut Agent,
    last_tui_run_outcome: &mut Option<TuiLastRunOutcome>,
) -> Result<()> {
    let mut persistence_err: Option<anyhow::Error> = None;
    let mut mid_task_exit_err: Option<anyhow::Error> = None;
    if agent
        .task_lifecycle_state()
        .is_some_and(|state| !state.is_terminal())
    {
        let cancel_result: Result<()> = Err(tui_mid_task_exit_error());
        *last_tui_run_outcome = Some(TuiLastRunOutcome::from_run_result(&cancel_result));
        persistence_err = agent.finish_forced_cancel(&cancel_result).await;
        mid_task_exit_err = Some(tui_mid_task_exit_error());
    } else if let Some(
        state @ (crate::lifecycle::TaskState::Interrupted | crate::lifecycle::TaskState::Cancelled),
    ) = agent.task_lifecycle_state()
    {
        let stopped_err = tui_already_stopped_task_exit_error(state, last_tui_run_outcome.as_ref());
        if last_tui_run_outcome.is_none() {
            let stopped_result: Result<()> = Err(tui_already_stopped_task_exit_error(state, None));
            *last_tui_run_outcome = Some(TuiLastRunOutcome::from_run_result(&stopped_result));
        }
        mid_task_exit_err = Some(stopped_err);
    }
    if persistence_err.is_none() {
        persistence_err = agent.event_log_persistence_error();
    }

    // Session end: drain what the session still owns, printed after the TUI
    // left the alternate screen so the line survives. Bound the outer backstop
    // above `(deadline + force_grace)` per live session resource so sequential
    // drains inside `teardown_session_resources` are never aborted mid-grace.
    agent.run_supervisor().abort_all().await;
    agent.run_supervisor().reap_terminal().await;
    let live_session_resources = {
        let registry = crate::resources::ResourceRegistry::global();
        let session_id = registry.session().id.clone();
        registry
            .unreleased()
            .into_iter()
            .filter(|r| r.session == session_id && r.kind.is_drainable())
            .count()
    };
    let teardown_budget = tui_session_teardown_backstop(
        agent.config().resources.teardown_deadline_secs,
        live_session_resources,
    );
    if tokio::time::timeout(teardown_budget, agent.teardown_session_resources())
        .await
        .is_err()
    {
        eprintln!(
            "resources: session teardown exceeded {}s backstop on TUI exit",
            teardown_budget.as_secs()
        );
    }

    // Session-exit summary (claude prints usage on quit): the Round A run
    // summary — outcome, iterations, files changed, verification, tokens.
    // Skipped when no run executed in the session; uses actual classified
    // `RunEnd`, failure reason, and caveat otherwise.
    if let Some(exit_summary) =
        render_tui_session_exit_summary(agent, last_tui_run_outcome.as_ref())
    {
        println!(
            "{}",
            crate::output::hyperlink::linkify_for_terminal(&exit_summary)
        );
    }

    // Auto-save conversation/session on exit so history isn't lost — only
    // when the session carried a user task (a "TUI session exit" placeholder
    // entry would be picked up by `--continue` with nothing to do).
    if let Some(task_desc) = agent.session_exit_task_description() {
        if let Err(e) = agent.save_checkpoint(&task_desc) {
            warn!("Failed to auto-save session on TUI exit: {}", e);
        }
    }

    if persistence_err.is_none() {
        persistence_err = agent.event_log_persistence_error();
    }
    if let Some(err) = persistence_err {
        return Err(err);
    }
    if let Some(err) = mid_task_exit_err {
        crate::mark_failure_reported();
        return Err(err);
    }
    Ok(())
}

#[cfg(all(feature = "tui", test))]
pub(crate) async fn run_live_agent_tui_input_loop(
    async_input_rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    agent: &mut Agent,
    task_control: &crate::lifecycle::control::TaskControl,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
    skill_registry: &crate::skills::SkillRegistry,
) {
    let mut unused_outcome = None;
    run_live_agent_tui_input_loop_with_outcome(
        async_input_rx,
        agent,
        task_control,
        bridge_event_tx,
        bridge_shared_state,
        skill_registry,
        &mut unused_outcome,
    )
    .await;
}

#[cfg(feature = "tui")]
async fn run_live_agent_tui_input_loop_with_outcome(
    async_input_rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    agent: &mut Agent,
    task_control: &crate::lifecycle::control::TaskControl,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
    skill_registry: &crate::skills::SkillRegistry,
    last_run_outcome: &mut Option<TuiLastRunOutcome>,
) {
    run_live_agent_tui_input_loop_with_outcome_boxed(
        async_input_rx,
        agent,
        task_control,
        bridge_event_tx,
        bridge_shared_state,
        skill_registry,
        last_run_outcome,
    )
    .await;
}

#[cfg(feature = "tui")]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn run_live_agent_tui_input_loop_with_outcome_boxed<'a>(
    async_input_rx: &'a mut tokio::sync::mpsc::UnboundedReceiver<String>,
    agent: &'a mut Agent,
    task_control: &'a crate::lifecycle::control::TaskControl,
    bridge_event_tx: &'a std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &'a crate::ui::tui::SharedDashboardState,
    skill_registry: &'a crate::skills::SkillRegistry,
    last_run_outcome: &'a mut Option<TuiLastRunOutcome>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>> {
    Box::pin(run_live_agent_tui_input_loop_with_outcome_inner(
        async_input_rx,
        agent,
        task_control,
        bridge_event_tx,
        bridge_shared_state,
        skill_registry,
        last_run_outcome,
    ))
}

#[cfg(feature = "tui")]
fn send_tui_log_line(
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    message: String,
) {
    let safe_lines = crate::ui::components::tui_safe_lines(&message);
    if safe_lines.is_empty() {
        let safe = crate::ui::components::tui_safe_text(&message);
        if !safe.is_empty() {
            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::Log {
                level: crate::ui::tui::LogLevel::Info,
                message: safe,
            });
        }
    } else {
        for line in safe_lines {
            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::Log {
                level: crate::ui::tui::LogLevel::Info,
                message: line,
            });
        }
    }
}

#[cfg(feature = "tui")]
enum TuiSingleLineDispatch {
    Handled,
    Fallthrough(String),
}

#[cfg(feature = "tui")]
#[inline(never)]
fn dispatch_tui_endpoint_and_model_slash_boxed<'a>(
    input: &'a str,
    agent: &'a mut Agent,
    bridge_event_tx: &'a std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &'a crate::ui::tui::SharedDashboardState,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + 'a>> {
    Box::pin(dispatch_tui_endpoint_and_model_slash(
        input,
        agent,
        bridge_event_tx,
        bridge_shared_state,
    ))
}

#[cfg(feature = "tui")]
async fn dispatch_tui_endpoint_and_model_slash(
    raw_input: &str,
    agent: &mut Agent,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
) -> bool {
    let log_line = |msg: String| send_tui_log_line(bridge_event_tx, msg);

    if raw_input == "/model" {
        log_line(model_status_text(agent));
        return true;
    }
    if let Some(name) = raw_input.strip_prefix("/model ") {
        let name = name.trim();
        if name.is_empty() {
            log_line(model_status_text(agent));
        } else {
            match agent.switch_model_with_local_boot(name).await {
                Ok(outcome) => {
                    let is_offline = matches!(
                        outcome,
                        crate::agent::ModelSwitchOutcome::RolledBackOffline { .. }
                    );
                    if let Ok(mut state) = bridge_shared_state.lock() {
                        state.model = agent.config().model.clone();
                        state.connected =
                            !is_offline && agent.config().endpoint != "http://127.0.0.1:0/v1";
                    }
                    if is_offline {
                        let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::Log {
                            level: crate::ui::tui::LogLevel::Warning,
                            message: outcome.render_slash_message(agent),
                        });
                    } else {
                        log_line(outcome.render_slash_message(agent));
                    }
                }
                Err(e) => {
                    if let Ok(mut state) = bridge_shared_state.lock() {
                        state.model = agent.config().model.clone();
                        state.connected = agent.config().endpoint != "http://127.0.0.1:0/v1";
                    }
                    log_line(format!("/model failed: {e}"));
                }
            }
        }
        return true;
    }

    let endpoint_owned;
    let input = if raw_input == "/upgrade" || raw_input.starts_with("/upgrade ") {
        let arg = raw_input
            .strip_prefix("/upgrade")
            .map(str::trim)
            .unwrap_or("");
        endpoint_owned = if arg.is_empty() {
            "/endpoint upgrade".to_string()
        } else {
            format!("/endpoint upgrade {arg}")
        };
        endpoint_owned.as_str()
    } else {
        raw_input
    };

    if input == "/endpoint" || input.starts_with("/endpoint ") {
        let sub = input.strip_prefix("/endpoint").map(str::trim).unwrap_or("");
        let sub_lower = sub.to_ascii_lowercase();
        match sub_lower.as_str() {
            "" | "status" => {
                let gemma_online =
                    crate::boot::model::is_boot_server_healthy(crate::boot::model::SERVER_PORT)
                        .await;
                let srv_kind = crate::boot::model::active_boot_server_kind();
                let kind_note = match srv_kind {
                    Some(crate::engine::EngineKind::StubHarness) => "non-neural offline stub",
                    Some(_) if gemma_online => "online (neural)",
                    _ if gemma_online => "online",
                    _ => "standby",
                };
                log_line(format!(
                    "/endpoint: {} · model: {} · ctx: {} · local boot (:8787): {} (use `/endpoint scout` or `/endpoint upgrade <model>`)",
                    crate::config::redact_endpoint(&agent.config().endpoint),
                    agent.config().model,
                    agent.config().context_length,
                    kind_note
                ));
            }
            "scout" | "gemma" | "find" | "auto" | "recover" => {
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
                    message:
                        "🦊 Scouting live recovery candidates (approval required before switching)…"
                            .to_string(),
                });
                match agent.scout_recovery_candidates(true).await {
                    Ok(report) => {
                        let offer = agent.stage_recovery_offer(report, None);
                        if offer.ordered_candidates.is_empty() && !offer.offline_available {
                            agent.clear_pending_recovery_offer();
                            log_line(
                                "⚠️ Endpoint Scout: no live fallback endpoints or cached offline GGUF responded."
                                    .to_string(),
                            );
                        } else {
                            for line in agent.format_recovery_candidates_table(&offer).lines() {
                                log_line(line.to_string());
                            }
                            log_line(format!(
                                "Approve explicitly with `/endpoint use <1..={}>`, `/endpoint offline`, or `/endpoint cancel`.",
                                offer.ordered_candidates.len()
                            ));
                        }
                    }
                    Err(e) => {
                        log_line(format!("⚠️ Endpoint Scout failed: {e}"));
                    }
                }
            }
            "use" | "select" | "approve" => {
                log_line(
                    "Usage: `/endpoint use <rank>` (after `/endpoint recover`), `/endpoint offline`, or `/endpoint cancel`."
                        .to_string(),
                );
            }
            _ if sub_lower.starts_with("use ")
                || sub_lower.starts_with("select ")
                || sub_lower.starts_with("approve ") =>
            {
                let choice = sub
                    .split_once(char::is_whitespace)
                    .map(|(_, rest)| rest.trim())
                    .unwrap_or("");
                apply_tui_staged_recovery_selection(
                    agent,
                    choice,
                    "tui_endpoint_use_approved",
                    bridge_event_tx,
                    bridge_shared_state,
                )
                .await;
            }
            "offline" => {
                let interrupted_task = agent
                    .pending_recovery_offer()
                    .and_then(|o| o.interrupted_task.clone());
                agent.clear_pending_recovery_offer();
                match agent
                    .activate_offline_fallback_live_with_reason(
                        None,
                        false,
                        "tui_operator_approved_offline_fallback",
                        interrupted_task.as_deref(),
                    )
                    .await
                {
                    Ok(banner) => {
                        if let Ok(mut state) = bridge_shared_state.lock() {
                            state.model = agent.config().model.clone();
                            state.connected = true;
                        }
                        let _ = bridge_event_tx
                            .send(crate::ui::tui::TuiEvent::RunOutcome { summary: banner });
                        if let Some(task) = interrupted_task {
                            let resume_res = agent
                                .resume_or_continue_interrupted_task_after_provider_switch(&task)
                                .await
                                .map(|_| ());
                            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                                summary: tui_run_outcome_text(agent, &resume_res),
                            });
                        }
                    }
                    Err(e) => log_line(format!("⚠️ Offline neural fallback unavailable: {e}")),
                }
            }
            "cancel" => {
                agent.clear_pending_recovery_offer();
                log_line(
                    "Cleared staged provider recovery candidates; active configuration unchanged."
                        .to_string(),
                );
            }
            "guide" => {
                let active = agent.config().model.clone();
                let text = crate::cli::guide_cmd::guide_slash_text("models", Some(&active)).await;
                for line in text.lines() {
                    log_line(line.to_string());
                }
            }
            "upgrade" => {
                let hw = crate::engine::probe_hardware();
                let rec = hw.recommended_cohort_model_id();
                log_line(format!(
                    "Usage: `/endpoint upgrade <gemma|lfm3|lfm3-256k|slq|bonsai|inkling>` — recommended for this host ({:.1} GiB RAM, {}): `{rec}`",
                    hw.ram_total_mb as f64 / 1024.0,
                    hw.preferred_backend().as_str()
                ));
            }
            _ if sub_lower.starts_with("upgrade ") => {
                let raw_arg = sub.get("upgrade ".len()..).map(str::trim).unwrap_or("");
                let mut clean_superseded = false;
                let mut target_parts: Vec<&str> = Vec::new();
                for tok in raw_arg.split_whitespace() {
                    if matches!(tok, "--clean-old" | "--cleanup" | "--cleanup-superseded") {
                        clean_superseded = true;
                    } else {
                        target_parts.push(tok);
                    }
                }
                let target_joined = target_parts.join(" ");
                let target_opt = (!target_joined.is_empty()).then_some(target_joined.as_str());
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
                    message: format!(
                        "🦊 Running atomic model upgrade ({}) with SHA-256 & tool-call canary…",
                        target_opt.unwrap_or("auto")
                    ),
                });
                match crate::boot::upgrade::upgrade_agent_endpoint(
                    agent,
                    target_opt,
                    clean_superseded,
                )
                .await
                {
                    Ok(outcome) if outcome.ok => {
                        if let Ok(mut state) = bridge_shared_state.lock() {
                            state.model = agent.config().model.clone();
                            state.connected = true;
                        }
                        let summary =
                            crate::boot::upgrade::format_endpoint_upgrade_success(&outcome);
                        let _ =
                            bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome { summary });
                    }
                    Ok(outcome) => {
                        if let Ok(mut state) = bridge_shared_state.lock() {
                            state.model = agent.config().model.clone();
                            state.connected = outcome.server_restored;
                        }
                        log_line(crate::boot::upgrade::format_endpoint_upgrade_failure(
                            &outcome,
                        ));
                    }
                    Err(e) => {
                        if let Ok(mut state) = bridge_shared_state.lock() {
                            state.model = agent.config().model.clone();
                        }
                        log_line(format!("⚠️ Model upgrade failed: {e:#}"));
                    }
                }
            }
            _ if sub.starts_with("http://") || sub.starts_with("https://") => {
                let target_url = sub.trim();
                if crate::boot::chat::url_has_embedded_credentials(target_url) {
                    log_line(
                        "⚠️ Refused endpoint URL with embedded credentials; set `SELFWARE_API_KEY` instead."
                            .to_string(),
                    );
                    return true;
                }
                if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(target_url)
                    .is_some()
                {
                    log_line(
                        "⚠️ Refused link-local, metadata, or zone-ID SSRF endpoint URL."
                            .to_string(),
                    );
                    return true;
                }
                let expected_model = agent.config().model.clone();
                let probed = crate::boot::endpoint_scout::probe_openai_endpoint(
                    target_url,
                    "User Endpoint",
                    None,
                    Some(&expected_model),
                    Some(agent.config().context_length),
                    None,
                    std::time::Duration::from_millis(3000),
                )
                .await;
                let chosen = match probed {
                    Some(chosen) => chosen,
                    None => {
                        if let Some(other) = crate::boot::endpoint_scout::probe_openai_endpoint(
                            target_url,
                            "User Endpoint",
                            None,
                            None,
                            None,
                            None,
                            std::time::Duration::from_millis(1500),
                        )
                        .await
                        {
                            if crate::boot::endpoint_scout::boot_model_ids_agree(
                                &other.model,
                                &expected_model,
                            ) {
                                other
                            } else {
                                log_line(format!(
                                    "⚠️ Refused `/endpoint` switch to `{}`: `/models` served `{}` instead of `{}` (active endpoint `{}` unchanged).",
                                    crate::config::redact_endpoint(target_url),
                                    other.model,
                                    expected_model,
                                    crate::config::redact_endpoint(&agent.config().endpoint),
                                ));
                                return true;
                            }
                        } else {
                            log_line(format!(
                                "⚠️ Refused `/endpoint` switch to `{}`: `/models` probe did not verify a live OpenAI-compatible endpoint serving `{}` (active endpoint `{}` unchanged).",
                                crate::config::redact_endpoint(target_url),
                                expected_model,
                                crate::config::redact_endpoint(&agent.config().endpoint),
                            ));
                            return true;
                        }
                    }
                };
                if !crate::boot::endpoint_scout::boot_model_ids_agree(
                    &chosen.model,
                    &expected_model,
                ) {
                    log_line(format!(
                        "⚠️ Refused `/endpoint` switch to `{}`: `/models` served `{}` instead of `{}` (active endpoint `{}` unchanged).",
                        crate::config::redact_endpoint(target_url),
                        chosen.model,
                        expected_model,
                        crate::config::redact_endpoint(&agent.config().endpoint),
                    ));
                    return true;
                }
                let live_ctx = chosen.context_length;
                let latency_ms = chosen.latency_ms;
                match agent.apply_scouted_endpoint(&chosen) {
                    Ok(()) => {
                        if let Ok(mut state) = bridge_shared_state.lock() {
                            state.model = agent.config().model.clone();
                            state.connected = true;
                        }
                        let ctx_display = live_ctx
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "unknown".to_string());
                        let msg = format!(
                            "🦊 Switched session endpoint to `{}` (model `{}` · ctx {ctx_display} · verified via `/models` in {latency_ms}ms)",
                            crate::config::redact_endpoint(&agent.config().endpoint),
                            agent.config().model,
                        );
                        let _ = bridge_event_tx
                            .send(crate::ui::tui::TuiEvent::RunOutcome { summary: msg });
                    }
                    Err(e) => log_line(format!("/endpoint switch failed: {e}")),
                }
            }
            _ => {
                log_line(
                    "Usage: `/endpoint [status | scout | gemma | upgrade <model> | <http(s)://host:port/v1>]`"
                        .to_string(),
                );
            }
        }
        return true;
    }

    if input == "/doctor" {
        let report = crate::doctor::run_doctor(None).await;
        let issues: Vec<&str> = report
            .checks
            .iter()
            .filter(|check| !matches!(check.status, crate::doctor::CheckStatus::Ok))
            .map(|check| check.name.as_str())
            .collect();
        if issues.is_empty() {
            log_line(format!(
                "/doctor: all {} checks passed",
                report.checks.len()
            ));
        } else {
            log_line(format!(
                "/doctor: {} issue(s) — {}",
                issues.len(),
                issues.join(", ")
            ));
        }
        return true;
    }
    if input == "/mcp" {
        log_line(mcp_servers_text(agent.config()));
        return true;
    }
    if input == "/guide" || input.starts_with("/guide ") {
        let sub = input.strip_prefix("/guide").map(str::trim).unwrap_or("");
        if let Some(slug_arg) = guide_cmd::parse_guide_use_subcommand(sub) {
            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
                message: format!("🦊 Activating `{slug_arg}` via pure-Rust engine…"),
            });
            match guide_cmd::guide_use_model_for_agent(agent, &slug_arg).await {
                Ok((outcome, summary)) => {
                    if let Ok(mut state) = bridge_shared_state.lock() {
                        state.model = outcome.entry.model_id.to_string();
                        state.connected = true;
                    }
                    let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome { summary });
                }
                Err(e) => {
                    log_line(format!("⚠️ {e}"));
                }
            }
        } else {
            let active = agent.config().model.clone();
            log_line(guide_cmd::guide_slash_text(sub, Some(&active)).await);
        }
        return true;
    }
    if input == "/mobile" || input.starts_with("/mobile ") {
        let sub = input.strip_prefix("/mobile").map(str::trim).unwrap_or("");
        log_line(mobile_cmd::mobile_slash_text(sub).await);
        return true;
    }
    if input == "/tour"
        || input.starts_with("/tour ")
        || input == "/walkthrough"
        || input.starts_with("/walkthrough ")
    {
        let arg = input
            .strip_prefix("/tour")
            .or_else(|| input.strip_prefix("/walkthrough"))
            .map(str::trim)
            .unwrap_or("");
        let step = arg.parse::<usize>().ok();
        let ws_root = agent.workspace_root_path();
        log_line(tour_cmd::format_walkthrough_text(step, &ws_root));
        return true;
    }
    if input == "/restore-primary" || input.starts_with("/restore-primary ") {
        match Agent::parse_restore_primary_slash_args(input) {
            Ok(discard_queued) => {
                match agent
                    .restore_primary_endpoint_with_options(discard_queued)
                    .await
                {
                    Ok(msg) => {
                        if let Ok(mut state) = bridge_shared_state.lock() {
                            state.model = agent.config().model.clone();
                            state.connected = true;
                        }
                        log_line(msg);
                    }
                    Err(err) => {
                        log_line(format!("Restore primary failed: {err:#}"));
                    }
                }
            }
            Err(usage_err) => {
                log_line(format!("Restore primary error: {usage_err}"));
            }
        }
        return true;
    }
    false
}

#[cfg(feature = "tui")]
#[inline(never)]
fn dispatch_tui_edit_and_ops_slash_boxed<'a>(
    input: &'a str,
    agent: &'a mut Agent,
    task_control: &'a crate::lifecycle::control::TaskControl,
    bridge_event_tx: &'a std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &'a crate::ui::tui::SharedDashboardState,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<TuiSingleLineDispatch>> + 'a>> {
    Box::pin(dispatch_tui_edit_and_ops_slash(
        input,
        agent,
        task_control,
        bridge_event_tx,
        bridge_shared_state,
    ))
}

#[cfg(feature = "tui")]
async fn dispatch_tui_edit_and_ops_slash(
    input: &str,
    agent: &mut Agent,
    task_control: &crate::lifecycle::control::TaskControl,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
) -> Option<TuiSingleLineDispatch> {
    let log_line = |msg: String| send_tui_log_line(bridge_event_tx, msg);

    // Shell passthrough (gemini/aider `!cmd`): run the command, show the
    // output, and push it into the conversation as context so the next task
    // sees it. When container sandbox isolation is enabled (`Ctrl+K` or
    // `/sandbox on`), execute inside the isolated container instead of on host.
    if let Some(cmd) = input.strip_prefix('!').map(str::trim) {
        if cmd.is_empty() {
            log_line("usage: !<command>".to_string());
            return Some(TuiSingleLineDispatch::Handled);
        }
        let rendered = if task_control.is_sandbox_enabled() {
            execute_container_sandbox_command(cmd).await
        } else {
            agent.shell_passthrough(cmd).await
        };
        log_line(rendered);
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/undo" {
        let out = agent.undo_last_edit().await;
        if let Ok(mut state) = bridge_shared_state.lock() {
            state.model = agent.config().model.clone();
            state.connected = agent.config().endpoint != "http://127.0.0.1:0/v1";
        }
        log_line(out);
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/redo" {
        let out = agent.redo_last_edit().await;
        if let Ok(mut state) = bridge_shared_state.lock() {
            state.model = agent.config().model.clone();
            state.connected = agent.config().endpoint != "http://127.0.0.1:0/v1";
        }
        log_line(out);
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/rollback" || input.starts_with("/rollback ") {
        use crate::safety::git_exec::{GitScope, SanitizedGitExt};
        let sub = input
            .strip_prefix("/rollback")
            .map(str::trim)
            .unwrap_or("edit");
        match sub {
            "" | "edit" | "undo" => {
                let undo_out = agent.undo_last_edit().await;
                if let Ok(mut state) = bridge_shared_state.lock() {
                    state.model = agent.config().model.clone();
                    state.connected = agent.config().endpoint != "http://127.0.0.1:0/v1";
                }
                log_line(format!("/rollback edit: {undo_out}"));
            }
            "stash" => {
                let res = std::process::Command::new("git")
                    .sanitized_git(".", GitScope::Internal)
                    .env("LC_ALL", "C")
                    .args(["stash", "push", "-u", "-m", "selfware-tui-rollback"])
                    .output();
                match res {
                    Ok(out) => {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        log_line(format_rollback_stash_outcome(
                            out.status.success(),
                            out.status.code(),
                            &stdout,
                            &stderr,
                        ));
                    }
                    Err(e) => log_line(format!("/rollback stash failed: {e}")),
                }
            }
            "status" => {
                let git_stat = std::process::Command::new("git")
                    .sanitized_git(".", GitScope::Internal)
                    .args(["status", "--short", "--branch"])
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_else(|| "(git status unavailable)".to_string());
                log_line(format!(
                    "/rollback status:\n{git_stat}\n{}",
                    journal_entries_text(5)
                ));
            }
            other => log_line(format!(
                "/rollback: unknown mode '{other}' (use: /rollback [edit|stash|status])"
            )),
        }
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/unstuck" || input.starts_with("/unstuck ") {
        let sub = input.strip_prefix("/unstuck").map(str::trim).unwrap_or("");
        let before = agent.message_count();
        let target = agent.compaction_threshold();
        let _ = agent.compress_to_structured_summary(target);
        let after = agent.message_count();
        if sub.eq_ignore_ascii_case("reset") {
            agent.reset_cancellation();
            log_line(format!(
                "/unstuck reset: cleared cancellation latch and compacted context ({before} → {after} messages)"
            ));
        } else {
            let note = if sub.is_empty() || sub.eq_ignore_ascii_case("nudge") {
                "Unstuck recovery activated: compacted stale turns. Ready for your next instruction."
            } else {
                sub
            };
            let _ = task_control.enqueue_user_message(note);
            log_line(format!(
                "/unstuck: compacted context ({before} → {after} messages) and queued recovery directive"
            ));
        }
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/sandbox" || input.starts_with("/sandbox ") {
        let sub = input.strip_prefix("/sandbox").map(str::trim).unwrap_or("");
        let sub_lower = sub.to_ascii_lowercase();
        match sub_lower.as_str() {
            "" | "status" => {
                let rt = crate::ui::tui::detect_container_runtime().unwrap_or("none detected");
                log_line(format!(
                    "/sandbox: {} (container runtime: {rt})",
                    if task_control.is_sandbox_enabled() {
                        "ON"
                    } else {
                        "OFF"
                    }
                ));
            }
            "on" | "true" | "1" | "enable" => {
                agent.set_sandbox_mode(true);
                task_control.set_sandbox_enabled(true);
                let rt = crate::ui::tui::detect_container_runtime().unwrap_or("none detected");
                log_line(format!(
                    "/sandbox: container isolation ENABLED (runtime: {rt})"
                ));
            }
            "off" | "false" | "0" | "disable" => {
                agent.set_sandbox_mode(false);
                task_control.set_sandbox_enabled(false);
                log_line("/sandbox: container isolation DISABLED".to_string());
            }
            _ if sub_lower.starts_with("run ") => {
                let cmd_str = sub[4..].trim();
                if cmd_str.is_empty() {
                    log_line("Usage: /sandbox run <command>".to_string());
                } else {
                    let out = execute_container_sandbox_command(cmd_str).await;
                    log_line(out);
                }
            }
            _ => {
                log_line("Usage: /sandbox [on|off|status|run <cmd>] (or Ctrl+K in TUI)".to_string())
            }
        }
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/queue" || input.starts_with("/queue ") {
        let sub = input.strip_prefix("/queue").map(str::trim).unwrap_or("");
        match sub {
            "" | "list" | "ls" => {
                let items = task_control.list_queued_messages();
                if items.is_empty() {
                    log_line("/queue: empty".to_string());
                } else {
                    log_line(format!(
                        "/queue ({} pending): {}",
                        items.len(),
                        items.join(" | ")
                    ));
                }
            }
            "clear" | "flush" => {
                let n = task_control.clear_queued_messages();
                log_line(format!("/queue: cleared {n} message(s)"));
            }
            other => {
                let n = task_control.enqueue_user_message(other);
                log_line(format!("/queue: queued message #{n}"));
            }
        }
        return Some(TuiSingleLineDispatch::Handled);
    }
    if let Some(rendered) = agent.dispatch_ops_or_security_slash(input, true).await {
        log_line(rendered);
        let trimmed_slash = input.trim();
        if trimmed_slash == "/project"
            || trimmed_slash.starts_with("/project ")
            || trimmed_slash == "/phi"
            || trimmed_slash.starts_with("/phi ")
        {
            if let Some(tip) = agent.micro_tips.maybe_emit(
                tour_cmd::MicroTipKind::PhiProjectPolicy,
                crate::output::should_suppress_output(),
            ) {
                let body = tip.strip_prefix("Did you know? ").unwrap_or(tip);
                log_line(format!("💡 Did you know? {body}"));
            }
        }
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/subagent" || input.starts_with("/subagent ") {
        match subagent_cmd::parse_subagent_slash(input) {
            Ok(action) => {
                let rendered = subagent_cmd::execute_subagent_slash_command(
                    action,
                    &agent.run_supervisor(),
                    agent.config(),
                )
                .await;
                log_line(rendered);
            }
            Err(e) => log_line(format!("❌ {e}")),
        }
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/orchestrate" || input == "/swarm" {
        log_line("Usage: /orchestrate <task> (or /swarm <task>)".to_string());
        return Some(TuiSingleLineDispatch::Handled);
    }
    if let Some(rest) = input
        .strip_prefix("/orchestrate ")
        .or_else(|| input.strip_prefix("/swarm "))
    {
        let task_text = rest.trim();
        if task_text.is_empty() {
            log_line("Usage: /orchestrate <task> (or /swarm <task>)".to_string());
            return Some(TuiSingleLineDispatch::Handled);
        }
        agent.activate_tool("subagent");
        agent.authorize_tool_session("subagent");
        return Some(TuiSingleLineDispatch::Fallthrough(
            orchestrate_cmd::wrap_orchestrator_task_prompt(
                task_text,
                &[],
                agent.max_subagent_depth(),
            ),
        ));
    }
    if input == "/permissions" {
        log_line(permissions_text(agent));
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/bug" {
        log_line(bug_report_text(agent));
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/journal" {
        log_line(journal_entries_text(10));
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/memory" {
        log_line(agent.memory_status_text());
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/tools" {
        log_line(tools_text(agent));
        return Some(TuiSingleLineDispatch::Handled);
    }
    if input == "/garden" {
        match crate::ui::garden::build_garden_from_path(".") {
            Ok(garden) => {
                let rendered = garden.render();
                for line in crate::ui::components::tui_safe_lines(&rendered)
                    .into_iter()
                    .take(24)
                {
                    log_line(line);
                }
            }
            Err(e) => log_line(format!("/garden failed: {e}")),
        }
        return Some(TuiSingleLineDispatch::Handled);
    }
    None
}

#[cfg(feature = "tui")]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn dispatch_tui_analysis_and_resume_slash_boxed<'a>(
    input: String,
    agent: &'a mut Agent,
    bridge_event_tx: &'a std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    skill_registry: &'a crate::skills::SkillRegistry,
    last_run_outcome: &'a mut Option<TuiLastRunOutcome>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = TuiSingleLineDispatch> + 'a>> {
    Box::pin(dispatch_tui_analysis_and_resume_slash(
        input,
        agent,
        bridge_event_tx,
        skill_registry,
        last_run_outcome,
    ))
}

#[cfg(feature = "tui")]
async fn dispatch_tui_analysis_and_resume_slash(
    mut input: String,
    agent: &mut Agent,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    skill_registry: &crate::skills::SkillRegistry,
    last_run_outcome: &mut Option<TuiLastRunOutcome>,
) -> TuiSingleLineDispatch {
    let log_line = |msg: String| send_tui_log_line(bridge_event_tx, msg);

    if input == "/analyze" || input.starts_with("/analyze ") {
        let path = input
            .strip_prefix("/analyze")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .unwrap_or(".");
        let analyze_res = agent.analyze(path).await;
        *last_run_outcome = Some(TuiLastRunOutcome::from_run_result(&analyze_res));
        if let Err(e) = analyze_res {
            log_line(format!("/analyze failed: {e}"));
        }
        return TuiSingleLineDispatch::Handled;
    }
    if input == "/review" || input.starts_with("/review ") {
        let path = input
            .strip_prefix("/review")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .unwrap_or(".");
        let review_res = agent.review(path).await;
        *last_run_outcome = Some(TuiLastRunOutcome::from_run_result(&review_res));
        if let Err(e) = review_res {
            log_line(format!("/review failed: {e}"));
        }
        return TuiSingleLineDispatch::Handled;
    }
    if input == "/explain" || input.starts_with("/explain ") {
        let args = input.strip_prefix("/explain").map(str::trim).unwrap_or("");
        if args.is_empty() {
            log_line(
                "Usage: /explain <path> | /explain --level <level> | /explain --curriculum <dir>"
                    .to_string(),
            );
        } else {
            for line in agent.handle_explain_command(args).await {
                log_line(line);
            }
        }
        return TuiSingleLineDispatch::Handled;
    }
    if input == "/scan" || input.starts_with("/scan ") {
        let path_arg = input
            .strip_prefix("/scan")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .unwrap_or(".");
        if path_arg == "help" {
            log_line("Usage: /scan <path>".to_string());
        } else {
            for line in agent.handle_scan_command(path_arg).await {
                log_line(line);
            }
        }
        return TuiSingleLineDispatch::Handled;
    }
    if input == "/resume" {
        log_line(journal_entries_text(10));
        log_line("resume one with: /resume <task-id-prefix>".to_string());
        return TuiSingleLineDispatch::Handled;
    }
    if let Some(prefix) = input.strip_prefix("/resume ").map(str::trim) {
        let tasks = crate::agent::Agent::list_tasks().unwrap_or_default();
        let entry = tasks.iter().find(|t| t.task_id.starts_with(prefix));
        match entry {
            Some(entry) => {
                let task_id = entry.task_id.clone();
                let title = format!(
                    "{}{}",
                    journal_title(&entry.task_description, 48),
                    entry.edited_suffix()
                );
                match Agent::resume(agent.config().clone(), &task_id).await {
                    Ok(resumed) => {
                        let (lines, cont_result) =
                            finish_tui_resumed_agent(agent, resumed, &title).await;
                        if let Some(ref res) = cont_result {
                            *last_run_outcome = Some(TuiLastRunOutcome::from_run_result(res));
                            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                                summary: tui_run_outcome_text(agent, res),
                            });
                        }
                        for line in lines {
                            log_line(line);
                        }
                    }
                    Err(e) => log_line(format!("/resume failed: {e}")),
                }
            }
            None => log_line(format!("no journal entry matching '{prefix}'")),
        }
        return TuiSingleLineDispatch::Handled;
    }
    if input == "/skills" {
        if skill_registry.is_empty() {
            log_line(
                "no skills found in ~/.selfware/skills, ./.selfware/skills, or ./.selfware/commands"
                    .to_string(),
            );
        } else {
            let mut out = format!("{} skill(s) available:", skill_registry.len());
            for skill in skill_registry.list() {
                let unverified_suffix = if skill.verified { "" } else { " (UNVERIFIED)" };
                out.push_str(&format!(
                    "\n  /{}{} — {}",
                    skill.name, unverified_suffix, skill.description
                ));
            }
            log_line(out);
        }
        return TuiSingleLineDispatch::Handled;
    }
    // Dynamic slash skill invocation or unsupported slash command.
    if crate::agent::interactive::looks_like_slash_command(input.trim()) {
        if let Some(cmd_rest) = input.trim().strip_prefix('/') {
            let mut parts = cmd_rest.splitn(2, ' ');
            let skill_name = parts.next().unwrap_or("");
            let arguments = parts.next().unwrap_or("").trim();
            if let Some(skill) = skill_registry.get(skill_name) {
                let unverified_suffix = if skill.verified { "" } else { " (UNVERIFIED)" };
                log_line(format!("Activated skill: /{skill_name}{unverified_suffix}"));
                input = skill.render_with_trust_gate(arguments);
            } else {
                warn!("Slash command '{}' not supported in TUI mode", input);
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::Log {
                    level: crate::ui::tui::LogLevel::Warning,
                    message: format!(
                        "'{}' is not supported in TUI mode — use interactive CLI mode",
                        input
                    ),
                });
                return TuiSingleLineDispatch::Handled;
            }
        }
    }
    TuiSingleLineDispatch::Fallthrough(input)
}

#[cfg(feature = "tui")]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn dispatch_tui_single_line_input_boxed<'a>(
    input: String,
    agent: &'a mut Agent,
    task_control: &'a crate::lifecycle::control::TaskControl,
    bridge_event_tx: &'a std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &'a crate::ui::tui::SharedDashboardState,
    skill_registry: &'a crate::skills::SkillRegistry,
    last_run_outcome: &'a mut Option<TuiLastRunOutcome>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = TuiSingleLineDispatch> + 'a>> {
    Box::pin(async move {
        let log_line = |msg: String| send_tui_log_line(bridge_event_tx, msg);

        if agent.pending_recovery_offer().is_some() {
            let trimmed_ans = input.trim();
            let lower_ans = trimmed_ans.to_ascii_lowercase();
            let is_direct_recovery_reply =
                matches!(lower_ans.as_str(), "o" | "offline" | "c" | "cancel")
                    || trimmed_ans
                        .parse::<usize>()
                        .is_ok_and(|n| (1..=32).contains(&n));
            if is_direct_recovery_reply {
                apply_tui_staged_recovery_selection(
                    agent,
                    trimmed_ans,
                    "tui_mid_run_recovery_approved",
                    bridge_event_tx,
                    bridge_shared_state,
                )
                .await;
                return TuiSingleLineDispatch::Handled;
            }
        }

        if input.starts_with('!') {
            if let Some(outcome) = dispatch_tui_edit_and_ops_slash_boxed(
                &input,
                agent,
                task_control,
                bridge_event_tx,
                bridge_shared_state,
            )
            .await
            {
                return outcome;
            }
        }

        // /clear resets the model conversation so the next task starts
        // fresh (the TUI already cleared the display).
        if input == "/clear" {
            agent.clear_conversation();
            return TuiSingleLineDispatch::Handled;
        }
        // Plan-mode commands drive the real agent state via the same
        // public setters the interactive dispatcher uses; the
        // execution gate keys off the `plan_mode` bool.
        if input == "/plan" {
            agent.set_plan_mode(true);
            agent.enter_plan_mode();
            return TuiSingleLineDispatch::Handled;
        }
        if let Some(plan_task) = input.strip_prefix("/plan ").map(str::trim) {
            if plan_task.is_empty() {
                agent.set_plan_mode(true);
                agent.enter_plan_mode();
                return TuiSingleLineDispatch::Handled;
            }
            return TuiSingleLineDispatch::Fallthrough(build_plan_task_prompt(plan_task));
        }
        if input == "/execute" {
            agent.approve_plan();
            agent.set_plan_mode(false);
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/modify" {
            agent.clear_plan();
            agent.set_plan_mode(false);
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/yolo" || input.starts_with("/yolo ") {
            let arg = input.strip_prefix("/yolo").map(str::trim).unwrap_or("");
            match agent.apply_yolo_slash_arg(arg) {
                Ok((mode, summary)) => {
                    let _ = bridge_event_tx
                        .send(crate::ui::tui::TuiEvent::ModeChangeRequested { mode });
                    log_line(format!("/yolo: {summary}"));
                }
                Err(usage) => log_line(usage.to_string()),
            }
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/mode" || input.starts_with("/mode ") {
            let arg = input.strip_prefix("/mode").map(str::trim).unwrap_or("");
            let next_mode = if arg.is_empty() {
                Some(agent.cycle_execution_mode())
            } else {
                crate::config::ExecutionMode::parse_user_arg(arg).inspect(|&m| {
                    agent.set_execution_mode(m);
                })
            };
            match next_mode {
                Some(mode) => {
                    let _ = bridge_event_tx
                        .send(crate::ui::tui::TuiEvent::ModeChangeRequested { mode });
                }
                None => log_line(format!(
                    "/mode: unknown mode '{arg}' (valid: normal, auto-edit, yolo, daemon)"
                )),
            }
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/help" {
            for line in slash_help_text().lines() {
                log_line(line.to_string());
            }
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/status" {
            log_line(session_status_text(agent));
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/compact" {
            let before = agent.message_count();
            let target = agent.compaction_threshold();
            let did_compact = agent.compress_to_structured_summary(target);
            if did_compact {
                log_line(format!(
                    "/compact: dropped older messages to codebase-map listing — {} → {} messages (target ~{} tokens)",
                    before,
                    agent.message_count(),
                    target
                ));
            } else {
                log_line(format!(
                    "/compact: no messages dropped — history ({before} messages) already fits target ~{target} tokens"
                ));
            }
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/ctx" {
            log_line(agent.context_usage_text());
            return TuiSingleLineDispatch::Handled;
        }
        if input == "/cost" {
            for line in agent
                .session_usage()
                .render_cost_lines(agent.session_main_loop_tokens())
            {
                log_line(line);
            }
            return TuiSingleLineDispatch::Handled;
        }

        if dispatch_tui_endpoint_and_model_slash_boxed(
            &input,
            agent,
            bridge_event_tx,
            bridge_shared_state,
        )
        .await
        {
            return TuiSingleLineDispatch::Handled;
        }

        if let Some(outcome) = dispatch_tui_edit_and_ops_slash_boxed(
            &input,
            agent,
            task_control,
            bridge_event_tx,
            bridge_shared_state,
        )
        .await
        {
            return outcome;
        }

        dispatch_tui_analysis_and_resume_slash_boxed(
            input,
            agent,
            bridge_event_tx,
            skill_registry,
            last_run_outcome,
        )
        .await
    })
}

#[cfg(feature = "tui")]
#[inline(never)]
fn run_tui_agent_task_boxed<'a>(
    agent: &'a mut Agent,
    task: &'a str,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>> {
    Box::pin(agent.run_task(task))
}

#[cfg(feature = "tui")]
#[inline(never)]
fn recover_tui_failed_task_run_boxed<'a>(
    agent: &'a mut Agent,
    task: &'a str,
    run_result: Result<()>,
    bridge_event_tx: &'a std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &'a crate::ui::tui::SharedDashboardState,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>> {
    Box::pin(recover_tui_failed_task_run(
        agent,
        task,
        run_result,
        bridge_event_tx,
        bridge_shared_state,
    ))
}

#[cfg(feature = "tui")]
async fn apply_tui_staged_recovery_selection(
    agent: &mut Agent,
    choice: &str,
    reason: &str,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
) {
    let log_line = |msg: String| send_tui_log_line(bridge_event_tx, msg);
    match agent.apply_staged_recovery_choice(choice, reason).await {
        Ok((
            crate::agent::ApprovedRecoveryDecision::SwitchedToCandidate { backend_change, .. },
            interrupted_task,
        )) => {
            if let Ok(mut state) = bridge_shared_state.lock() {
                state.model = agent.config().model.clone();
                state.connected = true;
            }
            let summary = backend_change.banner_line();
            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome { summary });
            if let Some(task) = interrupted_task {
                let resume_res = agent
                    .resume_or_continue_interrupted_task_after_provider_switch(&task)
                    .await
                    .map(|_| ());
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                    summary: tui_run_outcome_text(agent, &resume_res),
                });
            }
        }
        Ok((
            crate::agent::ApprovedRecoveryDecision::ActivatedOfflineFallback { banner, .. },
            interrupted_task,
        )) => {
            if let Ok(mut state) = bridge_shared_state.lock() {
                state.model = agent.config().model.clone();
                state.connected = true;
            }
            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome { summary: banner });
            if let Some(task) = interrupted_task {
                let resume_res = agent
                    .resume_or_continue_interrupted_task_after_provider_switch(&task)
                    .await
                    .map(|_| ());
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                    summary: tui_run_outcome_text(agent, &resume_res),
                });
            }
        }
        Ok((crate::agent::ApprovedRecoveryDecision::VerificationFailed { detail, .. }, _)) => {
            log_line(format!("⚠️ {detail}"));
        }
        Ok((crate::agent::ApprovedRecoveryDecision::Cancelled, _)) => {
            log_line(
                "Provider recovery cancelled; active provider configuration left unchanged."
                    .to_string(),
            );
        }
        Err(e) => {
            log_line(format!("⚠️ {e}"));
        }
    }
}

#[cfg(feature = "tui")]
async fn recover_tui_failed_task_run(
    agent: &mut Agent,
    task: &str,
    mut run_result: Result<()>,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
) -> Result<()> {
    let log_line = |msg: String| send_tui_log_line(bridge_event_tx, msg);

    // `P0.4` + `P1.1`:
    // - Never auto-switch to a different provider without explicit operator approval.
    // - Automatic switch to local zero-egress `OfflineFallbackController` (`FunctionGemma 270M`
    //   loopback) happens ONLY when `--offline` / `--allow-offline-fallback` was explicitly opted into;
    //   and when it does, resumes from checkpoint rather than replaying `task` from turn 0.
    // - Otherwise, scout and stage ranked local/LAN/cloud candidates (`StagedRecoveryOffer`)
    //   and prompt the operator to select a candidate (`1..N`), `O` (offline fallback), or `C` (cancel).
    if let Err(ref err) = run_result {
        let err_text = format!("{err:#}");
        if !agent.is_cancelled()
            && crate::boot::offline_fallback::is_offline_connectivity_error(&err_text)
        {
            let offline_already_active = agent.offline_fallback_status().state
                != crate::boot::offline_fallback::OfflineFallbackState::OnlinePrimary;
            let offline_forced = crate::boot::offline_fallback::is_offline_forced(agent.config());
            if !offline_already_active {
                if let Ok(mut state) = bridge_shared_state.lock() {
                    state.connected = false;
                }
            }
            if !offline_already_active && agent.can_switch_model_mid_task() {
                if let Ok(banner) = agent
                    .activate_offline_fallback_live_with_reason(
                        None,
                        offline_forced,
                        "tui_mid_run_connectivity_loss",
                        Some(task),
                    )
                    .await
                {
                    if let Ok(mut state) = bridge_shared_state.lock() {
                        state.model = agent.config().model.clone();
                        state.connected = true;
                    }
                    log_line(banner.clone());
                    let _ = bridge_event_tx
                        .send(crate::ui::tui::TuiEvent::RunOutcome { summary: banner });
                    run_result = agent
                        .resume_or_continue_interrupted_task_after_provider_switch(task)
                        .await
                        .map(|_| ());
                }
            } else if !offline_already_active && !offline_forced {
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
                    message:
                        "🦊 Endpoint unreachable — scouting recovery candidates (approval required)…"
                            .to_string(),
                });
                if let Ok(report) = agent.scout_recovery_candidates(true).await {
                    let offer = agent.stage_recovery_offer(report, Some(task.to_string()));
                    if !offer.ordered_candidates.is_empty() || offer.offline_available {
                        for line in agent.format_recovery_candidates_table(&offer).lines() {
                            log_line(line.to_string());
                        }
                        log_line(format!(
                            "Reply with `1..={}` (or `/endpoint use <rank>`), `O` (`/endpoint offline`), or `C` (`/endpoint cancel`) to approve.",
                            offer.ordered_candidates.len()
                        ));
                    } else {
                        agent.clear_pending_recovery_offer();
                    }
                }
            }
        }
    }

    // If a single turn hit CALL_TIME_CAP (agent.max_call_secs) and the
    // operator did not cancel the run, automatically compact context
    // and run one recovery continuation so an autonomous workflow
    // does not die on a single over-long model call.
    if run_result.is_err()
        && !agent.is_cancelled()
        && agent
            .last_run_failure_mode()
            .is_some_and(|fm| fm.kind == crate::agent::failure_mode::FailureKind::CallTimeCap)
    {
        log_line(
            "⚡ CALL_TIME_CAP hit on a single model turn — compacting context and auto-continuing autonomous workflow…"
                .to_string(),
        );
        let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
            message: "⚡ Auto-recovering from CALL_TIME_CAP…".to_string(),
        });
        let target = agent.compaction_threshold();
        let _ = agent.compress_to_structured_summary(target);
        agent.reset_cancellation();
        let recovery_task = format!(
            "Continue the autonomous workflow for the task below from the current workspace state. \
             The previous turn hit the per-call time cap (CALL_TIME_CAP / agent.max_call_secs). \
             Keep each turn concise and execute one direct tool call at a time without over-long single-turn generation.\n\n\
             Original task:\n{task}"
        );
        run_result = run_tui_agent_task_boxed(agent, &recovery_task).await;
        if let Err(e) = &run_result {
            warn!("Agent failed on CALL_TIME_CAP recovery continuation: {}", e);
        }
    }

    run_result
}

#[cfg(feature = "tui")]
#[inline(never)]
fn drain_tui_queued_followups_boxed<'a>(
    agent: &'a mut Agent,
    task_control: &'a crate::lifecycle::control::TaskControl,
    bridge_event_tx: &'a std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    last_run_outcome: &'a mut Option<TuiLastRunOutcome>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>> {
    Box::pin(async move {
        loop {
            let remaining_queued = task_control.take_queued_messages();
            if remaining_queued.is_empty() {
                break;
            }
            let follow_up = remaining_queued.join("\n\n");
            send_tui_log_line(
                bridge_event_tx,
                format!(
                    "▶ Running {} queued follow-up message(s)…",
                    remaining_queued.len()
                ),
            );
            agent.reset_cancellation();
            let follow_result = run_tui_agent_task_boxed(agent, &follow_up).await;
            if let Err(e) = &follow_result {
                warn!("Agent failed to run queued follow-up task: {}", e);
            }
            *last_run_outcome = Some(TuiLastRunOutcome::from_run_result(&follow_result));
            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                summary: tui_run_outcome_text(agent, &follow_result),
            });
        }
    })
}

#[cfg(feature = "tui")]
#[allow(clippy::too_many_arguments)]
async fn run_live_agent_tui_input_loop_with_outcome_inner(
    async_input_rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    agent: &mut Agent,
    task_control: &crate::lifecycle::control::TaskControl,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
    skill_registry: &crate::skills::SkillRegistry,
    last_run_outcome: &mut Option<TuiLastRunOutcome>,
) {
    loop {
        let input = async_input_rx.recv().await;

        match input {
            Some(ref input)
                if !input.contains(['\n', '\r'])
                    && crate::input::command_registry::is_exit_command(input.trim()) =>
            {
                break
            }
            Some(mut input) => {
                if !input.contains(['\n', '\r']) {
                    match dispatch_tui_single_line_input_boxed(
                        input,
                        agent,
                        task_control,
                        bridge_event_tx,
                        bridge_shared_state,
                        skill_registry,
                        last_run_outcome,
                    )
                    .await
                    {
                        TuiSingleLineDispatch::Handled => continue,
                        TuiSingleLineDispatch::Fallthrough(next_input) => {
                            input = next_input;
                        }
                    }
                }
                // A stale latched cancel token (e.g. Esc pressed just as the
                // previous run finished) must not abort the new task.
                agent.reset_cancellation();
                // A fork queued from the Tasks pane runs as a new task whose
                // parent is the original.
                if let Some(parent) = task_control.take_fork_for(&input) {
                    agent.set_fork_parent(parent);
                }
                // @path attachments (claude/gemini parity): resolve `@file`
                // tokens into workspace-validated, sanitized, token-budgeted
                // context blocks appended to the task.
                let attachments = expand_attachments_for_agent(agent, &input);
                let task = if attachments.is_empty() {
                    input
                } else {
                    send_tui_log_line(
                        bridge_event_tx,
                        format!(
                            "attached {} file(s): {}",
                            attachments.len(),
                            attachments
                                .iter()
                                .map(|a| a.path.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                    format!("{}{}", input, render_attachments(&attachments))
                };
                // Run the task — this will emit events to the TUI through event_tx
                let mut run_result = run_tui_agent_task_boxed(agent, &task).await;
                if let Err(e) = &run_result {
                    warn!("Agent failed to run task: {}", e);
                }
                if run_result.is_err() {
                    run_result = recover_tui_failed_task_run_boxed(
                        agent,
                        &task,
                        run_result,
                        bridge_event_tx,
                        bridge_shared_state,
                    )
                    .await;
                }

                // End-of-task outcome in the chat + logs, like the CLI's
                // ✅/⚠️ banner and run summary (the TUI showed none).
                *last_run_outcome = Some(TuiLastRunOutcome::from_run_result(&run_result));
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                    summary: tui_run_outcome_text(agent, &run_result),
                });

                // If the user queued follow-up messages during the final step
                // (after the last `task_control_safe_point` check), drain and
                // execute them immediately so nothing sits stranded in the queue.
                drain_tui_queued_followups_boxed(
                    agent,
                    task_control,
                    bridge_event_tx,
                    last_run_outcome,
                )
                .await;
            }
            _ => break,
        }
    }
}

/// The TUI's end-of-task note: the failure-mode banner line (✅ / ⚠️ /
/// failure tag — the same verdict the CLI prints) followed by the run
/// summary. The banner line is omitted when the run ended before a
/// verdict was classified (the summary's `outcome:` line still says so).
#[cfg(feature = "tui")]
fn tui_run_outcome_text(agent: &Agent, run_result: &Result<()>) -> String {
    let summary = render_text_run_summary_for_agent(agent, &agent.run_summary(), run_result);
    match agent
        .last_run_failure_mode()
        .and_then(|fm| agent.outcome_banner(fm))
        .and_then(|banner| banner.lines().next().map(str::to_string))
    {
        Some(banner) => format!("{banner}\n{summary}"),
        None => summary,
    }
}

/// URL the `status` command probes: `{endpoint}/models`, which every
/// OpenAI-compatible server (SGLang, vLLM, llama.cpp, OpenRouter) routes.
/// The bare `/v1` base has no route on SGLang, so probing it reported a
/// false "Endpoint not found (404)" for a healthy endpoint (UX field test,
/// 0.9.0). Same convention as llm-doctor's backend detection.
fn status_probe_url(endpoint: &str) -> String {
    format!("{}/models", endpoint.trim_end_matches('/'))
}

#[cfg(any(feature = "tui", test))]
async fn finish_tui_resumed_agent(
    agent: &mut Agent,
    resumed: Agent,
    title: &str,
) -> (Vec<String>, Option<Result<()>>) {
    let count = resumed.message_count();
    let resume_task = resumed.current_checkpoint.is_some();
    // Carry this session's wiring over (event sender, permission channel,
    // progress emitter, Esc token, Tasks-pane control, …): the same helper
    // the REPL uses.
    agent.restore_resumed_state(resumed);
    if resume_task {
        let mut lines = vec![format!(
            "resumed '{title}' ({count} messages) — continuing task"
        )];
        agent.reset_cancellation();
        let cont_result = agent.continue_execution().await;
        match &cont_result {
            Ok(()) => {
                lines.push(crate::agent::interactive::render_interactive_resume_completion(agent));
            }
            Err(e) => {
                lines.push(format!("/resume: task continuation failed: {e}"));
            }
        }
        (lines, Some(cont_result))
    } else {
        (
            vec![format!(
                "resumed '{title}' ({count} messages) — continue chatting"
            )],
            None,
        )
    }
}

#[cfg(any(feature = "tui", test))]
fn format_rollback_stash_outcome(
    success: bool,
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> String {
    let detail = if !stdout.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };

    if !success {
        let code_str = exit_code.map_or_else(|| "signal".to_string(), |c| c.to_string());
        let reason = if detail.is_empty() {
            "git stash push exited non-zero without output"
        } else {
            detail
        };
        return format!("/rollback stash failed (exit {code_str}, no stash created): {reason}");
    }

    if stdout.contains("No local changes to save") || stderr.contains("No local changes to save") {
        return "/rollback stash: No local changes to save (no stash created)".to_string();
    }

    format!(
        "/rollback stash: {detail} (includes untracked worktree files via `-u`; recover anytime with `!git stash pop`)"
    )
}

fn validate_status_models_payload(bytes: &[u8]) -> std::result::Result<(), String> {
    let val: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "Endpoint /models returned non-JSON response".to_string())?;
    let Some(obj) = val.as_object() else {
        return Err("Endpoint /models returned invalid JSON root (expected object)".to_string());
    };
    if crate::boot::model::is_stub_json_value(&val) {
        return Err("Endpoint reported stub or non-neural runtime".to_string());
    }
    let has_catalog_array = obj.get("data").and_then(|v| v.as_array()).is_some()
        || obj.get("models").and_then(|v| v.as_array()).is_some();
    if !has_catalog_array {
        return Err("Endpoint /models JSON missing 'data' or 'models' array".to_string());
    }
    Ok(())
}

async fn read_bounded_status_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> std::result::Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if buf.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(format!(
                        "Endpoint /models response exceeded {} KiB cap",
                        max_bytes / 1024
                    ));
                }
                buf.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(buf),
            Err(e) => return Err(format!("Endpoint /models body read failed: {}", e)),
        }
    }
}

async fn probe_status_endpoint(config: &Config) -> (bool, String) {
    if let Err(err) = crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        &config.endpoint,
        config.agent.offline_mode,
    ) {
        return (false, err.to_string());
    }
    if requires_explicit_unattended_provider_decision(
        config,
        crate::boot::offline_fallback::is_offline_forced(config),
    ) {
        return (
            false,
            "Unconfigured (no config file or explicit --endpoint; skipped contacting compiled hosted default)"
                .to_string(),
        );
    }
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(2))
        .connect_timeout(std::time::Duration::from_secs(2));
    if crate::config::api_key::is_local_endpoint(&config.endpoint) {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(e) => return (false, format!("Endpoint unreachable: {}", e)),
    };
    let req = match crate::config::api_key::authorize_request(
        client.get(status_probe_url(&config.endpoint)),
        &config.endpoint,
        config.api_key.as_ref().map(|k| k.expose()),
    ) {
        Ok(req) => req,
        Err(e) => return (false, e.to_string()),
    };
    match req.send().await {
        Ok(resp) => {
            let code = resp.status();
            if code == reqwest::StatusCode::OK {
                match read_bounded_status_body(resp, 512 * 1024).await {
                    Ok(body) => match validate_status_models_payload(&body) {
                        Ok(()) => (true, "Connected".to_string()),
                        Err(reason) => (false, reason),
                    },
                    Err(reason) => (false, reason),
                }
            } else if code == reqwest::StatusCode::UNAUTHORIZED
                || code == reqwest::StatusCode::FORBIDDEN
            {
                (false, format!("Authentication failed ({})", code))
            } else if code == reqwest::StatusCode::NOT_FOUND {
                (false, format!("Endpoint not found ({})", code))
            } else if code == reqwest::StatusCode::METHOD_NOT_ALLOWED {
                (false, format!("Endpoint rejected GET /models ({})", code))
            } else if code.is_success() {
                (
                    false,
                    format!(
                        "Endpoint /models returned unexpected HTTP status ({})",
                        code
                    ),
                )
            } else {
                (false, format!("Endpoint returned error ({})", code))
            }
        }
        Err(e) => (false, format!("Endpoint unreachable: {}", e)),
    }
}

/// How long a tool-confirmation prompt waits in a non-REPL run (`-p`, `run`,
/// `improve`, `batch`) before failing closed. Long enough for someone
/// watching to read the reason and answer; short enough that an unattended
/// run does not stall (UX field test: a `-y` run waited ~14 minutes on an
/// unexplained prompt until it was killed).
pub(crate) const ONE_SHOT_CONFIRM_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(120);

/// Run a single multi-agent fan-out over `task` and return — the headless
/// one-shot form of `multi-chat` (P1-4).
///
/// Reached via a positional task (`selfware multi-chat "task"`) or `-p`
/// combined with the subcommand (`selfware -p "task" multi-chat`). In
/// coordinator mode the swarm assignment gates execution exactly as in the
/// interactive swarm loop: a task the coordinator cannot assign to the full
/// role fleet makes no LLM calls and is reported as an error.
///
/// Output follows the global `--output-format`: `json`/`stream-json` emit a
/// machine-readable array of per-agent results (including provider-reported
/// usage); `text` prints the per-agent summary and the aggregated result.
///
/// Exit semantics: `Ok(())` when every agent succeeded; an error (process
/// exit 1) when any agent failed.
async fn run_multi_chat_one_shot(
    config: &Config,
    ctx: &WorkshopContext,
    concurrency: usize,
    coordinator: bool,
    task: &str,
    output_format: HeadlessOutputFormat,
    quiet: bool,
) -> Result<()> {
    let is_json = output_format == HeadlessOutputFormat::Json;
    let is_stream_json = output_format == HeadlessOutputFormat::StreamJson;
    let is_structured = is_json || is_stream_json;

    // In JSON/stream-JSON modes, suppress all human-oriented stdout so only
    // machine-readable JSON is emitted.
    if is_structured {
        output::set_json_mode(true);
    }

    if !quiet && !is_structured {
        println!("{}", render_workshop_header(ctx));
        println!(
            "\n{} {} with {} concurrent streams{}\n",
            Glyphs::gear(),
            "Multi-Agent One-Shot".workshop_title(),
            concurrency.to_string().emphasis(),
            if coordinator {
                " (coordinator mode)"
            } else {
                ""
            }
        );
        println!(
            "{} each agent runs a single completion with no tools — answers come from model \
             priors, not from this repository, and cannot cite files.",
            "note:".dimmed()
        );
    }

    let agent_config = multiagent::MultiAgentConfig::default().with_concurrency(concurrency);

    let start = std::time::Instant::now();
    let results = if coordinator {
        run_coordinated_fan_out(config, agent_config, task, quiet || is_structured).await?
    } else if quiet || is_structured {
        multiagent::run_multiagent_task(config, task, concurrency).await?
    } else {
        // Human text output: each agent's reply as `[tag] …` lines, never
        // interleaved mid-line with another agent's.
        let mut chat = multiagent::MultiAgentChat::new(config, agent_config)?;
        chat.run_task_tagged(task, "Summary:").await?
    };

    if is_structured {
        let json = serde_json::Value::Array(
            results
                .iter()
                .map(multi_agent_result_json)
                .collect::<Vec<_>>(),
        );
        // stream-json is line-delimited: the whole array goes on one line.
        if is_stream_json {
            println!("{}", serde_json::to_string(&json)?);
        } else {
            println!("{}", serde_json::to_string_pretty(&json)?);
        }
    } else if !quiet {
        multiagent::print_agent_summary(&results);

        println!(
            "\n{} Total time: {:.2}s",
            "⏱".bright_yellow(),
            start.elapsed().as_secs_f64()
        );
    }

    let failed = results.iter().filter(|r| !r.success).count();
    if failed > 0 {
        if is_structured {
            crate::mark_failure_reported();
        }
        anyhow::bail!(
            "multi-chat one-shot: {failed}/{} agents failed",
            results.len()
        );
    }
    Ok(())
}

/// Coordinator-mode fan-out for the one-shot path: the swarm assignment
/// gates execution, mirroring `MultiAgentChat::interactive_swarm`. The task
/// runs only when the coordinator assigns the full role fleet; otherwise no
/// LLM calls are made and this returns an error. Kept in the CLI layer
/// because the interactive helper is private to the orchestration module.
async fn run_coordinated_fan_out(
    config: &Config,
    agent_config: multiagent::MultiAgentConfig,
    task: &str,
    quiet: bool,
) -> Result<Vec<multiagent::AgentResult>> {
    use crate::swarm::{Agent as SwarmAgent, Swarm, SwarmTask, TaskStatus};

    let role_count = agent_config.roles.len();

    // Build the swarm 1:1 from the configured roles so the coordinator's
    // assignment is authoritative: a full assignment is exactly the set of
    // agents `run_task` will execute.
    let mut swarm = Swarm::new();
    let mut swarm_agent_ids = Vec::with_capacity(role_count);
    for (i, role) in agent_config.roles.iter().enumerate() {
        let id = swarm.add_agent(SwarmAgent::new(
            format!("Agent-{}-{}", i, role.name()),
            *role,
        ));
        swarm_agent_ids.push(id);
    }

    let mut swarm_task = SwarmTask::new(task);
    for role in &agent_config.roles {
        swarm_task = swarm_task.with_role(*role);
    }
    swarm.queue_task(swarm_task)?;
    let task_id = swarm
        .next_task()
        .ok_or_else(|| anyhow::anyhow!("coordinator: no task available from swarm queue"))?;

    // The coordinator's assignment GATES execution: running (and billing) a
    // different set of agents than the coordinator assigned is not allowed.
    let assigned = swarm.assign_task(&task_id);
    if assigned.len() < role_count {
        swarm.fail_task(&task_id);
        anyhow::bail!(
            "coordinator assigned only {}/{} role agents — task not run (no LLM calls made)",
            assigned.len(),
            role_count
        );
    }
    if !quiet {
        println!(
            "  {} Swarm coordinator assigned {} agents to task",
            "📋".bright_blue(),
            assigned.len()
        );
    }

    let mut multi_agent = multiagent::MultiAgentChat::new(config, agent_config)?;
    let results = if quiet {
        multi_agent.run_task(task).await?
    } else {
        multi_agent.run_task_tagged(task, "Summary:").await?
    };

    // Feed results back to the swarm with the ACTUAL per-agent success flag
    // so trust scores and failure counters reflect reality (`complete_task`
    // also returns each agent to Idle).
    for result in &results {
        if let Some(agent_id) = swarm_agent_ids.get(result.agent_id) {
            swarm.complete_task(&task_id, agent_id, result.content.clone(), result.success);
        }
    }
    // Settle the task: an assigned agent that never reported a result must
    // not leave the SwarmTask stuck InProgress forever. Tasks already settled
    // by `complete_task` (Completed, Partial, or Failed) keep their outcome.
    let task_unsettled = swarm
        .get_task(&task_id)
        .map(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::InProgress))
        .unwrap_or(false);
    if task_unsettled {
        swarm.fail_task(&task_id);
    }

    Ok(results)
}

/// Serialize one agent result for the one-shot JSON output.
fn multi_agent_result_json(result: &multiagent::AgentResult) -> serde_json::Value {
    serde_json::json!({
        "agent_id": result.agent_id,
        "agent_name": result.agent_name,
        "role": result.role.name(),
        "success": result.success,
        "duration_secs": result.duration.as_secs_f64(),
        "content": result.content,
        "error": result.error,
        "usage": result.usage,
        // Stated explicitly so a consumer cannot mistake a persona completion
        // for an evidence-backed finding. The fan-out has no tools, so
        // `content` is never grounded in a repository, and a downstream
        // orchestrator must not treat it as findings.
        "tools_available": false,
        "grounded": false,
    })
}

#[allow(clippy::too_many_arguments)]
async fn handle_command(
    command: Commands,
    quiet: bool,
    coordinator: bool,
    config: Config,
    ctx: &WorkshopContext,
    exec_mode: ExecutionMode,
    resume_session: Option<String>,
    output_format: HeadlessOutputFormat,
    config_path: Option<String>,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    handle_command_boxed(
        command,
        quiet,
        coordinator,
        config,
        ctx,
        exec_mode,
        resume_session,
        output_format,
        config_path,
        json_stdout_emitted,
    )
    .await
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn handle_command_boxed<'a>(
    command: Commands,
    quiet: bool,
    coordinator: bool,
    config: Config,
    ctx: &'a WorkshopContext,
    exec_mode: ExecutionMode,
    resume_session: Option<String>,
    output_format: HeadlessOutputFormat,
    config_path: Option<String>,
    json_stdout_emitted: &'a mut bool,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>> {
    if matches!(command, Commands::LlmDoctor) {
        return Box::pin(handle_llm_doctor_command(
            config,
            output_format,
            json_stdout_emitted,
        ));
    }
    Box::pin(handle_command_inner(
        command,
        quiet,
        coordinator,
        config,
        ctx,
        exec_mode,
        resume_session,
        output_format,
        config_path,
        json_stdout_emitted,
    ))
}

/// Start an on-demand managed local pure-Rust boot server for diagnostic commands
/// (`selfware llm-doctor`, `selfware doctor`) ONLY when `config.endpoint` is a
/// managed boot endpoint (`127.0.0.1:8787..=8797`), no server is already healthy
/// for `config.model`, and `config.model` already has SHA-256-verified GGUF weights
/// cached on disk (strictly zero network downloads).
async fn maybe_autostart_cached_boot_server_for_diagnostics(config: &mut Config) -> bool {
    if !crate::boot::model::is_boot_server_endpoint(&config.endpoint) {
        return false;
    }
    if let Some(running_port) =
        crate::boot::model::find_healthy_boot_server_port(Some(&config.model)).await
    {
        config.endpoint = format!("http://127.0.0.1:{running_port}/v1");
        config.sync_default_model_profile();
        return false;
    }
    if !crate::boot::model::has_verified_cached_boot_model(
        &config.model,
        &crate::boot::model::boot_dir(),
    ) {
        return false;
    }
    let had_active = crate::boot::model::active_boot_server_kind().is_some();
    let user_explicit_ctx = crate::config::unpack::provenance_is_user_set(config, "context_length");
    if let Ok(base_url) =
        crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
            Some(&config.model),
            Some(config.context_length),
            user_explicit_ctx,
        )
        .await
    {
        if crate::boot::model::active_boot_server_kind()
            != Some(crate::engine::EngineKind::StubHarness)
        {
            config.endpoint = base_url;
            if !user_explicit_ctx {
                if let Some(actual_ctx) = crate::boot::model::active_native_boot_server_context() {
                    config.context_length = actual_ctx;
                }
            }
            config.sync_default_model_profile();
            return !had_active;
        }
    }
    false
}

#[inline(never)]
async fn handle_llm_doctor_command(
    mut config: Config,
    output_format: HeadlessOutputFormat,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    // No workshop banner: a diagnostic report, not a session.
    if is_structured_format(output_format) {
        output::set_json_mode(true);
        let cfg_checks = crate::doctor::config_checks(&config);
        let cfg_ok = cfg_checks
            .iter()
            .all(|c| c.status != crate::doctor::CheckStatus::Missing);
        if let Err(off_err) =
            crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
                &config.endpoint,
                config.agent.offline_mode,
            )
        {
            let payload = serde_json::json!({
                "ok": false,
                "healthy": false,
                "status": "offline_egress_blocked",
                "endpoint": crate::config::redact_endpoint(&config.endpoint),
                "model": config.model,
                "error": crate::observability::telemetry::redact_secrets(&off_err.to_string()),
                "config_checks": cfg_checks,
            });
            write_headless_stdout_line(&format_cli_json_payload(
                &payload,
                matches!(output_format, HeadlessOutputFormat::StreamJson),
            )?)?;
            *json_stdout_emitted = true;
            crate::mark_failure_reported();
            return Err(off_err);
        }
        let llm_offline =
            config.agent.offline_mode || crate::boot::offline_fallback::is_process_offline_mode();
        if requires_explicit_unattended_provider_decision(&config, llm_offline) {
            let payload = serde_json::json!({
                "ok": false,
                "healthy": false,
                "status": "unconfigured",
                "endpoint": crate::config::redact_endpoint(&config.endpoint),
                "model": config.model,
                "coding_ready": false,
                "readiness_level": crate::boot::ReadinessEvidenceLevel::Unconfigured,
                "config_checks": cfg_checks,
                "detail": "No config file or explicit `--endpoint` configured; skipped contacting compiled hosted default.",
                "remediation": "Run `selfware guide --use lfm3 --yes` or `selfware boot` to configure an explicit local or hosted provider.",
            });
            write_headless_stdout_line(&format_cli_json_payload(
                &payload,
                matches!(output_format, HeadlessOutputFormat::StreamJson),
            )?)?;
            *json_stdout_emitted = true;
            crate::mark_failure_reported();
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured
                    .as_str()
                    .to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: "llm-doctor: no explicit LLM provider configured (run `selfware guide --use lfm3 --yes` or `selfware boot`)"
                    .to_string(),
            }));
        }
        let started_diag_boot =
            maybe_autostart_cached_boot_server_for_diagnostics(&mut config).await;
        let (probe_healthy, probe_status, diag, llm_rep) = Box::pin(probe_llm_doctor_json_verdict(
            &config,
            std::time::Duration::from_secs(20),
        ))
        .await;
        if started_diag_boot {
            crate::boot::model::shutdown_all_boot_servers_async().await;
        }
        let healthy = cfg_ok && probe_healthy;
        let status = if healthy {
            "healthy"
        } else if !cfg_ok {
            "failed"
        } else {
            probe_status
        };
        let readiness_level = llm_rep
            .as_ref()
            .map(|r| r.readiness_level)
            .unwrap_or(crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified);
        let coding_ready = cfg_ok && llm_rep.as_ref().is_some_and(|r| r.coding_ready);
        let payload = serde_json::json!({
            "ok": healthy,
            "healthy": healthy,
            "status": status,
            "endpoint": diag.endpoint,
            "model": config.model,
            "coding_ready": coding_ready,
            "readiness_level": readiness_level,
            "config_checks": cfg_checks,
            "endpoint_diagnostic": diag,
            "report": llm_rep,
        });
        write_headless_stdout_line(&format_cli_json_payload(
            &payload,
            matches!(output_format, HeadlessOutputFormat::StreamJson),
        )?)?;
        *json_stdout_emitted = true;
        if !healthy {
            crate::mark_failure_reported();
            let failed_cfg_details: Vec<String> = cfg_checks
                .iter()
                .filter(|c| c.status == crate::doctor::CheckStatus::Missing)
                .map(|c| format!("{}: {}", c.name, c.message))
                .collect();
            let (err_readiness_level, live_endpoint_failure, detail) = if !cfg_ok {
                (
                    crate::boot::ReadinessEvidenceLevel::Unconfigured
                        .as_str()
                        .to_string(),
                    false,
                    failed_cfg_details.join("; "),
                )
            } else {
                let live_detail = llm_rep
                    .as_ref()
                    .and_then(|r| {
                        r.connection_test
                            .as_ref()
                            .filter(|c| c.status == crate::llm_doctor::CheckOutcome::Fail)
                            .map(|c| c.detail.clone())
                            .or_else(|| {
                                r.model_available
                                    .as_ref()
                                    .filter(|c| c.status == crate::llm_doctor::CheckOutcome::Fail)
                                    .map(|c| c.detail.clone())
                            })
                            .or_else(|| {
                                r.capabilities
                                    .iter()
                                    .find(|c| c.status == crate::llm_doctor::CheckOutcome::Fail)
                                    .map(|c| format!("{}: {}", c.name, c.detail))
                            })
                            .or_else(|| {
                                (!r.coding_ready).then(|| {
                                    format!(
                                        "stopped at `{}` (coding_ready=false)",
                                        r.readiness_level.as_str()
                                    )
                                })
                            })
                    })
                    .unwrap_or_else(|| diag.detail.clone());
                (
                    readiness_level.as_str().to_string(),
                    !probe_healthy,
                    live_detail,
                )
            };
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level: err_readiness_level.clone(),
                shadowed: false,
                live_endpoint_failure,
                detail: format!(
                    "llm-doctor failed (status={status}, readiness={err_readiness_level}): {detail}"
                ),
            }));
        }
    } else {
        let report_only = is_doctor_report_only_requested();
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            &config.endpoint,
            config.agent.offline_mode,
        )?;
        let llm_offline =
            config.agent.offline_mode || crate::boot::offline_fallback::is_process_offline_mode();
        if requires_explicit_unattended_provider_decision(&config, llm_offline) {
            println!(
                "  LLM Endpoint: unconfigured (skipped contacting compiled hosted default `{}` without explicit provider configuration).",
                crate::config::redact_endpoint(&config.endpoint)
            );
            println!(
                "  Next step: run `selfware guide --use lfm3 --yes` or `selfware boot` to configure a local or hosted backend."
            );
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured
                    .as_str()
                    .to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: "llm-doctor: no explicit LLM provider configured (run `selfware guide --use lfm3 --yes` or `selfware boot`)"
                    .to_string(),
            }));
        }
        let failed_cfg_details: Vec<String> = crate::doctor::config_checks(&config)
            .into_iter()
            .filter(|c| c.status == crate::doctor::CheckStatus::Missing)
            .map(|c| format!("{}: {}", c.name, c.message))
            .collect();
        let started_diag_boot =
            maybe_autostart_cached_boot_server_for_diagnostics(&mut config).await;
        let doctor_res = Box::pin(crate::llm_doctor::run_llm_doctor_with_options(
            &config,
            report_only,
        ))
        .await;
        if started_diag_boot {
            crate::boot::model::shutdown_all_boot_servers_async().await;
        }
        if let Err(err) = doctor_res {
            if !failed_cfg_details.is_empty() {
                return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                    readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured
                        .as_str()
                        .to_string(),
                    shadowed: false,
                    live_endpoint_failure: false,
                    detail: format!(
                        "llm-doctor failed (status=failed, readiness=unconfigured): {}",
                        failed_cfg_details.join("; ")
                    ),
                }));
            }
            return Err(err);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_command_inner(
    command: Commands,
    quiet: bool,
    coordinator: bool,
    config: Config,
    ctx: &WorkshopContext,
    exec_mode: ExecutionMode,
    resume_session: Option<String>,
    output_format: HeadlessOutputFormat,
    config_path: Option<String>,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    match command {
        Commands::Chat => {
            crate::safety::killswitch::check_killswitch(None)?;
            let is_interactive_chat = !config.yolo.unattended
                && std::io::IsTerminal::is_terminal(&std::io::stdin())
                && std::io::IsTerminal::is_terminal(&std::io::stdout());
            if !is_interactive_chat {
                enforce_unattended_provider_decision(
                    &config,
                    crate::boot::offline_fallback::is_offline_forced(&config),
                )?;
            }
            let mut config = config;
            ensure_interactive_execution_mode_honors_contract(&mut config);
            let offline_preflight_err = if crate::boot::offline_fallback::is_offline_forced(&config)
            {
                None
            } else {
                crate::llm_doctor::preflight_endpoint(&config).await.err()
            };
            let should_activate_initial_offline = offline_preflight_err.as_ref().is_some_and(|e| {
                crate::boot::offline_fallback::is_explicit_offline_fallback_allowed_for_endpoint(
                    &config,
                ) && crate::boot::offline_fallback::is_offline_connectivity_error(&format!("{e:#}"))
            });
            // The REPL prints the one (compact) welcome itself; the workshop
            // banner + greeting here made two greetings back to back.
            let mut agent = Agent::new(config).await?;
            if should_activate_initial_offline {
                match agent
                    .activate_offline_fallback_live_with_reason(
                        None,
                        false,
                        "initial_startup_primary_unreachable",
                        None,
                    )
                    .await
                {
                    Ok(banner) => {
                        if !quiet {
                            if crate::ui::style::is_ascii_mode() {
                                eprintln!(
                                    "{}",
                                    crate::ui::style::ascii_sanitize_ui_chrome(&banner)
                                );
                            } else {
                                eprintln!("{banner}");
                            }
                        }
                    }
                    Err(fb_err) => {
                        if !quiet {
                            let raw = format!(
                                "⚠️ Initial offline neural fallback unavailable: {fb_err:#}"
                            );
                            if crate::ui::style::is_ascii_mode() {
                                eprintln!("{}", crate::ui::style::ascii_sanitize_ui_chrome(&raw));
                            } else {
                                eprintln!("{raw}");
                            }
                        }
                    }
                }
            } else if let Some(preflight_err) = offline_preflight_err {
                if !quiet {
                    let raw = format!(
                        "⚠️ Offline endpoint ({preflight_err}). Run `selfware guide --use lfm3 --yes` or `selfware boot --auto` to provision a local inference model, or type `/endpoint recover` inside chat."
                    );
                    if crate::ui::style::is_ascii_mode() {
                        eprintln!("{}", crate::ui::style::ascii_sanitize_ui_chrome(&raw));
                    } else {
                        eprintln!("{raw}");
                    }
                }
            }
            // Resume named session if --resume-session was provided
            if let Some(ref session_name) = resume_session {
                resume_named_session_or_bail(
                    || agent.resume_named_session(session_name),
                    session_name,
                    !quiet,
                )?;
            }
            agent.interactive().await?;
        }

        Commands::MultiChat { task, concurrency } => {
            let offline_now = crate::boot::offline_fallback::is_offline_forced(&config);
            // Headless one-shot: a positional task runs a single fan-out and
            // exits instead of entering the interactive REPL (P1-4).
            // (`-p <task> multi-chat` is routed to the same function from the
            // headless entry path.)
            if let Some(task) = task {
                enforce_unattended_provider_decision(&config, offline_now)?;
                return run_multi_chat_one_shot(
                    &config,
                    ctx,
                    concurrency,
                    coordinator,
                    &task,
                    output_format,
                    quiet,
                )
                .await;
            }
            if config.yolo.unattended
                || !std::io::IsTerminal::is_terminal(&std::io::stdin())
                || !std::io::IsTerminal::is_terminal(&std::io::stdout())
            {
                enforce_unattended_provider_decision(&config, offline_now)?;
            }

            // The --coordinator flag selects the swarm coordinator path.
            // When set, each task is queued in a Swarm mirroring the fleet
            // and the coordinator's role/trust assignment gates execution.
            let use_coordinator = coordinator;
            if !quiet {
                println!("{}", render_workshop_header(ctx));
                if use_coordinator {
                    println!(
                        "\n{} {} with {} concurrent streams — {}",
                        Glyphs::gear(),
                        "Multi-Agent Workshop".workshop_title(),
                        concurrency.to_string().emphasis(),
                        "Coordinator (Swarm) Mode".bright_cyan()
                    );
                } else {
                    println!(
                        "\n{} {} with {} concurrent streams\n",
                        Glyphs::gear(),
                        "Multi-Agent Workshop".workshop_title(),
                        concurrency.to_string().emphasis()
                    );
                }
            }

            let agent_config =
                multiagent::MultiAgentConfig::default().with_concurrency(concurrency);
            let mut multi_agent = multiagent::MultiAgentChat::new(&config, agent_config)?;
            if use_coordinator {
                multi_agent.interactive_swarm().await?;
            } else {
                multi_agent.interactive().await?;
            }
        }

        Commands::Orchestrate(OrchestrateArgs {
            task,
            roles,
            concurrency,
            max_depth,
            timeout,
        }) => {
            crate::safety::killswitch::check_killswitch(None)?;
            let offline_now = crate::boot::offline_fallback::is_offline_forced(&config);
            let opts = orchestrate_cmd::OrchestrateOptions {
                roles,
                concurrency,
                max_depth,
                timeout_secs: timeout,
            };
            if let Some(task) = task {
                enforce_unattended_provider_decision(&config, offline_now)?;
                orchestrate_cmd::run_orchestrate_one_shot(
                    config,
                    ctx,
                    &task,
                    opts,
                    output_format,
                    quiet,
                )
                .await?;
            } else {
                if config.yolo.unattended
                    || !std::io::IsTerminal::is_terminal(&std::io::stdin())
                    || !std::io::IsTerminal::is_terminal(&std::io::stdout())
                {
                    enforce_unattended_provider_decision(&config, offline_now)?;
                }
                orchestrate_cmd::run_orchestrate_repl(config, ctx, opts, quiet).await?;
            }
        }

        Commands::ArtifactHarness(ArtifactHarnessArgs {
            task,
            path,
            rounds,
            max_artifacts,
            allow_remote_source_egress,
        }) => {
            enforce_unattended_provider_decision(
                &config,
                crate::boot::offline_fallback::is_offline_forced(&config),
            )?;
            let report = crate::orchestration::primitives::run_artifact_harness(
                &config,
                &task,
                Path::new(&path),
                rounds,
                max_artifacts,
                allow_remote_source_egress,
            )
            .await?;
            match output_format {
                HeadlessOutputFormat::Text => {
                    let rendered = report.render_text(quiet);
                    if !rendered.is_empty() {
                        println!("{rendered}");
                    }
                }
                HeadlessOutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                }
                HeadlessOutputFormat::StreamJson => {
                    println!("{}", serde_json::to_string(&report)?);
                }
            }
            if !report.analysis_succeeded() {
                if matches!(
                    output_format,
                    HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
                ) {
                    crate::mark_failure_reported();
                }
                anyhow::bail!(
                    "artifact harness did not complete every planned analysis call ({:?})",
                    report.status
                );
            }
        }

        Commands::Run {
            task,
            skill,
            preset,
            fork_of,
        } => {
            crate::safety::killswitch::check_killswitch(None)?;
            // `--fork-of`: resolve the finished task first, before any setup.
            let fork_parent = match fork_of.as_deref() {
                Some(query) => {
                    let log = crate::lifecycle::EventLog::default_location();
                    let (records, _, read_errors) = log.read_all_detailed();
                    if !read_errors.is_empty() {
                        anyhow::bail!(
                            "--fork-of: failed to read lifecycle event log: {}",
                            read_errors.join("; ")
                        );
                    }
                    Some(
                        task_cmd::fork_parent(&records, &log, query)
                            .map_err(|m| anyhow::anyhow!("--fork-of: {m}"))?,
                    )
                }
                None => None,
            };
            // Resolve the task: --preset <id> renders the preset's task +
            // invariants; otherwise the positional task is required (clap
            // enforces this via required_unless_present).
            let task = resolve_preset_task(preset, task)?;
            let is_json = output_format == HeadlessOutputFormat::Json;
            let is_stream_json = output_format == HeadlessOutputFormat::StreamJson;
            let is_structured = is_json || is_stream_json;

            // In JSON/stream-JSON modes, suppress all human-oriented stdout so
            // only valid machine-readable JSON is emitted.
            if is_structured {
                output::set_json_mode(true);
            }

            enforce_unattended_provider_decision_with_session_result(
                &config,
                crate::boot::offline_fallback::is_offline_forced(&config),
                output_format,
                json_stdout_emitted,
            )?;

            // Headless Normal mode: read-only tools run; the first call that
            // needs confirmation stops the run (see the -p entry path).
            {
                use std::io::IsTerminal;
                if let Some(notice) =
                    headless::headless_normal_mode_notice(exec_mode, std::io::stdin().is_terminal())
                {
                    if !quiet {
                        eprintln!("{notice}");
                    }
                }
            }

            if !quiet && !is_structured {
                write_headless_stdout_line(&render_workshop_header(ctx))?;
                write_headless_stdout_line(&render_task_start(&task))?;
            }

            // Wrap the task with the requested skill's instructions, if any.
            let task = match skill.as_deref() {
                Some(name) => {
                    let registry = crate::skills::SkillRegistry::discover();
                    if let Some(wrapped) = registry.wrap_task_with_skill(&task, name) {
                        wrapped
                    } else if let Some(refused) = registry.refused().iter().find(|r| r.name == name)
                    {
                        let rel = std::env::current_dir()
                            .ok()
                            .and_then(|cwd| {
                                refused
                                    .path
                                    .strip_prefix(&cwd)
                                    .ok()
                                    .map(|p| p.to_path_buf())
                            })
                            .unwrap_or_else(|| refused.path.clone());
                        anyhow::bail!(
                            "skill '{name}' was refused from {}: {}\n\
                             To admit into project: selfware skill admit {}\n\
                             To treat as user tool: mv {} ~/.selfware/skills/",
                            rel.display(),
                            refused.reason,
                            rel.display(),
                            rel.display()
                        );
                    } else {
                        anyhow::bail!(
                            "unknown skill '{name}' (looked in ~/.selfware/skills, ~/.selfware/commands, ./.selfware/skills, and ./.selfware/commands)"
                        );
                    }
                }
                None => task,
            };

            let mut config = config;
            let activate_initial_offline_fallback =
                preflight_or_rescue_llm_endpoint_with_fallback_intent(&mut config, quiet).await?;
            let start = std::time::Instant::now();
            let mut agent = Agent::new(config)
                .await?
                .with_confirmation_timeout(ONE_SHOT_CONFIRM_TIMEOUT);
            if activate_initial_offline_fallback {
                let banner = agent
                    .activate_offline_fallback_live_with_reason(
                        None,
                        false,
                        "initial_startup_primary_unreachable",
                        Some(&task),
                    )
                    .await?;
                if !quiet {
                    eprintln!("{banner}");
                }
            }
            // Resume named session if --resume-session was provided
            if let Some(ref session_name) = resume_session {
                resume_named_session_or_bail(
                    || agent.resume_named_session(session_name),
                    session_name,
                    !quiet && !is_structured,
                )?;
            }
            let mut emitters: Vec<std::sync::Arc<dyn crate::agent::progress::ProgressEmitter>> =
                Vec::new();
            let jsonl =
                is_stream_json.then(|| std::sync::Arc::new(headless::JsonlProgressEmitter::new()));
            if let Some(jsonl) = &jsonl {
                emitters.push(jsonl.clone());
            } else if !quiet && !is_structured && crate::output::is_verbose() {
                // Structured event lines are `--verbose` diagnostics (see
                // `resume_progress_emitter`); the run summary and failure
                // banner explain a failed run by default.
                emitters.push(std::sync::Arc::new(
                    crate::agent::progress::StderrProgressEmitter::new(),
                ));
            }
            #[cfg(feature = "bench-harness")]
            {
                if let Ok(result_dir) = std::env::var("SELFWARE_RESULT_DIR") {
                    let trace_path = std::path::PathBuf::from(result_dir).join("trace.jsonl");
                    if let Ok(emitter) =
                        crate::bench_harness::swebench_pro::trace::TraceProgressEmitter::new(
                            &trace_path,
                        )
                    {
                        emitters.push(std::sync::Arc::new(emitter));
                    }
                }
            }
            if !emitters.is_empty() {
                agent = agent.with_progress_emitter(std::sync::Arc::new(
                    crate::agent::progress::MultiProgressEmitter::new(emitters),
                ));
            }
            // Capture the agent's final answer for the structured result (see
            // the `-p` headless path for why this uses the event channel).
            let answer_capture = headless::AnswerCapture::new();
            agent =
                agent.with_event_emitter(answer_event_emitter(&answer_capture, jsonl.as_deref()));
            let baseline = patch_baseline_for(output_format);
            if let Some(parent) = fork_parent {
                agent.set_fork_parent(parent);
            }
            let run_result = agent.run_task(&task).await;
            let duration_ms = start.elapsed().as_millis() as u64;
            if let Some(jsonl) = &jsonl {
                jsonl.flush_text();
            }

            let mut stdout_write_err: Option<anyhow::Error> =
                jsonl.as_ref().and_then(|j| j.take_io_error().err());
            if !quiet && !is_structured {
                if let Err(err) =
                    write_headless_stdout_line(&crate::output::hyperlink::linkify_for_terminal(
                        &render_text_run_summary_for_agent(
                            &agent,
                            &agent.run_summary(),
                            &run_result,
                        ),
                    ))
                {
                    stdout_write_err = Some(err);
                }
                if stdout_write_err.is_none() {
                    if let Some(partial) = agent.partial_progress(&run_result) {
                        if let Err(err) = write_headless_stdout_line(&partial.render()) {
                            stdout_write_err = Some(err);
                        }
                    }
                }
            }

            if is_structured {
                match emit_structured_result(
                    &agent,
                    &run_result,
                    duration_ms,
                    answer_capture.take(),
                    &baseline,
                ) {
                    Ok(_) => {
                        *json_stdout_emitted = true;
                    }
                    Err(err) => {
                        stdout_write_err = Some(err);
                    }
                }
            } else if !quiet
                && stdout_write_err.is_none()
                && run_result.is_ok()
                && earns_task_complete_banner(&agent)
                && agent
                    .grounding_status()
                    .is_none_or(|g| g.warning_note().is_none())
            {
                if let Err(err) = write_headless_stdout_line(&render_task_complete(start.elapsed()))
                {
                    stdout_write_err = Some(err);
                }
            }
            if let Err(e) = &run_result {
                if !quiet && !is_structured {
                    report_text_run_error(&agent, e);
                }
            }
            if let Some(write_err) = stdout_write_err {
                if run_result.is_ok() || crate::errors::is_broken_output_pipe_error(&write_err) {
                    return Err(write_err);
                }
            }
            run_result?;
        }

        Commands::Analyze { path } => {
            let is_structured =
                is_structured_format(output_format) || crate::output::is_json_mode();
            if is_structured {
                output::set_json_mode(true);
            }
            enforce_unattended_provider_decision_with_session_result(
                &config,
                crate::boot::offline_fallback::is_offline_forced(&config),
                output_format,
                json_stdout_emitted,
            )?;
            if !quiet && !is_structured {
                println!("{}", render_header(ctx));
                println!(
                    "{} {} your garden at {}...\n",
                    Glyphs::magnifier(),
                    "Surveying".craftsman_voice(),
                    path.as_str().path_local()
                );
            }

            preflight_llm_endpoint(&config).await?;
            let mut agent = Agent::new(config).await?;
            let start = std::time::Instant::now();
            let baseline = patch_baseline_for(output_format);
            let answer_capture = headless::AnswerCapture::new();
            let jsonl = matches!(output_format, HeadlessOutputFormat::StreamJson)
                .then(|| std::sync::Arc::new(headless::JsonlProgressEmitter::new()));
            if let Some(ref j) = jsonl {
                agent = agent.with_progress_emitter(std::sync::Arc::clone(j)
                    as std::sync::Arc<dyn crate::agent::progress::ProgressEmitter>);
            }
            if is_structured {
                agent = agent
                    .with_event_emitter(answer_event_emitter(&answer_capture, jsonl.as_deref()));
            }
            let run_result = agent.analyze(&path).await;
            let duration_ms = start.elapsed().as_millis() as u64;
            if let Some(ref j) = jsonl {
                j.flush_text();
            }
            if is_structured {
                emit_structured_result(
                    &agent,
                    &run_result,
                    duration_ms,
                    answer_capture.take(),
                    &baseline,
                )?;
                *json_stdout_emitted = true;
            } else if !quiet {
                println!(
                    "{}",
                    render_text_run_summary_for_agent(&agent, &agent.run_summary(), &run_result)
                );
            }
            run_result?;
        }

        Commands::Review { path, scope, json } => {
            let root = std::path::PathBuf::from(&path);
            let inventory = tokio::task::spawn_blocking(move || {
                crate::analysis::repo_inventory::RepoInventory::scan(&root)
            })
            .await??;
            let scope = crate::analysis::repo_inventory::resolve_review_scope(
                scope.as_deref().unwrap_or_default(),
                &inventory,
            );
            let plan = inventory.review_plan(scope);
            if json || is_structured_format(output_format) || crate::output::is_json_mode() {
                let value = serde_json::json!({
                    "inventory": inventory,
                    "review": plan,
                });
                println!(
                    "{}",
                    format_cli_json_payload(
                        &value,
                        matches!(output_format, HeadlessOutputFormat::StreamJson),
                    )?
                );
            } else {
                println!("{}", inventory.render_text(Some(&plan)));
            }
        }

        Commands::Garden { path } => {
            if !quiet {
                println!("{}", render_workshop_header(ctx));
                println!(
                    "\n{} {} at {}...\n",
                    Glyphs::tree(),
                    "Visualizing your digital garden".craftsman_voice(),
                    path.as_str().path_local()
                );
            }

            // Build garden visualization
            let garden = ui::garden::build_garden_from_path(&path)?;
            println!("{}", garden.render());
        }

        Commands::Graph {
            path,
            focus,
            depth,
            max_nodes,
            format: graph_format,
        } => {
            let is_structured = is_structured_format(output_format);
            if !quiet && !is_structured {
                println!("{}", render_header(ctx));
                println!(
                    "{} {} at {}...\n",
                    Glyphs::tree(),
                    "Tracing the code graph".craftsman_voice(),
                    path.as_str().path_local()
                );
            }

            let mut options = crate::analysis::workspace_graph::WorkspaceGraphOptions::new(&path);
            options.focus = focus.clone();
            options.neighborhood_depth = depth;
            options.max_nodes = max_nodes;

            let graph = crate::analysis::workspace_graph::build_workspace_graph(&options)?;
            let summary = crate::analysis::workspace_graph::summarize_graph(&graph);

            if is_structured {
                let export = crate::evolve::graph::export_workspace_codegraph_json(
                    std::path::Path::new(&path),
                    &graph,
                    &summary,
                    focus.as_deref(),
                )?;
                println!(
                    "{}",
                    format_cli_json_payload(
                        &export,
                        matches!(output_format, HeadlessOutputFormat::StreamJson),
                    )?
                );
            } else {
                let rendered = if matches!(graph_format, GraphFormat::Json) {
                    let export = crate::evolve::graph::export_workspace_codegraph_json(
                        std::path::Path::new(&path),
                        &graph,
                        &summary,
                        focus.as_deref(),
                    )?;
                    serde_json::to_string_pretty(&export)?
                } else {
                    crate::analysis::code_graph::GraphRenderer::new()
                        .with_direction("LR")
                        .cluster()
                        .render(&graph, graph_format_to_output_format(graph_format))
                };

                println!(
                    "{}",
                    render_graph_output(
                        &graph.name,
                        focus.as_deref(),
                        &summary,
                        graph_format,
                        &rendered
                    )
                );
            }
        }

        #[cfg(feature = "tui")]
        Commands::Demo { scenario, fast } => {
            if !quiet {
                println!("{}", render_workshop_header(ctx));
            }
            run_demo_scenario(scenario, fast, quiet)?;
        }

        #[cfg(feature = "tui")]
        Commands::Dashboard => {
            if config.yolo.unattended
                || !std::io::IsTerminal::is_terminal(&std::io::stdin())
                || !std::io::IsTerminal::is_terminal(&std::io::stdout())
            {
                enforce_unattended_provider_decision(
                    &config,
                    crate::boot::offline_fallback::is_offline_forced(&config),
                )?;
            }
            // Dashboard launches the same live agent-driven TUI as the
            // default no-subcommand path — no canned agent-less loop.
            return run_live_agent_tui(config).await;
        }

        Commands::Resume { task_id } => {
            // Machine-readable formats: stdout carries ONLY JSON.
            let is_structured = is_structured_format(output_format);
            if is_structured {
                output::set_json_mode(true);
            }
            enforce_unattended_provider_decision_with_session_result(
                &config,
                crate::boot::offline_fallback::is_offline_forced(&config),
                output_format,
                json_stdout_emitted,
            )?;
            if !quiet && !is_structured {
                println!("{}", render_header(ctx));
                println!(
                    "{} {} journal entry {}...",
                    Glyphs::bookmark(),
                    "Opening".craftsman_voice(),
                    task_id.as_str().emphasis()
                );
            }

            let agent = Agent::resume(config, &task_id).await?;
            if let Some(checkpoint) = &agent.current_checkpoint {
                let task = match checkpoint.edited_description() {
                    Some(edited) => format!(
                        "{} (edited mid-run; started as: {})",
                        checkpoint.task_description, edited.original
                    ),
                    None => checkpoint.task_description.clone(),
                };
                if !quiet && !is_structured {
                    println!(
                        "{} Continuing: {}\n",
                        Glyphs::sprout(),
                        task.craftsman_voice()
                    );
                }
                run_resumed_agent(agent, quiet, output_format).await?;
            }
        }

        Commands::Journal { command } => match command.unwrap_or(JournalCommands::List) {
            JournalCommands::List => {
                render_journal_list_output(ctx, quiet, output_format)?;
            }
            JournalCommands::Show { task_id } => {
                render_journal_entry_output(ctx, quiet, output_format, &task_id)?;
            }
            JournalCommands::Delete {
                task_id,
                dry_run,
                yes,
                force,
            } => {
                let confirmed = yes
                    || force
                    || matches!(exec_mode, ExecutionMode::Yolo | ExecutionMode::Daemon);
                execute_journal_delete_command(
                    &config,
                    quiet,
                    output_format,
                    &task_id,
                    dry_run,
                    confirmed,
                )?;
            }
        },

        Commands::JournalEntry { task_id } => {
            render_journal_entry_output(ctx, quiet, output_format, &task_id)?;
        }

        Commands::JournalDelete {
            task_id,
            dry_run,
            yes,
            force,
        } => {
            let confirmed =
                yes || force || matches!(exec_mode, ExecutionMode::Yolo | ExecutionMode::Daemon);
            execute_journal_delete_command(
                &config,
                quiet,
                output_format,
                &task_id,
                dry_run,
                confirmed,
            )?;
        }

        Commands::Status => {
            // Inspect journal entries honestly (`CT-8`: never mask load/parse corruption as "0 entries")
            let journal_outcome = Agent::list_tasks();
            let (journal_err, tasks) = match journal_outcome {
                Ok(tasks) => (None, tasks),
                Err(err) => {
                    warn!("Failed to list journal entries for status: {}", err);
                    (
                        Some(crate::observability::telemetry::redact_secrets(
                            &err.to_string(),
                        )),
                        Vec::new(),
                    )
                }
            };
            let (completed, completed_with_caveat, in_progress) = summarize_journal_tasks(&tasks);

            // Fast reachability probe of configured endpoint (2s timeout)
            // to satisfy Rule 3 (never claim Connected without verification).
            let (endpoint_reachable, mut endpoint_status_detail) =
                probe_status_endpoint(&config).await;
            let on_demand_boot_ready = !endpoint_reachable
                && crate::boot::model::is_boot_server_endpoint(&config.endpoint)
                && crate::boot::model::has_verified_cached_boot_model(
                    &config.model,
                    &crate::boot::model::boot_dir(),
                );
            if on_demand_boot_ready {
                endpoint_status_detail =
                    "Idle on-demand (verified GGUF cached; pure-Rust engine starts automatically on chat/run/llm-doctor)"
                        .to_string();
            }
            let redacted_endpoint = crate::config::redact_endpoint(&config.endpoint);
            let precedence = inspect_config_precedence(&config);
            let git_branch = detect_current_git_branch();

            // The global --output-format flag covers this command: both JSON
            // variants emit a single machine-readable object here.
            match output_format {
                HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson => {
                    let journal_json = match journal_err {
                        Some(ref err_msg) => serde_json::json!({
                            "corrupt": true,
                            "error": err_msg,
                            "total": serde_json::Value::Null,
                            "completed": 0,
                            "completed_with_caveat": 0,
                            "in_progress": 0
                        }),
                        None => serde_json::json!({
                            "corrupt": false,
                            "total": tasks.len(),
                            "completed": completed,
                            "completed_with_caveat": completed_with_caveat,
                            "in_progress": in_progress
                        }),
                    };
                    let status = serde_json::json!({
                        "model": ctx.model_name,
                        "endpoint": redacted_endpoint,
                        "context_length": config.context_length,
                        "is_local": ctx.is_local_model,
                        "endpoint_reachable": endpoint_reachable,
                        "on_demand_ready": on_demand_boot_ready,
                        "endpoint_status": endpoint_status_detail,
                        "project_path": ctx.project_path,
                        "git_branch": git_branch,
                        "active_config_path": precedence.active_path,
                        "local_shadows_global": precedence.local_shadows_global,
                        "execution_mode": format!("{:?}", exec_mode),
                        "journal": journal_json
                    });
                    println!(
                        "{}",
                        format_cli_json_payload(
                            &status,
                            matches!(output_format, HeadlessOutputFormat::StreamJson),
                        )?
                    );
                }
                HeadlessOutputFormat::Text => {
                    if !quiet {
                        println!("{}", render_workshop_header(ctx));
                    }
                    println!(
                        "\n{} {}\n",
                        Glyphs::home(),
                        "Workshop Status".workshop_title()
                    );

                    let hosting = if ctx.is_local_model {
                        if endpoint_reachable {
                            format!(
                                "{} Running on your hardware ({} · ctx {})",
                                Glyphs::home(),
                                redacted_endpoint,
                                config.context_length
                            )
                            .garden_healthy()
                        } else if on_demand_boot_ready {
                            format!(
                                "{} Pure-Rust local engine ready on-demand ({} · ctx {} · verified GGUF cached)",
                                Glyphs::home(),
                                redacted_endpoint,
                                config.context_length
                            )
                            .garden_healthy()
                        } else {
                            format!(
                                "{} Local model endpoint issue: {} ({})",
                                Glyphs::wilt(),
                                endpoint_status_detail,
                                redacted_endpoint
                            )
                            .garden_wilting()
                        }
                    } else if endpoint_reachable {
                        format!(
                            "{} Connected to remote model ({} · ctx {})",
                            Glyphs::compass(),
                            redacted_endpoint,
                            config.context_length
                        )
                        .garden_healthy()
                    } else {
                        format!(
                            "{} Remote model endpoint issue: {} ({})",
                            Glyphs::wilt(),
                            endpoint_status_detail,
                            redacted_endpoint
                        )
                        .garden_wilting()
                    };

                    println!(
                        "   {} Model: {}",
                        Glyphs::gear(),
                        ctx.model_name.as_str().emphasis()
                    );
                    println!("   {}", hosting);
                    println!(
                        "   {} Garden: {}{}",
                        Glyphs::sprout(),
                        ctx.project_path.as_str().path_local(),
                        git_branch
                            .as_deref()
                            .map(|b| format!(" (branch: {b})"))
                            .unwrap_or_default()
                            .muted()
                    );
                    if let Some(ref active_cfg) = precedence.active_path {
                        let shadow_suffix = if precedence.local_shadows_global {
                            " (overrides global ~/.config/selfware/config.toml)"
                        } else {
                            ""
                        };
                        println!(
                            "   {} Config: {}{}",
                            Glyphs::bookmark(),
                            active_cfg.as_str().path_local(),
                            shadow_suffix.muted()
                        );
                    }

                    println!(
                        "\n{}",
                        format_status_journal_line(
                            tasks.len(),
                            completed,
                            completed_with_caveat,
                            in_progress,
                            journal_err.as_deref(),
                        )
                    );

                    if !endpoint_reachable && !on_demand_boot_ready {
                        println!(
                            "\n   Next steps: run `selfware boot` (guided setup), `selfware llm-doctor` (diagnose endpoint), `selfware guide --use lfm3 --yes` (local pure-Rust engine), or `selfware config show`."
                        );
                    }

                    println!(
                        "\n   {} This is your software. It runs on your terms.\n",
                        Glyphs::key()
                    );
                }
            }
        }

        #[cfg(feature = "self-improvement")]
        Commands::Improve {
            dry_run,
            continuous,
            max_cycles,
        } => {
            if !dry_run {
                enforce_unattended_provider_decision(
                    &config,
                    crate::boot::offline_fallback::is_offline_forced(&config),
                )?;
            }
            improve_cmd::handle_improve_command(
                config, ctx, quiet, dry_run, continuous, max_cycles,
            )
            .await?;
        }

        #[cfg(feature = "self-improvement")]
        Commands::Evolve(EvolveArgs {
            generations,
            population,
            parallel,
            dry_run,
            workflow,
            arms_file,
            consensus,
            replicates,
            bench_cmd,
            arm_sandbox,
            keep_arms,
        }) => {
            if !dry_run {
                enforce_unattended_provider_decision(
                    &config,
                    crate::boot::offline_fallback::is_offline_forced(&config),
                )?;
            }
            improve_cmd::handle_evolve_command(
                &config,
                ctx,
                quiet,
                improve_cmd::EvolveCommandArgs {
                    generations,
                    population,
                    parallel,
                    dry_run,
                    workflow,
                    arms_file,
                    consensus,
                    replicates,
                    bench_cmd,
                    arm_sandbox,
                    keep_arms,
                },
            )
            .await?;
        }

        Commands::Batch(BatchArgs {
            file,
            workers,
            timeout,
            output,
            aggregate,
        }) => {
            enforce_unattended_provider_decision(
                &config,
                crate::boot::offline_fallback::is_offline_forced(&config),
            )?;
            subcommands::handle_batch_command(
                &config, ctx, quiet, file, workers, timeout, output, aggregate,
            )
            .await?;
        }

        Commands::Workflow { command } => {
            if matches!(command, args::WorkflowCommands::Run { dry_run: false, .. }) {
                enforce_unattended_provider_decision(
                    &config,
                    crate::boot::offline_fallback::is_offline_forced(&config),
                )?;
            }
            workflow_cmd::handle_workflow_command(command, &config, ctx, quiet).await?;
        }

        Commands::State { command } => {
            subcommands::handle_state_command(command).await?;
        }

        Commands::Config { command } => match command {
            ConfigCommands::Show { json } => {
                let want_json = json || is_structured_format(output_format);
                config_show_formatted(
                    &config,
                    want_json,
                    matches!(output_format, HeadlessOutputFormat::StreamJson),
                )?;
                if !want_json && !quiet {
                    let precedence = inspect_config_precedence(&config);
                    println!();
                    println!(
                        "  Precedence: CLI flags > SELFWARE_* env vars > ./selfware.toml > ~/.config/selfware/config.toml > defaults"
                    );
                    if precedence.local_shadows_global {
                        println!(
                            "  Note: Local ./selfware.toml is overriding global {}. Run `selfware config path` for details.",
                            precedence
                                .global_path
                                .as_deref()
                                .unwrap_or("~/.config/selfware/config.toml")
                        );
                    }
                }
            }
            ConfigCommands::Validate { json } => {
                let want_json = json || is_structured_format(output_format);
                config.validate()?;
                let precedence = inspect_config_precedence(&config);
                let is_non_chat = crate::config::unpack::is_non_chat_model_id(&config.model);
                if want_json {
                    println!(
                        "{}",
                        format_cli_json_payload(
                            &serde_json::json!({
                                "ok": true,
                                "valid": true,
                                "active_config_path": precedence.active_path,
                                "local_shadows_global": precedence.local_shadows_global,
                                "non_chat_model_warning": is_non_chat,
                                "model": config.model,
                                "endpoint": crate::config::redact_endpoint(&config.endpoint),
                            }),
                            matches!(output_format, HeadlessOutputFormat::StreamJson),
                        )?
                    );
                } else if !quiet {
                    println!(
                        "Configuration valid ({})",
                        precedence
                            .active_path
                            .as_deref()
                            .unwrap_or("built-in defaults")
                    );
                    if precedence.local_shadows_global {
                        println!(
                            "  Note: Local ./selfware.toml overrides global {}.",
                            precedence
                                .global_path
                                .as_deref()
                                .unwrap_or("~/.config/selfware/config.toml")
                        );
                    }
                    if is_non_chat {
                        println!(
                            "  Warning: model '{}' looks like an embedding/reranker model rather than a chat LLM (`selfware boot` to switch).",
                            config.model
                        );
                    }
                    println!("  Next step: run `selfware llm-doctor` to verify live endpoint connectivity.");
                }
            }
            ConfigCommands::Path { json } => {
                let want_json = json || is_structured_format(output_format);
                let precedence = inspect_config_precedence(&config);
                if want_json {
                    println!(
                        "{}",
                        format_cli_json_payload(
                            &serde_json::json!({
                                "ok": true,
                                "precedence": [
                                    "cli_flags",
                                    "environment_variables",
                                    "local_selfware_toml",
                                    "global_user_config_toml",
                                    "builtin_defaults"
                                ],
                                "active_config_path": precedence.active_path,
                                "local_config_path": precedence.local_path,
                                "local_exists": precedence.local_exists,
                                "global_config_path": precedence.global_path,
                                "global_exists": precedence.global_exists,
                                "local_shadows_global": precedence.local_shadows_global,
                            }),
                            matches!(output_format, HeadlessOutputFormat::StreamJson),
                        )?
                    );
                } else {
                    println!("Configuration Precedence (highest to lowest):");
                    println!("  1. CLI flags            (--model, --config, -m, --offline, ...)");
                    println!("  2. Environment vars     (SELFWARE_CONFIG, SELFWARE_ENDPOINT, SELFWARE_MODEL, SELFWARE_API_KEY)");
                    println!(
                        "  3. Local project file   {} [{}]",
                        precedence.local_path,
                        if precedence.local_exists {
                            "present"
                        } else {
                            "absent"
                        }
                    );
                    println!(
                        "  4. Global user file     {} [{}]",
                        precedence
                            .global_path
                            .as_deref()
                            .unwrap_or("~/.config/selfware/config.toml"),
                        if precedence.global_exists {
                            "present"
                        } else {
                            "absent"
                        }
                    );
                    println!("  5. Built-in defaults");
                    println!(
                        "\nActive config file: {}",
                        precedence
                            .active_path
                            .as_deref()
                            .unwrap_or("(none — using defaults / env / CLI flags)")
                    );
                    if precedence.local_shadows_global {
                        println!(
                            "Shadowing alert: ./selfware.toml is overriding your global config. Pass `--config ~/.config/selfware/config.toml` or move `./selfware.toml` to use your global defaults."
                        );
                    }
                }
            }
            ConfigCommands::SetKey {
                key,
                from_env,
                api_key_stdin,
            } => {
                let key = match (key, from_env, api_key_stdin) {
                    (Some(k), _, _) => {
                        emit_cli_secret_argv_warning(
                            "`selfware config set-key --api-key-stdin`, `--from-env`, or the interactive prompt",
                        );
                        k
                    }
                    (None, _, true) => read_secret_from_stdin("selfware config set-key")?,
                    (None, Some(env_var), false) => {
                        let raw = std::env::var(&env_var).map_err(|_| {
                            anyhow::anyhow!(
                                "Environment variable '{}' is not set for `selfware config set-key --from-env`.",
                                env_var
                            )
                        })?;
                        let trimmed = raw.trim().to_string();
                        if trimmed.is_empty() {
                            anyhow::bail!(
                                "Environment variable '{}' is empty; refusing to store an empty API key.",
                                env_var
                            );
                        }
                        trimmed
                    }
                    (None, None, false) => {
                        require_interactive_cli_confirmation(
                            "config set-key",
                            "Cannot prompt for API key in non-interactive or --no-input mode. Pass `selfware config set-key --api-key-stdin`, `--from-env` (reads SELFWARE_API_KEY), or run interactively.",
                            config.yolo.unattended,
                            std::io::IsTerminal::is_terminal(&std::io::stdin()),
                            std::io::IsTerminal::is_terminal(&std::io::stderr()),
                        )?;
                        eprintln!("Enter API key (input echoed; prefer your OS keyring prompt in the future):");
                        let mut buf = String::new();
                        std::io::stdin().read_line(&mut buf)?;
                        buf.trim().to_string()
                    }
                };
                let endpoint = crate::config::set_api_key_for_endpoint(&config, &key)?;
                let redacted_ep = crate::config::redact_endpoint(&endpoint);
                if is_structured_format(output_format) || crate::output::is_json_mode() {
                    let payload = serde_json::json!({
                        "ok": true,
                        "status": "stored",
                        "endpoint": redacted_ep,
                    });
                    write_headless_stdout_line(&format_cli_json_payload(
                        &payload,
                        matches!(output_format, HeadlessOutputFormat::StreamJson),
                    )?)?;
                    *json_stdout_emitted = true;
                } else {
                    println!("API key stored in the OS keyring for {}", redacted_ep);
                    if !quiet {
                        println!(
                            "  Next step: run `selfware llm-doctor` to verify authentication."
                        );
                    }
                }
            }
        },

        Commands::Mcp { command } => match command {
            args::McpCommands::List => {
                if !quiet {
                    println!("{}", render_workshop_header(ctx));
                }
                if config.mcp.servers.is_empty() {
                    println!(
                        "No MCP servers configured (add [[mcp.servers]] to your config file, or use `selfware mcp add`)."
                    );
                } else {
                    println!("Configured MCP servers (from config, not live connectivity):");
                    for server in &config.mcp.servers {
                        let args = if server.args.is_empty() {
                            String::new()
                        } else {
                            format!(" {}", server.args.join(" "))
                        };
                        println!(
                            "  {} — {}{} (init timeout {}s)",
                            server.name, server.command, args, server.init_timeout_secs
                        );
                    }
                }
            }
            args::McpCommands::Add {
                name,
                command,
                args,
            } => {
                let path = mcp_target_config_path(&config);
                let message = edit_mcp_servers(&path, |servers| {
                    if servers
                        .iter()
                        .any(|s| s.get("name").and_then(|n| n.as_str()) == Some(name.as_str()))
                    {
                        anyhow::bail!("MCP server '{name}' already exists in {}", path.display());
                    }
                    let mut entry = toml::value::Table::new();
                    entry.insert("name".to_string(), toml::Value::String(name.clone()));
                    entry.insert("command".to_string(), toml::Value::String(command.clone()));
                    if !args.is_empty() {
                        entry.insert(
                            "args".to_string(),
                            toml::Value::Array(
                                args.iter()
                                    .map(|a| toml::Value::String(a.clone()))
                                    .collect(),
                            ),
                        );
                    }
                    servers.push(toml::Value::Table(entry));
                    Ok(format!("added MCP server '{name}' to {}", path.display()))
                })?;
                println!("{message}");
                println!("  takes effect on the next `selfware` start.");
            }
            args::McpCommands::Remove { name } => {
                let path = mcp_target_config_path(&config);
                let message = edit_mcp_servers(&path, |servers| {
                    let before = servers.len();
                    servers
                        .retain(|s| s.get("name").and_then(|n| n.as_str()) != Some(name.as_str()));
                    if servers.len() == before {
                        anyhow::bail!("no MCP server named '{name}' in {}", path.display());
                    }
                    Ok(format!(
                        "removed MCP server '{name}' from {}",
                        path.display()
                    ))
                })?;
                println!("{message}");
            }
        },

        Commands::McpServer => {
            crate::mcp::server::run_mcp_server(&config, config_path.as_deref()).await?;
        }

        Commands::SelfEvolve { port } => {
            if config.yolo.unattended
                || !std::io::IsTerminal::is_terminal(&std::io::stdin())
                || !std::io::IsTerminal::is_terminal(&std::io::stdout())
            {
                enforce_unattended_provider_decision(
                    &config,
                    crate::boot::offline_fallback::is_offline_forced(&config),
                )?;
            }
            crate::evolve::run_self_evolve_with_config(port, &config).await?;
        }

        Commands::Phi { command } => {
            use args::{PhiCommands, PhiPolicyCommands, PhiProjectCommands};
            let mut config = config;
            let ws_root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            match command {
                PhiCommands::Policy { command } => {
                    let action = match command {
                        PhiPolicyCommands::Show { json } => subcommands::PhiPolicyAction::Show {
                            json: json
                                || matches!(
                                    output_format,
                                    HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
                                ),
                        },
                        PhiPolicyCommands::Set {
                            default_task_timebox_mins,
                            checkpoint_50,
                            checkpoint_80,
                            stall_replan_mins,
                            focus_mode,
                            p0_tier,
                            normal_tier,
                            triage_tier,
                            max_parallel_agents,
                            battery_max_parallel_agents,
                            require_clean_success,
                            require_test_pass,
                            auto_verify_caveats,
                            forbid_unmetered_tokens,
                            block_on_taint,
                            offline_fallback_fg270m,
                            digest_cron,
                            clear_digest_cron,
                            persist,
                            persist_path,
                            json,
                        } => {
                            let resolved_persist = persist_path.or_else(|| {
                                persist.then(|| {
                                    crate::safety::jit_access::resolve_target_config_path(
                                        &ws_root,
                                        config_path.as_deref().map(std::path::Path::new),
                                        None,
                                        crate::safety::jit_access::ConfigTargetPreference::Auto,
                                    )
                                })
                            });
                            subcommands::PhiPolicyAction::Set {
                                default_task_timebox_mins,
                                checkpoint_50,
                                checkpoint_80,
                                stall_replan_mins,
                                focus_mode,
                                p0_tier,
                                normal_tier,
                                triage_tier,
                                max_parallel_agents,
                                battery_max_parallel_agents,
                                require_clean_success,
                                require_test_pass,
                                auto_verify_caveats,
                                forbid_unmetered_tokens,
                                block_on_taint,
                                offline_fallback_fg270m,
                                digest_cron,
                                clear_digest_cron,
                                persist_path: resolved_persist,
                                json: json
                                    || matches!(
                                        output_format,
                                        HeadlessOutputFormat::Json
                                            | HeadlessOutputFormat::StreamJson
                                    ),
                            }
                        }
                    };
                    let out = subcommands::handle_phi_policy_action(&mut config, action)?;
                    println!("{out}");
                    if !quiet
                        && !crate::output::should_suppress_output()
                        && std::io::IsTerminal::is_terminal(&std::io::stdout())
                    {
                        println!(
                            "  💡 {}",
                            tour_cmd::MicroTipKind::PhiProjectPolicy.tip_text()
                        );
                    }
                }
                PhiCommands::Project { command } => {
                    let json_fallback = matches!(
                        output_format,
                        HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
                    );
                    let action = match command {
                        PhiProjectCommands::Status {
                            project_id,
                            store,
                            json,
                        } => subcommands::PhiProjectAction::Status {
                            project_id,
                            store_path: store,
                            json: json || json_fallback,
                        },
                        PhiProjectCommands::Add {
                            name,
                            id,
                            description,
                            store,
                            json,
                        } => subcommands::PhiProjectAction::Add {
                            id,
                            name,
                            description,
                            store_path: store,
                            json: json || json_fallback,
                        },
                        PhiProjectCommands::Milestone {
                            project_id,
                            title,
                            id,
                            deadline_utc,
                            store,
                            json,
                        } => subcommands::PhiProjectAction::Milestone {
                            project_id,
                            id,
                            title,
                            deadline_utc,
                            store_path: store,
                            json: json || json_fallback,
                        },
                        PhiProjectCommands::Task {
                            project_id,
                            milestone_id,
                            title,
                            id,
                            priority,
                            timebox_mins,
                            store,
                            json,
                        } => subcommands::PhiProjectAction::AddTask {
                            project_id,
                            milestone_id,
                            id,
                            title,
                            priority,
                            timebox_mins,
                            store_path: store,
                            json: json || json_fallback,
                        },
                        PhiProjectCommands::Tick {
                            project_id,
                            on_battery,
                            now_ms,
                            store,
                            json,
                        } => subcommands::PhiProjectAction::Tick {
                            project_id,
                            on_battery,
                            now_ms,
                            store_path: store,
                            json: json || json_fallback,
                        },
                    };
                    let out = subcommands::handle_phi_project_action(
                        &ws_root,
                        &config.phi.policy,
                        action,
                    )?;
                    println!("{out}");
                    if !quiet
                        && !json_fallback
                        && !crate::output::should_suppress_output()
                        && std::io::IsTerminal::is_terminal(&std::io::stdout())
                    {
                        println!(
                            "  💡 {}",
                            tour_cmd::MicroTipKind::PhiProjectPolicy.tip_text()
                        );
                    }
                }
            }
        }

        Commands::Lsp => {
            crate::lsp::run_lsp_server().await?;
        }

        Commands::LlmDoctor => {
            unreachable!("LlmDoctor is dispatched directly in handle_command_boxed")
        }

        Commands::Test { pattern, format } => {
            let structured_out =
                is_structured_format(output_format) || crate::output::is_json_mode();
            let effective_format = if format == "text" && structured_out {
                "json"
            } else {
                format.as_str()
            };
            let is_json = effective_format == "json" || structured_out;
            if !quiet && !is_json {
                println!("{}", render_workshop_header(ctx));
                println!("\n{} Running Tests\n", "🧪".emphasis());
                println!("   Pattern: {}", pattern.clone().emphasis());
                println!("   Format: {}\n", effective_format);
            }
            run_local_tests(
                &pattern,
                effective_format,
                matches!(output_format, HeadlessOutputFormat::StreamJson),
                json_stdout_emitted,
            )
            .await?;
        }

        Commands::SWEBench { command } => {
            bench_cmd::handle_swebench_command(command)?;
        }

        Commands::Bench {
            command,
            endpoint,
            suite,
            concurrent,
        } => {
            bench_cmd::handle_bench_command(
                &config, ctx, quiet, command, endpoint, suite, concurrent,
            )
            .await?;
        }

        Commands::LongTest(LongTestArgs {
            hours,
            timeout,
            max_iters,
            concurrent,
            endpoint,
            model,
            templates,
            output,
        }) => {
            bench_cmd::handle_long_test_command(
                &config,
                ctx,
                quiet,
                bench_cmd::LongTestCommandArgs {
                    hours,
                    timeout,
                    max_iters,
                    concurrent,
                    endpoint,
                    model,
                    templates,
                    output,
                },
            )
            .await?;
        }

        Commands::Trust { .. } => unreachable!("Trust is handled before Config::load"),

        Commands::Doctor { .. } => unreachable!("Doctor is handled before global Config::load"),

        Commands::AutoConfig(AutoConfigArgs {
            endpoint,
            model,
            api_key,
            api_key_stdin,
            toml,
            save,
            dry_run,
        }) => {
            use crate::config::auto_config::{
                resolve_autoconfig_api_key_for_target, AutoConfigurator, FunctionCallingSupport,
            };
            use colored::Colorize;

            if api_key.is_some() {
                emit_cli_secret_argv_warning(
                    "`--api-key-stdin`, `SELFWARE_API_KEY`, or `selfware config set-key`",
                );
            }
            let explicit_api_key = if api_key_stdin {
                Some(read_secret_from_stdin("selfware auto-config")?)
            } else {
                api_key
            };

            let (endpoint, auto_discovered) = match endpoint {
                Some(explicit) => (explicit, false),
                None if crate::config::unpack::provenance_is_user_set(&config, "endpoint") => {
                    (config.endpoint.clone(), false)
                }
                None => {
                    match crate::config::auto_config::discover_local_endpoint_for_autoconfig(
                        !dry_run,
                    )
                    .await?
                    {
                        Some(discovered) => (discovered, true),
                        None => (config.endpoint.clone(), false),
                    }
                }
            };
            if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(&endpoint).is_some()
            {
                anyhow::bail!(
                    "Refused link-local, metadata, zone-ID, or nonstandard-loopback SSRF endpoint URL: {}",
                    crate::config::redact_endpoint(&endpoint)
                );
            }
            crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
                &endpoint,
                config.agent.offline_mode,
            )?;

            let resolved_api_key = resolve_autoconfig_api_key_for_target(
                explicit_api_key.as_deref(),
                &endpoint,
                &config,
                auto_discovered,
                true,
            );

            let structured_out =
                is_structured_format(output_format) || crate::output::is_json_mode();
            if structured_out {
                output::set_json_mode(true);
            }
            let human_stdout = !structured_out && !quiet;
            if human_stdout {
                println!("{}", render_workshop_header(ctx));
                println!("\n{} Auto-Configuration Detection\n", "⚙️".emphasis());
                println!(
                    "   Endpoint: {}",
                    crate::config::redact_endpoint(&endpoint).emphasis()
                );

                // Show the model-defaults profile that was matched (if any) at
                // config-load time. This is purely static (driven by config.model)
                // and never makes network calls, so it is safe to print before
                // we even talk to the backend.
                match (&config.matched_profile, &config.matched_profile_applied) {
                    (Some(name), applied) if !applied.is_empty() => {
                        println!(
                            "   Profile: {} (applied: {})",
                            name.clone().emphasis(),
                            applied.join(", ")
                        );
                    }
                    (Some(name), _) => {
                        println!(
                            "   Profile: {} (no fields applied — user config covers all)",
                            name.clone().emphasis()
                        );
                    }
                    (None, _) => {
                        println!(
                            "   Profile: {} (no built-in defaults for model '{}')",
                            "none".dimmed(),
                            config.model
                        );
                    }
                }
            }

            let configurator = AutoConfigurator::try_new(&endpoint, resolved_api_key.as_deref())?;

            let models = configurator
                .fetch_models()
                .await
                .map_err(|e| anyhow::anyhow!("Failed to fetch models from endpoint: {e}"))?;

            if models.is_empty() {
                anyhow::bail!("No models found at endpoint");
            }

            if human_stdout {
                println!("   Found {} model(s)", models.len());
            }

            let served_ids: Vec<String> = models.iter().map(|m| m.id.clone()).collect();
            let model_to_test = select_autoconfig_chat_model_id(model, &served_ids)?;
            if human_stdout {
                println!("   Testing model: {}\n", model_to_test.clone().emphasis());
            }

            let results = configurator
                .run_tests(&model_to_test)
                .await
                .map_err(|e| anyhow::anyhow!("Auto-configuration tests failed: {e}"))?;

            let detected_config = configurator
                .generate_config_with_results(&model_to_test, &results)
                .await
                .map_err(|e| anyhow::anyhow!("Config generation failed: {e}"))?;

            if human_stdout {
                println!("\n{} Detection Results:\n", "📊".emphasis());
                println!(
                    "   Backend: {}",
                    results
                        .backend_type
                        .map(|b| b.name())
                        .unwrap_or("Unknown")
                        .emphasis()
                );
                let fc_display = match &results.function_calling_support {
                    FunctionCallingSupport::NativeToolCalls => {
                        "✓ Supported (native tool_calls)".green().to_string()
                    }
                    FunctionCallingSupport::TextBasedFallback => {
                        "~ Text-based fallback (tools in system prompt)"
                            .yellow()
                            .to_string()
                    }
                    FunctionCallingSupport::ProbeFailed(reason) => {
                        format!("✗ Probe failed ({reason})").red().to_string()
                    }
                };
                println!("   Function Calling: {fc_display}");
                println!(
                    "   Streaming: {}",
                    if results.streaming {
                        "✓ Supported".green().to_string()
                    } else {
                        "✗ Not detected".yellow().to_string()
                    }
                );
                println!(
                    "   Chat API: {}",
                    if results.chat_works {
                        "✓ Working".green().to_string()
                    } else {
                        "✗ Failed".red().to_string()
                    }
                );
            }

            if !structured_out && (toml || ((save || dry_run) && !quiet)) {
                configurator.print_config_toml(&detected_config);
            }

            let mut saved_to_disk = false;
            let mut api_key_storage = "not_provided";
            let mut keyring_warning: Option<String> = None;
            if dry_run {
                if human_stdout && results.chat_works {
                    println!(
                        "{} [dry-run] Validated configuration preview complete (no files modified).",
                        "ℹ".cyan()
                    );
                    println!("  Next step: re-run with `--save` (without `--dry-run`) to write selfware.toml.");
                }
            } else if save && results.chat_works {
                // `CT-10`: Use the single shared TOML renderer so `--toml`, `--dry-run`, and `--save`
                // produce byte-for-byte identical TOML.
                let toml_str = configurator.render_config_toml(&detected_config);

                let save_path = std::path::Path::new("selfware.toml");
                if let Err(err) = crate::boot::wizard::write_validated_config_atomically_with_trust(
                    save_path, &toml_str, true, true,
                ) {
                    anyhow::bail!(
                        "Failed to save validated configuration to {}: {err:#}",
                        save_path.display()
                    );
                }
                saved_to_disk = true;

                // `MD #16`: When an explicit API key was supplied alongside `--save`, store it in
                // the OS keyring for the target endpoint (never writing plaintext secrets to TOML)
                // and report storage honestly so users are never surprised by a 401 on next launch.
                let redacted_ep = crate::config::redact_endpoint(&detected_config.endpoint);
                if let Some(explicit_secret) = explicit_api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    match crate::config::save_api_key_to_keyring(
                        &detected_config.endpoint,
                        explicit_secret,
                    ) {
                        Ok(()) => {
                            api_key_storage = "os_keyring";
                            if human_stdout {
                                println!(
                                    "{} API key stored in OS keyring for {}",
                                    "✓".green(),
                                    redacted_ep
                                );
                            }
                        }
                        Err(kr_err) => {
                            api_key_storage = "keyring_failed";
                            let safe_kr_err = crate::observability::telemetry::redact_secrets(
                                &kr_err.to_string(),
                            );
                            let warn_msg = format!(
                                "Warning: `selfware.toml` intentionally omits plaintext API keys, and storing the key in the OS keyring for {} failed ({}). Export `SELFWARE_API_KEY` before your next launch so requests do not fail with HTTP 401.",
                                redacted_ep, safe_kr_err
                            );
                            eprintln!("{warn_msg}");
                            keyring_warning = Some(warn_msg);
                        }
                    }
                }

                if human_stdout {
                    println!("{} Configuration saved to selfware.toml", "✓".green());
                    println!("  Next steps: `selfware status` (verify readiness) or `selfware chat` (start session).");
                }
            }

            if structured_out {
                let fc_status = match &results.function_calling_support {
                    FunctionCallingSupport::NativeToolCalls => "native",
                    FunctionCallingSupport::TextBasedFallback => "text_based_fallback",
                    FunctionCallingSupport::ProbeFailed(_) => "probe_failed",
                };
                let fc_error = match &results.function_calling_support {
                    FunctionCallingSupport::ProbeFailed(reason) => Some(reason.as_str()),
                    _ => None,
                };
                let payload = serde_json::json!({
                    "ok": results.chat_works,
                    "endpoint": crate::config::redact_endpoint(&detected_config.endpoint),
                    "model": detected_config.model,
                    "backend": results.backend_type.map(|b| b.name()).unwrap_or("Unknown"),
                    "function_calling": results.function_calling,
                    "function_calling_status": fc_status,
                    "function_calling_error": fc_error,
                    "streaming": results.streaming,
                    "chat_works": results.chat_works,
                    "dry_run": dry_run,
                    "saved": saved_to_disk,
                    "api_key_storage": api_key_storage,
                    "keyring_warning": keyring_warning,
                    "toml": toml.then(|| configurator.render_config_toml(&detected_config)),
                });
                write_headless_stdout_line(&format_cli_json_payload(
                    &payload,
                    matches!(output_format, HeadlessOutputFormat::StreamJson),
                )?)?;
                *json_stdout_emitted = true;
                if !results.chat_works {
                    crate::mark_failure_reported();
                }
            } else if human_stdout {
                println!();
            }

            if !results.chat_works {
                let err_msg = if save {
                    format!(
                        "Refusing to save configuration to selfware.toml: basic chat completion probe failed for model `{}` at `{}`",
                        detected_config.model,
                        crate::config::redact_endpoint(&detected_config.endpoint)
                    )
                } else {
                    format!(
                        "Auto-configuration basic chat completion probe failed for model `{}` at `{}`",
                        detected_config.model,
                        crate::config::redact_endpoint(&detected_config.endpoint)
                    )
                };
                return Err(anyhow::Error::new(crate::errors::SelfwareError::Api(
                    crate::errors::ApiError::Network(err_msg),
                )));
            }
        }

        Commands::Unpack {
            scan,
            save,
            dry_run,
        } => {
            use crate::config::unpack;
            use anyhow::Context as _;
            use colored::Colorize;

            let structured_out =
                is_structured_format(output_format) || crate::output::is_json_mode();
            if structured_out {
                output::set_json_mode(true);
            }
            let human_stdout = !structured_out && !quiet;
            if human_stdout {
                println!("{}", render_workshop_header(ctx));
            }

            let detected_opt = unpack::unpack_with_options(scan || dry_run)
                .await
                .context("Unpack failed")?;

            let mut saved_path: Option<std::path::PathBuf> = None;
            if let Some(ref detected_config) = detected_opt {
                if dry_run {
                    if human_stdout {
                        println!(
                            "  {} [dry-run] Would configure endpoint `{}` with model `{}` (context: {} tokens; no files written).",
                            "ℹ".cyan(),
                            crate::config::redact_endpoint(&detected_config.endpoint),
                            detected_config.model,
                            detected_config.context_length
                        );
                        println!(
                            "  {} Next step: run {} to persist this configuration.",
                            "→".dimmed(),
                            "selfware unpack --save".bright_white()
                        );
                    }
                } else if !scan {
                    if save {
                        let path = unpack::save_unpack_config(detected_config)
                            .context("Failed to save config")?;
                        if human_stdout {
                            println!(
                                "  {} Saved configuration to {}",
                                "✓".bright_green(),
                                path.display().to_string().bright_white()
                            );
                            println!(
                                "  {} Next steps: `selfware status` or `selfware chat`.",
                                "→".dimmed()
                            );
                        }
                        saved_path = Some(path);
                    } else if human_stdout {
                        println!(
                            "  {} Run {} to persist this configuration (or {} to preview).",
                            "→".dimmed(),
                            "selfware unpack --save".bright_white(),
                            "selfware unpack --dry-run".bright_white()
                        );
                    }
                }
            }

            let (payload, checked_res) = unpack::build_unpack_json_payload_checked(
                detected_opt.as_ref(),
                scan,
                dry_run,
                saved_path.as_deref(),
            );
            if structured_out {
                write_headless_stdout_line(&format_cli_json_payload(
                    &payload,
                    matches!(output_format, HeadlessOutputFormat::StreamJson),
                )?)?;
                *json_stdout_emitted = true;
                if checked_res.is_err() {
                    crate::mark_failure_reported();
                }
            } else if detected_opt.is_some() && human_stdout {
                println!();
            }
            checked_res?;
        }

        Commands::Init(InitArgs {
            template,
            scaffold,
            with_boot_assistant,
            guide,
        }) => {
            if guide {
                let active = Some(config.model.as_str());
                guide_cmd::run_guide_cli(
                    guide_cmd::GuideCliOptions {
                        config_path: config_path.as_ref().map(std::path::PathBuf::from),
                        ..Default::default()
                    },
                    active,
                )
                .await?;
            } else {
                let init_target = config_path.clone().map(std::path::PathBuf::from);
                let launch_guide = tokio::task::spawn_blocking(move || {
                    init_wizard::run_init_wizard_or_guide_for_path(
                        template,
                        scaffold,
                        init_target.as_deref(),
                    )
                })
                .await
                .map_err(|e| anyhow::anyhow!("Task panicked: {}", e))??;
                if launch_guide {
                    let active = Some(config.model.as_str());
                    guide_cmd::run_guide_cli(
                        guide_cmd::GuideCliOptions {
                            config_path: config_path.as_ref().map(std::path::PathBuf::from),
                            ..Default::default()
                        },
                        active,
                    )
                    .await?;
                }
            }
            if with_boot_assistant {
                // Fetch the tiny Q&A model now so `selfware boot --chat` works
                // offline later. Even though `selfware.toml` was saved, an
                // explicit `--with-boot-assistant` flag must exit non-zero when
                // model provisioning fails (`AGENTS.md` Rule 3).
                match crate::boot::model::ensure_pinned_boot_assistant_model(
                    &crate::boot::model::boot_dir(),
                )
                .await
                {
                    Ok(path) => {
                        if !quiet && !is_structured_format(output_format) {
                            println!("  Boot-assistant model ready at {}", path.display());
                        }
                    }
                    Err(e) => {
                        if !is_structured_format(output_format) {
                            eprintln!(
                                "  Boot-assistant download failed after saving selfware.toml ({:#}). Retry later with `selfware boot --chat`.",
                                e
                            );
                            crate::mark_failure_reported();
                        }
                        return Err(classify_boot_assistant_provision_error(e));
                    }
                }
            }
        }

        Commands::Boot { .. } => unreachable!("boot is dispatched before configuration loading"),

        Commands::Runs { command } => {
            use crate::supervision::run_registry::{AbortOutcome, RunRecord, RunRegistry};
            use crate::supervision::run_supervisor::{RunStatus, RunSupervisor};
            use args::RunsCommand;

            let registry = RunRegistry::new()?;

            match command {
                RunsCommand::Start { task } => {
                    use std::io::IsTerminal;

                    enforce_unattended_provider_decision(
                        &config,
                        crate::boot::offline_fallback::is_offline_forced(&config),
                    )?;

                    // Same as the headless `-p` path: a supervised run in
                    // Normal mode runs read-only tools and stops at the first
                    // call that needs a confirmation nobody can give.
                    if let Some(notice) = headless::headless_normal_mode_notice(
                        config.execution_mode,
                        std::io::stdin().is_terminal(),
                    ) {
                        if !quiet {
                            eprintln!("{notice}");
                        }
                    }

                    let supervisor = RunSupervisor::new();
                    if !quiet {
                        println!("{} Starting supervised run…", Glyphs::gear());
                    }
                    let id = supervisor.start(task.clone(), config.clone()).await;
                    let composite = format!("{}-{}", std::process::id(), id.0);
                    let now = chrono::Utc::now().timestamp();
                    let pid = std::process::id();
                    let record = RunRecord {
                        id: composite.clone(),
                        pid,
                        process_start_time: crate::resources::driver::process_start_time(pid),
                        task: task.clone(),
                        status: "Running".to_string(),
                        started_unix: now,
                        updated_unix: now,
                    };
                    if let Err(e) = registry.write(&record) {
                        warn!("failed to persist run record: {}", e);
                    }
                    println!("started {}", composite);

                    if let Some(rx) = supervisor.attach(&id).await {
                        // P0-3: wait via status polling + event draining —
                        // the broadcast channel is never closed, so a bare
                        // `recv().await` loop would hang here forever once
                        // the agent stops emitting events.
                        supervisor
                            .wait_for_terminal(&id, rx, |ev| {
                                if !quiet {
                                    println!("  [{composite}] {ev:?}");
                                }
                            })
                            .await;
                    }

                    let status_str = match supervisor.status(&id).await {
                        Some(RunStatus::Completed) => "Completed",
                        Some(RunStatus::CompletedWithCaveat) => "CompletedWithCaveat",
                        Some(RunStatus::Failed) => "Failed",
                        Some(RunStatus::Aborted) => "Aborted",
                        Some(RunStatus::Running) | Some(RunStatus::Paused) => "Running",
                        None => "Failed",
                    };
                    if let Err(e) = registry.update_status(
                        &composite,
                        status_str,
                        chrono::Utc::now().timestamp(),
                    ) {
                        tracing::warn!("Failed to update status for run {}: {}", composite, e);
                    }
                    println!("{} final status: {}", composite, status_str);
                    if status_str != "Completed" {
                        anyhow::bail!("{} ended with status: {}", composite, status_str);
                    }
                }

                RunsCommand::List => {
                    let runs = registry.list()?;
                    if crate::output::is_json_mode() {
                        // Machine-readable: a JSON array (empty array when none).
                        let arr: Vec<serde_json::Value> = runs
                            .iter()
                            .map(|r| {
                                serde_json::json!({
                                    "id": r.id,
                                    "pid": r.pid,
                                    "task": r.task,
                                    "status": r.effective_status(),
                                    "started_unix": r.started_unix,
                                    "updated_unix": r.updated_unix,
                                })
                            })
                            .collect();
                        println!(
                            "{}",
                            serde_json::to_string(&arr).unwrap_or_else(|_| "[]".to_string())
                        );
                    } else if runs.is_empty() {
                        println!(
                            "No runs recorded. (Runs are persisted under \
                             ~/.selfware/runs/ as they start.)"
                        );
                    } else {
                        println!("{:<22} {:<10} TASK", "ID", "STATUS");
                        for r in runs {
                            let task_short: String = r.task.chars().take(50).collect();
                            println!("{:<22} {:<10} {}", r.id, r.effective_status(), task_short);
                        }
                    }
                }

                RunsCommand::Abort { id } => {
                    match registry.abort(&id, chrono::Utc::now().timestamp())? {
                        AbortOutcome::NotFound => {
                            anyhow::bail!(
                                "No run '{}' in the registry (~/.selfware/runs/). \
                                 Run `selfware runs list` to see known runs.",
                                id
                            );
                        }
                        AbortOutcome::AlreadyDone => {
                            println!("Run '{}' is already finished.", id)
                        }
                        AbortOutcome::WasStale => println!(
                            "Run '{}' owner process was already gone; marked Aborted.",
                            id
                        ),
                        AbortOutcome::Signalled(pid) => println!(
                            "Sent SIGTERM to process {} for run '{}'. \
                             Note: this terminates that whole process (which may \
                             host other runs).",
                            pid, id
                        ),
                        AbortOutcome::SignalUnsupported(pid) => anyhow::bail!(
                            "Cannot abort run '{}' on this platform: signalling the \
                             owning process (pid {}) requires Unix. The run is still \
                             running and was left unchanged.",
                            id,
                            pid
                        ),
                        AbortOutcome::SignalFailed(pid, err) => anyhow::bail!(
                            "Could not abort run '{}': signalling the owning process \
                             (pid {}) failed ({}). The run is still running and was \
                             left unchanged.",
                            id,
                            pid,
                            err
                        ),
                    }
                }
            }
        }

        Commands::Killswitch { .. } => {
            unreachable!("Killswitch command handled before Config::load");
        }
        Commands::Resources { .. } => {
            unreachable!("Resources command handled before Config::load");
        }

        Commands::Tasks { .. } | Commands::Task { .. } | Commands::Agents { .. } => {
            unreachable!("lifecycle views are handled before Config::load");
        }
        Commands::Engine { .. }
        | Commands::Models { .. }
        | Commands::Mobile { .. }
        | Commands::Access { .. }
        | Commands::Schedule { .. }
        | Commands::Guide { .. }
        | Commands::Tour { .. }
        | Commands::Tools(_)
        | Commands::Probe(_) => {
            unreachable!(
                "engine, models, mobile, access, schedule, guide, tour, tools, and probe commands are handled before Config::load"
            );
        }

        Commands::Skill { command } => {
            use crate::skills::SkillRegistry;
            use args::SkillCommands;
            match command {
                SkillCommands::List => {
                    let registry = SkillRegistry::discover();
                    println!("Discovered skills ({}):", registry.len());
                    for skill in registry.list() {
                        let badge = skill.trust_badge();
                        let origin = skill.origin.as_deref().unwrap_or("user");
                        let tools = if skill.tools.is_empty() {
                            "-".to_string()
                        } else {
                            skill.tools.join(", ")
                        };
                        println!(
                            "  • {:<20} {:<35} (origin: {:<10}, tools: [{}])",
                            skill.name, badge, origin, tools
                        );
                    }

                    if let Ok(cwd) = std::env::current_dir() {
                        // Check candidates in candidate directory
                        let candidate_dir = cwd.join(".selfware").join("skill-candidates");
                        let candidates = SkillRegistry::discover_candidates(&candidate_dir);
                        if !candidates.is_empty() {
                            println!("\nUnadmitted skill candidates ({}):", candidates.len());
                            for c in candidates {
                                println!(
                                    "  ? {:<20} {} (path: .selfware/skill-candidates/{}.md)",
                                    c.name, c.description, c.name
                                );
                            }
                        }

                        // Check refused files in project discovery directories
                        let project_skills = cwd.join(".selfware").join("skills");
                        let unadmitted_skills =
                            SkillRegistry::detect_unadmitted_in_dir(&project_skills);
                        let project_commands = cwd.join(".selfware").join("commands");
                        let unadmitted_commands =
                            SkillRegistry::detect_unadmitted_in_dir(&project_commands);
                        let total_unadmitted: Vec<_> = unadmitted_skills
                            .into_iter()
                            .chain(unadmitted_commands)
                            .collect();

                        if !total_unadmitted.is_empty() {
                            println!(
                                "\n⚠️  Refused unadmitted files in project directory ({}):",
                                total_unadmitted.len()
                            );
                            for p in total_unadmitted {
                                let rel = p.strip_prefix(&cwd).unwrap_or(&p);
                                println!(
                                    "   • {} (missing from .admitted_ledger.json)",
                                    rel.display()
                                );
                                println!(
                                    "     To admit into project: selfware skill admit {}",
                                    rel.display()
                                );
                                println!(
                                    "     To treat as user tool: mv {} ~/.selfware/skills/",
                                    rel.display()
                                );
                            }
                        }
                    }
                }
                SkillCommands::Admit {
                    candidate_path,
                    target_dir,
                } => {
                    let c_path = std::path::PathBuf::from(candidate_path);
                    let t_dir = if let Some(td) = target_dir {
                        std::path::PathBuf::from(td)
                    } else if let Some(parent) = c_path.parent() {
                        if parent.ends_with("skills") || parent.ends_with("commands") {
                            parent.to_path_buf()
                        } else {
                            let cwd = std::env::current_dir()?;
                            cwd.join(".selfware").join("skills")
                        }
                    } else {
                        let cwd = std::env::current_dir()?;
                        cwd.join(".selfware").join("skills")
                    };

                    // Pass only operator-added denied patterns as `extra_denied`:
                    // `admit_candidate_with_denied` already applies `default_denied_paths()`
                    // (with the built-in exemption for `.selfware/skills` / `skill-candidates`),
                    // while enforcing every operator-added entry verbatim.
                    let default_denied: std::collections::HashSet<String> =
                        crate::config::default_denied_paths().into_iter().collect();
                    let operator_denied: Vec<String> = config
                        .safety
                        .denied_paths
                        .iter()
                        .filter(|p| !default_denied.contains(*p))
                        .cloned()
                        .collect();
                    let res = SkillRegistry::admit_candidate_with_denied(
                        &c_path,
                        &t_dir,
                        Some(operator_denied.as_slice()),
                    );
                    match res {
                        Ok(admitted) => {
                            println!(
                                "✅ Candidate skill '{}' admitted successfully into {}",
                                admitted.name,
                                t_dir.display()
                            );
                            if let Some(hash) = admitted.content_hash {
                                println!("   SHA-256 integrity digest: {}", hash);
                            }
                        }
                        Err(e) => {
                            anyhow::bail!("Failed to admit candidate: {e}");
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn graph_format_to_output_format(format: GraphFormat) -> crate::analysis::code_graph::OutputFormat {
    match format {
        GraphFormat::Ascii => crate::analysis::code_graph::OutputFormat::Ascii,
        GraphFormat::Mermaid => crate::analysis::code_graph::OutputFormat::Mermaid,
        GraphFormat::Dot => crate::analysis::code_graph::OutputFormat::Dot,
        GraphFormat::Json => crate::analysis::code_graph::OutputFormat::Json,
        GraphFormat::Plantuml => crate::analysis::code_graph::OutputFormat::PlantUml,
    }
}

fn render_graph_output(
    graph_name: &str,
    focus: Option<&str>,
    summary: &crate::analysis::workspace_graph::WorkspaceGraphSummary,
    format: GraphFormat,
    rendered: &str,
) -> String {
    let focus_line = focus
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            let safe_value = value.replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
            if summary.focus_matched {
                format!("Focus: {safe_value}\n")
            } else {
                format!("Focus: {safe_value} (no matching nodes found)\n")
            }
        })
        .unwrap_or_default();

    let is_truncated = summary.truncated || summary.omitted_nodes > 0;
    let nodes_display = if is_truncated {
        if summary.omitted_nodes > 0 {
            format!(
                "{} (partial, {} omitted)",
                summary.node_count, summary.omitted_nodes
            )
        } else {
            format!("{} (partial)", summary.node_count)
        }
    } else {
        summary.node_count.to_string()
    };
    let files_display = if is_truncated {
        format!("{} (partial)", summary.file_count)
    } else {
        summary.file_count.to_string()
    };
    let cycles_display = if summary.cycles_partial {
        format!(">={} (partial, cycle cap reached)", summary.cycle_count)
    } else if is_truncated {
        format!(">={} (partial, graph truncated)", summary.cycle_count)
    } else {
        summary.cycle_count.to_string()
    };

    let completeness_line = if is_truncated || summary.cycles_partial {
        format!(
            "Warning: incomplete graph output — truncated: {} | omitted_nodes: {} | cycles_partial: {}\n",
            is_truncated, summary.omitted_nodes, summary.cycles_partial
        )
    } else {
        String::new()
    };

    let summary_text = format!(
        "Workspace Graph: {}\n{}Nodes: {} | Edges: {} | Files: {} | Functions: {} | Types: {} | Imports: {} | Type deps: {} | Cycles: {}\n{}",
        graph_name,
        focus_line,
        nodes_display,
        summary.edge_count,
        files_display,
        summary.function_count,
        summary.type_count,
        summary.import_edges,
        summary.dependency_edges,
        cycles_display,
        completeness_line,
    );

    match format {
        GraphFormat::Ascii => format!("{}\n{}", summary_text, rendered),
        GraphFormat::Mermaid => format!("{summary_text}\n```mermaid\n{rendered}\n```"),
        GraphFormat::Dot => format!("{summary_text}\n```dot\n{rendered}\n```"),
        GraphFormat::Json => format!("{summary_text}\n```json\n{rendered}\n```"),
        GraphFormat::Plantuml => format!("{summary_text}\n```plantuml\n{rendered}\n```"),
    }
}

/// Slash-command help for the chat surfaces (classic chat + TUI palette —
/// both route through the same input loop, so this is the single list).
pub(crate) fn slash_help_text() -> String {
    [
        "Available slash commands:",
        "  /help            — this list",
        "  /status          — session status (model, endpoint, messages, iterations)",
        "  /compact         — compress context now (structured summary pass)",
        "  /cost            — token totals and cost (when the endpoint bills)",
        "  /model [name]    — show current model/endpoint; with a name, hot-switch the session model",
        "  /endpoint [cmd]  — diagnose endpoint (`status`), auto-recover (`recover`), or model guide (`guide`)",
        "  /yolo [mode]     — autonomous mode (`on|off|safe|sandbox|full|unattended|status`; Ctrl+Y in TUI)",
        "  /mode [mode]     — cycle or set execution mode (normal|auto-edit|yolo|daemon)",
        "  /queue [cmd]     — list, clear, drop, or add messages queued while agent is running",
        "  /unstuck [mode]  — nudge a looping agent or `/unstuck reset` to recover (Ctrl+U in TUI)",
        "  /rollback [mode] — undo last edit (`edit`), stash dirty tree (`stash`), or inspect (`status`) (Ctrl+Z)",
        "  /sandbox [mode]  — toggle safe container isolation (`on|off|status|run <cmd>`) (Ctrl+K in TUI)",
        "  /doctor          — run environment diagnostics inline",
        "  /mcp             — list configured MCP servers",
        "  /mobile [cmd]    — live ADB/Seeker probe, 9-device capability fleet, prompt, or USB align",
        "  /clear           — reset the conversation",
        "  /plan            — enter plan mode (propose without executing)",
        "  /execute         — approve and run the current plan",
        "  /modify          — discard the plan, back to normal mode",
        "  /undo, /redo     — revert / reapply the last file edit (single-step, drift-guarded)",
        "  /orchestrate <t> — orchestrate a task with supervised tool-bearing subagents",
        "  /swarm <task>    — alias for /orchestrate",
        "  /subagent <cmd>  — manage subagents (spawn|list|status|logs|pause|resume|steer|wait|abort|reap)",
        "  /agents          — live subagents and configured swarm roster",
        "  /resume [prefix] — list journal entries; with a task-id prefix, resume that session",
        "  /permissions     — current approval mode and how to change it",
        "  /journal         — recent journal entries",
        "  /memory          — memory entries and token usage",
        "  /tools           — registered tools (* = active)",
        "  /garden          — codebase garden visualization",
        "  /analyze <path>  — analyze a directory",
        "  /review <file>   — review a file",
        "  /bug             — copy-pasteable issue blurb (version, endpoint, model)",
        "  /skills          — discovered user skills (also /<name> to invoke)",
        "  /quit, /exit     — leave the session",
        "Also: !cmd runs a shell command (output goes into context), @path attaches a file.",
    ]
    .join("\n")
}

/// One-line session status for /status (model, endpoint, conversation size,
/// loop position) — the classic-chat form of the status panel.
#[cfg(feature = "tui")]
pub(crate) fn session_status_text(agent: &crate::agent::Agent) -> String {
    format!(
        "model: {} · endpoint: {} · messages: {} · iteration: {}/{}",
        agent.model(),
        agent.config().endpoint,
        agent.message_count(),
        agent.current_iteration(),
        agent.run_summary().max_iterations,
    )
}

/// /model without an argument — current model, endpoint, and how to change it.
pub(crate) fn model_status_text(agent: &crate::agent::Agent) -> String {
    format!(
        "model: {} · endpoint: {} · session switch: `/model <name>` · persistent: config key `model`",
        agent.model(),
        agent.config().endpoint
    )
}

/// /mcp — configured MCP servers from the resolved config (read-only;
/// reports configuration, not live connectivity).
pub(crate) fn mcp_servers_text(config: &crate::config::Config) -> String {
    if config.mcp.servers.is_empty() {
        return "no MCP servers configured (add [[mcp.servers]] to your config file)".to_string();
    }
    let mut out = format!("{} configured MCP server(s):", config.mcp.servers.len());
    for server in &config.mcp.servers {
        let args = if server.args.is_empty() {
            String::new()
        } else {
            format!(" {}", server.args.join(" "))
        };
        out.push_str(&format!(
            "\n  {} — {}{} (init timeout {}s)",
            server.name, server.command, args, server.init_timeout_secs
        ));
    }
    out
}

/// Build a `/plan <task>` prompt relying on live conversation history, the work
/// ledger, and `@path` expansion rather than truncated `memory.summary(...)` snippets.
pub(crate) fn build_plan_task_prompt(task: &str) -> String {
    format!(
        "<task>\n{task}\n</task>\n\n\
         Create a step-by-step plan to accomplish this task. Inspect the codebase and \
         current conversation/work ledger first if needed, then determine the specific \
         files to modify and changes to make."
    )
}

/// @path file attachment (claude/gemini parity): whitespace tokens of the
/// form `@some/file` that resolve to a validated, readable workspace file
/// attach their sanitized content as context. Unresolvable or disallowed `@`
/// tokens pass through untouched — never pretend an attachment happened (Rule 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attachment {
    pub path: String,
    pub content: String,
    pub truncated: bool,
    pub shown_lines: usize,
    pub total_lines: usize,
}

/// Truncate `content` on line boundaries (falling back to char boundaries for
/// single oversized lines) so the returned text measures at most `max_tokens`
/// via `estimate_content_tokens`. Returns `(kept, shown_lines, total_lines, truncated)`.
#[allow(dead_code)]
pub(crate) fn truncate_attachment_to_tokens(
    content: &str,
    max_tokens: usize,
) -> (String, usize, usize, bool) {
    use crate::token_count::estimate_content_tokens;

    let lines: Vec<&str> = content.lines().collect();
    let total_lines = lines.len();
    if content.is_empty() {
        return (String::new(), 0, 0, false);
    }
    if max_tokens == 0 {
        return (String::new(), 0, total_lines.max(1), true);
    }
    if estimate_content_tokens(content) <= max_tokens {
        return (content.to_string(), total_lines, total_lines, false);
    }

    // Binary-search whole lines `1..=lines.len()` first so line structure stays clean.
    let mut lo = 1usize;
    let mut hi = lines.len();
    let mut best_lines = 0usize;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let candidate = lines[..mid].join("\n");
        if estimate_content_tokens(&candidate) <= max_tokens {
            best_lines = mid;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    if best_lines > 0 {
        let kept = lines[..best_lines].join("\n");
        return (kept, best_lines, total_lines, true);
    }

    // Single line exceeded `max_tokens`: binary-search UTF-8 chars on line 1.
    let chars: Vec<char> = content.chars().collect();
    let mut c_lo = 1usize;
    let mut c_hi = chars.len();
    let mut best_chars = 0usize;
    while c_lo <= c_hi {
        let mid = c_lo + (c_hi - c_lo) / 2;
        let candidate: String = chars[..mid].iter().collect();
        if estimate_content_tokens(&candidate) <= max_tokens {
            best_chars = mid;
            c_lo = mid + 1;
        } else {
            c_hi = mid - 1;
        }
    }
    let kept: String = chars[..best_chars].iter().collect();
    let shown_lines = usize::from(!kept.is_empty());
    (kept, shown_lines, total_lines.max(1), true)
}

/// Escape XML closing/opening attachment tags inside sanitized file text so
/// repository data can never break out of `<attached-file>...</attached-file>`.
pub(crate) fn escape_attached_file_body(content: &str) -> String {
    content
        .replace("</attached-file>", "&lt;/attached-file&gt;")
        .replace("<attached-file", "&lt;attached-file")
}

/// Validate that `anchored` stays inside `workspace_root` / `safety` (including
/// rejecting symlinks escaping `workspace_root` when default workspace confinement
/// is active) and refers to a regular file.
pub(crate) fn validate_attachment_file_path(
    anchored: &std::path::Path,
    workspace_root: &std::path::Path,
    safety: &crate::config::SafetyConfig,
) -> bool {
    let Ok(sym_meta) = std::fs::symlink_metadata(anchored) else {
        return false;
    };
    if sym_meta.file_type().is_symlink() {
        let Ok(canon_target) = std::fs::canonicalize(anchored) else {
            return false;
        };
        let canon_root = workspace_root
            .canonicalize()
            .unwrap_or_else(|_| workspace_root.to_path_buf());
        if !canon_target.starts_with(&canon_root) {
            return false;
        }
    }
    if crate::safety::path_validator::PathValidator::new(safety, workspace_root.to_path_buf())
        .validate(&anchored.to_string_lossy())
        .is_err()
    {
        return false;
    }
    std::fs::metadata(anchored).is_ok_and(|m| m.is_file())
}

/// Render one attachment into its `<attached-file ...>...</attached-file>` block.
pub(crate) fn render_single_attachment(attachment: &Attachment) -> String {
    let safe_path = attachment
        .path
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace(['\r', '\n'], " ");
    let attrs = if attachment.truncated {
        format!(
            " truncated=\"true\" shown_lines=\"{}\" total_lines=\"{}\"",
            attachment.shown_lines, attachment.total_lines
        )
    } else {
        format!(
            " shown_lines=\"{}\" total_lines=\"{}\"",
            attachment.shown_lines, attachment.total_lines
        )
    };
    let trunc_footer = if attachment.truncated {
        format!(
            "\n...[truncated: shown {} of {} lines to fit context budget]",
            attachment.shown_lines, attachment.total_lines
        )
    } else {
        String::new()
    };
    format!(
        "\n\n<attached-file path=\"{safe_path}\"{attrs}>\n{}{trunc_footer}\n</attached-file>",
        attachment.content
    )
}

/// Fit a single attachment (`path`, `escaped_content`) into `remaining_tokens`
/// by measuring the full rendered `<attached-file>` envelope (including any
/// truncation footer) and cumulative `rendered_so_far + block` against
/// `max_tokens` (`AGENTS.md` Rule 4). Returns `None` when `remaining_tokens`
/// cannot even hold a 0-line `<attached-file>` wrapper.
fn fit_attachment_to_budget(
    path: &str,
    escaped_content: &str,
    rendered_so_far: &str,
    remaining_tokens: usize,
    max_tokens: usize,
) -> Option<(Attachment, String)> {
    use crate::token_count::estimate_content_tokens;

    if remaining_tokens == 0 || max_tokens == 0 {
        return None;
    }

    let fits_budget = |rendered_block: &str| -> bool {
        let block_tokens = estimate_content_tokens(rendered_block);
        if block_tokens > remaining_tokens {
            return false;
        }
        if rendered_so_far.is_empty() {
            block_tokens <= max_tokens
        } else {
            let mut combined = String::with_capacity(rendered_so_far.len() + rendered_block.len());
            combined.push_str(rendered_so_far);
            combined.push_str(rendered_block);
            estimate_content_tokens(&combined) <= max_tokens
        }
    };

    let lines: Vec<&str> = escaped_content.lines().collect();
    let full_lines = if escaped_content.is_empty() {
        0
    } else {
        lines.len()
    };

    let full = Attachment {
        path: path.to_string(),
        content: escaped_content.to_string(),
        truncated: false,
        shown_lines: full_lines,
        total_lines: full_lines,
    };
    let full_rendered = render_single_attachment(&full);
    if fits_budget(&full_rendered) {
        return Some((full, full_rendered));
    }
    if escaped_content.is_empty() {
        return None;
    }

    let total_lines = lines.len().max(1);
    let zero_line = Attachment {
        path: path.to_string(),
        content: String::new(),
        truncated: true,
        shown_lines: 0,
        total_lines,
    };
    let zero_rendered = render_single_attachment(&zero_line);
    if !fits_budget(&zero_rendered) {
        return None;
    }

    // Binary-search whole lines `1..=lines.len()` against the full rendered block.
    let mut lo = 1usize;
    let mut hi = lines.len();
    let mut best: Option<(Attachment, String)> = None;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cand = Attachment {
            path: path.to_string(),
            content: lines[..mid].join("\n"),
            truncated: true,
            shown_lines: mid,
            total_lines,
        };
        let rendered = render_single_attachment(&cand);
        if fits_budget(&rendered) {
            best = Some((cand, rendered));
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    if let Some(found) = best {
        return Some(found);
    }

    // Single line exceeded budget: binary-search UTF-8 chars on line 1.
    let chars: Vec<char> = escaped_content.chars().collect();
    let mut c_lo = 1usize;
    let mut c_hi = chars.len();
    let mut best_chars: Option<(Attachment, String)> = None;
    while c_lo <= c_hi {
        let mid = c_lo + (c_hi - c_lo) / 2;
        let cand = Attachment {
            path: path.to_string(),
            content: chars[..mid].iter().collect(),
            truncated: true,
            shown_lines: 1,
            total_lines,
        };
        let rendered = render_single_attachment(&cand);
        if fits_budget(&rendered) {
            best_chars = Some((cand, rendered));
            c_lo = mid + 1;
        } else {
            c_hi = mid - 1;
        }
    }
    best_chars.or(Some((zero_line, zero_rendered)))
}

/// Extract `@path` attachments against an explicit `workspace_root`, `safety`
/// policy, and measured `max_tokens` budget.
pub(crate) fn expand_attachments_in_root(
    input: &str,
    workspace_root: &std::path::Path,
    safety: &crate::config::SafetyConfig,
    max_tokens: usize,
) -> Vec<Attachment> {
    use crate::token_count::estimate_content_tokens;

    let mut out = Vec::new();
    let mut rendered_so_far = String::new();
    let mut remaining_tokens = max_tokens;
    for token in input.split_whitespace() {
        if remaining_tokens == 0 {
            break;
        }
        let Some(raw) = token.strip_prefix('@') else {
            continue;
        };
        let raw = raw.trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';'));
        if raw.is_empty() {
            continue;
        }
        let raw_path = std::path::Path::new(raw);
        let anchored = if raw_path.is_absolute() {
            raw_path.to_path_buf()
        } else {
            workspace_root.join(raw_path)
        };
        if !validate_attachment_file_path(&anchored, workspace_root, safety) {
            continue;
        }
        let Ok(raw_content) = crate::tools::file::read_to_string_capped(
            &anchored,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        ) else {
            continue;
        };
        let args = serde_json::json!({ "path": anchored.to_string_lossy() }).to_string();
        let sanitized = crate::agent::tool_dispatch::sanitize_tool_context(
            "context_read",
            &args,
            &raw_content,
            safety.trust_gate_tool_results,
        )
        .content;
        let escaped = escape_attached_file_body(&sanitized);
        let Some((attachment, rendered_block)) = fit_attachment_to_budget(
            raw,
            &escaped,
            &rendered_so_far,
            remaining_tokens,
            max_tokens,
        ) else {
            continue;
        };
        let block_tokens = estimate_content_tokens(&rendered_block);
        rendered_so_far.push_str(&rendered_block);
        let cumulative_tokens = estimate_content_tokens(&rendered_so_far);
        let after_block = remaining_tokens.saturating_sub(block_tokens);
        let after_cumulative = max_tokens.saturating_sub(cumulative_tokens);
        remaining_tokens = after_block.min(after_cumulative);
        out.push(attachment);
    }
    out
}

/// Extract `@path` attachments for an active `Agent` session, honoring the
/// session's workspace root, `SafetyConfig`, and measured `max_context_tokens`.
pub(crate) fn expand_attachments_for_agent(
    agent: &crate::agent::Agent,
    input: &str,
) -> Vec<Attachment> {
    let workspace_root = agent.registry().workspace_root().path();
    let budget = (agent.max_context_tokens() / 2).max(256);
    expand_attachments_in_root(input, &workspace_root, &agent.config().safety, budget)
}

/// Render attachments as a context block appended to the task text.
pub(crate) fn render_attachments(attachments: &[Attachment]) -> String {
    let mut out = String::new();
    for attachment in attachments {
        out.push_str(&render_single_attachment(attachment));
    }
    out
}

/// /bug — a copy-pasteable issue blurb from tracked state only.
pub(crate) fn bug_report_text(agent: &crate::agent::Agent) -> String {
    let config = agent.config();
    format!(
        "selfware bug report\n\
         - version: {}\n\
         - endpoint: {}\n\
         - model: {}\n\
         - execution mode: {:?}\n\
         - config: {}",
        env!("CARGO_PKG_VERSION"),
        crate::config::redact_endpoint(&config.endpoint),
        config.model,
        config.execution_mode,
        config
            .loaded_config_path()
            .map(crate::config::display_config_path)
            .unwrap_or_else(|| "(defaults / env)".to_string()),
    )
}

/// /agents — the configured swarm roster with an honest liveness note
/// (no agents are tracked between runs).
pub(crate) fn agents_status_text() -> String {
    let swarm = crate::orchestration::swarm::create_dev_swarm();
    let mut agents: Vec<_> = swarm.list_agents();
    agents.sort_by_key(|a| std::cmp::Reverse(a.role.priority()));
    let mut out = format!(
        "{} configured swarm agent(s) — roster only; no live agents are tracked between runs:",
        agents.len()
    );
    for agent in agents {
        out.push_str(&format!("\n  {} ({})", agent.name, agent.role.name()));
    }
    out
}

/// /permissions — current approval mode and how to change it.
pub(crate) fn permissions_text(agent: &crate::agent::Agent) -> String {
    let mode = agent.config().execution_mode;
    let description = match mode {
        crate::config::ExecutionMode::Normal => "normal — asks for confirmation on mutating tools",
        crate::config::ExecutionMode::AutoEdit => "auto-edit — auto-approves file operations",
        crate::config::ExecutionMode::Yolo => "yolo — executes all tools without confirmation",
        crate::config::ExecutionMode::Daemon => "daemon — permanent unattended yolo",
    };
    format!(
        "approval mode: {description} ({})\nchange with: `/yolo [on|off|safe|sandbox|full|unattended]`, `/sandbox [on|off]`, `/mode [normal|auto-edit|yolo|daemon]`, `Ctrl+Y`, `-m`, `--yolo`, `--sandbox`, `--allow-destructive`, `--unattended`, or SELFWARE_MODE env var",
        agent.autonomy_status_summary()
    )
}

/// /journal + /resume listing — recent journal entries, titled.
pub(crate) fn journal_entries_text(limit: usize) -> String {
    match crate::agent::Agent::list_tasks() {
        Ok(tasks) if tasks.is_empty() => {
            "no journal entries yet — run a task to create one".to_string()
        }
        Ok(tasks) => {
            let mut out = format!("journal entries ({} total, showing {limit}):", tasks.len());
            for task in tasks.iter().take(limit) {
                out.push_str(&format!(
                    "\n  {} [{:?}] {}{}",
                    task.task_id,
                    task.status,
                    journal_title(&task.task_description, 48),
                    task.edited_suffix()
                ));
            }
            out
        }
        Err(e) => format!("journal unavailable: {e}"),
    }
}

/// /tools — registered tools, compact (activated marked).
#[cfg(feature = "tui")]
pub(crate) fn tools_text(agent: &crate::agent::Agent) -> String {
    let registry = agent.registry();
    let mut names: Vec<(String, bool)> = registry
        .list()
        .iter()
        .map(|t| (t.name().to_string(), registry.is_activated(t.name())))
        .collect();
    names.sort();
    let mut out = format!("{} registered tools (* = active):", names.len());
    for (name, active) in names {
        out.push_str(&format!("\n  {}{}", name, if active { " *" } else { "" }));
    }
    out
}

/// Which config file `mcp add`/`mcp remove` should edit. The resolved loaded
/// path wins when it's a user-level or TRUSTED repo config; an untrusted
/// repo-local config gets its mcp.servers reset on load, so editing it is
/// pointless — fall back to the user-level config with a note.
fn mcp_target_config_path(config: &crate::config::Config) -> std::path::PathBuf {
    if let Some(path) = config.loaded_config_path() {
        let checkout_local = path.file_name() == Some(std::ffi::OsStr::new("selfware.toml"));
        if !checkout_local || crate::config::trust::is_config_trusted(path) {
            return path.to_path_buf();
        }
        eprintln!(
            "note: '{}' is an untrusted repo config (its mcp.servers would be reset on load) — writing to the user config instead",
            path.display()
        );
    }
    dirs::home_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".config/selfware/config.toml")
}

/// Apply one edit to the config file's `mcp.servers` array and persist
/// atomically (temp file + rename, like OntologyStore). The edit closure
/// returns the user-facing result message.
fn edit_mcp_servers(
    path: &std::path::Path,
    edit: impl FnOnce(&mut Vec<toml::Value>) -> Result<String>,
) -> Result<String> {
    let content = if path.exists() {
        crate::tools::file::read_to_string_capped(path, 1024 * 1024)
            .map_err(|e| anyhow::anyhow!("failed to read {}: {}", path.display(), e))?
    } else {
        String::new()
    };
    let mut doc: toml::Value = if content.trim().is_empty() {
        toml::Value::Table(Default::default())
    } else {
        toml::from_str(&content)
            .map_err(|e| anyhow::anyhow!("failed to parse {}: {}", path.display(), e))?
    };
    let root = doc
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("{} root is not a TOML table", path.display()))?;
    let mcp = root
        .entry("mcp".to_string())
        .or_insert_with(|| toml::Value::Table(Default::default()));
    let servers = mcp
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("[mcp] in {} is not a table", path.display()))?
        .entry("servers".to_string())
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    let servers = servers
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("mcp.servers in {} is not an array", path.display()))?;
    let message = edit(servers)?;

    // Trust is bound to the file's content, so this operator-initiated
    // rewrite of a trusted repo config must re-record it afterwards or the
    // next run would treat the edited file as an untrusted checkout.
    let was_trusted = crate::config::trust::is_config_trusted(path);
    let rendered = toml::to_string_pretty(&doc)?;
    crate::session::checkpoint::write_bytes_atomically(path, rendered.as_bytes(), 0o600)
        .map_err(|e| anyhow::anyhow!("failed to persist {}: {}", path.display(), e))?;
    if was_trusted {
        crate::config::trust::add_trusted_config(path)?;
    }
    Ok(message)
}

fn truncate_with_ellipsis(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }

    let keep_chars = max_chars.saturating_sub(3);
    let mut out: String = input.chars().take(keep_chars).collect();
    out.push_str("...");
    out
}

/// Title for a task prompt in journal/task listings: the first NON-EMPTY
/// trimmed line, ellipsized. A raw char-prefix of a multi-line prompt
/// renders blank when the prompt starts with newlines or indentation —
/// observed live: `-p` heredoc/stdin prompts produced empty journal titles.
pub(crate) fn journal_title(input: &str, max_chars: usize) -> String {
    let first_line = input
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return "(untitled task)".to_string();
    }
    truncate_with_ellipsis(first_line, max_chars)
}

/// `AgentError::TaskFailed` displays as "Task failed: …"; the CLI already
/// says "✗ Task failed:" / "outcome: failed —", so the inner prefix would
/// read twice ("✗ Task failed: Task failed: task incomplete …", UX field
/// test 0.9.2).
fn without_task_failed_prefix(error: &str) -> &str {
    error.strip_prefix("Task failed: ").unwrap_or(error)
}

/// Render the end-of-run summary block (headless text mode): the handful of
/// lines a user actually reads after a run — outcome, iterations, files
/// changed, verification, tokens/cost. Printed for completed AND failed
/// runs (a bare `✗ Task failed: MAX_ITERATIONS` explained nothing).
/// CLI flag suffix to preserve the active execution mode on a copy-pasteable
/// `selfware resume <id>` / `selfware --continue` command line.
pub(crate) fn resume_mode_flag(mode: crate::config::ExecutionMode) -> &'static str {
    use crate::config::ExecutionMode;
    match mode {
        ExecutionMode::Normal => "",
        ExecutionMode::AutoEdit => " --mode auto-edit",
        ExecutionMode::Yolo => " --yolo",
        ExecutionMode::Daemon => " --daemon",
    }
}

/// The line(s) a text-mode `run` / `-p` / resume prints on stderr after the
/// run summary when the run returned an error: `✗ Task failed: …` for a
/// failure, or — for a user interrupt / SIGTERM — a plain note plus the
/// resume hint the REPL prints on `/quit` (a saved checkpoint is what makes
/// the run resumable). The caller then marks the failure reported so the
/// process edge (`src/main.rs`) does not print it again as `Error: …`.
#[cfg(test)]
fn render_run_end_notice(
    end: crate::errors::RunEnd,
    error: &str,
    resume_id: Option<&str>,
) -> String {
    render_run_end_notice_with_mode(end, error, resume_id, crate::config::ExecutionMode::Normal)
}

fn render_run_end_notice_with_mode(
    end: crate::errors::RunEnd,
    error: &str,
    resume_id: Option<&str>,
    mode: crate::config::ExecutionMode,
) -> String {
    use crate::errors::RunEnd;
    let flag = resume_mode_flag(mode);
    let what = match end {
        RunEnd::Interrupted => "Task interrupted",
        RunEnd::Terminated => "Task terminated (SIGTERM)",
        RunEnd::Failed | RunEnd::Completed => {
            let base = format!("✗ Task failed: {}", without_task_failed_prefix(error));
            return match resume_id {
                Some(id) if !flag.is_empty() => format!(
                    "{base}\nResume later with:\n  selfware resume {id}{flag}\n  selfware --continue{flag}"
                ),
                _ => base,
            };
        }
    };
    match resume_id {
        Some(id) => {
            format!("{what}. Resume later with:\n  selfware resume {id}{flag}\n  selfware --continue{flag}")
        }
        None => format!("{what}."),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ConfigPrecedenceInspection {
    pub active_path: Option<String>,
    pub local_path: String,
    pub local_exists: bool,
    pub global_path: Option<String>,
    pub global_exists: bool,
    pub local_shadows_global: bool,
}

pub(crate) fn detect_current_git_branch() -> Option<String> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        let dot_git = dir.join(".git");
        let git_dir = if dot_git.is_dir() {
            Some(dot_git)
        } else if dot_git.is_file() {
            let text = std::fs::read_to_string(&dot_git).ok()?;
            let rel = text.trim().strip_prefix("gitdir:")?.trim();
            Some(dir.join(rel))
        } else {
            None
        };
        if let Some(gd) = git_dir {
            let head = std::fs::read_to_string(gd.join("HEAD")).ok()?;
            let trimmed = head.trim();
            if let Some(branch) = trimmed.strip_prefix("ref: refs/heads/") {
                return Some(branch.to_string());
            }
            if trimmed.len() >= 8 {
                return Some(trimmed[..8].to_string());
            }
            return None;
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn is_regular_local_config_file(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        !crate::boot::model::metadata_is_symlink_or_reparse(&meta) && meta.file_type().is_file()
    })
}

fn normalize_precedence_path(
    path: &std::path::Path,
    cwd: Option<&std::path::Path>,
) -> std::path::PathBuf {
    let anchored = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(dir) = cwd {
        dir.join(path)
    } else {
        path.to_path_buf()
    };
    let mut cleaned = std::path::PathBuf::new();
    for comp in anchored.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                cleaned.pop();
            }
            other => cleaned.push(other.as_os_str()),
        }
    }
    if let Ok(canon) = std::fs::canonicalize(&cleaned) {
        return canon;
    }
    if let (Some(parent), Some(name)) = (cleaned.parent(), cleaned.file_name()) {
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            return canon_parent.join(name);
        }
    }
    cleaned
}

fn active_config_is_local(
    cwd: Option<&std::path::Path>,
    active: &std::path::Path,
    local: &std::path::Path,
    local_exists: bool,
) -> bool {
    local_exists && normalize_precedence_path(active, cwd) == normalize_precedence_path(local, cwd)
}

pub(crate) fn inspect_config_precedence_for_explicit_path(
    explicit_cli_config: Option<&std::path::Path>,
) -> ConfigPrecedenceInspection {
    let cwd = std::env::current_dir().ok();
    let home = dirs::home_dir();
    let env_cfg = std::env::var("SELFWARE_CONFIG").ok();
    let trust_file = crate::config::trust::trusted_repos_file();
    inspect_config_precedence_for_explicit_path_with_env(
        explicit_cli_config,
        cwd.as_deref(),
        home.as_deref(),
        env_cfg.as_deref(),
        trust_file.as_deref(),
    )
}

fn inspect_config_precedence_for_explicit_path_with_env(
    explicit_cli_config: Option<&std::path::Path>,
    cwd: Option<&std::path::Path>,
    home_dir: Option<&std::path::Path>,
    env_selfware_config: Option<&str>,
    trust_file: Option<&std::path::Path>,
) -> ConfigPrecedenceInspection {
    let local_buf = cwd
        .map(|dir| dir.join("selfware.toml"))
        .unwrap_or_else(|| std::path::PathBuf::from("selfware.toml"));
    let local_exists = is_regular_local_config_file(&local_buf);
    let local_trusted = local_exists
        && trust_file.is_some_and(|tf| crate::config::trust::is_config_trusted_in(tf, &local_buf));
    let global_buf = home_dir.map(|h| h.join(".config/selfware/config.toml"));
    let global_exists = global_buf.as_ref().is_some_and(|p| p.is_file());
    let env_buf = env_selfware_config
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let active_buf = if let Some(p) = explicit_cli_config {
        Some(p.to_path_buf())
    } else if let Some(p) = env_buf {
        Some(p)
    } else if local_exists && local_trusted {
        Some(local_buf.clone())
    } else if global_exists {
        global_buf.clone()
    } else {
        None
    };
    build_config_precedence_inspection(
        cwd,
        local_buf,
        local_exists,
        global_buf,
        global_exists,
        active_buf,
    )
}

pub(crate) fn inspect_config_precedence(config: &Config) -> ConfigPrecedenceInspection {
    let cwd = std::env::current_dir().ok();
    let home = dirs::home_dir();
    let trust_file = crate::config::trust::trusted_repos_file();
    inspect_config_precedence_with_env(
        config,
        cwd.as_deref(),
        home.as_deref(),
        trust_file.as_deref(),
    )
}

fn inspect_config_precedence_with_env(
    config: &Config,
    cwd: Option<&std::path::Path>,
    home_dir: Option<&std::path::Path>,
    trust_file: Option<&std::path::Path>,
) -> ConfigPrecedenceInspection {
    let local_buf = cwd
        .map(|dir| dir.join("selfware.toml"))
        .unwrap_or_else(|| std::path::PathBuf::from("selfware.toml"));
    let local_exists = is_regular_local_config_file(&local_buf);
    let global_buf = home_dir.map(|h| h.join(".config/selfware/config.toml"));
    let global_exists = global_buf.as_ref().is_some_and(|p| p.is_file());
    let active_buf = if let Some(layered_home) = config.layered_home_config_path() {
        Some(layered_home.to_path_buf())
    } else {
        config
            .loaded_config_path()
            .filter(|loaded| {
                let is_implicit_local =
                    !matches!(
                        config.sources.get("__config_path_source"),
                        Some(
                            crate::config::ConfigSource::CliArg(_)
                                | crate::config::ConfigSource::EnvVar(_)
                        )
                    ) && active_config_is_local(cwd, loaded, &local_buf, local_exists);
                !is_implicit_local
                    || trust_file.is_some_and(|tf| {
                        crate::config::trust::is_config_trusted_in(tf, &local_buf)
                    })
            })
            .map(std::path::Path::to_path_buf)
    };
    build_config_precedence_inspection(
        cwd,
        local_buf,
        local_exists,
        global_buf,
        global_exists,
        active_buf,
    )
}

fn build_config_precedence_inspection(
    cwd: Option<&std::path::Path>,
    local_buf: std::path::PathBuf,
    local_exists: bool,
    global_buf: Option<std::path::PathBuf>,
    global_exists: bool,
    active_buf: Option<std::path::PathBuf>,
) -> ConfigPrecedenceInspection {
    let active_is_local = active_buf
        .as_deref()
        .is_some_and(|active| active_config_is_local(cwd, active, &local_buf, local_exists));

    ConfigPrecedenceInspection {
        active_path: active_buf.map(|p| p.display().to_string()),
        local_path: local_buf.display().to_string(),
        local_exists,
        global_path: global_buf.map(|p| p.display().to_string()),
        global_exists,
        local_shadows_global: local_exists && global_exists && active_is_local,
    }
}

fn render_journal_list_output(
    ctx: &WorkshopContext,
    quiet: bool,
    output_format: HeadlessOutputFormat,
) -> Result<()> {
    let tasks = Agent::list_tasks()?;
    if is_structured_format(output_format) {
        let items: Vec<serde_json::Value> = tasks
            .iter()
            .map(|t| {
                serde_json::json!({
                    "task_id": t.task_id,
                    "description": t.task_description,
                    "step": t.current_step,
                    "status": format!("{:?}", t.status),
                })
            })
            .collect();
        println!(
            "{}",
            format_cli_json_payload(
                &serde_json::json!({
                    "ok": true,
                    "count": items.len(),
                    "entries": items,
                }),
                matches!(output_format, HeadlessOutputFormat::StreamJson),
            )?
        );
        return Ok(());
    }
    if !quiet {
        println!("{}", render_workshop_header(ctx));
    }
    if tasks.is_empty() {
        println!(
            "\n{} {} Your journal is empty. Start a task to create entries.\n",
            Glyphs::journal(),
            "Note:".muted()
        );
    } else {
        println!(
            "\n{} {}\n",
            Glyphs::journal(),
            "Your Journal Entries:".workshop_title()
        );
        for task in tasks {
            let status_glyph = journal_task_status_glyph(&task.status);
            let desc = format!(
                "{}{}",
                journal_title(&task.task_description, JOURNAL_DESC_MAX_CHARS),
                task.edited_suffix()
            );
            println!(
                "   {} {} {}",
                status_glyph,
                task.task_id.muted(),
                desc.craftsman_voice()
            );
            println!(
                "      {} Step {} · {:?}",
                Glyphs::branch().muted(),
                task.current_step.to_string().muted(),
                task.status
            );
        }
        println!();
    }
    Ok(())
}

fn render_journal_entry_output(
    ctx: &WorkshopContext,
    quiet: bool,
    output_format: HeadlessOutputFormat,
    task_id: &str,
) -> Result<()> {
    let checkpoint = Agent::task_status(task_id)?;
    if is_structured_format(output_format) {
        println!(
            "{}",
            format_cli_json_payload(
                &serde_json::json!({
                    "ok": true,
                    "task_id": checkpoint.task_id,
                    "status": format!("{:?}", checkpoint.status),
                    "step": checkpoint.current_step,
                    "description": checkpoint.task_description,
                    "messages": checkpoint.messages.len(),
                    "tool_calls": checkpoint.tool_calls.len(),
                    "errors": checkpoint.errors.len(),
                }),
                matches!(output_format, HeadlessOutputFormat::StreamJson),
            )?
        );
        return Ok(());
    }
    if !quiet {
        println!("{}", render_workshop_header(ctx));
    }
    println!(
        "\n{} {}\n",
        Glyphs::journal(),
        "Journal Entry".workshop_title()
    );
    let weather = journal_task_weather_label(&checkpoint.status);
    println!(
        "   {} Entry ID:    {}",
        Glyphs::key(),
        checkpoint.task_id.as_str().muted()
    );
    println!("   {} Weather:     {}", Glyphs::sprout(), weather);
    println!(
        "   {} Step:        {}",
        Glyphs::branch().muted(),
        checkpoint.current_step
    );
    println!(
        "   {} Started:     {}",
        Glyphs::seedling(),
        checkpoint.created_at.timestamp()
    );
    println!(
        "   {} Last tended: {}",
        Glyphs::leaf(),
        checkpoint.updated_at.timestamp()
    );
    println!();
    println!(
        "   {} {}",
        Glyphs::journal(),
        "Reflection:".craftsman_voice()
    );
    println!("   {}", checkpoint.task_description.as_str().emphasis());
    if let Some(edited) = checkpoint.edited_description() {
        println!(
            "   {}",
            format!("(edited mid-run; started as: {})", edited.original).muted()
        );
    }
    println!();
    if let Some(ref git) = checkpoint.git_checkpoint {
        println!(
            "   {} {}",
            Glyphs::tree(),
            "Garden State:".craftsman_voice()
        );
        println!("      Branch: {}", git.branch.as_str().path_local());
        println!(
            "      Commit: {}",
            take_prefix_chars(&git.commit_hash, COMMIT_HASH_PREFIX_CHARS)
                .as_str()
                .muted()
        );
        if git.dirty {
            println!("      {} Uncommitted changes", Glyphs::wilt());
        }
        println!();
    }
    println!(
        "   {} Growth rings: {} messages, {} tool calls",
        Glyphs::harvest(),
        checkpoint.messages.len().to_string().garden_healthy(),
        checkpoint.tool_calls.len().to_string().muted()
    );
    if !checkpoint.errors.is_empty() {
        println!(
            "\n   {} {}",
            Glyphs::frost(),
            "Frost damage:".garden_wilting()
        );
        for error in checkpoint
            .errors
            .iter()
            .rev()
            .take(MAX_JOURNAL_ERRORS_DISPLAY)
        {
            println!(
                "      Step {}: {}",
                error.step,
                error.error.as_str().muted()
            );
        }
    }
    println!();
    Ok(())
}

fn execute_journal_delete_command(
    config: &Config,
    quiet: bool,
    output_format: HeadlessOutputFormat,
    task_id: &str,
    dry_run: bool,
    confirmed: bool,
) -> Result<()> {
    if dry_run {
        let checkpoint = Agent::task_status(task_id)?;
        if is_structured_format(output_format) {
            println!(
                "{}",
                format_cli_json_payload(
                    &serde_json::json!({
                        "ok": true,
                        "status": "dry_run",
                        "action": "journal_delete",
                        "task_id": checkpoint.task_id,
                        "description": checkpoint.task_description,
                    }),
                    matches!(output_format, HeadlessOutputFormat::StreamJson),
                )?
            );
        } else if !quiet {
            println!(
                "[dry-run] Would delete journal entry {} (\"{}\").",
                checkpoint.task_id,
                journal_title(&checkpoint.task_description, JOURNAL_DESC_MAX_CHARS)
            );
            println!(
                "  Next step: re-run with `--yes` (without `--dry-run`) to delete permanently."
            );
        }
        return Ok(());
    }

    if !confirmed {
        require_interactive_cli_confirmation(
            "journal delete",
            &format!(
                "Refusing to delete journal entry '{}' without interactive confirmation. Re-run with `selfware journal delete {} --yes`.",
                task_id, task_id
            ),
            config.yolo.unattended,
            std::io::IsTerminal::is_terminal(&std::io::stdin()),
            std::io::IsTerminal::is_terminal(&std::io::stderr()),
        )?;
        use std::io::Write;
        eprint!("Delete journal entry '{}'? [y/N]: ", task_id);
        std::io::stderr().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            eprintln!("Aborted (journal entry preserved).");
            return Ok(());
        }
    }

    Agent::delete_task(task_id)?;
    if is_structured_format(output_format) {
        println!(
            "{}",
            format_cli_json_payload(
                &serde_json::json!({
                    "ok": true,
                    "status": "deleted",
                    "task_id": task_id,
                }),
                matches!(output_format, HeadlessOutputFormat::StreamJson),
            )?
        );
    } else if !quiet {
        println!(
            "{} Journal entry {} has been composted.",
            Glyphs::fallen_leaf(),
            task_id.muted()
        );
    }
    Ok(())
}

/// The last line `main` prints for an error that reached the process edge,
/// or `None` when the CLI already reported the run's end (see
/// [`crate::mark_failure_reported`]). A user interrupt reads
/// `Interrupted: …`, not `Error: …`. Scrubbed of credentials either way.
pub fn process_exit_message(e: &anyhow::Error, already_reported: bool) -> Option<String> {
    use crate::errors::RunEnd;
    if already_reported || crate::errors::is_broken_output_pipe_error(e) {
        return None;
    }
    let redact = crate::observability::telemetry::redact_secrets;
    Some(match RunEnd::classify_error(e) {
        RunEnd::Interrupted => format!("Interrupted: {}", redact(&e.to_string())),
        RunEnd::Terminated => format!("Terminated: {}", redact(&e.to_string())),
        RunEnd::Failed | RunEnd::Completed => {
            let scrubbed = redact(&format_cli_error_chain_debug(e));
            if let Some(guidance) = actionable_cli_error_guidance(&scrubbed) {
                format!(
                    "Error: {scrubbed}\n  Why: {}\n  Fix: {}",
                    redact(guidance.why),
                    redact(guidance.fix)
                )
            } else {
                format!("Error: {scrubbed}")
            }
        }
    })
}

/// The text run summary for a finished run, its outcome classified from the
/// result (a user interrupt reads `outcome: interrupted`, not `failed`).
/// `selfware resources [--zombies] [--json] [--all]` and
/// `selfware resources reap [--dry-run] [--include-kept]`.
async fn run_resources_command(
    command: Option<&args::ResourcesCommand>,
    zombies: bool,
    json_mode: bool,
    stream_json: bool,
    all: bool,
) -> Result<()> {
    use crate::resources::reaper;
    let registry = crate::resources::ResourceRegistry::global();
    let driver = crate::resources::SystemDriver::default();
    match command {
        None => {
            let listing = reaper::list(registry, &driver, true, all).await;
            if json_mode {
                let entries: Vec<&reaper::Entry> = listing
                    .entries
                    .iter()
                    .filter(|e| !zombies || matches!(e.status, reaper::EntryStatus::Zombie(_)))
                    .collect();
                println!(
                    "{}",
                    format_cli_json_payload(
                        &serde_json::json!({
                            "entries": entries,
                            "container_check": listing.container_check,
                            "registry": registry.path(),
                        }),
                        stream_json,
                    )?
                );
            } else {
                println!("{}", reaper::render_listing(&listing, zombies));
            }
        }
        Some(args::ResourcesCommand::Reap {
            dry_run,
            include_kept,
            deadline_secs,
            json: reap_json,
        }) => {
            let want_json = json_mode || *reap_json;
            let policy = crate::resources::TeardownPolicy::with_deadline(
                std::time::Duration::from_secs(*deadline_secs),
            );
            let report = reaper::reap(registry, &driver, *dry_run, *include_kept, policy).await;
            if want_json {
                let drained = report
                    .drained
                    .as_ref()
                    .map(|d| serde_json::json!({ "released": d.released, "leaked": d.leaked }));
                println!(
                    "{}",
                    format_cli_json_payload(
                        &serde_json::json!({
                            "report": report,
                            "drained": drained,
                        }),
                        stream_json,
                    )?
                );
            } else {
                println!("{}", reaper::render_reap(&report));
            }
            if report
                .drained
                .as_ref()
                .is_some_and(|d| !d.leaked.is_empty())
            {
                if want_json {
                    crate::mark_failure_reported();
                }
                anyhow::bail!("some resources could not be confirmed released");
            }
        }
    }
    Ok(())
}

pub(crate) fn journal_task_status_glyph(status: &checkpoint::TaskStatus) -> &'static str {
    match status {
        checkpoint::TaskStatus::InProgress => Glyphs::gear(),
        checkpoint::TaskStatus::Completed => Glyphs::bloom(),
        checkpoint::TaskStatus::CompletedWithCaveat => Glyphs::wilt(),
        checkpoint::TaskStatus::Failed => Glyphs::frost(),
        checkpoint::TaskStatus::Paused => Glyphs::bookmark(),
    }
}

pub(crate) fn journal_task_weather_label(status: &checkpoint::TaskStatus) -> String {
    match status {
        checkpoint::TaskStatus::InProgress => format!("{} Working", Glyphs::gear()),
        checkpoint::TaskStatus::Completed => format!("{} Complete", Glyphs::bloom()),
        checkpoint::TaskStatus::CompletedWithCaveat => {
            format!("{} Complete (with caveat)", Glyphs::wilt())
        }
        checkpoint::TaskStatus::Failed => format!("{} Frost damage", Glyphs::frost()),
        checkpoint::TaskStatus::Paused => format!("{} Resting", Glyphs::leaf()),
    }
}

pub(crate) fn summarize_journal_tasks(tasks: &[checkpoint::TaskSummary]) -> (usize, usize, usize) {
    let completed = tasks
        .iter()
        .filter(|t| matches!(t.status, checkpoint::TaskStatus::Completed))
        .count();
    let completed_with_caveat = tasks
        .iter()
        .filter(|t| matches!(t.status, checkpoint::TaskStatus::CompletedWithCaveat))
        .count();
    let in_progress = tasks
        .iter()
        .filter(|t| {
            matches!(
                t.status,
                checkpoint::TaskStatus::InProgress | checkpoint::TaskStatus::Paused
            )
        })
        .count();
    (completed, completed_with_caveat, in_progress)
}

pub(crate) fn agent_nonfailure_caveat(agent: &Agent) -> Option<String> {
    agent
        .last_run_failure_mode()
        .filter(|fm| fm.kind.is_nonfailure())
        .and_then(|fm| fm.clean_success_caveat())
}

#[allow(dead_code)]
fn render_text_run_summary(summary: &crate::agent::RunSummary, run_result: &Result<()>) -> String {
    let end = crate::errors::RunEnd::classify(run_result, crate::shutdown_reason());
    let reason = run_result
        .as_ref()
        .err()
        .map(|e| crate::observability::telemetry::redact_secrets(&e.to_string()));
    render_run_summary_for(summary, end, reason.as_deref())
}

#[cfg(any(feature = "tui", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TuiLastRunOutcome {
    pub end: crate::errors::RunEnd,
    pub failure_reason: Option<String>,
}

#[cfg(any(feature = "tui", test))]
impl TuiLastRunOutcome {
    pub(crate) fn from_run_result(run_result: &Result<()>) -> Self {
        let end = crate::errors::RunEnd::classify(run_result, crate::shutdown_reason());
        let failure_reason = run_result
            .as_ref()
            .err()
            .map(|e| crate::observability::telemetry::redact_secrets(&e.to_string()));
        Self {
            end,
            failure_reason,
        }
    }
}

#[cfg(any(feature = "tui", test))]
pub(crate) fn render_tui_session_exit_summary(
    agent: &Agent,
    last_outcome: Option<&TuiLastRunOutcome>,
) -> Option<String> {
    let outcome = last_outcome?;
    let caveat = if outcome.end == crate::errors::RunEnd::Completed {
        agent_nonfailure_caveat(agent).or_else(|| {
            (!earns_task_complete_banner(agent)).then(|| "outcome not classified".to_string())
        })
    } else {
        None
    };
    Some(render_run_summary_for_with_caveat(
        &agent.run_summary(),
        outcome.end,
        outcome.failure_reason.as_deref(),
        caveat.as_deref(),
    ))
}

pub(crate) fn render_text_run_summary_for_agent(
    agent: &Agent,
    summary: &crate::agent::RunSummary,
    run_result: &Result<()>,
) -> String {
    let end = crate::errors::RunEnd::classify(run_result, crate::shutdown_reason());
    let reason = run_result
        .as_ref()
        .err()
        .map(|e| crate::observability::telemetry::redact_secrets(&e.to_string()));
    let caveat = agent_nonfailure_caveat(agent);
    let mut rendered =
        render_run_summary_for_with_caveat(summary, end, reason.as_deref(), caveat.as_deref());
    let is_clean_readonly = run_result.is_ok()
        && (!agent.current_task_is_chat() || agent.total_tool_call_count() > 0)
        && agent
            .last_run_failure_mode()
            .is_some_and(|fm| agent.is_clean_readonly_completion_mode(fm));
    if is_clean_readonly {
        rendered = rendered.replacen(
            "\noutcome: completed\n",
            "\noutcome: completed (read-only — COMPLETED_READ_ONLY)\n",
            1,
        );
    } else if run_result.is_err()
        && (agent.last_run_failure_mode().is_some_and(|fm| {
            matches!(
                fm.kind,
                crate::agent::failure_mode::FailureKind::Timeout
                    | crate::agent::failure_mode::FailureKind::CallTimeCap
            )
        }) || run_result
            .as_ref()
            .err()
            .is_some_and(crate::errors::is_timeout_error_chain))
        && (!summary.files_changed.is_empty()
            || !agent.reconciled_mutation_receipts().is_empty()
            || agent.total_mutating_tool_calls() > 0)
    {
        rendered = rendered.replacen(
            "\noutcome: failed — ",
            "\noutcome: partial_reconciled_timeout — ",
            1,
        );
    }
    if let Some(timing) = agent.latest_llm_timing_breakdown() {
        let plain_profile = crate::ui::theme::TerminalAccessibilityProfile {
            no_color: true,
            ascii_only: true,
            reduced_motion: false,
            columns: 120,
            keyboard_only: true,
        };
        let formatted =
            crate::output::format_llm_timing_breakdown_for_profile(&timing, false, &plain_profile);
        let body = formatted
            .strip_prefix("[LLM Timing] ")
            .unwrap_or(&formatted);
        rendered.push_str(&format!("\nllm timing: {body}"));
    }
    let changes = agent.backend_changes();
    if !changes.is_empty() {
        for change in &changes {
            rendered.push('\n');
            rendered.push_str(&change.banner_line());
        }
    }
    let pending = agent.queued_work_pending();
    if !pending.is_empty() {
        rendered.push_str(&format!(
            "\nqueued_work_pending ({}): {}",
            pending.len(),
            pending.join(" | ")
        ));
    }
    let restored = agent.queued_work_restored();
    if !restored.is_empty() {
        rendered.push_str(&format!(
            "\nqueued_work_restored ({}): {}",
            restored.len(),
            restored.join(" | ")
        ));
    }
    rendered
}

/// Print the text-mode end of a run that returned an error (see
/// [`render_run_end_notice`]) and mark it reported.
fn report_text_run_error(agent: &Agent, e: &anyhow::Error) {
    let end = crate::errors::RunEnd::classify_error(e);
    let mode = agent.execution_mode();
    let resume_id = agent
        .current_checkpoint
        .as_ref()
        .map(|c| c.task_id.as_str())
        .filter(|_| {
            matches!(
                end,
                crate::errors::RunEnd::Interrupted | crate::errors::RunEnd::Terminated
            ) || mode != crate::config::ExecutionMode::Normal
        });
    // Defense-in-depth: upstream error bodies can echo the API key
    // (redacted at the source in http_status_error) — scrub again before
    // printing. `{e:#}` keeps the cause chain `main` used to print.
    let error = crate::observability::telemetry::redact_secrets(&format!("{e:#}"));
    eprintln!(
        "{}",
        render_run_end_notice_with_mode(end, &error, resume_id, mode)
    );
    crate::mark_failure_reported();
}

/// Whether a finished run gets the green "Task complete." line: exactly when
/// its classified outcome earns a clean ✅ (`FailureMode::is_clean_success`).
/// One decision, so the line can never be green under a ⚠️ or ❌ banner
/// (review of C2, 0.9.1: this used to re-derive it from the run summary).
pub(crate) fn earns_task_complete_banner(agent: &crate::agent::Agent) -> bool {
    agent
        .last_run_failure_mode()
        .is_some_and(|fm| fm.is_clean_success())
}

/// The run summary for the TUI's session exit and outcome line (the text
/// CLI renders a classified run end with [`render_run_summary_for`]).
#[cfg(test)]
fn render_run_summary(summary: &crate::agent::RunSummary, failure: Option<&str>) -> String {
    let end = if failure.is_some() {
        crate::errors::RunEnd::Failed
    } else {
        crate::errors::RunEnd::Completed
    };
    render_run_summary_for(summary, end, failure)
}

/// [`render_run_summary`] for a classified run end: a user interrupt reads
/// `outcome: interrupted — …` (and SIGTERM `outcome: terminated — …`),
/// never `outcome: failed` — stopping a run is not a failure of the run.
fn render_run_summary_for(
    summary: &crate::agent::RunSummary,
    end: crate::errors::RunEnd,
    reason: Option<&str>,
) -> String {
    render_run_summary_for_with_caveat(summary, end, reason, None)
}

fn render_run_summary_for_with_caveat(
    summary: &crate::agent::RunSummary,
    end: crate::errors::RunEnd,
    reason: Option<&str>,
    caveat: Option<&str>,
) -> String {
    use crate::errors::RunEnd;
    let mut lines = vec!["── Run summary ──".to_string()];
    if let Some(edited) = &summary.edited_task {
        lines.push(format!(
            "task: {} (edited mid-run; started as: {})",
            journal_title(&edited.description, 80),
            journal_title(&edited.original, 80)
        ));
    }
    let stopped = matches!(end, RunEnd::Interrupted | RunEnd::Terminated);
    let failure = match end {
        RunEnd::Failed => Some(reason.unwrap_or("unknown error")),
        _ => None,
    };
    match failure {
        _ if stopped => lines.push(match reason {
            Some(reason) => format!("outcome: {} — {reason}", end.as_str()),
            None => format!("outcome: {}", end.as_str()),
        }),
        // A stop on a verified, unchanged tree says so: the work is not
        // what failed, the missing final answer is.
        Some(reason) => lines.push(match &summary.finish_stall_outcome {
            Some(clause) => format!(
                "outcome: failed — {}; {clause}",
                without_task_failed_prefix(reason)
            ),
            None => format!("outcome: failed — {}", without_task_failed_prefix(reason)),
        }),
        // A read-only task that changed nothing: the checks the model ran
        // are findings about the workspace, not a failed verification of a
        // change (0.9.4). Still never a bare "completed" over them.
        None if summary.verification_informational
            && matches!(summary.verification, Some((false, _))) =>
        {
            lines.push(
                "outcome: finished — no edits; checks run during the task did not pass (informational, not a verification failure)"
                    .to_string(),
            )
        }
        // Never print a bare "completed" over failed checks (AGENTS.md rule 3).
        None if matches!(summary.verification, Some((false, _))) => lines
            .push("outcome: finished — verification FAILED (not a verified result)".to_string()),
        // Allowed with a warning: checks fail on the final tree, but only
        // with errors the starting tree already had — not a verified result,
        // and not a failure of this change (c24).
        None if summary.verification_informational && !summary.preexisting_failures.is_empty() => {
            lines.push(
                "outcome: finished — no edits; checks run during the task fail on the unchanged \
                 tree (pre-existing, informational — no change was verified)"
                    .to_string(),
            )
        }
        None if !summary.preexisting_failures.is_empty() => lines.push(
            "outcome: completed — ⚠️ checks were already failing before the task \
             (pre-existing, not caused by this change; not a verified result)"
                .to_string(),
        ),
        // Allowed with a warning: the audit infrastructure failed, so the
        // result was not audited — never a bare "completed" over it.
        None if summary
            .requirements_audit
            .as_ref()
            .is_some_and(|a| a.is_not_performed()) =>
        {
            lines.push(
                "outcome: completed — requirements audit NOT PERFORMED (result not audited)"
                    .to_string(),
            )
        }
        // Allowed with a warning: the audit ran over truncated inputs/evidence
        // or carried [UNVERIFIED] findings — never a bare "completed" over it.
        None if summary
            .requirements_audit
            .as_ref()
            .is_some_and(|a| a.is_partial()) =>
        {
            lines.push(
                "outcome: completed — requirements audit PARTIAL (inputs or evidence truncated)"
                    .to_string(),
            )
        }
        // Allowed with a warning: the audit ledger stepped aside with
        // findings still open — never a bare "completed" over them.
        None if summary
            .requirements_audit
            .as_ref()
            .is_some_and(|a| a.open_findings() > 0) =>
        {
            let open = summary
                .requirements_audit
                .as_ref()
                .map(|a| a.open_findings())
                .unwrap_or_default();
            lines.push(format!(
                "outcome: completed — {open} requirements-audit finding(s) still OPEN (ledger stepped aside)"
            ))
        }
        // A review that ended with relevant files unread: finished, never a
        // completed review — the same verdict as the banner ("⚠️ Review
        // finished with PARTIAL coverage"; review 2026-09-27: this line said
        // "completed" under a banner that said it was not). The coverage line
        // below says how much was read.
        None if summary
            .review_coverage
            .as_ref()
            .is_some_and(|c| !c.complete) =>
        {
            lines.push(
                "outcome: finished — review coverage PARTIAL (not a completed review; see \
                 coverage below)"
                    .to_string(),
            )
        }
        // Allowed with a warning: the citation gate stepped aside with
        // citations that still do not match the files.
        None if summary
            .grounding
            .as_ref()
            .is_some_and(|g| g.warning_note().is_some()) =>
        {
            // The citation result itself is printed once, in the grounding
            // block below — the outcome only names the verdict.
            lines.push(
                "outcome: completed — answer not fully grounded (see citations below)".to_string(),
            )
        }
        // Edits landed, but no verification check (and no contract-satisfying
        // verified post-edit `file_read`) ran on them (matches
        // `FailureMode::banner_header` VERIFICATION_NOT_PERFORMED_NOTE): never
        // render a bare "outcome: completed".
        None if !summary.files_changed.is_empty()
            && summary.verification.is_none()
            && !summary.readback_verified_satisfies_contract =>
        {
            lines.push(
                "outcome: completed — edits landed, but verification NOT PERFORMED (no check ran on the final tree)"
                    .to_string(),
            )
        }
        // Uncited, unrequested code-report answer (`CITATIONS_NOT_CHECKED_INFO` /
        // `GroundingStatus::info_note`): banner withholds ✅, so outcome must
        // name the unchecked citations rather than bare "outcome: completed".
        None if summary
            .grounding
            .as_ref()
            .is_some_and(|g| g.info_note().is_some()) =>
        {
            lines.push(
                "outcome: completed — the answer was not checked against the files (no citations were requested)"
                    .to_string(),
            )
        }
        // Catch-all for any remaining `!FailureMode::is_clean_success()` caveat
        // (e.g. shell-only edits with no verification) so `outcome:` never
        // prints bare `completed` when `earns_task_complete_banner` is false.
        None if caveat.is_some_and(|c| !c.trim().is_empty()) => {
            lines.push(format!("outcome: completed — {}", caveat.unwrap_or_default().trim()))
        }
        None => lines.push("outcome: completed".to_string()),
    }
    let extension_note = if summary.budget_extended {
        " (budget extended)"
    } else {
        ""
    };
    // `turns` is the headless result's `num_turns` (one per step_started
    // event); `iterations` is the budget counter, which the planning turn
    // does not consume — so the two can differ by one.
    lines.push(format!(
        "iterations: {}/{}{} · turns: {}",
        summary.iterations, summary.max_iterations, extension_note, summary.turns
    ));
    if let Some(detail) = &summary.finish_stall_detail {
        lines.push(detail.clone());
    }
    if let Some(line) = &summary.done_check {
        lines.push(line.clone());
    }
    if let Some(bounds) = run_bounds_line(summary, crate::output::is_verbose()) {
        lines.push(bounds);
    }
    if let Some(paused) = summary.paused {
        lines.push(format!(
            "paused: {} (not counted against the wall-clock budget)",
            crate::lifecycle::projection::fmt_paused(
                i64::try_from(paused.as_millis()).unwrap_or(i64::MAX)
            )
        ));
    }
    if summary.files_changed.is_empty() {
        lines.push("files changed: none".to_string());
    } else {
        let preview: Vec<&str> = summary
            .files_changed
            .iter()
            .take(3)
            .map(String::as_str)
            .collect();
        let more = summary.files_changed.len().saturating_sub(preview.len());
        let suffix = if more > 0 {
            format!(", +{more} more")
        } else {
            String::new()
        };
        lines.push(format!(
            "files changed: {} ({}{})",
            summary.files_changed.len(),
            preview.join(", "),
            suffix
        ));
    }
    // Name what was checked: a bare count let "passed (7 checks)" vouch
    // for a waveform nothing had inspected (UX field test, 0.9.0).
    let named = |checks: usize| -> String {
        if summary.verification_checks.is_empty() {
            return format!("{checks} checks");
        }
        let shown: Vec<&str> = summary
            .verification_checks
            .iter()
            .take(4)
            .map(String::as_str)
            .collect();
        let more = summary
            .verification_checks
            .len()
            .saturating_sub(shown.len());
        let suffix = if more > 0 {
            format!(", +{more} more")
        } else {
            String::new()
        };
        format!("{checks} checks: {}{suffix}", shown.join(", "))
    };
    let verification = match summary.verification_summary() {
        // Never "passed" over a check that still fails, however old its
        // errors are (AGENTS.md rule 3, AG-5).
        Some(ver) if ver.pre_existing_only && summary.verification_informational => format!(
            "informational — no edits to verify; failing on the unchanged tree ({}): {}",
            named(ver.checks),
            summary.preexisting_failures.join("; ")
        ),
        Some(ver) if ver.pre_existing_only => format!(
            "⚠️ failing before the task too — not caused by this change ({}): {}",
            named(ver.checks),
            summary.preexisting_failures.join("; ")
        ),
        Some(ver) if ver.passed => format!("passed ({})", named(ver.checks)),
        Some(ver) if summary.verification_informational => format!(
            "informational — no edits to verify; checks run during the task did not pass ({})",
            named(ver.checks)
        ),
        Some(ver) => format!("failed ({})", named(ver.checks)),
        None if summary.readback_verified_satisfies_contract => {
            "read-back verified (post-edit file_read; project tests not run)".to_string()
        }
        None => "not performed".to_string(),
    };
    lines.push(format!("verification: {verification}"));
    // Only when the task owned containers/processes/sessions.
    if let Some(resources) = &summary.resources {
        lines.push(resources.clone());
    }
    match summary.vision_calls {
        Some((0, failed)) => lines.push(format!(
            "visual check: not performed — vision tools failed {failed}× (image content not verified)"
        )),
        Some((ok, failed)) if failed > 0 => lines.push(format!(
            "visual check: {ok} succeeded, {failed} failed"
        )),
        _ => {}
    }
    if let Some(audit) = &summary.requirements_audit {
        lines.push(format!("requirements audit: {}", audit.label()));
    }
    // A review names the repository it inventoried and how much of the
    // relevant code it actually read (file_read line ranges, measured).
    if let Some(coverage) = &summary.review_coverage {
        lines.push(format!("review inventory: {}", coverage.inventory));
        lines.push(coverage.line.clone());
        if coverage.findings_recorded > 0 {
            lines.push(format!(
                "findings recorded while reading: {}",
                coverage.findings_recorded
            ));
        }
    }
    // The citation result appears ONCE: the warning note when the answer is
    // not fully grounded (it carries the unverified count, the breakdown and
    // why it was not corrected), otherwise the "Grounding:" line. Printing
    // both, plus the note in the outcome line and the banner evidence, said
    // the same thing four times (0.9.1).
    if let Some(grounding) = &summary.grounding {
        match grounding.warning_note() {
            Some(note) => {
                lines.push(note);
                for problem in grounding.problems.iter().take(5) {
                    lines.push(format!("  - {problem}"));
                }
            }
            None => lines.push(grounding.grounding_line()),
        }
    }
    if let Some(failures) = summary.context_summaries_disabled_after {
        lines.push(format!(
            "context summaries: disabled after {failures} failed summary calls \
             (result compaction / hard compression used instead)"
        ));
    }
    if let Some(failures) = summary.reflection_disabled_after {
        lines.push(format!(
            "reflection: disabled after {failures} failed reflection calls \
             (the task continued without periodic self-reflection)"
        ));
    }
    if let Some(failures) = summary.synthesis_disabled_after {
        lines.push(format!(
            "synthesis: disabled after {failures} failed synthesis calls \
             (the task continued without answer synthesis)"
        ));
    }
    if !summary.workloads.is_empty() {
        lines.push("workload quotas:".to_string());
        lines.extend(summary.workloads.iter().map(|l| format!("  {l}")));
    }
    let cost = summary
        .cost_usd
        .map(|c| {
            if summary.cost_complete {
                format!(", cost ${c:.4}")
            } else {
                format!(", known cost ${c:.4} (incomplete billing)")
            }
        })
        .unwrap_or_default();
    let token_note = if summary.token_accounting_complete {
        ""
    } else {
        " (partial provider token accounting — total_tokens unreported or estimated)"
    };
    lines.push(format!(
        "tokens: {} total{cost}{token_note}",
        summary.total_tokens
    ));
    if summary.cost_usd.is_none() {
        // The endpoint never reported a cost (self-hosted / free): say that
        // once, instead of "billing incomplete", which implied some billing
        // was missing (UX field test, 0.9.0).
        lines.push("cost: not reported by this endpoint".to_string());
    } else if !summary.cost_complete {
        lines.push(format!("billing incomplete: {} attempts without reported cost; restored or estimated usage may also lack billing provenance", summary.unmetered_attempts));
    }
    if let Some(ref savings) = summary.openrouter_savings {
        lines.push(savings.clone());
    }
    if let Some(latency) = &summary.call_latency {
        let slowest = latency
            .slowest
            .as_ref()
            .map(|s| {
                format!(
                    ", slowest {:.1}s ({}, {})",
                    s.elapsed_ms as f64 / 1000.0,
                    s.model,
                    s.path
                )
            })
            .unwrap_or_default();
        lines.push(format!(
            "model latency: {} calls, {:.1}s total{}",
            latency.call_count,
            latency.total_ms as f64 / 1000.0,
            slowest
        ));
    }
    lines.join("\n")
}

/// The run's active bounds, e.g. `bounds: iterations 400 · no wall/token/cost
/// budget set`. Token, wall-clock and cost budgets default to unset, so by
/// default a task is bounded only by its iteration cap; the summary says so
/// instead of leaving it implied. Shown in `--verbose` and whenever the run
/// hit the iteration cap (when the bound decided the outcome); `None`
/// otherwise. The defaults are unchanged — that is a maintainer decision.
fn run_bounds_line(summary: &crate::agent::RunSummary, verbose: bool) -> Option<String> {
    let cost_note = cost_budget_enforcement_note(summary);
    // A cost budget the run could not (fully) enforce is always named: the
    // user set a limit and must not assume it held (AGENTS.md Rule 3).
    if !verbose && !summary.hit_iteration_cap && cost_note.is_none() {
        return None;
    }
    let budgets = &summary.budgets;
    let mut parts = vec![format!("iterations {}", summary.max_iterations)];
    let mut unset: Vec<&str> = Vec::new();
    match budgets.max_wall_secs {
        Some(secs) => parts.push(format!("wall {secs}s")),
        None => unset.push("wall"),
    }
    match budgets.max_budget_tokens {
        Some(tokens) => parts.push(format!("tokens {tokens}")),
        None => unset.push("token"),
    }
    match budgets.max_cost_usd {
        Some(cost) => match cost_note {
            Some(note) => parts.push(format!("cost ${cost:.2} ({note})")),
            None => parts.push(format!("cost ${cost:.2}")),
        },
        None => unset.push("cost"),
    }
    if !unset.is_empty() {
        parts.push(format!("no {} budget set", unset.join("/")));
    }
    Some(format!("bounds: {}", parts.join(" · ")))
}

/// Why a configured `max_cost_usd` could not be (fully) enforced: the
/// enforcer only sees provider-reported cost, and nothing is estimated for
/// calls that reported none. `None` when no cost budget is set or every
/// call's cost was reported.
fn cost_budget_enforcement_note(summary: &crate::agent::RunSummary) -> Option<String> {
    summary.budgets.max_cost_usd?;
    if summary.cost_complete {
        return None;
    }
    Some(match summary.cost_usd {
        Some(_) if summary.unmetered_attempts > 0 => format!(
            "enforced on reported cost only: {} call(s) reported no cost",
            summary.unmetered_attempts
        ),
        Some(_) => "enforced on reported cost only: billing incomplete".to_string(),
        None => "NOT enforced: the provider reported no cost".to_string(),
    })
}

fn take_prefix_chars(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

fn local_test_command(pattern: &str) -> Result<Vec<String>> {
    let args = match pattern {
        "all" => vec!["test".to_string(), "--all-targets".to_string()],
        "unit" => vec!["test".to_string(), "--test".to_string(), "unit".to_string()],
        "integration" => vec![
            "test".to_string(),
            "--features".to_string(),
            "integration".to_string(),
            "--test".to_string(),
            "integration".to_string(),
        ],
        "e2e" => vec![
            "test".to_string(),
            "--all-targets".to_string(),
            "e2e".to_string(),
        ],
        "workflow" => vec![
            "test".to_string(),
            "--all-targets".to_string(),
            "workflow".to_string(),
        ],
        other if !other.trim().is_empty() => vec![
            "test".to_string(),
            "--all-targets".to_string(),
            other.to_string(),
        ],
        _ => anyhow::bail!("Test pattern must not be empty"),
    };

    Ok(args)
}

async fn run_local_tests(
    pattern: &str,
    format: &str,
    stream_json_compact: bool,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    if !matches!(format, "json" | "text" | "pretty") {
        anyhow::bail!("Unsupported test output format: {}", format);
    }
    let args = local_test_command(pattern)?;
    let mut cmd = tokio::process::Command::new("cargo");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
    crate::tools::apply_offline_child_env(&mut cmd);
    let output = cmd
        .args(&args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let exit_code = output.status.code().unwrap_or(1);

    match format {
        "json" => {
            let payload = serde_json::json!({
                "command": format!("cargo {}", args.join(" ")),
                "success": output.status.success(),
                "exit_code": exit_code,
                "stdout": stdout,
                "stderr": stderr,
            });
            write_headless_stdout_line(&format_cli_json_payload(&payload, stream_json_compact)?)?;
            *json_stdout_emitted = true;
        }
        "text" | "pretty" => {
            if !stdout.trim().is_empty() {
                print!("{stdout}");
            }
            if !stderr.trim().is_empty() {
                eprint!("{stderr}");
            }
        }
        other => anyhow::bail!("Unsupported test output format: {}", other),
    }

    if !output.status.success() {
        if format == "json" {
            crate::mark_failure_reported();
        }
        anyhow::bail!("Test command failed with exit code {}", exit_code);
    }

    Ok(())
}

/// The `(key, value, source)` rows `selfware config show` prints: the core
/// endpoint/model fields and EVERY field a model profile can apply, each
/// with its provenance.
pub(crate) fn config_show_rows(
    config: &Config,
) -> Vec<(String, String, crate::config::ConfigSource)> {
    let mut rows: Vec<(String, String, crate::config::ConfigSource)> = Vec::new();

    rows.push((
        "endpoint".to_string(),
        crate::config::redact_endpoint(&config.endpoint),
        config.source_of("endpoint"),
    ));
    rows.push((
        "model".to_string(),
        config.model.clone(),
        config.source_of("model"),
    ));
    rows.push((
        "temperature".to_string(),
        format!("{}", config.temperature),
        config.source_of("temperature"),
    ));
    rows.push((
        "max_tokens".to_string(),
        format!("{}", config.max_tokens),
        config.source_of("max_tokens"),
    ));
    rows.push((
        "context_length".to_string(),
        format!("{}", config.context_length),
        config.source_of("context_length"),
    ));

    rows.push((
        "agent.native_function_calling".to_string(),
        format!("{}", config.agent.native_function_calling),
        config.source_of("agent.native_function_calling"),
    ));
    rows.push((
        "agent.streaming".to_string(),
        format!("{}", config.agent.streaming),
        config.source_of("agent.streaming"),
    ));
    rows.push((
        "agent.max_iterations".to_string(),
        format!("{}", config.agent.max_iterations),
        config.source_of("agent.max_iterations"),
    ));
    rows.push((
        "agent.step_timeout_secs".to_string(),
        format!("{}", config.agent.step_timeout_secs),
        config.source_of("agent.step_timeout_secs"),
    ));
    // Every profile-applied field has a row (N2 Rule-5 sweep): the per-call
    // cap — including its `[profile: qwen38, scaled for max_tokens=N]`
    // provenance — and the concurrency pins were applied but never shown.
    rows.push((
        "agent.max_call_secs".to_string(),
        match config.agent.max_call_secs {
            Some(secs) if secs > 0 => format!("{secs}"),
            _ => "none (uncapped)".to_string(),
        },
        config.source_of("agent.max_call_secs"),
    ));
    rows.push((
        "concurrency.max_streams".to_string(),
        format!("{}", config.concurrency.max_streams),
        config.source_of("concurrency.max_streams"),
    ));
    rows.push((
        "concurrency.max_global".to_string(),
        format!("{}", config.concurrency.max_global),
        config.source_of("concurrency.max_global"),
    ));
    rows.push((
        "agent.context_content_ratio".to_string(),
        match config.agent.context_growth_p99_tokens {
            Some(growth) => format!(
                "{:.4} (derived: 1 - {growth} p99 growth / history budget)",
                config.effective_context_content_ratio()
            ),
            None => format!("{}", config.agent.context_content_ratio),
        },
        config.source_of("agent.context_content_ratio"),
    ));
    // Per-workload turn quotas: one row per field that is set (profile or
    // user), so a profile-applied quota is never invisible.
    for kind in crate::config::TurnWorkload::ALL {
        let q = config.workloads.get(kind);
        if let Some(on) = q.enable_thinking {
            let key = format!("workloads.{kind}.enable_thinking");
            let source = config.source_of(&key);
            rows.push((key, format!("{on}"), source));
        }
        if let Some(n) = q.max_tokens {
            let key = format!("workloads.{kind}.max_tokens");
            let source = config.source_of(&key);
            rows.push((key, format!("{n}"), source));
        }
    }

    if let Some(extra) = &config.extra_body {
        // Shown through the shared config redaction: an `[extra_body.headers]`
        // credential or a secret-named key never prints in the clear.
        let mut view = serde_json::Value::Object(extra.clone());
        crate::config::model::redact_config_secrets(&mut view);
        let extra = view.as_object().cloned().unwrap_or_default();
        let mut keys: Vec<&String> = extra.keys().collect();
        keys.sort();
        for k in keys {
            let key = format!("extra_body.{}", k);
            let val = match extra.get(k) {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => String::new(),
            };
            let source = config.source_of(&key);
            rows.push((key, val, source));
        }
    }
    rows
}

/// Render the effective configuration with provenance annotations.
///
/// Mirrors `selfware config show`. Each row is `key = value [source]`,
/// formatted into aligned columns for readability.
#[cfg(test)]
pub(crate) fn config_show(config: &Config, json: bool) -> Result<()> {
    config_show_formatted(config, json, false)
}

pub(crate) fn config_show_formatted(config: &Config, json: bool, stream_json: bool) -> Result<()> {
    let rows = config_show_rows(config);

    if json {
        let entries: Vec<serde_json::Value> = rows
            .iter()
            .map(|(k, v, src)| {
                serde_json::json!({
                    "key": k,
                    "value": v,
                    "source": src.label(),
                })
            })
            .collect();
        let payload = serde_json::json!({ "config": entries });
        println!(
            "{}",
            format_cli_json_payload(&payload, stream_json)
                .map_err(|e| anyhow::anyhow!("failed to serialize config: {}", e))?
        );
        return Ok(());
    }

    let key_w = rows.iter().map(|(k, _, _)| k.len()).max().unwrap_or(0);
    let val_w = rows.iter().map(|(_, v, _)| v.len()).max().unwrap_or(0);

    println!("Effective configuration (selfware config show)");
    println!();
    for (k, v, src) in &rows {
        println!(
            "  {:<kw$} = {:<vw$}  [{}]",
            k,
            v,
            src.label(),
            kw = key_w,
            vw = val_w
        );
    }

    Ok(())
}

/// Resolve a `run` invocation's task text: `--preset <id>` renders the evolve
/// preset's task + invariants; otherwise the positional task is used.
fn resolve_preset_task(preset: Option<String>, task: Option<String>) -> Result<String> {
    match (preset, task) {
        (Some(id), _) => {
            let p = crate::evolve::presets::preset(&id).ok_or_else(|| {
                let known: Vec<String> = crate::evolve::presets::presets()
                    .into_iter()
                    .map(|p| p.id.to_string())
                    .collect();
                anyhow::anyhow!("unknown preset '{id}' (available: {})", known.join(", "))
            })?;
            Ok(crate::evolve::presets::render_prompt(&p))
        }
        (None, Some(task)) => Ok(task),
        (None, None) => anyhow::bail!("a task or --preset <id> is required"),
    }
}

/// Classify an `ensure_model` error returned during `selfware init --with-boot-assistant`
/// so download, network, offline-egress, or integrity failures never inherit `"config"`
/// context text that would misclassify them as `EXIT_CONFIG_ERROR` (`2`).
pub(crate) fn classify_boot_assistant_provision_error(e: anyhow::Error) -> anyhow::Error {
    const PROVISION_CTX: &str = "init --with-boot-assistant failed to provision boot-assistant model (selfware.toml was written; retry model download with `selfware boot --chat`)";

    let has_typed_cause = e.chain().any(|cause| {
        cause
            .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
            .is_some()
            || cause
                .downcast_ref::<crate::errors::SelfwareError>()
                .is_some()
            || cause.downcast_ref::<crate::errors::SafetyError>().is_some()
            || cause.downcast_ref::<crate::errors::ApiError>().is_some()
            || cause.downcast_ref::<reqwest::Error>().is_some()
    });
    if has_typed_cause {
        return e.context(PROVISION_CTX);
    }

    let detail = format!("{e:#}");
    let lower = detail.to_ascii_lowercase();
    if lower.contains("offline_egress_blocked")
        || lower.contains("refusing symlinked")
        || lower.contains("refusing non-regular")
        || lower.contains("refusing unverified")
        || lower.contains("refusing unknown unverified")
        || lower.contains("refusing unsafe")
        || lower.contains("refusing download url")
        || lower.contains("refusing insecure")
    {
        return anyhow::Error::new(crate::errors::SelfwareError::Safety(
            crate::errors::SafetyError::BlockedCommand {
                command: "init --with-boot-assistant".to_string(),
                reason: detail,
            },
        ))
        .context(PROVISION_CTX);
    }

    if lower.contains("starting model download")
        || lower.contains("reading model download")
        || lower.contains("download failed")
        || lower.contains("http ")
        || lower.contains("connection refused")
        || lower.contains("dns")
        || lower.contains("timed out")
    {
        return anyhow::Error::new(crate::errors::ApiError::Network(detail)).context(PROVISION_CTX);
    }

    e.context(PROVISION_CTX)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
mod tui_teardown_tests {
    use super::tui_session_teardown_backstop;
    use std::time::Duration;

    #[test]
    fn tui_session_teardown_backstop_exceeds_per_resource_polite_and_force_grace() {
        // Default 10s deadline + 3s force_grace = 13s for one resource; backstop is (10 + 4) * 1 + 2 = 16s.
        let one_default = tui_session_teardown_backstop(10, 1);
        assert_eq!(one_default, Duration::from_secs(16));
        assert!(one_default > Duration::from_secs(13));

        // Zero live resources still reserves at least 1 resource slot (`max(1)`) -> 16s.
        assert_eq!(
            tui_session_teardown_backstop(10, 0),
            Duration::from_secs(16)
        );

        // 3 sequential resources at 10s deadline may legitimately take up to 3 * 13s = 39s; backstop is 44s.
        let three_default = tui_session_teardown_backstop(10, 3);
        assert_eq!(three_default, Duration::from_secs(44));
        assert!(three_default > Duration::from_secs(39));
    }
}

#[cfg(test)]
mod rollback_and_probe_tests {
    use super::{format_rollback_stash_outcome, probe_status_endpoint};
    use crate::config::Config;

    #[test]
    fn rollback_stash_reports_failure_and_empty_worktree_honestly() {
        let failed_empty = format_rollback_stash_outcome(false, Some(128), "", "");
        assert!(failed_empty.contains("failed"));
        assert!(failed_empty.contains("no stash created"));
        assert!(!failed_empty.contains("git stash pop"));

        let failed_stderr =
            format_rollback_stash_outcome(false, Some(128), "", "fatal: not a git repository");
        assert!(failed_stderr.contains("fatal: not a git repository"));
        assert!(!failed_stderr.contains("git stash pop"));

        let nothing_saved =
            format_rollback_stash_outcome(true, Some(0), "No local changes to save\n", "");
        assert!(nothing_saved.contains("no stash created"));
        assert!(!nothing_saved.contains("git stash pop"));

        let created = format_rollback_stash_outcome(
            true,
            Some(0),
            "Saved working directory and index state On main: selfware-tui-rollback\n",
            "",
        );
        assert!(created.contains("includes untracked worktree files via `-u`"));
        assert!(created.contains("`!git stash pop`"));
    }

    #[tokio::test]
    async fn probe_status_endpoint_does_not_follow_redirects() {
        use axum::{response::Redirect, routing::get, Router};

        let app = Router::new()
            .route(
                "/v1/models",
                get(|| async { Redirect::temporary("http://127.0.0.1:1/leaked") }),
            )
            .route("/leaked", get(|| async { "ok" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let cfg = Config {
            endpoint: format!("http://{addr}/v1"),
            api_key: Some(crate::config::RedactedString::new("secret-probe-token")),
            ..Config::default()
        };
        let (reachable, detail) = probe_status_endpoint(&cfg).await;
        assert!(
            !reachable,
            "redirect from /models must not be followed as Connected: {detail}"
        );
        assert!(detail.contains("307"), "expected 307 status, got: {detail}");
    }

    #[test]
    fn cli_parses_sandbox_allow_destructive_and_unattended_flags() {
        use clap::Parser;
        let parsed = super::Cli::try_parse_from([
            "selfware",
            "--yolo",
            "--sandbox",
            "--sandbox-image",
            "rust:1.85-slim",
            "--allow-destructive",
            "--unattended",
            "-p",
            "run long autonomous benchmark",
        ])
        .expect("CLI must accept autonomous/sandbox flags");
        assert!(parsed.yolo);
        assert!(parsed.sandbox);
        assert_eq!(parsed.sandbox_image.as_deref(), Some("rust:1.85-slim"));
        assert!(parsed.allow_destructive);
        assert!(parsed.unattended);
    }

    #[test]
    fn classify_preflight_endpoint_diagnostic_reports_honest_error_kind_and_never_root_cause_healthy(
    ) {
        use crate::boot::env_doctor::{EndpointDiagnostic, EndpointFailureClass};

        let make_diag = |reachable: bool, failure_class: EndpointFailureClass, detail: &str| {
            EndpointDiagnostic {
                endpoint: "http://127.0.0.1:8787/v1".to_string(),
                reachable,
                failure_class,
                http_status: reachable.then_some(200),
                served_models: Vec::new(),
                latency_ms: Some(4),
                detail: detail.to_string(),
                remediation: None,
            }
        };

        let stub = make_diag(true, EndpointFailureClass::StubNotNeural, "stub server");
        assert_eq!(
            super::classify_preflight_endpoint_diagnostic(&stub),
            ("endpoint_stub_not_neural", "stub_not_neural")
        );

        let auth = make_diag(true, EndpointFailureClass::AuthUnauthorized, "HTTP 401");
        assert_eq!(
            super::classify_preflight_endpoint_diagnostic(&auth),
            ("endpoint_auth_error", "auth_unauthorized")
        );

        let mismatch = make_diag(true, EndpointFailureClass::ModelMismatch, "missing model");
        assert_eq!(
            super::classify_preflight_endpoint_diagnostic(&mismatch),
            ("endpoint_model_mismatch", "model_mismatch")
        );

        let refused = make_diag(false, EndpointFailureClass::ConnectionRefused, "refused");
        assert_eq!(
            super::classify_preflight_endpoint_diagnostic(&refused),
            ("endpoint_unreachable", "connection_refused")
        );

        let healthy = make_diag(
            true,
            EndpointFailureClass::Healthy,
            "Endpoint healthy (1 model(s) served).",
        );
        assert_eq!(
            super::classify_preflight_endpoint_diagnostic(&healthy),
            ("endpoint_preflight_failed", "transient_preflight_failure")
        );
        let err_text = super::format_preflight_endpoint_error(&"initial timeout", &healthy);
        assert!(
            !err_text.contains("Root cause: healthy"),
            "must never emit contradictory Root cause: healthy: {err_text}"
        );
        assert!(
            err_text.contains("transient_preflight_failure"),
            "{err_text}"
        );
    }

    #[test]
    fn expand_attachments_measures_full_attached_file_wrapper_and_omits_overflow_blocks() {
        use crate::token_count::estimate_content_tokens;

        let temp = tempfile::tempdir().expect("tempdir");
        for name in ["first.rs", "second.rs", "third.rs"] {
            let body: String = (1..=120)
                .map(|i| format!("pub fn helper_{i:03}() -> usize {{ {i} }}\n"))
                .collect();
            std::fs::write(temp.path().join(name), body).expect("write source");
        }

        // Tiny budget (12 tokens) that cannot hold even a single 0-line `<attached-file>` wrapper:
        // must omit all blocks rather than emitting unmeasured wrappers past max_tokens!
        let none_fit = super::expand_attachments_in_root(
            "@first.rs @second.rs",
            temp.path(),
            &crate::config::SafetyConfig::default(),
            12,
        );
        assert!(
            none_fit.is_empty(),
            "budget smaller than 0-line wrapper must emit 0 attachments, got {none_fit:?}"
        );

        // Tight budget (90 tokens) with 3 large files: first file fits (truncated with wrapper + footer),
        // remaining budget cannot fit second/third wrappers so they are omitted and total rendered <= 90!
        let max_tokens = 90;
        let fitted = super::expand_attachments_in_root(
            "@first.rs @second.rs @third.rs",
            temp.path(),
            &crate::config::SafetyConfig::default(),
            max_tokens,
        );
        assert_eq!(
            fitted.len(),
            1,
            "overflowing trailing attachments must be omitted once remaining_tokens cannot hold wrapper: {fitted:?}"
        );
        let rendered = super::render_attachments(&fitted);
        let measured = estimate_content_tokens(&rendered);
        assert!(
            measured <= max_tokens,
            "full rendered `<attached-file>` block ({measured} tokens) exceeded max_tokens ({max_tokens}):\n{rendered}"
        );
    }

    #[test]
    fn render_graph_output_reports_partial_cycles_truncation_and_omitted_nodes_across_all_formats()
    {
        use super::GraphFormat;
        use crate::analysis::workspace_graph::WorkspaceGraphSummary;

        let all_formats = [
            GraphFormat::Ascii,
            GraphFormat::Mermaid,
            GraphFormat::Dot,
            GraphFormat::Json,
            GraphFormat::Plantuml,
        ];

        let complete = WorkspaceGraphSummary {
            node_count: 10,
            edge_count: 12,
            file_count: 3,
            function_count: 5,
            type_count: 2,
            import_edges: 4,
            dependency_edges: 3,
            contains_edges: 5,
            cycle_count: 2,
            cycles_partial: false,
            focus_matched: true,
            truncated: false,
            omitted_nodes: 0,
        };
        for fmt in all_formats {
            let out = super::render_graph_output("demo", None, &complete, fmt, "BODY");
            assert!(out.contains("Cycles: 2\n"), "{fmt:?}: {out}");
            assert!(
                !out.contains("Warning: incomplete graph output"),
                "{fmt:?}: {out}"
            );
        }

        let partial_cycles = WorkspaceGraphSummary {
            cycle_count: 1000,
            cycles_partial: true,
            ..complete.clone()
        };
        for fmt in all_formats {
            let out = super::render_graph_output("demo", None, &partial_cycles, fmt, "BODY");
            assert!(
                out.contains("Cycles: >=1000 (partial, cycle cap reached)"),
                "must never present capped cycle count as exact ({fmt:?}):\n{out}"
            );
            assert!(
                !out.contains("Cycles: 1000\n"),
                "exact cycle count forbidden when cycles_partial=true ({fmt:?}):\n{out}"
            );
            assert!(
                out.contains("cycles_partial: true") && out.contains("omitted_nodes: 0"),
                "status line must appear for every GraphFormat ({fmt:?}):\n{out}"
            );
        }

        let truncated_and_partial = WorkspaceGraphSummary {
            truncated: true,
            omitted_nodes: 7,
            cycle_count: 1000,
            cycles_partial: true,
            ..complete
        };
        for fmt in all_formats {
            let out = super::render_graph_output(
                "demo",
                Some("missing_sym"),
                &WorkspaceGraphSummary {
                    focus_matched: false,
                    ..truncated_and_partial.clone()
                },
                fmt,
                "BODY",
            );
            assert!(
                out.contains("truncated: true")
                    && out.contains("omitted_nodes: 7")
                    && out.contains("cycles_partial: true")
                    && out.contains("Cycles: >=1000 (partial, cycle cap reached)"),
                "every GraphFormat ({fmt:?}) must surface truncated, omitted_nodes, and cycles_partial:\n{out}"
            );
        }
    }

    #[test]
    fn apply_scouted_endpoint_to_config_isolates_credentials_and_preserves_provenance() {
        let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_LOCAL_API_KEY",
            "SELFWARE_MODEL",
            "HF_TOKEN",
            "HUGGING_FACE_HUB_TOKEN",
        ]);
        std::env::remove_var("SELFWARE_LOCAL_API_KEY");
        std::env::remove_var("SELFWARE_MODEL");
        std::env::remove_var("HF_TOKEN");
        std::env::remove_var("HUGGING_FACE_HUB_TOKEN");

        let mut cfg = Config {
            endpoint: "https://api.hosted.example/v1".to_string(),
            model: "hosted-model".to_string(),
            api_key: Some(crate::config::RedactedString::new(
                "sk-hosted-must-not-leak",
            )),
            context_length: 131_072,
            ..Config::default()
        };
        cfg.sources.set(
            "context_length",
            crate::config::ConfigSource::ConfigFile(std::path::PathBuf::from("selfware.toml")),
        );

        let unknown_ctx_scout = crate::boot::endpoint_scout::ScoutedEndpoint {
            provider: "Env (SELFWARE_FALLBACK_ENDPOINT)".to_string(),
            endpoint: "http://127.0.0.1:43210/v1".to_string(),
            model: "functiongemma-270m-it".to_string(),
            context_length: None,
            latency_ms: 4,
            profile_name: None,
            health_verified: true,
        };
        super::apply_scouted_endpoint_to_config(&mut cfg, &unknown_ctx_scout);

        assert_eq!(cfg.endpoint, "http://127.0.0.1:43210/v1");
        assert_eq!(cfg.model, "functiongemma-270m-it");
        assert!(
            cfg.api_key.is_none(),
            "dead primary endpoint API key must never leak onto rescued local endpoint"
        );
        assert_eq!(
            cfg.context_length,
            crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH
        );
        assert_eq!(
            cfg.sources.get("context_length"),
            Some(&crate::config::ConfigSource::Default)
        );
        assert_eq!(
            cfg.sources.get("endpoint"),
            Some(&crate::config::ConfigSource::AutoConfig)
        );
    }

    fn base_test_run_summary() -> crate::agent::RunSummary {
        crate::agent::RunSummary {
            iterations: 3,
            turns: 4,
            max_iterations: 16,
            budget_extended: false,
            files_changed: Vec::new(),
            verification: None,
            verification_checks: Vec::new(),
            verification_informational: false,
            readback_verified_satisfies_contract: false,
            preexisting_failures: Vec::new(),
            vision_calls: None,
            total_tokens: 1_024,
            token_accounting_complete: true,
            cost_usd: None,
            cost_complete: true,
            unmetered_attempts: 0,
            call_latency: None,
            requirements_audit: None,
            grounding: None,
            context_summaries_disabled_after: None,
            reflection_disabled_after: None,
            synthesis_disabled_after: None,
            budgets: crate::agent::RunBudgets::default(),
            hit_iteration_cap: false,
            resources: None,
            paused: None,
            edited_task: None,
            finish_stall_outcome: None,
            finish_stall_detail: None,
            done_check: None,
            review_coverage: None,
            workloads: Vec::new(),
            openrouter_savings: None,
        }
    }

    #[test]
    fn render_run_summary_withholds_bare_completed_when_verification_not_performed_on_edits() {
        let mut summary = base_test_run_summary();
        summary.files_changed = vec!["src/lib.rs".to_string()];
        summary.verification = None;

        let rendered = super::render_run_summary(&summary, None);
        assert!(
            !rendered.lines().any(|l| l == "outcome: completed"),
            "edits without verification must never print bare 'outcome: completed': {rendered}"
        );
        assert!(
            rendered.contains(
                "outcome: completed — edits landed, but verification NOT PERFORMED (no check ran on the final tree)"
            ),
            "expected VERIFICATION_NOT_PERFORMED_NOTE outcome wording, got: {rendered}"
        );
        assert!(
            rendered.contains("verification: not performed"),
            "{rendered}"
        );
    }

    #[test]
    fn render_run_summary_withholds_bare_completed_when_citations_not_checked() {
        let mut summary = base_test_run_summary();
        summary.grounding = Some(crate::agent::citation_check::GroundingStatus {
            code_report: true,
            total: 0,
            citations_requested: false,
            ..Default::default()
        });
        assert!(summary
            .grounding
            .as_ref()
            .and_then(|g| g.info_note())
            .is_some_and(|n| n.contains(crate::agent::citation_check::CITATIONS_NOT_CHECKED_INFO)));

        let rendered = super::render_run_summary(&summary, None);
        assert!(
            !rendered.lines().any(|l| l == "outcome: completed"),
            "uncited unrequested code report must never print bare 'outcome: completed': {rendered}"
        );
        assert!(
            rendered.contains(
                "outcome: completed — the answer was not checked against the files (no citations were requested)"
            ),
            "expected CITATIONS_NOT_CHECKED_INFO outcome wording, got: {rendered}"
        );

        // Also verify fallback FailureMode caveat propagation when files_changed is empty.
        let shell_edit_summary = base_test_run_summary();
        let caveated = super::render_run_summary_for_with_caveat(
            &shell_edit_summary,
            crate::errors::RunEnd::Completed,
            None,
            Some("edits landed, but verification NOT PERFORMED — no check ran on the final tree"),
        );
        assert!(
            !caveated.lines().any(|l| l == "outcome: completed"),
            "{caveated}"
        );
        assert!(
            caveated.contains("outcome: completed — edits landed, but verification NOT PERFORMED"),
            "{caveated}"
        );
    }

    #[tokio::test]
    async fn build_session_result_emits_completed_only_when_is_clean_success() {
        use crate::agent::failure_mode::{
            FailureKind, FailureMode, VERIFICATION_NOT_PERFORMED_NOTE,
        };

        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = crate::agent::Agent::new(cfg).await.unwrap();
        let ok: anyhow::Result<()> = Ok(());

        // 1. No classified verdict yet -> not clean -> completed_with_caveat.
        let unverified_none = super::build_session_result(
            &agent,
            &ok,
            10,
            None,
            &super::headless::PatchBaseline::none(),
        );
        assert_eq!(unverified_none.outcome, "completed_with_caveat");

        // 2. Caveated exit-0 run (verification NOT PERFORMED) -> completed_with_caveat.
        let caveated_fm = FailureMode {
            kind: FailureKind::Success,
            evidence: format!("1 edit; {VERIFICATION_NOT_PERFORMED_NOTE}"),
            advice: "run tests".to_string(),
            restored_files: Vec::new(),
        };
        assert!(!caveated_fm.is_clean_success());
        agent.set_last_run_failure_mode_for_test(Some(caveated_fm));
        let caveated_res = super::build_session_result(
            &agent,
            &ok,
            10,
            None,
            &super::headless::PatchBaseline::none(),
        );
        assert_eq!(caveated_res.outcome, "completed_with_caveat");
        assert_eq!(caveated_res.exit_status, 0);

        // 3. Clean exit-0 run (`is_clean_success() == true`) -> completed.
        let clean_fm = FailureMode {
            kind: FailureKind::Success,
            evidence: "1 edit; verification passed".to_string(),
            advice: "-".to_string(),
            restored_files: Vec::new(),
        };
        assert!(clean_fm.is_clean_success());
        agent.set_last_run_failure_mode_for_test(Some(clean_fm));
        let clean_res = super::build_session_result(
            &agent,
            &ok,
            10,
            None,
            &super::headless::PatchBaseline::none(),
        );
        assert_eq!(clean_res.outcome, "completed");
        assert_eq!(clean_res.exit_status, 0);
    }

    #[tokio::test]
    async fn tui_session_exit_summary_tracks_no_run_failed_caveated_and_clean_outcomes() {
        use crate::agent::failure_mode::{
            FailureKind, FailureMode, VERIFICATION_NOT_PERFORMED_NOTE,
        };

        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = crate::agent::Agent::new(cfg).await.unwrap();

        // 1. No run executed in TUI session -> skip printing synthetic summary.
        assert!(
            super::render_tui_session_exit_summary(&agent, None).is_none(),
            "must not emit synthetic outcome: completed when no run executed"
        );

        // 2. Failed run -> prints classified failed outcome with failure reason.
        let failed_res: anyhow::Result<()> = Err(anyhow::anyhow!("max iterations exceeded"));
        let failed_outcome = super::TuiLastRunOutcome::from_run_result(&failed_res);
        let failed_rendered = super::render_tui_session_exit_summary(&agent, Some(&failed_outcome))
            .expect("failed run renders summary");
        assert!(
            failed_rendered.contains("outcome: failed — max iterations exceeded"),
            "expected failed outcome line, got: {failed_rendered}"
        );
        assert!(
            !failed_rendered.lines().any(|l| l == "outcome: completed"),
            "{failed_rendered}"
        );

        // 3. Genuine SIGINT interrupt -> prints interrupted outcome; non-SIGINT cancel -> failed.
        let interrupted_res: anyhow::Result<()> =
            Err(crate::errors::SelfwareError::Interrupted.into());
        let interrupted_outcome = super::TuiLastRunOutcome::from_run_result(&interrupted_res);
        let interrupted_rendered =
            super::render_tui_session_exit_summary(&agent, Some(&interrupted_outcome))
                .expect("interrupted run renders summary");
        assert!(
            interrupted_rendered.contains("outcome: interrupted"),
            "expected interrupted outcome line, got: {interrupted_rendered}"
        );
        let non_sigint_cancel_res: anyhow::Result<()> =
            Err(crate::errors::AgentError::Cancelled.into());
        let non_sigint_cancel_outcome =
            super::TuiLastRunOutcome::from_run_result(&non_sigint_cancel_res);
        let non_sigint_rendered =
            super::render_tui_session_exit_summary(&agent, Some(&non_sigint_cancel_outcome))
                .expect("non-SIGINT cancel renders summary");
        assert!(
            non_sigint_rendered.contains("outcome: failed"),
            "non-SIGINT cancel must render outcome: failed, got: {non_sigint_rendered}"
        );

        // 4. Unclassified Ok(()) run -> never bare `outcome: completed`.
        let ok_res: anyhow::Result<()> = Ok(());
        let ok_outcome = super::TuiLastRunOutcome::from_run_result(&ok_res);
        let unclassified_rendered =
            super::render_tui_session_exit_summary(&agent, Some(&ok_outcome))
                .expect("unclassified run renders summary");
        assert!(
            !unclassified_rendered
                .lines()
                .any(|l| l == "outcome: completed"),
            "{unclassified_rendered}"
        );

        // 5. Caveated Ok(()) run -> carries `agent_nonfailure_caveat`.
        let caveated_fm = FailureMode {
            kind: FailureKind::Success,
            evidence: format!("1 edit; {VERIFICATION_NOT_PERFORMED_NOTE}"),
            advice: "run tests".to_string(),
            restored_files: Vec::new(),
        };
        agent.set_last_run_failure_mode_for_test(Some(caveated_fm));
        let caveated_rendered = super::render_tui_session_exit_summary(&agent, Some(&ok_outcome))
            .expect("caveated run renders summary");
        assert!(
            caveated_rendered.contains("outcome: completed —")
                && caveated_rendered.contains("verification NOT PERFORMED"),
            "{caveated_rendered}"
        );

        // 6. Clean `is_clean_success()` Ok(()) run -> `outcome: completed`.
        let clean_fm = FailureMode {
            kind: FailureKind::Success,
            evidence: "1 edit; verification passed".to_string(),
            advice: "-".to_string(),
            restored_files: Vec::new(),
        };
        agent.set_last_run_failure_mode_for_test(Some(clean_fm));
        let clean_rendered = super::render_tui_session_exit_summary(&agent, Some(&ok_outcome))
            .expect("clean run renders summary");
        assert!(
            clean_rendered.lines().any(|l| l == "outcome: completed"),
            "{clean_rendered}"
        );
    }

    #[test]
    fn journal_status_counts_completed_with_caveat_separately_from_clean_completed() {
        use crate::checkpoint::{TaskStatus, TaskSummary};
        use chrono::Utc;

        let make_summary = |id: &str, status: TaskStatus| TaskSummary {
            task_id: id.to_string(),
            task_description: format!("task {id}"),
            original_task_description: None,
            status,
            current_step: 2,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            tool_call_count: 1,
            error_count: 0,
            project_root: None,
        };
        let tasks = vec![
            make_summary("1", TaskStatus::Completed),
            make_summary("2", TaskStatus::CompletedWithCaveat),
            make_summary("3", TaskStatus::CompletedWithCaveat),
            make_summary("4", TaskStatus::InProgress),
            make_summary("5", TaskStatus::Paused),
            make_summary("6", TaskStatus::Failed),
        ];
        let (completed, completed_with_caveat, in_progress) =
            super::summarize_journal_tasks(&tasks);
        assert_eq!(completed, 1);
        assert_eq!(completed_with_caveat, 2);
        assert_eq!(in_progress, 2);
        assert_ne!(
            super::journal_task_status_glyph(&TaskStatus::Completed),
            super::journal_task_status_glyph(&TaskStatus::CompletedWithCaveat)
        );
        assert!(
            super::journal_task_weather_label(&TaskStatus::CompletedWithCaveat).contains("caveat")
        );
    }

    #[tokio::test]
    async fn tui_resume_continues_checkpoint_task_and_keeps_chat_line_only_without_checkpoint() {
        use crate::testing::mock_api::{MockLlmServer, MockResponse};

        // 1. Chat-only resumed state (`current_checkpoint.is_none()`): keeps "continue chatting".
        Box::pin(async {
            let cfg_chat = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
            let mut live_chat = Box::pin(crate::agent::Agent::new(cfg_chat.clone()))
                .await
                .expect("live agent");
            let resumed_chat = Box::pin(crate::agent::Agent::new(cfg_chat))
                .await
                .expect("resumed chat agent");
            assert!(resumed_chat.current_checkpoint.is_none());
            let (chat_lines, chat_cont) = Box::pin(super::finish_tui_resumed_agent(
                &mut live_chat,
                resumed_chat,
                "saved chat",
            ))
            .await;
            assert!(chat_cont.is_none());
            assert_eq!(chat_lines.len(), 1);
            assert!(
                chat_lines[0].contains("resumed 'saved chat'")
                    && chat_lines[0].contains("— continue chatting"),
                "{chat_lines:?}"
            );
        })
        .await;

        // 2. Checkpoint-backed resumed state (`current_checkpoint.is_some()`): runs
        //    `continue_execution` and logs `render_interactive_resume_completion`.
        Box::pin(async {
            let server = MockLlmServer::builder()
                .with_default_response(MockResponse::Text("Completed resumed answer.".to_string()))
                .build()
                .await;
            let cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
            let mut live = Box::pin(crate::agent::Agent::new(cfg.clone()))
                .await
                .expect("live agent");
            let mut resumed = Box::pin(crate::agent::Agent::new(cfg))
                .await
                .expect("resumed task agent");
            let mut cp = crate::session::checkpoint::TaskCheckpoint::new(
                uuid::Uuid::new_v4().to_string(),
                "Summarize this short question".to_string(),
            );
            cp.set_messages(vec![
                crate::api::types::Message::system("You are Selfware."),
                crate::api::types::Message::user("Summarize this short question"),
            ]);
            resumed.current_checkpoint = Some(cp);

            let (task_lines, task_cont) = Box::pin(super::finish_tui_resumed_agent(
                &mut live,
                resumed,
                "Summarize this short question",
            ))
            .await;
            let reqs = server.captured_request_bodies().await;
            server.stop().await;

            assert!(
                task_cont.expect("must invoke continue_execution").is_ok(),
                "resumed checkpoint continuation must succeed"
            );
            assert!(
                !reqs.is_empty(),
                "continue_execution must actually issue the resumed turn"
            );
            assert_eq!(task_lines.len(), 2, "{task_lines:?}");
            assert!(
                task_lines[0].contains("— continuing task"),
                "expected continuing task log line, got: {task_lines:?}"
            );
            assert!(
                task_lines[1].contains("task finished")
                    || task_lines[1].contains("Finished with caveat"),
                "expected render_interactive_resume_completion line, got: {task_lines:?}"
            );
        })
        .await;
    }

    #[test]
    fn audit18_raw_args_and_garden_banner_suppress_on_schemas_json_and_format_json() {
        use clap::Parser;

        assert!(super::raw_args_request_json([
            "selfware",
            "-C",
            ".",
            "tools",
            "--schemas-json"
        ]));
        assert!(super::raw_args_request_json([
            "selfware",
            "-C",
            ".",
            "boot",
            "--schemas-json"
        ]));
        assert!(super::raw_args_request_json([
            "selfware", "-C", ".", "test", "--format", "json"
        ]));
        assert!(!super::raw_args_request_json([
            "selfware",
            "-C",
            ".",
            "graph",
            "--format=json"
        ]));
        assert!(super::raw_args_request_json([
            "selfware",
            "-C",
            ".",
            "graph",
            "--output-format=json"
        ]));
        assert!(!super::raw_args_request_json([
            "selfware", "-C", ".", "test", "--format", "text"
        ]));

        for argv in [
            vec!["selfware", "-C", ".", "tools", "--schemas-json"],
            vec!["selfware", "-C", ".", "boot", "--schemas-json"],
            vec!["selfware", "-C", ".", "test", "--format", "json"],
            vec!["selfware", "-C", ".", "graph", "--format", "json"],
            vec!["selfware", "-C", ".", "mobile", "fleet", "--json"],
            vec!["selfware", "-C", ".", "resources", "reap", "--json"],
            vec!["selfware", "-C", ".", "review", "--json"],
        ] {
            let cli = super::Cli::try_parse_from(&argv).expect("parse cli");
            assert!(
                !super::should_print_garden_banner_for_cli(&cli, false),
                "garden banner must be suppressed for {argv:?}"
            );
        }

        let text_cli = super::Cli::try_parse_from(["selfware", "-C", ".", "review"]).unwrap();
        assert!(super::should_print_garden_banner_for_cli(&text_cli, false));
        assert!(!super::should_print_garden_banner_for_cli(&text_cli, true));
    }

    #[test]
    fn classify_boot_assistant_provision_error_never_returns_config_exit_2() {
        use crate::errors::{
            get_exit_code, EXIT_API_ERROR, EXIT_CONFIG_ERROR, EXIT_ERROR, EXIT_SAFETY_ERROR,
        };

        // 1. Offline refusal -> EXIT_SAFETY_ERROR (5)
        let offline_err = super::classify_boot_assistant_provision_error(anyhow::Error::new(
            crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint(
                "boot_model_download",
                "https://huggingface.co/model.gguf",
            ),
        ));
        assert_eq!(get_exit_code(&offline_err), EXIT_SAFETY_ERROR);
        assert!(!format!("{offline_err:#}")
            .to_ascii_lowercase()
            .contains("config"));

        // 2. Network / HTTP download failure -> EXIT_API_ERROR (4), never EXIT_CONFIG_ERROR (2)
        let http_err = super::classify_boot_assistant_provision_error(
            anyhow::anyhow!("HTTP 502 Bad Gateway").context("starting model download"),
        );
        assert_eq!(get_exit_code(&http_err), EXIT_API_ERROR);
        assert_ne!(get_exit_code(&http_err), EXIT_CONFIG_ERROR);

        // 3. Local SHA-256 or disk failure -> EXIT_ERROR (1), never EXIT_CONFIG_ERROR (2)
        let sha_err = super::classify_boot_assistant_provision_error(anyhow::anyhow!(
            "downloaded boot model failed sha256 verification"
        ));
        assert_eq!(get_exit_code(&sha_err), EXIT_ERROR);
        assert_ne!(get_exit_code(&sha_err), EXIT_CONFIG_ERROR);
    }

    #[test]
    fn cold_offline_fallback_unready_notice_explains_empty_cache_and_provisioning() {
        let _guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_BOOT_DIR",
            "SELFWARE_BOOT_MODEL",
            "SELFWARE_ALLOW_OFFLINE_FALLBACK",
            "SELFWARE_OFFLINE",
        ]);
        let tmp = tempfile::tempdir().expect("tempdir");
        std::env::set_var("SELFWARE_BOOT_DIR", tmp.path());
        std::env::remove_var("SELFWARE_BOOT_MODEL");
        std::env::remove_var("SELFWARE_ALLOW_OFFLINE_FALLBACK");
        std::env::remove_var("SELFWARE_OFFLINE");

        let mut cfg = Config::default();
        // Without `--allow-offline-fallback`, no notice is emitted.
        assert!(super::cold_offline_fallback_unready_notice_with_cache(
            &cfg,
            "connection refused connecting to http://127.0.0.1:8000/v1",
            false,
            tmp.path(),
        )
        .is_none());

        // With explicit `--allow-offline-fallback` provenance, an unreachable primary
        // + empty cache yields an actionable diagnostic naming the cache dir and commands.
        cfg.agent.auto_offline_fallback = true;
        cfg.sources.set(
            "agent.auto_offline_fallback",
            crate::config::ConfigSource::CliArg("--allow-offline-fallback".to_string()),
        );
        let notice = super::cold_offline_fallback_unready_notice_with_cache(
            &cfg,
            "connection refused connecting to http://127.0.0.1:8000/v1",
            false,
            tmp.path(),
        )
        .expect("cold offline fallback with empty cache should emit actionable notice");
        assert!(notice.contains("--allow-offline-fallback"));
        assert!(notice.contains("selfware models download gemma --yes"));
        assert!(notice.contains(&tmp.path().display().to_string()));

        // When a cached GGUF is present, no cold-fallback error notice is emitted.
        assert!(super::cold_offline_fallback_unready_notice_with_cache(
            &cfg,
            "connection refused connecting to http://127.0.0.1:8000/v1",
            true,
            tmp.path(),
        )
        .is_none());

        // Auth/401 errors are not connectivity errors -> no offline-fallback notice.
        assert!(super::cold_offline_fallback_unready_notice_with_cache(
            &cfg,
            "HTTP 401 Unauthorized",
            false,
            tmp.path(),
        )
        .is_none());
    }

    #[tokio::test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "mock TCP server unreliable on Windows CI"
    )]
    async fn p2_3_non_git_session_result_reports_exact_files_changed_and_honest_no_git_baseline() {
        use crate::errors::GIT_BASELINE_UNAVAILABLE;
        use crate::testing::mock_api::{MockLlmServer, MockResponse};

        let _state = crate::test_support::ExecGuard::hold();
        // Create an isolated non-Git workspace directory (no `.git`).
        let dir = tempfile::tempdir().expect("non-git tempdir");
        let file_a = dir.path().join("a.txt");
        let file_b = dir.path().join("b.txt");
        std::fs::write(&file_a, "header = true\ncount = 1\n").unwrap();
        std::fs::write(&file_b, "untouched = true\n").unwrap();
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(dir.path());

        let server = MockLlmServer::builder()
            .with_response(
                r#"<tool>
<name>file_read</name>
<arguments>{"path":"a.txt"}</arguments>
</tool>"#,
            )
            .with_response(
                r#"FILES: a.txt, c.txt
<tool>
<name>file_edit</name>
<arguments>{"path":"a.txt","old_str":"count = 1","new_str":"count = 2"}</arguments>
</tool>
<tool>
<name>file_write</name>
<arguments>{"path":"c.txt","content":"created = 1\n"}</arguments>
</tool>"#,
            )
            .with_response(
                r#"<tool>
<name>file_read</name>
<arguments>{"path":"a.txt"}</arguments>
</tool>
<tool>
<name>file_read</name>
<arguments>{"path":"c.txt"}</arguments>
</tool>"#,
            )
            .with_default_response(MockResponse::Text(
                "Updated a.txt and created c.txt.".to_string(),
            ))
            .build()
            .await;

        let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
        cfg.execution_mode = crate::config::ExecutionMode::AutoEdit;
        cfg.agent.max_iterations = 8;

        let mut agent =
            crate::tools::workspace_root::scope(root.clone(), crate::agent::Agent::new(cfg))
                .await
                .unwrap();
        assert!(
            !agent.git_diff_available(),
            "tempdir outside git must report git_diff_available == false"
        );

        let run_res = crate::tools::workspace_root::scope(
            root,
            agent.run_task("Update count = 1 to count = 2 in a.txt and create c.txt."),
        )
        .await;
        assert!(
            run_res.is_ok(),
            "non-Git edit task must succeed: {run_res:?}"
        );

        let sr = super::build_session_result(
            &agent,
            &run_res,
            25,
            Some("Updated a.txt and created c.txt.".to_string()),
            &super::headless::PatchBaseline::none(),
        );
        assert_eq!(
            sr.files_changed, 2,
            "non-Git SessionResult.files_changed must report exact changed file count (a.txt + c.txt), not 0"
        );
        assert_eq!(sr.patch_baseline, GIT_BASELINE_UNAVAILABLE);
        assert_eq!(sr.patch_bytes, 0);
        assert_eq!(sr.patch_lines, 0);
        assert!(
            sr.failure_mode
                .as_deref()
                .is_none_or(|fm| !fm.contains("patch_capture_failed")),
            "non-Git workspace must not report spurious patch_capture_failed: {:?}",
            sr.failure_mode
        );

        let mut buf = Vec::new();
        let emitted = super::emit_structured_result_to(
            &mut buf,
            &agent,
            &run_res,
            25,
            Some("Updated a.txt and created c.txt.".to_string()),
            &super::headless::PatchBaseline::none(),
        )
        .expect("emit_structured_result_to ok")
        .expect("JSON line emitted");
        let parsed: serde_json::Value = serde_json::from_str(&emitted).expect("valid JSON line");
        assert_eq!(parsed["files_changed"], 2);
        assert_eq!(parsed["patch_baseline"], GIT_BASELINE_UNAVAILABLE);
        assert_eq!(parsed["git_diff_available"], false);
        assert_eq!(parsed["git_baseline_status"], GIT_BASELINE_UNAVAILABLE);
        assert!(parsed["git_patch_bytes"].is_null());
        assert!(parsed["git_patch_lines"].is_null());
        assert_eq!(
            parsed["files_changed_by_hash"],
            serde_json::json!(["a.txt", "c.txt"])
        );
        assert_eq!(parsed["filesystem_mutations_observed"], 2);

        server.stop().await;
    }
}

#[cfg(test)]
mod w40_4_init_config_bootstrap_tests {
    use super::*;
    use clap::Parser;

    #[tokio::test]
    async fn init_with_nonexistent_config_bootstraps_cleanly_while_corrupt_or_dir_or_symlink_fails_closed(
    ) {
        let dir = tempfile::tempdir().unwrap();

        // 1. Nonexistent `--config <nested/new_selfware.toml>` for `Commands::Init` bootstraps `Config::default()`
        //    instead of exiting 2 in pre-dispatch `Config::load`!
        let new_cfg = dir.path().join("nested_dir").join("new_selfware.toml");
        let new_cfg_str = new_cfg.to_string_lossy().to_string();
        let cli_init_new = Cli::try_parse_from([
            "selfware",
            "init",
            "--config",
            &new_cfg_str,
            "--template",
            "minimal",
        ])
        .expect("parse init --config <new>");
        assert!(
            can_bootstrap_missing_init_config_path(&cli_init_new, &new_cfg_str)
                .expect("nonexistent init --config path must allow bootstrap")
        );
        let bootstrapped = load_async_config_with_provenance(
            &cli_init_new,
            &Some(new_cfg_str.clone()),
        )
        .await
        .expect(
            "pre-dispatch load_async_config_with_provenance must succeed for new init --config",
        );
        assert!(bootstrapped.loaded_config_path().is_none());

        // 2. Non-`init` command with nonexistent `--config` MUST still fail closed (`EXIT_CONFIG_ERROR = 2`).
        let cli_status_missing =
            Cli::try_parse_from(["selfware", "--config", &new_cfg_str, "status"])
                .expect("parse status --config <missing>");
        assert!(
            !can_bootstrap_missing_init_config_path(&cli_status_missing, &new_cfg_str).unwrap()
        );
        let missing_err =
            load_async_config_with_provenance(&cli_status_missing, &Some(new_cfg_str.clone()))
                .await
                .expect_err("non-init command with missing --config must fail closed");
        assert_eq!(
            crate::errors::get_exit_code(&missing_err),
            crate::errors::EXIT_CONFIG_ERROR
        );

        // 3. Existing malformed/corrupt TOML passed to `init --config` MUST fail closed (`EXIT_CONFIG_ERROR = 2`).
        let corrupt_cfg = dir.path().join("corrupt_selfware.toml");
        std::fs::write(&corrupt_cfg, "endpoint = [\n").unwrap();
        let corrupt_str = corrupt_cfg.to_string_lossy().to_string();
        let cli_init_corrupt = Cli::try_parse_from([
            "selfware",
            "init",
            "--config",
            &corrupt_str,
            "--template",
            "minimal",
        ])
        .unwrap();
        assert!(
            !can_bootstrap_missing_init_config_path(&cli_init_corrupt, &corrupt_str).unwrap(),
            "existing file must go through Config::load validation"
        );
        let corrupt_err = load_async_config_with_provenance(&cli_init_corrupt, &Some(corrupt_str))
            .await
            .expect_err("existing malformed TOML must fail closed");
        assert_eq!(
            crate::errors::get_exit_code(&corrupt_err),
            crate::errors::EXIT_CONFIG_ERROR
        );

        // 4. Directory or broken symlink passed to `init --config` MUST fail closed (`EXIT_CONFIG_ERROR = 2`).
        let dir_target = dir.path().join("is_a_directory");
        std::fs::create_dir_all(&dir_target).unwrap();
        let dir_target_str = dir_target.to_string_lossy().to_string();
        let cli_init_dir = Cli::try_parse_from([
            "selfware",
            "init",
            "--config",
            &dir_target_str,
            "--template",
            "minimal",
        ])
        .unwrap();
        let dir_err = load_async_config_with_provenance(&cli_init_dir, &Some(dir_target_str))
            .await
            .expect_err("directory --config target must fail closed");
        assert_eq!(
            crate::errors::get_exit_code(&dir_err),
            crate::errors::EXIT_CONFIG_ERROR
        );

        #[cfg(unix)]
        {
            let broken_link = dir.path().join("broken_symlink.toml");
            std::os::unix::fs::symlink(dir.path().join("dangling_target.toml"), &broken_link)
                .unwrap();
            let broken_str = broken_link.to_string_lossy().to_string();
            let cli_init_link = Cli::try_parse_from([
                "selfware",
                "init",
                "--config",
                &broken_str,
                "--template",
                "minimal",
            ])
            .unwrap();
            let link_err = load_async_config_with_provenance(&cli_init_link, &Some(broken_str))
                .await
                .expect_err("broken symlink --config target must fail closed");
            assert_eq!(
                crate::errors::get_exit_code(&link_err),
                crate::errors::EXIT_CONFIG_ERROR
            );
        }
    }

    #[tokio::test]
    async fn w42_p1_1_p1_4_readonly_clean_completion_and_separated_llm_timing_breakdown() {
        use crate::agent::failure_mode::{FailureKind, FailureMode};
        use crate::agent::llm_wait::LlmTimingBreakdown;

        assert_eq!(
            FailureKind::NoChange.tag(),
            "NO_CHANGES",
            "internal FailureKind::NoChange tag must remain NO_CHANGES"
        );

        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = crate::agent::Agent::new(cfg).await.unwrap();
        agent.set_current_task_read_only_for_test(true, false);
        let clean_ro = FailureMode {
            kind: FailureKind::NoChange,
            evidence:
                "completed naturally with 0 mutating tool calls (1 total) — no files changed"
                    .to_string(),
            advice: "if this task needed edits, the model made none; if it was read-only/Q&A, this is expected".to_string(),
            restored_files: Vec::new(),
        };
        assert!(clean_ro.is_clean_success());
        agent.set_last_run_failure_mode_for_test(Some(clean_ro));

        let ok: anyhow::Result<()> = Ok(());
        let sr = super::build_session_result(
            &agent,
            &ok,
            42,
            Some("SELFWARE_BENCH_OK".to_string()),
            &super::headless::PatchBaseline::none(),
        );
        assert_eq!(sr.exit_status, 0);
        assert_eq!(sr.outcome, "completed");
        assert_eq!(sr.stop_reason, "COMPLETED_READ_ONLY");
        assert!(
            sr.failure_mode.is_none(),
            "clean read-only completion must omit failure_mode: {:?}",
            sr.failure_mode
        );
        assert!(
            sr.completion_detail
                .as_deref()
                .is_some_and(|d| d.starts_with("COMPLETED_READ_ONLY: ")),
            "expected completion_detail on clean read-only completion: {:?}",
            sr.completion_detail
        );
        assert!(sr.partial_reconciled_timeout.is_none());

        let summary_text =
            super::render_text_run_summary_for_agent(&agent, &agent.run_summary(), &ok);
        assert!(
            summary_text.contains("outcome: completed (read-only — COMPLETED_READ_ONLY)"),
            "human text summary must frame clean read-only completion as COMPLETED_READ_ONLY: {summary_text}"
        );

        // Also verify file_read-grounded exact-output prompts ("Use file_read to read ..."),
        // where `task_is_read_only` (report classifier) is false, `task_requires_mutation` is
        // false, and 1 read-only tool call ran (`0` mutating calls).
        let dir_ro = tempfile::tempdir().unwrap();
        let fixture_ro = dir_ro.path().join("deep-read-only-fixture.txt");
        std::fs::write(&fixture_ro, "SELFWARE_BENCH_OK\n").unwrap();
        let server_ro = crate::testing::mock_api::MockLlmServer::builder()
            .with_response(
                "<tool>\n<name>file_read</name>\n<arguments>{\"path\":\"deep-read-only-fixture.txt\"}</arguments>\n</tool>",
            )
            .with_default_response(crate::testing::mock_api::MockResponse::Text(
                "SELFWARE_BENCH_OK".to_string(),
            ))
            .build()
            .await;
        let mut cfg_ro = crate::test_support::mock_agent_config(&format!("{}/v1", server_ro.url()));
        cfg_ro.safety.allowed_paths = vec!["./**".to_string()];
        let root_ro = crate::tools::workspace_root::WorkspaceRoot::fixed(dir_ro.path());
        let mut agent_ro =
            crate::tools::workspace_root::scope(root_ro.clone(), crate::agent::Agent::new(cfg_ro))
                .await
                .unwrap();
        struct CaptureProgressEvents(
            std::sync::Arc<std::sync::Mutex<Vec<crate::agent::progress::ProgressEvent>>>,
        );
        impl crate::agent::progress::ProgressEmitter for CaptureProgressEvents {
            fn emit(&self, event: crate::agent::progress::ProgressEvent) {
                self.0.lock().unwrap().push(event);
            }
        }
        let captured_events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        agent_ro = agent_ro.with_progress_emitter(std::sync::Arc::new(CaptureProgressEvents(
            std::sync::Arc::clone(&captured_events),
        )));
        let run_ro = crate::tools::workspace_root::scope(
            root_ro,
            agent_ro.run_task(
                "Use file_read to read deep-read-only-fixture.txt, then return its exact contents and nothing else.",
            ),
        )
        .await;
        assert!(
            run_ro.is_ok(),
            "exact file_read task must succeed: {run_ro:?}"
        );
        let completed_outcomes: Vec<String> = captured_events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|ev| match ev {
                crate::agent::progress::ProgressEvent::TaskCompleted { outcome } => {
                    Some(outcome.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            completed_outcomes,
            vec!["COMPLETED_READ_ONLY".to_string()],
            "real successful file_read must emit COMPLETED_READ_ONLY on ProgressEvent::TaskCompleted (never NO_CHANGES)"
        );
        let stream_json_line = super::headless::JsonlProgressEmitter::event_json_line(
            crate::agent::progress::ProgressEvent::TaskCompleted {
                outcome: completed_outcomes[0].clone(),
            },
        )
        .expect("stream-json task_completed line");
        let stream_json_val: serde_json::Value =
            serde_json::from_str(&stream_json_line).expect("parse stream-json line");
        assert_eq!(stream_json_val["event"], "task_completed");
        assert_eq!(stream_json_val["outcome"], "COMPLETED_READ_ONLY");
        let sr_ro = super::build_session_result(
            &agent_ro,
            &run_ro,
            25,
            Some(agent_ro.last_assistant_response().to_string()),
            &super::headless::PatchBaseline::none(),
        );
        assert_eq!(sr_ro.stop_reason, "COMPLETED_READ_ONLY");
        assert!(
            sr_ro.failure_mode.is_none(),
            "exact file_read task must omit failure_mode: {:?}",
            sr_ro.failure_mode
        );
        assert_eq!(sr_ro.answer.as_deref(), Some("SELFWARE_BENCH_OK"));
        let summary_ro =
            super::render_text_run_summary_for_agent(&agent_ro, &agent_ro.run_summary(), &run_ro);
        assert!(
            summary_ro.contains("outcome: completed (read-only — COMPLETED_READ_ONLY)"),
            "exact file_read summary must render COMPLETED_READ_ONLY: {summary_ro}"
        );
        server_ro.stop().await;

        // P1.4: Warm cached tokens must NEVER be divided by warm TTFT as cold prefill throughput.
        let warm_hit = LlmTimingBreakdown::compute(2048, 2048, 12, Some(16), 240, None);
        assert_eq!(warm_hit.warm_prefix_reused_tokens, 2048);
        assert_eq!(warm_hit.cold_prefill_evaluated_tokens, 0);
        assert_eq!(
            warm_hit.cold_prefill_tok_s, None,
            "100% warm prefix hit must report cold_prefill_tok_s = None, never total_prompt / warm_ms"
        );
        assert_eq!(warm_hit.ttft_ms, Some(16));
        assert_eq!(warm_hit.decode_tok_s, Some(50.0));
    }

    #[tokio::test]
    async fn w42_p0_5_p1_3_timeout_after_mutation_emits_partial_reconciled_timeout_and_flushes_canonical_checkpoint(
    ) {
        use crate::session::checkpoint::CheckpointManager;
        use crate::testing::mock_api::{MockLlmServer, MockResponse};

        let _state = crate::test_support::ExecGuard::hold();
        let ws_dir = tempfile::tempdir().unwrap();
        let cp_dir = tempfile::tempdir().unwrap();
        let target_file = ws_dir.path().join("calculator.py");
        std::fs::write(&target_file, "def add(a, b):\n    return a - b\n").unwrap();

        let server = MockLlmServer::builder()
            .with_response(
                "<tool>\n<name>file_read</name>\n<arguments>{\"path\":\"calculator.py\"}</arguments>\n</tool>",
            )
            .with_response(
                "FILES: calculator.py\n<tool>\n<name>file_edit</name>\n<arguments>{\"path\":\"calculator.py\",\"old_str\":\"return a - b\",\"new_str\":\"return a + b\"}</arguments>\n</tool>",
            )
            .with_delayed_response(
                "<tool>\n<name>directory_tree</name>\n<arguments>{\"path\":\".\"}</arguments>\n</tool>",
                1250,
            )
            .with_default_response(MockResponse::DelayedText {
                text: "still exploring".to_string(),
                latency_ms: 1250,
            })
            .build()
            .await;

        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_dir.path());
        let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
        cfg.execution_mode = crate::config::ExecutionMode::Yolo;
        cfg.agent.max_wall_secs = Some(1);
        let mut agent =
            crate::tools::workspace_root::scope(root.clone(), crate::agent::Agent::new(cfg))
                .await
                .unwrap();

        let mgr = CheckpointManager::new(cp_dir.path().to_path_buf()).unwrap();
        agent.set_checkpoint_manager_for_test(Some(mgr));

        let timeout_res = crate::tools::workspace_root::scope(
            root.clone(),
            agent.run_task("Edit calculator.py so add returns a + b, then run full checks."),
        )
        .await;
        assert!(
            timeout_res.is_err(),
            "1s wall-clock budget must time out on delayed Turn 2"
        );
        assert_eq!(agent.total_mutating_tool_calls(), 1);

        let task_id = agent
            .current_checkpoint
            .as_ref()
            .map(|c| c.task_id.clone())
            .expect("task checkpoint created");

        let sr = crate::tools::workspace_root::scope(root, async {
            super::build_session_result(
                &agent,
                &timeout_res,
                1_250,
                None,
                &super::headless::PatchBaseline::none(),
            )
        })
        .await;

        assert_ne!(
            sr.exit_status, 0,
            "timeout after mutation must NEVER exit 0"
        );
        assert_eq!(sr.outcome, "partial_reconciled_timeout");
        assert_eq!(sr.partial_reconciled_timeout, Some(true));
        let partial = sr
            .partial
            .as_ref()
            .expect("partial progress must be populated");
        assert_eq!(
            partial.label,
            crate::agent::deadline::PARTIAL_RECONCILED_TIMEOUT_LABEL
        );

        let expected_artifact_dir = cp_dir.path().join(&task_id);
        assert_eq!(
            sr.artifact_dir.as_ref(),
            Some(&expected_artifact_dir),
            "artifact_dir must match checkpoint_dir.join(task_id) with zero mismatches"
        );

        let cp_json_path = cp_dir.path().join(format!("{task_id}.json"));
        assert_eq!(
            cp_json_path.with_extension(""),
            expected_artifact_dir,
            "Path(checkpoint_source_path).with_extension(\"\") == artifact_dir"
        );
        let raw_cp_text = std::fs::read_to_string(&cp_json_path)
            .expect("canonical base <task_id>.json must exist on disk");
        assert!(
            !cp_dir.path().join(format!("{task_id}.delta.jsonl")).exists(),
            "terminal save_final must consolidate into base .json without leaving Turn-1 mutations stranded in .delta.jsonl"
        );
        let loaded_cp = CheckpointManager::new(cp_dir.path().to_path_buf())
            .unwrap()
            .load(&task_id)
            .expect("canonical base checkpoint loads cleanly");
        assert!(
            loaded_cp
                .guard_counters
                .mutating_tool_call_count
                .unwrap_or(0)
                >= 1,
            "base .json checkpoint must record mutating_tool_call_count >= 1, got {:?} (raw: {raw_cp_text})",
            loaded_cp.guard_counters.mutating_tool_call_count
        );
        assert_eq!(loaded_cp.reconciled_mutations.len(), 1);
        assert_eq!(loaded_cp.reconciled_mutations[0].path, "calculator.py");
        server.stop().await;
    }
}
