use super::analyzer::ErrorAnalyzer;
use super::argv_guard::reject_flag_like_operand;
use super::workspace_root::CommandRootExt;
use super::Tool;
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use tracing::instrument;

/// Resolve the `cargo` binary. Prefers PATH, but falls back to the standard
/// rustup location (`~/.cargo/bin/cargo`) so the cargo tools work even when the
/// agent process was launched without cargo on PATH (observed: cargo_check
/// returned "No such file or directory" and the model then looped trying to
/// verify via full-path shell commands that weren't credited as verification).
/// `pub(crate)` so the evolve apply compile gate resolves cargo the same way.
pub(crate) fn cargo_program() -> std::path::PathBuf {
    let exe = if cfg!(windows) { "cargo.exe" } else { "cargo" };
    if let Some(path) = std::env::var_os("PATH") {
        if std::env::split_paths(&path).any(|dir| dir.join(exe).is_file()) {
            return std::path::PathBuf::from("cargo");
        }
    }
    if let Some(home) = dirs::home_dir() {
        let candidate = home.join(".cargo").join("bin").join(exe);
        if candidate.is_file() {
            return candidate;
        }
    }
    std::path::PathBuf::from("cargo")
}

/// Marker naming the "no Cargo.toml here" refusal, so the verification
/// accounting can tell a cargo tool that ran nothing from a failing check.
pub(crate) const NO_CARGO_MANIFEST_MARKER: &str = "NO_CARGO_MANIFEST";

/// Fail fast when the cargo tool would run where no Cargo.toml exists (the
/// directory or any parent — where cargo itself looks).
///
/// 0.9.4 live finding: the final review of a Python project ran `cargo_check`
/// and the run reported "verification FAILED". The call is refused with a
/// typed error that names the project's actual languages, and the accounting
/// (`tool_dispatch::verification_call_ran_nothing`) never counts it as a
/// failing verification of the task.
pub(crate) fn ensure_cargo_manifest(tool: &str) -> Result<()> {
    let anchored = crate::tools::workspace_root::anchor_path(std::path::Path::new("."));
    let anchored = if anchored.is_absolute() {
        anchored
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&anchored))
            .unwrap_or(anchored)
    };
    let dir: std::path::PathBuf = anchored
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    if crate::agent::verification_scope::cargo_project_root(&dir).is_some() {
        return Ok(());
    }
    let languages: Vec<String> = crate::doctor::detect_project_languages(&dir)
        .iter()
        .map(ToString::to_string)
        .collect();
    let detected = if languages.is_empty() {
        String::new()
    } else {
        format!(" This project is {}:", languages.join(" + "))
    };
    Err(crate::errors::ToolError::Execution {
        name: tool.to_string(),
        message: format!(
            "{NO_CARGO_MANIFEST_MARKER}: no Cargo.toml in {} or any parent directory — this \
             is not a Rust project, so `{tool}` does not apply and ran nothing (this is not a \
             verification failure).{detected} verify with the project's own checks (e.g. \
             `python3 -m pytest`, `npm test`, `go test ./...`).",
            dir.display()
        ),
    }
    .into())
}

/// Maximum output buffer size from a cargo command (16 MB).
/// Prevents a runaway cargo process from consuming unlimited memory.
const MAX_CARGO_OUTPUT_SIZE: usize = 16 * 1024 * 1024;

/// Timeout for cargo commands to prevent indefinite hangs in TUI mode.
/// This prevents the TUI from getting stuck when cargo commands take too long.
const CARGO_TIMEOUT_SECS: u64 = 300; // 5 minutes

/// Maximum character budget for `cargo_test` stdout in tool output JSON.
const MAX_CARGO_TEST_STDOUT_CHARS: usize = 8_000;
/// Maximum character budget for `cargo_test` stderr in tool output JSON.
const MAX_CARGO_TEST_STDERR_CHARS: usize = 4_000;
/// Maximum character budget for `cargo_check` / `cargo_clippy` diagnostic stderr.
const MAX_CARGO_DIAGNOSTIC_CHARS: usize = 6_000;
/// Maximum character budget for `cargo_fmt` diff/diagnostic output.
const MAX_CARGO_FMT_DIFF_CHARS: usize = 16_000;

/// Combine `cargo fmt` stdout (where `rustfmt --check` writes diffs) and stderr
/// (where cargo/rustfmt writes errors/warnings), bounding with head+tail preservation.
pub(crate) fn bound_cargo_fmt_output(
    stdout_bytes: &[u8],
    stderr_bytes: &[u8],
    stdout_total_bytes: u64,
    stderr_total_bytes: u64,
    stdout_truncated: bool,
    stderr_truncated: bool,
    max_chars: usize,
) -> crate::tools::TruncatedOutput {
    let stdout = String::from_utf8_lossy(stdout_bytes);
    let raw_stderr = String::from_utf8_lossy(stderr_bytes);
    let stderr = crate::safety::redact::redact_secrets(&raw_stderr);
    let combined = match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) => format!("{stdout}\n{stderr}"),
        (false, true) => stdout.into_owned(),
        (true, false) => stderr.into_owned(),
        (true, true) => String::new(),
    };
    let total_bytes = stdout_total_bytes.saturating_add(stderr_total_bytes);
    crate::tools::truncate_chars_head_tail(
        &combined,
        max_chars,
        total_bytes,
        stdout_truncated || stderr_truncated,
    )
}

pub struct CargoTest;
pub struct CargoCheck;
pub struct CargoClippy;
pub struct CargoFmt;

/// Represents a single test result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestResult {
    pub name: String,
    pub status: TestStatus,
    pub duration_ms: Option<u64>,
    pub failure_message: Option<String>,
    pub failure_location: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TestStatus {
    Passed,
    Failed,
    Ignored,
}

/// Structured output from cargo test
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CargoTestOutput {
    /// True only when the run EXECUTED at least one test and none failed. A
    /// run that executed zero tests (a mistyped filter, an ignored-only
    /// suite) is not a passing verification, whatever cargo's exit status.
    pub success: bool,
    /// The run exited cleanly but executed no tests — see [`Self::message`].
    #[serde(default)]
    pub no_tests_ran: bool,
    /// Human-readable explanation when the outcome needs one (zero tests).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub summary: TestSummary,
    pub tests: Vec<TestResult>,
    pub failures: Vec<FailureDetail>,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub stdout_truncated: bool,
    #[serde(default)]
    pub stderr_truncated: bool,
    #[serde(default)]
    pub stdout_total_chars: usize,
    #[serde(default)]
    pub stderr_total_chars: usize,
    #[serde(default)]
    pub stdout_omitted_chars: usize,
    #[serde(default)]
    pub stderr_omitted_chars: usize,
    #[serde(default)]
    pub stream_capture_truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestSummary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureDetail {
    pub test_name: String,
    pub message: String,
    pub location: Option<String>,
    pub stdout: Option<String>,
}

/// Represents a compiler error or warning
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompilerError {
    pub code: Option<String>,
    pub message: String,
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub snippet: String,
    pub suggestion: Option<String>,
    pub severity: Severity,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Note,
    Help,
}

/// Structured output from cargo check
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CargoCheckOutput {
    pub success: bool,
    pub errors: Vec<CompilerError>,
    pub warnings: Vec<CompilerError>,
    pub by_file: HashMap<String, Vec<CompilerError>>,
    pub first_error: Option<CompilerError>,
    pub error_count: usize,
    pub warning_count: usize,
    pub output: String,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub stdout_truncated: bool,
    #[serde(default)]
    pub stderr_truncated: bool,
    #[serde(default)]
    pub output_truncated: bool,
    #[serde(default)]
    pub output_total_chars: usize,
    #[serde(default)]
    pub output_omitted_chars: usize,
    #[serde(default)]
    pub stream_capture_truncated: bool,
}

/// Represents a clippy lint
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClippyLint {
    pub name: String,
    pub message: String,
    pub file: String,
    pub line: u32,
    pub severity: LintLevel,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LintLevel {
    Allow,
    Warn,
    Deny,
    Forbid,
}

/// Structured output from cargo clippy
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CargoClippyOutput {
    pub success: bool,
    pub lints: Vec<ClippyLint>,
    pub by_category: HashMap<String, usize>,
    pub fixable: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub output: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub stdout_truncated: bool,
    #[serde(default)]
    pub stderr_truncated: bool,
    #[serde(default)]
    pub output_truncated: bool,
    #[serde(default)]
    pub output_total_chars: usize,
    #[serde(default)]
    pub output_omitted_chars: usize,
    #[serde(default)]
    pub stream_capture_truncated: bool,
}

#[async_trait]
impl Tool for CargoTest {
    fn name(&self) -> &str {
        "cargo_test"
    }

    fn description(&self) -> &str {
        "Run cargo test with structured output parsing. Returns detailed test results including pass/fail status, failure messages, and locations."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "package": {"type": "string", "description": "Specific package to test"},
                "test_name": {"type": "string", "description": "Specific test to run (substring match)"},
                "release": {"type": "boolean", "default": false, "description": "Run tests in release mode"},
                "no_fail_fast": {"type": "boolean", "default": true, "description": "Run all tests even if some fail"}
            }
        })
    }

    #[instrument(level = "info", skip(self, args), fields(tool_name = self.name()))]
    async fn execute(&self, args: Value) -> Result<Value> {
        let package = args.get("package").and_then(|v| v.as_str());
        let test_name = args.get("test_name").and_then(|v| v.as_str());
        // Both land in cargo argv: `--config=...runner=sh` would run a program.
        // Refused first, whatever the directory holds.
        reject_flag_like_operand("cargo_test", "package", package)?;
        reject_flag_like_operand("cargo_test", "test_name", test_name)?;
        ensure_cargo_manifest(self.name())?;
        let mut cmd = tokio::process::Command::new(cargo_program());
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
        cmd.in_workspace_root();
        cmd.arg("test");

        if let Some(pkg) = package {
            cmd.arg("-p").arg(pkg);
        }

        if let Some(name) = test_name {
            cmd.arg(name);
        }

        if args
            .get("release")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("--release");
        }

        if args
            .get("no_fail_fast")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
        {
            cmd.arg("--no-fail-fast");
        }

        cmd.env("RUST_BACKTRACE", "1");

        let timeout_duration = Duration::from_secs(CARGO_TIMEOUT_SECS);
        let output = match crate::tools::process_guard::run_command_bounded(
            cmd,
            timeout_duration,
            MAX_CARGO_OUTPUT_SIZE,
        )
        .await
        {
            Ok(o) => o,
            Err(crate::tools::process_guard::CommandRunError::Timeout(_)) => {
                anyhow::bail!("cargo test timed out after {} seconds", CARGO_TIMEOUT_SECS)
            }
            Err(e) => anyhow::bail!("Failed to execute cargo test: {}", e),
        };

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr =
            crate::safety::redact::redact_secrets(&String::from_utf8_lossy(&output.stderr))
                .into_owned();

        // Parse test results from output
        let (tests, failures) = parse_test_output(&stdout, &stderr);

        let passed = tests
            .iter()
            .filter(|t| t.status == TestStatus::Passed)
            .count();
        let failed = tests
            .iter()
            .filter(|t| t.status == TestStatus::Failed)
            .count();
        let ignored = tests
            .iter()
            .filter(|t| t.status == TestStatus::Ignored)
            .count();

        let (success, no_tests_ran, message) = test_run_verdict(
            output.success(),
            passed,
            failed,
            &stdout,
            args.get("test_name").and_then(|v| v.as_str()),
        );

        // libtest's own `test result:` lines, summed over every test binary,
        // are authoritative for the counts; the per-test `... ok` lines are
        // the fallback when no summary line was captured.
        let summary = match libtest_totals(&stdout) {
            Some(t) => TestSummary {
                passed: t.passed,
                failed: t.failed,
                ignored: t.ignored,
                total: t.passed + t.failed + t.ignored,
            },
            None => TestSummary {
                passed,
                failed,
                ignored,
                total: tests.len(),
            },
        };

        let stdout_bounded = crate::tools::truncate_chars_head_tail(
            &stdout,
            MAX_CARGO_TEST_STDOUT_CHARS,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_bounded = crate::tools::truncate_chars_head_tail(
            &stderr,
            MAX_CARGO_TEST_STDERR_CHARS,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );
        let stream_capture_truncated = output.any_stream_truncated();
        let truncated =
            stdout_bounded.truncated || stderr_bounded.truncated || stream_capture_truncated;

        let result = CargoTestOutput {
            success,
            no_tests_ran,
            message,
            summary,
            tests,
            failures,
            stdout: stdout_bounded.text,
            stderr: stderr_bounded.text,
            exit_code: output.exit_code(),
            truncated,
            stdout_truncated: stdout_bounded.truncated,
            stderr_truncated: stderr_bounded.truncated,
            stdout_total_chars: stdout_bounded.total_chars,
            stderr_total_chars: stderr_bounded.total_chars,
            stdout_omitted_chars: stdout_bounded.omitted_chars,
            stderr_omitted_chars: stderr_bounded.omitted_chars,
            stream_capture_truncated,
        };

        Ok(serde_json::to_value(result)?)
    }
}

#[async_trait]
impl Tool for CargoCheck {
    fn name(&self) -> &str {
        "cargo_check"
    }

    fn description(&self) -> &str {
        "Run cargo check with structured error parsing. Returns detailed compiler errors with file locations, error codes, and suggestions."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "all_targets": {"type": "boolean", "default": true, "description": "Check all targets including tests"},
                "all_features": {"type": "boolean", "default": true, "description": "Check with all features enabled"},
                "release": {"type": "boolean", "default": false}
            }
        })
    }

    #[instrument(level = "info", skip(self, args), fields(tool_name = self.name()))]
    async fn execute(&self, args: Value) -> Result<Value> {
        ensure_cargo_manifest(self.name())?;
        let mut cmd = tokio::process::Command::new(cargo_program());
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
        cmd.in_workspace_root();
        cmd.arg("check");
        cmd.arg("--message-format=json");

        if args
            .get("all_targets")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
        {
            cmd.arg("--all-targets");
        }

        if args
            .get("all_features")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
        {
            cmd.arg("--all-features");
        }

        if args
            .get("release")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("--release");
        }

        let timeout_duration = Duration::from_secs(CARGO_TIMEOUT_SECS);
        let output = match crate::tools::process_guard::run_command_bounded(
            cmd,
            timeout_duration,
            MAX_CARGO_OUTPUT_SIZE,
        )
        .await
        {
            Ok(o) => o,
            Err(crate::tools::process_guard::CommandRunError::Timeout(_)) => {
                anyhow::bail!("cargo check timed out after {} seconds", CARGO_TIMEOUT_SECS)
            }
            Err(e) => anyhow::bail!("Failed to execute cargo check: {}", e),
        };

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr =
            crate::safety::redact::redact_secrets(&String::from_utf8_lossy(&output.stderr))
                .into_owned();

        // Parse JSON messages from stdout
        let (mut errors, warnings) = parse_cargo_json_messages(&stdout);

        // Enrich errors with fix suggestions from ErrorAnalyzer
        for error in &mut errors {
            if error.suggestion.is_none() {
                error.suggestion = ErrorAnalyzer::suggest_fix(error);
            }
        }

        // Group by file
        let mut by_file: HashMap<String, Vec<CompilerError>> = HashMap::new();
        for error in errors.iter().chain(warnings.iter()) {
            by_file
                .entry(error.file.clone())
                .or_default()
                .push(error.clone());
        }

        let first_error = errors.first().cloned();
        let stderr_bounded = crate::tools::truncate_chars_head_tail(
            &stderr,
            MAX_CARGO_DIAGNOSTIC_CHARS,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );
        let stream_capture_truncated = output.any_stream_truncated();
        let truncated = stderr_bounded.truncated || stream_capture_truncated;

        let result = CargoCheckOutput {
            success: output.success() && errors.is_empty(),
            error_count: errors.len(),
            warning_count: warnings.len(),
            errors,
            warnings,
            by_file,
            first_error,
            output: stderr_bounded.text,
            exit_code: output.exit_code(),
            truncated,
            stdout_truncated: output.stdout_truncated,
            stderr_truncated: stderr_bounded.truncated,
            output_truncated: stderr_bounded.truncated,
            output_total_chars: stderr_bounded.total_chars,
            output_omitted_chars: stderr_bounded.omitted_chars,
            stream_capture_truncated,
        };

        // Add error analysis summary to the output
        let mut result_value = serde_json::to_value(&result)?;
        if !result.errors.is_empty() {
            let category_summary = ErrorAnalyzer::summarize_by_category(&result.errors);
            let most_actionable =
                ErrorAnalyzer::most_actionable(&result.errors).map(|e| e.message.clone());
            result_value["analysis"] = serde_json::json!({
                "most_actionable": most_actionable,
                "by_category": category_summary,
            });
        }

        Ok(result_value)
    }
}

#[async_trait]
impl Tool for CargoClippy {
    fn name(&self) -> &str {
        "cargo_clippy"
    }

    fn description(&self) -> &str {
        "Run cargo clippy with structured lint parsing. Returns categorized lints with severity levels and fix suggestions."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "all_targets": {"type": "boolean", "default": true},
                "fix": {"type": "boolean", "default": false, "description": "Automatically apply safe fixes"},
                "deny_warnings": {"type": "boolean", "default": true}
            }
        })
    }

    #[instrument(level = "info", skip(self, args), fields(tool_name = self.name()))]
    async fn execute(&self, args: Value) -> Result<Value> {
        ensure_cargo_manifest(self.name())?;
        let mut cmd = tokio::process::Command::new(cargo_program());
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
        cmd.in_workspace_root();
        cmd.arg("clippy");
        cmd.arg("--message-format=json");
        cmd.kill_on_drop(true);

        if args
            .get("all_targets")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
        {
            cmd.arg("--all-targets");
        }

        if args.get("fix").and_then(|v| v.as_bool()).unwrap_or(false) {
            cmd.arg("--fix").arg("--allow-staged").arg("--allow-dirty");
        }

        let mut lint_args: Vec<&str> = Vec::new();
        if args
            .get("deny_warnings")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
        {
            lint_args.extend(["-D", "warnings"]);
        }
        lint_args.extend(["-D", "clippy::unwrap_used", "-D", "clippy::expect_used"]);

        cmd.arg("--").args(lint_args);

        let timeout_duration = Duration::from_secs(CARGO_TIMEOUT_SECS);
        let output = match crate::tools::process_guard::run_command_bounded(
            cmd,
            timeout_duration,
            MAX_CARGO_OUTPUT_SIZE,
        )
        .await
        {
            Ok(o) => o,
            Err(crate::tools::process_guard::CommandRunError::Timeout(_)) => {
                anyhow::bail!(
                    "cargo clippy timed out after {} seconds",
                    CARGO_TIMEOUT_SECS
                )
            }
            Err(e) => anyhow::bail!("Failed to execute cargo clippy: {}", e),
        };

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr =
            crate::safety::redact::redact_secrets(&String::from_utf8_lossy(&output.stderr))
                .into_owned();

        // Parse clippy lints from JSON output
        let lints = parse_clippy_json_messages(&stdout);

        // Count by category
        let mut by_category: HashMap<String, usize> = HashMap::new();
        for lint in &lints {
            let category = lint
                .name
                .split("::")
                .next()
                .unwrap_or("unknown")
                .to_string();
            *by_category.entry(category).or_default() += 1;
        }

        let fixable = lints.iter().filter(|l| l.suggestion.is_some()).count();
        let error_count = lints
            .iter()
            .filter(|l| l.severity == LintLevel::Deny || l.severity == LintLevel::Forbid)
            .count();
        let warning_count = lints
            .iter()
            .filter(|l| l.severity == LintLevel::Warn)
            .count();

        let stderr_bounded = crate::tools::truncate_chars_head_tail(
            &stderr,
            MAX_CARGO_DIAGNOSTIC_CHARS,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );
        let stream_capture_truncated = output.any_stream_truncated();
        let truncated = stderr_bounded.truncated || stream_capture_truncated;

        let result = CargoClippyOutput {
            success: output.success() && error_count == 0,
            lints,
            by_category,
            fixable,
            error_count,
            warning_count,
            output: stderr_bounded.text,
            exit_code: output.exit_code(),
            truncated,
            stdout_truncated: output.stdout_truncated,
            stderr_truncated: stderr_bounded.truncated,
            output_truncated: stderr_bounded.truncated,
            output_total_chars: stderr_bounded.total_chars,
            output_omitted_chars: stderr_bounded.omitted_chars,
            stream_capture_truncated,
        };

        Ok(serde_json::to_value(result)?)
    }
}

#[async_trait]
impl Tool for CargoFmt {
    fn name(&self) -> &str {
        "cargo_fmt"
    }

    fn description(&self) -> &str {
        "Run cargo fmt to format code. Use --check to verify formatting without changing."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "check": {"type": "boolean", "default": false, "description": "Check formatting without modifying"},
                "all": {"type": "boolean", "default": true, "description": "Format all targets"}
            }
        })
    }

    #[instrument(level = "info", skip(self, args), fields(tool_name = self.name()))]
    async fn execute(&self, args: Value) -> Result<Value> {
        ensure_cargo_manifest(self.name())?;
        let mut cmd = tokio::process::Command::new(cargo_program());
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
        cmd.in_workspace_root();
        cmd.arg("fmt");
        cmd.kill_on_drop(true);

        if args.get("all").and_then(|v| v.as_bool()).unwrap_or(true) {
            cmd.arg("--all");
        }

        let check_mode = args.get("check").and_then(|v| v.as_bool()).unwrap_or(false);
        if check_mode {
            cmd.arg("--").arg("--check");
        }

        let timeout_duration = Duration::from_secs(CARGO_TIMEOUT_SECS);
        let output = match crate::tools::process_guard::run_command_bounded(
            cmd,
            timeout_duration,
            MAX_CARGO_OUTPUT_SIZE,
        )
        .await
        {
            Ok(o) => o,
            Err(crate::tools::process_guard::CommandRunError::Timeout(_)) => {
                anyhow::bail!("cargo fmt timed out after {} seconds", CARGO_TIMEOUT_SECS)
            }
            Err(e) => anyhow::bail!("Failed to execute cargo fmt: {}", e),
        };

        let stream_capture_truncated = output.any_stream_truncated();
        let diff_bounded = bound_cargo_fmt_output(
            &output.stdout,
            &output.stderr,
            output.stdout_total_bytes,
            output.stderr_total_bytes,
            output.stdout_truncated,
            output.stderr_truncated,
            MAX_CARGO_FMT_DIFF_CHARS,
        );

        Ok(serde_json::json!({
            "success": output.success(),
            "check_mode": check_mode,
            "needs_formatting": check_mode && !output.success(),
            "diff": diff_bounded.text,
            "truncated": diff_bounded.truncated || stream_capture_truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": output.stderr_truncated,
            "diff_total_chars": diff_bounded.total_chars,
            "diff_omitted_chars": diff_bounded.omitted_chars,
            "stream_capture_truncated": stream_capture_truncated,
            "exit_code": output.exit_code()
        }))
    }
}

/// Parse test output into structured results
/// The honest verdict of a `cargo test` run: `(success, no_tests_ran,
/// message)`.
///
/// A clean exit that executed nothing (`cargo test typo_filter` matches no
/// test and still exits 0) proves nothing about the code; reporting it as
/// success let the dispatcher mark a mutation verified. Such a run is
/// `success: false` with `no_tests_ran: true` and a message saying why.
pub(crate) fn test_run_verdict(
    exit_ok: bool,
    passed: usize,
    failed: usize,
    stdout: &str,
    filter: Option<&str>,
) -> (bool, bool, Option<String>) {
    let no_tests_ran = exit_ok && passed + failed == 0 && libtest_summary_executed(stdout) == 0;
    let message = no_tests_ran.then(|| match filter {
        Some(filter) => format!(
            "No tests ran: the filter `{filter}` matched no test (cargo exited 0 with 0 tests \
             executed). This is not a passing verification — check the test name, or run \
             cargo_test without a filter."
        ),
        None => "No tests ran: cargo exited 0 but executed 0 tests. This is not a passing \
                 verification; if the project has no tests, cargo_check provides compile \
                 evidence."
            .to_string(),
    });
    (
        exit_ok && failed == 0 && !no_tests_ran,
        no_tests_ran,
        message,
    )
}

/// Counts summed over EVERY libtest `test result:` line in a `cargo test`
/// run. One `cargo test` prints one such line per test binary (lib, each
/// bin, each integration-test file, doctests); reading only the first one
/// under-reports the run (0.9.1 showed "Tests: 10 passed" for a 10 lib +
/// 5 bin + 41 integration = 56-test run).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LibtestTotals {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    /// How many `test result:` lines (test binaries) were summed.
    pub binaries: usize,
}

impl LibtestTotals {
    /// Tests executed (`passed + failed`; ignored tests do not run).
    pub fn executed(&self) -> usize {
        self.passed + self.failed
    }
}

/// Sum every libtest `test result:` line in `output`. `None` when the output
/// contains no such line (nothing to report — never a guessed zero).
pub fn libtest_totals(output: &str) -> Option<LibtestTotals> {
    let mut totals = LibtestTotals::default();
    for line in output.lines() {
        let Some(rest) = line.trim_start().strip_prefix("test result:") else {
            continue;
        };
        let words: Vec<&str> = rest.split_whitespace().collect();
        let mut counted = false;
        for pair in words.windows(2) {
            let Ok(n) = pair[0].parse::<usize>() else {
                continue;
            };
            match pair[1].trim_end_matches([';', ',', '.']) {
                "passed" => totals.passed += n,
                "failed" => totals.failed += n,
                "ignored" => totals.ignored += n,
                _ => continue,
            }
            counted = true;
        }
        if counted {
            totals.binaries += 1;
        }
    }
    (totals.binaries > 0).then_some(totals)
}

/// Tests EXECUTED according to libtest's `test result:` summary lines
/// (`passed + failed`, summed across every test binary). A backstop for
/// output whose per-test `test x ... ok` lines were not captured, so a run
/// that really executed tests is never reported as having run none.
fn libtest_summary_executed(output: &str) -> usize {
    libtest_totals(output).map_or(0, |t| t.executed())
}

fn parse_test_output(stdout: &str, stderr: &str) -> (Vec<TestResult>, Vec<FailureDetail>) {
    let mut tests = Vec::new();
    let mut failures = Vec::new();
    let mut current_failure: Option<FailureDetail> = None;
    let mut in_failure_block = false;
    let mut failure_output = String::new();

    // Combine stdout and stderr for parsing
    let combined = format!("{}\n{}", stdout, stderr);

    for line in combined.lines() {
        // Parse test results: "test module::test_name ... ok"
        if line.starts_with("test ")
            && (line.contains(" ... ok")
                || line.contains(" ... FAILED")
                || line.contains(" ... ignored"))
        {
            let parts: Vec<&str> = line.split(" ... ").collect();
            if parts.len() >= 2 {
                let name = parts[0]
                    .strip_prefix("test ")
                    .unwrap_or(parts[0])
                    .to_string();
                let status = if parts[1].contains("ok") {
                    TestStatus::Passed
                } else if parts[1].contains("FAILED") {
                    TestStatus::Failed
                } else {
                    TestStatus::Ignored
                };

                tests.push(TestResult {
                    name: name.clone(),
                    status: status.clone(),
                    duration_ms: None,
                    failure_message: None,
                    failure_location: None,
                });

                if status == TestStatus::Failed {
                    current_failure = Some(FailureDetail {
                        test_name: name,
                        message: String::new(),
                        location: None,
                        stdout: None,
                    });
                }
            }
        }

        // Detect failure block start
        if line.contains("---- ") && line.contains(" stdout ----") {
            in_failure_block = true;
            failure_output.clear();
            continue;
        }

        // Collect failure output
        if in_failure_block {
            if line.starts_with("----") {
                in_failure_block = false;
                if let Some(ref mut failure) = current_failure {
                    failure.stdout = Some(failure_output.clone());
                    // Extract panic message
                    if let Some(panic_line) =
                        failure_output.lines().find(|l| l.contains("panicked at"))
                    {
                        failure.message = panic_line.to_string();
                        // Try to extract location
                        if let Some(loc_start) = panic_line.find('\'') {
                            if let Some(loc_end) = panic_line.rfind('\'') {
                                failure.location =
                                    Some(panic_line[loc_start + 1..loc_end].to_string());
                            }
                        }
                    }
                    failures.push(failure.clone());
                    current_failure = None;
                }
            } else {
                failure_output.push_str(line);
                failure_output.push('\n');
            }
        }
    }

    // Handle any remaining failure
    if let Some(mut failure) = current_failure {
        if !failure_output.is_empty() {
            failure.stdout = Some(failure_output);
        }
        failures.push(failure);
    }

    (tests, failures)
}

/// Parse cargo JSON messages into compiler errors and warnings
/// This function is public to allow reuse by the verification module
pub fn parse_cargo_json_messages(output: &str) -> (Vec<CompilerError>, Vec<CompilerError>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }

        // Try to parse as JSON
        if let Ok(json) = serde_json::from_str::<Value>(line) {
            // Look for compiler messages
            if json.get("reason").and_then(|r| r.as_str()) == Some("compiler-message") {
                if let Some(message) = json.get("message") {
                    if let Some(error) = parse_compiler_message(message) {
                        match error.severity {
                            Severity::Error => errors.push(error),
                            Severity::Warning => warnings.push(error),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    (errors, warnings)
}

/// Parse a single compiler message into a CompilerError
fn parse_compiler_message(message: &Value) -> Option<CompilerError> {
    let level = message.get("level")?.as_str()?;
    let msg = message.get("message")?.as_str()?;

    let severity = match level {
        "error" => Severity::Error,
        "warning" => Severity::Warning,
        "note" => Severity::Note,
        "help" => Severity::Help,
        _ => return None,
    };

    // Get code if present
    let code = message
        .get("code")
        .and_then(|c| c.get("code"))
        .and_then(|c| c.as_str())
        .map(|s| s.to_string());

    // Get primary span
    let spans = message.get("spans")?.as_array()?;
    let primary_span = spans.iter().find(|s| {
        s.get("is_primary")
            .and_then(|p| p.as_bool())
            .unwrap_or(false)
    });

    let (file, line, column, snippet) = if let Some(span) = primary_span {
        let file = span
            .get("file_name")
            .and_then(|f| f.as_str())
            .unwrap_or("")
            .to_string();
        let line = span.get("line_start").and_then(|l| l.as_u64()).unwrap_or(0) as u32;
        let column = span
            .get("column_start")
            .and_then(|c| c.as_u64())
            .unwrap_or(0) as u32;
        let snippet = span
            .get("text")
            .and_then(|t| t.as_array())
            .and_then(|arr| arr.first())
            .and_then(|t| t.get("text"))
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        (file, line, column, snippet)
    } else {
        (String::new(), 0, 0, String::new())
    };

    // Get suggestion if available
    let suggestion = message
        .get("children")
        .and_then(|c| c.as_array())
        .and_then(|children| {
            children.iter().find_map(|child| {
                if child.get("level").and_then(|l| l.as_str()) == Some("help") {
                    child
                        .get("message")
                        .and_then(|m| m.as_str())
                        .map(|s| s.to_string())
                } else {
                    None
                }
            })
        });

    Some(CompilerError {
        code,
        message: msg.to_string(),
        file,
        line,
        column,
        snippet,
        suggestion,
        severity,
    })
}

/// Parse clippy JSON messages into lints
fn parse_clippy_json_messages(output: &str) -> Vec<ClippyLint> {
    let mut lints = Vec::new();

    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }

        if let Ok(json) = serde_json::from_str::<Value>(line) {
            if json.get("reason").and_then(|r| r.as_str()) == Some("compiler-message") {
                if let Some(message) = json.get("message") {
                    if let Some(lint) = parse_clippy_lint(message) {
                        lints.push(lint);
                    }
                }
            }
        }
    }

    lints
}

/// Parse a clippy message into a ClippyLint
fn parse_clippy_lint(message: &Value) -> Option<ClippyLint> {
    let level = message.get("level")?.as_str()?;
    let msg = message.get("message")?.as_str()?;

    // Get lint name from code
    let lint_name = message
        .get("code")
        .and_then(|c| c.get("code"))
        .and_then(|c| c.as_str())
        .unwrap_or("unknown")
        .to_string();

    // Skip non-clippy messages
    if !lint_name.starts_with("clippy::") && level != "error" && level != "warning" {
        return None;
    }

    let severity = match level {
        "deny" | "error" => LintLevel::Deny,
        "forbid" => LintLevel::Forbid,
        "warn" | "warning" => LintLevel::Warn,
        _ => LintLevel::Allow,
    };

    // Get location
    let spans = message.get("spans")?.as_array()?;
    let primary_span = spans.iter().find(|s| {
        s.get("is_primary")
            .and_then(|p| p.as_bool())
            .unwrap_or(false)
    });

    let (file, line) = if let Some(span) = primary_span {
        let file = span
            .get("file_name")
            .and_then(|f| f.as_str())
            .unwrap_or("")
            .to_string();
        let line = span.get("line_start").and_then(|l| l.as_u64()).unwrap_or(0) as u32;
        (file, line)
    } else {
        (String::new(), 0)
    };

    // Get suggestion
    let suggestion = message
        .get("children")
        .and_then(|c| c.as_array())
        .and_then(|children| {
            children.iter().find_map(|child| {
                if child.get("level").and_then(|l| l.as_str()) == Some("help") {
                    child
                        .get("message")
                        .and_then(|m| m.as_str())
                        .map(|s| s.to_string())
                } else {
                    None
                }
            })
        });

    Some(ClippyLint {
        name: lint_name,
        message: msg.to_string(),
        file,
        line,
        severity,
        suggestion,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/tools/cargo/cargo_test.rs"]
mod tests;
