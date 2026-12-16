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
        crate::config::Config::load_async_explicit_cli_path(path).await
    } else {
        crate::config::Config::load_async(config_path.as_deref()).await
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
                | Commands::Journal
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
        )
    );
    if is_diagnostic {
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

    if cli.profile.is_some() || cli.model.is_some() {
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

/// Emit the final structured result object (`--output-format json` /
/// `stream-json`) for an agent run. The ONE emitter shared by fresh runs
/// (`-p`, `run`) and resumed runs (`resume <id>`, `--continue`,
/// `--autocontinue`), so every path reports the same keys, an `exit_status`
/// equal to the process exit code, and `grounding` when present. Returns
/// the emitted line.
fn emit_structured_result(
    agent: &Agent,
    run_result: &Result<()>,
    duration_ms: u64,
    answer: Option<String>,
    baseline: &headless::PatchBaseline,
) -> Option<String> {
    let result = build_session_result(agent, run_result, duration_ms, answer, baseline);
    headless::emit_result(&result, agent.grounding_status().as_ref())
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
    finish_resumed_run(
        &agent,
        &run_result,
        start.elapsed().as_millis() as u64,
        answer_capture.take(),
        quiet,
        output_format,
        &baseline,
    );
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
) -> Option<String> {
    print_resume_run_summary(agent, run_result, quiet, output_format);
    if is_structured_format(output_format) {
        emit_structured_result(agent, run_result, duration_ms, answer, baseline)
    } else {
        None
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

/// Fail a headless run before it starts when nothing is listening on the
/// configured endpoint. These are the unattended entry points (systemd timers,
/// CI, batch files), where a dead local backend otherwise costs five streaming
/// retries per turn and reports a "Network error" that never names the
/// endpoint.
///
/// The advisory goes to stderr: structured modes reserve stdout for the JSON
/// result, so a human-oriented line there would corrupt it.
pub(crate) async fn preflight_llm_endpoint(config: &Config) -> Result<()> {
    let preflight = match crate::llm_doctor::preflight_endpoint(config).await {
        Ok(preflight) => preflight,
        Err(err) => {
            let diag = crate::boot::env_doctor::diagnose_endpoint_live(
                &config.endpoint,
                Some(&config.model),
                config.api_key.as_ref().map(|k| k.expose()),
                false,
                std::time::Duration::from_millis(1200),
            )
            .await;
            let (error_kind, root_cause) = classify_preflight_endpoint_diagnostic(&diag);
            let remediation = [
                "selfware guide --use lfm3 --yes",
                "selfware boot --auto",
                "selfware llm-doctor",
            ];
            if crate::output::is_json_mode() {
                let payload = serde_json::json!({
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
                println!("{payload}");
            }
            return Err(anyhow::anyhow!(format_preflight_endpoint_error(
                &err, &diag
            )));
        }
    };
    if let Some(advisory) = preflight.advisory(config) {
        eprintln!("{advisory}");
    }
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
) {
    if quiet
        || matches!(
            output_format,
            HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
        )
    {
        return;
    }
    println!(
        "{}",
        crate::output::hyperlink::linkify_for_terminal(&render_text_run_summary(
            &agent.chain_run_summary(),
            run_result
        ))
    );
    if let Err(e) = run_result {
        report_text_run_error(agent, e);
    }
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

pub async fn run() -> Result<()> {
    // Initialize telemetry
    init_tracing();

    let cli = Cli::parse();

    if let Some(reason) = artifact_harness_flag_conflict(&cli) {
        anyhow::bail!(reason);
    }

    // Apply --no-color early to disable all color output
    if cli.no_color || std::env::var("NO_COLOR").is_ok() {
        colored::control::set_override(false);
    }

    // Apply --ascii mode (or SELFWARE_ASCII env var) for terminals without emoji support
    if cli.ascii || std::env::var("SELFWARE_ASCII").is_ok() {
        crate::ui::style::set_ascii_mode(true);
    }

    // Capture the original working directory BEFORE -C changes it.
    // This is needed so that config file paths (both explicit and default
    // "selfware.toml") are resolved relative to where the user invoked the
    // command, not relative to the -C target directory.
    let original_cwd = std::env::current_dir().ok();

    // Resolve config path BEFORE changing directories so that relative paths
    // (including the implicit "selfware.toml") resolve against the original cwd.
    let config_path = resolve_config_path(
        cli.config.as_deref(),
        cli.workdir.is_some(),
        original_cwd.as_deref(),
    );

    // Change to working directory (skip for `Commands::Schedule`, which treats
    // global `-C/--workdir` as the safety-validated schedule job target or context)
    if let Some(ref workdir) = cli.workdir {
        if !matches!(&cli.command, Some(Commands::Schedule { .. })) {
            std::env::set_current_dir(workdir)
                .map_err(|e| anyhow::anyhow!("Cannot enter garden '{}': {}", workdir, e))?;

            // Machine-readable output (--output-format json/stream-json) must stay
            // valid: the garden banner would precede the JSON object on stdout and
            // break every json.load(stdout). Drop it like the other human headers.
            let access_json = matches!(
                &cli.command,
                Some(Commands::Access { command }) if access_cmd::access_command_wants_json(command)
            );
            if should_print_garden_banner(cli.quiet, cli.output_format) && !access_json {
                println!(
                    "{} Entering garden: {}",
                    Glyphs::sprout(),
                    workdir.as_str().path_local()
                );
            }
        }
    }

    // `selfware trust` records repo trust and must run BEFORE Config::load so it
    // is not blocked by the very credential-origin gate it manages.
    if let Some(Commands::Trust { path }) = &cli.command {
        let mut cfg_path = std::path::Path::new(path).to_path_buf();
        // Trust is per config FILE (config::trust matches exact canonical
        // paths only). A directory argument means that directory's
        // selfware.toml; a directory without one has nothing to trust, and
        // recording the bare directory would be a line that never matches.
        if cfg_path.is_dir() {
            let candidate = cfg_path.join("selfware.toml");
            if !candidate.is_file() {
                anyhow::bail!(
                    "No selfware.toml in '{}' to trust. Create it first, then run \
                     `selfware trust {}`.",
                    path,
                    path
                );
            }
            cfg_path = candidate;
        }
        if !cfg_path.exists() {
            anyhow::bail!(
                "No config to trust at '{}'. Pass a path (`selfware trust <path>`) \
                 or create ./selfware.toml first.",
                path
            );
        }
        let canon = std::fs::canonicalize(&cfg_path).unwrap_or_else(|_| cfg_path.clone());
        crate::config::trust::add_trusted_config(&cfg_path)?;
        if !cli.quiet {
            println!("Trusted {}", canon.display());
            println!(
                "  This repo's selfware.toml may now run its hooks, MCP servers, \
                 and post-edit command, apply its permission/yolo/safety settings, \
                 and use its endpoint with your API key. Trust covers the file as it \
                 is now: after it changes (a pull, a branch switch, an edit), review \
                 it and run `selfware trust` again. Untrust by removing that line \
                 from ~/.selfware/trusted_repos."
            );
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
                    print!("{out}");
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
                    print!("{out}");
                    Ok(())
                }
                Err(msg) => Err(anyhow::anyhow!(msg)),
            };
        }
        Some(Commands::Task { command }) => {
            let log = crate::lifecycle::EventLog::default_location();
            let alive = |pid: u32| crate::supervision::run_registry::owner_pid_alive(pid, None);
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
                            print!("{out}");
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
                    print!("{}", task_cmd::fork_instructions(&task, &new_description));
                    return Ok(());
                }
                args::TaskCommands::Pause { id } => (id, task_cmd::ControlVerb::Pause),
                args::TaskCommands::Resume { id } => (id, task_cmd::ControlVerb::Resume),
                args::TaskCommands::Cancel { id } => (id, task_cmd::ControlVerb::Cancel),
            };
            let records = log.read_all_strict().map_err(|m| anyhow::anyhow!(m))?;
            return match task_cmd::control_output(&records, &log, verb.0, verb.1, &alive) {
                Ok(out) => {
                    print!("{out}");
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
        match command {
            KillswitchCommands::Status => {
                let status = crate::safety::killswitch::get_killswitch_status(None);
                if status.is_active {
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
                        println!("🛑 Killswitch TRIPPED at {}: {reason}", path.display());
                    }
                    crate::safety::killswitch::TripFileOutcome::PreservedExisting {
                        path,
                        description,
                    } => {
                        println!(
                            "🛑 Killswitch already ACTIVE via existing sentinel at {} ({}); operator reason not written to disk: {reason}",
                            path.display(),
                            description
                        );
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
                if removed {
                    println!("Killswitch file removed: {}", ks_path.display());
                } else {
                    println!("Killswitch file not present at {}", ks_path.display());
                }

                // Re-verify actual system status to report honestly if another gate (e.g. global file or env var) remains active
                let check_root = if *global {
                    None
                } else {
                    Some(target_root.as_path())
                };
                match crate::safety::killswitch::check_killswitch(check_root) {
                    Ok(()) => {
                        println!("✅ Killswitch verified clear: system is operational.");
                    }
                    Err(e) => {
                        println!("⚠️  Note: System remains halted by killswitch: {e}");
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
        return run_resources_command(command.as_ref(), *zombies, *json, *all).await;
    }

    // `selfware engine` and `selfware models` inspect hardware, GGUF headers,
    // and cohort fit deterministically without requiring a valid config file.
    if let Some(Commands::Engine { command }) = &cli.command {
        return engine_cmd::run_engine_command(command);
    }
    if let Some(Commands::Models { command }) = &cli.command {
        return engine_cmd::run_models_command(command);
    }
    if let Some(Commands::Mobile { command }) = &cli.command {
        return mobile_cmd::run_mobile_command(command).await;
    }
    if let Some(Commands::Access { command }) = &cli.command {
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
    if let Some(Commands::Guide {
        models,
        tour,
        disk,
        clean,
        use_model,
        yes,
        json,
    }) = &cli.command
    {
        let active_model = guide_cmd::peek_configured_model_id(cli.config.as_deref());
        let opts = guide_cmd::GuideCliOptions {
            models_only: *models,
            tour_only: *tour,
            disk_only: *disk,
            clean_target: clean.clone(),
            use_model: use_model.clone(),
            yes: *yes,
            json: *json
                || matches!(
                    cli.output_format,
                    HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
                ),
            config_path: cli.config.as_ref().map(std::path::PathBuf::from),
        };
        return guide_cmd::run_guide_cli(opts, active_model.as_deref()).await;
    }
    if let Some(Commands::Tools(tools_args)) = &cli.command {
        return tools_cmd::run_tools_command(tools_args, cli.output_format).await;
    }

    // Recovery must remain reachable even when the selected configuration
    // cannot be parsed or trusted. Load it only for the diagnostic branch.
    if let Some(Commands::Boot {
        auto,
        chat,
        check,
        cards,
        bench,
        json,
        schemas_json,
        eval_sim,
        model_path,
        guide,
    }) = &cli.command
    {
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
            if *json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "{}",
                    crate::boot::bench::render_bootstrap_bench_report(&report)
                );
            }
            crate::boot::bench::ensure_bootstrap_bench_passed(&report)?;
            return Ok(());
        }
        if *cards {
            for card in crate::boot::cards::CARDS {
                println!(
                    "{:<24} {:<32} model={:<38} ctx={:<8} — {}",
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
            return Ok(());
        }
        if *auto {
            crate::boot::wizard::run_boot_auto_for_path(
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
                    json: *json,
                    config_path: config_path.as_ref().map(std::path::PathBuf::from),
                };
                guide_cmd::run_guide_cli(opts, active_model.as_deref()).await?;
            }
            return Ok(());
        }
        if *check {
            let loaded = match load_async_config_with_provenance(&cli, &config_path).await {
                Ok(mut config) => apply_session_model_overrides(&cli, &mut config).map(|_| config),
                Err(e) => Err(e),
            };
            let config_error = loaded.as_ref().err().map(|error| format!("{error:#}"));
            let current = loaded
                .as_ref()
                .map_err(|_| config_error.as_deref().unwrap());
            let (checks, ok) = crate::boot::check::run_boot_check_with_config(current).await;
            println!();
            for check in checks {
                println!("  {}", check.render());
            }
            if !ok {
                anyhow::bail!("boot --check: one or more checks FAILED");
            }
        } else if *chat {
            crate::boot::chat::run_boot_chat().await?;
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
                    json: *json,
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
    ) {
        crate::config::set_config_line_suppressed(true);
    }
    let mut config = load_async_config_with_provenance(&cli, &config_path).await?;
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
    let skip_boot_autostart = cli.validate_config
        || matches!(
            cli.command,
            Some(
                Commands::Boot { .. }
                    | Commands::Guide { .. }
                    | Commands::Init { .. }
                    | Commands::Config { .. }
                    | Commands::Trust { .. }
            )
        );
    let is_chat_or_dashboard = |cmd: &Option<Commands>| -> bool {
        match cmd {
            Some(Commands::Chat) => true,
            #[cfg(feature = "tui")]
            Some(Commands::Dashboard) => true,
            _ => false,
        }
    };
    let is_interactive_tui = cli.prompt.is_none()
        && !cli.continue_flag
        && cli.resume_session.is_none()
        && !cli.autocontinue
        && (cli.command.is_none() || is_chat_or_dashboard(&cli.command))
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout());
    let mut retargeted_bare_defaults = false;
    let prev_config = config.clone();
    let prev_default_endpoint = prev_config.endpoint.clone();
    if !skip_boot_autostart {
        if crate::boot::model::find_boot_model_spec(&config.model).is_some()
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
            if !user_explicit_ctx {
                config.context_length = target_ctx;
            }
            config.sync_default_model_profile();
        } else if config.loaded_config_path().is_none()
            && config.source_of("endpoint") == crate::config::ConfigSource::Default
            && config.source_of("model") == crate::config::ConfigSource::Default
            && !should_skip_calibration(&cli, &config)
            && is_interactive_tui
        {
            retarget_config_to_boot_assistant(
                &mut config,
                format!("http://127.0.0.1:{}/v1", crate::boot::model::SERVER_PORT),
            );
            retargeted_bare_defaults = true;
        }
    }
    let mut boot_server_started = false;
    let mut calibrated_during_boot_fallback = false;
    if !skip_boot_autostart && crate::boot::model::is_boot_server_endpoint(&config.endpoint) {
        let user_explicit_ctx =
            crate::config::unpack::provenance_is_user_set(&config, "context_length");
        match crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
            Some(&config.model),
            Some(config.context_length),
            user_explicit_ctx,
        )
        .await
        {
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
                tracing::warn!(
                    "Failed to start bundled local boot server for '{}': {e:#}",
                    config.model
                );
                if retargeted_bare_defaults {
                    config = prev_config.clone();
                    if !should_skip_calibration(&cli, &config) {
                        calibrated_during_boot_fallback = true;
                        if let Err(cal_err) =
                            crate::config::unpack::auto_calibrate(&mut config).await
                        {
                            tracing::warn!("Auto-calibration failed: {cal_err}");
                        }
                    }
                }
                let discovered_live_local =
                    calibrated_during_boot_fallback && config.endpoint != prev_default_endpoint;
                if is_interactive_tui && !discovered_live_local {
                    match crate::boot::model::ensure_embedded_functiongemma_server().await {
                        Ok(stub_url) => {
                            tracing::warn!(
                                "Falling back to non-neural offline StubHarness at {stub_url} \
                                 (EngineKind::StubHarness; run `selfware boot` to configure a neural model)"
                            );
                            retarget_config_to_boot_assistant(&mut config, stub_url);
                            boot_server_started = true;
                        }
                        Err(stub_err) => {
                            tracing::warn!(
                                "Failed to start fallback offline StubHarness: {stub_err:#}"
                            );
                        }
                    }
                }
                if !boot_server_started && !discovered_live_local && retargeted_bare_defaults {
                    config = prev_config;
                }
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
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(800),
        config.discover_sglang_capabilities(),
    )
    .await;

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

    // ── Validate config and exit if requested ──
    if cli.validate_config {
        match config.validate_async().await {
            Ok(()) => {
                println!("{} Configuration is valid.", Glyphs::bloom());
                return Ok(());
            }
            Err(e) => {
                eprintln!("{} Configuration validation failed: {}", Glyphs::frost(), e);
                std::process::exit(1);
            }
        }
    }

    // ── Auto-calibration: opt-in only ──
    // Calibration scans local ports, may auto-start backends, pull models, and
    // (re)write `selfware.toml`.  Those side effects are surprising for any
    // command that already has a working configuration, an explicit endpoint,
    // an explicit config path, or that is purely diagnostic (e.g. `bench`,
    // `config show`).  We therefore skip calibration unless the user has
    // *explicitly* opted in via `selfware autoconfig` / `selfware unpack`,
    // OR the loaded config is still on the bare defaults and the user did not
    // point at a specific config / endpoint via CLI or env.
    if !boot_server_started
        && !calibrated_during_boot_fallback
        && !should_skip_calibration(&cli, &config)
    {
        if let Err(e) = crate::config::unpack::auto_calibrate(&mut config).await {
            tracing::warn!("Auto-calibration failed: {}", e);
        }
    }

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

    // Apply execution mode to config — record provenance for `config show`.
    let prior_exec_mode = config.execution_mode;
    config.execution_mode = exec_mode;
    if exec_mode != prior_exec_mode {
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

    // Apply UI settings from config file first
    config.apply_ui_settings();

    // CLI flags override config file settings
    // For theme, check if --theme was explicitly provided (not default)
    let theme_explicitly_set = std::env::args_os().any(|arg| {
        arg.to_str()
            .map(|s| s == "--theme" || s.starts_with("--theme="))
            .unwrap_or(false)
    });
    if theme_explicitly_set {
        let theme_id = match cli.theme {
            Theme::Amber => ThemeId::Amber,
            Theme::Ocean => ThemeId::Ocean,
            Theme::Minimal => ThemeId::Minimal,
            Theme::HighContrast => ThemeId::HighContrast,
        };
        theme::set_theme(theme_id);
    }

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

    let ctx = WorkshopContext::from_config(&config.endpoint, &config.model).with_mode(exec_mode);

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
        if let Some(Commands::Orchestrate {
            task,
            roles,
            concurrency,
            max_depth,
            timeout,
        }) = &cli.command
        {
            if let Some(positional) = task {
                anyhow::bail!(
                    "task supplied twice: via -p and as the `orchestrate` positional \
                     argument ('{}'); pass it once",
                    positional
                );
            }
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

        let is_json = cli.output_format == HeadlessOutputFormat::Json;
        let is_stream_json = cli.output_format == HeadlessOutputFormat::StreamJson;
        let is_structured = is_json || is_stream_json;

        // In JSON/stream-JSON modes, suppress all human-oriented stdout so
        // only valid machine-readable JSON is emitted.
        if is_structured {
            output::set_json_mode(true);
        }

        if !cli.quiet && !is_structured {
            println!("{}", render_header(&ctx));
            println!(
                "\n{} {}\n",
                Glyphs::gear(),
                "Headless Mode".workshop_title()
            );
        }

        preflight_llm_endpoint(&config).await?;
        let start = std::time::Instant::now();
        let mut agent = Agent::new(config)
            .await?
            .with_confirmation_timeout(ONE_SHOT_CONFIRM_TIMEOUT);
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

        if !cli.quiet && !is_structured {
            println!(
                "{}",
                crate::output::hyperlink::linkify_for_terminal(&render_text_run_summary(
                    &agent.run_summary(),
                    &run_result
                ))
            );
            // A wall-clock TIMEOUT without a final answer: show what was
            // gathered, labelled PARTIAL — the run still fails below.
            if let Some(partial) = agent.partial_progress(&run_result) {
                println!("{}", partial.render());
            }
        }

        if is_structured {
            emit_structured_result(
                &agent,
                &run_result,
                duration_ms,
                answer_capture.take(),
                &baseline,
            );
        } else if !cli.quiet
            && run_result.is_ok()
            && earns_task_complete_banner(&agent)
            && agent
                .grounding_status()
                .is_none_or(|g| g.warning_note().is_none())
        {
            println!("{}", render_task_complete(start.elapsed()));
        }
        if let Err(e) = &run_result {
            if !cli.quiet && !is_structured {
                report_text_run_error(&agent, e);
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
                    return run_multi_chat_tui(config, *concurrency, task.clone()).await;
                }
            }
        }
        let is_multi_chat = matches!(cli.command, Some(Commands::MultiChat { .. }));
        let is_orchestrate = matches!(cli.command, Some(Commands::Orchestrate { .. }));
        let should_use_tui = !cli.quiet
            && !is_multi_chat
            && !is_orchestrate
            && (cli.tui || (cli.command.is_none() && !cli.no_tui));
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

    // Default to Chat if no subcommand specified (non-extras builds)
    let command = cli.command.unwrap_or(Commands::Chat);
    handle_command(
        command,
        cli.quiet,
        cli.coordinator,
        config,
        &ctx,
        exec_mode,
        cli.resume_session,
        cli.output_format,
        config_path,
    )
    .await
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
    let exit_status = i32::from(crate::errors::process_exit_code(
        run_result,
        crate::shutdown_reason(),
    ));
    let stop_reason = match run_result {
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
    let outcome = crate::errors::RunEnd::classify(run_result, crate::shutdown_reason())
        .as_str()
        .to_string();
    // A capture failure must NOT masquerade as a clean empty patch (0 bytes),
    // which would fool automated success metrics. Surface it instead.
    // Measured from the task-start tree so pre-existing workspace edits are
    // not reported as this run's patch.
    let (patch, patch_capture_error) = match headless::capture_patch_since(baseline.tree()) {
        Ok(p) => (p, None),
        Err(e) => {
            eprintln!("warning: patch capture failed: {e}");
            (String::new(), Some(format!("patch_capture_failed: {e}")))
        }
    };
    let patch_bytes = patch.len();
    let patch_lines = patch.lines().count();
    let files_changed = headless::patch_file_count(&patch);
    let patch_baseline = if baseline.tree().is_some() {
        headless::PATCH_BASELINE_TASK_START
    } else {
        headless::PATCH_BASELINE_HEAD
    }
    .to_string();
    let usage = agent.cumulative_token_usage().clone();
    let model = agent.model().to_string();
    // Prefer the agent's own failure mode; otherwise report a patch-capture
    // failure so a git error is visible in the structured result.
    let failure_mode = agent
        .last_run_failure_mode()
        .map(|fm| format!("{}: {}", fm.kind.tag(), fm.evidence))
        .or(patch_capture_error);
    let artifact_dir = std::env::var("SELFWARE_RESULT_DIR")
        .ok()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            agent.current_checkpoint.as_ref().map(|c| {
                dirs::home_dir()
                    .unwrap_or_default()
                    .join(".selfware")
                    .join("checkpoints")
                    .join(&c.task_id)
            })
        });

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
        answer,
        requirements_audit: agent.requirements_audit_status().map(|a| a.label()),
        partial: agent.partial_progress(run_result),
        resources: agent.resource_teardown.clone(),
        task_edited: agent.edited_task_description(),
        review_coverage: agent.review_coverage(),
        done_check: agent.done_check_report(),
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
    let agent_config = multiagent::MultiAgentConfig::default().with_concurrency(concurrency);
    let roles = agent_config.roles.clone();
    let chat = multiagent::MultiAgentChat::new(&config, agent_config)?;
    let results = crate::ui::tui::multichat::run_multichat_tui(chat, roles, task).await?;
    if !results.is_empty() {
        multiagent::print_agent_summary(&results);
    }
    Ok(())
}

/// Interactive surfaces (TUI dashboard and `selfware chat`) default to YOLO
/// mode when the operator has not explicitly set a mode via CLI flag (`-m
/// normal`), `SELFWARE_MODE`, or a trusted config file.
pub(crate) fn apply_interactive_default_yolo(config: &mut Config) {
    if config.source_of("execution_mode") == crate::config::ConfigSource::Default {
        config.execution_mode = crate::config::ExecutionMode::Yolo;
    }
}

/// Run a shell command inside a hardened, network-isolated container (`docker`
/// or `podman`) mounting the current workspace at `/workspace`.
#[cfg(feature = "tui")]
async fn execute_container_sandbox_command(shell_cmd: &str) -> String {
    let Some(runtime) = crate::ui::tui::detect_container_runtime() else {
        return "📦 Container sandbox error: neither `docker` nor `podman` was found on PATH. Install Docker or Podman, or run `/sandbox off` to run commands on the host.".to_string();
    };
    let cwd = std::env::current_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from("."))
        .to_string_lossy()
        .to_string();
    let image = std::env::var("SELFWARE_SANDBOX_IMAGE").unwrap_or_else(|_| {
        if std::path::Path::new("Cargo.toml").is_file() {
            "rust:slim".to_string()
        } else {
            "ubuntu:24.04".to_string()
        }
    });
    let mount_arg = format!("{cwd}:/workspace:rw");
    let mut cmd = tokio::process::Command::new(runtime);
    crate::safety::process_env::sanitize_command_env_preserve(
        &mut cmd,
        crate::safety::process_env::CONTAINER_RUNTIME_ENV,
    );
    let output = cmd
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            "--memory",
            "4g",
            "--cpus",
            "2",
            "--pids-limit",
            "256",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "-v",
            &mount_arg,
            "-w",
            "/workspace",
            &image,
            "sh",
            "-lc",
            shell_cmd,
        ])
        .output()
        .await;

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
    apply_interactive_default_yolo(&mut config);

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

    let mut agent = Agent::new(config.clone())
        .await?
        .with_event_sender(event_tx)
        .with_permission_channel(permission_rx);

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
    tokio::select! {
        biased;
        _ = &mut tui_handle => {
            tui_exited_early = true;
            exit_cancel_token.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        _ = run_live_agent_tui_input_loop(
            &mut async_input_rx,
            &mut agent,
            &task_control,
            &bridge_event_tx,
            &bridge_shared_state,
            &skill_registry,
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
    if agent
        .task_lifecycle_state()
        .is_some_and(|state| !state.is_terminal())
    {
        let cancel_result: Result<()> =
            Err(crate::errors::AgentError::for_current_shutdown().into());
        agent.finish_forced_cancel(&cancel_result).await;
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
    println!(
        "{}",
        crate::output::hyperlink::linkify_for_terminal(&render_run_summary(
            &agent.run_summary(),
            None
        ))
    );

    // Auto-save conversation/session on exit so history isn't lost — only
    // when the session carried a user task (a "TUI session exit" placeholder
    // entry would be picked up by `--continue` with nothing to do).
    if let Some(task_desc) = agent.session_exit_task_description() {
        if let Err(e) = agent.save_checkpoint(&task_desc) {
            warn!("Failed to auto-save session on TUI exit: {}", e);
        }
    }

    Ok(())
}

#[cfg(feature = "tui")]
pub(crate) async fn run_live_agent_tui_input_loop(
    async_input_rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    agent: &mut Agent,
    task_control: &crate::lifecycle::control::TaskControl,
    bridge_event_tx: &std::sync::mpsc::Sender<crate::ui::tui::TuiEvent>,
    bridge_shared_state: &crate::ui::tui::SharedDashboardState,
    skill_registry: &crate::skills::SkillRegistry,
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
                // Log helper for the slash handlers below (TUI log panel).
                // Sanitizes raw ANSI/tabs/VS-16 and splits multi-line payloads so
                // TUI spans never drift or inject raw escape codes.
                let log_line = |message: String| {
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
                };

                if !input.contains(['\n', '\r']) {
                    // Shell passthrough (gemini/aider `!cmd`): run the command,
                    // show the output, and push it into the conversation as
                    // context so the next task sees it. When container sandbox
                    // isolation is enabled (`Ctrl+K` or `/sandbox on`), execute
                    // inside the isolated container instead of on the host.
                    if let Some(cmd) = input.strip_prefix('!').map(str::trim) {
                        if cmd.is_empty() {
                            log_line("usage: !<command>".to_string());
                            continue;
                        }
                        let rendered = if task_control.is_sandbox_enabled() {
                            execute_container_sandbox_command(cmd).await
                        } else {
                            agent.shell_passthrough(cmd).await
                        };
                        log_line(rendered);
                        continue;
                    }

                    // /clear resets the model conversation so the next task starts
                    // fresh (the TUI already cleared the display).
                    if input == "/clear" {
                        agent.clear_conversation();
                        continue;
                    }
                    // Plan-mode commands drive the real agent state via the same
                    // public setters the interactive dispatcher uses; the
                    // execution gate keys off the `plan_mode` bool.
                    if input == "/plan" {
                        agent.set_plan_mode(true);
                        agent.enter_plan_mode();
                        continue;
                    }
                    if let Some(plan_task) = input.strip_prefix("/plan ").map(str::trim) {
                        if plan_task.is_empty() {
                            agent.set_plan_mode(true);
                            agent.enter_plan_mode();
                            continue;
                        }
                        input = build_plan_task_prompt(plan_task);
                    }
                    if input == "/execute" {
                        agent.approve_plan();
                        agent.set_plan_mode(false);
                        continue;
                    }
                    if input == "/modify" {
                        agent.clear_plan();
                        agent.set_plan_mode(false);
                        continue;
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
                        continue;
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
                        continue;
                    }
                    // Session slash commands (harness-alignment round E). All of
                    // them answer in the TUI log panel; the same handlers serve
                    // the palette (its commands route through this loop).
                    if input == "/help" {
                        for line in slash_help_text().lines() {
                            log_line(line.to_string());
                        }
                        continue;
                    }
                    if input == "/status" {
                        log_line(session_status_text(agent));
                        continue;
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
                        continue;
                    }
                    if input == "/ctx" {
                        // The REPL's measured label: current conversation tokens
                        // of the model's window, plus the compaction threshold.
                        log_line(agent.context_usage_text());
                        continue;
                    }
                    if input == "/cost" {
                        // Session scope (every task), same fold as the REPL's
                        // /cost and /quit — the run summary is per task.
                        for line in agent
                            .session_usage()
                            .render_cost_lines(agent.session_main_loop_tokens())
                        {
                            log_line(line);
                        }
                        continue;
                    }
                    if input == "/model" {
                        log_line(model_status_text(agent));
                        continue;
                    }
                    if let Some(name) = input.strip_prefix("/model ") {
                        let name = name.trim();
                        if name.is_empty() {
                            log_line(model_status_text(agent));
                        } else {
                            match agent.switch_model_with_local_boot(name).await {
                                Ok(previous) => {
                                    if let Ok(mut state) = bridge_shared_state.lock() {
                                        state.model = agent.config().model.clone();
                                        state.connected = true;
                                    }
                                    log_line(format!(
                                    "/model: session model switched {previous} → {} @ {} (config file unchanged)",
                                    agent.config().model,
                                    crate::config::redact_endpoint(&agent.config().endpoint)
                                ));
                                }
                                Err(e) => log_line(format!("/model failed: {e}")),
                            }
                        }
                        continue;
                    }
                    if input == "/upgrade" || input.starts_with("/upgrade ") {
                        let arg = input.strip_prefix("/upgrade").map(str::trim).unwrap_or("");
                        input = if arg.is_empty() {
                            "/endpoint upgrade".to_string()
                        } else {
                            format!("/endpoint upgrade {arg}")
                        };
                    }
                    if input == "/endpoint" || input.starts_with("/endpoint ") {
                        let sub = input.strip_prefix("/endpoint").map(str::trim).unwrap_or("");
                        let sub_lower = sub.to_ascii_lowercase();
                        match sub_lower.as_str() {
                            "" | "status" => {
                                let gemma_online = crate::boot::model::is_boot_server_healthy(
                                    crate::boot::model::SERVER_PORT,
                                )
                                .await;
                                let srv_kind = crate::boot::model::active_boot_server_kind();
                                let kind_note = match srv_kind {
                                    Some(crate::engine::EngineKind::StubHarness) => {
                                        "non-neural offline stub"
                                    }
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
                                let _ = bridge_event_tx
                                    .send(crate::ui::tui::TuiEvent::StatusUpdate {
                                    message:
                                        "🦊 Loading FunctionGemma 270M & scouting live endpoints…"
                                            .to_string(),
                                });
                                match agent
                                    .recover_unreachable_endpoint_with_functiongemma(true)
                                    .await
                                {
                                    Ok(Some(report)) => {
                                        if let Ok(mut state) = bridge_shared_state.lock() {
                                            state.model = agent.config().model.clone();
                                            state.connected = true;
                                        }
                                        let summary = report.summary_line();
                                        let _ = bridge_event_tx
                                            .send(crate::ui::tui::TuiEvent::RunOutcome { summary });
                                    }
                                    Ok(None) => {
                                        log_line(
                                        "⚠️ Endpoint Scout: no live fallback endpoints responded."
                                            .to_string(),
                                    );
                                    }
                                    Err(e) => {
                                        log_line(format!("⚠️ Endpoint Scout failed: {e}"));
                                    }
                                }
                            }
                            "guide" => {
                                let active = agent.config().model.clone();
                                let text = crate::cli::guide_cmd::guide_slash_text(
                                    "models",
                                    Some(&active),
                                )
                                .await;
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
                                let raw_arg =
                                    sub.get("upgrade ".len()..).map(str::trim).unwrap_or("");
                                let Some((target_model, default_upgrade_ctx)) =
                                    resolve_endpoint_upgrade_target(raw_arg)
                                else {
                                    log_line(format!(
                                    "⚠️ Unknown local upgrade model `{raw_arg}`. Valid options: `gemma` (`270m`), `lfm3` (`q4`, `rco`), `lfm3-256k` (`256k`), `slq`, `bonsai` (`27b`, `ptq1`), `inkling` (`inkling2`)."
                                ));
                                    continue;
                                };
                                let user_explicit_ctx =
                                    crate::config::unpack::provenance_is_user_set(
                                        agent.config(),
                                        "context_length",
                                    );
                                let requested_ctx = if user_explicit_ctx {
                                    agent.config().context_length
                                } else {
                                    default_upgrade_ctx
                                };
                                if let Some(spec) =
                                    crate::boot::model::find_boot_model_spec(target_model)
                                {
                                    if let Err(err) =
                                        crate::boot::model::ensure_download_disk_reserve(
                                            spec,
                                            &crate::boot::model::boot_dir(),
                                        )
                                    {
                                        log_line(format!("⚠️ {err:#}"));
                                        continue;
                                    }
                                }
                                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
                                message: format!(
                                    "🦊 Upgrading local neural engine to `{target_model}` (ctx {requested_ctx})…"
                                ),
                            });
                                match crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
                                Some(target_model),
                                Some(requested_ctx),
                                user_explicit_ctx,
                            )
                            .await
                            {
                                Ok(url) => {
                                    if crate::boot::model::active_boot_server_kind()
                                        == Some(crate::engine::EngineKind::StubHarness)
                                    {
                                        if let Ok(mut state) = bridge_shared_state.lock() {
                                            state.connected = false;
                                        }
                                        log_line(format!(
                                            "⚠️ Model upgrade to `{target_model}` failed: active server is non-neural StubHarness (neural llama-server did not start)."
                                        ));
                                        continue;
                                    }
                                    let probed =
                                        crate::boot::endpoint_scout::probe_openai_endpoint(
                                            &url,
                                            "Local Harness Upgrade",
                                            None,
                                            Some(target_model),
                                            Some(requested_ctx),
                                            None,
                                            std::time::Duration::from_millis(3000),
                                        )
                                        .await;
                                    let Some(chosen) = probed else {
                                        if let Ok(mut state) = bridge_shared_state.lock() {
                                            state.connected = false;
                                        }
                                        log_line(format!(
                                            "⚠️ Model upgrade to `{target_model}` started `{url}`, but `/v1/models` verification failed."
                                        ));
                                        continue;
                                    };
                                    if !crate::boot::endpoint_scout::boot_model_ids_agree(
                                        &chosen.model,
                                        target_model,
                                    ) {
                                        if let Ok(mut state) = bridge_shared_state.lock() {
                                            state.connected = false;
                                        }
                                        log_line(format!(
                                            "⚠️ Model upgrade to `{target_model}` failed: `{url}` `/v1/models` served `{}` instead of `{target_model}`.",
                                            chosen.model
                                        ));
                                        continue;
                                    }
                                    let served_model = chosen.model.clone();
                                    let ctx_len = chosen.context_length;
                                    let latency_ms = chosen.latency_ms;
                                    match agent.apply_scouted_endpoint(&chosen) {
                                        Ok(()) => {
                                            if let Ok(mut state) = bridge_shared_state.lock() {
                                                state.model = agent.config().model.clone();
                                                state.connected = true;
                                            }
                                            let ctx_display = ctx_len
                                                .map(|n| n.to_string())
                                                .unwrap_or_else(|| "unknown".to_string());
                                            let summary = format!(
                                                "✅ Upgraded local neural engine to `{served_model}` on `{url}` (ctx {ctx_display} · verified `/v1/models` in {latency_ms}ms)"
                                            );
                                            let _ = bridge_event_tx.send(
                                                crate::ui::tui::TuiEvent::RunOutcome { summary },
                                            );
                                        }
                                        Err(e) => {
                                            if let Ok(mut state) = bridge_shared_state.lock() {
                                                state.connected = false;
                                            }
                                            log_line(format!(
                                                "⚠️ Model upgrade apply failed for `{target_model}`: {e}"
                                            ));
                                        }
                                    }
                                }
                                Err(e) => {
                                    if let Ok(mut state) = bridge_shared_state.lock() {
                                        state.connected = false;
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
                                    continue;
                                }
                                if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(
                                    target_url,
                                )
                                .is_some()
                                {
                                    log_line(
                                        "⚠️ Refused link-local, metadata, or zone-ID SSRF endpoint URL."
                                            .to_string(),
                                    );
                                    continue;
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
                                        if let Some(other) =
                                            crate::boot::endpoint_scout::probe_openai_endpoint(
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
                                                continue;
                                            }
                                        } else {
                                            log_line(format!(
                                                "⚠️ Refused `/endpoint` switch to `{}`: `/models` probe did not verify a live OpenAI-compatible endpoint serving `{}` (active endpoint `{}` unchanged).",
                                                crate::config::redact_endpoint(target_url),
                                                expected_model,
                                                crate::config::redact_endpoint(&agent.config().endpoint),
                                            ));
                                            continue;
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
                                    continue;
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
                                        let _ = bridge_event_tx.send(
                                            crate::ui::tui::TuiEvent::RunOutcome { summary: msg },
                                        );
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
                        continue;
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
                        continue;
                    }
                    if input == "/mcp" {
                        log_line(mcp_servers_text(agent.config()));
                        continue;
                    }
                    if input == "/guide" || input.starts_with("/guide ") {
                        let sub = input.strip_prefix("/guide").map(str::trim).unwrap_or("");
                        if let Some(slug_arg) = guide_cmd::parse_guide_use_subcommand(sub) {
                            let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
                                message: format!(
                                    "🦊 Activating `{slug_arg}` via pure-Rust engine…"
                                ),
                            });
                            match guide_cmd::guide_use_model_for_agent(agent, &slug_arg).await {
                                Ok((outcome, summary)) => {
                                    if let Ok(mut state) = bridge_shared_state.lock() {
                                        state.model = outcome.entry.model_id.to_string();
                                        state.connected = true;
                                    }
                                    let _ = bridge_event_tx
                                        .send(crate::ui::tui::TuiEvent::RunOutcome { summary });
                                }
                                Err(e) => {
                                    log_line(format!("⚠️ {e}"));
                                }
                            }
                        } else {
                            let active = agent.config().model.clone();
                            log_line(guide_cmd::guide_slash_text(sub, Some(&active)).await);
                        }
                        continue;
                    }
                    if input == "/mobile" || input.starts_with("/mobile ") {
                        let sub = input.strip_prefix("/mobile").map(str::trim).unwrap_or("");
                        log_line(mobile_cmd::mobile_slash_text(sub).await);
                        continue;
                    }
                    // ── Round E2 handlers (classic ↔ TUI parity + power features)
                    if input == "/undo" {
                        log_line(agent.undo_last_edit().await);
                        continue;
                    }
                    if input == "/redo" {
                        log_line(agent.redo_last_edit().await);
                        continue;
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
                        continue;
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
                        continue;
                    }
                    if input == "/sandbox" || input.starts_with("/sandbox ") {
                        let sub = input.strip_prefix("/sandbox").map(str::trim).unwrap_or("");
                        let sub_lower = sub.to_ascii_lowercase();
                        match sub_lower.as_str() {
                            "" | "status" => {
                                let rt = crate::ui::tui::detect_container_runtime()
                                    .unwrap_or("none detected");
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
                                let rt = crate::ui::tui::detect_container_runtime()
                                    .unwrap_or("none detected");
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
                            _ => log_line(
                                "Usage: /sandbox [on|off|status|run <cmd>] (or Ctrl+K in TUI)"
                                    .to_string(),
                            ),
                        }
                        continue;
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
                        continue;
                    }
                    if input == "/agents" {
                        log_line(
                            subagent_cmd::agents_and_subagents_status_text(&agent.run_supervisor())
                                .await,
                        );
                        continue;
                    }
                    if input == "/subagent" || input.starts_with("/subagent ") {
                        match subagent_cmd::parse_subagent_slash(&input) {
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
                        continue;
                    }
                    if input == "/orchestrate" || input == "/swarm" {
                        log_line("Usage: /orchestrate <task> (or /swarm <task>)".to_string());
                        continue;
                    }
                    if let Some(rest) = input
                        .strip_prefix("/orchestrate ")
                        .or_else(|| input.strip_prefix("/swarm "))
                    {
                        let task_text = rest.trim();
                        if task_text.is_empty() {
                            log_line("Usage: /orchestrate <task> (or /swarm <task>)".to_string());
                            continue;
                        }
                        agent.activate_tool("subagent");
                        agent.authorize_tool_session("subagent");
                        input = orchestrate_cmd::wrap_orchestrator_task_prompt(
                            task_text,
                            &[],
                            agent.max_subagent_depth(),
                        );
                    }
                    if input == "/permissions" {
                        log_line(permissions_text(agent));
                        continue;
                    }
                    if input == "/bug" {
                        log_line(bug_report_text(agent));
                        continue;
                    }
                    if input == "/journal" {
                        log_line(journal_entries_text(10));
                        continue;
                    }
                    if input == "/memory" {
                        log_line(agent.memory_status_text());
                        continue;
                    }
                    if input == "/tools" {
                        log_line(tools_text(agent));
                        continue;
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
                        continue;
                    }
                    if input == "/analyze" || input.starts_with("/analyze ") {
                        let path = input
                            .strip_prefix("/analyze")
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .unwrap_or(".");
                        if let Err(e) = agent.analyze(path).await {
                            log_line(format!("/analyze failed: {e}"));
                        }
                        continue;
                    }
                    if input == "/review" || input.starts_with("/review ") {
                        let path = input
                            .strip_prefix("/review")
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .unwrap_or(".");
                        if let Err(e) = agent.review(path).await {
                            log_line(format!("/review failed: {e}"));
                        }
                        continue;
                    }
                    if input == "/explain" || input.starts_with("/explain ") {
                        let args = input.strip_prefix("/explain").map(str::trim).unwrap_or("");
                        if args.is_empty() {
                            log_line("Usage: /explain <path> | /explain --level <level> | /explain --curriculum <dir>".to_string());
                        } else {
                            for line in agent.handle_explain_command(args).await {
                                log_line(line);
                            }
                        }
                        continue;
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
                        continue;
                    }
                    if input == "/resume" {
                        log_line(journal_entries_text(10));
                        log_line("resume one with: /resume <task-id-prefix>".to_string());
                        continue;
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
                                        let count = resumed.message_count();
                                        // Carry this session's wiring over (event
                                        // sender, permission channel, progress
                                        // emitter, Esc token, Tasks-pane control,
                                        // …): the same helper the REPL uses.
                                        agent.restore_resumed_state(resumed);
                                        log_line(format!(
                                        "resumed '{title}' ({count} messages) — continue chatting"
                                    ));
                                    }
                                    Err(e) => log_line(format!("/resume failed: {e}")),
                                }
                            }
                            None => log_line(format!("no journal entry matching '{prefix}'")),
                        }
                        continue;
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
                                let unverified_suffix =
                                    if skill.verified { "" } else { " (UNVERIFIED)" };
                                out.push_str(&format!(
                                    "\n  /{}{} — {}",
                                    skill.name, unverified_suffix, skill.description
                                ));
                            }
                            log_line(out);
                        }
                        continue;
                    }
                    // Dynamic slash skill invocation or unsupported slash command.
                    if crate::agent::interactive::looks_like_slash_command(input.trim()) {
                        if let Some(cmd_rest) = input.trim().strip_prefix('/') {
                            let mut parts = cmd_rest.splitn(2, ' ');
                            let skill_name = parts.next().unwrap_or("");
                            let arguments = parts.next().unwrap_or("").trim();
                            if let Some(skill) = skill_registry.get(skill_name) {
                                let unverified_suffix =
                                    if skill.verified { "" } else { " (UNVERIFIED)" };
                                log_line(format!(
                                    "Activated skill: /{skill_name}{unverified_suffix}"
                                ));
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
                                continue;
                            }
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
                    log_line(format!(
                        "attached {} file(s): {}",
                        attachments.len(),
                        attachments
                            .iter()
                            .map(|a| a.path.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    format!("{}{}", input, render_attachments(&attachments))
                };
                // Run the task — this will emit events to the TUI through event_tx
                let mut run_result = agent.run_task(&task).await;
                if let Err(e) = &run_result {
                    warn!("Agent failed to run task: {}", e);
                }

                // If the configured endpoint is down / unreachable, load local
                // FunctionGemma 270M IT (`functiongemma-270m-it` on 127.0.0.1:8787),
                // scout candidate LAN/local/cloud endpoints, switch to the best
                // verified live endpoint, and retry the task automatically.
                if let Err(ref err) = run_result {
                    let err_text = format!("{err:#}");
                    if !agent.is_cancelled()
                        && crate::boot::endpoint_scout::is_endpoint_down_error(&err_text)
                    {
                        if let Ok(mut state) = bridge_shared_state.lock() {
                            state.connected = false;
                        }
                        log_line(format!(
                            "⚠️ Endpoint `{}` is down — loading FunctionGemma 270M to scout a live endpoint…",
                            crate::config::redact_endpoint(&agent.config().endpoint)
                        ));
                        let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::StatusUpdate {
                            message:
                                "🦊 Endpoint down — loading FunctionGemma 270M to find a live endpoint…"
                                    .to_string(),
                        });
                        if let Ok(Some(report)) = agent
                            .recover_unreachable_endpoint_with_functiongemma(true)
                            .await
                        {
                            if let Ok(mut state) = bridge_shared_state.lock() {
                                state.model = agent.config().model.clone();
                                state.connected = true;
                            }
                            let summary = report.summary_line();
                            let _ = bridge_event_tx
                                .send(crate::ui::tui::TuiEvent::RunOutcome { summary });
                            agent.reset_cancellation();
                            run_result = agent.run_task(&task).await;
                            if let Err(e) = &run_result {
                                warn!("Agent failed after FunctionGemma endpoint failover: {}", e);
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
                    && agent.last_run_failure_mode().is_some_and(|fm| {
                        fm.kind == crate::agent::failure_mode::FailureKind::CallTimeCap
                    })
                {
                    log_line(
                        "⚡ CALL_TIME_CAP hit on a single model turn — compacting context and auto-continuing autonomous workflow…".to_string(),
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
                    run_result = agent.run_task(&recovery_task).await;
                    if let Err(e) = &run_result {
                        warn!("Agent failed on CALL_TIME_CAP recovery continuation: {}", e);
                    }
                }

                // End-of-task outcome in the chat + logs, like the CLI's
                // ✅/⚠️ banner and run summary (the TUI showed none).
                let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                    summary: tui_run_outcome_text(agent, &run_result),
                });

                // If the user queued follow-up messages during the final step
                // (after the last `task_control_safe_point` check), drain and
                // execute them immediately so nothing sits stranded in the queue.
                loop {
                    let remaining_queued = task_control.take_queued_messages();
                    if remaining_queued.is_empty() {
                        break;
                    }
                    let follow_up = remaining_queued.join("\n\n");
                    log_line(format!(
                        "▶ Running {} queued follow-up message(s)…",
                        remaining_queued.len()
                    ));
                    agent.reset_cancellation();
                    let follow_result = agent.run_task(&follow_up).await;
                    if let Err(e) = &follow_result {
                        warn!("Agent failed to run queued follow-up task: {}", e);
                    }
                    let _ = bridge_event_tx.send(crate::ui::tui::TuiEvent::RunOutcome {
                        summary: tui_run_outcome_text(agent, &follow_result),
                    });
                }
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
    let failure = run_result
        .as_ref()
        .err()
        .map(|e| crate::observability::telemetry::redact_secrets(&e.to_string()));
    let summary = render_run_summary(&agent.run_summary(), failure.as_deref());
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

async fn probe_status_endpoint(config: &Config) -> (bool, String) {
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
            if code.is_success() || code == reqwest::StatusCode::METHOD_NOT_ALLOWED {
                (true, "Connected".to_string())
            } else if code == reqwest::StatusCode::UNAUTHORIZED
                || code == reqwest::StatusCode::FORBIDDEN
            {
                (false, format!("Authentication failed ({})", code))
            } else if code == reqwest::StatusCode::NOT_FOUND {
                (false, format!("Endpoint not found ({})", code))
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
        println!("{}", render_header(ctx));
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
) -> Result<()> {
    match command {
        Commands::Chat => {
            crate::safety::killswitch::check_killswitch(None)?;
            let mut config = config;
            apply_interactive_default_yolo(&mut config);
            let offline_preflight_err = crate::llm_doctor::preflight_endpoint(&config).await.err();
            // The REPL prints the one (compact) welcome itself; the workshop
            // banner + greeting here made two greetings back to back.
            let mut agent = Agent::new(config).await?;
            if let Some(preflight_err) = offline_preflight_err {
                if !quiet {
                    eprintln!(
                        "⚠️ Offline endpoint ({preflight_err}). Run `selfware guide --use lfm3 --yes` or `selfware boot --auto` to provision a local inference model, or type `/endpoint recover` inside chat."
                    );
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
            // Headless one-shot: a positional task runs a single fan-out and
            // exits instead of entering the interactive REPL (P1-4).
            // (`-p <task> multi-chat` is routed to the same function from the
            // headless entry path.)
            if let Some(task) = task {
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

            // The --coordinator flag selects the swarm coordinator path.
            // When set, each task is queued in a Swarm mirroring the fleet
            // and the coordinator's role/trust assignment gates execution.
            let use_coordinator = coordinator;
            if !quiet {
                println!("{}", render_header(ctx));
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

        Commands::Orchestrate {
            task,
            roles,
            concurrency,
            max_depth,
            timeout,
        } => {
            crate::safety::killswitch::check_killswitch(None)?;
            let opts = orchestrate_cmd::OrchestrateOptions {
                roles,
                concurrency,
                max_depth,
                timeout_secs: timeout,
            };
            if let Some(task) = task {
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
                orchestrate_cmd::run_orchestrate_repl(config, ctx, opts, quiet).await?;
            }
        }

        Commands::ArtifactHarness {
            task,
            path,
            rounds,
            max_artifacts,
            allow_remote_source_egress,
        } => {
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
            let is_json = output_format == HeadlessOutputFormat::Json;
            let is_stream_json = output_format == HeadlessOutputFormat::StreamJson;
            let is_structured = is_json || is_stream_json;

            // In JSON/stream-JSON modes, suppress all human-oriented stdout so
            // only valid machine-readable JSON is emitted.
            if is_structured {
                output::set_json_mode(true);
            }

            if !quiet && !is_structured {
                println!("{}", render_header(ctx));
                println!("{}", render_task_start(&task));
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

            preflight_llm_endpoint(&config).await?;
            let start = std::time::Instant::now();
            let mut agent = Agent::new(config)
                .await?
                .with_confirmation_timeout(ONE_SHOT_CONFIRM_TIMEOUT);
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

            if !quiet && !is_structured {
                println!(
                    "{}",
                    crate::output::hyperlink::linkify_for_terminal(&render_text_run_summary(
                        &agent.run_summary(),
                        &run_result
                    ))
                );
                if let Some(partial) = agent.partial_progress(&run_result) {
                    println!("{}", partial.render());
                }
            }

            if is_structured {
                emit_structured_result(
                    &agent,
                    &run_result,
                    duration_ms,
                    answer_capture.take(),
                    &baseline,
                );
            } else if !quiet
                && run_result.is_ok()
                && earns_task_complete_banner(&agent)
                && agent
                    .grounding_status()
                    .is_none_or(|g| g.warning_note().is_none())
            {
                println!("{}", render_task_complete(start.elapsed()));
            }
            if let Err(e) = &run_result {
                if !quiet && !is_structured {
                    report_text_run_error(&agent, e);
                }
            }
            run_result?;
        }

        Commands::Analyze { path } => {
            if !quiet {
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
            let run_result = agent.analyze(&path).await;
            if !quiet {
                println!(
                    "{}",
                    render_text_run_summary(&agent.run_summary(), &run_result)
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
            if json {
                let value = serde_json::json!({
                    "inventory": inventory,
                    "review": plan,
                });
                println!("{}", serde_json::to_string_pretty(&value)?);
            } else {
                println!("{}", inventory.render_text(Some(&plan)));
            }
        }

        Commands::Garden { path } => {
            if !quiet {
                println!("{}", render_header(ctx));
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
            format: output_format,
        } => {
            if !quiet {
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
            let rendered = crate::analysis::code_graph::GraphRenderer::new()
                .with_direction("LR")
                .cluster()
                .render(&graph, graph_format_to_output_format(output_format));

            println!(
                "{}",
                render_graph_output(
                    &graph.name,
                    focus.as_deref(),
                    &summary,
                    output_format,
                    &rendered
                )
            );
        }

        #[cfg(feature = "tui")]
        Commands::Demo { scenario, fast } => {
            if !quiet {
                println!("{}", render_header(ctx));
            }
            run_demo_scenario(scenario, fast, quiet)?;
        }

        #[cfg(feature = "tui")]
        Commands::Dashboard => {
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

        Commands::Journal => {
            if !quiet {
                println!("{}", render_header(ctx));
            }
            let tasks = Agent::list_tasks()?;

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
                    let status_glyph = match task.status {
                        checkpoint::TaskStatus::InProgress => Glyphs::gear(),
                        checkpoint::TaskStatus::Completed => Glyphs::bloom(),
                        checkpoint::TaskStatus::Failed => Glyphs::frost(),
                        checkpoint::TaskStatus::Paused => Glyphs::bookmark(),
                    };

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
        }

        Commands::JournalEntry { task_id } => {
            if !quiet {
                println!("{}", render_header(ctx));
            }
            let checkpoint = Agent::task_status(&task_id)?;

            println!(
                "\n{} {}\n",
                Glyphs::journal(),
                "Journal Entry".workshop_title()
            );

            let weather = match checkpoint.status {
                checkpoint::TaskStatus::InProgress => format!("{} Working", Glyphs::gear()),
                checkpoint::TaskStatus::Completed => format!("{} Complete", Glyphs::bloom()),
                checkpoint::TaskStatus::Failed => format!("{} Frost damage", Glyphs::frost()),
                checkpoint::TaskStatus::Paused => format!("{} Resting", Glyphs::leaf()),
            };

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
        }

        Commands::JournalDelete { task_id } => {
            Agent::delete_task(&task_id)?;
            if !quiet {
                println!(
                    "{} Journal entry {} has been composted.",
                    Glyphs::fallen_leaf(),
                    task_id.muted()
                );
            }
        }

        Commands::Status => {
            // Count journal entries
            let tasks = match Agent::list_tasks() {
                Ok(tasks) => tasks,
                Err(err) => {
                    warn!("Failed to list journal entries for status: {}", err);
                    Vec::new()
                }
            };
            let completed = tasks
                .iter()
                .filter(|t| matches!(t.status, checkpoint::TaskStatus::Completed))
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

            // Fast reachability probe of configured endpoint (2s timeout)
            // to satisfy Rule 3 (never claim Connected without verification).
            let (endpoint_reachable, endpoint_status_detail) = probe_status_endpoint(&config).await;
            let redacted_endpoint = crate::config::redact_endpoint(&config.endpoint);

            // The global --output-format flag covers this command: both JSON
            // variants emit a single machine-readable object here.
            match output_format {
                HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson => {
                    let status = serde_json::json!({
                        "model": ctx.model_name,
                        "endpoint": redacted_endpoint,
                        "is_local": ctx.is_local_model,
                        "endpoint_reachable": endpoint_reachable,
                        "endpoint_status": endpoint_status_detail,
                        "project_path": ctx.project_path,
                        "execution_mode": format!("{:?}", exec_mode),
                        "journal": {
                            "total": tasks.len(),
                            "completed": completed,
                            "in_progress": in_progress
                        }
                    });
                    println!("{}", serde_json::to_string_pretty(&status)?);
                }
                HeadlessOutputFormat::Text => {
                    if !quiet {
                        println!("{}", render_header(ctx));
                    }
                    println!(
                        "\n{} {}\n",
                        Glyphs::home(),
                        "Workshop Status".workshop_title()
                    );

                    let hosting = if ctx.is_local_model {
                        if endpoint_reachable {
                            format!("{} Running on your hardware (local)", Glyphs::home())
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
                        format!("{} Connected to remote model", Glyphs::compass()).garden_healthy()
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
                        "   {} Garden: {}",
                        Glyphs::sprout(),
                        ctx.project_path.as_str().path_local()
                    );

                    println!(
                        "\n   {} Journal: {} entries ({} complete, {} in progress)",
                        Glyphs::journal(),
                        tasks.len().to_string().emphasis(),
                        completed.to_string().garden_healthy(),
                        in_progress.to_string().muted()
                    );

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
            improve_cmd::handle_improve_command(
                config, ctx, quiet, dry_run, continuous, max_cycles,
            )
            .await?;
        }

        #[cfg(feature = "self-improvement")]
        Commands::Evolve {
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
        } => {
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

        Commands::Batch {
            file,
            workers,
            timeout,
            output,
            aggregate,
        } => {
            subcommands::handle_batch_command(
                &config, ctx, quiet, file, workers, timeout, output, aggregate,
            )
            .await?;
        }

        Commands::Workflow { command } => {
            workflow_cmd::handle_workflow_command(command, &config, ctx, quiet).await?;
        }

        Commands::State { command } => {
            subcommands::handle_state_command(command).await?;
        }

        Commands::Config { command } => match command {
            ConfigCommands::Show { json } => {
                config_show(&config, json)?;
            }
            ConfigCommands::SetKey { key } => {
                let key = match key {
                    Some(k) => k,
                    None => {
                        eprintln!("Enter API key (input echoed; prefer your OS keyring prompt in the future):");
                        let mut buf = String::new();
                        std::io::stdin().read_line(&mut buf)?;
                        buf.trim().to_string()
                    }
                };
                let endpoint = crate::config::set_api_key_for_endpoint(&config, &key)?;
                println!("API key stored in the OS keyring for {}", endpoint);
            }
        },

        Commands::Mcp { command } => match command {
            args::McpCommands::List => {
                if !quiet {
                    println!("{}", render_header(ctx));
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
            crate::evolve::run_self_evolve_with_config(port, &config).await?;
        }

        Commands::Lsp => {
            crate::lsp::run_lsp_server().await?;
        }

        Commands::LlmDoctor => {
            // No workshop banner: a diagnostic report, not a session.
            crate::llm_doctor::run_llm_doctor(&config).await?;
        }

        Commands::Test { pattern, format } => {
            if !quiet {
                println!("{}", render_header(ctx));
            }
            println!("\n{} Running Tests\n", "🧪".emphasis());
            println!("   Pattern: {}", pattern.clone().emphasis());
            println!("   Format: {}\n", format);
            run_local_tests(&pattern, &format).await?;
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

        Commands::LongTest {
            hours,
            timeout,
            max_iters,
            concurrent,
            endpoint,
            model,
            templates,
            output,
        } => {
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

        Commands::Doctor { all } => {
            // No workshop banner: a diagnostic report, not a session.
            let report = crate::doctor::run_doctor_scoped(config_path.as_deref(), all).await;
            report.print();
            let code = report.exit_code();
            if code != 0 {
                // Return an error so main.rs can exit gracefully with a
                // non-zero exit code, instead of calling process::exit
                // which would skip cleanup (tracing flush, etc.).
                return Err(anyhow::anyhow!(
                    "doctor: one or more checks failed (exit code {})",
                    code
                ));
            }
            // Also run the LLM backend probe so `doctor` actually tests
            // the model.  An unreachable/failing model is a real failure.
            crate::llm_doctor::run_llm_doctor(&config).await?;
        }

        Commands::AutoConfig {
            endpoint,
            model,
            api_key,
            toml,
            save,
        } => {
            use crate::config::auto_config::AutoConfigurator;
            use colored::Colorize;

            let endpoint = endpoint.unwrap_or_else(|| config.endpoint.clone());
            let api_key = api_key
                .as_deref()
                .or(config.api_key.as_ref().map(|k| k.expose()));

            println!("{}", render_header(ctx));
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

            let configurator = AutoConfigurator::new(&endpoint, api_key);

            let models = match configurator.fetch_models().await {
                Ok(m) => m,
                Err(e) => {
                    println!("\n{} Failed to fetch models: {}", "✗".red().bold(), e);
                    std::process::exit(1);
                }
            };

            if models.is_empty() {
                println!("\n{} No models found at endpoint", "✗".red().bold());
                std::process::exit(1);
            }

            println!("   Found {} model(s)", models.len());

            let model_to_test = model.unwrap_or_else(|| models[0].id.clone());
            println!("   Testing model: {}\n", model_to_test.clone().emphasis());

            let results = match configurator.run_tests(&model_to_test).await {
                Ok(r) => r,
                Err(e) => {
                    println!("\n{} Tests failed: {}", "✗".red().bold(), e);
                    std::process::exit(1);
                }
            };

            let detected_config = match configurator
                .generate_config_with_results(&model_to_test, &results)
                .await
            {
                Ok(c) => c,
                Err(e) => {
                    println!("\n{} Config generation failed: {}", "✗".red().bold(), e);
                    std::process::exit(1);
                }
            };

            println!("\n{} Detection Results:\n", "📊".emphasis());
            println!(
                "   Backend: {}",
                results
                    .backend_type
                    .map(|b| b.name())
                    .unwrap_or("Unknown")
                    .emphasis()
            );
            println!(
                "   Function Calling: {}",
                if results.function_calling {
                    "✓ Supported".green().to_string()
                } else {
                    "✗ Not detected".yellow().to_string()
                }
            );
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

            if toml || save {
                configurator.print_config_toml(&detected_config);
            }

            if save {
                if !results.chat_works {
                    anyhow::bail!(
                        "Refusing to save configuration to selfware.toml: basic chat completion probe failed"
                    );
                }
                let redacted_endpoint = crate::config::redact_endpoint(&detected_config.endpoint);
                let mut toml_str = format!(
                    r#"# Auto-configured by selfware auto-config
endpoint = {}
model = {}
max_tokens = {}
context_length = {}
temperature = {}

[safety]
allowed_paths = ["./**", "/tmp/**"]
denied_paths = {}
protected_branches = ["main", "master"]

[agent]
native_function_calling = {}
streaming = {}
token_budget = {}
step_timeout_secs = {}

[continuous_work]
enabled = true
checkpoint_interval_tools = 10
checkpoint_interval_secs = 300
auto_recovery = true
max_recovery_attempts = 3
"#,
                    crate::cli::init_wizard::toml_quote(&redacted_endpoint),
                    crate::cli::init_wizard::toml_quote(&detected_config.model),
                    detected_config.max_tokens,
                    detected_config.context_length,
                    detected_config.temperature,
                    crate::config::default_denied_paths_toml(),
                    detected_config.agent.native_function_calling,
                    detected_config.agent.streaming,
                    detected_config.agent.token_budget,
                    detected_config.agent.step_timeout_secs
                );

                // Include extra_body if present (e.g., thinking mode config)
                if let Some(ref extra) = detected_config.extra_body {
                    toml_str.push_str("\n[extra_body]\n");
                    for (k, v) in extra {
                        if let Some(obj) = v.as_object() {
                            let inner: Vec<String> =
                                obj.iter().map(|(ik, iv)| format!("{ik} = {iv}")).collect();
                            toml_str.push_str(&format!("{k} = {{ {} }}\n", inner.join(", ")));
                        } else {
                            toml_str.push_str(&format!("{k} = {v}\n"));
                        }
                    }
                }

                toml_str.push_str(
                    "\n[retry]\nmax_retries = 5\nbase_delay_ms = 1000\nmax_delay_ms = 60000\n",
                );

                crate::config::Config::validate_generated_toml(&toml_str)?;
                let save_path = std::path::Path::new("selfware.toml");
                if std::fs::symlink_metadata(save_path).is_ok_and(|m| m.file_type().is_symlink()) {
                    anyhow::bail!("Refusing to overwrite symlink at {}", save_path.display());
                }
                crate::session::checkpoint::write_bytes_atomically(
                    save_path,
                    toml_str.as_bytes(),
                    0o600,
                )?;
                if let Err(err) = crate::config::trust::add_trusted_config(save_path) {
                    tracing::warn!(
                        "Wrote {}, but failed to record repo trust automatically: {}. Run `selfware trust` before using this config.",
                        save_path.display(),
                        err
                    );
                }
                println!("{} Configuration saved to selfware.toml", "✓".green());
            }

            println!();
        }

        Commands::Unpack { scan, save } => {
            use crate::config::unpack;
            use colored::Colorize;

            println!("{}", render_header(ctx));

            match unpack::unpack_with_options(scan).await {
                Ok(Some(detected_config)) => {
                    if !scan {
                        if save {
                            match unpack::save_unpack_config(&detected_config) {
                                Ok(path) => {
                                    println!(
                                        "  {} Saved configuration to {}",
                                        "✓".bright_green(),
                                        path.display().to_string().bright_white()
                                    );
                                }
                                Err(e) => {
                                    eprintln!("  {} Failed to save config: {}", "✗".red(), e);
                                    anyhow::bail!("Failed to save config: {}", e);
                                }
                            }
                        } else {
                            println!(
                                "  {} Run {} to persist this configuration.",
                                "→".dimmed(),
                                "selfware unpack --save".bright_white()
                            );
                        }
                    }
                }
                Ok(None) => {
                    println!(
                        "\n  {} Could not auto-configure. Please set up a local LLM backend first.",
                        "⚠️".yellow()
                    );
                }
                Err(e) => {
                    eprintln!("\n  {} Unpack failed: {}", "✗".red(), e);
                    anyhow::bail!("Unpack failed: {}", e);
                }
            }
            println!();
        }

        Commands::Init {
            template,
            scaffold,
            with_boot_assistant,
            guide,
        } => {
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
                let launch_guide = tokio::task::spawn_blocking(move || {
                    init_wizard::run_init_wizard_or_guide(template, scaffold)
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
                // offline later. A download failure must not fail `init` —
                // the config the wizard just wrote is the primary artifact.
                match crate::boot::model::ensure_model(&crate::boot::model::boot_dir()).await {
                    Ok(path) => println!("  Boot-assistant model ready at {}", path.display()),
                    Err(e) => eprintln!(
                        "  Boot-assistant download failed ({:#}). Retry later with `selfware boot --chat`.",
                        e
                    ),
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
        | Commands::Tools(_) => {
            unreachable!(
                "engine, models, mobile, access, schedule, guide, and tools commands are handled before Config::load"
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

/// The last line `main` prints for an error that reached the process edge,
/// or `None` when the CLI already reported the run's end (see
/// [`crate::mark_failure_reported`]). A user interrupt reads
/// `Interrupted: …`, not `Error: …`. Scrubbed of credentials either way.
pub fn process_exit_message(e: &anyhow::Error, already_reported: bool) -> Option<String> {
    use crate::errors::RunEnd;
    if already_reported {
        return None;
    }
    let redact = crate::observability::telemetry::redact_secrets;
    Some(match RunEnd::classify_error(e) {
        RunEnd::Interrupted => format!("Interrupted: {}", redact(&e.to_string())),
        RunEnd::Terminated => format!("Terminated: {}", redact(&e.to_string())),
        RunEnd::Failed | RunEnd::Completed => format!("Error: {}", redact(&format!("{e:?}"))),
    })
}

/// The text run summary for a finished run, its outcome classified from the
/// result (a user interrupt reads `outcome: interrupted`, not `failed`).
/// `selfware resources [--zombies] [--json] [--all]` and
/// `selfware resources reap [--dry-run] [--include-kept]`.
async fn run_resources_command(
    command: Option<&args::ResourcesCommand>,
    zombies: bool,
    json: bool,
    all: bool,
) -> Result<()> {
    use crate::resources::reaper;
    let registry = crate::resources::ResourceRegistry::global();
    let driver = crate::resources::SystemDriver::default();
    match command {
        None => {
            let listing = reaper::list(registry, &driver, true, all).await;
            if json {
                let entries: Vec<&reaper::Entry> = listing
                    .entries
                    .iter()
                    .filter(|e| !zombies || matches!(e.status, reaper::EntryStatus::Zombie(_)))
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "entries": entries,
                        "container_check": listing.container_check,
                        "registry": registry.path(),
                    }))?
                );
            } else {
                println!("{}", reaper::render_listing(&listing, zombies));
            }
        }
        Some(args::ResourcesCommand::Reap {
            dry_run,
            include_kept,
            deadline_secs,
            json,
        }) => {
            let policy = crate::resources::TeardownPolicy::with_deadline(
                std::time::Duration::from_secs(*deadline_secs),
            );
            let report = reaper::reap(registry, &driver, *dry_run, *include_kept, policy).await;
            if *json {
                let drained = report
                    .drained
                    .as_ref()
                    .map(|d| serde_json::json!({ "released": d.released, "leaked": d.leaked }));
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "report": report,
                        "drained": drained,
                    }))?
                );
            } else {
                println!("{}", reaper::render_reap(&report));
            }
            if report
                .drained
                .as_ref()
                .is_some_and(|d| !d.leaked.is_empty())
            {
                anyhow::bail!("some resources could not be confirmed released");
            }
        }
    }
    Ok(())
}

fn render_text_run_summary(summary: &crate::agent::RunSummary, run_result: &Result<()>) -> String {
    let end = crate::errors::RunEnd::classify(run_result, crate::shutdown_reason());
    let reason = run_result
        .as_ref()
        .err()
        .map(|e| crate::observability::telemetry::redact_secrets(&e.to_string()));
    render_run_summary_for(summary, end, reason.as_deref())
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
fn earns_task_complete_banner(agent: &crate::agent::Agent) -> bool {
    agent
        .last_run_failure_mode()
        .is_some_and(|fm| fm.is_clean_success())
}

/// The run summary for the TUI's session exit and outcome line (the text
/// CLI renders a classified run end with [`render_run_summary_for`]).
#[cfg(any(feature = "tui", test))]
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
    let verification = match summary.verification {
        // Never "passed" over a check that still fails, however old its
        // errors are (AGENTS.md rule 3).
        Some((true, checks))
            if summary.verification_informational && !summary.preexisting_failures.is_empty() =>
        {
            format!(
                "informational — no edits to verify; failing on the unchanged tree ({}): {}",
                named(checks),
                summary.preexisting_failures.join("; ")
            )
        }
        Some((true, checks)) if !summary.preexisting_failures.is_empty() => format!(
            "⚠️ failing before the task too — not caused by this change ({}): {}",
            named(checks),
            summary.preexisting_failures.join("; ")
        ),
        Some((true, checks)) => format!("passed ({})", named(checks)),
        Some((false, checks)) if summary.verification_informational => format!(
            "informational — no edits to verify; checks run during the task did not pass ({})",
            named(checks)
        ),
        Some((false, checks)) => format!("failed ({})", named(checks)),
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
    lines.push(format!("tokens: {} total{cost}", summary.total_tokens));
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

async fn run_local_tests(pattern: &str, format: &str) -> Result<()> {
    if !matches!(format, "json" | "text" | "pretty") {
        anyhow::bail!("Unsupported test output format: {}", format);
    }
    let args = local_test_command(pattern)?;
    let mut cmd = tokio::process::Command::new("cargo");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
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
            println!("{}", serde_json::to_string_pretty(&payload)?);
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
pub(crate) fn config_show(config: &Config, json: bool) -> Result<()> {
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
            serde_json::to_string_pretty(&payload)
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
}
