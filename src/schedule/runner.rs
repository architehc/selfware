//! Killswitch-gated, re-validated, bounded non-blocking runner for due
//! scheduled jobs.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::computer::notifications::{send_notification, NotifyUrgency};
use crate::safety::git_exec::apply_shell_git_env;
use crate::safety::killswitch::check_killswitch_with_home;
use crate::safety::process_env::sanitize_command_env;
use crate::safety::redact::redact_secrets;
use crate::tools::process_guard::{run_command_bounded, CommandRunError};
use crate::tools::shell_exec::default_shell;

use super::cron::parse_cron;
use super::store::{load_store, resolve_store_path, save_store};
use super::{
    evaluate_event_trigger_checked, validate_schedule_target, validate_schedule_workdir,
    DueJobResult, RunDueReport, ScheduleContext, ScheduleStatus, ValidatedWorkdir,
};

const MAX_CAPTURED_OUTPUT_BYTES: usize = 1024 * 1024;
const MAX_REPORT_SNIPPET_CHARS: usize = 8192;

/// Validated execution request passed to [`ScheduleTaskExecutor::execute_task`].
#[derive(Debug, Clone)]
pub struct ScheduleTaskRequest {
    pub job_id: String,
    pub job_name: String,
    pub task: String,
    pub workdir: PathBuf,
    pub effective_allowed: Vec<String>,
    pub effective_denied: Vec<String>,
    pub sandbox_enabled: bool,
    pub sandbox_image: String,
    pub timeout: Duration,
}

/// Structured outcome returned by a [`ScheduleTaskExecutor`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleTaskOutcome {
    pub ok: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub timed_out: bool,
}

/// Bounded async executor for natural-language scheduled `task` jobs.
#[async_trait::async_trait]
pub trait ScheduleTaskExecutor: Send + Sync {
    async fn execute_task(&self, req: &ScheduleTaskRequest) -> ScheduleTaskOutcome;
}

/// Configuration options for [`run_schedule_daemon`].
#[derive(Debug, Clone)]
pub struct ScheduleDaemonOptions {
    pub interval_secs: u64,
    pub max_ticks: Option<usize>,
    pub dry_run: bool,
}

impl Default for ScheduleDaemonOptions {
    fn default() -> Self {
        Self {
            interval_secs: 30,
            max_ticks: None,
            dry_run: false,
        }
    }
}

/// Summary report returned when [`run_schedule_daemon`] exits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleDaemonReport {
    pub ok: bool,
    pub status: ScheduleStatus,
    pub ticks: usize,
    pub total_executed: usize,
    pub total_failed: usize,
    pub notifications_sent: usize,
    pub stopped_reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report: Option<RunDueReport>,
}

fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        (collected, true)
    } else {
        (collected, false)
    }
}

/// Production [`ScheduleTaskExecutor`] backed by an unattended [`crate::agent::Agent`]
/// enforcing the unattended safety floor and container sandbox floor.
#[derive(Debug, Clone)]
pub struct AgentScheduleTaskExecutor {
    base_config: crate::config::Config,
}

impl AgentScheduleTaskExecutor {
    pub fn new(base_config: crate::config::Config) -> Self {
        Self { base_config }
    }

    pub fn build_task_config(&self, req: &ScheduleTaskRequest) -> crate::config::Config {
        let mut cfg = self.base_config.clone();
        cfg.execution_mode = crate::config::ExecutionMode::Daemon;
        cfg.yolo.enabled = true;
        cfg.yolo.unattended = true;
        cfg.yolo.allow_git_push = false;
        cfg.yolo.allow_destructive_shell = false;
        cfg.yolo.sandbox = cfg.yolo.sandbox || req.sandbox_enabled;
        if cfg.yolo.sandbox && !req.sandbox_image.trim().is_empty() {
            cfg.yolo.sandbox_image = Some(req.sandbox_image.clone());
        }
        let mut allowed = req.effective_allowed.clone();
        let wd_glob = format!("{}/**", req.workdir.display());
        if !allowed.contains(&wd_glob) {
            allowed.push(wd_glob);
        }
        cfg.safety.allowed_paths = allowed;
        cfg.safety.denied_paths = req.effective_denied.clone();
        cfg
    }
}

pub(crate) fn classify_agent_task_run_outcome(
    job_name: &str,
    run_result: anyhow::Result<Option<crate::agent::failure_mode::FailureMode>>,
) -> ScheduleTaskOutcome {
    match run_result {
        Ok(Some(fm)) if fm.is_clean_success() => ScheduleTaskOutcome {
            ok: true,
            summary: format!("Completed scheduled task `{job_name}`"),
            error: None,
            timed_out: false,
        },
        Ok(Some(fm)) => {
            let caveat = fm
                .clean_success_caveat()
                .unwrap_or_else(|| format!("non-clean outcome ({})", fm.kind.tag()));
            ScheduleTaskOutcome {
                ok: false,
                summary: format!("Scheduled task `{job_name}` finished with caveat: {caveat}"),
                error: Some(format!(
                    "Scheduled task `{job_name}` did not achieve clean success: {caveat}"
                )),
                timed_out: false,
            }
        }
        Ok(None) => ScheduleTaskOutcome {
            ok: false,
            summary: format!("Scheduled task `{job_name}` finished with unclassified outcome"),
            error: Some(format!(
                "Scheduled task `{job_name}` outcome not classified (missing FailureMode)"
            )),
            timed_out: false,
        },
        Err(err) => ScheduleTaskOutcome {
            ok: false,
            summary: String::new(),
            error: Some(err.to_string()),
            timed_out: false,
        },
    }
}

#[async_trait::async_trait]
impl ScheduleTaskExecutor for AgentScheduleTaskExecutor {
    async fn execute_task(&self, req: &ScheduleTaskRequest) -> ScheduleTaskOutcome {
        let cfg = self.build_task_config(req);
        let task = req.task.clone();
        let timeout = req.timeout;
        let timeout_msg = format!("Scheduled task timed out after {}s", timeout.as_secs());
        let run_result = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(req.workdir.clone()),
            async move {
                let mut agent = crate::agent::Agent::new(cfg).await?;
                agent
                    .run_task_bounded(&task, timeout, timeout_msg, true)
                    .await?;
                Ok::<Option<crate::agent::failure_mode::FailureMode>, anyhow::Error>(
                    agent.last_run_failure_mode().cloned(),
                )
            },
        )
        .await;
        match run_result {
            Err(err)
                if err
                    .chain()
                    .any(|c| c.is::<crate::api::client::WallClockBudgetExceeded>()) =>
            {
                ScheduleTaskOutcome {
                    ok: false,
                    summary: String::new(),
                    error: Some(format!(
                        "Scheduled task timed out after {}s",
                        req.timeout.as_secs()
                    )),
                    timed_out: true,
                }
            }
            other => classify_agent_task_run_outcome(&req.job_name, other),
        }
    }
}

fn preflight_sandbox_mount_and_runtime(
    ctx: &ScheduleContext,
    validated_wd: &ValidatedWorkdir,
) -> Result<(PathBuf, PathBuf), (&'static str, &'static str, String)> {
    let mount_dir =
        crate::tools::shell_exec::validate_sandbox_mount_dir(None, &validated_wd.canonical_path)
            .map_err(|e| {
                (
            "sandbox_mount_blocked",
            "Choose a non-symlinked, allowed workspace directory for container sandbox execution.",
            e.to_string(),
        )
            })?;
    let runtime_res = crate::tools::shell_exec::resolve_container_runtime_checked_with_env(
        ctx.env_override.as_ref(),
    );
    match runtime_res {
        Ok(Some((_name, runtime_path))) => Ok((mount_dir, runtime_path)),
        Ok(None) => Err((
            "sandbox_runtime_unavailable",
            "Install and start docker or podman (or check SELFWARE_CONTAINER_RUNTIME), or disable sandbox mode if running in a non-containerized environment.",
            "Container sandbox mode is enabled (--sandbox, [yolo].sandbox, or SELFWARE_SANDBOX=1), but no responsive docker or podman runtime was found".to_string(),
        )),
        Err(e) => Err((
            "sandbox_runtime_unavailable",
            "Install and start docker or podman (or check SELFWARE_CONTAINER_RUNTIME), or disable sandbox mode if running in a non-containerized environment.",
            e.to_string(),
        )),
    }
}

/// Execute due jobs from the schedule store (or preview due jobs when `dry_run`
/// is `true`). Without an active [`ScheduleTaskExecutor`], `task`-mode jobs
/// honestly report `queued_for_agent` without claiming execution.
pub async fn run_due_schedules(
    ctx: &ScheduleContext,
    dry_run: bool,
    now_rfc3339: Option<&str>,
) -> RunDueReport {
    run_due_schedules_with_executor(ctx, dry_run, now_rfc3339, None).await
}

/// Execute due jobs from the schedule store using an optional [`ScheduleTaskExecutor`]
/// for natural-language `task` jobs.
pub async fn run_due_schedules_with_executor(
    ctx: &ScheduleContext,
    dry_run: bool,
    now_rfc3339: Option<&str>,
    executor: Option<&dyn ScheduleTaskExecutor>,
) -> RunDueReport {
    let resolved_store = resolve_store_path(
        ctx.store_path.as_deref(),
        &ctx.cwd,
        ctx.home_override.as_deref(),
    );
    let store_display = resolved_store
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| {
            ctx.store_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "~/.selfware/schedules.json".to_string())
        });

    let now: DateTime<Utc> = match now_rfc3339 {
        Some(raw) => match DateTime::parse_from_rfc3339(raw.trim()) {
            Ok(dt) => dt.with_timezone(&Utc),
            Err(e) => {
                return RunDueReport {
                    ok: false,
                    status: ScheduleStatus::InvalidInput,
                    dry_run,
                    now: raw.to_string(),
                    store_path: store_display,
                    due: Vec::new(),
                    executed: Vec::new(),
                    skipped: Vec::new(),
                    failed_count: 0,
                    guardrails_triggered: Vec::new(),
                    remediation: vec![
                        "Pass `--now` as a valid RFC3339 timestamp, e.g. `2026-12-13T15:00:00Z`."
                            .to_string(),
                    ],
                    error: Some(format!("Invalid `--now` timestamp `{raw}`: {e}")),
                }
                .redacted();
            }
        },
        None => Utc::now(),
    };

    // 1. Killswitch check gates BOTH live execution and `--dry-run`.
    if let Err(ks_err) = check_killswitch_with_home(Some(&ctx.cwd), ctx.home_override.as_deref()) {
        return RunDueReport {
            ok: false,
            status: ScheduleStatus::BlockedByGuardrail,
            dry_run,
            now: now.to_rfc3339(),
            store_path: store_display,
            due: Vec::new(),
            executed: Vec::new(),
            skipped: Vec::new(),
            failed_count: 0,
            guardrails_triggered: vec!["killswitch_active".to_string()],
            remediation: vec![
                "Run `selfware killswitch reset` or unset `SELFWARE_KILLSWITCH` before running scheduled jobs."
                    .to_string(),
            ],
            error: Some(format!("Killswitch active: {ks_err}")),
        }
        .redacted();
    }

    // 2. Load store safely (refuses symlinks, never creates missing file).
    let store_path = match resolved_store {
        Ok(p) => p,
        Err(e) => {
            return RunDueReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                dry_run,
                now: now.to_rfc3339(),
                store_path: store_display,
                due: Vec::new(),
                executed: Vec::new(),
                skipped: Vec::new(),
                failed_count: 0,
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    let mut store = match load_store(&store_path) {
        Ok(s) => s,
        Err(e) => {
            return RunDueReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                dry_run,
                now: now.to_rfc3339(),
                store_path: store_path.display().to_string(),
                due: Vec::new(),
                executed: Vec::new(),
                skipped: Vec::new(),
                failed_count: 0,
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    let mut due = Vec::new();
    let mut executed = Vec::new();
    let mut skipped = Vec::new();
    let mut guardrails_triggered = Vec::new();
    let mut remediation = Vec::new();
    let mut failed_count = 0usize;
    let mut unexecuted_task_count = 0usize;
    let mut store_dirty = false;

    for job in &mut store.jobs {
        if !job.enabled {
            skipped.push(DueJobResult {
                id: job.id.clone(),
                name: job.name.clone(),
                cron: job.cron.clone(),
                workdir: job.workdir.clone(),
                status: "disabled".to_string(),
                executed: false,
                dry_run,
                command: job.command.clone(),
                task: job.task.clone(),
                exit_code: None,
                timed_out: false,
                duration_ms: 0,
                stdout: String::new(),
                stderr: String::new(),
                truncated: false,
                notify: job.notify,
                error: None,
            });
            continue;
        }

        let parsed_cron = match parse_cron(&job.cron) {
            Ok(c) => c,
            Err(err) => {
                failed_count += 1;
                guardrails_triggered.push("invalid_stored_cron".to_string());
                let res = DueJobResult {
                    id: job.id.clone(),
                    name: job.name.clone(),
                    cron: job.cron.clone(),
                    workdir: job.workdir.clone(),
                    status: "blocked".to_string(),
                    executed: false,
                    dry_run,
                    command: job.command.clone(),
                    task: job.task.clone(),
                    exit_code: None,
                    timed_out: false,
                    duration_ms: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                    truncated: false,
                    notify: job.notify,
                    error: Some(format!("Stored cron expression invalid: {err}")),
                };
                due.push(res.clone());
                skipped.push(res);
                continue;
            }
        };

        let last_run_dt = job
            .last_run_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc));

        if !parsed_cron.is_due(now, last_run_dt) {
            continue;
        }

        // Re-validate stored workdir & command/task at execution time to defend
        // against on-disk store tampering between `add` and `run-due`.
        let validated_wd = match validate_schedule_workdir(ctx, &job.workdir) {
            Ok(wd) => wd,
            Err(err) => {
                failed_count += 1;
                for g in &err.guardrails {
                    if !guardrails_triggered.contains(g) {
                        guardrails_triggered.push(g.clone());
                    }
                }
                for r in &err.remediation {
                    if !remediation.contains(r) {
                        remediation.push(r.clone());
                    }
                }
                if !dry_run {
                    job.last_status = Some("blocked".to_string());
                    job.updated_at = now.to_rfc3339();
                    store_dirty = true;
                }
                let res = DueJobResult {
                    id: job.id.clone(),
                    name: job.name.clone(),
                    cron: job.cron.clone(),
                    workdir: job.workdir.clone(),
                    status: "blocked".to_string(),
                    executed: false,
                    dry_run,
                    command: job.command.clone(),
                    task: job.task.clone(),
                    exit_code: None,
                    timed_out: false,
                    duration_ms: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                    truncated: false,
                    notify: job.notify,
                    error: Some(err.message),
                };
                due.push(res.clone());
                skipped.push(res);
                continue;
            }
        };

        if let Err(err) = validate_schedule_target(
            ctx,
            &validated_wd,
            job.command.as_deref(),
            job.task.as_deref(),
        ) {
            failed_count += 1;
            for g in &err.guardrails {
                if !guardrails_triggered.contains(g) {
                    guardrails_triggered.push(g.clone());
                }
            }
            for r in &err.remediation {
                if !remediation.contains(r) {
                    remediation.push(r.clone());
                }
            }
            if !dry_run {
                job.last_status = Some("blocked".to_string());
                job.updated_at = now.to_rfc3339();
                store_dirty = true;
            }
            let res = DueJobResult {
                id: job.id.clone(),
                name: job.name.clone(),
                cron: job.cron.clone(),
                workdir: job.workdir.clone(),
                status: "blocked".to_string(),
                executed: false,
                dry_run,
                command: job.command.clone(),
                task: job.task.clone(),
                exit_code: None,
                timed_out: false,
                duration_ms: 0,
                stdout: String::new(),
                stderr: String::new(),
                truncated: false,
                notify: job.notify,
                error: Some(err.message),
            };
            due.push(res.clone());
            skipped.push(res);
            continue;
        }

        let mut pending_trigger_fp: Option<String> = None;
        if let Some(ref trig) = job.event_trigger {
            match evaluate_event_trigger_checked(
                ctx,
                &validated_wd.canonical_path,
                trig,
                job.last_trigger_fingerprint.as_deref(),
            ) {
                Ok(eval) if eval.triggered => {
                    pending_trigger_fp = eval.fingerprint;
                }
                Ok(eval) => {
                    if !dry_run && job.last_trigger_fingerprint != eval.fingerprint {
                        job.last_trigger_fingerprint = eval.fingerprint;
                        job.updated_at = now.to_rfc3339();
                        store_dirty = true;
                    }
                    skipped.push(DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: validated_wd.display_path,
                        status: "trigger_not_met".to_string(),
                        executed: false,
                        dry_run,
                        command: job.command.clone(),
                        task: job.task.clone(),
                        exit_code: None,
                        timed_out: false,
                        duration_ms: 0,
                        stdout: eval.detail,
                        stderr: String::new(),
                        truncated: false,
                        notify: job.notify,
                        error: None,
                    });
                    continue;
                }
                Err(err) => {
                    failed_count += 1;
                    for g in &err.guardrails {
                        if !guardrails_triggered.contains(g) {
                            guardrails_triggered.push(g.clone());
                        }
                    }
                    for r in &err.remediation {
                        if !remediation.contains(r) {
                            remediation.push(r.clone());
                        }
                    }
                    if !dry_run {
                        job.last_status = Some("blocked".to_string());
                        job.updated_at = now.to_rfc3339();
                        store_dirty = true;
                    }
                    let res = DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: validated_wd.display_path,
                        status: "blocked".to_string(),
                        executed: false,
                        dry_run,
                        command: job.command.clone(),
                        task: job.task.clone(),
                        exit_code: None,
                        timed_out: false,
                        duration_ms: 0,
                        stdout: String::new(),
                        stderr: String::new(),
                        truncated: false,
                        notify: job.notify,
                        error: Some(err.message),
                    };
                    due.push(res.clone());
                    skipped.push(res);
                    continue;
                }
            }
        }

        // Enforce the unattended `shell_exec` safety floor (destructive commands,
        // force-push, sensitive-path reads, denied-glob reads, recursive reads)
        // in both dry-run and live modes.
        if let Some(ref cmd_str) = job.command {
            let yolo_mgr = crate::safety::yolo::YoloManager::new(crate::safety::yolo::YoloConfig {
                enabled: true,
                allow_git_push: false,
                allow_destructive_shell: false,
                allow_sandbox_destructive: false,
                denied_paths: validated_wd.effective_denied.clone(),
                ..Default::default()
            });
            let args = serde_json::json!({
                "command": cmd_str,
                "cwd": validated_wd.canonical_path.to_string_lossy(),
            });
            let decision = crate::tools::workspace_root::sync_scope(
                crate::tools::workspace_root::WorkspaceRoot::fixed(
                    validated_wd.canonical_path.clone(),
                ),
                || yolo_mgr.should_auto_approve("shell_exec", &args),
            );
            match decision {
                crate::safety::yolo::YoloDecision::AutoApprove => {}
                crate::safety::yolo::YoloDecision::Block(reason)
                | crate::safety::yolo::YoloDecision::RequireConfirmation(reason) => {
                    failed_count += 1;
                    let code = "unattended_shell_floor_blocked".to_string();
                    if !guardrails_triggered.contains(&code) {
                        guardrails_triggered.push(code);
                    }
                    let rem = "Use a non-destructive, workspace-scoped command without force-push, sensitive-path reads, or recursive-read violations.".to_string();
                    if !remediation.contains(&rem) {
                        remediation.push(rem);
                    }
                    if !dry_run {
                        job.last_status = Some("blocked".to_string());
                        job.updated_at = now.to_rfc3339();
                        store_dirty = true;
                    }
                    let res = DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: job.workdir.clone(),
                        status: "blocked".to_string(),
                        executed: false,
                        dry_run,
                        command: job.command.clone(),
                        task: job.task.clone(),
                        exit_code: None,
                        timed_out: false,
                        duration_ms: 0,
                        stdout: String::new(),
                        stderr: String::new(),
                        truncated: false,
                        notify: job.notify,
                        error: Some(format!(
                            "Blocked by unattended shell_exec safety floor: {reason}"
                        )),
                    };
                    due.push(res.clone());
                    skipped.push(res);
                    continue;
                }
            }
        }

        if dry_run {
            due.push(DueJobResult {
                id: job.id.clone(),
                name: job.name.clone(),
                cron: job.cron.clone(),
                workdir: validated_wd.display_path,
                status: "planned".to_string(),
                executed: false,
                dry_run: true,
                command: job.command.clone(),
                task: job.task.clone(),
                exit_code: None,
                timed_out: false,
                duration_ms: 0,
                stdout: String::new(),
                stderr: String::new(),
                truncated: false,
                notify: job.notify,
                error: None,
            });
            continue;
        }

        if let Some(ref cmd_str) = job.command {
            let timeout = Duration::from_secs(ctx.timeout_secs.clamp(1, 300));
            let (cmd, _sandbox_mask_guard) = if validated_wd.sandbox_enabled {
                let (mount_dir, runtime_path) =
                    match preflight_sandbox_mount_and_runtime(ctx, &validated_wd) {
                        Ok(pair) => pair,
                        Err((code_str, rem_str, err_msg)) => {
                            failed_count += 1;
                            let code = code_str.to_string();
                            if !guardrails_triggered.contains(&code) {
                                guardrails_triggered.push(code);
                            }
                            let rem = rem_str.to_string();
                            if !remediation.contains(&rem) {
                                remediation.push(rem);
                            }
                            job.last_status = Some("blocked".to_string());
                            job.updated_at = now.to_rfc3339();
                            store_dirty = true;
                            let res = DueJobResult {
                                id: job.id.clone(),
                                name: job.name.clone(),
                                cron: job.cron.clone(),
                                workdir: validated_wd.display_path,
                                status: "blocked".to_string(),
                                executed: false,
                                dry_run: false,
                                command: job.command.clone(),
                                task: None,
                                exit_code: None,
                                timed_out: false,
                                duration_ms: 0,
                                stdout: String::new(),
                                stderr: String::new(),
                                truncated: false,
                                notify: job.notify,
                                error: Some(err_msg),
                            };
                            due.push(res.clone());
                            skipped.push(res);
                            continue;
                        }
                    };
                let (mut c, mask_guard) =
                    match crate::tools::shell_exec::build_sandbox_container_command(
                        runtime_path.to_string_lossy().as_ref(),
                        &validated_wd.sandbox_image,
                        &mount_dir,
                        cmd_str,
                        &std::collections::HashMap::new(),
                    ) {
                        Ok(pair) => pair,
                        Err(e) => {
                            failed_count += 1;
                            let code = "sandbox_command_build_failed".to_string();
                            if !guardrails_triggered.contains(&code) {
                                guardrails_triggered.push(code);
                            }
                            job.last_status = Some("blocked".to_string());
                            job.updated_at = now.to_rfc3339();
                            store_dirty = true;
                            let res = DueJobResult {
                                id: job.id.clone(),
                                name: job.name.clone(),
                                cron: job.cron.clone(),
                                workdir: validated_wd.display_path,
                                status: "blocked".to_string(),
                                executed: false,
                                dry_run: false,
                                command: job.command.clone(),
                                task: None,
                                exit_code: None,
                                timed_out: false,
                                duration_ms: 0,
                                stdout: String::new(),
                                stderr: String::new(),
                                truncated: false,
                                notify: job.notify,
                                error: Some(e.to_string()),
                            };
                            due.push(res.clone());
                            skipped.push(res);
                            continue;
                        }
                    };
                if let Some(path_val) = ctx.env_override.as_ref().and_then(|m| m.get("PATH")) {
                    c.env("PATH", path_val);
                }
                c.stdin(Stdio::null());
                (c, Some(mask_guard))
            } else {
                let (shell, flag) = default_shell();
                let mut c = tokio::process::Command::new(shell);
                c.arg(flag).arg(cmd_str);
                c.current_dir(&validated_wd.canonical_path);
                c.stdin(Stdio::null());
                sanitize_command_env(&mut c);
                apply_shell_git_env(&mut c, &validated_wd.canonical_path);
                (c, None)
            };

            let started = Instant::now();
            match run_command_bounded(cmd, timeout, MAX_CAPTURED_OUTPUT_BYTES).await {
                Ok(out) => {
                    let duration_ms = started.elapsed().as_millis() as u64;
                    let stdout_lossy = String::from_utf8_lossy(&out.stdout);
                    let stderr_lossy = String::from_utf8_lossy(&out.stderr);
                    let clean_stdout = redact_secrets(&stdout_lossy);
                    let clean_stderr = redact_secrets(&stderr_lossy);
                    let (stdout_snip, trunc_out) =
                        truncate_chars(&clean_stdout, MAX_REPORT_SNIPPET_CHARS);
                    let (stderr_snip, trunc_err) =
                        truncate_chars(&clean_stderr, MAX_REPORT_SNIPPET_CHARS);
                    let success = out.success();
                    let exit_code = out.exit_code();
                    let any_trunc = out.any_stream_truncated();
                    let status_str = if success {
                        "ok"
                    } else {
                        failed_count += 1;
                        "failed"
                    };

                    job.last_run_at = Some(now.to_rfc3339());
                    job.last_status = Some(status_str.to_string());
                    job.last_exit_code = exit_code;
                    if pending_trigger_fp.is_some() {
                        job.last_trigger_fingerprint = pending_trigger_fp.clone();
                    }
                    job.updated_at = now.to_rfc3339();
                    store_dirty = true;

                    let res = DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: validated_wd.display_path,
                        status: status_str.to_string(),
                        executed: true,
                        dry_run: false,
                        command: job.command.clone(),
                        task: None,
                        exit_code,
                        timed_out: false,
                        duration_ms,
                        stdout: stdout_snip,
                        stderr: stderr_snip,
                        truncated: any_trunc || trunc_out || trunc_err,
                        notify: job.notify,
                        error: if !success {
                            Some(format!(
                                "Command exited with code {}",
                                exit_code.unwrap_or(-1)
                            ))
                        } else {
                            None
                        },
                    };
                    due.push(res.clone());
                    executed.push(res);
                }
                Err(CommandRunError::Timeout(dur)) => {
                    let duration_ms = started.elapsed().as_millis() as u64;
                    failed_count += 1;
                    job.last_run_at = Some(now.to_rfc3339());
                    job.last_status = Some("timed_out".to_string());
                    job.last_exit_code = None;
                    if pending_trigger_fp.is_some() {
                        job.last_trigger_fingerprint = pending_trigger_fp.clone();
                    }
                    job.updated_at = now.to_rfc3339();
                    store_dirty = true;

                    let res = DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: validated_wd.display_path,
                        status: "timed_out".to_string(),
                        executed: true,
                        dry_run: false,
                        command: job.command.clone(),
                        task: None,
                        exit_code: None,
                        timed_out: true,
                        duration_ms,
                        stdout: String::new(),
                        stderr: String::new(),
                        truncated: false,
                        notify: job.notify,
                        error: Some(format!("Command timed out after {}s", dur.as_secs())),
                    };
                    due.push(res.clone());
                    executed.push(res);
                }
                Err(e) => {
                    let duration_ms = started.elapsed().as_millis() as u64;
                    failed_count += 1;
                    job.last_run_at = Some(now.to_rfc3339());
                    job.last_status = Some("failed".to_string());
                    job.last_exit_code = None;
                    job.updated_at = now.to_rfc3339();
                    store_dirty = true;

                    let res = DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: validated_wd.display_path,
                        status: "failed".to_string(),
                        executed: false,
                        dry_run: false,
                        command: job.command.clone(),
                        task: None,
                        exit_code: None,
                        timed_out: false,
                        duration_ms,
                        stdout: String::new(),
                        stderr: String::new(),
                        truncated: false,
                        notify: job.notify,
                        error: Some(format!("Failed to execute scheduled command: {e}")),
                    };
                    due.push(res.clone());
                    skipped.push(res);
                }
            }
        } else if let (Some(exec), Some(task_str)) = (executor, job.task.clone()) {
            if validated_wd.sandbox_enabled {
                if let Err((code_str, rem_str, err_msg)) =
                    preflight_sandbox_mount_and_runtime(ctx, &validated_wd)
                {
                    failed_count += 1;
                    let code = code_str.to_string();
                    if !guardrails_triggered.contains(&code) {
                        guardrails_triggered.push(code);
                    }
                    let rem = rem_str.to_string();
                    if !remediation.contains(&rem) {
                        remediation.push(rem);
                    }
                    job.last_status = Some("blocked".to_string());
                    job.updated_at = now.to_rfc3339();
                    store_dirty = true;
                    let res = DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: validated_wd.display_path,
                        status: "blocked".to_string(),
                        executed: false,
                        dry_run: false,
                        command: None,
                        task: Some(task_str),
                        exit_code: None,
                        timed_out: false,
                        duration_ms: 0,
                        stdout: String::new(),
                        stderr: String::new(),
                        truncated: false,
                        notify: job.notify,
                        error: Some(err_msg),
                    };
                    due.push(res.clone());
                    skipped.push(res);
                    continue;
                }
            }

            let timeout = Duration::from_secs(ctx.timeout_secs.clamp(1, 600));
            let task_req = ScheduleTaskRequest {
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                task: task_str.clone(),
                workdir: validated_wd.canonical_path.clone(),
                effective_allowed: validated_wd.effective_allowed.clone(),
                effective_denied: validated_wd.effective_denied.clone(),
                sandbox_enabled: validated_wd.sandbox_enabled,
                sandbox_image: validated_wd.sandbox_image.clone(),
                timeout,
            };
            let started = Instant::now();
            let outer_backstop = timeout.saturating_add(Duration::from_secs(15));
            let outcome =
                match tokio::time::timeout(outer_backstop, exec.execute_task(&task_req)).await {
                    Ok(out) => out,
                    Err(_) => ScheduleTaskOutcome {
                        ok: false,
                        summary: String::new(),
                        error: Some(format!(
                            "Scheduled task timed out after {}s",
                            timeout.as_secs()
                        )),
                        timed_out: true,
                    },
                };
            let duration_ms = started.elapsed().as_millis() as u64;
            let clean_summary = redact_secrets(&outcome.summary);
            let (stdout_snip, trunc_out) = truncate_chars(&clean_summary, MAX_REPORT_SNIPPET_CHARS);
            let status_str = if outcome.timed_out {
                failed_count += 1;
                "timed_out"
            } else if outcome.ok {
                "ok"
            } else {
                failed_count += 1;
                "failed"
            };
            let exit_code = if outcome.timed_out {
                None
            } else if outcome.ok {
                Some(0)
            } else {
                Some(1)
            };
            job.last_run_at = Some(now.to_rfc3339());
            job.last_status = Some(status_str.to_string());
            job.last_exit_code = exit_code;
            if pending_trigger_fp.is_some() {
                job.last_trigger_fingerprint = pending_trigger_fp.clone();
            }
            job.updated_at = now.to_rfc3339();
            store_dirty = true;

            let res = DueJobResult {
                id: job.id.clone(),
                name: job.name.clone(),
                cron: job.cron.clone(),
                workdir: validated_wd.display_path,
                status: status_str.to_string(),
                executed: true,
                dry_run: false,
                command: None,
                task: Some(task_str),
                exit_code,
                timed_out: outcome.timed_out,
                duration_ms,
                stdout: stdout_snip,
                stderr: String::new(),
                truncated: trunc_out,
                notify: job.notify,
                error: outcome.error.map(|e| redact_secrets(&e).into_owned()),
            };
            due.push(res.clone());
            executed.push(res);
        } else {
            // Task-mode jobs cannot invoke an LLM inside the pre-config deterministic
            // runner; report `queued_for_agent` honestly without consuming the cron
            // minute (`last_run_at` untouched) or claiming success.
            unexecuted_task_count += 1;
            job.last_status = Some("queued_for_agent".to_string());
            job.last_exit_code = None;
            job.updated_at = now.to_rfc3339();
            store_dirty = true;
            let rem = "Run task-mode jobs inside an active agent session or convert the schedule to a bounded `--command` job.".to_string();
            if !remediation.contains(&rem) {
                remediation.push(rem);
            }

            let res = DueJobResult {
                id: job.id.clone(),
                name: job.name.clone(),
                cron: job.cron.clone(),
                workdir: validated_wd.display_path,
                status: "queued_for_agent".to_string(),
                executed: false,
                dry_run: false,
                command: None,
                task: job.task.clone(),
                exit_code: None,
                timed_out: false,
                duration_ms: 0,
                stdout: String::new(),
                stderr: String::new(),
                truncated: false,
                notify: job.notify,
                error: Some(
                    "Task-mode scheduled job requires an active agent session; recorded as queued_for_agent."
                        .to_string(),
                ),
            };
            due.push(res.clone());
            skipped.push(res);
        }
    }

    if store_dirty && !dry_run {
        if let Err(e) = save_store(&store_path, &store) {
            if let Some(code) = e.guardrail_code() {
                guardrails_triggered.push(code.to_string());
            }
            return RunDueReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                dry_run,
                now: now.to_rfc3339(),
                store_path: store_path.display().to_string(),
                due,
                executed,
                skipped,
                failed_count: failed_count + 1,
                guardrails_triggered,
                remediation,
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    }

    let ok = guardrails_triggered.is_empty() && failed_count == 0 && unexecuted_task_count == 0;
    let status = if !guardrails_triggered.is_empty() {
        ScheduleStatus::BlockedByGuardrail
    } else if failed_count > 0 || unexecuted_task_count > 0 {
        ScheduleStatus::ExecutionFailed
    } else if dry_run {
        ScheduleStatus::DryRunPlanned
    } else {
        ScheduleStatus::Ok
    };
    let error = if !guardrails_triggered.is_empty() {
        Some(format!(
            "Scheduled job execution blocked by guardrails ({})",
            guardrails_triggered.join(", ")
        ))
    } else if failed_count > 0 && unexecuted_task_count > 0 {
        Some(format!(
            "{failed_count} scheduled job(s) failed during execution and {unexecuted_task_count} task-mode job(s) remained queued_for_agent without execution"
        ))
    } else if failed_count > 0 {
        Some(format!(
            "{failed_count} scheduled job(s) failed during execution"
        ))
    } else if unexecuted_task_count > 0 {
        Some(format!(
            "{unexecuted_task_count} due task-mode scheduled job(s) remained queued_for_agent without execution"
        ))
    } else {
        None
    };

    RunDueReport {
        ok,
        status,
        dry_run,
        now: now.to_rfc3339(),
        store_path: store_path.display().to_string(),
        due,
        executed,
        skipped,
        failed_count,
        guardrails_triggered,
        remediation,
        error,
    }
    .redacted()
}

/// Run a live scheduler polling loop that evaluates cron & event triggers on
/// `options.interval_secs`, executes due commands and tasks (when `executor` is
/// supplied), and sends zero-injection OS desktop notifications for jobs with
/// `notify == true`. Stops immediately on active killswitch, `ctrl_c`, or
/// `options.max_ticks`.
pub async fn run_schedule_daemon(
    ctx: &ScheduleContext,
    options: ScheduleDaemonOptions,
    executor: Option<&dyn ScheduleTaskExecutor>,
) -> ScheduleDaemonReport {
    let interval = Duration::from_secs(options.interval_secs.clamp(1, 3600));
    let mut ticks = 0usize;
    let mut total_executed = 0usize;
    let mut total_failed = 0usize;
    let mut total_unexecuted_tasks = 0usize;
    let mut any_tick_not_ok = false;
    let mut notifications_sent = 0usize;
    let mut last_report: Option<RunDueReport>;

    loop {
        if let Err(ks_err) =
            check_killswitch_with_home(Some(&ctx.cwd), ctx.home_override.as_deref())
        {
            return ScheduleDaemonReport {
                ok: false,
                status: ScheduleStatus::BlockedByGuardrail,
                ticks,
                total_executed,
                total_failed,
                notifications_sent,
                stopped_reason: format!("killswitch_active: {ks_err}"),
                last_report: None,
            };
        }

        let report = run_due_schedules_with_executor(ctx, options.dry_run, None, executor).await;
        ticks += 1;
        total_executed += report.executed.len();
        total_failed += report.failed_count;
        total_unexecuted_tasks += report.unexecuted_task_count();
        any_tick_not_ok |= !report.ok;

        if !options.dry_run {
            for item in &report.due {
                if !item.notify || item.status == "queued_for_agent" || item.status == "planned" {
                    continue;
                }
                let urgency = if item.status == "ok" {
                    NotifyUrgency::Normal
                } else {
                    NotifyUrgency::Critical
                };
                let title = format!("Selfware schedule `{}`: {}", item.name, item.status);
                let body = if !item.stdout.trim().is_empty() {
                    item.stdout.clone()
                } else if let Some(ref err) = item.error {
                    err.clone()
                } else {
                    format!("Scheduled job `{}` finished ({})", item.id, item.status)
                };
                if send_notification(&title, &body, urgency).await.is_ok() {
                    notifications_sent += 1;
                }
            }
        }

        let ks_blocked = report
            .guardrails_triggered
            .iter()
            .any(|g| g == "killswitch_active");
        last_report = Some(report);

        if ks_blocked {
            return ScheduleDaemonReport {
                ok: false,
                status: ScheduleStatus::BlockedByGuardrail,
                ticks,
                total_executed,
                total_failed,
                notifications_sent,
                stopped_reason: "killswitch_active".to_string(),
                last_report,
            };
        }

        let daemon_ok = total_failed == 0 && total_unexecuted_tasks == 0 && !any_tick_not_ok;
        let daemon_status = if daemon_ok {
            ScheduleStatus::Ok
        } else {
            ScheduleStatus::ExecutionFailed
        };

        if options.max_ticks.is_some_and(|max| ticks >= max) {
            return ScheduleDaemonReport {
                ok: daemon_ok,
                status: daemon_status,
                ticks,
                total_executed,
                total_failed,
                notifications_sent,
                stopped_reason: "max_ticks_reached".to_string(),
                last_report,
            };
        }

        tokio::select! {
            _ = tokio::time::sleep(interval) => {}
            _ = tokio::signal::ctrl_c() => {
                return ScheduleDaemonReport {
                    ok: daemon_ok,
                    status: daemon_status,
                    ticks,
                    total_executed,
                    total_failed,
                    notifications_sent,
                    stopped_reason: "signal_received".to_string(),
                    last_report,
                };
            }
        }
    }
}
