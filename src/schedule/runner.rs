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
    evaluate_event_trigger_checked, parse_offline_guard_bool, validate_schedule_target,
    validate_schedule_workdir, DueJobResult, RunDueReport, ScheduleContext, ScheduleStatus,
    ValidatedWorkdir,
};

const MAX_CAPTURED_OUTPUT_BYTES: usize = 1024 * 1024;
const MAX_REPORT_SNIPPET_CHARS: usize = 8192;

#[cfg(test)]
std::thread_local! {
    static TEST_SCHEDULE_SHELL_OVERRIDE: std::cell::RefCell<Option<(String, String)>> =
        const { std::cell::RefCell::new(None) };
}

fn schedule_shell() -> (String, String) {
    #[cfg(test)]
    if let Some(pair) = TEST_SCHEDULE_SHELL_OVERRIDE.with(|c| c.borrow().clone()) {
        return pair;
    }
    let (sh, flag) = default_shell();
    (sh.to_string(), flag.to_string())
}

fn truncate_utc_minute(dt: DateTime<Utc>) -> DateTime<Utc> {
    use chrono::Timelike;
    dt.with_second(0)
        .and_then(|d| d.with_nanosecond(0))
        .unwrap_or(dt)
}

fn same_minute_spawn_backoff_remaining_secs(
    now: DateTime<Utc>,
    last_spawn_error_at: Option<&str>,
    spawn_retry_count: u32,
) -> Option<i64> {
    let raw = last_spawn_error_at?;
    let last_err = DateTime::parse_from_rfc3339(raw).ok()?.with_timezone(&Utc);
    if truncate_utc_minute(last_err) != truncate_utc_minute(now) {
        return None;
    }
    let shift = spawn_retry_count.saturating_sub(1).min(3);
    let backoff_secs = (5_i64 << shift).min(30);
    let elapsed = (now - last_err).num_seconds();
    if elapsed < 0 {
        return None;
    }
    (elapsed < backoff_secs).then_some(backoff_secs - elapsed)
}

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
    pub offline_mode: bool,
    pub env_override: Option<std::collections::BTreeMap<String, String>>,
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
    /// Optional synchronous preflight validation run before dry-run/execution.
    /// Returns `Err((guardrail_code, remediation, error_message))` to block execution.
    fn preflight_task(&self, _req: &ScheduleTaskRequest) -> Result<(), (String, String, String)> {
        Ok(())
    }

    async fn execute_task(&self, req: &ScheduleTaskRequest) -> ScheduleTaskOutcome;
}

const SCHEDULE_TASK_OFFLINE_REMEDIATION: &str = "Point `[endpoint]` / `--endpoint` to a local loopback model server (`http://127.0.0.1:...`, `http://[::1]:...`, or `http://localhost:...`) and keep scheduled tasks scoped to local/loopback resources, or disable `--offline` / `SELFWARE_OFFLINE` / `[agent] offline_mode`.";

fn enforce_offline_task_prompt_urls(task: &str) -> Result<(), (String, String, String)> {
    for raw_tok in task
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '"' | '\'' | '`'))
    {
        let mut candidate = raw_tok
            .trim_start_matches('[')
            .trim_end_matches(['.', ',', ';', '!', '?']);
        while candidate.ends_with(']')
            && candidate.bytes().filter(|&b| b == b']').count()
                > candidate.bytes().filter(|&b| b == b'[').count()
        {
            candidate = &candidate[..candidate.len() - 1];
            candidate = candidate.trim_end_matches(['.', ',', ';', '!', '?']);
        }
        if candidate.is_empty() {
            continue;
        }
        let lower = candidate.to_ascii_lowercase();
        let http_equiv = if lower.starts_with("http://") || lower.starts_with("https://") {
            Some(candidate.to_string())
        } else if lower.starts_with("ws://") {
            Some(format!("http://{}", &candidate[5..]))
        } else if lower.starts_with("wss://") {
            Some(format!("https://{}", &candidate[6..]))
        } else if lower.starts_with("ftp://")
            || lower.starts_with("ftps://")
            || lower.starts_with("ssh://")
        {
            let err = crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint(
                "schedule_task_prompt",
                candidate,
            );
            return Err((
                err.code().to_string(),
                SCHEDULE_TASK_OFFLINE_REMEDIATION.to_string(),
                err.to_string(),
            ));
        } else {
            None
        };
        if let Some(ref check_url) = http_equiv {
            if !crate::boot::offline_fallback::is_offline_loopback_url(check_url) {
                let err = crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint(
                    "schedule_task_prompt",
                    candidate,
                );
                return Err((
                    err.code().to_string(),
                    SCHEDULE_TASK_OFFLINE_REMEDIATION.to_string(),
                    err.to_string(),
                ));
            }
        }
    }
    Ok(())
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
        let env_endpoint = req
            .env_override
            .as_ref()
            .and_then(|map| map.get("SELFWARE_ENDPOINT"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(ep) = env_endpoint {
            cfg.endpoint = ep;
        }
        let env_offline = match req.env_override.as_ref() {
            Some(map) => map
                .get("SELFWARE_OFFLINE")
                .is_some_and(|v| parse_offline_guard_bool(v)),
            None => std::env::var("SELFWARE_OFFLINE")
                .ok()
                .is_some_and(|v| parse_offline_guard_bool(&v)),
        };
        let wd_access = crate::access::AccessConfigContext::probe_with_env(
            None,
            &req.workdir,
            None,
            None,
            req.env_override.as_ref(),
        );
        let wd_cfg_offline = wd_access.global_agent_offline_mode == Some(true)
            || wd_access.agent_offline_mode == Some(true);
        cfg.agent.offline_mode = cfg.agent.offline_mode
            || req.offline_mode
            || crate::boot::offline_fallback::is_process_offline_mode()
            || env_offline
            || wd_cfg_offline;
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
    fn preflight_task(&self, req: &ScheduleTaskRequest) -> Result<(), (String, String, String)> {
        let cfg = self.build_task_config(req);
        if cfg.agent.offline_mode {
            enforce_offline_task_prompt_urls(&req.task)?;
            if !crate::boot::offline_fallback::is_offline_loopback_url(&cfg.endpoint) {
                let err = crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint(
                    "schedule_task_llm_endpoint",
                    &cfg.endpoint,
                );
                return Err((
                    err.code().to_string(),
                    SCHEDULE_TASK_OFFLINE_REMEDIATION.to_string(),
                    err.to_string(),
                ));
            }
            for profile in cfg.models.values() {
                if !profile.endpoint.trim().is_empty()
                    && !crate::boot::offline_fallback::is_offline_loopback_url(&profile.endpoint)
                {
                    let err =
                        crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint(
                            "schedule_task_model_profile_endpoint",
                            &profile.endpoint,
                        );
                    return Err((
                        err.code().to_string(),
                        SCHEDULE_TASK_OFFLINE_REMEDIATION.to_string(),
                        err.to_string(),
                    ));
                }
            }
        }
        Ok(())
    }

    async fn execute_task(&self, req: &ScheduleTaskRequest) -> ScheduleTaskOutcome {
        if let Err((_code, _rem, err_msg)) = self.preflight_task(req) {
            return ScheduleTaskOutcome {
                ok: false,
                summary: String::new(),
                error: Some(err_msg),
                timed_out: false,
            };
        }
        let cfg = self.build_task_config(req);
        #[cfg(not(test))]
        if cfg.agent.offline_mode {
            crate::boot::offline_fallback::set_process_offline_mode(true);
        }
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

            if validated_wd.offline_mode {
                let env_map: std::collections::HashMap<String, String> = ctx
                    .env_override
                    .as_ref()
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                    .unwrap_or_default();
                if let Err(off_err) = crate::tools::enforce_offline_shell_command_when(
                    true,
                    cmd_str,
                    &env_map,
                    Some(&validated_wd.canonical_path),
                    "schedule_run_due",
                ) {
                    failed_count += 1;
                    let code = "offline_egress_blocked".to_string();
                    if !guardrails_triggered.contains(&code) {
                        guardrails_triggered.push(code);
                    }
                    let rem = "Disable `--offline` / `SELFWARE_OFFLINE` / `[agent] offline_mode`, or restrict scheduled commands to local/loopback operations (passing `--offline --ignore-scripts` for JS package managers).".to_string();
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
                        error: Some(format!("{off_err:#}")),
                    };
                    due.push(res.clone());
                    skipped.push(res);
                    continue;
                }
            }
        } else if let Some(ref task_str) = job.task {
            let preflight_timeout = Duration::from_secs(ctx.timeout_secs.clamp(1, 600));
            let preflight_req = ScheduleTaskRequest {
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                task: task_str.clone(),
                workdir: validated_wd.canonical_path.clone(),
                effective_allowed: validated_wd.effective_allowed.clone(),
                effective_denied: validated_wd.effective_denied.clone(),
                sandbox_enabled: validated_wd.sandbox_enabled,
                sandbox_image: validated_wd.sandbox_image.clone(),
                offline_mode: validated_wd.offline_mode,
                env_override: ctx.env_override.clone(),
                timeout: preflight_timeout,
            };
            let preflight_err = if validated_wd.offline_mode {
                enforce_offline_task_prompt_urls(task_str)
                    .and_then(|()| match executor {
                        Some(exec) => exec.preflight_task(&preflight_req),
                        None => match validated_wd.configured_endpoint.as_deref() {
                            Some(ep)
                                if !crate::boot::offline_fallback::is_offline_loopback_url(ep) =>
                            {
                                let err = crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint(
                                    "schedule_task_llm_endpoint",
                                    ep,
                                );
                                Err((
                                    err.code().to_string(),
                                    SCHEDULE_TASK_OFFLINE_REMEDIATION.to_string(),
                                    err.to_string(),
                                ))
                            }
                            _ => Ok(()),
                        },
                    })
                    .err()
            } else {
                executor.and_then(|exec| exec.preflight_task(&preflight_req).err())
            };
            if let Some((code, rem, err_msg)) = preflight_err {
                failed_count += 1;
                if !guardrails_triggered.contains(&code) {
                    guardrails_triggered.push(code);
                }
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
                    workdir: validated_wd.display_path,
                    status: "blocked".to_string(),
                    executed: false,
                    dry_run,
                    command: None,
                    task: job.task.clone(),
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
            if let Some(rem_secs) = same_minute_spawn_backoff_remaining_secs(
                now,
                job.last_spawn_error_at.as_deref(),
                job.spawn_retry_count,
            ) {
                failed_count += 1;
                let res = DueJobResult {
                    id: job.id.clone(),
                    name: job.name.clone(),
                    cron: job.cron.clone(),
                    workdir: validated_wd.display_path,
                    status: "retry_backoff".to_string(),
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
                    notify: false,
                    error: Some(format!(
                        "Previous spawn failed in this cron minute; retrying after {rem_secs}s bounded backoff"
                    )),
                };
                due.push(res.clone());
                skipped.push(res);
                continue;
            }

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
                let mut sandbox_env = std::collections::HashMap::new();
                if validated_wd.offline_mode {
                    for &(k, v) in crate::tools::OFFLINE_CHILD_ENV_VARS {
                        sandbox_env.insert(k.to_string(), v.to_string());
                    }
                }
                let (mut c, mask_guard) =
                    match crate::tools::shell_exec::build_sandbox_container_command(
                        runtime_path.to_string_lossy().as_ref(),
                        &validated_wd.sandbox_image,
                        &mount_dir,
                        cmd_str,
                        &sandbox_env,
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
                let (shell, flag) = schedule_shell();
                let mut c = tokio::process::Command::new(shell);
                c.arg(flag).arg(cmd_str);
                c.current_dir(&validated_wd.canonical_path);
                c.stdin(Stdio::null());
                sanitize_command_env(&mut c);
                apply_shell_git_env(&mut c, &validated_wd.canonical_path);
                crate::tools::apply_offline_child_env_when(&mut c, validated_wd.offline_mode);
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
                    job.last_spawn_error_at = None;
                    job.spawn_retry_count = 0;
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
                    job.last_spawn_error_at = None;
                    job.spawn_retry_count = 0;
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
                    // Do NOT update `job.last_run_at` when the child process failed to spawn:
                    // consuming the cron minute would permanently drop this scheduled tick on
                    // a transient spawn failure (`EAGAIN`/`EMFILE`/missing shell). Record
                    // `last_spawn_error_at` + `spawn_retry_count` for bounded intra-minute backoff.
                    let same_min_prev = job
                        .last_spawn_error_at
                        .as_deref()
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                        .map(|dt| dt.with_timezone(&Utc))
                        .is_some_and(|dt| truncate_utc_minute(dt) == truncate_utc_minute(now));
                    job.spawn_retry_count = if same_min_prev {
                        job.spawn_retry_count.saturating_add(1)
                    } else {
                        1
                    };
                    job.last_spawn_error_at = Some(now.to_rfc3339());
                    job.last_status = Some("spawn_failed".to_string());
                    job.last_exit_code = None;
                    job.updated_at = now.to_rfc3339();
                    store_dirty = true;

                    let res = DueJobResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        cron: job.cron.clone(),
                        workdir: validated_wd.display_path,
                        status: "spawn_failed".to_string(),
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
                offline_mode: validated_wd.offline_mode,
                env_override: ctx.env_override.clone(),
                timeout,
            };
            let live_preflight = if validated_wd.offline_mode {
                enforce_offline_task_prompt_urls(&task_str)
                    .and_then(|()| exec.preflight_task(&task_req))
            } else {
                exec.preflight_task(&task_req)
            };
            if let Err((code, rem, err_msg)) = live_preflight {
                failed_count += 1;
                if !guardrails_triggered.contains(&code) {
                    guardrails_triggered.push(code);
                }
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
            let offline_blocked = !outcome.ok
                && outcome.error.as_deref().is_some_and(|e| {
                    e.contains(crate::boot::offline_fallback::OFFLINE_EGRESS_BLOCKED_CODE)
                });
            if offline_blocked {
                failed_count += 1;
                let code = crate::boot::offline_fallback::OFFLINE_EGRESS_BLOCKED_CODE.to_string();
                if !guardrails_triggered.contains(&code) {
                    guardrails_triggered.push(code);
                }
                let rem = SCHEDULE_TASK_OFFLINE_REMEDIATION.to_string();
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
                    duration_ms,
                    stdout: stdout_snip,
                    stderr: String::new(),
                    truncated: trunc_out,
                    notify: job.notify,
                    error: outcome.error.map(|e| redact_secrets(&e).into_owned()),
                };
                due.push(res.clone());
                skipped.push(res);
                continue;
            }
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

#[cfg(test)]
mod shard4a_schedule_offline_and_spawn_retry_tests {
    use super::*;
    use crate::schedule::{add_schedule, ScheduleAddRequest, ScheduleContext, ScheduleStatus};
    use std::collections::BTreeMap;

    struct ScopedShellOverride(Option<(String, String)>);
    impl ScopedShellOverride {
        fn set(shell: &str, flag: &str) -> Self {
            let prev = TEST_SCHEDULE_SHELL_OVERRIDE
                .with(|c| c.replace(Some((shell.to_string(), flag.to_string()))));
            Self(prev)
        }
    }
    impl Drop for ScopedShellOverride {
        fn drop(&mut self) {
            let prev = self.0.take();
            TEST_SCHEDULE_SHELL_OVERRIDE.with(|c| {
                *c.borrow_mut() = prev;
            });
        }
    }

    #[tokio::test]
    async fn scheduled_commands_enforce_offline_gate_via_env_and_config_offline_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let store_path = tmp.path().join("schedules.json");

        let mut base_ctx = ScheduleContext::for_cwd(ws.clone());
        base_ctx.store_path = Some(store_path.clone());
        base_ctx.home_override = Some(tmp.path().to_path_buf());

        let added_net = add_schedule(
            &base_ctx,
            &ScheduleAddRequest {
                name: "net-ping".to_string(),
                cron: "0 * * * *".to_string(),
                command: Some("curl -s https://api.example.com/ping".to_string()),
                task: None,
                workdir: Some(ws.display().to_string()),
                enabled: true,
            },
        );
        assert!(added_net.ok, "{added_net:?}");

        let added_npm = add_schedule(
            &base_ctx,
            &ScheduleAddRequest {
                name: "npm-no-ignore-scripts".to_string(),
                cron: "0 * * * *".to_string(),
                command: Some("npm install --offline".to_string()),
                task: None,
                workdir: Some(ws.display().to_string()),
                enabled: true,
            },
        );
        assert!(added_npm.ok, "{added_npm:?}");

        let added_local = add_schedule(
            &base_ctx,
            &ScheduleAddRequest {
                name: "local-echo".to_string(),
                cron: "0 * * * *".to_string(),
                command: Some("printf '%s' \"$CARGO_NET_OFFLINE\"".to_string()),
                task: None,
                workdir: Some(ws.display().to_string()),
                enabled: true,
            },
        );
        assert!(added_local.ok, "{added_local:?}");

        // 1. Offline mode via SELFWARE_OFFLINE=1 in env_override blocks both remote curl and
        //    `npm install --offline` (missing `--ignore-scripts`), while running local command
        //    with OFFLINE_CHILD_ENV_VARS injected.
        let mut env_offline_ctx = base_ctx.clone();
        let mut env_map = BTreeMap::new();
        env_map.insert("SELFWARE_OFFLINE".to_string(), "1".to_string());
        env_offline_ctx.env_override = Some(env_map);

        let rep_env =
            run_due_schedules(&env_offline_ctx, false, Some("2026-12-20T10:00:00Z")).await;
        assert!(!rep_env.ok);
        assert_eq!(rep_env.status, ScheduleStatus::BlockedByGuardrail);
        assert!(rep_env
            .guardrails_triggered
            .contains(&"offline_egress_blocked".to_string()));
        assert_eq!(rep_env.executed.len(), 1);
        assert_eq!(rep_env.executed[0].name, "local-echo");
        assert_eq!(rep_env.executed[0].stdout.trim(), "true");

        let blocked_names: Vec<&str> = rep_env
            .skipped
            .iter()
            .filter(|r| r.status == "blocked")
            .map(|r| r.name.as_str())
            .collect();
        assert!(blocked_names.contains(&"net-ping"));
        assert!(blocked_names.contains(&"npm-no-ignore-scripts"));

        // 2. Offline mode via `[agent] offline_mode = true` in selfware.toml (even with
        //    SELFWARE_OFFLINE unset) ALSO blocks remote egress before spawning.
        let cfg_path = ws.join("selfware.toml");
        std::fs::write(&cfg_path, "[agent]\noffline_mode = true\n").unwrap();
        let mut cfg_offline_ctx = base_ctx.clone();
        cfg_offline_ctx.explicit_config = Some(cfg_path);
        cfg_offline_ctx.env_override = Some(BTreeMap::new());

        let rep_cfg =
            run_due_schedules(&cfg_offline_ctx, false, Some("2026-12-20T11:00:00Z")).await;
        assert!(!rep_cfg.ok);
        assert_eq!(rep_cfg.status, ScheduleStatus::BlockedByGuardrail);
        assert!(rep_cfg
            .guardrails_triggered
            .contains(&"offline_egress_blocked".to_string()));
        assert_eq!(rep_cfg.executed.len(), 1);
        assert_eq!(rep_cfg.executed[0].name, "local-echo");
    }

    #[tokio::test]
    async fn schedule_spawn_failure_does_not_consume_cron_minute_and_retries_after_bounded_backoff()
    {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let store_path = tmp.path().join("schedules.json");

        let mut ctx = ScheduleContext::for_cwd(ws.clone());
        ctx.store_path = Some(store_path.clone());
        ctx.home_override = Some(tmp.path().to_path_buf());
        ctx.env_override = Some(BTreeMap::new());

        let added = add_schedule(
            &ctx,
            &ScheduleAddRequest {
                name: "transient-spawn".to_string(),
                cron: "15 * * * *".to_string(),
                command: Some("echo recovered-ok".to_string()),
                task: None,
                workdir: Some(ws.display().to_string()),
                enabled: true,
            },
        );
        assert!(added.ok, "{added:?}");

        // 1. Force a genuine OS spawn failure (`ENOENT` on shell binary) at 15:15:00Z.
        let fail_rep = {
            let _bad_shell =
                ScopedShellOverride::set("/nonexistent/selfware-transient-missing-shell", "-c");
            run_due_schedules(&ctx, false, Some("2026-12-20T15:15:00Z")).await
        };
        assert!(!fail_rep.ok);
        assert_eq!(fail_rep.failed_count, 1);
        assert!(fail_rep.executed.is_empty());
        assert_eq!(fail_rep.due.len(), 1);
        assert_eq!(fail_rep.due[0].status, "spawn_failed");
        assert!(!fail_rep.due[0].executed);

        let after_fail = load_store(&store_path).unwrap();
        assert!(
            after_fail.jobs[0].last_run_at.is_none(),
            "spawn failure must NOT consume last_run_at for the cron minute"
        );
        assert_eq!(
            after_fail.jobs[0].last_status.as_deref(),
            Some("spawn_failed")
        );
        assert_eq!(after_fail.jobs[0].spawn_retry_count, 1);
        assert!(after_fail.jobs[0].last_spawn_error_at.is_some());

        // 2. Rapid poll 2s later within the same minute (15:15:02Z < 5s backoff) throttles via bounded backoff.
        let backoff_rep = run_due_schedules(&ctx, false, Some("2026-12-20T15:15:02Z")).await;
        assert!(!backoff_rep.ok);
        assert!(backoff_rep.executed.is_empty());
        assert_eq!(backoff_rep.due.len(), 1);
        assert_eq!(backoff_rep.due[0].status, "retry_backoff");

        // 3. Poll after backoff elapses within the SAME cron minute (15:15:06Z >= 5s) retries and succeeds!
        let retry_ok = run_due_schedules(&ctx, false, Some("2026-12-20T15:15:06Z")).await;
        assert!(
            retry_ok.ok,
            "retry within same cron minute failed: {retry_ok:?}"
        );
        assert_eq!(retry_ok.executed.len(), 1);
        assert_eq!(retry_ok.executed[0].status, "ok");
        assert!(retry_ok.executed[0].stdout.contains("recovered-ok"));

        let after_recovery = load_store(&store_path).unwrap();
        assert!(
            after_recovery.jobs[0].last_run_at.is_some(),
            "successful retry must record last_run_at"
        );
        assert!(after_recovery.jobs[0].last_spawn_error_at.is_none());
        assert_eq!(after_recovery.jobs[0].spawn_retry_count, 0);

        // 4. Further polls in the same 15:15 minute do not duplicate execution.
        let dedup_rep = run_due_schedules(&ctx, false, Some("2026-12-20T15:15:40Z")).await;
        assert!(dedup_rep.ok);
        assert!(dedup_rep.due.is_empty());
        assert!(dedup_rep.executed.is_empty());
    }

    #[tokio::test]
    async fn p2_3_scheduled_tasks_enforce_offline_mode_via_env_override_and_loopback_endpoint_preflight(
    ) {
        use std::sync::{Arc, Mutex};

        struct RecordingExec {
            seen: Arc<Mutex<Vec<ScheduleTaskRequest>>>,
            force_offline_error: bool,
        }

        #[async_trait::async_trait]
        impl ScheduleTaskExecutor for RecordingExec {
            async fn execute_task(&self, req: &ScheduleTaskRequest) -> ScheduleTaskOutcome {
                self.seen.lock().unwrap().push(req.clone());
                if self.force_offline_error {
                    ScheduleTaskOutcome {
                        ok: false,
                        summary: String::new(),
                        error: Some(
                            "offline_egress_blocked: tool refused remote HTTP egress".to_string(),
                        ),
                        timed_out: false,
                    }
                } else {
                    ScheduleTaskOutcome {
                        ok: true,
                        summary: "completed local offline summary".to_string(),
                        error: None,
                        timed_out: false,
                    }
                }
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let store_path = tmp.path().join("schedules.json");

        // Ensure process-wide SELFWARE_OFFLINE is NOT mutated: test strictly via `ctx.env_override`.
        let mut ctx = ScheduleContext::for_cwd(ws.clone());
        ctx.store_path = Some(store_path.clone());
        ctx.home_override = Some(tmp.path().to_path_buf());
        let mut env_map = BTreeMap::new();
        env_map.insert("SELFWARE_OFFLINE".to_string(), "1".to_string());
        ctx.env_override = Some(env_map.clone());

        let added = add_schedule(
            &ctx,
            &ScheduleAddRequest {
                name: "offline-task-digest".to_string(),
                cron: "0 * * * *".to_string(),
                command: None,
                task: Some("summarize workspace git status".to_string()),
                workdir: Some(ws.display().to_string()),
                enabled: true,
            },
        );
        assert!(added.ok, "{added:?}");

        // (a) `ctx.env_override` with `SELFWARE_OFFLINE=1` propagates `req.offline_mode = true`
        //     and `req.env_override` into `ScheduleTaskRequest`, and `build_task_config` sets
        //     `cfg.agent.offline_mode = true` without mutating process env.
        let seen = Arc::new(Mutex::new(Vec::new()));
        let rec_exec = RecordingExec {
            seen: Arc::clone(&seen),
            force_offline_error: false,
        };
        let rep_ok = run_due_schedules_with_executor(
            &ctx,
            false,
            Some("2026-12-21T08:00:00Z"),
            Some(&rec_exec),
        )
        .await;
        assert!(rep_ok.ok, "{rep_ok:?}");
        let captured = {
            let guard = seen.lock().unwrap();
            assert_eq!(guard.len(), 1);
            guard[0].clone()
        };
        assert!(
            captured.offline_mode,
            "req.offline_mode must be true via ctx.env_override"
        );
        assert_eq!(
            captured
                .env_override
                .as_ref()
                .and_then(|m| m.get("SELFWARE_OFFLINE"))
                .map(String::as_str),
            Some("1")
        );

        let mut base_online_cfg = crate::config::Config::default();
        base_online_cfg.agent.offline_mode = false;
        base_online_cfg.endpoint = "http://127.0.0.1:11434/v1".to_string();
        let loopback_agent_exec = AgentScheduleTaskExecutor::new(base_online_cfg.clone());
        let built_from_req = loopback_agent_exec.build_task_config(&captured);
        assert!(
            built_from_req.agent.offline_mode,
            "build_task_config must honor req.offline_mode / req.env_override"
        );

        // Even if a direct caller constructs `ScheduleTaskRequest` with `offline_mode: false`
        // while `env_override` carries `SELFWARE_OFFLINE=1` (or `SELFWARE_CONFIG` with offline_mode),
        // `build_task_config` honors `req.env_override` without touching `std::env::var`.
        let mut direct_req = captured.clone();
        direct_req.offline_mode = false;
        assert!(
            loopback_agent_exec
                .build_task_config(&direct_req)
                .agent
                .offline_mode
        );

        let custom_cfg_path = tmp.path().join("custom_offline.toml");
        std::fs::write(&custom_cfg_path, "[agent]\noffline_mode = true\n").unwrap();
        let mut cfg_env = BTreeMap::new();
        cfg_env.insert(
            "SELFWARE_CONFIG".to_string(),
            custom_cfg_path.display().to_string(),
        );
        direct_req.env_override = Some(cfg_env);
        assert!(
            loopback_agent_exec
                .build_task_config(&direct_req)
                .agent
                .offline_mode,
            "build_task_config must pass req.env_override into AccessConfigContext::probe_with_env"
        );

        // (b) Under offline mode, a scheduled `task` job with a non-loopback `base_config.endpoint`
        //     is blocked preflight in BOTH dry-run and live mode with `status == "blocked"` and
        //     `guardrails_triggered` containing `"offline_egress_blocked"`, while a loopback
        //     endpoint (`http://127.0.0.1:...`) is permitted!
        let mut cloud_cfg = base_online_cfg.clone();
        cloud_cfg.endpoint = "https://api.openai.com/v1".to_string();
        let cloud_agent_exec = AgentScheduleTaskExecutor::new(cloud_cfg);

        let dry_cloud = run_due_schedules_with_executor(
            &ctx,
            true,
            Some("2026-12-21T09:00:00Z"),
            Some(&cloud_agent_exec),
        )
        .await;
        assert!(!dry_cloud.ok);
        assert_eq!(dry_cloud.status, ScheduleStatus::BlockedByGuardrail);
        assert!(dry_cloud
            .guardrails_triggered
            .contains(&"offline_egress_blocked".to_string()));
        assert_eq!(dry_cloud.due.len(), 1);
        assert_eq!(dry_cloud.due[0].status, "blocked");
        assert!(!dry_cloud.due[0].executed);

        let live_cloud = run_due_schedules_with_executor(
            &ctx,
            false,
            Some("2026-12-21T09:00:00Z"),
            Some(&cloud_agent_exec),
        )
        .await;
        assert!(!live_cloud.ok);
        assert_eq!(live_cloud.status, ScheduleStatus::BlockedByGuardrail);
        assert!(live_cloud
            .guardrails_triggered
            .contains(&"offline_egress_blocked".to_string()));
        assert!(live_cloud.executed.is_empty());
        assert_eq!(live_cloud.due[0].status, "blocked");
        assert!(!live_cloud.due[0].executed);

        // Direct `execute_task` call outside `run_due_schedules_with_executor` also fails closed preflight.
        let direct_cloud_outcome = cloud_agent_exec.execute_task(&captured).await;
        assert!(!direct_cloud_outcome.ok);
        assert!(direct_cloud_outcome
            .error
            .as_deref()
            .is_some_and(|e| e.contains("offline_egress_blocked")));

        // Loopback endpoint (`http://127.0.0.1:11434/v1`) passes preflight in offline mode
        // with `cfg.agent.offline_mode == true`.
        assert!(loopback_agent_exec.preflight_task(&captured).is_ok());
        let dry_loopback = run_due_schedules_with_executor(
            &ctx,
            true,
            Some("2026-12-21T09:00:00Z"),
            Some(&loopback_agent_exec),
        )
        .await;
        assert!(dry_loopback.ok, "{dry_loopback:?}");
        assert_eq!(dry_loopback.status, ScheduleStatus::DryRunPlanned);
        assert_eq!(dry_loopback.due[0].status, "planned");

        // Runtime tool offline egress block reported in `outcome.error` also classifies as `blocked`.
        let err_exec = RecordingExec {
            seen: Arc::new(Mutex::new(Vec::new())),
            force_offline_error: true,
        };
        let runtime_blocked = run_due_schedules_with_executor(
            &ctx,
            false,
            Some("2026-12-21T10:00:00Z"),
            Some(&err_exec),
        )
        .await;
        assert!(!runtime_blocked.ok);
        assert_eq!(runtime_blocked.status, ScheduleStatus::BlockedByGuardrail);
        assert!(runtime_blocked
            .guardrails_triggered
            .contains(&"offline_egress_blocked".to_string()));
        assert_eq!(runtime_blocked.due[0].status, "blocked");

        // (c) Process `--offline` latch (`ScopedProcessOfflineMode::enter(true)`), non-loopback
        //     `SELFWARE_ENDPOINT` in `ctx.env_override`, non-loopback `[models.*]` profile
        //     endpoint, and `run_due_schedules` (`executor == None`) against a non-loopback
        //     `selfware.toml` endpoint ALL fail closed with `offline_egress_blocked`, while
        //     `http://localhost:11434/v1` and `http://[::1]:8000/v1` succeed with `offline_mode = true`.
        {
            let _proc_offline =
                crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
            let mut proc_ctx = ScheduleContext::for_cwd(ws.clone());
            proc_ctx.store_path = Some(store_path.clone());
            proc_ctx.home_override = Some(tmp.path().to_path_buf());
            proc_ctx.env_override = Some(BTreeMap::new());

            // Non-loopback `selfware.toml` endpoint fails closed even when `executor` is `None`.
            let remote_toml = ws.join("selfware.toml");
            std::fs::write(
                &remote_toml,
                "endpoint = \"https://api.openai.com/v1\"\nmodel = \"gpt-4o\"\n",
            )
            .unwrap();
            proc_ctx.explicit_config = Some(remote_toml.clone());

            let no_exec_blocked =
                run_due_schedules(&proc_ctx, false, Some("2026-12-21T11:00:00Z")).await;
            assert!(!no_exec_blocked.ok);
            assert_eq!(no_exec_blocked.status, ScheduleStatus::BlockedByGuardrail);
            assert!(no_exec_blocked
                .guardrails_triggered
                .contains(&"offline_egress_blocked".to_string()));
            assert_eq!(no_exec_blocked.due[0].status, "blocked");

            // Non-loopback `[models.cloud]` profile endpoint also fails closed preflight!
            let mut profile_leak_cfg = base_online_cfg.clone();
            profile_leak_cfg.endpoint = "http://127.0.0.1:11434/v1".to_string();
            profile_leak_cfg.models.insert(
                "cloud".to_string(),
                crate::config::ModelProfile {
                    endpoint: "https://api.anthropic.com/v1".to_string(),
                    model: "claude".to_string(),
                    ..Default::default()
                },
            );
            let profile_leak_exec = AgentScheduleTaskExecutor::new(profile_leak_cfg);
            let profile_blocked = run_due_schedules_with_executor(
                &proc_ctx,
                false,
                Some("2026-12-21T11:00:00Z"),
                Some(&profile_leak_exec),
            )
            .await;
            assert!(!profile_blocked.ok);
            assert_eq!(profile_blocked.status, ScheduleStatus::BlockedByGuardrail);
            assert!(profile_blocked
                .guardrails_triggered
                .contains(&"offline_egress_blocked".to_string()));

            // Loopback `selfware.toml` endpoint + `--offline` process latch executes cleanly
            // and propagates `req.offline_mode == true` into the task execution context!
            std::fs::write(
                &remote_toml,
                "endpoint = \"http://localhost:11434/v1\"\nmodel = \"local-gemma\"\n",
            )
            .unwrap();
            let proc_seen = Arc::new(Mutex::new(Vec::new()));
            let proc_rec_exec = RecordingExec {
                seen: Arc::clone(&proc_seen),
                force_offline_error: false,
            };
            let proc_ok = run_due_schedules_with_executor(
                &proc_ctx,
                false,
                Some("2026-12-21T11:00:00Z"),
                Some(&proc_rec_exec),
            )
            .await;
            assert!(proc_ok.ok, "{proc_ok:?}");
            assert_eq!(proc_ok.executed.len(), 1);
            let proc_req = proc_seen.lock().unwrap()[0].clone();
            assert!(
                proc_req.offline_mode,
                "process `--offline` latch must propagate `offline_mode = true` to scheduled task"
            );
            assert!(
                loopback_agent_exec
                    .build_task_config(&proc_req)
                    .agent
                    .offline_mode
            );
        }
    }
}
