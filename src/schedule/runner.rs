//! Killswitch-gated, re-validated, bounded non-blocking runner for due
//! scheduled jobs.

use std::process::Stdio;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::safety::git_exec::apply_shell_git_env;
use crate::safety::killswitch::check_killswitch_with_home;
use crate::safety::process_env::sanitize_command_env;
use crate::safety::redact::redact_secrets;
use crate::tools::process_guard::{run_command_bounded, CommandRunError};
use crate::tools::shell_exec::default_shell;

use super::cron::parse_cron;
use super::store::{load_store, resolve_store_path, save_store};
use super::{
    validate_schedule_target, validate_schedule_workdir, DueJobResult, RunDueReport,
    ScheduleContext, ScheduleStatus,
};

const MAX_CAPTURED_OUTPUT_BYTES: usize = 1024 * 1024;
const MAX_REPORT_SNIPPET_CHARS: usize = 8192;

fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        (collected, true)
    } else {
        (collected, false)
    }
}

/// Execute due jobs from the schedule store (or preview due jobs when `dry_run`
/// is `true`). Both live and dry-run modes fail closed when the killswitch is
/// active or the store path is unsafe/symlinked.
pub async fn run_due_schedules(
    ctx: &ScheduleContext,
    dry_run: bool,
    now_rfc3339: Option<&str>,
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
                error: Some(err.message),
            };
            due.push(res.clone());
            skipped.push(res);
            continue;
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
                error: None,
            });
            continue;
        }

        if let Some(ref cmd_str) = job.command {
            let timeout = Duration::from_secs(ctx.timeout_secs.clamp(1, 300));
            let cmd = if validated_wd.sandbox_enabled {
                let mount_dir = match crate::tools::shell_exec::validate_sandbox_mount_dir(
                    None,
                    &validated_wd.canonical_path,
                ) {
                    Ok(dir) => dir,
                    Err(e) => {
                        failed_count += 1;
                        let code = "sandbox_mount_blocked".to_string();
                        if !guardrails_triggered.contains(&code) {
                            guardrails_triggered.push(code);
                        }
                        let rem = "Choose a non-symlinked, allowed workspace directory for container sandbox execution.".to_string();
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
                            error: Some(e.to_string()),
                        };
                        due.push(res.clone());
                        skipped.push(res);
                        continue;
                    }
                };
                let Some((_runtime_name, runtime_path)) =
                    crate::tools::shell_exec::resolve_container_runtime_with_env(
                        ctx.env_override.as_ref(),
                    )
                else {
                    failed_count += 1;
                    let code = "sandbox_runtime_unavailable".to_string();
                    if !guardrails_triggered.contains(&code) {
                        guardrails_triggered.push(code);
                    }
                    let rem = "Install docker or podman on PATH, or disable sandbox mode if running in a non-containerized environment.".to_string();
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
                        error: Some(
                            "Container sandbox mode is enabled (--sandbox, [yolo].sandbox, or SELFWARE_SANDBOX=1), but neither docker nor podman was found on PATH"
                                .to_string(),
                        ),
                    };
                    due.push(res.clone());
                    skipped.push(res);
                    continue;
                };
                let mut c = crate::tools::shell_exec::build_sandbox_container_command(
                    runtime_path.to_string_lossy().as_ref(),
                    &validated_wd.sandbox_image,
                    &mount_dir,
                    cmd_str,
                    &std::collections::HashMap::new(),
                );
                if let Some(path_val) = ctx.env_override.as_ref().and_then(|m| m.get("PATH")) {
                    c.env("PATH", path_val);
                }
                c.stdin(Stdio::null());
                c
            } else {
                let (shell, flag) = default_shell();
                let mut c = tokio::process::Command::new(shell);
                c.arg(flag).arg(cmd_str);
                c.current_dir(&validated_wd.canonical_path);
                c.stdin(Stdio::null());
                sanitize_command_env(&mut c);
                apply_shell_git_env(&mut c, &validated_wd.canonical_path);
                c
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
                        error: Some(format!("Failed to execute scheduled command: {e}")),
                    };
                    due.push(res.clone());
                    skipped.push(res);
                }
            }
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
