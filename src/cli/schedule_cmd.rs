//! CLI handler for `selfware schedule` (alias `cron`).

use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::errors::{SafetyError, SelfwareError};
use crate::schedule::{
    add_schedule, check_schedule, list_schedules, remove_schedule, run_due_schedules,
    run_schedule_daemon, set_schedule_enabled, update_schedule, validate_schedule_global_workdir,
    AgentScheduleTaskExecutor, RunDueReport, ScheduleAddRequest, ScheduleCheckReport,
    ScheduleCheckRequest, ScheduleContext, ScheduleDaemonOptions, ScheduleDaemonReport,
    ScheduleListReport, ScheduleMutationReport, ScheduleStatus, ScheduleTaskExecutor,
    ScheduleUpdateRequest,
};

use super::args::ScheduleCommands;

pub(crate) fn schedule_command_wants_json(cmd: &ScheduleCommands) -> bool {
    match cmd {
        ScheduleCommands::List { json, .. }
        | ScheduleCommands::Check { json, .. }
        | ScheduleCommands::Add { json, .. }
        | ScheduleCommands::Update { json, .. }
        | ScheduleCommands::Enable { json, .. }
        | ScheduleCommands::Disable { json, .. }
        | ScheduleCommands::Remove { json, .. }
        | ScheduleCommands::RunDue { json, .. }
        | ScheduleCommands::Daemon { json, .. } => *json,
    }
}

fn finish_json_or_err<T: Serialize>(
    report: &T,
    ok: bool,
    is_safety: bool,
    cmd_label: &str,
    err_msg: Option<&str>,
    as_json: bool,
) -> Result<()> {
    if as_json {
        println!("{}", serde_json::to_string_pretty(report)?);
    }
    if ok {
        return Ok(());
    }

    let reason = err_msg.unwrap_or("Schedule operation failed").to_string();
    if is_safety {
        return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
            command: format!("schedule {cmd_label}"),
            reason,
        })
        .into());
    }

    // Return SelfwareError::Internal (exit code 1) so error messages never
    // accidentally match EXIT_CONFIG_ERROR (2) in get_exit_code_with_shutdown.
    Err(SelfwareError::Internal(reason).into())
}

fn emit_list_human(report: &ScheduleListReport) {
    if !report.ok {
        eprintln!(
            "✗ schedule list: {}",
            report.error.as_deref().unwrap_or("failed")
        );
        return;
    }
    println!(
        "✓ schedule list ({} job(s), store: {})",
        report.count, report.store_path
    );
    for job in &report.jobs {
        let state = if job.enabled { "enabled" } else { "disabled" };
        let target = job
            .command
            .as_deref()
            .or(job.task.as_deref())
            .unwrap_or("-");
        println!(
            "  - {} [{}] `{}` `{}` (workdir: {})",
            job.id, state, job.cron, target, job.workdir
        );
    }
}

fn emit_check_human(report: &ScheduleCheckReport) {
    if report.valid && report.ok {
        println!(
            "✓ schedule check `{}` (normalized: {})",
            report.cron,
            report.normalized_cron.as_deref().unwrap_or(&report.cron)
        );
        for ts in &report.next_runs {
            println!("  next: {ts}");
        }
        for c in &report.conflicts {
            println!("  conflict ({:?}): {}", c.kind, c.detail);
        }
    } else {
        eprintln!(
            "✗ schedule check `{}`: {}",
            report.cron,
            report.error.as_deref().unwrap_or("invalid")
        );
        for rem in &report.remediation {
            println!("  remediation: {rem}");
        }
    }
}

fn emit_mutation_human(report: &ScheduleMutationReport) {
    if report.ok {
        println!("✓ {}", report.action_taken);
        for c in &report.conflicts {
            println!("  notice ({:?}): {}", c.kind, c.detail);
        }
    } else {
        eprintln!("✗ {}", report.action_taken);
        if !report.guardrails_triggered.is_empty() {
            eprintln!("  guardrails: {}", report.guardrails_triggered.join(", "));
        }
        for rem in &report.remediation {
            println!("  remediation: {rem}");
        }
    }
}

fn emit_run_due_human(report: &RunDueReport) {
    if report.ok {
        let mode = if report.dry_run { "dry-run" } else { "live" };
        println!(
            "✓ schedule run-due ({mode}, now: {}): {} due, {} executed",
            report.now,
            report.due.len(),
            report.executed.len()
        );
        for item in &report.due {
            println!("  - {} ({}): {}", item.id, item.cron, item.status);
        }
    } else {
        eprintln!(
            "✗ schedule run-due: {}",
            report.error.as_deref().unwrap_or("failed")
        );
        if !report.guardrails_triggered.is_empty() {
            eprintln!("  guardrails: {}", report.guardrails_triggered.join(", "));
        }
        for rem in &report.remediation {
            println!("  remediation: {rem}");
        }
    }
}

fn emit_daemon_human(report: &ScheduleDaemonReport) {
    if report.ok {
        println!(
            "✓ schedule daemon ({} tick(s), {} executed, {} notification(s), stopped: {})",
            report.ticks, report.total_executed, report.notifications_sent, report.stopped_reason
        );
    } else {
        let detail = report
            .last_report
            .as_ref()
            .and_then(|r| r.error.as_deref())
            .unwrap_or(report.stopped_reason.as_str());
        eprintln!(
            "✗ schedule daemon ({} tick(s), {} failed, stopped: {}): {}",
            report.ticks, report.total_failed, report.stopped_reason, detail
        );
    }
}

pub(crate) async fn run_schedule_command_with_sandbox(
    command: &ScheduleCommands,
    config_path: Option<&Path>,
    global_workdir: Option<&str>,
    json_global: bool,
    sandbox: bool,
    sandbox_image: Option<&str>,
) -> Result<()> {
    let base_cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    run_schedule_command_with_cwd_and_sandbox(
        command,
        config_path,
        global_workdir,
        json_global,
        base_cwd,
        sandbox,
        sandbox_image,
    )
    .await
}

#[cfg(test)]
async fn run_schedule_command_with_cwd(
    command: &ScheduleCommands,
    config_path: Option<&Path>,
    global_workdir: Option<&str>,
    json_global: bool,
    base_cwd: std::path::PathBuf,
) -> Result<()> {
    run_schedule_command_with_cwd_and_sandbox(
        command,
        config_path,
        global_workdir,
        json_global,
        base_cwd,
        false,
        None,
    )
    .await
}

async fn run_schedule_command_with_cwd_and_sandbox(
    command: &ScheduleCommands,
    config_path: Option<&Path>,
    global_workdir: Option<&str>,
    json_global: bool,
    base_cwd: std::path::PathBuf,
    sandbox: bool,
    sandbox_image: Option<&str>,
) -> Result<()> {
    let as_json = json_global || schedule_command_wants_json(command);

    let mut ctx = ScheduleContext::for_cwd(base_cwd);
    ctx.explicit_config = config_path.map(Path::to_path_buf);
    ctx.sandbox_override = sandbox.then_some(true);
    ctx.sandbox_image_override = sandbox_image
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match command {
        ScheduleCommands::List { store, .. } => {
            ctx.store_path = store.clone();
            let report = if let Some(wd) = global_workdir {
                if let Err(err) = validate_schedule_global_workdir(&ctx, wd) {
                    ScheduleListReport {
                        ok: false,
                        status: err.status,
                        store_path: store
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                        count: 0,
                        jobs: Vec::new(),
                        guardrails_triggered: err.guardrails,
                        remediation: err.remediation,
                        error: Some(err.message),
                    }
                    .redacted()
                } else {
                    list_schedules(&ctx)
                }
            } else {
                list_schedules(&ctx)
            };
            if !as_json {
                emit_list_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "list",
                report.error.as_deref(),
                as_json,
            )
        }
        ScheduleCommands::Check {
            id_or_expr,
            expr,
            command: cmd,
            task,
            store,
            ..
        } => {
            ctx.store_path = store.clone();
            let req = ScheduleCheckRequest {
                id_or_expr: id_or_expr.clone(),
                expr: expr.clone(),
                command: cmd.clone(),
                task: task.clone(),
                workdir: global_workdir.map(str::to_string),
                name: None,
            };
            let report = check_schedule(&ctx, &req);
            if !as_json {
                emit_check_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "check",
                report.error.as_deref(),
                as_json,
            )
        }
        ScheduleCommands::Add {
            name,
            cron,
            command: cmd,
            task,
            enabled,
            store,
            ..
        } => {
            ctx.store_path = store.clone();
            let req = ScheduleAddRequest {
                name: name.clone(),
                cron: cron.clone(),
                command: cmd.clone(),
                task: task.clone(),
                workdir: global_workdir.map(str::to_string),
                enabled: *enabled,
            };
            let report = add_schedule(&ctx, &req);
            if !as_json {
                emit_mutation_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "add",
                report
                    .error
                    .as_deref()
                    .or(Some(report.action_taken.as_str())),
                as_json,
            )
        }
        ScheduleCommands::Update {
            id,
            name,
            cron,
            command: cmd,
            task,
            enabled,
            store,
            ..
        } => {
            ctx.store_path = store.clone();
            let req = ScheduleUpdateRequest {
                id: id.clone(),
                name: name.clone(),
                cron: cron.clone(),
                command: cmd.clone(),
                task: task.clone(),
                workdir: global_workdir.map(str::to_string),
                enabled: *enabled,
            };
            let report = update_schedule(&ctx, &req);
            if !as_json {
                emit_mutation_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "update",
                report
                    .error
                    .as_deref()
                    .or(Some(report.action_taken.as_str())),
                as_json,
            )
        }
        ScheduleCommands::Enable { id, store, .. } => {
            ctx.store_path = store.clone();
            let report = if let Some(wd) = global_workdir {
                if let Err(err) = validate_schedule_global_workdir(&ctx, wd) {
                    ScheduleMutationReport {
                        ok: false,
                        status: err.status,
                        action_taken: err.message.clone(),
                        store_path: store
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                        job: None,
                        removed_id: None,
                        conflicts: Vec::new(),
                        guardrails_triggered: err.guardrails,
                        remediation: err.remediation,
                        error: Some(err.message),
                    }
                    .redacted()
                } else {
                    set_schedule_enabled(&ctx, id, true)
                }
            } else {
                set_schedule_enabled(&ctx, id, true)
            };
            if !as_json {
                emit_mutation_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "enable",
                report
                    .error
                    .as_deref()
                    .or(Some(report.action_taken.as_str())),
                as_json,
            )
        }
        ScheduleCommands::Disable { id, store, .. } => {
            ctx.store_path = store.clone();
            let report = if let Some(wd) = global_workdir {
                if let Err(err) = validate_schedule_global_workdir(&ctx, wd) {
                    ScheduleMutationReport {
                        ok: false,
                        status: err.status,
                        action_taken: err.message.clone(),
                        store_path: store
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                        job: None,
                        removed_id: None,
                        conflicts: Vec::new(),
                        guardrails_triggered: err.guardrails,
                        remediation: err.remediation,
                        error: Some(err.message),
                    }
                    .redacted()
                } else {
                    set_schedule_enabled(&ctx, id, false)
                }
            } else {
                set_schedule_enabled(&ctx, id, false)
            };
            if !as_json {
                emit_mutation_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "disable",
                report
                    .error
                    .as_deref()
                    .or(Some(report.action_taken.as_str())),
                as_json,
            )
        }
        ScheduleCommands::Remove { id, store, .. } => {
            ctx.store_path = store.clone();
            let report = if let Some(wd) = global_workdir {
                if let Err(err) = validate_schedule_global_workdir(&ctx, wd) {
                    ScheduleMutationReport {
                        ok: false,
                        status: err.status,
                        action_taken: err.message.clone(),
                        store_path: store
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                        job: None,
                        removed_id: None,
                        conflicts: Vec::new(),
                        guardrails_triggered: err.guardrails,
                        remediation: err.remediation,
                        error: Some(err.message),
                    }
                    .redacted()
                } else {
                    remove_schedule(&ctx, id)
                }
            } else {
                remove_schedule(&ctx, id)
            };
            if !as_json {
                emit_mutation_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "remove",
                report
                    .error
                    .as_deref()
                    .or(Some(report.action_taken.as_str())),
                as_json,
            )
        }
        ScheduleCommands::RunDue {
            dry_run,
            now,
            store,
            ..
        } => {
            ctx.store_path = store.clone();
            let report = if let Some(wd) = global_workdir {
                if let Err(err) = validate_schedule_global_workdir(&ctx, wd) {
                    RunDueReport {
                        ok: false,
                        status: err.status,
                        dry_run: *dry_run,
                        now: now.clone().unwrap_or_default(),
                        store_path: store
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                        due: Vec::new(),
                        executed: Vec::new(),
                        skipped: Vec::new(),
                        failed_count: 0,
                        guardrails_triggered: err.guardrails,
                        remediation: err.remediation,
                        error: Some(err.message),
                    }
                    .redacted()
                } else {
                    run_due_schedules(&ctx, *dry_run, now.as_deref()).await
                }
            } else {
                run_due_schedules(&ctx, *dry_run, now.as_deref()).await
            };
            if !as_json {
                emit_run_due_human(&report);
            }
            finish_json_or_err(
                &report,
                report.ok,
                report.is_safety_refusal(),
                "run-due",
                report.error.as_deref(),
                as_json,
            )
        }
        ScheduleCommands::Daemon {
            interval_secs,
            max_ticks,
            dry_run,
            store,
            ..
        } => {
            ctx.store_path = store.clone();
            if let Some(wd) = global_workdir {
                if let Err(err) = validate_schedule_global_workdir(&ctx, wd) {
                    let is_safety = err.status == ScheduleStatus::BlockedByGuardrail
                        || !err.guardrails.is_empty();
                    let report = ScheduleDaemonReport {
                        ok: false,
                        status: err.status,
                        ticks: 0,
                        total_executed: 0,
                        total_failed: 0,
                        notifications_sent: 0,
                        stopped_reason: err.message.clone(),
                        last_report: None,
                    };
                    if !as_json {
                        emit_daemon_human(&report);
                    }
                    return finish_json_or_err(
                        &report,
                        false,
                        is_safety,
                        "daemon",
                        Some(&err.message),
                        as_json,
                    );
                }
            }

            let config_file = ctx
                .explicit_config
                .clone()
                .filter(|p| p.is_file())
                .or_else(|| {
                    let p = ctx.cwd.join("selfware.toml");
                    p.is_file().then_some(p)
                })
                .or_else(|| {
                    let p = ctx.cwd.join(".selfware.toml");
                    p.is_file().then_some(p)
                });
            let loaded_cfg = if let Some(ref p) = config_file {
                crate::config::Config::load_async(p.to_str()).await.ok()
            } else if std::env::var_os("SELFWARE_ENDPOINT").is_some() {
                crate::config::Config::load_async(None).await.ok()
            } else {
                None
            };
            let executor = loaded_cfg.map(AgentScheduleTaskExecutor::new);
            let opts = ScheduleDaemonOptions {
                interval_secs: *interval_secs,
                max_ticks: max_ticks.map(|n| n as usize),
                dry_run: *dry_run,
            };
            let report = run_schedule_daemon(
                &ctx,
                opts,
                executor.as_ref().map(|e| e as &dyn ScheduleTaskExecutor),
            )
            .await;
            if !as_json {
                emit_daemon_human(&report);
            }
            let is_safety = !report.ok
                && (report.status == ScheduleStatus::BlockedByGuardrail
                    || report
                        .last_report
                        .as_ref()
                        .is_some_and(|r| r.is_safety_refusal()));
            let err_msg = report
                .last_report
                .as_ref()
                .and_then(|r| r.error.clone())
                .unwrap_or_else(|| report.stopped_reason.clone());
            finish_json_or_err(
                &report,
                report.ok,
                is_safety,
                "daemon",
                (!report.ok).then_some(err_msg.as_str()),
                as_json,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use crate::cli::args::{Cli, Commands, ScheduleCommands};

    #[test]
    fn cli_clap_definition_and_schedule_workdir_parse_without_panicking() {
        Cli::command().debug_assert();

        let parsed = Cli::try_parse_from([
            "selfware",
            "schedule",
            "add",
            "--name",
            "lint",
            "--cron",
            "0 * * * *",
            "--command",
            "cargo fmt --check",
            "--workdir",
            "/etc",
            "--enabled=false",
            "--json",
        ])
        .unwrap();
        assert_eq!(parsed.workdir.as_deref(), Some("/etc"));
        assert!(matches!(
            parsed.command,
            Some(Commands::Schedule {
                command: ScheduleCommands::Add {
                    enabled: false,
                    json: true,
                    ..
                }
            })
        ));
    }

    #[tokio::test]
    async fn relative_store_and_global_workdir_stay_consistent_across_all_subcommands() {
        use std::path::PathBuf;
        use tempfile::TempDir;

        let ws = TempDir::new().unwrap();
        let sub = ws.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let rel_store = PathBuf::from("rel.json");

        // Add with -C sub --store rel.json -> writes ws/rel.json with workdir=ws/sub
        let add_cmd = ScheduleCommands::Add {
            name: "r1".into(),
            cron: "0 * * * *".into(),
            command: Some("echo ok".into()),
            task: None,
            enabled: true,
            store: Some(rel_store.clone()),
            json: true,
        };
        super::run_schedule_command_with_cwd(
            &add_cmd,
            None,
            Some("sub"),
            true,
            ws.path().to_path_buf(),
        )
        .await
        .unwrap();

        let expected_store = ws.path().join("rel.json");
        assert!(
            expected_store.is_file(),
            "expected store at base_cwd/rel.json"
        );
        assert!(
            !sub.join("rel.json").exists(),
            "must not split-brain into sub/rel.json"
        );

        // List / Enable / Disable / RunDue / Remove with -C sub --store rel.json all hit ws/rel.json
        for cmd in [
            ScheduleCommands::List {
                store: Some(rel_store.clone()),
                json: true,
            },
            ScheduleCommands::Disable {
                id: "r1".into(),
                store: Some(rel_store.clone()),
                json: true,
            },
            ScheduleCommands::Enable {
                id: "r1".into(),
                store: Some(rel_store.clone()),
                json: true,
            },
            ScheduleCommands::RunDue {
                dry_run: true,
                now: Some("2026-12-13T15:00:00Z".into()),
                store: Some(rel_store.clone()),
                json: true,
            },
            ScheduleCommands::Remove {
                id: "r1".into(),
                store: Some(rel_store.clone()),
                json: true,
            },
        ] {
            super::run_schedule_command_with_cwd(
                &cmd,
                None,
                Some("sub"),
                true,
                ws.path().to_path_buf(),
            )
            .await
            .unwrap();
        }

        let listed_after = crate::schedule::list_schedules(&crate::schedule::ScheduleContext {
            store_path: Some(expected_store),
            ..crate::schedule::ScheduleContext::for_cwd(ws.path().to_path_buf())
        });
        assert!(listed_after.ok);
        assert_eq!(listed_after.count, 0);

        // -C /etc schedule run-due is still blocked with EXIT_SAFETY_ERROR (5)
        let etc_run = ScheduleCommands::RunDue {
            dry_run: true,
            now: Some("2026-12-13T15:00:00Z".into()),
            store: Some(rel_store),
            json: true,
        };
        let err = super::run_schedule_command_with_cwd(
            &etc_run,
            None,
            Some("/etc"),
            true,
            ws.path().to_path_buf(),
        )
        .await
        .unwrap_err();
        assert_eq!(
            crate::errors::get_exit_code(&err),
            crate::errors::EXIT_SAFETY_ERROR
        );
    }

    #[tokio::test]
    async fn cli_run_due_task_mode_exits_error_and_leaves_last_run_at_none() {
        use std::path::PathBuf;
        use tempfile::TempDir;

        let ws = TempDir::new().unwrap();
        let repo = ws.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let store = ws.path().join("task_cli.json");

        let parsed = Cli::try_parse_from([
            "selfware",
            "--sandbox",
            "--sandbox-image",
            "rust:1.85-slim",
            "schedule",
            "run-due",
            "--json",
        ])
        .unwrap();
        assert!(parsed.sandbox);
        assert_eq!(parsed.sandbox_image.as_deref(), Some("rust:1.85-slim"));

        let add_cmd = ScheduleCommands::Add {
            name: "cli-task".into(),
            cron: "@hourly".into(),
            command: None,
            task: Some("summarize git status".into()),
            enabled: true,
            store: Some(PathBuf::from("task_cli.json")),
            json: true,
        };
        super::run_schedule_command_with_cwd(
            &add_cmd,
            None,
            Some("repo"),
            true,
            ws.path().to_path_buf(),
        )
        .await
        .unwrap();

        let run_cmd = ScheduleCommands::RunDue {
            dry_run: false,
            now: Some("2026-12-13T17:00:00Z".into()),
            store: Some(PathBuf::from("task_cli.json")),
            json: true,
        };
        let err = super::run_schedule_command_with_cwd(
            &run_cmd,
            None,
            None,
            true,
            ws.path().to_path_buf(),
        )
        .await
        .unwrap_err();
        assert_eq!(
            crate::errors::get_exit_code(&err),
            crate::errors::EXIT_ERROR,
            "unexecuted task-mode run-due must exit EXIT_ERROR (1), not 0 or 2"
        );

        let loaded = crate::schedule::store::load_store(&store).unwrap();
        assert_eq!(loaded.jobs.len(), 1);
        assert!(loaded.jobs[0].last_run_at.is_none());
        assert_eq!(
            loaded.jobs[0].last_status.as_deref(),
            Some("queued_for_agent")
        );
    }

    #[tokio::test]
    async fn cli_schedule_daemon_parses_and_returns_error_when_report_not_ok() {
        use std::path::PathBuf;
        use tempfile::TempDir;

        let parsed = Cli::try_parse_from([
            "selfware",
            "schedule",
            "daemon",
            "--interval-secs",
            "5",
            "--max-ticks",
            "1",
            "--dry-run",
            "--json",
        ])
        .unwrap();
        assert!(matches!(
            parsed.command,
            Some(Commands::Schedule {
                command: ScheduleCommands::Daemon {
                    interval_secs: 5,
                    max_ticks: Some(1),
                    dry_run: true,
                    json: true,
                    ..
                }
            })
        ));

        let ws = TempDir::new().unwrap();
        let repo = ws.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();

        // Empty store with --max-ticks 1 succeeds cleanly
        let ok_cmd = ScheduleCommands::Daemon {
            interval_secs: 1,
            max_ticks: Some(1),
            dry_run: true,
            store: Some(PathBuf::from("daemon.json")),
            json: true,
        };
        super::run_schedule_command_with_cwd(
            &ok_cmd,
            None,
            Some("repo"),
            true,
            ws.path().to_path_buf(),
        )
        .await
        .unwrap();

        // Due task-mode job without configured executor makes report.ok == false -> returns Err
        let add_task = ScheduleCommands::Add {
            name: "daemon-task".into(),
            cron: "* * * * *".into(),
            command: None,
            task: Some("audit pending PRs".into()),
            enabled: true,
            store: Some(PathBuf::from("daemon.json")),
            json: true,
        };
        super::run_schedule_command_with_cwd(
            &add_task,
            None,
            Some("repo"),
            true,
            ws.path().to_path_buf(),
        )
        .await
        .unwrap();

        let live_cmd = ScheduleCommands::Daemon {
            interval_secs: 1,
            max_ticks: Some(1),
            dry_run: false,
            store: Some(PathBuf::from("daemon.json")),
            json: true,
        };
        let err = super::run_schedule_command_with_cwd(
            &live_cmd,
            None,
            Some("repo"),
            true,
            ws.path().to_path_buf(),
        )
        .await
        .unwrap_err();
        assert_eq!(
            crate::errors::get_exit_code(&err),
            crate::errors::EXIT_ERROR
        );
    }
}
