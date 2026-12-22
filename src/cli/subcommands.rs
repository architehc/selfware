use anyhow::{Context, Result};

use crate::config::Config;
use crate::ui::components::{render_header, WorkshopContext};
use crate::ui::style::{Glyphs, SelfwareStyle};

#[cfg(feature = "tui")]
use super::args::DemoScenarioKind;
use super::args::{StateCommands, StateOutputFormat};
use super::{journal_title, ONE_SHOT_CONFIRM_TIMEOUT};

const MAX_BATCH_TASK_FILE_BYTES: u64 = 10 * 1024 * 1024;
const MAX_STATE_IMPORT_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn read_bounded_cli_file(
    path: &std::path::Path,
    max_bytes: u64,
    label: &str,
) -> Result<String> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("Cannot inspect {label} '{}'", path.display()))?;
    if meta.file_type().is_symlink() {
        anyhow::bail!("Refusing to read symlinked {label} '{}'", path.display());
    }
    if meta.len() > max_bytes {
        anyhow::bail!(
            "Refusing to read {label} '{}': size {} bytes exceeds {} byte limit",
            path.display(),
            meta.len(),
            max_bytes
        );
    }
    crate::tools::file::read_to_string_capped(path, max_bytes)
        .with_context(|| format!("Failed to read {label} '{}'", path.display()))
}

pub(crate) fn write_cli_file_no_symlink(
    path: &std::path::Path,
    contents: impl AsRef<[u8]>,
) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).with_context(
        || {
            format!(
                "Refusing to write into symlinked directory or ancestor '{}'",
                parent.display()
            )
        },
    )?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            anyhow::bail!("Refusing to overwrite symlinked file '{}'", path.display());
        }
    }
    crate::session::checkpoint::write_bytes_atomically(path, contents.as_ref(), 0o600)
        .with_context(|| format!("Failed to write '{}'", path.display()))?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).with_context(
        || {
            format!(
                "Output directory changed during write '{}'",
                parent.display()
            )
        },
    )?;
    Ok(())
}

pub(crate) fn prepare_batch_output_dir(output_path: &std::path::Path) -> Result<()> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(output_path).with_context(
        || {
            format!(
                "Refusing to write into symlinked output directory or ancestor '{}'",
                output_path.display()
            )
        },
    )?;
    std::fs::create_dir_all(output_path).with_context(|| {
        format!(
            "Failed to create output directory '{}'",
            output_path.display()
        )
    })?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(output_path).with_context(
        || {
            format!(
                "Output directory '{}' changed to a symlink or non-directory",
                output_path.display()
            )
        },
    )?;
    Ok(())
}

/// Parse task-file contents into a list of tasks.
///
/// Each non-empty, non-comment line is a task.  Lines starting with `#`
/// are treated as comments and skipped, as are blank/whitespace-only lines.
/// Leading and trailing whitespace is trimmed from each task.
pub fn parse_task_file(contents: &str) -> Vec<String> {
    contents
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BatchTaskStatus {
    Pass,
    Caveat(String),
    Fail(String),
}

impl BatchTaskStatus {
    pub(crate) fn is_clean_pass(&self) -> bool {
        matches!(self, Self::Pass)
    }

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Caveat(_) => "CAVEAT",
            Self::Fail(_) => "FAIL",
        }
    }

    pub(crate) fn detail(&self) -> Option<&str> {
        match self {
            Self::Pass => None,
            Self::Caveat(reason) | Self::Fail(reason) => Some(reason.as_str()),
        }
    }
}

pub(crate) fn classify_batch_task_outcome(
    run_result: &Result<()>,
    failure_mode: Option<&crate::agent::failure_mode::FailureMode>,
) -> BatchTaskStatus {
    match run_result {
        Err(e) => BatchTaskStatus::Fail(format!("{e:#}")),
        Ok(()) => match failure_mode {
            Some(fm) if fm.is_clean_success() => BatchTaskStatus::Pass,
            Some(fm) => BatchTaskStatus::Caveat(
                fm.clean_success_caveat()
                    .unwrap_or_else(|| fm.evidence.clone()),
            ),
            None => BatchTaskStatus::Caveat("outcome not classified".to_string()),
        },
    }
}

pub(crate) fn load_and_validate_batch_tasks_with_io(
    file: &str,
    quiet: bool,
    json_mode: bool,
    stream_json: bool,
    stdout: &mut dyn std::io::Write,
    stderr: &mut dyn std::io::Write,
) -> Result<Vec<String>> {
    let contents = match read_bounded_cli_file(
        std::path::Path::new(file),
        MAX_BATCH_TASK_FILE_BYTES,
        "batch task file",
    ) {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("Failed to read batch task file '{}': {}", file, e);
            if json_mode {
                let payload =
                    super::build_cli_error_json("unreadable_task_file", Some("batch"), &msg);
                writeln!(
                    stdout,
                    "{}",
                    super::format_cli_json_payload(&payload, stream_json)?
                )?;
                writeln!(stderr, "Error: {msg}")?;
                crate::mark_failure_reported();
            } else if !quiet {
                writeln!(stderr, "✗ Cannot read task file '{}': {}", file, e)?;
            }
            anyhow::bail!("{msg}");
        }
    };

    let tasks = parse_task_file(&contents);
    if tasks.is_empty() {
        let msg = format!(
            "No tasks found in batch task file '{}' (empty file or all lines blank/commented)",
            file
        );
        if json_mode {
            let payload = super::build_cli_error_json("empty_task_file", Some("batch"), &msg);
            writeln!(
                stdout,
                "{}",
                super::format_cli_json_payload(&payload, stream_json)?
            )?;
            writeln!(stderr, "Error: {msg}")?;
            crate::mark_failure_reported();
        }
        return Err(crate::errors::SelfwareError::Config(msg).into());
    }

    Ok(tasks)
}

pub(crate) async fn handle_batch_command(
    config: &Config,
    ctx: &WorkshopContext,
    quiet: bool,
    file: String,
    workers: usize,
    timeout: u64,
    output: String,
    aggregate: bool,
) -> Result<()> {
    if workers == 0 {
        return Err(anyhow::Error::new(
            crate::config::BudgetValidationError::new(
                "workers",
                "batch `--workers` must be greater than 0",
            ),
        ));
    }
    if timeout == 0 {
        return Err(anyhow::Error::new(
            crate::config::BudgetValidationError::new(
                "timeout",
                "batch `--timeout` must be greater than 0 seconds",
            ),
        ));
    }

    let json_mode = crate::output::is_json_mode();
    let stream_json = super::raw_args_request_stream_json(std::env::args_os());

    // ── Read and parse the task file (fail closed on empty input before rendering headers) ──
    let tasks = load_and_validate_batch_tasks_with_io(
        &file,
        quiet,
        json_mode,
        stream_json,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )?;

    if !quiet && !json_mode {
        println!("{}", render_header(ctx));
    }

    if !quiet && !json_mode {
        println!(
            "\n{} Batch mode: {} task(s) from '{}'",
            Glyphs::gear(),
            tasks.len(),
            file
        );
        if workers > 1 {
            println!("⚠ Note: concurrent batch tasks share the same workspace and may conflict.");
            println!(
                "  Running sequentially for safety (workers={} requested).",
                workers
            );
        }
    }

    // ── Run each task sequentially for workspace safety ──
    struct TaskResult {
        index: usize,
        task: String,
        status: BatchTaskStatus,
    }

    let mut results: Vec<TaskResult> = Vec::with_capacity(tasks.len());

    // Validate output directory ancestors before spending tokens running tasks.
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(std::path::Path::new(
        &output,
    ))
    .with_context(|| {
        format!(
            "Refusing to write into symlinked output directory or ancestor '{}'",
            output
        )
    })?;

    // Once for the whole batch, not per task: a dead backend should stop the
    // run before the first task, not fail every one of them.
    crate::cli::preflight_llm_endpoint(config).await?;
    for (i, task) in tasks.iter().enumerate() {
        if !quiet {
            println!("\n── Task {}/{}: {} ──", i + 1, tasks.len(), task);
        }
        let start = std::time::Instant::now();
        let mut agent = crate::agent::Agent::new(config.clone())
            .await?
            .with_confirmation_timeout(ONE_SHOT_CONFIRM_TIMEOUT);
        let run_result = agent
            .run_task_bounded(
                task,
                std::time::Duration::from_secs(timeout),
                format!("Task timed out after {}s", timeout),
                true,
            )
            .await;
        let duration = start.elapsed();

        let status = classify_batch_task_outcome(&run_result, agent.last_run_failure_mode());

        if !quiet {
            let snippet = journal_title(task, 60);
            match &status {
                BatchTaskStatus::Pass => {
                    println!("  ✓ PASS · {} ({}s)", snippet, duration.as_secs());
                }
                BatchTaskStatus::Caveat(reason) => {
                    println!(
                        "  ⚠ CAVEAT · {} ({}s) — {}",
                        snippet,
                        duration.as_secs(),
                        reason
                    );
                }
                BatchTaskStatus::Fail(reason) => {
                    println!(
                        "  ✗ FAIL · {} ({}s) — {}",
                        snippet,
                        duration.as_secs(),
                        reason
                    );
                }
            }
        }

        results.push(TaskResult {
            index: i,
            task: task.clone(),
            status,
        });
    }

    // ── Summary ──
    let total = results.len();
    let passed = results.iter().filter(|r| r.status.is_clean_pass()).count();
    let caveated = results
        .iter()
        .filter(|r| matches!(r.status, BatchTaskStatus::Caveat(_)))
        .count();
    let failed = results
        .iter()
        .filter(|r| matches!(r.status, BatchTaskStatus::Fail(_)))
        .count();

    println!("\n{}", "─".repeat(60));
    if caveated > 0 {
        println!(
            "Batch Summary: {} total, {} passed, {} caveated, {} failed",
            total, passed, caveated, failed
        );
    } else {
        println!(
            "Batch Summary: {} total, {} passed, {} failed",
            total, passed, failed
        );
    }
    for r in &results {
        let snippet = journal_title(&r.task, 50);
        match &r.status {
            BatchTaskStatus::Pass => {
                println!("  {} · PASS · {}", r.index + 1, snippet);
            }
            BatchTaskStatus::Caveat(reason) => {
                println!("  {} · ⚠ CAVEAT · {} — {}", r.index + 1, snippet, reason);
            }
            BatchTaskStatus::Fail(reason) => {
                println!("  {} · FAIL · {} — {}", r.index + 1, snippet, reason);
            }
        }
    }
    println!("{}", "─".repeat(60));

    // ── Write results to output directory ──
    let output_path = std::path::Path::new(&output);
    prepare_batch_output_dir(output_path)?;
    let summary_path = output_path.join("batch_summary.txt");
    let mut summary = if caveated > 0 {
        format!(
            "Batch Summary: {} total, {} passed, {} caveated, {} failed\n\n",
            total, passed, caveated, failed
        )
    } else {
        format!(
            "Batch Summary: {} total, {} passed, {} failed\n\n",
            total, passed, failed
        )
    };
    for r in &results {
        summary.push_str(&format!(
            "{} · {} · {}",
            r.index + 1,
            r.status.label(),
            r.task
        ));
        if let Some(detail) = r.status.detail() {
            summary.push_str(&format!(" — {}", detail));
        }
        summary.push('\n');
    }
    write_cli_file_no_symlink(&summary_path, &summary).with_context(|| {
        format!(
            "Failed to write batch summary to '{}'",
            summary_path.display()
        )
    })?;
    if !quiet {
        println!("Results written to: {}", summary_path.display());
    }

    if aggregate {
        let aggregate_path = output_path.join("batch_results.json");
        let payload = serde_json::json!({
            "total": total,
            "passed": passed,
            "caveated": caveated,
            "failed": failed,
            "results": results.iter().map(|r| serde_json::json!({
                "index": r.index + 1,
                "task": r.task,
                "ok": r.status.is_clean_pass(),
                "status": r.status.label(),
                "caveat": match &r.status {
                    BatchTaskStatus::Caveat(c) => Some(c.as_str()),
                    _ => None,
                },
                "error": match &r.status {
                    BatchTaskStatus::Fail(e) => Some(e.as_str()),
                    _ => None,
                },
            })).collect::<Vec<_>>(),
        });
        write_cli_file_no_symlink(&aggregate_path, serde_json::to_vec_pretty(&payload)?)
            .with_context(|| {
                format!(
                    "Failed to write aggregated batch JSON to '{}'",
                    aggregate_path.display()
                )
            })?;
        if !quiet {
            println!("Aggregated JSON written to: {}", aggregate_path.display());
        }
    }

    if failed > 0 || caveated > 0 {
        if failed > 0 && caveated > 0 {
            anyhow::bail!(
                "Batch completed with {} failed and {} caveated task(s) out of {}",
                failed,
                caveated,
                total
            );
        } else if caveated > 0 {
            anyhow::bail!(
                "Batch completed with {} caveated task(s) out of {}",
                caveated,
                total
            );
        } else {
            anyhow::bail!(
                "Batch completed with {} failed task(s) out of {}",
                failed,
                total
            );
        }
    }

    Ok(())
}

pub(crate) fn resolve_state_dir(dir: Option<String>) -> std::path::PathBuf {
    dir.map(std::path::PathBuf::from)
        .unwrap_or_else(crate::swl::state::StateBackendType::default_state_dir)
}

pub(crate) fn sorted_json_keys(
    state: &std::collections::HashMap<String, serde_json::Value>,
) -> Vec<String> {
    let mut keys: Vec<String> = state.keys().cloned().collect();
    keys.sort();
    keys
}

pub(crate) async fn handle_state_command(command: StateCommands) -> Result<()> {
    let json_mode = crate::output::is_json_mode();
    let stream_json = super::raw_args_request_stream_json(std::env::args_os());
    let quiet = crate::output::is_quiet();
    let mut out_buf = Vec::new();
    let mut err_buf = Vec::new();
    let res = handle_state_command_with_io(
        command,
        json_mode,
        stream_json,
        quiet,
        &mut out_buf,
        &mut err_buf,
    )
    .await;
    if !out_buf.is_empty() {
        use std::io::Write as _;
        std::io::stdout()
            .write_all(&out_buf)
            .and_then(|()| std::io::stdout().flush())
            .map_err(crate::errors::map_output_io_error)?;
    }
    if !err_buf.is_empty() {
        use std::io::Write as _;
        let _ = std::io::stderr().write_all(&err_buf);
        let _ = std::io::stderr().flush();
    }
    res
}

pub(crate) async fn handle_state_command_with_io(
    command: StateCommands,
    json_mode: bool,
    stream_json: bool,
    quiet: bool,
    stdout: &mut dyn std::io::Write,
    stderr: &mut dyn std::io::Write,
) -> Result<()> {
    use crate::swl::state::backend::{FileBackend, StateBackend};
    use crate::swl::state::StateManager;

    match command {
        StateCommands::Show {
            workflow,
            format,
            dir,
        } => {
            let base_dir = resolve_state_dir(dir);
            let loaded = async {
                let mut manager = StateManager::new_file_based(&workflow, base_dir)?;
                manager.load().await?;
                Ok::<_, anyhow::Error>(manager)
            }
            .await;
            let manager = match loaded {
                Ok(m) => m,
                Err(err) => {
                    if json_mode {
                        let msg = err.to_string();
                        let payload = serde_json::json!({
                            "ok": false,
                            "status": "error",
                            "kind": "state_corrupt_or_unreadable",
                            "command": "state.show",
                            "workflow": workflow,
                            "error": msg,
                        });
                        writeln!(
                            stdout,
                            "{}",
                            super::format_cli_json_payload(&payload, stream_json)?
                        )?;
                        writeln!(stderr, "Error: {msg}")?;
                        crate::mark_failure_reported();
                    }
                    return Err(err);
                }
            };
            let state = manager.get_all();

            if json_mode || matches!(format, StateOutputFormat::Json) {
                writeln!(
                    stdout,
                    "{}",
                    super::format_cli_json_payload(state, stream_json)?
                )?;
            } else if state.is_empty() {
                if !quiet {
                    writeln!(stdout, "No saved state for workflow '{}'.", workflow)?;
                }
            } else {
                writeln!(stdout, "Workflow state: {}", workflow.emphasis())?;
                for key in sorted_json_keys(state) {
                    if let Some(value) = state.get(&key) {
                        writeln!(stdout, "  {} = {}", key, value)?;
                    }
                }
            }
        }
        StateCommands::List { dir } => {
            let listed = async {
                let backend = FileBackend::new(resolve_state_dir(dir))?;
                let workflows = backend.list().await?;
                Ok::<_, anyhow::Error>(workflows)
            }
            .await;
            let mut workflows = match listed {
                Ok(w) => w,
                Err(err) => {
                    if json_mode {
                        let msg = err.to_string();
                        let payload = serde_json::json!({
                            "ok": false,
                            "status": "error",
                            "kind": "state_corrupt_or_unreadable",
                            "command": "state.list",
                            "error": msg,
                        });
                        writeln!(
                            stdout,
                            "{}",
                            super::format_cli_json_payload(&payload, stream_json)?
                        )?;
                        writeln!(stderr, "Error: {msg}")?;
                        crate::mark_failure_reported();
                    }
                    return Err(err);
                }
            };
            workflows.sort();
            if json_mode {
                let payload = serde_json::json!({
                    "ok": true,
                    "command": "state.list",
                    "workflows": workflows,
                });
                writeln!(
                    stdout,
                    "{}",
                    super::format_cli_json_payload(&payload, stream_json)?
                )?;
            } else if workflows.is_empty() {
                if !quiet {
                    writeln!(stdout, "No saved workflow state found.")?;
                }
            } else {
                for workflow in workflows {
                    writeln!(stdout, "{workflow}")?;
                }
            }
        }
        StateCommands::Delete {
            workflow,
            dir,
            force,
        } => {
            if !force {
                let msg = format!(
                    "Refusing to delete workflow state without --force: {}",
                    workflow
                );
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": false,
                        "status": "error",
                        "kind": "confirmation_required",
                        "command": "state.delete",
                        "workflow": workflow,
                        "deleted": false,
                        "error": msg,
                    });
                    writeln!(
                        stdout,
                        "{}",
                        super::format_cli_json_payload(&payload, stream_json)?
                    )?;
                    writeln!(stderr, "Error: {msg}")?;
                    crate::mark_failure_reported();
                }
                anyhow::bail!("{msg}");
            }
            let base_dir = resolve_state_dir(dir);
            let backend = FileBackend::new(base_dir.clone())?;
            if !backend.exists(&workflow).await {
                // Surface invalid workflow names, symlinks, non-regular files, corrupt JSON,
                // or workflow-owner mismatches before classifying as missing.
                backend.load(&workflow).await?;
                let msg = format!(
                    "Workflow state not found for '{}' in '{}'",
                    workflow,
                    base_dir.display()
                );
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": false,
                        "status": "not_found",
                        "kind": "state_not_found",
                        "command": "state.delete",
                        "workflow": workflow,
                        "deleted": false,
                        "error": msg,
                    });
                    writeln!(
                        stdout,
                        "{}",
                        super::format_cli_json_payload(&payload, stream_json)?
                    )?;
                    writeln!(stderr, "Error: {msg}")?;
                    crate::mark_failure_reported();
                }
                return Err(anyhow::Error::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    msg,
                )));
            }
            backend.delete(&workflow).await?;
            if json_mode {
                let payload = serde_json::json!({
                    "ok": true,
                    "command": "state.delete",
                    "workflow": workflow,
                    "deleted": true,
                });
                writeln!(
                    stdout,
                    "{}",
                    super::format_cli_json_payload(&payload, stream_json)?
                )?;
            } else if !quiet {
                writeln!(stdout, "Deleted state for workflow '{}'.", workflow)?;
            }
        }
        StateCommands::Export {
            workflow,
            output,
            dir,
        } => {
            let base_dir = resolve_state_dir(dir);
            let backend = FileBackend::new(base_dir.clone())?;
            if !backend.exists(&workflow).await {
                backend.load(&workflow).await?;
                let msg = format!(
                    "Workflow state not found for '{}' in '{}'",
                    workflow,
                    base_dir.display()
                );
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": false,
                        "status": "not_found",
                        "kind": "state_not_found",
                        "command": "state.export",
                        "workflow": workflow,
                        "exported": false,
                        "error": msg,
                    });
                    writeln!(
                        stdout,
                        "{}",
                        super::format_cli_json_payload(&payload, stream_json)?
                    )?;
                    writeln!(stderr, "Error: {msg}")?;
                    crate::mark_failure_reported();
                }
                return Err(anyhow::Error::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    msg,
                )));
            }
            let mut manager = StateManager::new_file_based(&workflow, base_dir)?;
            manager.load().await?;
            let payload = serde_json::to_string_pretty(manager.get_all())?;
            write_cli_file_no_symlink(std::path::Path::new(&output), payload)?;
            if json_mode {
                let resp = serde_json::json!({
                    "ok": true,
                    "command": "state.export",
                    "workflow": workflow,
                    "output": output,
                });
                writeln!(
                    stdout,
                    "{}",
                    super::format_cli_json_payload(&resp, stream_json)?
                )?;
            } else if !quiet {
                writeln!(stdout, "Exported state for '{}' to {}.", workflow, output)?;
            }
        }
        StateCommands::Import {
            workflow,
            input,
            dir,
            force,
        } => {
            let base_dir = resolve_state_dir(dir);
            let backend = FileBackend::new(base_dir.clone())?;
            if backend.exists(&workflow).await && !force {
                let msg = format!(
                    "State for '{}' already exists. Re-run with --force to overwrite.",
                    workflow
                );
                if json_mode {
                    let payload = serde_json::json!({
                        "ok": false,
                        "status": "error",
                        "kind": "already_exists",
                        "command": "state.import",
                        "workflow": workflow,
                        "imported": false,
                        "error": msg,
                    });
                    writeln!(
                        stdout,
                        "{}",
                        super::format_cli_json_payload(&payload, stream_json)?
                    )?;
                    writeln!(stderr, "Error: {msg}")?;
                    crate::mark_failure_reported();
                }
                anyhow::bail!("{msg}");
            }

            let content = read_bounded_cli_file(
                std::path::Path::new(&input),
                MAX_STATE_IMPORT_BYTES,
                "workflow state import file",
            )?;
            let state: std::collections::HashMap<String, serde_json::Value> =
                serde_json::from_str(&content)?;

            let mut manager = StateManager::new_file_based(&workflow, base_dir)?;
            manager.clear();
            manager.set_all(state)?;
            manager.save().await?;
            if json_mode {
                let resp = serde_json::json!({
                    "ok": true,
                    "command": "state.import",
                    "workflow": workflow,
                    "input": input,
                });
                writeln!(
                    stdout,
                    "{}",
                    super::format_cli_json_payload(&resp, stream_json)?
                )?;
            } else if !quiet {
                writeln!(stdout, "Imported state for '{}' from {}.", workflow, input)?;
            }
        }
    }

    Ok(())
}

#[cfg(feature = "tui")]
pub(crate) fn run_demo_scenario(scenario: DemoScenarioKind, fast: bool, quiet: bool) -> Result<()> {
    use crate::ui::demo::{
        BugHuntSafariScenario, CodebaseArchaeologyScenario, DemoConfig, DemoRunner, DemoScenario,
        FeatureFactoryScenario, TokenChallengeScenario,
    };

    let config = if fast {
        DemoConfig::fast()
    } else {
        DemoConfig::default()
    };
    let step_delay = config.step_delay;
    let mut runner = DemoRunner::new(config);

    let mut scenario_impl: Box<dyn DemoScenario> = match scenario {
        DemoScenarioKind::Archaeology => Box::new(CodebaseArchaeologyScenario::new()),
        DemoScenarioKind::FeatureFactory => Box::new(FeatureFactoryScenario::new()),
        DemoScenarioKind::BugHunt => Box::new(BugHuntSafariScenario::new()),
        DemoScenarioKind::TokenChallenge => Box::new(TokenChallengeScenario::new()),
    };

    if !quiet {
        println!(
            "\n{} Running demo: {}\n",
            Glyphs::gear(),
            scenario_impl.name().emphasis()
        );
    }

    runner.start(scenario_impl.as_mut());
    while runner.next_stage(scenario_impl.as_mut()) {
        runner.update(0.16);
        if !quiet {
            println!(
                "   {} Stage {}/{}",
                Glyphs::branch(),
                runner.current_stage(),
                runner.total_stages()
            );
        }
        std::thread::sleep(step_delay);
    }

    if !quiet {
        println!(
            "\n{} Demo complete in {:.2}s\n",
            Glyphs::bloom(),
            runner.elapsed().as_secs_f64()
        );
    }

    Ok(())
}

// ============================================================================
// Phi Policy & Project Subcommand Handlers (`selfware phi policy|project`)
// ============================================================================

/// Structured action for `selfware phi policy show|set`.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhiPolicyAction {
    Show {
        json: bool,
    },
    Set {
        default_task_timebox_mins: Option<u64>,
        checkpoint_50: Option<u8>,
        checkpoint_80: Option<u8>,
        stall_replan_mins: Option<u64>,
        focus_mode: Option<crate::phi::project_policy::PhiFocusMode>,
        p0_tier: Option<crate::supervision::run_supervisor::CascadeTier>,
        normal_tier: Option<crate::supervision::run_supervisor::CascadeTier>,
        triage_tier: Option<crate::supervision::run_supervisor::CascadeTier>,
        max_parallel_agents: Option<usize>,
        battery_max_parallel_agents: Option<usize>,
        require_clean_success: Option<bool>,
        require_test_pass: Option<bool>,
        auto_verify_caveats: Option<bool>,
        forbid_unmetered_tokens: Option<bool>,
        block_on_taint: Option<bool>,
        offline_fallback_fg270m: Option<bool>,
        digest_cron: Option<String>,
        clear_digest_cron: bool,
        persist_path: Option<std::path::PathBuf>,
        json: bool,
    },
}

/// Structured action for `selfware phi project status|add|milestone|task|tick`.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhiProjectAction {
    Status {
        project_id: Option<String>,
        store_path: Option<std::path::PathBuf>,
        json: bool,
    },
    Add {
        id: Option<String>,
        name: String,
        description: Option<String>,
        store_path: Option<std::path::PathBuf>,
        json: bool,
    },
    Milestone {
        project_id: String,
        id: Option<String>,
        title: String,
        deadline_utc: Option<String>,
        store_path: Option<std::path::PathBuf>,
        json: bool,
    },
    AddTask {
        project_id: String,
        milestone_id: String,
        id: Option<String>,
        title: String,
        priority: crate::phi::project_tracker::TaskPriority,
        timebox_mins: Option<u64>,
        store_path: Option<std::path::PathBuf>,
        json: bool,
    },
    Tick {
        project_id: Option<String>,
        on_battery: bool,
        now_ms: Option<u64>,
        store_path: Option<std::path::PathBuf>,
        json: bool,
    },
}

#[allow(dead_code)]
fn slugify_phi_id(raw: &str, prefix: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        format!("{prefix}-{}", chrono::Utc::now().timestamp())
    } else {
        trimmed.chars().take(48).collect()
    }
}

#[allow(dead_code)]
fn persist_phi_policy_to_toml(
    path: &std::path::Path,
    policy: &crate::phi::project_policy::PhiProjectPolicy,
) -> Result<()> {
    let existing = match std::fs::symlink_metadata(path) {
        Ok(_) => read_bounded_cli_file(path, MAX_STATE_IMPORT_BYTES, "config file")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("Cannot inspect '{}'", path.display())),
    };

    let mut root_table: toml::value::Table = if existing.trim().is_empty() {
        toml::value::Table::new()
    } else {
        toml::from_str(&existing)
            .with_context(|| format!("Failed to parse existing TOML '{}'", path.display()))?
    };

    let policy_value =
        toml::Value::try_from(policy).context("Failed to serialize [phi.policy] as TOML value")?;
    match root_table.get_mut("phi") {
        Some(toml::Value::Table(phi_tbl)) => {
            phi_tbl.insert("policy".to_string(), policy_value);
        }
        _ => {
            let mut phi_tbl = toml::value::Table::new();
            phi_tbl.insert("policy".to_string(), policy_value);
            root_table.insert("phi".to_string(), toml::Value::Table(phi_tbl));
        }
    }

    let rendered =
        toml::to_string_pretty(&root_table).context("Failed to render updated TOML config")?;
    write_cli_file_no_symlink(path, rendered.as_bytes())
}

/// Execute `selfware phi policy show|set`.
#[allow(dead_code)]
pub fn handle_phi_policy_action(config: &mut Config, action: PhiPolicyAction) -> Result<String> {
    match action {
        PhiPolicyAction::Show { json } => {
            if json {
                Ok(serde_json::to_string_pretty(&config.phi.policy)?)
            } else {
                Ok(config.phi.policy.format_summary())
            }
        }
        PhiPolicyAction::Set {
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
            persist_path,
            json,
        } => {
            let mut candidate = config.phi.policy.clone();
            if let Some(mins) = default_task_timebox_mins {
                candidate.default_task_timebox_mins = mins;
            }
            if let Some(c50) = checkpoint_50 {
                candidate.checkpoint_pcts[0] = c50;
            }
            if let Some(c80) = checkpoint_80 {
                candidate.checkpoint_pcts[1] = c80;
            }
            if let Some(replan) = stall_replan_mins {
                candidate.stall_replan_mins = replan;
            }
            if let Some(mode) = focus_mode {
                candidate.focus_mode = mode;
            }
            if let Some(tier) = p0_tier {
                candidate.p0_tier = tier;
            }
            if let Some(tier) = normal_tier {
                candidate.normal_tier = tier;
            }
            if let Some(tier) = triage_tier {
                candidate.triage_tier = tier;
            }
            if let Some(n) = max_parallel_agents {
                candidate.max_parallel_agents = n;
            }
            if let Some(n) = battery_max_parallel_agents {
                candidate.battery_max_parallel_agents = n;
            }
            if let Some(v) = require_clean_success {
                candidate.require_clean_success = v;
            }
            if let Some(v) = require_test_pass {
                candidate.require_test_pass = v;
            }
            if let Some(v) = auto_verify_caveats {
                candidate.auto_verify_caveats = v;
            }
            if let Some(v) = forbid_unmetered_tokens {
                candidate.forbid_unmetered_tokens = v;
            }
            if let Some(v) = block_on_taint {
                candidate.block_on_taint = v;
            }
            if let Some(v) = offline_fallback_fg270m {
                candidate.offline_fallback_fg270m = v;
            }
            if clear_digest_cron {
                candidate.digest_cron = None;
            } else if let Some(cron) = digest_cron {
                candidate.digest_cron = Some(cron);
            }

            candidate
                .validate()
                .map_err(|e| anyhow::anyhow!("Invalid phi policy: {e}"))?;
            config.phi.policy = candidate;

            if let Some(ref path) = persist_path {
                persist_phi_policy_to_toml(path, &config.phi.policy)?;
            }

            if json {
                Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "persisted": persist_path.as_ref().map(|p| p.display().to_string()),
                    "policy": config.phi.policy,
                }))?)
            } else {
                let mut out = config.phi.policy.format_summary();
                if let Some(ref path) = persist_path {
                    out.push_str(&format!("\nPersisted [phi.policy] to {}", path.display()));
                }
                Ok(out)
            }
        }
    }
}

/// Execute `selfware phi project status|add|milestone|task|tick`.
#[allow(dead_code)]
pub fn handle_phi_project_action(
    workspace_root: &std::path::Path,
    policy: &crate::phi::project_policy::PhiProjectPolicy,
    action: PhiProjectAction,
) -> Result<String> {
    use crate::phi::policy::{PhiPolicy, PhiPresence};
    use crate::phi::project_policy::{PhiPolicyEnforcer, TickContext};
    use crate::phi::project_tracker::{ProjectTracker, TrackedTask};

    let resolve_store = |explicit: Option<&std::path::PathBuf>| -> std::path::PathBuf {
        explicit
            .cloned()
            .unwrap_or_else(|| ProjectTracker::default_store_path(workspace_root))
    };

    match action {
        PhiProjectAction::Status {
            project_id,
            store_path,
            json,
        } => {
            let path = resolve_store(store_path.as_ref());
            let tracker = ProjectTracker::load_from_path(&path)?;
            if json {
                let breakdown = match project_id.as_deref() {
                    Some(id) => tracker.project_breakdown(id),
                    None => Some(tracker.overall_breakdown()),
                };
                Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "store_path": path.display().to_string(),
                    "non_p0_spawns_frozen": tracker.non_p0_spawns_frozen,
                    "breakdown": breakdown,
                    "projects": tracker.projects,
                }))?)
            } else {
                Ok(tracker.format_status(project_id.as_deref()))
            }
        }
        PhiProjectAction::Add {
            id,
            name,
            description,
            store_path,
            json,
        } => {
            let path = resolve_store(store_path.as_ref());
            let mut tracker = ProjectTracker::load_from_path(&path)?;
            let proj_id = id.unwrap_or_else(|| slugify_phi_id(&name, "proj"));
            tracker
                .create_project(
                    proj_id.clone(),
                    name.clone(),
                    description,
                    Some(workspace_root.to_path_buf()),
                )
                .map_err(anyhow::Error::msg)?;
            tracker.save_to_path(&path)?;
            if json {
                Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "project_id": proj_id,
                    "name": name,
                    "store_path": path.display().to_string(),
                }))?)
            } else {
                Ok(format!(
                    "Created Phi project '{name}' (id: {proj_id}) in {}.",
                    path.display()
                ))
            }
        }
        PhiProjectAction::Milestone {
            project_id,
            id,
            title,
            deadline_utc,
            store_path,
            json,
        } => {
            let path = resolve_store(store_path.as_ref());
            let mut tracker = ProjectTracker::load_from_path(&path)?;
            let ms_id = id.unwrap_or_else(|| slugify_phi_id(&title, "ms"));
            let parsed_deadline = match deadline_utc {
                Some(raw) => Some(
                    chrono::DateTime::parse_from_rfc3339(raw.trim())
                        .with_context(|| format!("Invalid RFC3339 deadline '{raw}'"))?
                        .with_timezone(&chrono::Utc),
                ),
                None => None,
            };
            tracker
                .add_milestone(&project_id, ms_id.clone(), title.clone(), parsed_deadline)
                .map_err(anyhow::Error::msg)?;
            tracker.save_to_path(&path)?;
            if json {
                Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "project_id": project_id,
                    "milestone_id": ms_id,
                    "title": title,
                }))?)
            } else {
                Ok(format!(
                    "Added milestone '{title}' (id: {ms_id}) to project '{project_id}'."
                ))
            }
        }
        PhiProjectAction::AddTask {
            project_id,
            milestone_id,
            id,
            title,
            priority,
            timebox_mins,
            store_path,
            json,
        } => {
            let path = resolve_store(store_path.as_ref());
            let mut tracker = ProjectTracker::load_from_path(&path)?;
            let task_id = id.unwrap_or_else(|| slugify_phi_id(&title, "task"));
            let effective_mins = timebox_mins.unwrap_or(policy.default_task_timebox_mins);
            let task = TrackedTask::new(task_id.clone(), title.clone(), priority)
                .with_timebox_secs(effective_mins.saturating_mul(60));
            tracker
                .add_task(&project_id, &milestone_id, task)
                .map_err(anyhow::Error::msg)?;
            tracker.save_to_path(&path)?;
            if json {
                Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "project_id": project_id,
                    "milestone_id": milestone_id,
                    "task_id": task_id,
                    "priority": priority,
                    "routed_tier": policy.tier_for_priority(priority),
                    "timebox_secs": effective_mins.saturating_mul(60),
                }))?)
            } else {
                Ok(format!(
                    "Added task '{title}' (id: {task_id}, priority: {priority}, tier: {}, timebox: {effective_mins}m) to {project_id}/{milestone_id}.",
                    policy.tier_for_priority(priority)
                ))
            }
        }
        PhiProjectAction::Tick {
            project_id,
            on_battery,
            now_ms,
            store_path,
            json,
        } => {
            let path = resolve_store(store_path.as_ref());
            let mut tracker = ProjectTracker::load_from_path(&path)?;
            let mut enforcer = PhiPolicyEnforcer::new(policy.clone());
            let mut presence = PhiPresence::new(&PhiPolicy::default());
            let resolved_ms = now_ms.unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            });
            let eval = enforcer.evaluate_tick(
                &mut tracker,
                &mut presence,
                &TickContext {
                    now_ms: resolved_ms,
                    now_utc: chrono::Utc::now(),
                    on_battery,
                    ..Default::default()
                },
            );
            tracker.save_to_path(&path)?;
            if json {
                Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "project_id": project_id,
                    "evaluation": eval,
                    "breakdown": match project_id.as_deref() {
                        Some(id) => tracker.project_breakdown(id),
                        None => Some(tracker.overall_breakdown()),
                    },
                }))?)
            } else {
                let mut lines = vec![format!(
                    "Phi Project Tick: max_parallel={} · non_p0_frozen={} · directives={}",
                    eval.effective_max_parallel_agents,
                    eval.non_p0_spawns_frozen,
                    eval.directives.len()
                )];
                for dir in &eval.directives {
                    lines.push(format!("  - {dir:?}"));
                }
                lines.push(tracker.format_status(project_id.as_deref()));
                Ok(lines.join("\n"))
            }
        }
    }
}

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::{prepare_batch_output_dir, write_cli_file_no_symlink};
    use std::os::unix::fs::symlink;

    #[test]
    fn batch_output_and_cli_writer_reject_symlink_ancestors_and_leaf_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let existing_real_sub = outside_dir.join("real_sub");
        std::fs::create_dir(&existing_real_sub).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.txt");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let sym_parent = tmp.path().join("sym_parent");
        symlink(&outside_dir, &sym_parent).unwrap();

        // /tmp/.../sym_parent/out must fail closed before creating `out` inside outside_dir.
        let sym_out = sym_parent.join("out");
        assert!(prepare_batch_output_dir(&sym_out).is_err());
        assert!(!outside_dir.join("out").exists());

        // Existing real subdirectory reached via symlinked ancestor must fail closed.
        assert!(write_cli_file_no_symlink(
            &sym_parent.join("real_sub").join("summary.txt"),
            b"leak"
        )
        .is_err());
        assert!(!existing_real_sub.join("summary.txt").exists());

        // Leaf file symlink inside real directory must still fail closed.
        let real_dir = tmp.path().join("real_dir");
        std::fs::create_dir(&real_dir).unwrap();
        let planted = real_dir.join("summary.txt");
        symlink(&outside_file, &planted).unwrap();
        assert!(write_cli_file_no_symlink(&planted, b"overwrite").is_err());
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");

        // Clean real directory succeeds.
        let clean_out = tmp.path().join("clean_out");
        prepare_batch_output_dir(&clean_out).unwrap();
        write_cli_file_no_symlink(&clean_out.join("batch_summary.txt"), b"ok\n").unwrap();
        assert_eq!(
            std::fs::read(clean_out.join("batch_summary.txt")).unwrap(),
            b"ok\n"
        );
    }
}

#[cfg(test)]
mod phi_subcommand_tests {
    use super::*;
    use crate::phi::project_policy::{PhiFocusMode, PhiProjectPolicy};
    use crate::phi::project_tracker::TaskPriority;

    #[test]
    fn phi_policy_show_set_and_persist_toml_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("selfware.toml");
        std::fs::write(&cfg_path, "endpoint = \"http://localhost:8000/v1\"\n").unwrap();

        let mut cfg = Config::default();
        let shown =
            handle_phi_policy_action(&mut cfg, PhiPolicyAction::Show { json: false }).unwrap();
        assert!(shown.contains("Phi Project Policy:"));

        let set_out = handle_phi_policy_action(
            &mut cfg,
            PhiPolicyAction::Set {
                default_task_timebox_mins: Some(45),
                checkpoint_50: None,
                checkpoint_80: None,
                stall_replan_mins: None,
                focus_mode: Some(PhiFocusMode::DeepWork),
                p0_tier: None,
                normal_tier: None,
                triage_tier: None,
                max_parallel_agents: Some(6),
                battery_max_parallel_agents: None,
                require_clean_success: None,
                require_test_pass: None,
                auto_verify_caveats: None,
                forbid_unmetered_tokens: None,
                block_on_taint: None,
                offline_fallback_fg270m: None,
                digest_cron: None,
                clear_digest_cron: false,
                persist_path: Some(cfg_path.clone()),
                json: false,
            },
        )
        .unwrap();
        assert!(set_out.contains("default=45m"));
        assert!(set_out.contains("focus_mode=deep_work"));

        let saved_toml = std::fs::read_to_string(&cfg_path).unwrap();
        let reparsed: Config = toml::from_str(&saved_toml).unwrap();
        assert_eq!(reparsed.endpoint, "http://localhost:8000/v1");
        assert_eq!(reparsed.phi.policy.default_task_timebox_mins, 45);
        assert_eq!(reparsed.phi.policy.focus_mode, PhiFocusMode::DeepWork);
        assert_eq!(reparsed.phi.policy.max_parallel_agents, 6);
    }

    #[test]
    fn phi_project_add_milestone_task_status_and_tick() {
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join(".selfware/phi_projects.json");
        let policy = PhiProjectPolicy::default();

        handle_phi_project_action(
            tmp.path(),
            &policy,
            PhiProjectAction::Add {
                id: Some("p1".into()),
                name: "Selfware v0.9.20".into(),
                description: None,
                store_path: Some(store.clone()),
                json: false,
            },
        )
        .unwrap();
        handle_phi_project_action(
            tmp.path(),
            &policy,
            PhiProjectAction::Milestone {
                project_id: "p1".into(),
                id: Some("m3".into()),
                title: "Phi Tracker".into(),
                deadline_utc: None,
                store_path: Some(store.clone()),
                json: false,
            },
        )
        .unwrap();
        let task_msg = handle_phi_project_action(
            tmp.path(),
            &policy,
            PhiProjectAction::AddTask {
                project_id: "p1".into(),
                milestone_id: "m3".into(),
                id: Some("t1".into()),
                title: "Implement ledger".into(),
                priority: TaskPriority::P0,
                timebox_mins: Some(20),
                store_path: Some(store.clone()),
                json: false,
            },
        )
        .unwrap();
        assert!(task_msg.contains("tier: deep"));

        let status = handle_phi_project_action(
            tmp.path(),
            &policy,
            PhiProjectAction::Status {
                project_id: Some("p1".into()),
                store_path: Some(store.clone()),
                json: false,
            },
        )
        .unwrap();
        assert!(status.contains("ETA=unmeasured"));
        assert!(status.contains("Implement ledger"));

        let tick_out = handle_phi_project_action(
            tmp.path(),
            &policy,
            PhiProjectAction::Tick {
                project_id: Some("p1".into()),
                on_battery: true,
                now_ms: Some(10_000),
                store_path: Some(store),
                json: false,
            },
        )
        .unwrap();
        assert!(tick_out.contains("max_parallel=2"));
    }

    #[test]
    fn batch_outcome_classification_gates_pass_strictly_on_clean_success() {
        use crate::agent::failure_mode::{
            FailureKind, FailureMode, VERIFICATION_NOT_PERFORMED_NOTE,
        };

        // 1. Clean `FailureMode` (`is_clean_success() == true`) -> `BatchTaskStatus::Pass`
        let clean = FailureMode {
            kind: FailureKind::NoChange,
            evidence: "0 mutating tool calls".to_string(),
            advice: "none".to_string(),
            restored_files: Vec::new(),
        };
        assert!(clean.is_clean_success());
        assert_eq!(
            classify_batch_task_outcome(&Ok(()), Some(&clean)),
            BatchTaskStatus::Pass
        );

        // 2. Caveated `Ok(())` (`is_nonfailure() == true`, `is_clean_success() == false`) -> `Caveat`
        let caveated = FailureMode {
            kind: FailureKind::Success,
            evidence: format!("1 mutating tool call; {VERIFICATION_NOT_PERFORMED_NOTE}"),
            advice: "run tests".to_string(),
            restored_files: Vec::new(),
        };
        assert!(caveated.kind.is_nonfailure());
        assert!(!caveated.is_clean_success());
        let got_caveat = classify_batch_task_outcome(&Ok(()), Some(&caveated));
        assert!(!got_caveat.is_clean_pass());
        assert_eq!(got_caveat.label(), "CAVEAT");
        assert!(
            got_caveat
                .detail()
                .is_some_and(|d| d.contains("verification NOT PERFORMED")),
            "{got_caveat:?}"
        );

        // 3. Unclassified `Ok(())` (`None`) -> `Caveat("outcome not classified")`
        assert_eq!(
            classify_batch_task_outcome(&Ok(()), None),
            BatchTaskStatus::Caveat("outcome not classified".to_string())
        );

        // 4. `Err(...)` -> `Fail`
        let err_res: Result<()> = Err(anyhow::anyhow!("Task timed out after 5s"));
        assert_eq!(
            classify_batch_task_outcome(&err_res, Some(&clean)),
            BatchTaskStatus::Fail("Task timed out after 5s".to_string())
        );
    }

    #[tokio::test]
    async fn state_delete_and_export_fail_closed_when_target_state_is_absent() {
        let _out = crate::test_support::OutputStateGuard::hold();
        let tmp = tempfile::tempdir().unwrap();
        let state_dir = tmp.path().join("state");
        let dir_str = state_dir.to_string_lossy().to_string();

        // 1. Absent state in human text and --quiet modes: returns NotFound error, never prints "Deleted"
        for quiet in [false, true] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let res = handle_state_command_with_io(
                StateCommands::Delete {
                    workflow: "missing_wf".to_string(),
                    dir: Some(dir_str.clone()),
                    force: true,
                },
                false,
                false,
                quiet,
                &mut out,
                &mut err,
            )
            .await;
            let delete_err = res.expect_err("deleting absent workflow state must fail");
            assert_ne!(crate::errors::get_exit_code(&delete_err), 0);
            assert!(
                delete_err.to_string().contains("not found"),
                "expected not-found message, got: {delete_err}"
            );
            assert!(
                out.is_empty(),
                "must not print 'Deleted' on absent state: {:?}",
                String::from_utf8_lossy(&out)
            );
            let edge_msg = crate::cli::process_exit_message(&delete_err, false)
                .expect("process edge must report diagnostic to stderr");
            assert!(edge_msg.contains("missing_wf"));
        }

        // 2. Absent state in --json and stream-json modes: emits ok=false, deleted=false + stderr diagnostic + non-zero Err
        for stream_json in [false, true] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let res = handle_state_command_with_io(
                StateCommands::Delete {
                    workflow: "missing_wf".to_string(),
                    dir: Some(dir_str.clone()),
                    force: true,
                },
                true,
                stream_json,
                false,
                &mut out,
                &mut err,
            )
            .await;
            let delete_err = res.expect_err("JSON state delete on absent state must fail");
            assert_ne!(crate::errors::get_exit_code(&delete_err), 0);
            let out_str = String::from_utf8(out).unwrap();
            if stream_json {
                assert_eq!(out_str.trim().lines().count(), 1);
            }
            let parsed: serde_json::Value = serde_json::from_str(&out_str).unwrap();
            assert_eq!(parsed["ok"], serde_json::Value::Bool(false));
            assert_eq!(parsed["deleted"], serde_json::Value::Bool(false));
            assert_eq!(parsed["workflow"], "missing_wf");
            assert!(parsed["error"]
                .as_str()
                .is_some_and(|m| m.contains("not found")));
            let err_str = String::from_utf8(err).unwrap();
            assert!(err_str.contains("missing_wf") && err_str.contains("not found"));
        }

        // 3. Sibling `state export` on absent workflow state also fails closed without creating output file
        let missing_export = tmp.path().join("should_not_exist.json");
        let mut out = Vec::new();
        let mut err = Vec::new();
        let exp_err = handle_state_command_with_io(
            StateCommands::Export {
                workflow: "missing_wf".to_string(),
                output: missing_export.to_string_lossy().to_string(),
                dir: Some(dir_str.clone()),
            },
            false,
            false,
            false,
            &mut out,
            &mut err,
        )
        .await
        .expect_err("exporting absent workflow state must fail");
        assert!(exp_err.to_string().contains("not found"));
        assert!(!missing_export.exists());

        // 4. Importing real state, deleting once succeeds, and deleting a second time fails closed
        let seed_path = tmp.path().join("seed.json");
        std::fs::write(&seed_path, r#"{"step": 3}"#).unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        handle_state_command_with_io(
            StateCommands::Import {
                workflow: "real_wf".to_string(),
                input: seed_path.to_string_lossy().to_string(),
                dir: Some(dir_str.clone()),
                force: false,
            },
            false,
            false,
            false,
            &mut out,
            &mut err,
        )
        .await
        .unwrap();

        let mut del_out = Vec::new();
        let mut del_err = Vec::new();
        handle_state_command_with_io(
            StateCommands::Delete {
                workflow: "real_wf".to_string(),
                dir: Some(dir_str.clone()),
                force: true,
            },
            true,
            false,
            false,
            &mut del_out,
            &mut del_err,
        )
        .await
        .unwrap();
        let del_json: serde_json::Value = serde_json::from_slice(&del_out).unwrap();
        assert_eq!(del_json["ok"], serde_json::Value::Bool(true));
        assert_eq!(del_json["deleted"], serde_json::Value::Bool(true));

        // Second delete on the now-absent workflow must fail closed
        let mut del2_out = Vec::new();
        let mut del2_err = Vec::new();
        let second_err = handle_state_command_with_io(
            StateCommands::Delete {
                workflow: "real_wf".to_string(),
                dir: Some(dir_str),
                force: true,
            },
            false,
            false,
            false,
            &mut del2_out,
            &mut del2_err,
        )
        .await
        .expect_err("second delete of already-deleted state must fail");
        assert!(second_err.to_string().contains("not found"));
        assert!(del2_out.is_empty());
    }

    #[tokio::test]
    async fn state_list_fails_closed_on_corrupt_or_symlink_state_files_across_text_and_json() {
        let _out = crate::test_support::OutputStateGuard::hold();
        let tmp = tempfile::tempdir().unwrap();
        let state_dir = tmp.path().join("state");
        let dir_str = state_dir.to_string_lossy().to_string();

        // Ensure directory exists via a clean empty list first.
        {
            let mut out = Vec::new();
            let mut err = Vec::new();
            handle_state_command_with_io(
                StateCommands::List {
                    dir: Some(dir_str.clone()),
                },
                false,
                false,
                false,
                &mut out,
                &mut err,
            )
            .await
            .unwrap();
            assert!(String::from_utf8_lossy(&out).contains("No saved workflow state found."));
        }

        // 1. Corrupt `.json` state file in `state_dir` fails closed across text, --quiet, --json, and stream-json.
        let corrupt_file = state_dir.join("broken_wf.json");
        std::fs::write(&corrupt_file, "{corrupt-json").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&corrupt_file, std::fs::Permissions::from_mode(0o600))
                .unwrap();
        }

        for quiet in [false, true] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let list_err = handle_state_command_with_io(
                StateCommands::List {
                    dir: Some(dir_str.clone()),
                },
                false,
                false,
                quiet,
                &mut out,
                &mut err,
            )
            .await
            .expect_err("state list on corrupt .json file must fail closed");
            assert_ne!(crate::errors::get_exit_code(&list_err), 0);
            assert!(
                out.is_empty(),
                "text/quiet state list must not claim 'No saved workflow state found.' on corrupt state: {:?}",
                String::from_utf8_lossy(&out)
            );
            assert!(list_err.to_string().contains("broken_wf.json"));
        }

        for stream_json in [false, true] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let list_err = handle_state_command_with_io(
                StateCommands::List {
                    dir: Some(dir_str.clone()),
                },
                true,
                stream_json,
                false,
                &mut out,
                &mut err,
            )
            .await
            .expect_err("JSON state list on corrupt .json file must fail closed");
            assert_ne!(crate::errors::get_exit_code(&list_err), 0);
            let out_str = String::from_utf8(out).unwrap();
            if stream_json {
                assert_eq!(out_str.trim().lines().count(), 1);
            }
            let parsed: serde_json::Value = serde_json::from_str(&out_str).unwrap();
            assert_eq!(parsed["ok"], serde_json::Value::Bool(false));
            assert_eq!(parsed["command"], "state.list");
            assert!(parsed["error"]
                .as_str()
                .is_some_and(|m| m.contains("broken_wf.json")));
            assert!(String::from_utf8(err).unwrap().contains("broken_wf.json"));
        }
        std::fs::remove_file(&corrupt_file).unwrap();

        // 2. Symlinked `.json` state file in `state_dir` also fails closed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = tmp.path().join("outside.json");
            std::fs::write(&outside, "{}").unwrap();
            let sym_path = state_dir.join("sym_wf.json");
            symlink(&outside, &sym_path).unwrap();

            let mut out = Vec::new();
            let mut err = Vec::new();
            let sym_err = handle_state_command_with_io(
                StateCommands::List { dir: Some(dir_str) },
                true,
                false,
                false,
                &mut out,
                &mut err,
            )
            .await
            .expect_err("state list on symlinked .json file must fail closed");
            assert_ne!(crate::errors::get_exit_code(&sym_err), 0);
            let parsed: serde_json::Value = serde_json::from_slice(&out).unwrap();
            assert_eq!(parsed["ok"], serde_json::Value::Bool(false));
            assert!(parsed["error"]
                .as_str()
                .is_some_and(|m| m.contains("sym_wf.json")));
        }
    }

    #[tokio::test]
    async fn batch_on_empty_or_comment_only_file_fails_closed_across_text_quiet_and_json() {
        let _out = crate::test_support::OutputStateGuard::hold();
        let tmp = tempfile::tempdir().unwrap();
        let empty_file = tmp.path().join("empty_tasks.txt");
        std::fs::write(&empty_file, "").unwrap();
        let comments_only_file = tmp.path().join("comments_only.txt");
        std::fs::write(&comments_only_file, "   \n# comment 1\n  # comment 2\n\n").unwrap();

        for path in [&empty_file, &comments_only_file] {
            let file_str = path.to_string_lossy().to_string();

            // 1. Human text and --quiet modes: return non-zero Config error, 0 stdout bytes,
            //    and clear stderr message at process edge.
            for quiet in [false, true] {
                let mut out = Vec::new();
                let mut err = Vec::new();
                let batch_err = load_and_validate_batch_tasks_with_io(
                    &file_str, quiet, false, false, &mut out, &mut err,
                )
                .expect_err("empty batch task file must fail closed");
                assert_eq!(
                    crate::errors::get_exit_code(&batch_err),
                    crate::errors::EXIT_CONFIG_ERROR
                );
                assert!(out.is_empty(), "empty batch must not pollute stdout");
                let edge_stderr = crate::cli::process_exit_message(&batch_err, false)
                    .expect("text and --quiet modes must emit stderr diagnostic");
                assert!(edge_stderr.contains("No tasks found in batch task file"));
            }

            // 2. --json and stream-json modes (with or without --quiet): emit ok=false JSON to stdout,
            //    diagnostic to stderr, and return non-zero Config error.
            for (stream_json, quiet) in [(false, false), (true, true)] {
                let mut out = Vec::new();
                let mut err = Vec::new();
                let batch_err = load_and_validate_batch_tasks_with_io(
                    &file_str,
                    quiet,
                    true,
                    stream_json,
                    &mut out,
                    &mut err,
                )
                .expect_err("JSON empty batch task file must fail closed");
                assert_eq!(
                    crate::errors::get_exit_code(&batch_err),
                    crate::errors::EXIT_CONFIG_ERROR
                );
                let out_str = String::from_utf8(out).unwrap();
                if stream_json {
                    assert_eq!(out_str.trim().lines().count(), 1);
                }
                let parsed: serde_json::Value = serde_json::from_str(&out_str).unwrap();
                assert_eq!(parsed["ok"], serde_json::Value::Bool(false));
                assert_eq!(parsed["command"], "batch");
                assert!(parsed["error"]
                    .as_str()
                    .is_some_and(|m| m.contains("No tasks found")));
                let err_str = String::from_utf8(err).unwrap();
                assert!(err_str.contains("No tasks found in batch task file"));
            }
        }

        // 3. End-to-end `handle_batch_command` with `quiet = true` on empty file returns Err before preflight
        let cfg = Config::default();
        let ctx = WorkshopContext::default();
        let out_dir = tmp.path().join("batch_out");
        let e2e_err = handle_batch_command(
            &cfg,
            &ctx,
            true,
            empty_file.to_string_lossy().to_string(),
            1,
            30,
            out_dir.to_string_lossy().to_string(),
            false,
        )
        .await
        .expect_err("handle_batch_command on empty file with --quiet must fail closed");
        assert_eq!(
            crate::errors::get_exit_code(&e2e_err),
            crate::errors::EXIT_CONFIG_ERROR
        );
        assert!(!out_dir.exists());
    }
}
