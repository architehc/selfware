//! Long-running test runner.

use super::config::LongRunningConfig;
use super::project::{ProjectResult, ProjectStatus, ProjectType};
use crate::bench_harness::subprocess::{
    apply_env_allowlist, run_with_activity_aware_group_timeout,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A test task definition.
#[derive(Debug, Clone)]
pub struct TestTask {
    pub name: String,
    pub project_type: ProjectType,
    pub setup: TaskSetup,
    pub prompt: String,
}

/// Setup for a test task.
#[derive(Debug, Clone)]
pub enum TaskSetup {
    /// Greenfield Rust project.
    RustGreenfield { name: String },
    /// Python project.
    Python,
    /// Go project.
    Go { module: String },
    /// Template-based project.
    Template { name: String },
}

/// Runner for long-running system tests.
pub struct LongRunningRunner {
    config: LongRunningConfig,
    selfware_path: PathBuf,
    start_time: Instant,
}

impl LongRunningRunner {
    /// Create a new runner with the given configuration.
    pub fn new(config: LongRunningConfig) -> Result<Self, String> {
        config.validate()?;

        // Find selfware binary
        let selfware_path = find_selfware_binary()?;

        Ok(Self {
            config,
            selfware_path,
            start_time: Instant::now(),
        })
    }

    /// Check if the test should continue running.
    pub fn should_continue(&self) -> bool {
        self.start_time.elapsed() < self.config.max_duration
    }

    /// Get remaining time.
    pub fn time_remaining(&self) -> Duration {
        let elapsed = self.start_time.elapsed();
        if elapsed >= self.config.max_duration {
            Duration::ZERO
        } else {
            self.config.max_duration - elapsed
        }
    }

    /// Run a single test task.
    pub async fn run_task(&self, task: &TestTask, work_dir: &Path) -> ProjectResult {
        if let Err(e) = crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(
            &self.config.endpoint,
        ) {
            return self.create_error_result(&task.name, &e.to_string());
        }
        let task_start = Instant::now();

        // Setup project
        if let Err(e) = self.setup_project(&task.setup, work_dir).await {
            return ProjectResult {
                name: task.name.clone(),
                status: ProjectStatus::Fail,
                duration_secs: 0,
                steps: 0,
                src_lines: 0,
                compiles: false,
                tests_passed: 0,
                tests_failed: 0,
                outcome_label: format!("setup_failed: {}", e),
            };
        }

        // Write selfware.toml
        let config_toml = self.config.to_selfware_toml();
        if let Err(e) = crate::session::checkpoint::write_bytes_atomically(
            &work_dir.join("selfware.toml"),
            config_toml.as_bytes(),
            0o644,
        ) {
            return self.create_error_result(&task.name, &format!("config_write_failed: {}", e));
        }

        // Run selfware
        let log_path = work_dir
            .parent()
            .unwrap()
            .join(format!("{}.log", task.name));
        let mut cmd = Command::new(&self.selfware_path);
        cmd.arg("-c")
            .arg(work_dir.join("selfware.toml"))
            .arg("-C")
            .arg(work_dir);
        if self.config.yolo_mode {
            cmd.arg("--yolo");
        }
        if crate::boot::offline_fallback::is_process_offline_mode() {
            cmd.arg("--offline");
        }
        cmd.arg("--ascii")
            .arg("--no-color")
            .arg("-p")
            .arg(&task.prompt)
            // Discard stderr: only stdout is consumed (count_steps / extract_
            // outcome / the log), and `run_with_group_timeout` drains ONLY
            // stdout — piping stderr into an undrained pipe would let a chatty
            // child fill it and block, then be falsely reported as timed out.
            .stderr(Stdio::null());
        // Scrub the agent's environment to the shared allowlist (drop the
        // operator's unrelated secrets); the model endpoint comes from the
        // written selfware.toml, not the environment.
        apply_env_allowlist(&mut cmd);

        // Run under a wall-clock timeout in its own process group, so a hung
        // agent — and every git/cargo/tool process it spawned — is killed
        // rather than orphaned. The blocking spawn+wait runs on a blocking
        // thread so the async scheduler isn't stalled.
        let timeout_secs = self.config.timeout_per_project_secs;
        let outcome = match tokio::task::spawn_blocking(move || {
            run_with_activity_aware_group_timeout(
                cmd,
                Duration::from_secs(timeout_secs),
                Duration::from_secs(120),
                Duration::from_secs(timeout_secs.saturating_mul(3)),
            )
        })
        .await
        {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(e)) => {
                return self.create_error_result(&task.name, &format!("spawn error: {}", e));
            }
            Err(_) => {
                return self.create_error_result(&task.name, "task panicked");
            }
        };
        // Save log even on timeout so telemetry is retained (AGENTS.md Rule 3)
        let _ = crate::session::checkpoint::write_bytes_atomically(
            &log_path,
            outcome.stdout.as_bytes(),
            0o644,
        );

        // Evaluate results & reconcile internal agent/checkpoint timeouts with process outcome (`P1.4`).
        let duration = task_start.elapsed().as_secs();
        let steps = count_steps(outcome.stdout.as_bytes());
        let checkpoint_or_agent_timed_out =
            detect_long_running_timeout(&outcome.stdout, work_dir, outcome.exit_code);
        let timed_out = outcome.timed_out || checkpoint_or_agent_timed_out;
        let outcome_label = if timed_out {
            "task_timed_out".to_string()
        } else {
            extract_outcome(outcome.stdout.as_bytes())
        };

        let (compiles, tests_passed, tests_failed, src_lines) =
            self.evaluate_project(&task.project_type, work_dir);

        let raw_status =
            ProjectStatus::from_results(compiles, tests_passed, tests_failed, src_lines);
        let status = if outcome.timed_out {
            ProjectStatus::Fail
        } else if checkpoint_or_agent_timed_out {
            // Reconcile internal turn/step/wall timeout: never greenwash into Green.
            match raw_status {
                ProjectStatus::Green | ProjectStatus::Partial => ProjectStatus::Partial,
                _ => ProjectStatus::Fail,
            }
        } else if outcome.exit_code != 0 && raw_status == ProjectStatus::Green {
            // Non-zero agent exit (e.g. contract violation or failed verification)
            // cannot earn Green even if existing project tests still pass.
            ProjectStatus::Partial
        } else {
            raw_status
        };

        ProjectResult {
            name: task.name.clone(),
            status,
            duration_secs: duration,
            steps,
            src_lines,
            compiles,
            tests_passed,
            tests_failed,
            outcome_label,
        }
    }

    /// Setup a project based on task setup.
    async fn setup_project(&self, setup: &TaskSetup, dir: &Path) -> std::io::Result<()> {
        use super::project::{scaffold_go, scaffold_python, scaffold_rust, scaffold_template};

        match setup {
            TaskSetup::RustGreenfield { name } => scaffold_rust(name, dir),
            TaskSetup::Python => scaffold_python(dir),
            TaskSetup::Go { module } => scaffold_go(module, dir),
            TaskSetup::Template { name } => {
                scaffold_template(name, &self.config.templates_dir, dir)
            }
        }
    }

    /// Evaluate a project after running.
    fn evaluate_project(
        &self,
        project_type: &ProjectType,
        work_dir: &Path,
    ) -> (bool, usize, usize, usize) {
        let compiles = self.check_compiles(project_type, work_dir);
        let src_lines = self.count_source_lines(project_type, work_dir);

        let (passed, failed) = if compiles {
            self.run_tests(project_type, work_dir)
        } else {
            (0, 0)
        };

        (compiles, passed, failed, src_lines)
    }

    /// Check if the project compiles.
    fn check_compiles(&self, project_type: &ProjectType, work_dir: &Path) -> bool {
        let cmd_parts = project_type.check_command();
        if cmd_parts.is_empty() {
            return false;
        }

        let prog = if cmd_parts[0] == "cargo" {
            crate::tools::cargo::cargo_program()
        } else {
            std::path::PathBuf::from(cmd_parts[0])
        };
        let mut cmd = Command::new(prog);
        apply_env_allowlist(&mut cmd);
        crate::safety::process_env::pin_std_rustup_toolchain(&mut cmd);
        cmd.args(&cmd_parts[1..])
            .current_dir(work_dir)
            .env("XDG_RUNTIME_DIR", "/tmp/xdg-run-selfware");

        match cmd.output() {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                check_output_succeeded(project_type, output.status.success(), &stdout, &stderr)
            }
            Err(_) => false,
        }
    }

    /// Run tests and count results.
    fn run_tests(&self, project_type: &ProjectType, work_dir: &Path) -> (usize, usize) {
        let cmd_parts = project_type.test_command();
        if cmd_parts.is_empty() {
            return (0, 0);
        }

        let prog = if cmd_parts[0] == "cargo" {
            crate::tools::cargo::cargo_program()
        } else {
            std::path::PathBuf::from(cmd_parts[0])
        };
        let mut cmd = Command::new(prog);
        apply_env_allowlist(&mut cmd);
        crate::safety::process_env::pin_std_rustup_toolchain(&mut cmd);
        cmd.args(&cmd_parts[1..])
            .current_dir(work_dir)
            .env("XDG_RUNTIME_DIR", "/tmp/xdg-run-selfware");

        match cmd.output() {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout);

                parse_test_counts(project_type, &stdout)
            }
            Err(_) => (0, 0),
        }
    }

    /// Count source lines in the project.
    fn count_source_lines(&self, project_type: &ProjectType, work_dir: &Path) -> usize {
        let ext = project_type.source_extension();
        if ext.is_empty() {
            return 0;
        }

        let mut total = 0;
        if let Ok(entries) = std::fs::read_dir(work_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().map(|e| e == ext).unwrap_or(false) {
                    if let Ok(content) = crate::tools::file::read_to_string_capped(
                        &path,
                        crate::tools::file::MAX_READ_SIZE,
                    ) {
                        total += content.lines().count();
                    }
                }
            }
        }

        // Also check src/ for Rust
        if *project_type == ProjectType::Rust || *project_type == ProjectType::Template {
            if let Ok(entries) = std::fs::read_dir(work_dir.join("src")) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().map(|e| e == "rs").unwrap_or(false) {
                        if let Ok(content) = crate::tools::file::read_to_string_capped(
                            &path,
                            crate::tools::file::MAX_READ_SIZE,
                        ) {
                            total += content.lines().count();
                        }
                    }
                }
            }
        }

        total
    }

    /// Create an error result.
    fn create_error_result(&self, name: &str, error: &str) -> ProjectResult {
        ProjectResult {
            name: name.to_string(),
            status: ProjectStatus::Fail,
            duration_secs: 0,
            steps: 0,
            src_lines: 0,
            compiles: false,
            tests_passed: 0,
            tests_failed: 0,
            outcome_label: error.to_string(),
        }
    }
}

/// Evaluate whether a compile/check command succeeded.
///
/// Requires a zero exit status (`status_success == true`); Cargo writes its
/// `Finished` banner to `stderr`, not `stdout`, and a non-zero exit must never
/// be reported as compiling simply because `stderr` lacked the word `"error"`.
pub(crate) fn check_output_succeeded(
    project_type: &ProjectType,
    status_success: bool,
    stdout: &str,
    stderr: &str,
) -> bool {
    if !status_success {
        return false;
    }
    match project_type {
        ProjectType::Rust | ProjectType::Template => {
            stdout.contains("Finished")
                || stderr.contains("Finished")
                || (!stderr.contains("error[") && !stderr.contains("error:"))
        }
        ProjectType::Python => true,
        ProjectType::Go => !stderr.contains("build failed"),
    }
}

/// Find the selfware binary.
fn find_selfware_binary() -> Result<PathBuf, String> {
    // Prefer the currently running selfware executable when invoked via `selfware long-test`.
    if let Ok(exe) = std::env::current_exe() {
        if exe.file_name().and_then(|n| n.to_str()) == Some("selfware") && exe.exists() {
            return Ok(exe);
        }
    }

    // Check common locations
    let candidates = [
        "./target/release-fast/selfware",
        "./target/release/selfware",
        "./target/debug/selfware",
        "/usr/local/bin/selfware",
        "/usr/bin/selfware",
    ];

    for path in &candidates {
        let path = PathBuf::from(path);
        if path.exists() {
            return Ok(path);
        }
    }

    // Try which
    let mut cmd = Command::new("which");
    apply_env_allowlist(&mut cmd);
    if let Ok(output) = cmd.arg("selfware").output() {
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Ok(PathBuf::from(path));
            }
        }
    }

    Err("Could not find selfware binary. Please build with: cargo build --release".into())
}

/// Count steps from log output.
fn count_steps(output: &[u8]) -> usize {
    let text = String::from_utf8_lossy(output);
    text.lines()
        .filter(|l| {
            let trimmed = l.trim_start();
            (trimmed.starts_with("[Step ") && trimmed.contains("] "))
                || trimmed.contains("📝 Step ")
                || (trimmed.contains("Step") && trimmed.contains("Executing"))
        })
        .count()
}

/// Detect internal agent timeouts from stdout banners/JSON or saved `.selfware`
/// checkpoints/telemetry so timed-out runs are never greenwashed into `Green` (`P1.4`).
pub(crate) fn detect_long_running_timeout(stdout: &str, work_dir: &Path, exit_code: i32) -> bool {
    let lower = stdout.to_ascii_lowercase();
    if stdout.contains("Task aborted (TIMEOUT)")
        || stdout.contains("Task aborted (CALL_TIME_CAP)")
        || lower.contains("wall-clock timeout:")
        || lower.contains("per-call time cap exceeded")
        || lower.contains("[task cancelled by timeout]")
        || lower.contains("\"task_status\":\"task_timed_out\"")
        || lower.contains("\"failure_mode\":\"timeout\"")
        || (exit_code != 0 && crate::errors::is_timeout_error_text(stdout))
    {
        return true;
    }

    let sw_dir = work_dir.join(".selfware");
    if sw_dir.is_dir() {
        for entry in walkdir::WalkDir::new(&sw_dir)
            .max_depth(4)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if !name.ends_with(".json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            if val.get("task_status").and_then(|v| v.as_str()) == Some("task_timed_out") {
                return true;
            }
            if matches!(
                val.get("kind").and_then(|v| v.as_str()),
                Some("Timeout" | "CallTimeCap")
            ) {
                return true;
            }
            if let Some(errors) = val.get("errors").and_then(|v| v.as_array()) {
                if errors.iter().any(|err| {
                    let recovered = err
                        .get("recovered")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let msg = err.get("error").and_then(|v| v.as_str()).unwrap_or("");
                    !recovered && crate::errors::is_timeout_error_text(msg)
                }) {
                    return true;
                }
            }
        }
    }
    false
}

/// Extract outcome label from log output.
fn extract_outcome(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    text.lines()
        .rev()
        .find_map(|l| {
            let trimmed = l.trim();
            trimmed
                .strip_prefix("outcome:")
                .or_else(|| trimmed.strip_prefix("Outcome:"))
                .or_else(|| {
                    l.split_once("Outcome:")
                        .or_else(|| l.split_once("outcome:"))
                        .map(|(_, rhs)| rhs)
                })
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "none".to_string())
}

/// `(passed, failed)` from a project's test-runner stdout.
///
/// - Rust/Template (`cargo test`): summed over EVERY libtest `test result:`
///   line (one per test binary). The previous per-line "last word before
///   `passed`" scan also summed stray numbers from any line ending in one.
/// - Python (`pytest -v`): the final `N passed, M failed` tally; falls back
///   to counting per-test `PASSED`/`FAILED` lines. The previous
///   `matches(" passed").count()` counted the summary line once (always 1).
/// - Go (`go test -v`): `--- PASS` / `--- FAIL` lines.
pub(crate) fn parse_test_counts(project_type: &ProjectType, stdout: &str) -> (usize, usize) {
    match project_type {
        ProjectType::Rust | ProjectType::Template => {
            crate::tools::cargo::libtest_totals(stdout).map_or((0, 0), |t| (t.passed, t.failed))
        }
        ProjectType::Python => pytest_counts(stdout),
        ProjectType::Go => (
            stdout.matches("--- PASS").count(),
            stdout.matches("--- FAIL").count(),
        ),
    }
}

/// pytest's closing tally (`=== 3 failed, 12 passed in 0.40s ===`), else
/// per-test ` PASSED` / ` FAILED` lines from `-v` output.
fn pytest_counts(stdout: &str) -> (usize, usize) {
    let tally = stdout.lines().rev().find_map(|line| {
        let l = line.trim().trim_matches('=').trim();
        let mut passed = None;
        let mut failed = None;
        for part in l.split(',') {
            let mut words = part.split_whitespace();
            let (Some(n), Some(kind)) = (words.next(), words.next()) else {
                continue;
            };
            let Ok(n) = n.parse::<usize>() else {
                continue;
            };
            match kind {
                "passed" => passed = Some(n),
                "failed" | "error" | "errors" => *failed.get_or_insert(0) += n,
                _ => {}
            }
        }
        (passed.is_some() || failed.is_some()).then(|| (passed.unwrap_or(0), failed.unwrap_or(0)))
    });
    tally.unwrap_or_else(|| {
        let per_test = |tag: &str| stdout.lines().filter(|l| l.contains(tag)).count();
        (per_test(" PASSED"), per_test(" FAILED"))
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/long_running/runner/runner_test.rs"]
mod tests;

#[cfg(test)]
mod p1_4_timeout_reconciliation_tests {
    use super::*;
    use crate::bench_harness::long_running::project::{ProjectResult, ProjectStatus};
    use crate::bench_harness::long_running::report::LongRunningReport;
    use crate::errors::TaskExecutionStatus;

    #[test]
    fn detect_long_running_timeout_catches_unrecovered_checkpoint_timeouts_and_summary_disambiguates_status(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let sw = tmp.path().join(".selfware").join("checkpoints");
        std::fs::create_dir_all(&sw).unwrap();
        std::fs::write(
            sw.join("cp1.json"),
            r#"{"task_id":"cp1","errors":[{"step":2,"error":"Step timeout after 45 seconds","recovered":false}]}"#,
        )
        .unwrap();

        assert!(
            detect_long_running_timeout("completed", tmp.path(), 0),
            "unrecovered timeout checkpoint must be detected even if process exited 0"
        );

        let mut report = LongRunningReport::new();
        report.add_result(ProjectResult {
            name: "timed_out_proj".into(),
            status: ProjectStatus::Partial,
            duration_secs: 60,
            steps: 3,
            src_lines: 20,
            compiles: true,
            tests_passed: 2,
            tests_failed: 0,
            outcome_label: "task_timed_out".into(),
        });
        report.add_result(ProjectResult {
            name: "green_proj".into(),
            status: ProjectStatus::Green,
            duration_secs: 10,
            steps: 2,
            src_lines: 15,
            compiles: true,
            tests_passed: 3,
            tests_failed: 0,
            outcome_label: "completed".into(),
        });

        let out_dir = tmp.path().join("report_out");
        report.write_to_dir(&out_dir).unwrap();
        let summary_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out_dir.join("summary.json")).unwrap()).unwrap();
        assert_eq!(
            summary_json["runner_process_finished"],
            serde_json::json!(true)
        );
        assert_eq!(
            summary_json["harness_status"],
            serde_json::json!("runner_process_finished")
        );
        assert_eq!(
            summary_json["by_task_status"]["task_timed_out"],
            serde_json::json!(1)
        );
        assert_eq!(
            summary_json["by_task_status"]["task_succeeded"],
            serde_json::json!(1)
        );
        assert_eq!(
            report.results[0].task_status(),
            TaskExecutionStatus::TaskTimedOut
        );
        assert_eq!(
            report.results[1].task_status(),
            TaskExecutionStatus::TaskSucceeded
        );
    }
}
