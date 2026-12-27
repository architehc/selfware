//! Evolution Daemon — `selfware evolve`
//!
//! The main evolutionary loop that ties everything together:
//! Mutate → Compile-gate → Sandbox → Fitness → Select/Rollback
//!
//! This module is PROTECTED from self-modification.

use super::ast_tools;
use super::fitness::{self, SabConfig, SabResult};
use super::policy::{
    BreadthFirstPolicy, EarlyStopPlateauPolicy, FixedPopulationPolicy, LegalAction,
    ParetoAdaptivePolicy, PolicyDecision, PrefixObservation, PrefixView, RefineTop1Policy,
    SearchPolicy,
};
use super::telemetry;
use super::tournament::Hypothesis;
use super::tree_log::{
    compute_sha256, tail_lines, ActionType, AttemptNode, AttemptStatus, AttemptTree, FailureClass,
    TreeLogError,
};
use super::{is_protected, EvolutionConfig, FitnessMetrics, GenerationRating, LlmConfig};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::process::Command;
use std::time::Instant;

/// The hall of fame — tracks every successful mutation across generations
#[derive(Debug, Clone)]
pub struct GenerationWinner {
    pub generation: usize,
    pub description: String,
    pub composite_score: f64,
    pub sab_delta: f64,
    /// `None` when either side did not report token usage. It was `f64`, and
    /// two unmeasured runs produced a confident `0.0` delta.
    pub token_delta: Option<f64>,
    pub patch: String,
    pub git_tag: Option<String>,
    pub run_id: Option<String>,
    pub binary_sha256: Option<String>,
    pub report_path: Option<PathBuf>,
}

/// Summary of the evolution run
#[derive(Debug, Clone)]
pub struct EvolutionResult {
    pub generations_run: usize,
    pub improvements: Vec<GenerationWinner>,
    pub final_sab_score: f64,
    pub initial_sab_score: f64,
    pub total_duration: std::time::Duration,
    /// Why the run stopped early due to an unrecoverable failure (killswitch, baseline failure, I/O error).
    ///
    /// A run abandoned because its baseline could not be measured used to be
    /// indistinguishable from one that ran fully and found no improvement:
    /// both returned zero improvements. They mean opposite things.
    pub aborted: Option<String>,
    /// Terminal outcome string ("completed", "policy_stopped", "aborted", "killed")
    pub outcome: String,
    /// If stopped by search policy convergence, the typed reason for stopping.
    pub stop_reason: Option<String>,
    /// True iff real SAB scenarios ran (`SELFWARE_EVOLVE_SAB` with a measured `SabResult`),
    /// false when `initial_sab_score` / `final_sab_score` represent `compile+test pass %`.
    pub sab_evaluated: bool,
    /// True iff baseline fitness measurement succeeded and `initial_sab_score` /
    /// `final_sab_score` hold measured scores rather than `0.0` placeholders.
    pub sab_scores_measured: bool,
}

const DEFAULT_TOKEN_BUDGET: u64 = 500_000;
const DEFAULT_TIMEOUT_SECS: f64 = 3600.0;
const EVOLVE_FEATURES: &[&str] = &["self-improvement"];

/// Error returned by cancellable daemon subprocess executions.
#[derive(Debug)]
pub(crate) enum SubprocessError {
    ShutdownRequested,
    Timeout,
    Io(std::io::Error),
}

impl std::fmt::Display for SubprocessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShutdownRequested => write!(f, "subprocess cancelled: shutdown requested"),
            Self::Timeout => write!(f, "subprocess timed out"),
            Self::Io(e) => write!(f, "subprocess I/O error: {e}"),
        }
    }
}

/// Run a command asynchronously with process group isolation and cancellation polling.
/// If shutdown is requested while the command runs, terminates the entire process group with SIGKILL.
pub(crate) async fn run_cancellable_subprocess(
    cmd: tokio::process::Command,
    timeout: std::time::Duration,
) -> Result<std::process::Output, SubprocessError> {
    run_cancellable_subprocess_with_stdin(cmd, None, timeout).await
}

/// Run a command asynchronously with optional `stdin` bytes piped concurrently,
/// process group isolation, and cancellation polling.
pub(crate) async fn run_cancellable_subprocess_with_stdin(
    mut cmd: tokio::process::Command,
    stdin_bytes: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<std::process::Output, SubprocessError> {
    if crate::is_shutdown_requested() {
        return Err(SubprocessError::ShutdownRequested);
    }

    cmd.kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);

    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    } else {
        cmd.stdin(std::process::Stdio::null());
    }

    let mut child = cmd.spawn().map_err(SubprocessError::Io)?;
    let mut pg_guard =
        match crate::tools::process_guard::ProcessGroupGuard::try_from_tokio_child(&mut child) {
            Ok(guard) => guard,
            Err(err) => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                return Err(SubprocessError::Io(err));
            }
        };
    let child_stdin = child.stdin.take();

    let wait_fut = tokio::time::timeout(timeout, async move {
        let feed = async move {
            if let (Some(mut pipe), Some(bytes)) = (child_stdin, stdin_bytes) {
                use tokio::io::AsyncWriteExt;
                let _ = pipe.write_all(bytes).await;
                let _ = pipe.shutdown().await;
            }
        };
        let (_, out) = tokio::join!(
            feed,
            crate::tools::process_guard::wait_with_output_without_reaping(&mut child)
        );
        out
    });
    tokio::pin!(wait_fut);

    let wait_res = loop {
        if crate::is_shutdown_requested() {
            pg_guard.kill();
            return Err(SubprocessError::ShutdownRequested);
        }

        tokio::select! {
            res = &mut wait_fut => break res,
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
    };

    match wait_res {
        Ok(Ok(output)) => {
            pg_guard
                .disarm_if_no_lingering_job_processes(std::time::Duration::from_millis(150))
                .map_err(SubprocessError::Io)?;
            Ok(output)
        }
        Ok(Err(error)) => {
            pg_guard.kill();
            Err(SubprocessError::Io(error))
        }
        Err(_) => {
            pg_guard.kill();
            Err(SubprocessError::Timeout)
        }
    }
}

#[derive(Debug)]
pub(crate) enum RustfmtTargetsError {
    ShutdownRequested,
    Failed(String),
}

/// Format ONLY the specified target `.rs` files in `worktree` by piping each
/// file's bytes via `stdin` into `rustfmt --edition <edition> --config-path <dir> --emit stdout`.
///
/// Reading from `stdin` prevents `rustfmt` from recursively resolving and rewriting
/// out-of-line `mod child;` or `#[path = "..."] mod tests;` files on disk outside
/// `hyp_edited_paths`. Writes formatted `stdout` back ONLY to the target file when
/// its bytes actually differ.
fn read_contained_nonsymlink_regular_file(
    base: &Path,
    rel_target: &Path,
) -> Result<Vec<u8>, String> {
    let full_path = contained_nonsymlink_path(base, rel_target).ok_or_else(|| {
        format!(
            "rustfmt target '{}' escaped worktree or traversed symlink",
            rel_target.display()
        )
    })?;
    let parent = full_path.parent().ok_or_else(|| {
        format!(
            "rustfmt target '{}' has no parent directory",
            rel_target.display()
        )
    })?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).map_err(|e| {
        format!(
            "rustfmt target '{}' parent directory traverses symlink: {e}",
            rel_target.display()
        )
    })?;
    let canon_base = std::fs::canonicalize(base)
        .map_err(|e| format!("failed to canonicalize worktree '{}': {e}", base.display()))?;
    let canon_parent = std::fs::canonicalize(parent).map_err(|e| {
        format!(
            "failed to canonicalize target parent '{}': {e}",
            parent.display()
        )
    })?;
    if !canon_parent.starts_with(&canon_base) {
        return Err(format!(
            "rustfmt target '{}' parent escaped canonical worktree",
            rel_target.display()
        ));
    }

    use std::io::Read;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = opts.open(&full_path).map_err(|e| {
        format!(
            "failed to open rustfmt target '{}': {e}",
            rel_target.display()
        )
    })?;
    let meta = file.metadata().map_err(|e| {
        format!(
            "failed to stat opened rustfmt target '{}': {e}",
            rel_target.display()
        )
    })?;
    if !meta.is_file() {
        return Err(format!(
            "rustfmt target '{}' is not a regular file",
            rel_target.display()
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| {
        format!(
            "failed to read rustfmt target '{}': {e}",
            rel_target.display()
        )
    })?;
    Ok(bytes)
}

fn write_contained_nonsymlink_regular_file(
    base: &Path,
    rel_target: &Path,
    bytes: &[u8],
) -> Result<(), String> {
    use std::io::Write;

    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(base).map_err(|e| {
        format!(
            "worktree '{}' traverses symlink or non-directory ancestor: {e}",
            base.display()
        )
    })?;
    let verified_path = contained_nonsymlink_path(base, rel_target).ok_or_else(|| {
        format!(
            "rustfmt target '{}' escaped worktree or traversed symlink before writeback",
            rel_target.display()
        )
    })?;
    let parent = verified_path.parent().ok_or_else(|| {
        format!(
            "rustfmt target '{}' has no parent directory",
            rel_target.display()
        )
    })?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).map_err(|e| {
        format!(
            "rustfmt target '{}' parent traverses symlink: {e}",
            rel_target.display()
        )
    })?;
    let canon_base = std::fs::canonicalize(base)
        .map_err(|e| format!("failed to canonicalize worktree '{}': {e}", base.display()))?;
    let canon_parent = std::fs::canonicalize(parent).map_err(|e| {
        format!(
            "failed to canonicalize parent '{}' before writeback: {e}",
            parent.display()
        )
    })?;
    if !canon_parent.starts_with(&canon_base) {
        return Err(format!(
            "rustfmt target '{}' parent escaped canonical worktree",
            rel_target.display()
        ));
    }

    let existing_perms = match std::fs::symlink_metadata(&verified_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!(
                    "rustfmt target '{}' is a symlink or non-regular file",
                    rel_target.display()
                ));
            }
            Some(meta.permissions())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(format!(
                "failed to inspect rustfmt target '{}': {e}",
                rel_target.display()
            ));
        }
    };

    let temp_name = format!(".rustfmt-writeback-{}.tmp", uuid::Uuid::new_v4().simple());
    let temp_path = parent.join(temp_name);
    let stage_res = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_CLOEXEC);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let mut tmp_file = opts.open(&temp_path)?;
        tmp_file.write_all(bytes)?;
        tmp_file.flush()?;
        if let Some(perms) = existing_perms {
            tmp_file.set_permissions(perms)?;
        }
        tmp_file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = stage_res {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!(
            "failed to stage formatted target '{}': {e}",
            rel_target.display()
        ));
    }

    if contained_nonsymlink_path(base, rel_target).as_deref() != Some(verified_path.as_path()) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!(
            "rustfmt target '{}' changed to symlink during writeback",
            rel_target.display()
        ));
    }
    crate::session::checkpoint::replace_atomically(&temp_path, &verified_path).map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        format!(
            "failed to atomically replace formatted target '{}': {e}",
            rel_target.display()
        )
    })
}

pub(crate) async fn format_rustfmt_targets_via_stdin(
    worktree: &Path,
    rustfmt_targets: &[PathBuf],
    edition: &str,
    timeout: std::time::Duration,
) -> Result<usize, RustfmtTargetsError> {
    let mut rewritten = 0usize;
    for rel_target in rustfmt_targets {
        let Some(full_path) = contained_nonsymlink_path(worktree, rel_target) else {
            return Err(RustfmtTargetsError::Failed(format!(
                "rustfmt target '{}' escaped worktree or traversed symlink",
                rel_target.display()
            )));
        };
        let original_bytes = read_contained_nonsymlink_regular_file(worktree, rel_target)
            .map_err(RustfmtTargetsError::Failed)?;
        let mut config_dir: Option<PathBuf> = None;
        let mut cursor = full_path.parent();
        while let Some(dir) = cursor {
            if !dir.starts_with(worktree) {
                break;
            }
            if dir.join("rustfmt.toml").is_file() || dir.join(".rustfmt.toml").is_file() {
                config_dir = Some(dir.to_path_buf());
                break;
            }
            if dir == worktree {
                break;
            }
            cursor = dir.parent();
        }
        let mut fmt_cmd = evolution_rustfmt_command();
        fmt_cmd.arg("--edition").arg(edition);
        if let Some(ref cfg_dir) = config_dir {
            fmt_cmd.arg("--config-path").arg(cfg_dir);
        }
        fmt_cmd.args(["--emit", "stdout"]).current_dir(worktree);
        let output =
            match run_cancellable_subprocess_with_stdin(fmt_cmd, Some(&original_bytes), timeout)
                .await
            {
                Ok(out) => out,
                Err(SubprocessError::ShutdownRequested) => {
                    return Err(RustfmtTargetsError::ShutdownRequested);
                }
                Err(err) => {
                    return Err(RustfmtTargetsError::Failed(format!("rustfmt error: {err}")));
                }
            };
        if !output.status.success() {
            let stderr_tail = redacted_tail_lines(&String::from_utf8_lossy(&output.stderr), 50);
            return Err(RustfmtTargetsError::Failed(stderr_tail));
        }
        if output.stdout != original_bytes {
            write_contained_nonsymlink_regular_file(worktree, rel_target, &output.stdout)
                .map_err(RustfmtTargetsError::Failed)?;
            rewritten += 1;
        }
    }
    Ok(rewritten)
}

fn rating_from_score(score: f64) -> GenerationRating {
    match score as u32 {
        85..=100 => GenerationRating::Bloom,
        60..=84 => GenerationRating::Grow,
        30..=59 => GenerationRating::Wilt,
        _ => GenerationRating::Frost,
    }
}

/// A bare `cargo` command with a SANITIZED environment (see
/// `safety::process_env`): evolution executes project-controlled code
/// (`cargo check`/`test`/`build` on a candidate worktree), and an unsanitized
/// child would inherit every credential on the box. Callers add their args
/// and any task-specific env (e.g. the isolated `CARGO_TARGET_DIR`) AFTER —
/// those additions survive the clear.
fn evolution_cargo_command() -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(crate::tools::cargo::cargo_program());
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
    cmd
}

fn evolution_rustfmt_command() -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("rustfmt");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
    cmd
}

fn detect_worktree_rust_edition(worktree: &Path) -> &'static str {
    let Ok(cargo_toml) = std::fs::read_to_string(worktree.join("Cargo.toml")) else {
        return "2021";
    };
    for line in cargo_toml.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        if lhs.trim() == "edition" {
            return match rhs.trim().trim_matches('"').trim_matches('\'') {
                "2024" => "2024",
                "2018" => "2018",
                "2015" => "2015",
                _ => "2021",
            };
        }
    }
    "2021"
}

/// A bare `git` command with a SANITIZED environment (see
/// `safety::process_env`): every git spawn in evolution — including the
/// patch-application chain (`apply_unified_diff`, `capture_tested_diff`,
/// `capture_worktree_tree_id`) — applies project/model-controlled content or
/// touches a candidate worktree, so an unsanitized child would inherit every
/// credential on the box. Callers keep appending their args and any
/// task-specific env AFTER the sanitize.
fn evolution_git_command(dir: &Path) -> std::process::Command {
    // Hardened spawn (safety::git_exec): sanitized environment plus
    // command-line config that keeps the worktree's own git config from
    // running programs (fsmonitor, filters, textconv, hooks).
    crate::safety::git_exec::git_command(dir, crate::safety::git_exec::GitScope::Internal)
}

fn first_usize(s: &str) -> usize {
    s.split_whitespace()
        .filter_map(|w| w.parse().ok())
        .next()
        .unwrap_or(0)
}

/// Parse the combined cargo test output and return `(passed, total)`.
///
/// Sums every `test result:` line so multi-crate / multi-target runs are
/// handled correctly. Ignored tests are excluded from the total because they
/// are not run.
pub fn parse_test_summary(output: &str) -> (usize, usize) {
    let mut passed = 0usize;
    let mut failed = 0usize;
    for line in output.lines() {
        if line.contains("test result:") {
            for part in line.split(';') {
                let part = part.trim();
                if part.contains("passed") {
                    passed += first_usize(part);
                } else if part.contains("failed") {
                    failed += first_usize(part);
                }
            }
        }
    }
    (passed, passed + failed)
}

fn redacted_stderr_trimmed(stderr: &[u8]) -> String {
    crate::safety::redact::redact_secrets(String::from_utf8_lossy(stderr).trim()).into_owned()
}

fn redacted_tail_lines(text: &str, max_lines: usize) -> String {
    crate::safety::redact::redact_secrets(&tail_lines(text, max_lines)).into_owned()
}

fn every_test_result_line_has_numeric_passed_and_failed(output: &str) -> bool {
    output.lines().all(|line| {
        let Some(rest) = line.trim_start().strip_prefix("test result:") else {
            return true;
        };
        let words: Vec<&str> = rest.split_whitespace().collect();
        let mut has_passed = false;
        let mut has_failed = false;
        for (idx, raw) in words.iter().enumerate() {
            match raw.trim_end_matches([';', ',', '.']) {
                "passed" => {
                    if idx == 0 || words[idx - 1].parse::<usize>().is_err() {
                        return false;
                    }
                    has_passed = true;
                }
                "failed" => {
                    if idx == 0 || words[idx - 1].parse::<usize>().is_err() {
                        return false;
                    }
                    has_failed = true;
                }
                "ignored" if idx == 0 || words[idx - 1].parse::<usize>().is_err() => {
                    return false;
                }
                _ => {}
            }
        }
        has_passed && has_failed
    })
}

/// Require a zero exit status, at least one parsed libtest `test result:`
/// summary line, every `test result:` line contributing a numeric summary,
/// and zero failing tests (`failed == 0`).
pub(crate) fn verified_passing_test_summary(
    output: &std::process::Output,
) -> Result<(usize, usize), String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    if !output.status.success() {
        let tail = redacted_tail_lines(&combined, 50);
        return Err(format!("cargo test exited {}:\n{tail}", output.status));
    }
    let summary_line_count = combined
        .lines()
        .filter(|line| line.trim_start().starts_with("test result:"))
        .count();
    if summary_line_count == 0 {
        return Err("cargo test exited 0 without a `test result:` summary line".to_string());
    }
    let Some(totals) = crate::tools::cargo::libtest_totals(&combined) else {
        return Err(
            "cargo test output contained a malformed non-numeric `test result:` summary line"
                .to_string(),
        );
    };
    if totals.binaries < summary_line_count
        || !every_test_result_line_has_numeric_passed_and_failed(&combined)
    {
        return Err(
            "cargo test output contained a malformed non-numeric `test result:` summary line"
                .to_string(),
        );
    }
    if totals.failed > 0 {
        return Err(format!(
            "cargo test summary reported failing tests (passed={}, failed={}, ignored={})",
            totals.passed, totals.failed, totals.ignored
        ));
    }
    Ok((totals.passed, totals.passed + totals.failed))
}

#[derive(Debug, Clone)]
pub(crate) struct CandidateTestFailureClassification {
    pub status: AttemptStatus,
    pub failure_class: FailureClass,
    pub failure_reason: String,
    pub is_infrastructure_failure: bool,
    pub log_message: String,
}

pub(crate) fn classify_failed_candidate_test_output(
    test_output: &std::process::Output,
    hypothesis_id: &str,
) -> CandidateTestFailureClassification {
    let stdout = String::from_utf8_lossy(&test_output.stdout);
    let stderr = String::from_utf8_lossy(&test_output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    let summary_line_count = combined
        .lines()
        .filter(|line| line.trim_start().starts_with("test result:"))
        .count();
    let libtest = crate::tools::cargo::libtest_totals(&combined);
    let has_test_summary = libtest.is_some();
    let cand_failed = libtest.map_or(0, |t| t.failed);
    let verify_err = verified_passing_test_summary(test_output).err();
    let has_malformed_test_summary = summary_line_count > 0
        && libtest.is_none_or(|t| {
            t.binaries < summary_line_count
                || !every_test_result_line_has_numeric_passed_and_failed(&combined)
        });

    let summary = libtest
        .map(|t| {
            format!(
                "{} passed; {} failed; {} ignored across {} test binaries",
                t.passed, t.failed, t.ignored, t.binaries
            )
        })
        .unwrap_or_else(|| "unknown".to_string());
    let names = failing_test_names(&combined);
    let failing = if names.is_empty() {
        String::new()
    } else {
        format!("; failing: {}", names.join(", "))
    };

    if has_malformed_test_summary {
        let detail = verify_err.unwrap_or_else(|| "malformed `test result:` summary".to_string());
        CandidateTestFailureClassification {
            status: AttemptStatus::TestFailed,
            failure_class: FailureClass::RepairableTestFailure,
            failure_reason: format!(
                "Tests failed: malformed `test result:` summary ({summary}){failing}"
            ),
            is_infrastructure_failure: false,
            log_message: format!(
                "Tests failed (malformed `test result:` summary: {detail}; {summary}{failing}) — {hypothesis_id}"
            ),
        }
    } else if has_test_summary && (!test_output.status.success() || cand_failed > 0) {
        CandidateTestFailureClassification {
            status: AttemptStatus::TestFailed,
            failure_class: FailureClass::RepairableTestFailure,
            failure_reason: format!("Tests failed: {summary}{failing}"),
            is_infrastructure_failure: false,
            log_message: format!("Tests failed: {summary}{failing} — {hypothesis_id}"),
        }
    } else if has_test_summary && libtest.is_some_and(|t| t.passed + t.failed == 0) {
        CandidateTestFailureClassification {
            status: AttemptStatus::TestFailed,
            failure_class: FailureClass::RepairableTestFailure,
            failure_reason: format!("Tests failed: empty test suite ({summary})"),
            is_infrastructure_failure: false,
            log_message: format!("Tests failed: empty test suite ({summary}) — {hypothesis_id}"),
        }
    } else {
        CandidateTestFailureClassification {
            status: AttemptStatus::InternalError,
            failure_class: FailureClass::EnvironmentError,
            failure_reason: "Tests failed without summary (harness/environment failure)"
                .to_string(),
            is_infrastructure_failure: true,
            log_message: format!(
                "Tests failed without summary (harness/environment failure): {hypothesis_id}"
            ),
        }
    }
}

fn features_arg(features: &[&str]) -> String {
    features.join(",")
}

/// RAII guard that removes a shadow worktree when the evaluation iteration
/// ends — on success, on early `continue`, AND on panic unwind.
struct WorktreeGuard<'a> {
    repo_root: &'a Path,
    path: PathBuf,
}

impl<'a> WorktreeGuard<'a> {
    fn new(repo_root: &'a Path, path: PathBuf) -> Self {
        Self { repo_root, path }
    }
}

impl Drop for WorktreeGuard<'_> {
    fn drop(&mut self) {
        let _ = ast_tools::cleanup_worktree(self.repo_root, &self.path);
    }
}

/// Measure baseline fitness from real compile / test / fmt / clippy / build
/// metrics. This replaces the previous synthetic baseline score of 50.
async fn measure_compile_test_baseline(
    dir: &Path,
    features: &[&str],
    timeout_secs: f64,
) -> Result<FitnessMetrics, String> {
    let start = Instant::now();
    let feat = features_arg(features);

    let mut check_cmd = evolution_cargo_command();
    check_cmd.arg("check").arg("--all-targets").current_dir(dir);
    if !features.is_empty() {
        check_cmd.arg("--features").arg(&feat);
    }
    let check =
        match run_cancellable_subprocess(check_cmd, std::time::Duration::from_secs(300)).await {
            Ok(o) => o,
            Err(SubprocessError::ShutdownRequested) => return Err("shutdown requested".to_string()),
            Err(SubprocessError::Timeout) => return Err("cargo check timed out (300s)".to_string()),
            Err(SubprocessError::Io(e)) => return Err(format!("cargo check failed to run: {e}")),
        };
    if !check.status.success() {
        return Err(format!(
            "cargo check failed:\n{}",
            crate::safety::redact::redact_secrets(&String::from_utf8_lossy(&check.stderr))
        ));
    }

    // Time the TEST PHASE ONLY, because that is what the candidate arm times.
    let test_start = Instant::now();
    let mut test_cmd = evolution_cargo_command();
    test_cmd.arg("test").arg("--lib").current_dir(dir);
    if !features.is_empty() {
        test_cmd.arg("--features").arg(&feat);
    }
    let test = match run_cancellable_subprocess(
        test_cmd,
        std::time::Duration::from_secs(timeout_secs as u64),
    )
    .await
    {
        Ok(o) => o,
        Err(SubprocessError::ShutdownRequested) => return Err("shutdown requested".to_string()),
        Err(SubprocessError::Timeout) => {
            return Err(format!("cargo test timed out ({timeout_secs}s)"));
        }
        Err(SubprocessError::Io(e)) => return Err(format!("cargo test failed to run: {e}")),
    };
    let test_duration = test_start.elapsed();
    let (tests_passed, tests_total) = verified_passing_test_summary(&test)?;
    let Some(sab_score) = compile_test_sab_score(tests_passed, tests_total) else {
        return Err(
            "incomplete compile/test suite: cargo test executed 0 tests (0 passed; 0 failed); \
             a suite with 0 tests cannot establish a baseline"
                .to_string(),
        );
    };

    let mut fmt_cmd = evolution_cargo_command();
    fmt_cmd.args(["fmt", "--", "--check"]).current_dir(dir);
    let fmt_ok =
        match run_cancellable_subprocess(fmt_cmd, std::time::Duration::from_secs(120)).await {
            Ok(o) => o.status.success(),
            Err(SubprocessError::ShutdownRequested) => return Err("shutdown requested".to_string()),
            Err(SubprocessError::Timeout) => return Err("cargo fmt timed out (120s)".to_string()),
            Err(SubprocessError::Io(e)) => return Err(format!("cargo fmt failed to run: {e}")),
        };

    let mut clippy_cmd = evolution_cargo_command();
    clippy_cmd
        .arg("clippy")
        .arg("--all-targets")
        .current_dir(dir);
    if !features.is_empty() {
        clippy_cmd.arg("--features").arg(&feat);
    }
    clippy_cmd.args(["--", "-D", "warnings"]);
    let clippy_ok =
        match run_cancellable_subprocess(clippy_cmd, std::time::Duration::from_secs(300)).await {
            Ok(o) => o.status.success(),
            Err(SubprocessError::ShutdownRequested) => return Err("shutdown requested".to_string()),
            Err(SubprocessError::Timeout) => {
                return Err("cargo clippy timed out (300s)".to_string())
            }
            Err(SubprocessError::Io(e)) => return Err(format!("cargo clippy failed to run: {e}")),
        };

    let mut build_cmd = evolution_cargo_command();
    build_cmd.args(["build", "--release"]).current_dir(dir);
    if !features.is_empty() {
        build_cmd.arg("--features").arg(&feat);
    }
    let build =
        match run_cancellable_subprocess(build_cmd, std::time::Duration::from_secs(600)).await {
            Ok(o) => o,
            Err(SubprocessError::ShutdownRequested) => return Err("shutdown requested".to_string()),
            Err(SubprocessError::Timeout) => {
                return Err("cargo build --release timed out (600s)".to_string());
            }
            Err(SubprocessError::Io(e)) => {
                return Err(format!("cargo build --release failed to run: {e}"));
            }
        };
    if !build.status.success() {
        return Err(format!(
            "cargo build --release failed:\n{}",
            crate::safety::redact::redact_secrets(&String::from_utf8_lossy(&build.stderr))
        ));
    }
    let binary_size_mb = measure_release_binary_size_mb(dir)?;

    if !fmt_ok {
        tracing::warn!(
            dir = %dir.display(),
            "baseline cargo fmt --check reported pre-existing formatting drift"
        );
    }
    if !clippy_ok {
        tracing::warn!(
            dir = %dir.display(),
            "baseline cargo clippy reported pre-existing lint warnings"
        );
    }

    Ok(FitnessMetrics {
        sab_score,
        // Compile/test mode runs no agent, so no tokens are spent OR observed.
        // Recording 0 scored this as perfect token efficiency.
        tokens_used: None,
        token_budget: DEFAULT_TOKEN_BUDGET,
        // Same boundary as the candidate arm: the test phase.
        wall_clock_secs: test_duration.as_secs_f64(),
        timeout_secs,
        full_evaluation_secs: Some(start.elapsed().as_secs_f64()),
        test_pass_pct: sab_score,
        binary_size_mb,
        max_binary_size_mb: 0.0,
        tests_passed,
        tests_total,
        visual_score: 0.0,
        compile_verified: Some(true),
        test_verified: Some(tests_total > 0 && tests_passed == tests_total),
        clippy_verified: Some(clippy_ok),
        rustfmt_verified: None,
    })
}

/// Build FitnessMetrics for a candidate that has already passed compile, test,
/// fmt and clippy. Runs a release build to capture real binary size.
async fn build_candidate_metrics(
    worktree: &Path,
    test_output: &std::process::Output,
    test_duration: std::time::Duration,
    features: &[&str],
    config: &EvolutionConfig,
) -> Result<FitnessMetrics, SubprocessError> {
    if crate::is_shutdown_requested() {
        return Err(SubprocessError::ShutdownRequested);
    }
    let (tests_passed, tests_total) = verified_passing_test_summary(test_output)
        .map_err(|reason| SubprocessError::Io(std::io::Error::other(reason)))?;
    let Some(sab_score) = compile_test_sab_score(tests_passed, tests_total) else {
        return Err(SubprocessError::Io(std::io::Error::other(
            "incomplete compile/test suite: cargo test executed 0 tests (0 passed; 0 failed)",
        )));
    };

    let feat = features_arg(features);
    let mut build_cmd = evolution_cargo_command();
    build_cmd.args(["build", "--release"]).current_dir(worktree);
    if !features.is_empty() {
        build_cmd.arg("--features").arg(&feat);
    }
    let build = run_cancellable_subprocess(build_cmd, std::time::Duration::from_secs(600)).await?;
    if !build.status.success() {
        let err_tail = redacted_tail_lines(&String::from_utf8_lossy(&build.stderr), 50);
        return Err(SubprocessError::Io(std::io::Error::other(format!(
            "cargo build --release exited {}: {}",
            build.status, err_tail
        ))));
    }
    let binary_size_mb = measure_release_binary_size_mb(worktree)
        .map_err(|reason| SubprocessError::Io(std::io::Error::other(reason)))?;

    Ok(FitnessMetrics {
        sab_score,
        tokens_used: None,
        token_budget: DEFAULT_TOKEN_BUDGET,
        wall_clock_secs: test_duration.as_secs_f64(),
        timeout_secs: DEFAULT_TIMEOUT_SECS,
        // The candidate arm does not time its own build phase separately.
        full_evaluation_secs: None,
        test_pass_pct: sab_score,
        binary_size_mb,
        max_binary_size_mb: config.safety.max_binary_size_mb,
        tests_passed,
        tests_total,
        visual_score: 0.0,
        compile_verified: None,
        test_verified: Some(tests_total > 0 && tests_passed == tests_total),
        clippy_verified: None,
        rustfmt_verified: None,
    })
}

/// Measure the primary release binary size in MiB after `cargo build --release`.
///
/// Fails closed if the crate declares (or defaults to) any binary target whose
/// release executable is missing, a symlink, or 0 bytes. For pure library-only
/// external crates (parsed `Cargo.toml` with zero `[[bin]]` targets, package name
/// != `"selfware"`, and neither `src/main.rs` nor `src/bin`), no executable
/// artifact exists; returns `Ok(0.0)` (`has_measured_binary_size() == false`),
/// which composite scoring excludes and binary-gated promotion rejects.
fn measure_release_binary_size_mb(dir: &Path) -> Result<f64, String> {
    let expected_bin = detect_expected_release_binary_name(dir)?;
    let Some(bin_name) = expected_bin else {
        return Ok(0.0);
    };
    let exe_name = format!("{bin_name}{}", std::env::consts::EXE_SUFFIX);
    let binary_path = dir.join("target").join("release").join(exe_name);
    let binary_meta = std::fs::symlink_metadata(&binary_path).map_err(|e| {
        format!(
            "cargo build --release succeeded, but release binary metadata failed for {}: {e}",
            binary_path.display()
        )
    })?;
    if !binary_meta.file_type().is_file() || binary_meta.len() == 0 {
        return Err(format!(
            "cargo build --release produced invalid, symlinked, or empty binary at {}",
            binary_path.display()
        ));
    }
    Ok(binary_meta.len() as f64 / (1024.0 * 1024.0))
}

fn detect_expected_release_binary_name(dir: &Path) -> Result<Option<String>, String> {
    let manifest_path = dir.join("Cargo.toml");
    let raw = std::fs::read_to_string(&manifest_path).map_err(|e| {
        format!(
            "failed to read Cargo.toml at {} for release binary resolution: {e}",
            manifest_path.display()
        )
    })?;
    let parsed: toml::Value = toml::from_str(&raw).map_err(|e| {
        format!(
            "failed to parse Cargo.toml at {} for release binary resolution: {e}",
            manifest_path.display()
        )
    })?;

    let pkg = parsed.get("package");
    let pkg_name = pkg
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if pkg_name == Some("selfware") {
        return Ok(Some("selfware".to_string()));
    }

    if let Some(bins) = parsed.get("bin").and_then(|b| b.as_array()) {
        if let Some(explicit) = bins
            .iter()
            .find_map(|b| b.get("name").and_then(|n| n.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(explicit.to_string()));
        }
        if !bins.is_empty() {
            return Ok(Some(pkg_name.unwrap_or("selfware").to_string()));
        }
    }

    let autobins = pkg
        .and_then(|p| p.get("autobins"))
        .and_then(|a| a.as_bool())
        .unwrap_or(true);

    if autobins {
        if dir.join("src/main.rs").exists() {
            return Ok(Some(pkg_name.unwrap_or("selfware").to_string()));
        }
        if let Ok(entries) = std::fs::read_dir(dir.join("src/bin")) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        return Ok(Some(stem.to_string()));
                    }
                } else if path.join("main.rs").exists() {
                    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                        return Ok(Some(name.to_string()));
                    }
                }
            }
        }
    }

    if pkg_name.is_some() && (parsed.get("lib").is_some() || dir.join("src/lib.rs").exists()) {
        return Ok(None);
    }

    Ok(Some(pkg_name.unwrap_or("selfware").to_string()))
}

/// Unified compile+test SAB score formula shared between baseline and candidates
/// so pre-existing whole-tree `fmt`/`clippy` state never creates a phantom delta.
/// Returns `None` when `tests_total == 0` (`0 passed; 0 failed`), which is an
/// incomplete/unmeasured test suite rather than a `0.0%` pass rate.
pub(crate) fn compile_test_sab_score(tests_passed: usize, tests_total: usize) -> Option<f64> {
    if tests_total > 0 {
        Some((tests_passed as f64 / tests_total as f64) * 100.0)
    } else {
        None
    }
}

// `synthetic_baseline_metrics` used to live here. It returned sab_score 50.0,
// coverage 50.0 and a 15 MB binary when real baseline measurement FAILED, and
// that fiction became the bar every candidate was promoted against. A candidate
// scoring 55 on a suite the baseline never ran looked like an improvement.
//
// There is no honest substitute for a measurement that did not happen: if the
// baseline cannot be measured, the generation cannot be judged, so it is
// abandoned rather than scored against an invention.

/// Convert a SAB result into FitnessMetrics, preserving the real SAB score
/// and computing binary size strictly from `sab.pinned_binary_bytes`.
fn metrics_from_sab_result(sab: &SabResult, max_binary_size_mb: f64) -> FitnessMetrics {
    let tests_passed = sab
        .scenario_scores
        .iter()
        .filter(|s| s.tests_passed)
        .count();
    let tests_total = sab.scenario_scores.len();
    let mut metrics = fitness::build_fitness_metrics(
        sab,
        DEFAULT_TOKEN_BUDGET,
        DEFAULT_TIMEOUT_SECS,
        Path::new(""),
        tests_passed,
        tests_total,
        max_binary_size_mb,
    );
    metrics.sab_score = sab.aggregate_score;
    metrics
}

/// Hard gate on the winner: a candidate whose test count regressed relative
/// to the baseline must never be committed, no matter how good its composite
/// score looks — deleting tests inflates the pass ratio. This enforces the
/// invariant the dead `SafetyConfig.min_test_count` field promised.
///
/// Returns `Err(reason)` when the winner regressed; `Ok(())` otherwise.
fn winner_test_count_gate(
    baseline: &FitnessMetrics,
    winner: &FitnessMetrics,
) -> Result<(), String> {
    if winner.tests_total < baseline.tests_total {
        Err(format!(
            "winner rejected: test count regressed {}→{}",
            baseline.tests_total, winner.tests_total
        ))
    } else {
        Ok(())
    }
}

/// Enforces DarwinX non-regression: a candidate must pass all baseline-passed scenarios
/// without regressions, and cannot drop any scenarios from the suite.
///
/// SAB benchmark evidence is evaluated symmetrically: if either baseline or candidate
/// has SAB evidence, the other must also provide evidence. Asymmetric runs (one present,
/// one missing) are rejected fail-closed.
///
/// Returns `Err(reason)` when the candidate regressed or evidence is asymmetric; `Ok(())` otherwise.
pub(crate) fn winner_darwinx_gate(
    base_sab: Option<&SabResult>,
    cand_sab: Option<&SabResult>,
) -> Result<(), String> {
    match (base_sab, cand_sab) {
        (Some(base), Some(cand)) => {
            if let Err(violation) = base.check_darwinx_non_regression(cand) {
                Err(format!("DarwinX non-regression check failed: {violation}"))
            } else {
                Ok(())
            }
        }
        (None, None) => Ok(()),
        (Some(_), None) => Err(
            "DarwinX gate rejected: baseline has SAB benchmark evidence but candidate has none"
                .to_string(),
        ),
        (None, Some(_)) => Err(
            "DarwinX gate rejected: candidate has SAB benchmark evidence but baseline has none"
                .to_string(),
        ),
    }
}

/// Arm-identity check on the SOURCE revision.
///
/// Model and endpoint identity are checked in [`winner_darwinx_gate`], but the
/// comparison is only like-for-like if both arms were built from the same
/// revision. If a commit lands between the baseline measurement and the
/// candidate's build, the delta includes that commit's effect and promoting the
/// candidate attributes it to the patch — a wrong promotion, as opposed to the
/// missed promotions every other gate here can produce.
///
/// Fails closed whenever either or both revisions are missing (`None`) or differ,
/// so an unanchored arm (e.g. unresolvable git `HEAD`) can never promote without a
/// verified like-for-like revision match.
pub(crate) fn winner_base_revision_gate(
    baseline_base: Option<&str>,
    candidate_base: Option<&str>,
) -> Result<(), String> {
    match (baseline_base, candidate_base) {
        (Some(baseline), Some(candidate)) if baseline == candidate => Ok(()),
        (Some(baseline), Some(candidate)) => Err(format!(
            "winner rejected: candidate base revision {candidate} differs from the measured \
             baseline's {baseline}; the comparison would not be like-for-like"
        )),
        (Some(baseline), None) => Err(format!(
            "winner rejected: candidate base revision is missing while baseline was measured at \
             {baseline}; the comparison would not be like-for-like"
        )),
        (None, Some(candidate)) => Err(format!(
            "winner rejected: baseline base revision is missing while candidate was built at \
             {candidate}; the comparison would not be like-for-like"
        )),
        (None, None) => Err(
            "winner rejected: both baseline and candidate base revisions are missing \
             (unresolvable git HEAD); the comparison cannot be verified as like-for-like"
                .to_string(),
        ),
    }
}

/// Constructs compile-test mode baseline provenance.
///
/// `baseline_built_from_commit` and `baseline_provenance_verified` are `true` ONLY
/// when `baseline_base_commit` was resolved (`Some(_)`) AND the isolated shadow
/// worktree was actually created at that commit (`baseline_worktree_created == true`).
pub(crate) fn compile_test_baseline_provenance(
    baseline_base_commit: Option<&str>,
    baseline_worktree_created: bool,
    baseline_binary_sha256: Option<String>,
) -> BaselineProvenance {
    let built_clean = baseline_base_commit.is_some() && baseline_worktree_created;
    BaselineProvenance {
        sab_mode: false,
        baseline_built_from_commit: built_clean,
        baseline_provenance_verified: built_clean,
        baseline_binary_sha256,
        base_commit: baseline_base_commit.map(str::to_string),
    }
}

/// Provenance of the baseline binary scored as the reference bar for promotion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaselineProvenance {
    /// Whether full SAB mode (`SELFWARE_EVOLVE_SAB`) was active for baseline measurement.
    pub(crate) sab_mode: bool,
    /// Whether the baseline binary was freshly built from a shadow worktree checked out at `base_commit`.
    pub(crate) baseline_built_from_commit: bool,
    /// Whether baseline binary provenance is verified as a like-for-like reference for promotion.
    /// False when an operator forces an external `SELFWARE_BINARY` that was not built from `base_commit`
    /// (or when `base_commit` could not be resolved for a SAB baseline build).
    pub(crate) baseline_provenance_verified: bool,
    /// SHA-256 digest of the scored baseline binary, when measured.
    pub(crate) baseline_binary_sha256: Option<String>,
    /// Source revision the baseline shadow worktree was checked out at when built.
    pub(crate) base_commit: Option<String>,
}

/// Enforces that the baseline reference binary was built from `baseline_base_commit`
/// in an isolated shadow worktree (never a stale or externally injected `SELFWARE_BINARY`)
/// and matches the candidate's base revision before committing a promotion.
pub(crate) fn winner_baseline_provenance_gate(
    provenance: &BaselineProvenance,
    expected_base: Option<&str>,
    candidate_base: Option<&str>,
) -> Result<(), String> {
    if !provenance.baseline_provenance_verified || !provenance.baseline_built_from_commit {
        return Err(
            "winner rejected: baseline binary provenance is unverified (not built from \
             baseline_base_commit shadow worktree, e.g. forced external SELFWARE_BINARY); \
             refusing like-for-like promotion"
                .to_string(),
        );
    }
    if provenance.sab_mode
        && provenance
            .baseline_binary_sha256
            .as_deref()
            .is_none_or(|h| h.trim().is_empty())
    {
        return Err(
            "winner rejected: SAB baseline binary SHA-256 provenance is missing; refusing promotion"
                .to_string(),
        );
    }
    winner_base_revision_gate(
        expected_base.or(provenance.base_commit.as_deref()),
        candidate_base,
    )
}

/// Promotion decision for a generation winner candidate.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PromotionDecision {
    Promote,
    Reject(String),
}

#[derive(Debug, Clone)]
pub(crate) struct EvaluatedCandidate {
    pub(crate) hypothesis: Hypothesis,
    pub(crate) metrics: FitnessMetrics,
    pub(crate) sab_result: Option<fitness::SabResult>,
    pub(crate) tested_diff: String,
    pub(crate) evaluated_tree: String,
    pub(crate) composite: f64,
    pub(crate) attempt_id: String,
    pub(crate) branch_id: String,
    /// The immutable source revision this candidate's arm was built from, for
    /// the base-revision arm-identity check.
    pub(crate) base_commit: Option<String>,
    /// Per-arm total token usage of the candidate's replicated SAB arms
    /// (index 0 is the canonical arm all other gate inputs are taken from).
    /// Each `None` is an arm whose runner observed no usage; the LENGTH is the
    /// replicate count. The >5% token-reduction term is only trusted when at
    /// least two arms were measured and they agree — see [`evaluate_token_term`]
    /// (user-approved policy: single token readings carry ±18-37% replicate
    /// noise, so one measurement is a coin flip).
    pub(crate) token_arm_tokens: Vec<Option<u64>>,
}

/// Default noise margin (epsilon) when empirical scenario variance is unmeasured.
pub const DEFAULT_SAB_NOISE_MARGIN: f64 = 0.5;
pub const SAB_NOISE_MARGIN: f64 = DEFAULT_SAB_NOISE_MARGIN;

/// Empirical noise margin for SAB capability scores (Rule 4: Measured, not estimated).
/// When paired scenario scores are available from benchmark runs, calculates the
/// standard error of the mean scenario score delta across the benchmark suite.
/// Scenarios are paired by name to ensure permutation invariance.
/// Falls back to [`DEFAULT_SAB_NOISE_MARGIN`] when unmeasured.
pub(crate) fn compute_empirical_noise_margin(
    base_sab: Option<&SabResult>,
    cand_sab: Option<&SabResult>,
) -> f64 {
    if let (Some(base), Some(cand)) = (base_sab, cand_sab) {
        if !base.scenario_scores.is_empty() {
            let mut deltas = Vec::new();
            for b in &base.scenario_scores {
                if let Some(c) = cand.scenario_scores.iter().find(|s| s.name == b.name) {
                    deltas.push(c.score - b.score);
                }
            }
            let n = deltas.len() as f64;
            if n >= 2.0 {
                let mean = deltas.iter().sum::<f64>() / n;
                let var = deltas.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / (n - 1.0);
                let std_err = (var / n).sqrt();
                return std_err.max(0.05);
            }
        }
    }
    DEFAULT_SAB_NOISE_MARGIN
}

/// Compare two candidates using a consistent, transitive ranking rule (total order):
/// 1. Primary: SAB score discretized into noise-margin tiers (`(sab / DEFAULT_SAB_NOISE_MARGIN).floor() as i64`).
///    A candidate in a higher tier is strictly superior.
/// 2. Secondary: Composite fitness score within the same SAB tier.
/// 3. Tertiary: Raw continuous SAB score as tie-breaker.
pub(crate) fn candidate_rank_cmp(
    a_sab: f64,
    a_composite: f64,
    b_sab: f64,
    b_composite: f64,
) -> std::cmp::Ordering {
    let a_tier = (a_sab / DEFAULT_SAB_NOISE_MARGIN).floor() as i64;
    let b_tier = (b_sab / DEFAULT_SAB_NOISE_MARGIN).floor() as i64;

    match a_tier.cmp(&b_tier) {
        std::cmp::Ordering::Equal => {}
        ord => return ord,
    }

    match a_composite
        .partial_cmp(&b_composite)
        .unwrap_or(std::cmp::Ordering::Equal)
    {
        std::cmp::Ordering::Equal => {}
        ord => return ord,
    }

    a_sab
        .partial_cmp(&b_sab)
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// Decide whether candidate A is better than candidate B under the transitive ranking rule.
#[allow(dead_code)]
pub(crate) fn is_candidate_better(
    cand_metrics: &FitnessMetrics,
    cand_composite: f64,
    best_metrics: &FitnessMetrics,
    best_composite: f64,
) -> bool {
    candidate_rank_cmp(
        cand_metrics.sab_score,
        cand_composite,
        best_metrics.sab_score,
        best_composite,
    ) == std::cmp::Ordering::Greater
}

/// Token-reduction threshold for the promotion token term.
///
/// The gate promotes a within-noise candidate on token grounds only when this
/// reduction is exceeded on BOTH replicated arms (see `evaluate_token_term`).
pub const TOKEN_REDUCTION_THRESHOLD: f64 = 0.05;

/// Evaluate the >5% token-reduction term under the replicated-arm policy.
///
/// Baseline token usage is compared against each replicated candidate arm
/// individually. Returns:
/// - `Some(true)` — the term is TRUSTED: at least two arms were measured and
///   EVERY measured arm shows a reduction beyond [`TOKEN_REDUCTION_THRESHOLD`].
///   A mean across arms is explicitly NOT enough; the replicates must agree.
/// - `Some(false)` — the term is conclusively absent: at least two arms were
///   measured and NONE reaches the threshold.
/// - `None` — the term is inconclusive and must neither block nor force
///   promotion: the arms disagree, an arm went unmeasured, fewer than two arms
///   exist, or the baseline usage is unavailable. The score-tier decision
///   stands (user-approved policy: measured replicate noise is ±18-37%, so a
///   single or disagreeing token reading is a coin flip and cannot be trusted).
pub(crate) fn evaluate_token_term(base_tokens: Option<u64>, arms: &[Option<u64>]) -> Option<bool> {
    let measured: Vec<u64> = arms.iter().filter_map(|t| *t).collect();
    if measured.len() < 2 {
        // One measurement is the coin flip the policy bans trusting.
        return None;
    }
    let base = match base_tokens {
        Some(b) if b > 0 => b as f64,
        _ => return None, // no baseline to compare against: the term is untestable
    };
    let mut any_reduction = false;
    let mut all_reduction = true;
    for arm in &measured {
        let is_reduction = (base - *arm as f64) / base > TOKEN_REDUCTION_THRESHOLD;
        any_reduction |= is_reduction;
        all_reduction &= is_reduction;
    }
    if all_reduction {
        Some(true)
    } else if !any_reduction {
        Some(false)
    } else {
        None // the replicate arms disagree: a coin flip, so the term is untrusted
    }
}

/// Evaluate the >5% token-reduction term when BOTH baseline and candidate token
/// usages are measured across replicated SAB runs (`>= 2` replicates on each side).
///
/// One baseline draw carries the same ±18-37% replicate noise as one candidate draw:
/// a high single baseline draw could clear >5% on both candidate arms even when the
/// patch did not reduce token usage. Every measured candidate replicate must clear
/// [`TOKEN_REDUCTION_THRESHOLD`] against EVERY measured baseline replicate (`Some(true)`),
/// or fail to reach it against every baseline replicate (`Some(false)`); otherwise
/// returns `None` (inconclusive / untrusted).
pub(crate) fn evaluate_replicated_token_term(
    base_arms: &[Option<u64>],
    cand_arms: &[Option<u64>],
) -> Option<bool> {
    let measured_base: Vec<u64> = base_arms
        .iter()
        .filter_map(|t| *t)
        .filter(|&b| b > 0)
        .collect();
    if measured_base.len() < 2 {
        return None;
    }
    let mut all_true = true;
    let mut all_false = true;
    for &b in &measured_base {
        match evaluate_token_term(Some(b), cand_arms) {
            Some(true) => all_false = false,
            Some(false) => all_true = false,
            None => return None,
        }
    }
    if all_true {
        Some(true)
    } else if all_false {
        Some(false)
    } else {
        None
    }
}

fn is_valid_sha256_hex(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validate replicate arm-2 [`SabResult`] before trusting its `total_tokens_used`
/// for within-noise token-reduction promotion:
/// 1. `arm2.binary_sha256` must be a non-empty 64-char hex digest equal to `arm1.binary_sha256`.
/// 2. `arm2` must have the exact same non-empty scenario-name set as `arm1` (with no
///    duplicate scenario names) and `clean_exit == true` on every scenario.
/// 3. `winner_darwinx_gate(baseline_for_darwinx, Some(arm2))` must pass (`tests_passed`
///    non-regressing vs baseline, model/endpoint identity matching, and clean exit).
pub(crate) fn validate_replicate_arm2_sab(
    arm1: &SabResult,
    arm2: &SabResult,
    baseline_for_darwinx: Option<&SabResult>,
) -> Result<(), String> {
    if !is_valid_sha256_hex(&arm1.binary_sha256)
        || !is_valid_sha256_hex(&arm2.binary_sha256)
        || arm2.binary_sha256 != arm1.binary_sha256
    {
        return Err(format!(
            "replicate arm-2 binary_sha256 ({:?}) is invalid or differs from arm-1 ({:?})",
            arm2.binary_sha256, arm1.binary_sha256
        ));
    }

    if arm1.scenario_scores.is_empty() || arm2.scenario_scores.len() != arm1.scenario_scores.len() {
        return Err(format!(
            "replicate arm-2 scenario count ({}) differs from arm-1 ({})",
            arm2.scenario_scores.len(),
            arm1.scenario_scores.len()
        ));
    }

    let arm1_names: std::collections::HashSet<&str> = arm1
        .scenario_scores
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    let arm2_names: std::collections::HashSet<&str> = arm2
        .scenario_scores
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    if arm1_names.len() != arm1.scenario_scores.len()
        || arm2_names.len() != arm2.scenario_scores.len()
        || arm1_names != arm2_names
    {
        return Err("replicate arm-2 scenario-name set differs from arm-1".to_string());
    }

    if let Some(unclean) = arm2.scenario_scores.iter().find(|s| !s.clean_exit) {
        return Err(format!(
            "replicate arm-2 scenario '{}' did not exit cleanly (clean_exit=false)",
            unclean.name
        ));
    }

    winner_darwinx_gate(baseline_for_darwinx, Some(arm2))?;
    Ok(())
}

/// Construct the replicate token vector for `arm1` + optional `arm2`, discarding
/// arm-2 tokens (`None`) whenever `arm2` failed [`validate_replicate_arm2_sab`].
pub(crate) fn resolve_replicate_token_arms(
    arm1: &SabResult,
    arm2: Option<&SabResult>,
    baseline_for_darwinx: Option<&SabResult>,
) -> (Vec<Option<u64>>, Option<String>) {
    match arm2 {
        Some(r2) => match validate_replicate_arm2_sab(arm1, r2, baseline_for_darwinx) {
            Ok(()) => (vec![arm1.total_tokens_used, r2.total_tokens_used], None),
            Err(reason) => (vec![arm1.total_tokens_used, None], Some(reason)),
        },
        None => (vec![arm1.total_tokens_used], None),
    }
}

/// Build SAB baseline [`FitnessMetrics`], setting `compile_verified` ONLY when
/// `cargo check` actually ran and passed (`None` when only `cargo build --release` ran).
pub(crate) fn build_sab_baseline_metrics(
    sab: &SabResult,
    max_binary_size_mb: f64,
    cargo_check_passed: Option<bool>,
) -> FitnessMetrics {
    let mut m = metrics_from_sab_result(sab, max_binary_size_mb);
    m.compile_verified = cargo_check_passed;
    m
}

/// Per-arm token deltas as percentages of baseline usage, for the promotion
/// report. `None` per arm when usage or a positive baseline is unmeasured —
/// the noise reality must stay legible, never hidden behind a mean.
pub(crate) fn per_arm_token_delta_pcts(
    base_tokens: Option<u64>,
    arms: &[Option<u64>],
) -> Vec<Option<f64>> {
    arms.iter()
        .map(|arm| match (base_tokens, arm) {
            (Some(base), Some(arm_tok)) if base > 0 => {
                Some((base as f64 - *arm_tok as f64) / base as f64 * 100.0)
            }
            _ => None,
        })
        .collect()
}

/// One-line summary of the replicate arms for promotion reject reasons: the
/// number of arms attempted plus each arm's measured delta (or `unmeasured`).
fn format_token_arms(base_tokens: Option<u64>, arms: &[Option<u64>]) -> String {
    let n = arms.len();
    if n == 0 {
        return "0 replicated arms (token term unmeasured)".to_string();
    }
    let parts: Vec<String> = per_arm_token_delta_pcts(base_tokens, arms)
        .iter()
        .enumerate()
        .map(|(i, pct)| match pct {
            Some(p) => format!("arm {}: {p:+.1}%", i + 1),
            None => format!("arm {}: unmeasured", i + 1),
        })
        .collect();
    format!("{n} replicated arms ({})", parts.join(", "))
}

fn evaluate_candidate_promotion_with_token_verdict(
    baseline_composite: f64,
    winner_composite: f64,
    base_sab: Option<&SabResult>,
    cand_sab: Option<&SabResult>,
    base_metrics: &FitnessMetrics,
    winner_metrics: &FitnessMetrics,
    token_verdict: Option<bool>,
    token_arms_summary: &str,
) -> PromotionDecision {
    let noise_margin = compute_empirical_noise_margin(base_sab, cand_sab);
    if winner_metrics.sab_score < base_metrics.sab_score - noise_margin {
        return PromotionDecision::Reject(format!(
            "winner SAB score ({:.2}) regressed below baseline ({:.2}) beyond noise margin ({:.2})",
            winner_metrics.sab_score, base_metrics.sab_score, noise_margin
        ));
    }

    if let Err(reason) = winner_darwinx_gate(base_sab, cand_sab) {
        return PromotionDecision::Reject(reason);
    }

    if let Err(reason) = winner_test_count_gate(base_metrics, winner_metrics) {
        return PromotionDecision::Reject(reason);
    }

    if !base_metrics.has_measured_binary_size() || !winner_metrics.has_measured_binary_size() {
        return PromotionDecision::Reject(format!(
            "winner rejected: binary size unmeasured (baseline={:.4} MB, candidate={:.4} MB); \
             promotion requires measured positive release binary sizes on both arms",
            base_metrics.binary_size_mb, winner_metrics.binary_size_mb
        ));
    }

    let sab_delta = winner_metrics.sab_score - base_metrics.sab_score;

    // Latency and binary size are tie-breakers within a generation, not promotion
    // drivers over baseline. Promotion requires either:
    // 1. A genuine SAB capability improvement beyond the noise margin (sab_delta > noise_margin).
    // 2. Or, if SAB capability is within noise margin, a significant measured token efficiency
    //    improvement (> 5% reduction) and higher composite. The token term is only trusted when
    //    replicated arms AGREE on the reduction — a single token reading carries ±18-37%
    //    replicate noise (user-approved policy), so when replicates disagree or are missing
    //    the term neither blocks nor forces promotion: the score-tier decision stands.
    if sab_delta <= noise_margin {
        if winner_composite <= baseline_composite {
            return PromotionDecision::Reject(format!(
                "winner composite ({:.4}) does not exceed baseline ({:.4})",
                winner_composite, baseline_composite
            ));
        }

        match token_verdict {
            Some(true) => {}
            Some(false) => {
                return PromotionDecision::Reject(format!(
                    "winner SAB delta ({sab_delta:.2}) is within noise margin ({noise_margin:.2}); \
                     measured token efficiency is below the {:.0}% reduction threshold on every \
                     replicated arm ({token_arms_summary}); latency and binary size are \
                     tie-breakers, not promotion drivers",
                    TOKEN_REDUCTION_THRESHOLD * 100.0
                ));
            }
            None => {
                return PromotionDecision::Reject(format!(
                    "winner SAB delta ({sab_delta:.2}) is within noise margin ({noise_margin:.2}); \
                     the >5% token-reduction term is NOT trusted: {token_arms_summary} — replicate \
                     noise (±18-37%) makes a single or disagreeing reading a coin flip, so the \
                     score-tier decision stands and latency and binary size are tie-breakers, not \
                     promotion drivers"
                ));
            }
        }
    }

    PromotionDecision::Promote
}

/// Evaluates whether a candidate winner should be promoted against a caller-supplied
/// baseline token reference and replicated candidate arms.
#[cfg(test)]
pub(crate) fn evaluate_candidate_promotion(
    baseline_composite: f64,
    winner_composite: f64,
    base_sab: Option<&SabResult>,
    cand_sab: Option<&SabResult>,
    base_metrics: &FitnessMetrics,
    winner_metrics: &FitnessMetrics,
    token_arms: &[Option<u64>],
) -> PromotionDecision {
    let token_arms_summary = format_token_arms(base_metrics.tokens_used, token_arms);
    let token_verdict = evaluate_token_term(base_metrics.tokens_used, token_arms);
    evaluate_candidate_promotion_with_token_verdict(
        baseline_composite,
        winner_composite,
        base_sab,
        cand_sab,
        base_metrics,
        winner_metrics,
        token_verdict,
        &token_arms_summary,
    )
}

/// Production daemon promotion gate requiring replicated token measurements (`>= 2`
/// replicates) on BOTH the baseline and candidate arms before trusting a within-noise
/// >5% token-reduction promotion.
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_candidate_promotion_replicated(
    baseline_composite: f64,
    winner_composite: f64,
    base_sab: Option<&SabResult>,
    cand_sab: Option<&SabResult>,
    base_metrics: &FitnessMetrics,
    winner_metrics: &FitnessMetrics,
    base_token_arms: &[Option<u64>],
    cand_token_arms: &[Option<u64>],
) -> PromotionDecision {
    let measured_base_count = base_token_arms
        .iter()
        .filter_map(|t| *t)
        .filter(|&b| b > 0)
        .count();
    let cand_summary = format_token_arms(base_metrics.tokens_used, cand_token_arms);
    let token_arms_summary =
        format!("baseline_replicates={measured_base_count}, candidate={cand_summary}");
    let token_verdict = evaluate_replicated_token_term(base_token_arms, cand_token_arms);
    evaluate_candidate_promotion_with_token_verdict(
        baseline_composite,
        winner_composite,
        base_sab,
        cand_sab,
        base_metrics,
        winner_metrics,
        token_verdict,
        &token_arms_summary,
    )
}

/// Canonical normalization for search policy names.
/// Handles PascalCase (e.g. `ParetoAdaptivePolicy`), snake_case (`pareto_adaptive_policy`),
/// kebab-case (`pareto-adaptive`), aliases (`bfs`, `fixed`, `pareto`), and names with comments
/// or qualifiers (`FixedPopulation (Incumbent)`).
pub fn normalize_policy_name(raw: &str) -> String {
    let clean = raw.split('(').next().unwrap_or(raw).trim();
    let mut snake = String::new();
    let chars: Vec<char> = clean.chars().collect();
    for i in 0..chars.len() {
        let c = chars[i];
        if c.is_ascii_uppercase() {
            if i > 0
                && !chars[i - 1].is_ascii_uppercase()
                && chars[i - 1] != '_'
                && chars[i - 1] != '-'
            {
                snake.push('_');
            }
            snake.push(c.to_ascii_lowercase());
        } else if c == '-' || c == ' ' {
            snake.push('_');
        } else {
            snake.push(c);
        }
    }
    snake
}

/// Consecutive non-improving generations the daemon's incumbent policy tolerates
/// before it stops.
///
/// `FixedPopulationPolicy` has no plateau condition at all — its only Stop paths
/// are an exhausted probes budget (which `for_daemon` deliberately sets to
/// `None`) and an empty action set — so on a bad target the generation budget
/// was the sole bound: `-g 50` burned ~15 h producing nothing (the observed run:
/// 8 generations × 4 hypotheses, 30 of 33 patches against one function, 0
/// survivors). `0` disables the breaker.
const DEFAULT_PLATEAU_PATIENCE: usize = 5;

/// Minimum score improvement that counts as progress for the plateau breaker.
const PLATEAU_MIN_DELTA: f64 = 0.01;

/// Env override for [`DEFAULT_PLATEAU_PATIENCE`] (`0` disables).
const PLATEAU_PATIENCE_ENV: &str = "SELFWARE_PLATEAU_PATIENCE";

fn plateau_patience() -> usize {
    parse_plateau_patience(std::env::var(PLATEAU_PATIENCE_ENV).ok().as_deref())
}

/// Pure parsing core of [`plateau_patience`]: unset or unparseable falls back to
/// the default, and `0` disables the breaker.
fn parse_plateau_patience(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_PLATEAU_PATIENCE)
}

/// Consecutive generations that produce no committed improvement before the
/// daemon stops.
///
/// Dedup rejects only byte-identical diffs, so nothing else bounds a fixation
/// loop: the observed run spent 8 generations and 2.5 h producing 0 survivors
/// with 30 of 33 patches against a single function, and `-g 50` on that target
/// would have cost ~15 h. `0` disables the breaker.
const DEFAULT_BARREN_GENERATIONS: usize = 5;

/// Env override for [`DEFAULT_BARREN_GENERATIONS`] (`0` disables).
const BARREN_GENERATIONS_ENV: &str = "SELFWARE_BARREN_GENERATIONS";

fn barren_generations_limit() -> usize {
    parse_barren_generations(std::env::var(BARREN_GENERATIONS_ENV).ok().as_deref())
}

/// Pure parsing core of [`barren_generations_limit`]: unset or unparseable falls
/// back to the default, and `0` disables the breaker.
fn parse_barren_generations(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_BARREN_GENERATIONS)
}

/// Stop reason for the barren-generation breaker, used both in the log line and
/// as the run's `policy_stopped_reason`.
fn barren_stop_reason(consecutive: usize) -> String {
    format!("no committed improvement for {consecutive} consecutive generations")
}

/// The daemon's incumbent policy: `FixedPopulationPolicy`, wrapped in the
/// plateau breaker unless that breaker is disabled.
fn daemon_incumbent_policy(population_size: usize) -> Box<dyn SearchPolicy> {
    let inner = Box::new(FixedPopulationPolicy::for_daemon(population_size));
    let patience = plateau_patience();
    if patience == 0 {
        inner
    } else {
        Box::new(EarlyStopPlateauPolicy::new(
            inner,
            patience,
            PLATEAU_MIN_DELTA,
        ))
    }
}

/// Instantiates a named search policy, falling back to [`FixedPopulationPolicy`].
pub fn instantiate_search_policy(
    policy_name: &str,
    population_size: usize,
) -> Box<dyn SearchPolicy> {
    let normalized = normalize_policy_name(policy_name);
    match normalized.as_str() {
        "fixed_population"
        | "fixed_population_policy"
        | "fixed"
        | "fixedpopulation"
        | "fixedpopulationpolicy" => daemon_incumbent_policy(population_size),

        "breadth_first"
        | "breadth_first_policy"
        | "breadthfirst"
        | "breadthfirstpolicy"
        | "bfs" => Box::new(BreadthFirstPolicy::new(3)),

        "refine_top1" | "refine_top1_policy" | "refine_top" | "refinetop1" | "refinetop1policy" => {
            Box::new(RefineTop1Policy::new(3))
        }

        "pareto_adaptive"
        | "pareto_adaptive_policy"
        | "paretoadaptive"
        | "paretoadaptivepolicy"
        | "pareto" => Box::new(ParetoAdaptivePolicy::new()),

        "early_stop_plateau"
        | "early_stop_plateau_policy"
        | "earlystopplateau"
        | "earlystopplateaupolicy"
        | "early_stop" => Box::new(EarlyStopPlateauPolicy::new(
            Box::new(FixedPopulationPolicy::for_daemon(population_size)),
            3,
            0.01,
        )),

        _ => {
            tracing::warn!(
                "Unknown search policy '{}' (normalized: '{}'), defaulting to FixedPopulationPolicy",
                policy_name,
                normalized
            );
            daemon_incumbent_policy(population_size)
        }
    }
}

/// Metadata and instantiated policy loaded from `.selfware/active_policy.json`.
pub struct LoadedActivePolicy {
    pub policy: Box<dyn SearchPolicy>,
    pub beta: f64,
    pub evidence_hash: Option<String>,
    pub policy_name: String,
    pub fallback_reason: Option<String>,
}

/// Loads and validates the promoted search policy from `.selfware/active_policy.json`.
pub fn load_active_policy(active_policy_path: &Path, population_size: usize) -> LoadedActivePolicy {
    let fallback = |reason: Option<String>| LoadedActivePolicy {
        // The plateau breaker matters most here: this is the policy a daemon
        // falls back to when no policy was promoted, so it is the one that
        // runs unattended in the default configuration.
        policy: daemon_incumbent_policy(population_size),
        beta: 1.0,
        evidence_hash: None,
        policy_name: "FixedPopulation (Incumbent)".to_string(),
        fallback_reason: reason,
    };

    if !active_policy_path.exists() {
        return fallback(Some("Active policy file does not exist".to_string()));
    }

    let Ok(content) = crate::tools::file::read_to_string_capped(
        active_policy_path,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    ) else {
        return fallback(Some("Failed to read active policy file".to_string()));
    };

    let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) else {
        return fallback(Some("Failed to parse active policy JSON".to_string()));
    };

    let Some(raw_name) = val.get("policy_name").and_then(|v| v.as_str()) else {
        return fallback(Some(
            "Missing policy_name in active policy file".to_string(),
        ));
    };

    let is_incumbent = raw_name == "FixedPopulation (Incumbent)" || raw_name == "FixedPopulation";

    let beta = val.get("beta").and_then(|v| v.as_f64()).unwrap_or(0.2);
    let evidence_hash = val
        .get("evidence_hash")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    // Mandatory provenance: non-incumbent policies must carry a valid evidence_hash
    if !is_incumbent && evidence_hash.is_none() {
        let msg = format!(
            "Promoted non-incumbent policy '{raw_name}' lacks required cryptographic evidence_hash"
        );
        tracing::warn!("{msg}; falling back to incumbent");
        return fallback(Some(msg));
    }

    // Verify cryptographic evidence binding if hash is present
    if let Some(ref expected_hash) = evidence_hash {
        let val_obj = val
            .get("validation_objective")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let inc_obj = val
            .get("incumbent_objective")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let w = val.get("kendall_w").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let mut tree_digests: Vec<String> = Vec::new();
        if let Some(td_raw) = val.get("tree_digests") {
            let Some(td_arr) = td_raw.as_array() else {
                let msg = "Policy 'tree_digests' must be an array of SHA-256 strings".to_string();
                tracing::warn!("{msg}; falling back to incumbent");
                return fallback(Some(msg));
            };
            for (i, item) in td_arr.iter().enumerate() {
                let Some(digest_str) = item.as_str().filter(|s| !s.trim().is_empty()) else {
                    let msg = format!(
                        "Policy 'tree_digests[{i}]' must be a non-empty string, found {item}"
                    );
                    tracing::warn!("{msg}; falling back to incumbent");
                    return fallback(Some(msg));
                };
                tree_digests.push(digest_str.to_string());
            }
        }
        let report_digest = val
            .get("report_digest")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        // If tree_files is present even when tree_digests is empty, validate every element too.
        if tree_digests.is_empty() {
            if let Some(tf_raw) = val.get("tree_files") {
                let Some(tf_arr) = tf_raw.as_array() else {
                    let msg = "Policy 'tree_files' must be an array of path strings".to_string();
                    tracing::warn!("{msg}; falling back to incumbent");
                    return fallback(Some(msg));
                };
                if !tf_arr.is_empty() {
                    let msg = format!(
                        "Policy 'tree_files' count ({}) does not match 'tree_digests' count (0)",
                        tf_arr.len()
                    );
                    tracing::warn!("{msg}; falling back to incumbent");
                    return fallback(Some(msg));
                }
            }
        }

        // If tree_digests are specified, tree_files is mandatory and every slot must verify on disk
        if !tree_digests.is_empty() {
            let tree_files_arr = val.get("tree_files").and_then(|v| v.as_array());
            let Some(tree_files_arr) = tree_files_arr else {
                let msg = format!(
                    "Policy specifies {} tree digest(s) but missing 'tree_files' attestation array",
                    tree_digests.len()
                );
                tracing::warn!("{msg}; falling back to incumbent");
                return fallback(Some(msg));
            };
            if tree_files_arr.len() != tree_digests.len() {
                let msg = format!(
                    "Policy 'tree_files' count ({}) does not match 'tree_digests' count ({})",
                    tree_files_arr.len(),
                    tree_digests.len()
                );
                tracing::warn!("{msg}; falling back to incumbent");
                return fallback(Some(msg));
            }

            for (i, tf_val) in tree_files_arr.iter().enumerate() {
                let Some(tf_str) = tf_val.as_str().filter(|s| !s.trim().is_empty()) else {
                    let msg = format!(
                        "Policy 'tree_files[{i}]' must be a non-empty path string, found {tf_val}"
                    );
                    tracing::warn!("{msg}; falling back to incumbent");
                    return fallback(Some(msg));
                };
                let tf_path = Path::new(tf_str);
                match crate::tools::file::read_to_string_capped(tf_path, 64 * 1024 * 1024) {
                    Ok(content) => {
                        let disk_sha =
                            crate::evolution::tree_log::compute_sha256(content.as_bytes());
                        if let Some(expected_digest) = tree_digests.get(i) {
                            if &disk_sha != expected_digest {
                                let msg = format!(
                                    "Tree file on disk '{}' digest mismatch: expected {expected_digest}, found {disk_sha}",
                                    tf_path.display()
                                );
                                tracing::warn!("{msg}; falling back to incumbent");
                                return fallback(Some(msg));
                            }
                        }
                    }
                    Err(e) => {
                        let msg =
                            format!("Cannot read tree file on disk '{}': {e}", tf_path.display());
                        tracing::warn!("{msg}; falling back to incumbent");
                        return fallback(Some(msg));
                    }
                }
            }
        }

        let computed = crate::evolution::replay::compute_policy_evidence_hash(
            raw_name,
            val_obj,
            inc_obj,
            w,
            beta,
            &tree_digests,
            report_digest,
        );
        if computed != *expected_hash {
            let msg = format!(
                "Active policy evidence hash mismatch for '{raw_name}'! Expected '{expected_hash}', got '{computed}'"
            );
            tracing::warn!("{msg}; falling back to incumbent FixedPopulationPolicy");
            return fallback(Some(msg));
        }
    }

    let policy = instantiate_search_policy(raw_name, population_size);
    let policy_name = policy.name().to_string();
    tracing::info!(
        "Evolution daemon loaded active search policy: {} (beta: {:.2})",
        policy_name,
        beta
    );

    LoadedActivePolicy {
        policy,
        beta,
        evidence_hash,
        policy_name,
        fallback_reason: None,
    }
}

/// Helper to construct a PrefixView and legal actions from the attempts file
/// and invoke the active search policy to select the next exploration/refinement action.
pub fn decide_next_search_action(
    policy: &mut dyn SearchPolicy,
    attempts_file: &Path,
    baseline_score: f64,
    max_parallelism: usize,
    generation: usize,
    beta: f64,
) -> PolicyDecision {
    let mut raw_nodes: Vec<AttemptNode> = Vec::new();
    let mut id_to_node: std::collections::HashMap<String, AttemptNode> =
        std::collections::HashMap::new();

    if let Ok(content) = crate::tools::file::read_to_string_capped(
        attempts_file,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    ) {
        for line in content.lines() {
            if let Ok(node) = serde_json::from_str::<AttemptNode>(line) {
                // Control anchors are excluded from search policy prefix
                if node.branch_id == "control" {
                    continue;
                }
                id_to_node.insert(node.id.clone(), node.clone());
                raw_nodes.push(node);
            }
        }
    }

    let mut observations = Vec::new();
    for node in &raw_nodes {
        let eligible_score = matches!(
            node.status,
            AttemptStatus::Evaluated | AttemptStatus::Baseline
        )
        .then_some(node.composite_score)
        .flatten();
        let parent_score = node
            .parent_id
            .as_ref()
            .and_then(|pid| id_to_node.get(pid))
            .filter(|p| matches!(p.status, AttemptStatus::Evaluated | AttemptStatus::Baseline))
            .and_then(|p| p.composite_score);

        let delta_vs_parent = match (eligible_score, parent_score) {
            (Some(curr), Some(par)) => Some(curr - par),
            _ => None,
        };

        let delta_vs_baseline = eligible_score.map(|s| s - baseline_score);

        // Depth within the branch, via the shared guarded walker (matches
        // replay.rs): a cyclic parent_id chain (self-parent, or A→B→A from a
        // hand-merged log) must not spin this loop at 100% CPU per generation.
        let depth = crate::evolution::tree_log::guarded_ancestry_depth(&node.id, |pid| {
            id_to_node.get(pid).and_then(|p| p.parent_id.clone())
        });

        observations.push(PrefixObservation {
            id: node.id.clone(),
            branch_id: node.branch_id.clone(),
            attempt_depth: depth,
            parent_id: node.parent_id.clone(),
            score: eligible_score,
            status: node.status,
            failure_class: node.failure_class,
            failure_reason: node.failure_reason.clone(),
            delta_vs_baseline,
            delta_vs_parent,
            tokens_used: node.tokens_used,
            wall_time_ms: node.wall_time_ms,
        });
    }

    let prefix = PrefixView::new(observations, baseline_score, max_parallelism);

    // Compute legal actions
    let mut legal_actions = Vec::new();
    let mut open_branches = std::collections::HashSet::new();
    for o in &prefix.observations {
        if o.branch_id != "baseline" && o.id != "att-baseline" {
            open_branches.insert(o.branch_id.clone());
        }
    }

    // Existing open frontiers that can be refined
    for bid in &open_branches {
        let traj = prefix.branch_trajectory(bid);
        if let Some(frontier_node) = traj.observations.last() {
            legal_actions.push(LegalAction::RefineFrontier {
                branch_id: bid.clone(),
                parent_id: frontier_node.id.clone(),
                node_id: format!("{}-next", frontier_node.id),
            });
        }
    }

    // Candidate root actions to explore new branches for this generation
    for idx in 0..max_parallelism {
        legal_actions.push(LegalAction::OpenRoot {
            branch_id: format!("branch-g{}-r{}", generation, idx),
            node_id: format!("root-g{}-r{}", generation, idx),
        });
    }

    policy.decide(&prefix, &legal_actions, beta)
}

/// Resolves the parent attempt ID, branch ID, and ActionType for an exploration action.
/// For OpenRoot actions, the parent is the active incumbent parent (or initial baseline if none).
/// For RefineFrontier actions, the parent is the target parent specified in the action.
pub fn resolve_action_dispatch(
    action: &LegalAction,
    active_parent_id: Option<&str>,
    baseline_id: &str,
) -> (String, String, ActionType) {
    let root_parent = active_parent_id.unwrap_or(baseline_id);
    match action {
        LegalAction::RefineFrontier {
            branch_id,
            parent_id,
            ..
        } => (
            parent_id.clone(),
            branch_id.clone(),
            ActionType::RefineFrontier,
        ),
        LegalAction::OpenRoot { branch_id, .. } => (
            root_parent.to_string(),
            branch_id.clone(),
            ActionType::OpenRoot,
        ),
    }
}

/// Resolve the immutable base git commit for an attempt, looking up the parent's base commit
/// or falling back to the current repository HEAD.
fn resolve_attempt_base_commit(
    attempts_file: &Path,
    parent_id: Option<&str>,
    repo_root: &Path,
) -> Option<String> {
    ast_tools::resolve_parent_base_commit(attempts_file, parent_id)
        .or_else(|| ast_tools::get_git_head_commit(repo_root))
}

/// Names of the tests that failed, from cargo's per-test result lines
/// (`test some::module::case ... FAILED`).
///
/// The summary line only says how many failed. *Which* one failed is what tells
/// the next generation whether its patch broke something unrelated or missed
/// the target it was aiming at, and it is the cheapest useful fact available —
/// it is already in the captured output.
fn failing_test_names(output: &str) -> Vec<String> {
    const MAX_NAMES: usize = 5;
    let mut names: Vec<String> = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("test ") else {
            continue;
        };
        let rest = rest.trim_end();
        let Some(name) = rest.strip_suffix("FAILED") else {
            continue;
        };
        let name = name.trim_end().trim_end_matches('.').trim();
        if !name.is_empty() && !names.iter().any(|existing| existing == name) {
            names.push(name.to_string());
        }
        if names.len() >= MAX_NAMES {
            break;
        }
    }
    names
}

/// The single most informative line from a captured output tail.
///
/// One line, so the failure digest stays a digest — the tail can be 50 lines of
/// cargo noise. Ranked rather than positional: the panic location names the file
/// and line, which is what the next attempt needs to look at, so it beats a
/// compiler error, which in turn beats a bare assertion message.
fn failure_excerpt(output_tail: &str) -> Option<String> {
    const MAX_CHARS: usize = 200;
    let rank = |line: &str| -> Option<u8> {
        if line.contains("panicked at") {
            Some(0)
        } else if line.starts_with("error[") {
            Some(1)
        } else if line.starts_with("error: ") {
            Some(2)
        } else if line.starts_with("assertion") {
            Some(3)
        } else {
            None
        }
    };
    output_tail
        .lines()
        .map(str::trim)
        .filter_map(|line| rank(line).map(|r| (r, line)))
        .min_by_key(|(r, _)| *r)
        .map(|(_, line)| line.chars().take(MAX_CHARS).collect())
}

/// Format the structured failure history and context of a specific parent attempt
/// to instruct the LLM on its refinement/repair task.
fn format_parent_refinement_context(attempts_file: &Path, parent_id: &str) -> String {
    let content = match crate::tools::file::read_to_string_capped(
        attempts_file,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    ) {
        Ok(c) => c,
        Err(_) => return format!("Parent Attempt ID: {parent_id}\n"),
    };
    for line in content.lines() {
        if let Ok(node) = serde_json::from_str::<AttemptNode>(line) {
            if node.id == parent_id {
                let mut out = format!(
                    "Parent Attempt ID: {}\nBranch ID: {}\nStatus: {}\nDescription: {}\n",
                    node.id, node.branch_id, node.status, node.description
                );
                if let Some(ref fc) = node.failure_class {
                    out.push_str(&format!("Failure Class: {:?}\n", fc));
                }
                if let Some(ref fr) = node.failure_reason {
                    out.push_str(&format!("Failure Reason: {}\n", fr));
                }
                if let Some(ref tail) = node.output_tail {
                    out.push_str(&format!(
                        "Failure Diagnostic Output Tail:\n```\n{}\n```\n",
                        tail
                    ));
                }
                if let Some(score) = node.composite_score {
                    out.push_str(&format!("Parent Composite Score: {:.4}\n", score));
                }
                out.push_str("Task: Specifically repair and refine this parent attempt state so that it passes compiler checks, test suites, and improves composite score.\n");
                return out;
            }
        }
    }
    format!("Parent Attempt ID: {parent_id}\n")
}

/// Densely log an attempt node to JSONL, aborting generation if write fails.
fn log_and_append_attempt(
    attempts_file: &Path,
    node: &AttemptNode,
    repo_root: &Path,
    generation: usize,
    gen_start: Instant,
) -> Result<(), TreeLogError> {
    if let Err(err) = AttemptTree::append_node_to_jsonl(attempts_file, node) {
        log_warning(&format!(
            "CRITICAL: Failed to append attempt node '{}' to {}: {err}; aborting generation",
            node.id,
            attempts_file.display()
        ));
        log_event(
            repo_root,
            &serde_json::json!({
                "event": "generation_end",
                "timestamp": chrono_now(),
                "generation": generation,
                "outcome": "aborted",
                "reason": format!("attempt logging failed: {err}"),
                "duration_secs": gen_start.elapsed().as_secs_f64(),
            }),
        );
        return Err(err);
    }
    Ok(())
}

/// Run the evolution daemon, failing with `Err` whenever the run aborts or
/// persisting the terminal `run_end` event to `.evolution-log.jsonl` fails.
pub async fn try_evolve(
    config: EvolutionConfig,
    repo_root: &Path,
) -> anyhow::Result<EvolutionResult> {
    let result = evolve(config, repo_root).await;
    if let Some(ref reason) = result.aborted {
        anyhow::bail!("Evolution run failed: {reason}");
    }
    Ok(result)
}

/// Run the evolution daemon
pub async fn evolve(config: EvolutionConfig, repo_root: &Path) -> EvolutionResult {
    let start = Instant::now();
    let mut hall_of_fame: Vec<GenerationWinner> = Vec::new();
    let mut generation: usize = 0;
    let mut total_candidates_attempted: usize = 0;
    let mut total_candidates_evaluated: usize = 0;
    let mut total_infrastructure_failures: usize = 0;

    // Initialize durable attempt tree log directory and run file
    let run_id = format!(
        "run_{}_{}",
        chrono::Utc::now().format("%Y%m%d_%H%M%S"),
        &uuid::Uuid::new_v4().to_string()[..8]
    );
    let attempts_dir = repo_root.join(".selfware").join("attempts");
    if crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&attempts_dir).is_ok() {
        let _ = std::fs::create_dir_all(&attempts_dir);
    }
    let attempts_file = attempts_dir.join(format!("{}.jsonl", run_id));

    // Acquire advisory exclusive lock on this run to prevent orphan sweeps from killing live runs
    let _run_lock = match RunLockGuard::acquire(repo_root, &run_id) {
        Ok(guard) => guard,
        Err(e) => {
            let reason_str = format!("could not acquire run lock: {e}");
            log_error(&format!("Fatal: {reason_str}"));
            let evaluation_mode = if std::env::var("SELFWARE_EVOLVE_SAB").is_ok() {
                "sab"
            } else {
                "compile_test"
            };
            let run_end_event = serde_json::json!({
                "event": "run_end",
                "kind": "run_end",
                "timestamp": chrono_now(),
                "run_id": &run_id,
                "outcome": "aborted",
                "reason": &reason_str,
                "generations_run": 0,
                "initial_sab_score": serde_json::Value::Null,
                "final_sab_score": serde_json::Value::Null,
                "sab_evaluated": false,
                "evaluation_mode": evaluation_mode,
                "duration_secs": start.elapsed().as_secs_f64(),
            });
            let result = EvolutionResult {
                generations_run: 0,
                improvements: Vec::new(),
                final_sab_score: 0.0,
                initial_sab_score: 0.0,
                total_duration: start.elapsed(),
                aborted: Some(reason_str.clone()),
                outcome: "aborted".to_string(),
                stop_reason: Some(reason_str),
                sab_evaluated: false,
                sab_scores_measured: false,
            };
            return finalize_evolution_with_run_end(repo_root, &run_end_event, result);
        }
    };

    // Sweep any orphaned runs from previous sessions (e.g. killed by signal or missing run_end)
    sweep_orphaned_runs(repo_root);

    // Spawn signal listener to trigger cooperative shutdown via crate::request_shutdown()
    let signal_handle = tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            let mut sigint = signal(SignalKind::interrupt()).ok();
            let mut sigterm = signal(SignalKind::terminate()).ok();
            tokio::select! {
                _ = async {
                    if let Some(ref mut s) = sigint {
                        s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {}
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
        crate::request_shutdown();
    });

    // Load promoted search policy if available from offline held-out replay validation
    let active_policy_file = repo_root.join(".selfware").join("active_policy.json");
    let loaded_active_policy = load_active_policy(&active_policy_file, config.population_size);
    let mut search_policy = loaded_active_policy.policy;
    let active_policy_name = loaded_active_policy.policy_name;
    let active_policy_beta = loaded_active_policy.beta;
    let active_policy_evidence_hash = loaded_active_policy.evidence_hash;
    let active_policy_fallback_reason = loaded_active_policy.fallback_reason;
    if let Some(ref reason) = active_policy_fallback_reason {
        if active_policy_file.exists() {
            log_warning(&format!("Active policy fallback: {reason}"));
        }
    }

    let sab_mode = std::env::var("SELFWARE_EVOLVE_SAB").is_ok();
    let evaluation_mode = if sab_mode { "sab" } else { "compile_test" };
    let mut initial_sab = 0.0;
    let mut sab_evaluated = false;
    let mut sab_scores_measured = false;

    macro_rules! abort_run {
        ($reason:expr, $gen_count:expr, $final_sab:expr, $hof:expr) => {{
            signal_handle.abort();
            let reason_str = $reason;
            let initial_sab_json: Option<f64> = sab_scores_measured.then_some(initial_sab);
            let final_sab_json: Option<f64> = sab_scores_measured.then_some($final_sab);
            let run_end_event = serde_json::json!({
                "event": "run_end",
                "kind": "run_end",
                "timestamp": chrono_now(),
                "run_id": &run_id,
                "outcome": "aborted",
                "reason": &reason_str,
                "generations_run": $gen_count,
                "initial_sab_score": initial_sab_json,
                "final_sab_score": final_sab_json,
                "sab_evaluated": sab_evaluated,
                "evaluation_mode": evaluation_mode,
                "duration_secs": start.elapsed().as_secs_f64(),
            });
            let result = EvolutionResult {
                generations_run: $gen_count,
                improvements: $hof,
                final_sab_score: if sab_scores_measured { $final_sab } else { 0.0 },
                initial_sab_score: if sab_scores_measured { initial_sab } else { 0.0 },
                total_duration: start.elapsed(),
                aborted: Some(reason_str),
                outcome: "aborted".to_string(),
                stop_reason: None,
                sab_evaluated,
                sab_scores_measured,
            };
            return finalize_evolution_with_run_end(repo_root, &run_end_event, result);
        }};
    }

    // Fail-closed killswitch check before starting evolution
    if let Err(err) = crate::safety::killswitch::check_killswitch(Some(repo_root)) {
        log_warning(&format!("Killswitch active: {err}; aborting evolution"));
        abort_run!(format!("killswitch active: {err}"), 0, 0.0, Vec::new());
    }

    log_event(
        repo_root,
        &serde_json::json!({
            "event": "start",
            "run_id": run_id,
            "pid": std::process::id(),
            "timestamp": chrono_now(),
            "generations": config.generations,
            "population_size": config.population_size,
            "endpoint": config.llm.endpoint,
            "model": config.llm.model,
            "negative_feedback_history": true,
            "sab_noise_margin_mode": "empirical",
            "sab_noise_margin_default": DEFAULT_SAB_NOISE_MARGIN,
            "active_policy": active_policy_name,
            "active_policy_beta": active_policy_beta,
            "active_policy_evidence_hash": active_policy_evidence_hash,
        }),
    );

    // ══════════════════════════════════════════════════════
    // MEASURE BASELINE
    // ═══════════════════════════════════════════════════════

    // Capture the revision the baseline is ABOUT TO be measured at, before the
    // measurement. The baseline build is the reference every candidate is
    // compared against, so this must name the source it was built from — not
    // whatever HEAD happens to be half an hour later when the node is written.
    // Capturing it late let a commit landing during the baseline make the
    // candidates' base differ from the measured baseline's source, with the
    // delta then attributed to the patch: the one failure mode in this file that
    // promotes a WRONG candidate rather than missing a good one. The same value
    // seeds the per-generation drift check below, so a commit during the
    // baseline now aborts the run instead of silently invalidating it.
    let baseline_base_commit = ast_tools::get_git_head_commit(repo_root);

    log_phase("Measuring baseline fitness...");
    let mut sab_config = SabConfig::default();
    if !config.llm.endpoint.is_empty() {
        sab_config.endpoint = config.llm.endpoint.clone();
    }
    if !config.llm.model.is_empty() {
        sab_config.model = config.llm.model.clone();
    }
    if let Ok(endpoint) = std::env::var("ENDPOINT") {
        sab_config.endpoint = endpoint;
    }
    if let Ok(model) = std::env::var("MODEL") {
        sab_config.model = model;
    }
    if let Ok(filter) = std::env::var("SAB_FILTER") {
        sab_config.scenario_filter = Some(
            filter
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        );
    }

    // Only run SAB baseline if explicitly requested via env var
    // (SAB runs all 12 scenarios and takes 30+ minutes). Otherwise use real
    // compile / test / fmt / clippy / binary-size metrics.
    let (
        baseline_metrics,
        mut current_baseline_sab,
        mut current_baseline_token_arms,
        mut baseline_provenance,
    ) = if sab_mode {
        let explicit_external_binary = std::env::var("SELFWARE_BINARY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from);
        let (selfware_binary, built_from_commit, provenance_verified, _sab_wt_guard) = if let Some(
            ext_bin,
        ) =
            explicit_external_binary
        {
            log_warning(&format!(
                    "External SELFWARE_BINARY override specified ({}); baseline was NOT built \
                     from baseline_base_commit shadow worktree — baseline_provenance_verified=false \
                     (any promotion to git will be refused)",
                    ext_bin.display()
                ));
            (ext_bin, false, false, None)
        } else {
            let Some(ref base_sha) = baseline_base_commit else {
                log_warning(
                    "SAB baseline requires a resolvable git HEAD (baseline_base_commit) to \
                         build a clean shadow worktree; refusing unanchored baseline",
                );
                abort_run!(
                        "baseline measurement failed: git HEAD unresolvable for SAB shadow-worktree build"
                            .to_string(),
                        0,
                        0.0,
                        Vec::new()
                    );
            };
            let wt_name = format!(
                "evolution-sab-base-{}-{}",
                std::process::id(),
                start.elapsed().as_nanos()
            );
            let sab_base_wt = match ast_tools::create_shadow_worktree_named_at(
                repo_root,
                &wt_name,
                Some(base_sha),
            ) {
                Ok(wt) => wt,
                Err(e) => {
                    log_warning(&format!(
                        "Failed to create SAB baseline shadow worktree at {base_sha}: {e}"
                    ));
                    abort_run!(
                            format!(
                                "baseline measurement failed: could not create shadow worktree at {base_sha}: {e}"
                            ),
                            0,
                            0.0,
                            Vec::new()
                        );
                }
            };
            let sab_wt_guard = WorktreeGuard::new(repo_root, sab_base_wt.clone());
            log_phase(&format!(
                "Building SAB baseline release binary from shadow worktree at {base_sha}..."
            ));
            let mut build_cmd = evolution_cargo_command();
            build_cmd
                .args(["build", "--release", "--features", "self-improvement"])
                .stdin(std::process::Stdio::null())
                .current_dir(&sab_base_wt);
            match run_cancellable_subprocess(build_cmd, std::time::Duration::from_secs(600)).await {
                Ok(o) if o.status.success() => {}
                Ok(o) => {
                    let tail = redacted_tail_lines(
                        &format!(
                            "{}\n{}",
                            String::from_utf8_lossy(&o.stdout),
                            String::from_utf8_lossy(&o.stderr)
                        ),
                        50,
                    );
                    abort_run!(
                        format!("SAB baseline release build failed at {base_sha}: {tail}"),
                        0,
                        0.0,
                        Vec::new()
                    );
                }
                Err(SubprocessError::ShutdownRequested) => {
                    signal_handle.abort();
                    log_warning(
                        "SAB baseline build interrupted by shutdown request; halting cleanly",
                    );
                    let run_end_event = serde_json::json!({
                        "event": "run_end",
                        "kind": "run_end",
                        "timestamp": chrono_now(),
                        "run_id": &run_id,
                        "outcome": "killed",
                        "reason": "shutdown requested during baseline release build",
                        "generations_run": 0,
                        "initial_sab_score": serde_json::Value::Null,
                        "final_sab_score": serde_json::Value::Null,
                        "sab_evaluated": false,
                        "evaluation_mode": evaluation_mode,
                        "duration_secs": start.elapsed().as_secs_f64(),
                    });
                    let result = EvolutionResult {
                        generations_run: 0,
                        improvements: Vec::new(),
                        final_sab_score: 0.0,
                        initial_sab_score: 0.0,
                        total_duration: start.elapsed(),
                        aborted: Some(
                            "shutdown requested during baseline release build".to_string(),
                        ),
                        outcome: "killed".to_string(),
                        stop_reason: Some("shutdown requested".to_string()),
                        sab_evaluated: false,
                        sab_scores_measured: false,
                    };
                    return finalize_evolution_with_run_end(repo_root, &run_end_event, result);
                }
                Err(e) => {
                    abort_run!(
                        format!("SAB baseline release build failed at {base_sha}: {e}"),
                        0,
                        0.0,
                        Vec::new()
                    );
                }
            }
            (
                sab_base_wt.join("target/release/selfware"),
                true,
                true,
                Some(sab_wt_guard),
            )
        };
        match fitness::run_sab(&selfware_binary, &sab_config) {
            Ok(r) => {
                sab_evaluated = true;
                sab_config.exempt_reports.push(r.report_path.clone());
                let base_arm2 = if crate::is_shutdown_requested() {
                    log_warning(
                        "Shutdown requested during SAB baseline replicate arm; skipping second baseline measurement",
                    );
                    None
                } else {
                    match fitness::run_sab(&selfware_binary, &sab_config) {
                        Ok(r2) => {
                            sab_config.exempt_reports.push(r2.report_path.clone());
                            Some(r2)
                        }
                        Err(e2) => {
                            log_warning(&format!(
                                "SAB baseline replicate arm failed; within-noise token-cut promotion will be untrusted: {e2}"
                            ));
                            None
                        }
                    }
                };
                if sab_config.exempt_reports.len() > 10 {
                    let excess = sab_config.exempt_reports.len() - 10;
                    sab_config.exempt_reports.drain(0..excess);
                }
                let (base_token_arms, base_arm2_reject) =
                    resolve_replicate_token_arms(&r, base_arm2.as_ref(), Some(&r));
                if let Some(reason) = base_arm2_reject {
                    log_warning(&format!(
                        "SAB baseline replicate arm discarded; within-noise token-cut promotion will be untrusted: {reason}"
                    ));
                }
                // SAB baseline runs `cargo build --release` without `cargo check --all-targets`,
                // so `compile_verified` remains `None` (AGENTS.md Rule 3).
                let m = build_sab_baseline_metrics(&r, config.safety.max_binary_size_mb, None);
                let prov = BaselineProvenance {
                    sab_mode: true,
                    baseline_built_from_commit: built_from_commit,
                    baseline_provenance_verified: provenance_verified,
                    baseline_binary_sha256: Some(r.binary_sha256.clone()),
                    base_commit: baseline_base_commit.clone(),
                };
                (m, Some(r), base_token_arms, prov)
            }
            Err(e) => {
                if crate::is_shutdown_requested() {
                    signal_handle.abort();
                    log_warning(
                        "Baseline measurement interrupted by shutdown request; halting cleanly",
                    );
                    let run_end_event = serde_json::json!({
                        "event": "run_end",
                        "kind": "run_end",
                        "timestamp": chrono_now(),
                        "run_id": &run_id,
                        "outcome": "killed",
                        "reason": "shutdown requested during baseline benchmark",
                        "generations_run": 0,
                        "initial_sab_score": serde_json::Value::Null,
                        "final_sab_score": serde_json::Value::Null,
                        "sab_evaluated": false,
                        "evaluation_mode": evaluation_mode,
                        "duration_secs": start.elapsed().as_secs_f64(),
                    });
                    let result = EvolutionResult {
                        generations_run: 0,
                        improvements: Vec::new(),
                        final_sab_score: 0.0,
                        initial_sab_score: 0.0,
                        total_duration: start.elapsed(),
                        aborted: Some("shutdown requested during baseline benchmark".to_string()),
                        outcome: "killed".to_string(),
                        stop_reason: Some("shutdown requested".to_string()),
                        sab_evaluated: false,
                        sab_scores_measured: false,
                    };
                    return finalize_evolution_with_run_end(repo_root, &run_end_event, result);
                }
                log_warning(&format!(
                    "SAB baseline failed ({e}); refusing to evolve against an unmeasured baseline"
                ));
                abort_run!(
                    format!(
                        "baseline measurement failed: {e}. Promotion needs a real baseline \
                         to compare against; scoring candidates against a placeholder \
                         cannot show improvement."
                    ),
                    0,
                    0.0,
                    Vec::new()
                );
            }
        }
    } else {
        log_phase("Using compile+test fitness (set SELFWARE_EVOLVE_SAB=1 for full SAB)");
        // Measure baseline on a clean shadow worktree branched from baseline_base_commit so
        // baseline and candidate mutations are evaluated against the exact same committed tree state.
        let wt_name = format!(
            "evolution-base-{}-{}",
            std::process::id(),
            start.elapsed().as_nanos()
        );
        let baseline_worktree = baseline_base_commit.as_deref().and_then(|base_sha| {
            ast_tools::create_shadow_worktree_named_at(repo_root, &wt_name, Some(base_sha)).ok()
        });
        let _guard = baseline_worktree
            .as_ref()
            .map(|w| WorktreeGuard::new(repo_root, w.clone()));
        let baseline_path = baseline_worktree.as_deref().unwrap_or(repo_root);

        match measure_compile_test_baseline(baseline_path, EVOLVE_FEATURES, DEFAULT_TIMEOUT_SECS)
            .await
        {
            Ok(mut m) => {
                m.max_binary_size_mb = config.safety.max_binary_size_mb;
                let base_bin_sha =
                    fitness::sha256_of(&baseline_path.join("target/release/selfware")).ok();
                let prov = compile_test_baseline_provenance(
                    baseline_base_commit.as_deref(),
                    baseline_worktree.is_some(),
                    base_bin_sha,
                );
                (m, None, Vec::new(), prov)
            }
            Err(e) => {
                if crate::is_shutdown_requested() || e.contains("shutdown requested") {
                    signal_handle.abort();
                    log_warning(
                        "Baseline measurement interrupted by shutdown request; halting cleanly",
                    );
                    let run_end_event = serde_json::json!({
                        "event": "run_end",
                        "kind": "run_end",
                        "timestamp": chrono_now(),
                        "run_id": &run_id,
                        "outcome": "killed",
                        "reason": "shutdown requested during baseline benchmark",
                        "generations_run": 0,
                        "initial_sab_score": serde_json::Value::Null,
                        "final_sab_score": serde_json::Value::Null,
                        "sab_evaluated": false,
                        "evaluation_mode": evaluation_mode,
                        "duration_secs": start.elapsed().as_secs_f64(),
                    });
                    let result = EvolutionResult {
                        generations_run: 0,
                        improvements: Vec::new(),
                        final_sab_score: 0.0,
                        initial_sab_score: 0.0,
                        total_duration: start.elapsed(),
                        aborted: Some("shutdown requested during baseline benchmark".to_string()),
                        outcome: "killed".to_string(),
                        stop_reason: Some("shutdown requested".to_string()),
                        sab_evaluated: false,
                        sab_scores_measured: false,
                    };
                    return finalize_evolution_with_run_end(repo_root, &run_end_event, result);
                }
                log_warning(&format!(
                    "Compile/test baseline failed ({e}); refusing to evolve against an \
                      unmeasured baseline"
                ));
                abort_run!(
                    format!(
                        "baseline measurement failed: {e}. Promotion needs a real baseline \
                         to compare against; scoring candidates against a placeholder \
                         cannot show improvement."
                    ),
                    0,
                    0.0,
                    Vec::new()
                );
            }
        }
    };

    initial_sab = baseline_metrics.sab_score;
    sab_scores_measured = true;
    let mut current_baseline_metrics = baseline_metrics;

    log_baseline(&current_baseline_metrics, sab_mode && sab_evaluated);

    if !sab_mode && current_baseline_metrics.sab_score >= 100.0 {
        log_phase("  ℹ Baseline compile+test suite is 100% green. Without SELFWARE_EVOLVE_SAB=1, fitness scores are capped at 100.0 with unmeasured tokens. Evolution will operate in tree data-collection mode for offline Dream-RSI policy replay.");
    }

    let initial_baseline_composite = config.fitness_weights.composite(&current_baseline_metrics);
    log_event(
        repo_root,
        &serde_json::json!({
            "event": "baseline",
            "timestamp": chrono_now(),
            "run_id": &run_id,
            "sab_score": current_baseline_metrics.sab_score,
            "composite": initial_baseline_composite,
            "mode": if sab_mode { "sab" } else { "compile_test" },
        }),
    );
    let baseline_tree_id = {
        let mut git_cmd = evolution_git_command(repo_root);
        git_cmd
            .env_remove("GIT_INDEX_FILE")
            .args(["rev-parse", "HEAD^{tree}"])
            .current_dir(repo_root)
            .output()
            .ok()
            .and_then(|o| {
                if o.status.success() {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if !s.is_empty() {
                        Some(s)
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
    };
    let baseline_node = AttemptNode {
        id: "att-baseline".to_string(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".to_string(),
        hypothesis_id: "baseline".to_string(),
        description: "Initial baseline capability measurement".to_string(),
        diff_sha256: compute_sha256(b""),
        patch: None,
        sab_report_path: current_baseline_sab.as_ref().map(|r| r.report_path.clone()),
        metrics: Some(current_baseline_metrics.clone()),
        composite_score: Some(initial_baseline_composite),
        tokens_used: current_baseline_metrics.tokens_used,
        wall_time_ms: 0,
        status: AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: baseline_provenance.baseline_binary_sha256.clone(),
        base_commit: baseline_base_commit.clone(),
        committed_commit: None,
        action_type: None,
        git_tree_id: baseline_tree_id,
        created_at: chrono_now(),
    };
    if let Err(err) = log_and_append_attempt(&attempts_file, &baseline_node, repo_root, 0, start) {
        abort_run!(
            format!("initial baseline logging failed: {err}"),
            0,
            current_baseline_metrics.sab_score,
            Vec::new()
        );
    }
    let mut active_parent_id: Option<String> = Some(baseline_node.id.clone());
    let mut policy_stopped_reason: Option<String> = None;
    // Generations since the last committed improvement. Fed by both the
    // empty-generation path and the all-rejected path, so the two ways a
    // generation can produce nothing share one breaker.
    let mut consecutive_barren_generations: usize = 0;
    let barren_limit = barren_generations_limit();
    // Same revision the baseline was measured at (not a fresh HEAD read): the
    // drift check must flag a commit that landed during the baseline itself.
    let mut expected_head_commit = baseline_base_commit;

    // ═══════════════════════════════════════════════════════
    // MAIN EVOLUTIONARY LOOP
    // ═══════════════════════════════════════════════════════

    loop {
        if crate::is_shutdown_requested() {
            log_warning("Shutdown requested; halting evolutionary loop cleanly");
            break;
        }
        generation += 1;
        if config.generations > 0 && generation > config.generations {
            break;
        }

        // Check for early HEAD drift before running expensive evaluations
        if let Some(ref expected) = expected_head_commit {
            let actual_head = ast_tools::get_git_head_commit(repo_root);
            if let Some(ref actual) = actual_head {
                if actual != expected {
                    log_warning(&format!(
                        "HEAD drift detected at generation {generation}: expected HEAD {expected}, but repo HEAD is {actual} (concurrent commit detected); aborting run early"
                    ));
                    abort_run!(
                        format!("HEAD drift detected: expected {expected}, actual {actual}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
            }
        }

        // Check fail-closed killswitch at each generation start
        if let Err(err) = crate::safety::killswitch::check_killswitch(Some(repo_root)) {
            log_warning(&format!(
                "Killswitch active at generation {generation}: {err}; halting evolution"
            ));
            abort_run!(
                format!("killswitch tripped at generation {generation}: {err}"),
                generation.saturating_sub(1),
                current_baseline_metrics.sab_score,
                hall_of_fame
            );
        }

        log_generation_start(generation);
        let gen_start = Instant::now();
        log_event(
            repo_root,
            &serde_json::json!({
                "event": "generation_start",
                "timestamp": chrono_now(),
                "generation": generation,
            }),
        );

        // ─── Step 0: Consult active search policy ───
        let policy_decision = decide_next_search_action(
            &mut *search_policy,
            &attempts_file,
            initial_baseline_composite,
            config.population_size,
            generation,
            active_policy_beta,
        );

        let mut active_actions = match policy_decision {
            PolicyDecision::Stop { reason } => {
                log_phase(&format!(
                    "🛑 Active search policy '{}' terminated search: {reason}",
                    search_policy.name()
                ));
                log_event(
                    repo_root,
                    &serde_json::json!({
                        "event": "policy_stop",
                        "policy": search_policy.name(),
                        "reason": &reason,
                        "generation": generation,
                        "timestamp": chrono_now(),
                    }),
                );
                policy_stopped_reason = Some(reason);
                break;
            }
            PolicyDecision::SelectBatch(actions) => {
                if actions.is_empty() {
                    log_phase(&format!(
                        "🛑 Active search policy '{}' returned empty action batch; terminating search",
                        search_policy.name()
                    ));
                    policy_stopped_reason =
                        Some("Empty action batch returned by policy".to_string());
                    break;
                }
                actions
            }
        };

        if active_actions.len() > config.population_size {
            log_phase(&format!(
                "Search policy proposed {} actions; capping to population_size {}",
                active_actions.len(),
                config.population_size
            ));
            active_actions.truncate(config.population_size);
        }

        // ─── Step 1: Capture telemetry (sensory data for the agent) ───
        let telemetry_snapshot = telemetry::capture(repo_root, "sab_full").ok();
        let telemetry_prompt = telemetry_snapshot
            .as_ref()
            .map(telemetry::to_agent_prompt)
            .unwrap_or_default();

        // Concise structured failure history (Promptbreeder / AlphaEvolve):
        // Tell the model what failed recently so it does not loop on the same target.
        let history_prompt = format_recent_failure_history(&attempts_file, 5);

        // ─── Step 2: Generate hypotheses via agent swarm (1 per active action) ───
        let llm_start = Instant::now();
        let mut hypotheses_with_actions = Vec::new();
        const MAX_EMPTY_LLM_RETRIES: usize = 3;

        for retry_idx in 0..MAX_EMPTY_LLM_RETRIES {
            if crate::is_shutdown_requested() {
                break;
            }
            if retry_idx > 0 {
                log_warning(&format!(
                    "No valid hypotheses generated, retrying generation {generation} (attempt {}/{MAX_EMPTY_LLM_RETRIES})...",
                    retry_idx + 1
                ));
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }

            for (action_idx, action) in active_actions.iter().enumerate() {
                if crate::is_shutdown_requested() {
                    break;
                }
                let (h_parent_id_str, h_branch_id, h_action_type) =
                    resolve_action_dispatch(action, active_parent_id.as_deref(), &baseline_node.id);
                let h_parent_id = Some(h_parent_id_str.clone());

                // Restore parent/root worktree to inspect exact source state.
                // Read root context from the latest active incumbent/baseline checkout used for testing.
                // Restoration errors produce a recorded failure instead of silently falling back to repo_root.
                let system_prompt_for_budget =
                    if super::micro_mode::is_micro_model(&config.llm.model) {
                        super::micro_mode::build_micro_system_prompt(1)
                    } else {
                        build_system_prompt(1)
                    };
                let (source_read, parent_context, temp_worktree) = match action {
                    LegalAction::RefineFrontier { parent_id, .. } => {
                        let worktree = match ast_tools::create_shadow_worktree_for_parent(
                            repo_root,
                            &attempts_file,
                            Some(parent_id),
                        ) {
                            Ok(w) => w,
                            Err(e) => {
                                log_warning(&format!(
                                    "Refinement worktree restoration failed for parent '{parent_id}': {e}"
                                ));
                                let node = AttemptNode {
                                    id: format!(
                                        "att-g{generation}-r{retry_idx}-refine-restoration-fail-{action_idx}"
                                    ),
                                    parent_id: Some(parent_id.clone()),
                                    generation,
                                    branch_id: h_branch_id.clone(),
                                    hypothesis_id: format!("hyp-r{retry_idx}-restore-fail-{action_idx}"),
                                    description: format!(
                                        "Refinement restoration failed for parent {parent_id}"
                                    ),
                                    diff_sha256: compute_sha256(b""),
                                    patch: None,
                                    sab_report_path: None,
                                    metrics: None,
                                    composite_score: None,
                                    tokens_used: None,
                                    wall_time_ms: 0,
                                    status: AttemptStatus::InternalError,
                                    failure_class: Some(FailureClass::EnvironmentError),
                                    failure_reason: Some(format!(
                                        "Refinement worktree restoration failed: {e}"
                                    )),
                                    output_tail: None,
                                    binary_sha256: None,
                                    base_commit: resolve_attempt_base_commit(
                                        &attempts_file,
                                        Some(parent_id),
                                        repo_root,
                                    ),
                                    committed_commit: None,
                                    action_type: Some(ActionType::RefineFrontier),
                                    git_tree_id: None,
                                    created_at: chrono_now(),
                                };
                                total_infrastructure_failures += 1;
                                if let Err(err) = log_and_append_attempt(
                                    &attempts_file,
                                    &node,
                                    repo_root,
                                    generation,
                                    gen_start,
                                ) {
                                    abort_run!(
                                        format!("attempt logging failed: {err}"),
                                        generation.saturating_sub(1),
                                        current_baseline_metrics.sab_score,
                                        hall_of_fame
                                    );
                                }
                                continue;
                            }
                        };
                        let parent_info =
                            format_parent_refinement_context(&attempts_file, parent_id);
                        let source = read_mutation_targets_fitting_prompt(
                            &config.mutation_targets,
                            &worktree,
                            &config.llm,
                            &system_prompt_for_budget,
                            |ctx| {
                                build_action_user_prompt(
                                    &telemetry_prompt,
                                    &history_prompt,
                                    ctx,
                                    &parent_info,
                                )
                            },
                        );
                        (source, parent_info, Some(worktree))
                    }
                    LegalAction::OpenRoot { .. } => {
                        let worktree = match ast_tools::create_shadow_worktree_for_parent(
                            repo_root,
                            &attempts_file,
                            Some(&h_parent_id_str),
                        ) {
                            Ok(w) => w,
                            Err(e) => {
                                log_warning(&format!(
                                    "Root worktree restoration failed for parent '{h_parent_id_str}': {e}"
                                ));
                                let node = AttemptNode {
                                    id: format!(
                                        "att-g{generation}-r{retry_idx}-root-restoration-fail-{action_idx}"
                                    ),
                                    parent_id: Some(h_parent_id_str.clone()),
                                    generation,
                                    branch_id: h_branch_id.clone(),
                                    hypothesis_id: format!("hyp-r{retry_idx}-root-restore-fail-{action_idx}"),
                                    description: format!(
                                        "Root worktree restoration failed for parent '{h_parent_id_str}'"
                                    ),
                                    diff_sha256: compute_sha256(b""),
                                    patch: None,
                                    sab_report_path: None,
                                    metrics: None,
                                    composite_score: None,
                                    tokens_used: None,
                                    wall_time_ms: 0,
                                    status: AttemptStatus::InternalError,
                                    failure_class: Some(FailureClass::EnvironmentError),
                                    failure_reason: Some(format!(
                                        "Root worktree restoration failed: {e}"
                                    )),
                                    output_tail: None,
                                    binary_sha256: None,
                                    base_commit: resolve_attempt_base_commit(
                                        &attempts_file,
                                        Some(&h_parent_id_str),
                                        repo_root,
                                    ),
                                    committed_commit: None,
                                    action_type: Some(ActionType::OpenRoot),
                                    git_tree_id: None,
                                    created_at: chrono_now(),
                                };
                                total_infrastructure_failures += 1;
                                if let Err(err) = log_and_append_attempt(
                                    &attempts_file,
                                    &node,
                                    repo_root,
                                    generation,
                                    gen_start,
                                ) {
                                    abort_run!(
                                        format!("attempt logging failed: {err}"),
                                        generation.saturating_sub(1),
                                        current_baseline_metrics.sab_score,
                                        hall_of_fame
                                    );
                                }
                                continue;
                            }
                        };
                        let source = read_mutation_targets_fitting_prompt(
                            &config.mutation_targets,
                            &worktree,
                            &config.llm,
                            &system_prompt_for_budget,
                            |ctx| {
                                build_action_user_prompt(
                                    &telemetry_prompt,
                                    &history_prompt,
                                    ctx,
                                    "",
                                )
                            },
                        );
                        (source, String::new(), Some(worktree))
                    }
                };

                // RAII: cleans the inspection worktree on an early `continue` and on
                // panic unwind. The manual cleanup this replaces ran only on
                // the straight-line path, so a panic here leaked worktrees
                // under `.worktrees/` — the same failure the evaluation path's
                // WorktreeGuard exists to prevent.
                let _temp_worktree_guard = temp_worktree
                    .as_ref()
                    .map(|w| WorktreeGuard::new(repo_root, w.clone()));
                let source_dir = temp_worktree.as_deref().unwrap_or(repo_root);
                let incomplete_targets = source_read.incomplete_targets();
                let hyp = generate_single_action_hypothesis(
                    &config,
                    &telemetry_prompt,
                    &history_prompt,
                    &source_read.context,
                    &incomplete_targets,
                    &parent_context,
                    source_dir,
                )
                .await;

                if let Some(mut h) = hyp {
                    h.id = format!("g{}-hyp{}", generation, action_idx);
                    hypotheses_with_actions.push((h, h_parent_id, h_branch_id, h_action_type));
                }
            }

            if !hypotheses_with_actions.is_empty() {
                break;
            }
        }

        log_event(
            repo_root,
            &serde_json::json!({
                "event": "hypotheses_generated",
                "timestamp": chrono_now(),
                "generation": generation,
                "count": hypotheses_with_actions.len(),
                "descriptions": hypotheses_with_actions.iter().map(|(h, _, _, _)| &h.description).collect::<Vec<_>>(),
                "llm_duration_secs": llm_start.elapsed().as_secs_f64(),
            }),
        );

        if hypotheses_with_actions.is_empty() {
            log_warning(
                "No valid hypotheses generated after retries, continuing to next generation",
            );
            consecutive_barren_generations += 1;
            if barren_limit > 0 && consecutive_barren_generations >= barren_limit {
                let reason = barren_stop_reason(consecutive_barren_generations);
                log_warning(&format!(
                    "{reason}; stopping early instead of cycling ({} changes this, 0 disables)",
                    BARREN_GENERATIONS_ENV
                ));
                policy_stopped_reason = Some(reason);
                break;
            }
            continue;
        }

        // ─── Step 3: Safety & duplicate filter ───
        // Gate on the paths the patch ACTUALLY edits, not the LLM-declared
        // target_files metadata (free-form JSON, never cross-checked — an
        // empty array passed trivially). See hypothesis_touches_protected.
        // Also detect and reject duplicate patches matching previously failed diffs.
        let prior_failed_diffs = load_failed_diff_shas(&attempts_file);
        let mut valid = Vec::new();
        for (h, h_parent_id, h_branch_id, h_action_type) in hypotheses_with_actions {
            let diff_sha256 = compute_sha256(h.patch.as_bytes());
            if let Some(reason) = hypothesis_safety_rejection(&h, Some(&config.mutation_targets)) {
                log_warning(&format!(
                    "Hypothesis '{}' rejected by safety/target gate: {}",
                    h.id, reason
                ));
                let node = AttemptNode {
                    id: format!("att-g{}-{}", generation, h.id),
                    parent_id: h_parent_id.clone(),
                    generation,
                    branch_id: h_branch_id.clone(),
                    hypothesis_id: h.id.clone(),
                    description: h.description.clone(),
                    diff_sha256,
                    patch: Some(h.patch.clone()),
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: 0,
                    status: AttemptStatus::SafetyRejected,
                    failure_class: Some(FailureClass::SafetyViolation),
                    failure_reason: Some(reason),
                    output_tail: None,
                    binary_sha256: None,
                    base_commit: None,
                    committed_commit: None,
                    action_type: Some(h_action_type),
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                continue;
            }

            if prior_failed_diffs.contains(&diff_sha256) {
                log_warning(&format!(
                    "Hypothesis '{}' matches previously failed patch diff (sha256: {}), rejected as duplicate",
                    h.id, diff_sha256
                ));
                let node = AttemptNode {
                    id: format!("att-g{}-{}", generation, h.id),
                    parent_id: h_parent_id.clone(),
                    generation,
                    branch_id: h_branch_id.clone(),
                    hypothesis_id: h.id.clone(),
                    description: h.description.clone(),
                    diff_sha256: diff_sha256.clone(),
                    patch: Some(h.patch.clone()),
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: 0,
                    status: AttemptStatus::DuplicateRejected,
                    failure_class: Some(FailureClass::Unclassified),
                    failure_reason: Some(format!(
                        "Duplicate of previously failed patch diff (sha256: {})",
                        diff_sha256
                    )),
                    output_tail: None,
                    binary_sha256: None,
                    base_commit: None,
                    committed_commit: None,
                    action_type: Some(h_action_type),
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                continue;
            }

            valid.push((h, h_parent_id, h_branch_id, h_action_type));
        }

        if valid.is_empty() {
            log_warning("All hypotheses rejected by safety/duplicate filter");
            // Backoff to avoid 100% CPU busy-loop.
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        }

        log_phase(&format!("Evaluating {} hypotheses...", valid.len()));

        // ─── Step 3.5: Control anchor check (verify sandbox viability) ───
        // Before running mutant evaluations, verify that an unpatched worktree
        // compiles and passes tests cleanly. If the clean sandbox fails, the
        // build harness or environment is compromised (e.g. toolchain, port lock, resource exhaustion).
        // Aborting the generation prevents misclassifying harness failures as mutant slips.
        let control_start = Instant::now();
        let control_base_commit = ast_tools::get_git_head_commit(repo_root);
        let control_worktree = match ast_tools::create_shadow_worktree(repo_root) {
            Ok(w) => w,
            Err(e) => {
                log_warning(&format!(
                    "Control worktree creation failed: {e}; aborting generation {generation}"
                ));
                let node = AttemptNode {
                    id: format!("att-g{}-control", generation),
                    parent_id: active_parent_id.clone(),
                    generation,
                    branch_id: "control".to_string(),
                    hypothesis_id: "control".to_string(),
                    description: "Unpatched control anchor".to_string(),
                    diff_sha256: compute_sha256(b""),
                    patch: None,
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: control_start.elapsed().as_millis() as u64,
                    status: AttemptStatus::InternalError,
                    failure_class: Some(FailureClass::EnvironmentError),
                    failure_reason: Some(format!("Control worktree failed: {e}")),
                    output_tail: None,
                    binary_sha256: None,
                    base_commit: control_base_commit.clone(),
                    committed_commit: None,
                    action_type: None,
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed during control failure: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                continue;
            }
        };
        let _ctrl_guard = WorktreeGuard::new(repo_root, control_worktree.clone());

        let mut ctrl_check_cmd = evolution_cargo_command();
        ctrl_check_cmd
            .arg("check")
            .arg("--all-targets")
            .arg("--features")
            .arg(features_arg(EVOLVE_FEATURES))
            .env("CARGO_TARGET_DIR", evolution_target_dir(repo_root))
            .stdin(std::process::Stdio::null())
            .current_dir(&control_worktree);
        let ctrl_check = run_cancellable_subprocess(
            ctrl_check_cmd,
            std::time::Duration::from_secs(DEFAULT_TIMEOUT_SECS as u64),
        )
        .await;
        if matches!(&ctrl_check, Err(SubprocessError::ShutdownRequested)) {
            log_warning("Shutdown requested during control check; halting evolution cleanly");
            break;
        }
        let ctrl_check_failed = match &ctrl_check {
            Ok(o) => !o.status.success(),
            Err(_) => true,
        };

        if ctrl_check_failed {
            let tail = ctrl_check.ok().map(|o| {
                redacted_tail_lines(
                    &format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    ),
                    50,
                )
            });
            log_warning(&format!(
                "Sandbox control compile check failed at generation {generation}; skipping mutant evaluations"
            ));
            let node = AttemptNode {
                id: format!("att-g{}-control", generation),
                parent_id: active_parent_id.clone(),
                generation,
                branch_id: "control".to_string(),
                hypothesis_id: "control".to_string(),
                description: "Unpatched control anchor compile check".to_string(),
                diff_sha256: compute_sha256(b""),
                patch: None,
                sab_report_path: None,
                metrics: None,
                composite_score: None,
                tokens_used: None,
                wall_time_ms: control_start.elapsed().as_millis() as u64,
                status: AttemptStatus::InternalError,
                failure_class: Some(FailureClass::EnvironmentError),
                failure_reason: Some("Control compile check failed in clean worktree".to_string()),
                output_tail: tail,
                binary_sha256: None,
                base_commit: control_base_commit.clone(),
                committed_commit: None,
                action_type: None,
                git_tree_id: None,
                created_at: chrono_now(),
            };
            if let Err(err) =
                log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
            {
                abort_run!(
                    format!("attempt logging failed during control failure: {err}"),
                    generation.saturating_sub(1),
                    current_baseline_metrics.sab_score,
                    hall_of_fame
                );
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        }

        let mut ctrl_test_cmd = evolution_cargo_command();
        ctrl_test_cmd
            .arg("test")
            .arg("--lib")
            .arg("--features")
            .arg(features_arg(EVOLVE_FEATURES))
            .env("CARGO_TARGET_DIR", evolution_target_dir(repo_root))
            .stdin(std::process::Stdio::null())
            .current_dir(&control_worktree);
        let ctrl_test = run_cancellable_subprocess(
            ctrl_test_cmd,
            std::time::Duration::from_secs(DEFAULT_TIMEOUT_SECS as u64),
        )
        .await;
        if matches!(&ctrl_test, Err(SubprocessError::ShutdownRequested)) {
            log_warning("Shutdown requested during control test; halting evolution cleanly");
            break;
        }
        let ctrl_test_passed = match &ctrl_test {
            Ok(o) => matches!(verified_passing_test_summary(o), Ok((_, total)) if total > 0),
            Err(_) => false,
        };

        if !ctrl_test_passed {
            let tail = ctrl_test.ok().map(|o| {
                redacted_tail_lines(
                    &format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    ),
                    50,
                )
            });
            log_warning(&format!(
                "Sandbox control test failed or missing summary at generation {generation}; skipping mutant evaluations"
            ));
            let node = AttemptNode {
                id: format!("att-g{}-control", generation),
                parent_id: active_parent_id.clone(),
                generation,
                branch_id: "control".to_string(),
                hypothesis_id: "control".to_string(),
                description: "Unpatched control anchor test suite".to_string(),
                diff_sha256: compute_sha256(b""),
                patch: None,
                sab_report_path: None,
                metrics: None,
                composite_score: None,
                tokens_used: None,
                wall_time_ms: control_start.elapsed().as_millis() as u64,
                status: AttemptStatus::InternalError,
                failure_class: Some(FailureClass::EnvironmentError),
                failure_reason: Some(
                    "Control test suite failed, executed 0 tests, or had no summary in clean worktree"
                        .to_string(),
                ),
                output_tail: tail,
                binary_sha256: None,
                base_commit: control_base_commit,
                committed_commit: None,
                action_type: None,
                git_tree_id: None,
                created_at: chrono_now(),
            };
            if let Err(err) =
                log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
            {
                abort_run!(
                    format!("attempt logging failed during control failure: {err}"),
                    generation.saturating_sub(1),
                    current_baseline_metrics.sab_score,
                    hall_of_fame
                );
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        }
        drop(_ctrl_guard);

        // ─── Step 4: Evaluate each hypothesis (apply → check → test) ───
        let sab_available =
            sab_config.runner_script.exists() && std::env::var("SELFWARE_EVOLVE_SAB").is_ok();
        let mut evaluated_candidates: Vec<EvaluatedCandidate> = Vec::new();

        for (hypothesis, hyp_parent_id, hyp_branch_id, hyp_action_type) in &valid {
            if crate::is_shutdown_requested() {
                log_warning("Shutdown requested; halting candidate evaluations cleanly");
                break;
            }
            let attempt_start = Instant::now();
            let attempt_id = format!("att-g{}-{}", generation, hypothesis.id);
            let attempt_base_commit =
                resolve_attempt_base_commit(&attempts_file, hyp_parent_id.as_deref(), repo_root);
            let raw_diff_sha256 = compute_sha256(hypothesis.patch.as_bytes());

            let make_cancelled_node = |phase: &str| AttemptNode {
                id: attempt_id.clone(),
                parent_id: hyp_parent_id.clone(),
                generation,
                branch_id: hyp_branch_id.clone(),
                hypothesis_id: hypothesis.id.clone(),
                description: hypothesis.description.clone(),
                diff_sha256: raw_diff_sha256.clone(),
                patch: Some(hypothesis.patch.clone()),
                sab_report_path: None,
                metrics: None,
                composite_score: None,
                tokens_used: None,
                wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                status: AttemptStatus::Cancelled,
                failure_class: Some(FailureClass::EnvironmentError),
                failure_reason: Some(format!(
                    "Candidate evaluation cancelled by shutdown during {phase}"
                )),
                output_tail: None,
                binary_sha256: None,
                base_commit: attempt_base_commit.clone(),
                committed_commit: None,
                action_type: Some(*hyp_action_type),
                git_tree_id: None,
                created_at: chrono_now(),
            };

            log_phase(&format!(
                "  Testing '{}' [{}]...",
                hypothesis.description, hypothesis.id
            ));
            total_candidates_attempted += 1;

            // Create worktree restored to the selected parent's exact source state.
            // The guard removes it on EVERY exit path from this iteration.
            let worktree = match ast_tools::create_shadow_worktree_for_parent(
                repo_root,
                &attempts_file,
                hyp_parent_id.as_deref(),
            ) {
                Ok(w) => w,
                Err(e) => {
                    log_warning(&format!("  Worktree failed: {}", e));
                    total_infrastructure_failures += 1;
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: raw_diff_sha256.clone(),
                        patch: Some(hypothesis.patch.clone()),
                        sab_report_path: None,
                        metrics: None,
                        composite_score: None,
                        tokens_used: None,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: AttemptStatus::InternalError,
                        failure_class: Some(FailureClass::EnvironmentError),
                        failure_reason: Some(format!("Worktree creation failed: {e}")),
                        output_tail: None,
                        binary_sha256: None,
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }
            };
            let _worktree_guard = WorktreeGuard::new(repo_root, worktree.clone());
            total_candidates_evaluated += 1;

            let parent_dirty_paths = match worktree_dirty_and_untracked_paths(&worktree) {
                Ok(paths) => paths,
                Err(e) => {
                    log_warning(&format!(
                        "  Failed to inspect restored worktree status: {e}"
                    ));
                    total_infrastructure_failures += 1;
                    total_candidates_evaluated = total_candidates_evaluated.saturating_sub(1);
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: raw_diff_sha256.clone(),
                        patch: Some(hypothesis.patch.clone()),
                        sab_report_path: None,
                        metrics: None,
                        composite_score: None,
                        tokens_used: None,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: AttemptStatus::InternalError,
                        failure_class: Some(FailureClass::EnvironmentError),
                        failure_reason: Some(format!(
                            "Failed to inspect restored worktree status: {e}"
                        )),
                        output_tail: None,
                        binary_sha256: None,
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }
            };

            // Apply edits (search-and-replace or unified diff), enforcing both
            // PROTECTED_PATHS and configured MutationTargets allowlist.
            if !apply_patch_to_worktree_with_targets(
                &worktree,
                &hypothesis.patch,
                Some(&config.mutation_targets),
            ) {
                log_frost(generation, &format!("Patch failed: {}", hypothesis.id));
                let node = AttemptNode {
                    id: attempt_id.clone(),
                    parent_id: hyp_parent_id.clone(),
                    generation,
                    branch_id: hyp_branch_id.clone(),
                    hypothesis_id: hypothesis.id.clone(),
                    description: hypothesis.description.clone(),
                    diff_sha256: raw_diff_sha256.clone(),
                    patch: Some(hypothesis.patch.clone()),
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                    status: AttemptStatus::PatchFailed,
                    failure_class: Some(FailureClass::Unclassified),
                    failure_reason: Some("Patch failed to apply cleanly".into()),
                    output_tail: None,
                    binary_sha256: None,
                    base_commit: attempt_base_commit.clone(),
                    committed_commit: None,
                    action_type: Some(*hyp_action_type),
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                continue;
            }

            let hyp_edited_paths = patch_edited_paths(&hypothesis.patch);
            let mut attempt_target_paths: Vec<PathBuf> = Vec::new();
            for p in parent_dirty_paths
                .iter()
                .chain(hyp_edited_paths.iter())
                .map(|p| normalize_rel_worktree_path(p))
            {
                if !attempt_target_paths.contains(&p) {
                    attempt_target_paths.push(p);
                }
            }

            // Format FIRST — run `rustfmt` ONLY on the mutated `.rs` target file(s)
            // (never whole-tree `cargo fmt`, which could rewrite unrelated out-of-target
            // files and distort evaluation scores before promotion allowlist rejection).
            let rustfmt_targets: Vec<PathBuf> = hyp_edited_paths
                .iter()
                .map(|p| normalize_rel_worktree_path(p))
                .filter(|p| {
                    p.extension().is_some_and(|e| e == "rs")
                        && contained_nonsymlink_path(&worktree, p)
                            .is_some_and(|full| full.is_file())
                })
                .collect();
            let mut rustfmt_verified: Option<bool> = None;
            if !rustfmt_targets.is_empty() {
                let edition = detect_worktree_rust_edition(&worktree);
                match format_rustfmt_targets_via_stdin(
                    &worktree,
                    &rustfmt_targets,
                    edition,
                    std::time::Duration::from_secs(120),
                )
                .await
                {
                    Ok(_) => {
                        rustfmt_verified = Some(true);
                    }
                    Err(RustfmtTargetsError::ShutdownRequested) => {
                        log_warning(
                            "Shutdown requested during candidate fmt auto-fix; halting cleanly",
                        );
                        let node = make_cancelled_node("fmt fix");
                        if let Err(err) = log_and_append_attempt(
                            &attempts_file,
                            &node,
                            repo_root,
                            generation,
                            gen_start,
                        ) {
                            abort_run!(
                                format!("attempt logging failed during shutdown: {err}"),
                                generation.saturating_sub(1),
                                current_baseline_metrics.sab_score,
                                hall_of_fame
                            );
                        }
                        break;
                    }
                    Err(RustfmtTargetsError::Failed(fmt_tail)) => {
                        log_frost(generation, &format!("rustfmt failed: {}", hypothesis.id));
                        let node = AttemptNode {
                            id: attempt_id.clone(),
                            parent_id: hyp_parent_id.clone(),
                            generation,
                            branch_id: hyp_branch_id.clone(),
                            hypothesis_id: hypothesis.id.clone(),
                            description: hypothesis.description.clone(),
                            diff_sha256: raw_diff_sha256.clone(),
                            patch: Some(hypothesis.patch.clone()),
                            sab_report_path: None,
                            metrics: None,
                            composite_score: None,
                            tokens_used: None,
                            wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                            status: AttemptStatus::FormatFailed,
                            failure_class: Some(FailureClass::RepairableSyntax),
                            failure_reason: Some("rustfmt failed".into()),
                            output_tail: Some(fmt_tail),
                            binary_sha256: None,
                            base_commit: attempt_base_commit.clone(),
                            committed_commit: None,
                            action_type: Some(*hyp_action_type),
                            git_tree_id: None,
                            created_at: chrono_now(),
                        };
                        if let Err(err) = log_and_append_attempt(
                            &attempts_file,
                            &node,
                            repo_root,
                            generation,
                            gen_start,
                        ) {
                            abort_run!(
                                format!("attempt logging failed: {err}"),
                                generation.saturating_sub(1),
                                current_baseline_metrics.sab_score,
                                hall_of_fame
                            );
                        }
                        continue;
                    }
                }
            }

            // Fail closed BEFORE compiling/evaluating if any unexpected dirty or
            // untracked file outside the declared mutation targets exists in the worktree.
            if let Err(scope_err) = verify_worktree_dirty_within_targets(
                &worktree,
                &attempt_target_paths,
                Some(&config.mutation_targets),
            ) {
                log_frost(
                    generation,
                    &format!("Out-of-target worktree change rejected: {scope_err}"),
                );
                let node = AttemptNode {
                    id: attempt_id.clone(),
                    parent_id: hyp_parent_id.clone(),
                    generation,
                    branch_id: hyp_branch_id.clone(),
                    hypothesis_id: hypothesis.id.clone(),
                    description: hypothesis.description.clone(),
                    diff_sha256: raw_diff_sha256.clone(),
                    patch: Some(hypothesis.patch.clone()),
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                    status: AttemptStatus::PatchFailed,
                    failure_class: Some(FailureClass::Unclassified),
                    failure_reason: Some(scope_err),
                    output_tail: None,
                    binary_sha256: None,
                    base_commit: attempt_base_commit.clone(),
                    committed_commit: None,
                    action_type: Some(*hyp_action_type),
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                continue;
            }

            // Compile check
            let mut check_cmd = evolution_cargo_command();
            check_cmd
                .arg("check")
                .arg("--all-targets")
                .arg("--features")
                .arg(features_arg(EVOLVE_FEATURES))
                .env("CARGO_TARGET_DIR", evolution_target_dir(repo_root))
                .stdin(std::process::Stdio::null())
                .current_dir(&worktree);
            let check =
                run_cancellable_subprocess(check_cmd, std::time::Duration::from_secs(300)).await;
            if matches!(&check, Err(SubprocessError::ShutdownRequested)) {
                log_warning(
                    "Shutdown requested during candidate compilation check; halting cleanly",
                );
                let node = make_cancelled_node("compile check");
                let _ =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start);
                break;
            }
            let (check_failed, check_tail) = match &check {
                Ok(o) => (
                    !o.status.success(),
                    Some(redacted_tail_lines(
                        &format!(
                            "{}\n{}",
                            String::from_utf8_lossy(&o.stdout),
                            String::from_utf8_lossy(&o.stderr)
                        ),
                        50,
                    )),
                ),
                Err(e) => (true, Some(format!("Check error: {e}"))),
            };

            if check_failed {
                log_frost(generation, &format!("Compile failed: {}", hypothesis.id));
                let node = AttemptNode {
                    id: attempt_id.clone(),
                    parent_id: hyp_parent_id.clone(),
                    generation,
                    branch_id: hyp_branch_id.clone(),
                    hypothesis_id: hypothesis.id.clone(),
                    description: hypothesis.description.clone(),
                    diff_sha256: raw_diff_sha256.clone(),
                    patch: Some(hypothesis.patch.clone()),
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                    status: AttemptStatus::CompileFailed,
                    failure_class: Some(FailureClass::RepairableSyntax),
                    failure_reason: Some("cargo check failed".into()),
                    output_tail: check_tail,
                    binary_sha256: None,
                    base_commit: attempt_base_commit.clone(),
                    committed_commit: None,
                    action_type: Some(*hyp_action_type),
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                continue;
            }

            // Run tests
            let test_start = Instant::now();
            let mut test_cmd = evolution_cargo_command();
            test_cmd
                .arg("test")
                .arg("--lib")
                .arg("--features")
                .arg(features_arg(EVOLVE_FEATURES))
                .env("CARGO_TARGET_DIR", evolution_target_dir(repo_root))
                .stdin(std::process::Stdio::null())
                .current_dir(&worktree);
            let test = run_cancellable_subprocess(
                test_cmd,
                std::time::Duration::from_secs(DEFAULT_TIMEOUT_SECS as u64),
            )
            .await;
            if matches!(&test, Err(SubprocessError::ShutdownRequested)) {
                log_warning("Shutdown requested during candidate test execution; halting cleanly");
                let node = make_cancelled_node("test execution");
                let _ =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start);
                break;
            }

            let test_output = match test {
                Ok(o) => o,
                Err(SubprocessError::Timeout) => {
                    log_warning(&format!(
                        "  Test execution timed out ({DEFAULT_TIMEOUT_SECS}s)"
                    ));
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: raw_diff_sha256.clone(),
                        patch: Some(hypothesis.patch.clone()),
                        sab_report_path: None,
                        metrics: None,
                        composite_score: None,
                        tokens_used: None,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: AttemptStatus::Timeout,
                        failure_class: Some(FailureClass::Unclassified),
                        failure_reason: Some(format!(
                            "Test execution timed out ({DEFAULT_TIMEOUT_SECS}s)"
                        )),
                        output_tail: None,
                        binary_sha256: None,
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }
                Err(e) => {
                    log_warning(&format!("  Test execution failed: {}", e));
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: raw_diff_sha256.clone(),
                        patch: Some(hypothesis.patch.clone()),
                        sab_report_path: None,
                        metrics: None,
                        composite_score: None,
                        tokens_used: None,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: AttemptStatus::InternalError,
                        failure_class: Some(FailureClass::EnvironmentError),
                        failure_reason: Some(format!("Test execution failed: {e}")),
                        output_tail: None,
                        binary_sha256: None,
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    total_infrastructure_failures += 1;
                    total_candidates_evaluated = total_candidates_evaluated.saturating_sub(1);
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }
            };

            let test_duration = test_start.elapsed();
            let stdout = String::from_utf8_lossy(&test_output.stdout);
            let stderr = String::from_utf8_lossy(&test_output.stderr);
            let combined = format!("{}\n{}", stdout, stderr);
            let candidate_test_counts = verified_passing_test_summary(&test_output).ok();
            let test_passed = candidate_test_counts.is_some_and(|(_, total)| total > 0);
            let cand_unit_tests_verified =
                candidate_test_counts.is_some_and(|(passed, total)| total > 0 && passed == total);

            if !test_passed {
                let tail = redacted_tail_lines(&combined, 50);
                let classified =
                    classify_failed_candidate_test_output(&test_output, &hypothesis.id);
                if classified.is_infrastructure_failure {
                    log_warning(&classified.log_message);
                    total_infrastructure_failures += 1;
                    total_candidates_evaluated = total_candidates_evaluated.saturating_sub(1);
                } else {
                    log_frost(generation, &classified.log_message);
                }
                let (status, failure_class, failure_reason) = (
                    classified.status,
                    Some(classified.failure_class),
                    Some(classified.failure_reason),
                );

                let node = AttemptNode {
                    id: attempt_id.clone(),
                    parent_id: hyp_parent_id.clone(),
                    generation,
                    branch_id: hyp_branch_id.clone(),
                    hypothesis_id: hypothesis.id.clone(),
                    description: hypothesis.description.clone(),
                    diff_sha256: raw_diff_sha256.clone(),
                    patch: Some(hypothesis.patch.clone()),
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                    status,
                    failure_class,
                    failure_reason,
                    output_tail: Some(tail),
                    binary_sha256: None,
                    base_commit: attempt_base_commit.clone(),
                    committed_commit: None,
                    action_type: Some(*hyp_action_type),
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                continue;
            }

            // Clippy lint gate — reject code with clippy warnings
            let mut clippy_cmd = evolution_cargo_command();
            clippy_cmd
                .arg("clippy")
                .arg("--all-targets")
                .arg("--features")
                .arg(features_arg(EVOLVE_FEATURES))
                .env("CARGO_TARGET_DIR", evolution_target_dir(repo_root))
                .stdin(std::process::Stdio::null())
                .current_dir(&worktree);
            clippy_cmd.args(["--", "-D", "warnings"]);
            let clippy =
                run_cancellable_subprocess(clippy_cmd, std::time::Duration::from_secs(300)).await;
            if matches!(&clippy, Err(SubprocessError::ShutdownRequested)) {
                log_warning("Shutdown requested during candidate clippy check; halting cleanly");
                let node = make_cancelled_node("clippy check");
                let _ =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start);
                break;
            }
            let (clippy_failed, clippy_tail) = match &clippy {
                Ok(o) => (
                    !o.status.success(),
                    Some(redacted_tail_lines(
                        &format!(
                            "{}\n{}",
                            String::from_utf8_lossy(&o.stdout),
                            String::from_utf8_lossy(&o.stderr)
                        ),
                        50,
                    )),
                ),
                Err(e) => (true, Some(format!("Clippy error: {e}"))),
            };

            if clippy_failed {
                log_frost(generation, &format!("Clippy failed: {}", hypothesis.id));
                let node = AttemptNode {
                    id: attempt_id.clone(),
                    parent_id: hyp_parent_id.clone(),
                    generation,
                    branch_id: hyp_branch_id.clone(),
                    hypothesis_id: hypothesis.id.clone(),
                    description: hypothesis.description.clone(),
                    diff_sha256: raw_diff_sha256.clone(),
                    patch: Some(hypothesis.patch.clone()),
                    sab_report_path: None,
                    metrics: None,
                    composite_score: None,
                    tokens_used: None,
                    wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                    status: AttemptStatus::ClippyFailed,
                    failure_class: Some(FailureClass::RepairableClippy),
                    failure_reason: Some("cargo clippy warnings detected".into()),
                    output_tail: clippy_tail,
                    binary_sha256: None,
                    base_commit: attempt_base_commit.clone(),
                    committed_commit: None,
                    action_type: Some(*hyp_action_type),
                    git_tree_id: None,
                    created_at: chrono_now(),
                };
                if let Err(err) =
                    log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
                {
                    abort_run!(
                        format!("attempt logging failed: {err}"),
                        generation.saturating_sub(1),
                        current_baseline_metrics.sab_score,
                        hall_of_fame
                    );
                }
                continue;
            }

            // Compute real fitness metrics. If SAB is available, run the full
            // benchmark; otherwise derive compile/test/binary-size metrics.
            // The third tuple element is the candidate's replicated token arms:
            // when SAB is available the benchmark runs TWICE (cost is
            // user-approved) so the >5% token term can require two agreeing
            // arms; in compile-only mode no token usage is observed at all.
            let (mut winner_metrics, winner_sab, token_arm_tokens) = if sab_available {
                let mut build_cmd = evolution_cargo_command();
                build_cmd
                    .args(["build", "--release", "--features", "self-improvement"])
                    .stdin(std::process::Stdio::null())
                    .current_dir(&worktree);
                let build =
                    run_cancellable_subprocess(build_cmd, std::time::Duration::from_secs(600))
                        .await;
                if matches!(&build, Err(SubprocessError::ShutdownRequested)) {
                    log_warning(
                        "Shutdown requested during candidate release build; halting cleanly",
                    );
                    let node = make_cancelled_node("release build");
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed during shutdown: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    break;
                }
                let (build_failed, build_status, build_reason, build_tail) = match &build {
                    Ok(o) if o.status.success() => {
                        (false, AttemptStatus::BuildFailed, String::new(), None)
                    }
                    Ok(o) => (
                        true,
                        AttemptStatus::BuildFailed,
                        "Release build failed".to_string(),
                        Some(redacted_tail_lines(
                            &format!(
                                "{}\n{}",
                                String::from_utf8_lossy(&o.stdout),
                                String::from_utf8_lossy(&o.stderr)
                            ),
                            50,
                        )),
                    ),
                    Err(SubprocessError::Timeout) => (
                        true,
                        AttemptStatus::Timeout,
                        "cargo build --release timed out (600s)".to_string(),
                        None,
                    ),
                    Err(e) => (
                        true,
                        AttemptStatus::BuildFailed,
                        format!("Build error: {e}"),
                        None,
                    ),
                };

                if build_failed {
                    log_frost(
                        generation,
                        &format!("Release build failed: {}", hypothesis.id),
                    );
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: raw_diff_sha256.clone(),
                        patch: Some(hypothesis.patch.clone()),
                        sab_report_path: None,
                        metrics: None,
                        composite_score: None,
                        tokens_used: None,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: build_status,
                        failure_class: Some(FailureClass::Unclassified),
                        failure_reason: Some(build_reason),
                        output_tail: build_tail,
                        binary_sha256: None,
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }

                let mutated_binary = worktree.join("target/release/selfware");
                match fitness::run_sab(&mutated_binary, &sab_config) {
                    Ok(r) => {
                        // Second replicated arm, solely for the >5% token term
                        // (user-approved policy: measured replicate noise is
                        // ±18-37%, so one token reading is a coin flip and the
                        // term is only trusted when two arms agree on the
                        // reduction). The score tier is deliberately NOT
                        // re-measured — score keeps its single-arm semantics;
                        // the replicate exists to make the token term
                        // trustworthy. If the second arm fails, the candidate
                        // still evaluates (the score-tier path still works)
                        // but the token term reports as untrusted.
                        let arm2 = if crate::is_shutdown_requested() {
                            log_warning(
                                "Shutdown requested during SAB replicate arm; skipping second measurement",
                            );
                            None
                        } else {
                            match fitness::run_sab(&mutated_binary, &sab_config) {
                                Ok(r2) => Some(r2),
                                Err(e2) => {
                                    log_warning(&format!(
                                        "  SAB replicate arm failed; token term will be untrusted: {e2}"
                                    ));
                                    None
                                }
                            }
                        };
                        let (token_arm_tokens, cand_arm2_reject) = resolve_replicate_token_arms(
                            &r,
                            arm2.as_ref(),
                            current_baseline_sab.as_ref(),
                        );
                        if let Some(reason) = cand_arm2_reject {
                            log_warning(&format!(
                                "  SAB candidate replicate arm discarded; token term will be untrusted: {reason}"
                            ));
                        }
                        (
                            metrics_from_sab_result(&r, config.safety.max_binary_size_mb),
                            Some(r),
                            token_arm_tokens,
                        )
                    }
                    Err(e) => {
                        if crate::is_shutdown_requested() {
                            log_warning(
                                "Shutdown requested during SAB benchmark; halting candidate loop cleanly",
                            );
                            let node = make_cancelled_node("SAB benchmark");
                            if let Err(err) = log_and_append_attempt(
                                &attempts_file,
                                &node,
                                repo_root,
                                generation,
                                gen_start,
                            ) {
                                abort_run!(
                                    format!("attempt logging failed during shutdown: {err}"),
                                    generation.saturating_sub(1),
                                    current_baseline_metrics.sab_score,
                                    hall_of_fame
                                );
                            }
                            break;
                        }
                        log_warning(&format!("  SAB failed: {}", e));
                        let node = AttemptNode {
                            id: attempt_id.clone(),
                            parent_id: hyp_parent_id.clone(),
                            generation,
                            branch_id: hyp_branch_id.clone(),
                            hypothesis_id: hypothesis.id.clone(),
                            description: hypothesis.description.clone(),
                            diff_sha256: raw_diff_sha256.clone(),
                            patch: Some(hypothesis.patch.clone()),
                            sab_report_path: None,
                            metrics: None,
                            composite_score: None,
                            tokens_used: None,
                            wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                            status: AttemptStatus::InternalError,
                            failure_class: Some(FailureClass::EnvironmentError),
                            failure_reason: Some(format!("SAB execution failed: {e}")),
                            output_tail: None,
                            binary_sha256: None,
                            base_commit: attempt_base_commit.clone(),
                            committed_commit: None,
                            action_type: Some(*hyp_action_type),
                            git_tree_id: None,
                            created_at: chrono_now(),
                        };
                        total_infrastructure_failures += 1;
                        total_candidates_evaluated = total_candidates_evaluated.saturating_sub(1);
                        if let Err(err) = log_and_append_attempt(
                            &attempts_file,
                            &node,
                            repo_root,
                            generation,
                            gen_start,
                        ) {
                            abort_run!(
                                format!("attempt logging failed: {err}"),
                                generation.saturating_sub(1),
                                current_baseline_metrics.sab_score,
                                hall_of_fame
                            );
                        }
                        continue;
                    }
                }
            } else {
                match build_candidate_metrics(
                    &worktree,
                    &test_output,
                    test_duration,
                    EVOLVE_FEATURES,
                    &config,
                )
                .await
                {
                    Ok(m) => (m, None, Vec::new()),
                    Err(SubprocessError::ShutdownRequested) => {
                        log_warning(
                            "Shutdown requested during candidate release build; halting cleanly",
                        );
                        let node = make_cancelled_node("release build");
                        if let Err(err) = log_and_append_attempt(
                            &attempts_file,
                            &node,
                            repo_root,
                            generation,
                            gen_start,
                        ) {
                            abort_run!(
                                format!("attempt logging failed during shutdown: {err}"),
                                generation.saturating_sub(1),
                                current_baseline_metrics.sab_score,
                                hall_of_fame
                            );
                        }
                        break;
                    }
                    Err(SubprocessError::Timeout) => {
                        log_frost(
                            generation,
                            &format!("Release build timed out: {}", hypothesis.id),
                        );
                        let node = AttemptNode {
                            id: attempt_id.clone(),
                            parent_id: hyp_parent_id.clone(),
                            generation,
                            branch_id: hyp_branch_id.clone(),
                            hypothesis_id: hypothesis.id.clone(),
                            description: hypothesis.description.clone(),
                            diff_sha256: raw_diff_sha256.clone(),
                            patch: Some(hypothesis.patch.clone()),
                            sab_report_path: None,
                            metrics: None,
                            composite_score: None,
                            tokens_used: None,
                            wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                            status: AttemptStatus::Timeout,
                            failure_class: Some(FailureClass::Unclassified),
                            failure_reason: Some("Release build timed out (600s)".into()),
                            output_tail: None,
                            binary_sha256: None,
                            base_commit: attempt_base_commit.clone(),
                            committed_commit: None,
                            action_type: Some(*hyp_action_type),
                            git_tree_id: None,
                            created_at: chrono_now(),
                        };
                        if let Err(err) = log_and_append_attempt(
                            &attempts_file,
                            &node,
                            repo_root,
                            generation,
                            gen_start,
                        ) {
                            abort_run!(
                                format!("attempt logging failed: {err}"),
                                generation.saturating_sub(1),
                                current_baseline_metrics.sab_score,
                                hall_of_fame
                            );
                        }
                        continue;
                    }
                    Err(e) => {
                        log_frost(
                            generation,
                            &format!("Release build failed: {}", hypothesis.id),
                        );
                        let node = AttemptNode {
                            id: attempt_id.clone(),
                            parent_id: hyp_parent_id.clone(),
                            generation,
                            branch_id: hyp_branch_id.clone(),
                            hypothesis_id: hypothesis.id.clone(),
                            description: hypothesis.description.clone(),
                            diff_sha256: raw_diff_sha256.clone(),
                            patch: Some(hypothesis.patch.clone()),
                            sab_report_path: None,
                            metrics: None,
                            composite_score: None,
                            tokens_used: None,
                            wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                            status: AttemptStatus::BuildFailed,
                            failure_class: Some(FailureClass::Unclassified),
                            failure_reason: Some(format!("Candidate build failed: {e}")),
                            output_tail: None,
                            binary_sha256: None,
                            base_commit: attempt_base_commit.clone(),
                            committed_commit: None,
                            action_type: Some(*hyp_action_type),
                            git_tree_id: None,
                            created_at: chrono_now(),
                        };
                        if let Err(err) = log_and_append_attempt(
                            &attempts_file,
                            &node,
                            repo_root,
                            generation,
                            gen_start,
                        ) {
                            abort_run!(
                                format!("attempt logging failed: {err}"),
                                generation.saturating_sub(1),
                                current_baseline_metrics.sab_score,
                                hall_of_fame
                            );
                        }
                        continue;
                    }
                }
            };
            winner_metrics.compile_verified = Some(true);
            winner_metrics.test_verified = Some(
                cand_unit_tests_verified
                    && winner_metrics.tests_total > 0
                    && winner_metrics.tests_passed == winner_metrics.tests_total,
            );
            winner_metrics.clippy_verified = Some(true);
            winner_metrics.rustfmt_verified = rustfmt_verified;

            // Capture the EXACT tested state as a diff against HEAD before the
            // worktree guard cleans up, verifying no out-of-target dirty or
            // untracked files appeared during evaluation and staging ONLY the
            // declared target paths (`git add -A -- <targets>`).
            let tested_diff = match capture_tested_diff_for_targets(
                &worktree,
                Some(&attempt_target_paths),
                Some(&config.mutation_targets),
            ) {
                Ok(Some(d)) if !d.trim().is_empty() => d,
                Err(capture_err) => {
                    log_frost(
                        generation,
                        &format!(
                            "Tested diff capture failed or rejected after evaluation: {capture_err}"
                        ),
                    );
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: raw_diff_sha256.clone(),
                        patch: Some(hypothesis.patch.clone()),
                        sab_report_path: None,
                        metrics: None,
                        composite_score: None,
                        tokens_used: None,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: AttemptStatus::PatchFailed,
                        failure_class: Some(FailureClass::Unclassified),
                        failure_reason: Some(capture_err),
                        output_tail: None,
                        binary_sha256: None,
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }
                Ok(None) | Ok(Some(_)) => {
                    log_frost(
                        generation,
                        &format!("No effective diff after evaluation: {}", hypothesis.id),
                    );
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: raw_diff_sha256.clone(),
                        patch: Some(hypothesis.patch.clone()),
                        sab_report_path: None,
                        metrics: None,
                        composite_score: None,
                        tokens_used: None,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: AttemptStatus::PatchFailed,
                        failure_class: Some(FailureClass::Unclassified),
                        failure_reason: Some("No effective diff after evaluation".into()),
                        output_tail: None,
                        binary_sha256: None,
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }
            };

            let candidate_composite = config.fitness_weights.composite(&winner_metrics);
            let tested_diff_sha256 = compute_sha256(tested_diff.as_bytes());

            let evaluated_tree = match capture_worktree_tree_id(&worktree) {
                Some(tree) if !tree.trim().is_empty() => tree,
                _ => {
                    log_error(&format!(
                        "Failed to capture evaluated tree verification digest for '{}' — candidate ineligible for promotion",
                        hypothesis.description
                    ));
                    let node = AttemptNode {
                        id: attempt_id.clone(),
                        parent_id: hyp_parent_id.clone(),
                        generation,
                        branch_id: hyp_branch_id.clone(),
                        hypothesis_id: hypothesis.id.clone(),
                        description: hypothesis.description.clone(),
                        diff_sha256: tested_diff_sha256,
                        patch: Some(tested_diff),
                        sab_report_path: winner_sab.as_ref().map(|s| s.report_path.clone()),
                        metrics: Some(winner_metrics.clone()),
                        composite_score: None,
                        tokens_used: winner_metrics.tokens_used,
                        wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                        status: AttemptStatus::InternalError,
                        failure_class: Some(FailureClass::EnvironmentError),
                        failure_reason: Some(
                            "Failed to capture evaluated tree verification digest".into(),
                        ),
                        output_tail: None,
                        binary_sha256: winner_sab.as_ref().map(|s| s.binary_sha256.clone()),
                        base_commit: attempt_base_commit.clone(),
                        committed_commit: None,
                        action_type: Some(*hyp_action_type),
                        git_tree_id: None,
                        created_at: chrono_now(),
                    };
                    total_infrastructure_failures += 1;
                    total_candidates_evaluated = total_candidates_evaluated.saturating_sub(1);
                    if let Err(err) = log_and_append_attempt(
                        &attempts_file,
                        &node,
                        repo_root,
                        generation,
                        gen_start,
                    ) {
                        abort_run!(
                            format!("attempt logging failed: {err}"),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                    continue;
                }
            };

            let node = AttemptNode {
                id: attempt_id.clone(),
                parent_id: hyp_parent_id.clone(),
                generation,
                branch_id: hyp_branch_id.clone(),
                hypothesis_id: hypothesis.id.clone(),
                description: hypothesis.description.clone(),
                diff_sha256: tested_diff_sha256,
                patch: Some(tested_diff.clone()),
                sab_report_path: winner_sab.as_ref().map(|s| s.report_path.clone()),
                metrics: Some(winner_metrics.clone()),
                composite_score: Some(candidate_composite),
                tokens_used: winner_metrics.tokens_used,
                wall_time_ms: attempt_start.elapsed().as_millis() as u64,
                status: AttemptStatus::Evaluated,
                failure_class: None,
                failure_reason: None,
                output_tail: None,
                binary_sha256: winner_sab.as_ref().map(|s| s.binary_sha256.clone()),
                base_commit: attempt_base_commit.clone(),
                committed_commit: None,
                action_type: Some(*hyp_action_type),
                git_tree_id: Some(evaluated_tree.clone()),
                created_at: chrono_now(),
            };
            if let Err(err) =
                log_and_append_attempt(&attempts_file, &node, repo_root, generation, gen_start)
            {
                abort_run!(
                    format!("attempt logging failed: {err}"),
                    generation.saturating_sub(1),
                    current_baseline_metrics.sab_score,
                    hall_of_fame
                );
            }

            log_phase(&format!(
                "  ✓ '{}' passed (score: {:.0}, composite: {:.4}, {:.1}s)",
                hypothesis.description,
                winner_metrics.sab_score,
                candidate_composite,
                winner_metrics.wall_clock_secs
            ));

            evaluated_candidates.push(EvaluatedCandidate {
                hypothesis: hypothesis.clone(),
                metrics: winner_metrics,
                sab_result: winner_sab,
                tested_diff,
                evaluated_tree,
                composite: candidate_composite,
                attempt_id: attempt_id.clone(),
                branch_id: hyp_branch_id.clone(),
                base_commit: attempt_base_commit.clone(),
                token_arm_tokens,
            });
        }

        // ─── Step 5: EMERGE OR DIE (Ranked Promotion) ───
        if crate::is_shutdown_requested() {
            log_warning("Shutdown requested; skipping promotion and halting cleanly");
            break;
        }

        if evaluated_candidates.is_empty() {
            log_frost(generation, "No hypotheses survived evaluation");
            log_event(
                repo_root,
                &serde_json::json!({
                    "event": "generation_end",
                    "timestamp": chrono_now(),
                    "generation": generation,
                    "outcome": "frost",
                    "reason": "no hypotheses survived",
                    "duration_secs": gen_start.elapsed().as_secs_f64(),
                }),
            );
            continue;
        }

        // Rank evaluated candidates best-first using consistent transitive comparison
        evaluated_candidates.sort_by(|a, b| {
            candidate_rank_cmp(
                b.metrics.sab_score,
                b.composite,
                a.metrics.sab_score,
                a.composite,
            )
            .then_with(|| a.attempt_id.cmp(&b.attempt_id))
        });

        let top_candidate = evaluated_candidates.first().cloned();
        let mut promoted_winner = None;
        let baseline_composite = config.fitness_weights.composite(&current_baseline_metrics);

        for (rank_idx, candidate) in evaluated_candidates.into_iter().enumerate() {
            let rank = rank_idx + 1;
            match evaluate_candidate_promotion_replicated(
                baseline_composite,
                candidate.composite,
                current_baseline_sab.as_ref(),
                candidate.sab_result.as_ref(),
                &current_baseline_metrics,
                &candidate.metrics,
                &current_baseline_token_arms,
                &candidate.token_arm_tokens,
            ) {
                PromotionDecision::Promote => {
                    // Arm identity includes BOTH proven shadow-worktree baseline build
                    // provenance AND the SOURCE revision (not just model and endpoint).
                    if let Err(reason) = winner_baseline_provenance_gate(
                        &baseline_provenance,
                        expected_head_commit
                            .as_deref()
                            .or(baseline_node.base_commit.as_deref()),
                        candidate.base_commit.as_deref(),
                    ) {
                        log_phase(&format!(
                            "  Candidate #{} '{}' rejected: {reason}; evaluating runner-up",
                            rank, candidate.hypothesis.description
                        ));
                        log_event(
                            repo_root,
                            &serde_json::json!({
                                "event": "candidate_rejected",
                                "run_id": &run_id,
                                "timestamp": chrono_now(),
                                "generation": generation,
                                "rank": rank,
                                "description": candidate.hypothesis.description,
                                "composite": candidate.composite,
                                "sab_score": candidate.metrics.sab_score,
                                "branch_id": candidate.branch_id,
                                "reason": reason,
                                "token_arms": serde_json::json!({
                                    "count": candidate.token_arm_tokens.len(),
                                    "per_arm_reduction_pct": per_arm_token_delta_pcts(
                                        current_baseline_metrics.tokens_used,
                                        &candidate.token_arm_tokens,
                                    ),
                                }),
                            }),
                        );
                        continue;
                    }
                    promoted_winner = Some((rank, candidate));
                    break;
                }
                PromotionDecision::Reject(reason) => {
                    log_phase(&format!(
                        "  Candidate #{} '{}' (composite: {:.4}) rejected by gate: {reason}; evaluating runner-up",
                        rank, candidate.hypothesis.description, candidate.composite
                    ));
                    log_event(
                        repo_root,
                        &serde_json::json!({
                            "event": "candidate_rejected",
                            "run_id": &run_id,
                            "timestamp": chrono_now(),
                            "generation": generation,
                            "rank": rank,
                            "description": candidate.hypothesis.description,
                            "composite": candidate.composite,
                            "sab_score": candidate.metrics.sab_score,
                            "branch_id": candidate.branch_id,
                            "reason": reason,
                            "token_arms": serde_json::json!({
                                "count": candidate.token_arm_tokens.len(),
                                "per_arm_reduction_pct": per_arm_token_delta_pcts(
                                    current_baseline_metrics.tokens_used,
                                    &candidate.token_arm_tokens,
                                ),
                            }),
                        }),
                    );
                }
            }
        }

        match promoted_winner {
            Some((rank, winner)) => {
                if crate::is_shutdown_requested() {
                    log_warning(
                        "Shutdown requested; refusing to commit winner and halting cleanly",
                    );
                    break;
                }

                let bloom_noise_margin = compute_empirical_noise_margin(
                    current_baseline_sab.as_ref(),
                    winner.sab_result.as_ref(),
                );
                let (commit_msg, promotion_outcome) = format_promotion_commit_and_outcome(
                    generation,
                    rank,
                    sab_mode && sab_evaluated,
                    current_baseline_metrics.sab_score,
                    winner.metrics.sab_score,
                    bloom_noise_margin,
                    current_baseline_metrics.tokens_used,
                    winner.metrics.tokens_used,
                    &winner.hypothesis.description,
                );
                // Apply the EXACT tested diff (not the raw LLM patch) and commit
                // ONLY the paths it edits — never `git add -A`, which swept every
                // dirty edit and untracked file (.env, scratch, credentials) into
                // the BLOOM commit on whatever branch was checked out.
                // Require the promoted tree to match the evaluated benchmark tree exactly.
                match commit_winner_to_repo_with_targets(
                    repo_root,
                    &winner.tested_diff,
                    Some(&winner.evaluated_tree),
                    &commit_msg,
                    Some(&config.mutation_targets),
                )
                .await
                {
                    PromotionCommitOutcome::Committed => {
                        log_bloom(
                            generation,
                            &winner.hypothesis.description,
                            sab_mode && sab_evaluated,
                            current_baseline_metrics.sab_score,
                            winner.metrics.sab_score,
                            bloom_noise_margin,
                            current_baseline_metrics.tokens_used,
                            winner.metrics.tokens_used,
                            &winner.token_arm_tokens,
                        );

                        active_parent_id = Some(winner.attempt_id.clone());

                        let new_head = ast_tools::get_git_head_commit(repo_root);
                        let committed_anchor_error = if let Some(ref head_sha) = new_head {
                            expected_head_commit = Some(head_sha.clone());
                            if let Err(e) = AttemptTree::record_committed_commit(
                                &attempts_file,
                                &winner.attempt_id,
                                head_sha,
                            ) {
                                let msg = format!(
                                    "Failed to record committed_commit anchor for attempt '{}' at {}: {e}",
                                    winner.attempt_id, head_sha
                                );
                                log_error(&msg);
                                Some(msg)
                            } else {
                                None
                            }
                        } else {
                            let msg = format!(
                                "Failed to resolve git HEAD commit after committing winner '{}'",
                                winner.attempt_id
                            );
                            log_error(&msg);
                            Some(msg)
                        };

                        let (git_tag, git_tag_error) = if config.checkpoint_interval > 0
                            && generation.is_multiple_of(config.checkpoint_interval)
                        {
                            match create_checkpoint_git_tag(repo_root, generation) {
                                Ok(tag) => (Some(tag), None),
                                Err(err) => {
                                    log_warning(&format!(
                                        "Checkpoint git tag failed at generation {generation}: {err}"
                                    ));
                                    (None, Some(err))
                                }
                            }
                        } else {
                            (None, None)
                        };

                        let mut run_id = None;
                        let mut binary_sha256 = None;
                        let mut report_path = None;
                        if let Some(ref sab) = winner.sab_result {
                            sab_config.exempt_reports.push(sab.report_path.clone());
                            if sab_config.exempt_reports.len() > 10 {
                                let excess = sab_config.exempt_reports.len() - 10;
                                sab_config.exempt_reports.drain(0..excess);
                            }
                            run_id = Some(sab.run_id.clone());
                            binary_sha256 = Some(sab.binary_sha256.clone());
                            report_path = Some(sab.report_path.clone());
                        }

                        hall_of_fame.push(GenerationWinner {
                            generation,
                            description: winner.hypothesis.description.clone(),
                            composite_score: winner.composite,
                            sab_delta: winner.metrics.sab_score
                                - current_baseline_metrics.sab_score,
                            token_delta: match (
                                winner.metrics.tokens_used,
                                current_baseline_metrics.tokens_used,
                            ) {
                                (Some(w), Some(b)) => Some(w as f64 - b as f64),
                                _ => None,
                            },
                            // The tested diff actually committed (incl. fmt fixes),
                            // not the raw LLM patch.
                            patch: winner.tested_diff.clone(),
                            git_tag: git_tag.clone(),
                            run_id: run_id.clone(),
                            binary_sha256: binary_sha256.clone(),
                            report_path: report_path.clone(),
                        });

                        log_event(
                            repo_root,
                            &serde_json::json!({
                                "event": "generation_end",
                                "timestamp": chrono_now(),
                                "generation": generation,
                                "outcome": promotion_outcome,
                                "rank": rank,
                                "description": winner.hypothesis.description,
                                "branch_id": winner.branch_id,
                                "attempt_id": winner.attempt_id,
                                "score_before": current_baseline_metrics.sab_score,
                                "score_after": winner.metrics.sab_score,
                                "composite": winner.composite,
                                "duration_secs": gen_start.elapsed().as_secs_f64(),
                                "improvements_total": hall_of_fame.len(),
                                "git_tag": git_tag,
                                "git_tag_error": git_tag_error,
                                "committed_anchor_error": committed_anchor_error,
                                "run_id": run_id,
                                "binary_sha256": binary_sha256,
                                "report_path": report_path.as_ref().map(|p| p.to_string_lossy().to_string()),
                                "token_arms": serde_json::json!({
                                    "count": winner.token_arm_tokens.len(),
                                    "per_arm_reduction_pct": per_arm_token_delta_pcts(
                                        current_baseline_metrics.tokens_used,
                                        &winner.token_arm_tokens,
                                    ),
                                }),
                            }),
                        );

                        current_baseline_metrics = winner.metrics;
                        current_baseline_token_arms = winner.token_arm_tokens.clone();
                        if winner.sab_result.is_some() {
                            current_baseline_sab = winner.sab_result;
                        }
                        if binary_sha256.is_some() {
                            baseline_provenance.baseline_binary_sha256 = binary_sha256.clone();
                        }
                        baseline_provenance.base_commit = new_head;
                        // A committed improvement ends the fixation streak.
                        consecutive_barren_generations = 0;
                    }
                    PromotionCommitOutcome::RolledBack(reason) => {
                        log_warning(&format!(
                            "Failed to commit winner diff to repository (rolled back cleanly): {reason}"
                        ));
                        log_event(
                            repo_root,
                            &serde_json::json!({
                                "event": "commit_failed",
                                "outcome": "commit_failed_rolled_back",
                                "reason": reason,
                                "timestamp": chrono_now(),
                                "generation": generation,
                                "description": winner.hypothesis.description,
                                "composite": winner.composite,
                                "duration_secs": gen_start.elapsed().as_secs_f64(),
                            }),
                        );
                    }
                    PromotionCommitOutcome::DirtyWorktreeRollbackFailed(err) => {
                        log_error(&format!(
                            "CRITICAL: Promotion commit failed AND reverse-apply rollback failed; worktree still contains applied winner diff: {err}"
                        ));
                        log_event(
                            repo_root,
                            &serde_json::json!({
                                "event": "commit_failed",
                                "outcome": "commit_failed_rollback_failed_dirty_worktree",
                                "reason": err,
                                "timestamp": chrono_now(),
                                "generation": generation,
                                "description": winner.hypothesis.description,
                                "composite": winner.composite,
                                "duration_secs": gen_start.elapsed().as_secs_f64(),
                            }),
                        );
                        abort_run!(
                            format!(
                                "promotion commit failed and reverse-apply rollback failed (worktree left dirty): {err}"
                            ),
                            generation.saturating_sub(1),
                            current_baseline_metrics.sab_score,
                            hall_of_fame
                        );
                    }
                }
            }
            None => {
                let (rating, winner_sab) = if let Some(ref top) = top_candidate {
                    let score = top.metrics.sab_score;
                    let r = if top.composite < baseline_composite * 0.9 {
                        GenerationRating::Frost
                    } else {
                        GenerationRating::Wilt
                    };
                    (r, score)
                } else {
                    (GenerationRating::Frost, 0.0)
                };
                log_reject(
                    generation,
                    &rating,
                    winner_sab,
                    current_baseline_metrics.sab_score,
                    sab_mode && sab_evaluated,
                );
                let outcome_str = match rating {
                    GenerationRating::Wilt => "wilt",
                    _ => "frost",
                };
                log_event(
                    repo_root,
                    &serde_json::json!({
                        "event": "generation_end",
                        "timestamp": chrono_now(),
                        "generation": generation,
                        "outcome": outcome_str,
                        "reason": "all evaluated candidates rejected by promotion gates",
                        "duration_secs": gen_start.elapsed().as_secs_f64(),
                    }),
                );
                consecutive_barren_generations += 1;
                if barren_limit > 0 && consecutive_barren_generations >= barren_limit {
                    let reason = barren_stop_reason(consecutive_barren_generations);
                    log_warning(&format!(
                        "{reason}; stopping early instead of spending the rest of the generation \
                         budget on the same targets ({} changes this, 0 disables)",
                        BARREN_GENERATIONS_ENV
                    ));
                    policy_stopped_reason = Some(reason);
                    break;
                }
            }
        }
    }

    let (outcome, stop_reason) = compute_run_outcome(
        crate::is_shutdown_requested(),
        policy_stopped_reason,
        total_candidates_evaluated,
        total_infrastructure_failures,
    );

    let run_end_event = serde_json::json!({
        "event": "run_end",
        "kind": "run_end",
        "timestamp": chrono_now(),
        "run_id": &run_id,
        "outcome": &outcome,
        "stop_reason": &stop_reason,
        "generations_run": generation,
        "candidates_attempted": total_candidates_attempted,
        "candidates_evaluated": total_candidates_evaluated,
        "infrastructure_failures": total_infrastructure_failures,
        "initial_sab_score": initial_sab,
        "final_sab_score": current_baseline_metrics.sab_score,
        "sab_evaluated": sab_evaluated,
        "evaluation_mode": evaluation_mode,
        "duration_secs": start.elapsed().as_secs_f64(),
    });

    signal_handle.abort();

    let aborted = if outcome == "failed" {
        stop_reason.clone()
    } else {
        None
    };

    let result = EvolutionResult {
        generations_run: generation,
        improvements: hall_of_fame,
        final_sab_score: current_baseline_metrics.sab_score,
        initial_sab_score: initial_sab,
        total_duration: start.elapsed(),
        aborted,
        outcome,
        stop_reason,
        sab_evaluated,
        sab_scores_measured,
    };
    finalize_evolution_with_run_end(repo_root, &run_end_event, result)
}

// ═══════════════════════════════════════════════════════
// HELPER FUNCTIONS
// ═══════════════════════════════════════════════════════

pub(crate) fn compute_run_outcome(
    shutdown_requested: bool,
    policy_stopped_reason: Option<String>,
    total_candidates_evaluated: usize,
    total_infrastructure_failures: usize,
) -> (String, Option<String>) {
    if shutdown_requested {
        (
            "killed".to_string(),
            Some("process terminated by shutdown signal".to_string()),
        )
    } else if let Some(reason) = policy_stopped_reason {
        ("policy_stopped".to_string(), Some(reason))
    } else if total_candidates_evaluated == 0 {
        let reason = if total_infrastructure_failures > 0 {
            format!(
                "All attempted candidates failed due to infrastructure errors ({total_infrastructure_failures} failures)"
            )
        } else {
            "No candidates were evaluated during evolution run".to_string()
        };
        ("failed".to_string(), Some(reason))
    } else {
        ("completed".to_string(), None)
    }
}

async fn generate_single_action_hypothesis(
    config: &EvolutionConfig,
    telemetry_prompt: &str,
    history_prompt: &str,
    source_context: &str,
    omitted_targets: &[PathBuf],
    parent_context: &str,
    source_dir: &Path,
) -> Option<Hypothesis> {
    let use_micro_mode = super::micro_mode::is_micro_model(&config.llm.model);
    if use_micro_mode {
        use super::micro_mode;
        let all_paths = config.mutation_targets.normalized_allowed_paths();
        let system_prompt = micro_mode::build_micro_system_prompt(1);
        let (selection, micro_budget) = select_micro_targets_fitting_prompt(
            &all_paths,
            source_dir,
            &config.llm,
            &system_prompt,
            |ctx| build_action_user_prompt(telemetry_prompt, history_prompt, ctx, parent_context),
        );
        if selection.targets.is_empty() || !selection.omitted_targets.is_empty() {
            let omitted: Vec<String> = selection
                .omitted_targets
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            log_warning(&format!(
                "Micro mode pack omitted {} configured mutation target(s) ({:?}) under micro_budget={} tokens; refusing incomplete-target mutation",
                omitted.len(),
                omitted,
                micro_budget
            ));
            log_event(
                source_dir,
                &serde_json::json!({
                    "event": "micro_mode_targets_omitted",
                    "timestamp": chrono_now(),
                    "selected_count": selection.targets.len(),
                    "omitted_targets": omitted,
                    "micro_budget_tokens": micro_budget,
                }),
            );
            return None;
        }
        let micro_context = micro_mode::build_micro_context(&selection.targets);

        let user_prompt = build_action_user_prompt(
            telemetry_prompt,
            history_prompt,
            &micro_context,
            parent_context,
        );
        match call_llm(&config.llm, &system_prompt, &user_prompt).await {
            Ok(response) => {
                let hypotheses = parse_hypotheses_response(&response);
                hypotheses
                    .into_iter()
                    .find(|h| match micro_mode::validate_micro_hypothesis(h) {
                        Ok(()) => {
                            if let Some(reason) =
                                hypothesis_safety_rejection(h, Some(&config.mutation_targets))
                            {
                                log_warning(&format!(
                                    "Micro mode: Rejected hypothesis outside mutation targets: {}",
                                    reason
                                ));
                                false
                            } else {
                                true
                            }
                        }
                        Err(e) => {
                            log_warning(&format!("Micro mode: Rejected hypothesis: {}", e));
                            false
                        }
                    })
            }
            Err(e) => {
                log_warning(&format!("Micro mode LLM call failed for action: {}", e));
                None
            }
        }
    } else {
        if !omitted_targets.is_empty() {
            let omitted: Vec<String> = omitted_targets
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            log_warning(&format!(
                "Mutation target pack omitted {} configured target(s) ({:?}); refusing incomplete-target mutation",
                omitted.len(),
                omitted
            ));
            log_event(
                source_dir,
                &serde_json::json!({
                    "event": "mutation_targets_omitted",
                    "timestamp": chrono_now(),
                    "omitted_targets": omitted,
                }),
            );
            return None;
        }
        if source_context.is_empty() {
            log_warning("No mutation target files found or readable for action");
            return None;
        }
        let system_prompt = build_system_prompt(1);
        let user_prompt = build_action_user_prompt(
            telemetry_prompt,
            history_prompt,
            source_context,
            parent_context,
        );
        match call_llm(&config.llm, &system_prompt, &user_prompt).await {
            Ok(response) => {
                let hypotheses = parse_hypotheses_response(&response);
                hypotheses.into_iter().next()
            }
            Err(e) => {
                log_warning(&format!("LLM call failed for action: {}", e));
                None
            }
        }
    }
}

/// Compute measured token budget for mutation target source blocks from
/// `context_length`, `max_tokens`, and non-source prompt overhead.
pub fn mutation_target_token_budget(
    context_length: usize,
    max_tokens: usize,
    prompt_overhead_tokens: usize,
) -> usize {
    let output_reserve = max_tokens.min(context_length / 2);
    context_length
        .saturating_sub(output_reserve)
        .saturating_sub(prompt_overhead_tokens)
}

/// Extract function signatures from Rust source code
fn extract_function_signatures(source: &str) -> Vec<String> {
    let mut signatures = Vec::new();
    let mut in_impl_block = false;
    let mut impl_context = String::new();

    for line in source.lines() {
        let trimmed = line.trim();

        // Track impl blocks for context
        if trimmed.starts_with("impl ") || trimmed.starts_with("pub impl ") {
            in_impl_block = true;
            impl_context = trimmed.to_string();
            continue;
        }
        if trimmed == "}" && in_impl_block {
            in_impl_block = false;
            impl_context.clear();
            continue;
        }

        // Match function signatures (fn or pub fn)
        if (trimmed.starts_with("fn ") || trimmed.starts_with("pub fn "))
            && !trimmed.starts_with("fn main()")
        // Skip main functions in tests
        {
            let mut sig = trimmed.to_string();

            // Add impl context if available
            if !impl_context.is_empty() {
                sig = format!("// In: {}\n{}", impl_context, sig);
            }

            // Extract just the signature line (stop at opening brace)
            if let Some(brace_pos) = sig.find('{') {
                sig = sig[..brace_pos].to_string();
            }

            if !sig.is_empty() {
                signatures.push(sig);
            }
        }
    }

    signatures
}

/// Get recent git changes for context
fn get_recent_git_changes(repo_root: &Path, max_commits: usize) -> Option<String> {
    // Sanitized env (see safety::process_env): git identity/proxy only.
    let mut git_cmd = crate::safety::git_exec::git_command(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    let output = git_cmd
        .env_remove("GIT_INDEX_FILE")
        .args(["log", "--oneline", "--no-merges"])
        .arg(format!("-{}", max_commits))
        .current_dir(repo_root)
        .output();

    match output {
        Ok(o) if o.status.success() => {
            let log = String::from_utf8_lossy(&o.stdout);
            if log.trim().is_empty() {
                None
            } else {
                Some(format!("Recent commits:\n{}", log))
            }
        }
        _ => None,
    }
}

/// Resolve `candidate` against `base`, guaranteeing the result stays INSIDE
/// `base`. Returns `None` for an absolute path or any `..` sequence that would
/// escape. Used to contain both config-supplied mutation targets (read) and
/// model-produced edit paths (write) so `selfware evolve` can never read or
/// overwrite files outside the repository. Purely lexical (no canonicalize) so
/// it also works for not-yet-existing write targets.
pub(crate) fn contained_path(base: &Path, candidate: &Path) -> Option<PathBuf> {
    use std::path::Component;
    if candidate.is_absolute() {
        return None;
    }
    let mut result = base.to_path_buf();
    for comp in candidate.components() {
        match comp {
            Component::Normal(c) => result.push(c),
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() || !result.starts_with(base) {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    result.starts_with(base).then_some(result)
}

/// Resolve `candidate` inside `base` AND verify via `symlink_metadata` that no
/// existing component along the path is a symlink and that every existing
/// prefix canonicalizes inside `base`.
pub(crate) fn contained_nonsymlink_path(base: &Path, candidate: &Path) -> Option<PathBuf> {
    let resolved = contained_path(base, candidate)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(base).ok()?;
    let base_meta = std::fs::symlink_metadata(base).ok()?;
    if base_meta.file_type().is_symlink() || !base_meta.is_dir() {
        return None;
    }
    let canon_base = base.canonicalize().ok()?;
    let rel = resolved.strip_prefix(base).ok()?;

    let comps: Vec<_> = rel.components().collect();
    let mut probe = base.to_path_buf();
    for (idx, comp) in comps.iter().enumerate() {
        let std::path::Component::Normal(seg) = comp else {
            return None;
        };
        probe.push(seg);
        let is_leaf = idx + 1 == comps.len();
        match std::fs::symlink_metadata(&probe) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return None;
                }
                if !is_leaf && !meta.is_dir() {
                    return None;
                }
                let canon_probe = probe.canonicalize().ok()?;
                if !canon_probe.starts_with(&canon_base) {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                break;
            }
            Err(_) => return None,
        }
    }
    Some(resolved)
}

/// Returns `true` if a unified diff introduces, modifies, or references a
/// disallowed git file mode (symlinks `120xxx`, gitlinks/submodules `160xxx`,
/// unparseable modes, or any mode other than regular file `100644` / `100755`).
///
/// Fails closed on any unrecognized or malformed mode token.
pub(crate) fn diff_contains_symlink_mode(patch: &str) -> bool {
    let is_disallowed_mode = |raw: &str| -> bool {
        let Some(token) = raw.split_whitespace().next() else {
            return true;
        };
        let token = token.strip_prefix('+').unwrap_or(token);
        if token.is_empty() || !token.bytes().all(|b| matches!(b, b'0'..=b'7')) {
            return true;
        }
        let Ok(mode) = u64::from_str_radix(token, 8) else {
            return true;
        };
        let file_type = mode & 0o170000;
        if file_type == 0o120000 || file_type == 0o160000 {
            return true;
        }
        !matches!(mode, 0o100644 | 0o100755)
    };
    fn strip_mode_prefix(trimmed: &str) -> Option<&str> {
        for prefix in ["new file mode", "deleted file mode", "old mode", "new mode"] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                    return Some(rest);
                }
            }
        }
        None
    }
    patch.lines().any(|line| {
        let trimmed = line.trim();
        if let Some(rest) = strip_mode_prefix(trimmed) {
            return is_disallowed_mode(rest);
        }
        if trimmed.starts_with("index ") {
            let mut parts = trimmed.split_whitespace();
            let _index_kw = parts.next();
            let rev_range = parts.next();
            let mode_tok = parts.next();
            if rev_range.is_some_and(|r| r.contains("..")) {
                return mode_tok.is_some_and(is_disallowed_mode);
            }
        }
        false
    })
}

/// Returns the dedicated target directory used for evolution sandbox evaluations.
/// Reusing this directory allows all candidates to share pre-compiled dependencies,
/// dropping incremental test compilation times from minutes to seconds while
/// remaining fully isolated from the main repo's `target/debug`.
pub fn evolution_target_dir(repo_root: &Path) -> PathBuf {
    repo_root.join("target").join("evolution")
}

/// Build a concise negative-history prompt listing recently failed mutations.
/// Prevents the hypothesis generator from getting trapped in local loops
/// (e.g. repeatedly attempting the same failing patch across multiple generations).
pub fn format_recent_failure_history(attempts_file: &Path, max_entries: usize) -> String {
    let content = match crate::tools::file::read_to_string_capped(attempts_file, 64 * 1024 * 1024) {
        Ok(c) => c,
        Err(e) if !attempts_file.exists() => {
            let _ = e;
            return String::new();
        }
        Err(e) => {
            tracing::warn!(
                "Failed to read attempts file {} for failure history: {e}",
                attempts_file.display()
            );
            return String::new();
        }
    };
    let mut failures = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in content.lines().rev() {
        if let Ok(node) = serde_json::from_str::<AttemptNode>(line) {
            // Filter out control anchors and environment errors
            if node.branch_id == "control"
                || node.failure_class == Some(FailureClass::EnvironmentError)
                || node.status == AttemptStatus::InternalError
            {
                continue;
            }
            if node.status != AttemptStatus::Evaluated && node.status != AttemptStatus::Baseline {
                let desc = node.description.trim();
                let reason = node.failure_reason.as_deref().unwrap_or("failed");
                // Name the files the patch ACTUALLY touched, not just the
                // description. Dedup rejects only byte-identical diffs, so a
                // re-worded attempt at the same function slips past it — the
                // observed run re-attacked one function 30 times under 30
                // descriptions. The file list is what makes the repeat visible
                // to the next generation.
                let touched = node
                    .patch
                    .as_deref()
                    .map(patch_edited_paths)
                    .unwrap_or_default();
                let where_clause = if touched.is_empty() {
                    String::new()
                } else {
                    format!(
                        " [touched: {}]",
                        touched
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                // One line of the captured tail, so the digest says WHAT broke
                // and not only that something did. `output_tail` was captured on
                // the test-failure path but never reached this digest — the
                // model saw five restatements of failure with no detail.
                let why_clause = node
                    .output_tail
                    .as_deref()
                    .and_then(failure_excerpt)
                    .map(|why| format!(" [why: {why}]"))
                    .unwrap_or_default();
                let entry = format!(
                    "- Attempted: \"{desc}\"{where_clause} -> FAILED ({reason}).{why_clause} Do not \
                     repeat."
                );
                if seen.insert(entry.clone()) {
                    failures.push(entry);
                    if failures.len() >= max_entries {
                        break;
                    }
                }
            }
        }
    }
    if failures.is_empty() {
        String::new()
    } else {
        failures.reverse();
        format!(
            "## Previous Failed Hypotheses (DO NOT REPEAT)\n{}\nRe-wording an attempt does not make \
             it new: entries naming the same file were the same target. Explore different \
             functions, files, or optimization approaches.\n",
            failures.join("\n")
        )
    }
}

/// Loads SHA-256 hashes of patches from attempts that previously failed due to code defects.
/// Excludes environment/infrastructure failures and control anchors so transient errors can be retried.
pub(crate) fn load_failed_diff_shas(attempts_file: &Path) -> std::collections::HashSet<String> {
    let mut failed = std::collections::HashSet::new();
    let Ok(content) = crate::tools::file::read_to_string_capped(attempts_file, 64 * 1024 * 1024)
    else {
        return failed;
    };
    for line in content.lines() {
        if let Ok(node) = serde_json::from_str::<AttemptNode>(line) {
            if node.status != AttemptStatus::Evaluated
                && node.status != AttemptStatus::Baseline
                && node.status != AttemptStatus::InternalError
                && node.failure_class != Some(FailureClass::EnvironmentError)
                && node.branch_id != "control"
                && !node.diff_sha256.is_empty()
            {
                failed.insert(node.diff_sha256);
            }
        }
    }
    failed
}

fn truncate_lines_to_token_budget(numbered: &str, token_budget: usize) -> (String, usize) {
    let lines: Vec<&str> = numbered.lines().collect();
    if lines.is_empty() || token_budget == 0 {
        return (String::new(), 0);
    }
    if crate::token_count::estimate_content_tokens(numbered) <= token_budget {
        return (numbered.to_string(), lines.len());
    }
    let mut lo = 0usize;
    let mut hi = lines.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let candidate = lines[..mid].join("\n");
        if crate::token_count::estimate_content_tokens(&candidate) <= token_budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        (String::new(), 0)
    } else {
        (lines[..lo].join("\n"), lo)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MutationTargetsRead {
    pub context: String,
    pub omitted_targets: Vec<PathBuf>,
    pub truncated_targets: Vec<PathBuf>,
}

impl MutationTargetsRead {
    pub(crate) fn incomplete_targets(&self) -> Vec<PathBuf> {
        let mut all = self.omitted_targets.clone();
        for p in &self.truncated_targets {
            if !all.contains(p) {
                all.push(p.clone());
            }
        }
        all
    }
}

pub fn read_mutation_targets(
    targets: &super::MutationTargets,
    repo_root: &Path,
    llm: &LlmConfig,
) -> String {
    let system_prompt = if super::micro_mode::is_micro_model(&llm.model) {
        super::micro_mode::build_micro_system_prompt(1)
    } else {
        build_system_prompt(1)
    };
    read_mutation_targets_fitting_prompt(targets, repo_root, llm, &system_prompt, |ctx| {
        build_user_prompt("", "", ctx)
    })
    .context
}

pub(crate) fn read_mutation_targets_fitting_prompt(
    targets: &super::MutationTargets,
    repo_root: &Path,
    llm: &LlmConfig,
    system_prompt: &str,
    assemble_user_prompt: impl Fn(&str) -> String,
) -> MutationTargetsRead {
    let empty_user_prompt = assemble_user_prompt("");
    let overhead_tokens = measure_evolution_prompt_tokens(system_prompt, &empty_user_prompt);
    let mut target_budget =
        mutation_target_token_budget(llm.context_length, llm.max_tokens, overhead_tokens);
    let mut read = read_mutation_targets_detailed(targets, repo_root, target_budget);
    if llm.max_tokens == 0 {
        return read;
    }
    let required_output = llm.max_tokens.min(llm.context_length / 2).max(1);
    let max_input_tokens = llm.context_length.saturating_sub(required_output);
    for _ in 0..4 {
        if read.context.is_empty() {
            break;
        }
        let assembled_user = assemble_user_prompt(&read.context);
        let assembled_tokens = measure_evolution_prompt_tokens(system_prompt, &assembled_user);
        if assembled_tokens <= max_input_tokens {
            break;
        }
        let excess = assembled_tokens - max_input_tokens;
        let used_tokens = crate::token_count::estimate_content_tokens(&read.context);
        let next_budget = target_budget.min(used_tokens).saturating_sub(excess);
        if next_budget == target_budget {
            break;
        }
        target_budget = next_budget;
        read = read_mutation_targets_detailed(targets, repo_root, target_budget);
    }
    read
}

pub(crate) fn select_micro_targets_fitting_prompt(
    all_paths: &[PathBuf],
    source_dir: &Path,
    llm: &LlmConfig,
    system_prompt: &str,
    assemble_user_prompt: impl Fn(&str) -> String,
) -> (super::micro_mode::MicroTargetSelection, usize) {
    let empty_user_prompt = assemble_user_prompt("");
    let prompt_overhead = measure_evolution_prompt_tokens(system_prompt, &empty_user_prompt);
    let mut micro_budget =
        mutation_target_token_budget(llm.context_length, llm.max_tokens, prompt_overhead);
    let mut selection =
        super::micro_mode::select_micro_targets_detailed(all_paths, source_dir, micro_budget);
    if llm.max_tokens == 0 {
        return (selection, micro_budget);
    }
    let required_output = llm.max_tokens.min(llm.context_length / 2).max(1);
    let max_input_tokens = llm.context_length.saturating_sub(required_output);
    for _ in 0..4 {
        if selection.targets.is_empty() {
            break;
        }
        let micro_context = super::micro_mode::build_micro_context(&selection.targets);
        let assembled_user = assemble_user_prompt(&micro_context);
        let assembled_tokens = measure_evolution_prompt_tokens(system_prompt, &assembled_user);
        if assembled_tokens <= max_input_tokens {
            break;
        }
        let excess = assembled_tokens - max_input_tokens;
        let next_budget = micro_budget
            .min(selection.total_tokens)
            .saturating_sub(excess);
        if next_budget == micro_budget {
            break;
        }
        micro_budget = next_budget;
        selection =
            super::micro_mode::select_micro_targets_detailed(all_paths, source_dir, micro_budget);
    }
    (selection, micro_budget)
}

pub fn read_mutation_targets_with_budget(
    targets: &super::MutationTargets,
    repo_root: &Path,
    token_budget: usize,
) -> String {
    read_mutation_targets_detailed(targets, repo_root, token_budget).context
}

pub(crate) fn read_mutation_targets_detailed(
    targets: &super::MutationTargets,
    repo_root: &Path,
    token_budget: usize,
) -> MutationTargetsRead {
    // Collect all files with their measured token sizes, then sort smallest-first
    // so we maximise the number of files sent in full within the token budget.
    let mut unique_paths: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for p in targets
        .prompt_logic
        .iter()
        .chain(targets.tool_code.iter())
        .chain(targets.cognitive.iter())
    {
        let key = p.to_string_lossy().to_string();
        if seen.insert(key) {
            unique_paths.push(p.clone());
        }
    }

    let mut omitted_targets: Vec<PathBuf> = Vec::new();
    let mut file_entries: Vec<(PathBuf, String, usize, usize, Vec<String>)> = Vec::new();
    for file in unique_paths {
        // Contain the target inside the repo: an `[evolution]` config entry that
        // is absolute or uses `..` must not read arbitrary host files into the
        // model prompt.
        let Some(full_path) = contained_path(repo_root, &file) else {
            log_warning(&format!(
                "Refusing mutation target outside the repository: {}",
                file.display()
            ));
            omitted_targets.push(file);
            continue;
        };
        match crate::tools::file::read_to_string_capped(
            &full_path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        ) {
            Ok(contents) => {
                let len = contents.len();
                let tok = crate::token_count::estimate_content_tokens(&contents);
                let signatures = extract_function_signatures(&contents);
                file_entries.push((file, contents, tok, len, signatures));
            }
            Err(e) => {
                log_warning(&format!("Could not read {}: {}", file.display(), e));
                omitted_targets.push(file);
            }
        }
    }

    // Sort by measured token count ascending (breaking ties by byte length)
    file_entries.sort_by_key(|(_, _, tok, len, _)| (*tok, *len));

    let mut context = String::new();
    let mut files_full = 0usize;
    let mut files_truncated = 0usize;
    let mut total_signatures = 0usize;
    let mut truncated_targets: Vec<PathBuf> = Vec::new();

    for (file, contents, content_tokens, _len, signatures) in &file_entries {
        let used_tokens = crate::token_count::estimate_content_tokens(&context);
        let remaining_tokens = token_budget.saturating_sub(used_tokens);
        if remaining_tokens == 0 {
            log_warning(&format!(
                "Context token budget exhausted (~{} / {} tokens), omitting {}",
                used_tokens,
                token_budget,
                file.display()
            ));
            omitted_targets.push(file.clone());
            continue;
        }

        // Add function signatures as a summary before the source
        let sig_summary = if !signatures.is_empty() {
            let sigs: String = signatures
                .iter()
                .take(20) // Limit to 20 signatures per file
                .map(|s| format!("  {}", s))
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "\n// Function signatures ({} total):\n{}\n",
                signatures.len(),
                sigs
            )
        } else {
            String::new()
        };

        // Add line numbers to source — helps the LLM generate accurate @@ hunk headers
        let numbered = add_line_numbers(contents);
        let full_block = format!(
            "\n### {}\n{}\n```rust\n{}\n```\n",
            file.display(),
            sig_summary,
            numbered
        );
        let full_block_tokens = crate::token_count::estimate_content_tokens(&full_block);

        if full_block_tokens <= remaining_tokens {
            files_full += 1;
            total_signatures += signatures.len();
            context.push_str(&full_block);
            continue;
        }

        let total_lines = contents.lines().count();
        let truncated_wrapper_probe = format!(
            "\n### {}\n{}\n```rust\n\n// ... [truncated at line {}/{}, ~{} total tokens]\n```\n",
            file.display(),
            sig_summary,
            total_lines,
            total_lines,
            content_tokens
        );
        let wrapper_tokens = crate::token_count::estimate_content_tokens(&truncated_wrapper_probe);
        if remaining_tokens <= wrapper_tokens {
            log_warning(&format!(
                "Context token budget reached (~{} / {} tokens), omitting {}",
                used_tokens,
                token_budget,
                file.display()
            ));
            omitted_targets.push(file.clone());
            continue;
        }

        let file_token_budget = remaining_tokens.saturating_sub(wrapper_tokens);
        let (truncated, shown_lines) = truncate_lines_to_token_budget(&numbered, file_token_budget);
        if shown_lines == 0 {
            omitted_targets.push(file.clone());
            continue;
        }

        let truncated_block = format!(
            "\n### {}\n{}\n```rust\n{}\n// ... [truncated at line {}/{}, ~{} total tokens]\n```\n",
            file.display(),
            sig_summary,
            truncated,
            shown_lines,
            total_lines,
            content_tokens
        );
        if crate::token_count::estimate_content_tokens(&truncated_block) > remaining_tokens {
            omitted_targets.push(file.clone());
            continue;
        }

        files_truncated += 1;
        truncated_targets.push(file.clone());
        total_signatures += signatures.len();
        context.push_str(&truncated_block);
    }

    // Prepend recent git changes ONLY when every configured target fit in full
    // and the git log block fits in leftover token budget (capped at token_budget / 3).
    if omitted_targets.is_empty() && truncated_targets.is_empty() && !file_entries.is_empty() {
        if let Some(recent_changes) = get_recent_git_changes(repo_root, 10) {
            let git_block = format!("## Recent Git Changes\n{}\n\n", recent_changes);
            let git_tokens = crate::token_count::estimate_content_tokens(&git_block);
            let used_tokens = crate::token_count::estimate_content_tokens(&context);
            let remaining_tokens = token_budget.saturating_sub(used_tokens);
            if git_tokens <= token_budget / 3 && git_tokens <= remaining_tokens {
                let with_git = format!("{git_block}{context}");
                if crate::token_count::estimate_content_tokens(&with_git) <= token_budget {
                    context = with_git;
                }
            }
        }
    }

    log_phase(&format!(
        "Source context: {} chars (~{} tokens) from {} files ({} full, {} truncated, {} omitted, {} signatures)",
        context.len(),
        crate::token_count::estimate_content_tokens(&context),
        files_full + files_truncated,
        files_full,
        files_truncated,
        omitted_targets.len(),
        total_signatures,
    ));
    MutationTargetsRead {
        context,
        omitted_targets,
        truncated_targets,
    }
}

/// Add line numbers to source code (e.g. "  1| fn main() {")
fn add_line_numbers(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let width = format!("{}", lines.len()).len();
    let mut out = String::with_capacity(source.len() + lines.len() * (width + 2));
    for (i, line) in lines.iter().enumerate() {
        out.push_str(&format!("{:>width$}| {}\n", i + 1, line, width = width));
    }
    out
}

/// Truncate a string to at most `max_chars` on a line boundary
#[cfg_attr(not(test), allow(dead_code))]
fn truncate_to_line_boundary(s: &str, max_chars: usize) -> &str {
    if s.len() <= max_chars {
        return s;
    }
    // Back off to a UTF-8 char boundary FIRST: a raw `&s[..max_chars]` slice
    // panics when max_chars lands mid-codepoint (multibyte source), which used
    // to abort the whole evolve run before any LLM call was even made.
    let s = truncate_char_boundary(s, max_chars);
    // Find the last newline before the limit
    match s.rfind('\n') {
        Some(pos) => &s[..pos],
        None => s,
    }
}

/// Byte-truncate `s` to at most `max_bytes`, backing off to a UTF-8 char
/// boundary. A raw `&s[..n]` byte slice PANICS when `n` lands mid-codepoint —
/// the same class of bug fixed in `agent/checkpointing.rs`
/// (`truncate_bytes_char_boundary`); duplicated here because that helper is
/// feature-gated and private to the checkpointing module.
fn truncate_char_boundary(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

pub fn build_system_prompt(population_size: usize) -> String {
    format!(
        r#"You are an evolution engine that generates code mutation hypotheses for a Rust project called selfware.

Your task is to propose exactly {n} mutation hypotheses as improvements. Each hypothesis uses search-and-replace edits.

SOURCE CODE FORMAT:
- Each file is shown with line numbers like "  42| fn foo() {{"
- Line numbers are for your reference only — do NOT include them in search/replace strings
- Some files are truncated — only modify code you can see in full
- CRITICAL: The search string must match EXACT line content from the source files, NOT paraphrased or reformatted code

EDIT FORMAT (critical — edits that can't be found are discarded):
- Each hypothesis has an "edits" array of search-and-replace operations
- "search" must be an EXACT substring of the target file (copy-paste accuracy required)
- "replace" is what replaces that exact substring
- Keep edits small and focused — change the minimum necessary code
- The search string must be unique in the file (not ambiguous)
- Use \n for newlines inside strings (JSON escaped)
- Do NOT include line number prefixes (like "42| ") in search/replace strings
- CRITICAL: When constructing search strings, copy the EXACT text from the source code including:
  - Exact whitespace (spaces vs tabs, indentation level)
  - Exact punctuation and formatting
  - Exact line breaks
  - Do NOT reformat or paraphrase the code you're searching for

RULES:
1. Each hypothesis must target files from the provided source code
2. Never modify files under src/evolution/, src/safety/, system_tests/, or benches/sab_
3. Focus on: bug fixes, performance improvements, correctness, reducing allocations
4. Each hypothesis must be independent — do not assume other hypotheses are applied
5. Only modify code you can fully see — never guess at truncated content

Respond with a JSON array of exactly {n} objects:
- "description": string — what the change does and why
- "edits": array of {{"file": "relative/path.rs", "search": "exact old text", "replace": "new text"}}
- "target_files": string array — relative paths of files changed
- "property_test": string or null — optional property test

Return ONLY the JSON array. No markdown, no commentary, no thinking.

/no_think"#,
        n = population_size
    )
}

pub fn build_user_prompt(telemetry: &str, history: &str, source_context: &str) -> String {
    let mut prompt = String::new();

    if !telemetry.is_empty() {
        prompt.push_str("## Current Telemetry\n\n");
        prompt.push_str(telemetry);
        prompt.push_str("\n\n");
    }

    if !history.is_empty() {
        prompt.push_str(history);
        prompt.push_str("\n\n");
    }

    prompt.push_str("## Source Code (mutation targets)\n");
    prompt.push_str(source_context);

    prompt
}

pub fn build_action_user_prompt(
    telemetry: &str,
    history: &str,
    source_context: &str,
    parent_context: &str,
) -> String {
    let mut prompt = build_user_prompt(telemetry, history, source_context);
    if !parent_context.trim().is_empty() {
        prompt.push_str("\n\n## Parent Refinement Context & Task\n");
        prompt.push_str(parent_context);
    }
    prompt
}

/// Measure the exact two-message request (`[system, user]`) sent by `call_llm`
/// via `crate::token_count::estimate_messages_tokens`, with no unmeasured pad.
pub(crate) fn measure_evolution_prompt_tokens(system_prompt: &str, user_prompt: &str) -> usize {
    let messages = [
        crate::api::types::Message::system(system_prompt),
        crate::api::types::Message::user(user_prompt),
    ];
    crate::token_count::estimate_messages_tokens(&messages)
}

pub(crate) fn resolve_evolution_max_tokens(
    llm: &LlmConfig,
    input_tokens: usize,
) -> Result<usize, String> {
    if llm.max_tokens == 0 {
        return Err("Evolution max_tokens must be at least 1".to_string());
    }
    let required_output = llm.max_tokens.min(llm.context_length / 2).max(1);
    if input_tokens.saturating_add(required_output) > llm.context_length {
        return Err(format!(
            "Evolution prompt (~{input_tokens} tokens) + output reserve ({required_output}) exceeds configured context_length ({})",
            llm.context_length
        ));
    }
    let available_output = llm.context_length.saturating_sub(input_tokens);
    Ok(llm.max_tokens.min(available_output))
}

async fn call_llm(
    llm: &LlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, String> {
    crate::config::api_key::assert_credential_endpoint_safe(&llm.endpoint, llm.api_key.is_some())
        .map_err(|e| e.to_string())?;
    let url = format!("{}/chat/completions", llm.endpoint.trim_end_matches('/'));

    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    if let Some(ref key) = llm.api_key {
        headers.insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_str(&format!("Bearer {}", key))
                .map_err(|e| format!("Invalid API key header: {}", e))?,
        );
    }

    let input_tokens = measure_evolution_prompt_tokens(system_prompt, user_prompt);
    let effective_max_tokens = resolve_evolution_max_tokens(llm, input_tokens)?;
    if effective_max_tokens < llm.max_tokens {
        log_warning(&format!(
            "Clamped evolution max_tokens from {} to {} to fit context_length {} (~{} input tokens)",
            llm.max_tokens, effective_max_tokens, llm.context_length, input_tokens
        ));
    }

    let body = serde_json::json!({
        "model": llm.model,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": user_prompt}
        ],
        "max_tokens": effective_max_tokens,
        "temperature": llm.temperature,
        // Disable Qwen3's thinking mode to maximize output tokens for JSON
        "chat_template_kwargs": {"enable_thinking": false},
    });

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {}", e))?;

    let resp = client
        .post(&url)
        .headers(headers)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("HTTP request failed: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let safe_body =
            crate::llm_doctor::format_redacted_http_error_body(&body, llm.api_key.as_deref());
        return Err(format!("LLM API returned {}: {}", status, safe_body));
    }

    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse LLM response JSON: {}", e))?;

    json["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "No content in LLM response".to_string())
}

pub fn parse_hypotheses_response(response: &str) -> Vec<Hypothesis> {
    // Find JSON array in the response — handles markdown fences, thinking, preamble
    let json_str = match extract_json_array(response) {
        Some(s) => s,
        None => {
            log_warning("Could not find JSON array in LLM response");
            return vec![];
        }
    };

    let parsed: Vec<serde_json::Value> = match serde_json::from_str(&json_str) {
        Ok(v) => v,
        Err(e) => {
            log_warning(&format!("Failed to parse hypotheses JSON: {}", e));
            return vec![];
        }
    };

    parsed
        .into_iter()
        .enumerate()
        .filter_map(|(i, v)| {
            let description = v["description"].as_str()?.to_string();
            let target_files: Vec<PathBuf> = v["target_files"]
                .as_array()?
                .iter()
                .filter_map(|f| f.as_str().map(PathBuf::from))
                .collect();
            let property_test = v["property_test"].as_str().map(|s| s.to_string());

            // Support both formats:
            // 1. New: "edits" array of {file, search, replace}
            // 2. Legacy: "patch" string (unified diff)
            let patch = if let Some(edits) = v["edits"].as_array() {
                // Serialize edits as JSON for the patch field
                serde_json::to_string(edits).ok()?
            } else {
                // Fallback to legacy unified diff format
                v["patch"].as_str()?.to_string()
            };

            if patch.is_empty() {
                return None;
            }

            Some(Hypothesis {
                id: format!("hyp-{}", i),
                description,
                patch,
                target_files,
                property_test,
            })
        })
        .collect()
}

fn extract_json_array(text: &str) -> Option<String> {
    // Try to find a JSON array, handling markdown fences
    let text = text.trim();

    // Strip markdown code fences if present
    let stripped = if text.contains("```") {
        let mut inside_fence = false;
        let mut content = String::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                inside_fence = !inside_fence;
                continue;
            }
            if inside_fence {
                content.push_str(line);
                content.push('\n');
            }
        }
        if content.is_empty() {
            text.to_string()
        } else {
            content
        }
    } else {
        text.to_string()
    };

    // Find the first '[' and its matching ']'
    let start = stripped.find('[')?;
    let mut depth = 0;
    let mut end = None;
    for (i, ch) in stripped[start..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + i + 1);
                    break;
                }
            }
            _ => {}
        }
    }

    end.map(|e| stripped[start..e].to_string())
}

pub fn format_evolution_history(hall_of_fame: &[GenerationWinner]) -> String {
    if hall_of_fame.is_empty() {
        return String::from("No evolution history yet. This is generation 1.");
    }

    let mut prompt = String::from("## Evolution History (most recent first)\n\n");
    for winner in hall_of_fame.iter().rev().take(10) {
        let sab_measured = winner.report_path.is_some() || winner.run_id.is_some();
        let score_str = if sab_measured {
            format!("SAB {:+.1}", winner.sab_delta)
        } else {
            format!("compile/test {:+.1} pp", winner.sab_delta)
        };
        let token_str = winner
            .token_delta
            .map_or_else(|| "unmeasured".to_string(), |d| format!("{d:+.0}"));
        prompt.push_str(&format!(
            "- Gen {}: {} ({score_str}, tokens {token_str})\n",
            winner.generation, winner.description
        ));
    }
    prompt
}

/// Strip line-number prefixes the LLM may have left in the patch.
/// Matches patterns like "  42| " at the start of context/add/delete lines.
#[allow(dead_code)] // kept for the next patch-ingestion hardening pass
fn sanitize_patch(patch: &str) -> String {
    let mut out = String::with_capacity(patch.len());
    for line in patch.lines() {
        // Hunk headers, file headers — pass through unchanged
        if line.starts_with("@@")
            || line.starts_with("---")
            || line.starts_with("+++")
            || line.starts_with("diff ")
        {
            out.push_str(line);
            out.push('\n');
            continue;
        }

        // Context/add/delete lines: strip line-number prefix if present
        // Patterns:  " 123| code", "+  45| code", "- 789| code"
        let (prefix, rest) =
            if let Some(r) = line.strip_prefix('+').or_else(|| line.strip_prefix('-')) {
                (&line[..1], r)
            } else if let Some(r) = line.strip_prefix(' ') {
                (" ", r)
            } else {
                // Unrecognized line — pass through
                out.push_str(line);
                out.push('\n');
                continue;
            };

        // Check if `rest` looks like "  NNN| actual_code"
        let stripped = rest.trim_start();
        if let Some(pipe_pos) = stripped.find('|') {
            let before_pipe = &stripped[..pipe_pos];
            if !before_pipe.is_empty() && before_pipe.chars().all(|c| c.is_ascii_digit()) {
                // It's a line-number prefix — strip "NNN| " and keep the rest
                let after_pipe = &stripped[pipe_pos + 1..];
                // The format is "NNN| code" — there's exactly one space after |
                let code = after_pipe.strip_prefix(' ').unwrap_or(after_pipe);
                out.push_str(prefix);
                out.push_str(code);
                out.push('\n');
                continue;
            }
        }

        // No line-number prefix — pass through unchanged
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Extract the paths a mutation payload ACTUALLY edits, for the
/// protected-path gate. The hypothesis `target_files` field is LLM-declared
/// metadata that is never cross-checked against the payload — an empty or
/// benign list passes trivially while the patch edits anything (whole-repo
/// review, Evolution P1). This parses the payload itself:
/// 1. Search-and-replace JSON edits: every entry's `file` field.
/// 2. Unified diffs: every `+++ b/<path>` header, plus `--- a/<path>` for
///    pure deletions (whose `+++` target is `/dev/null`).
///
/// Strip a single leading path component using `-p1` semantics (matching
/// `git apply` and `patch -p1`).
fn strip_p1_component(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let without_leading = trimmed.trim_start_matches(['/', '\\']);
    let idx = without_leading.find(['/', '\\'])?;
    let rest = without_leading[idx + 1..]
        .trim_start_matches(['/', '\\'])
        .trim();
    (!rest.is_empty()).then_some(rest)
}

fn push_unique_path(paths: &mut Vec<PathBuf>, candidate: &str) {
    let candidate = candidate.trim();
    if !candidate.is_empty() && candidate != "/dev/null" {
        let path = PathBuf::from(candidate);
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
}

fn push_unique_diff_path(paths: &mut Vec<PathBuf>, raw: &str, prefix: &str, strip_p1: bool) {
    let without_ts = raw.split('\t').next().unwrap_or("").trim();
    if without_ts.is_empty() || without_ts == "/dev/null" {
        return;
    }
    // Preserve C-quoted paths so `is_protected` rejects them immediately.
    if without_ts.starts_with('"') {
        push_unique_path(paths, without_ts);
        return;
    }
    if !prefix.is_empty() {
        if let Some(stripped) = without_ts.strip_prefix(prefix) {
            push_unique_path(paths, stripped);
            // Collapse extra slashes after `a/` or `b/` (e.g. `a//src/linked/victim.rs`)
            // because `-p1` collapses consecutive slashes after the stripped component.
            let collapsed = stripped.trim_start_matches(['/', '\\']);
            if collapsed != stripped {
                push_unique_path(paths, collapsed);
            }
            return;
        }
    }
    // Non-standard diff prefix (e.g. `--- x/src/linked/victim.rs` / `+++ y/...`):
    // emit BOTH the raw path AND the `-p1`-stripped path (stripping any single
    // leading component, matching `git apply` and `patch -p1`) so custom
    // prefixes can never bypass `is_protected` or `contained_nonsymlink_path`.
    push_unique_path(paths, without_ts);
    if strip_p1 {
        if let Some(p1) = strip_p1_component(without_ts) {
            push_unique_path(paths, p1);
        }
    }
}

pub(crate) fn patch_edited_paths(patch: &str) -> Vec<PathBuf> {
    // Search-and-replace format (mirrors apply_edits' dispatch).
    if let Ok(edits) = serde_json::from_str::<Vec<serde_json::Value>>(patch) {
        if !edits.is_empty() && edits[0].get("search").is_some() {
            return edits
                .iter()
                .filter_map(|e| e["file"].as_str().map(PathBuf::from))
                .collect();
        }
    }

    // Unified diff.
    let mut paths = Vec::new();
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("+++ ") {
            push_unique_diff_path(&mut paths, rest, "b/", true);
        } else if let Some(rest) = line.strip_prefix("--- ") {
            push_unique_diff_path(&mut paths, rest, "a/", true);
        } else if let Some(rest) = line.strip_prefix("diff --git ") {
            let trimmed = rest.trim();
            if trimmed.contains('"') {
                push_unique_diff_path(&mut paths, trimmed, "", false);
            } else if let Some((left, right)) = trimmed.split_once(" b/") {
                push_unique_diff_path(&mut paths, left, "a/", true);
                push_unique_diff_path(&mut paths, right, "", false);
            } else {
                let tokens: Vec<&str> = trimmed.split_whitespace().collect();
                if tokens.len() == 2 {
                    push_unique_diff_path(&mut paths, tokens[0], "a/", true);
                    push_unique_diff_path(&mut paths, tokens[1], "b/", true);
                } else {
                    push_unique_diff_path(&mut paths, trimmed, "", true);
                }
            }
        } else if let Some(rest) = line.strip_prefix("Index: ") {
            push_unique_diff_path(&mut paths, rest, "", true);
        } else if let Some(rest) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("rename to "))
            .or_else(|| line.strip_prefix("copy from "))
            .or_else(|| line.strip_prefix("copy to "))
        {
            push_unique_diff_path(&mut paths, rest, "", false);
        }
    }
    paths
}

/// The protected-path gate for a hypothesis. Enforced on the paths the
/// patch ACTUALLY edits (see [`patch_edited_paths`]); the LLM-declared
/// `target_files` metadata is kept only as an additional signal.
#[allow(dead_code)]
fn hypothesis_touches_protected(h: &Hypothesis) -> bool {
    h.target_files.iter().any(|f| is_protected(f))
        || patch_edited_paths(&h.patch).iter().any(|f| is_protected(f))
}

/// Validate a hypothesis against both `PROTECTED_PATHS` and (when supplied)
/// the configured [`super::MutationTargets`] allowlist (`prompt_logic` +
/// `tool_code` + `cognitive`). Returns `Some(reason)` when rejected.
pub(crate) fn hypothesis_safety_rejection(
    h: &Hypothesis,
    targets: Option<&super::MutationTargets>,
) -> Option<String> {
    if h.target_files.iter().any(|f| is_protected(f))
        || patch_edited_paths(&h.patch).iter().any(|f| is_protected(f))
    {
        return Some("Touches protected paths".into());
    }
    if let Some(targets) = targets {
        for declared in &h.target_files {
            if !targets.allows_path(declared) {
                return Some(format!(
                    "Declared target_file '{}' is outside configured MutationTargets",
                    declared.display()
                ));
            }
        }
        let edited = patch_edited_paths(&h.patch);
        if edited.is_empty() {
            return Some("Patch edits no recognizable target paths".into());
        }
        for path in &edited {
            if !targets.allows_path(path) {
                return Some(format!(
                    "Patch edits '{}' outside configured MutationTargets",
                    path.display()
                ));
            }
        }
    }
    None
}

/// Apply edits to a directory. The `patch` field may be:
/// 1. A JSON array of {file, search, replace} edits (new format)
/// 2. A unified diff string (legacy format)
pub fn apply_edits(dir: &Path, patch: &str) -> bool {
    apply_edits_with_targets(dir, patch, None)
}

/// Apply edits to a directory while enforcing an optional [`super::MutationTargets`]
/// allowlist in addition to [`is_protected`].
pub fn apply_edits_with_targets(
    dir: &Path,
    patch: &str,
    targets: Option<&super::MutationTargets>,
) -> bool {
    // Try search-and-replace format first
    if let Ok(edits) = serde_json::from_str::<Vec<serde_json::Value>>(patch) {
        if !edits.is_empty() && edits[0].get("search").is_some() {
            return apply_search_replace_with_targets(dir, &edits, targets);
        }
    }

    // Fall back to strict unified diff
    apply_unified_diff_with_targets(dir, patch, targets)
}

/// Apply search-and-replace edits: for each edit, find the `search` string
/// in the file and replace it with `replace`. Supports unique fuzzy whitespace matching.
#[allow(dead_code)]
fn apply_search_replace(dir: &Path, edits: &[serde_json::Value]) -> bool {
    apply_search_replace_with_targets(dir, edits, None)
}

fn apply_search_replace_with_targets(
    dir: &Path,
    edits: &[serde_json::Value],
    targets: Option<&super::MutationTargets>,
) -> bool {
    // Collect all edits per file, then apply them all at once
    let mut file_edits: std::collections::HashMap<String, Vec<(&str, &str)>> =
        std::collections::HashMap::new();

    for edit in edits {
        let file = match edit["file"].as_str() {
            Some(f) => f,
            None => return false,
        };
        if is_protected(Path::new(file)) {
            log_warning(&format!("Refusing edit to protected path: {}", file));
            return false;
        }
        if let Some(allowed) = targets {
            if !allowed.allows_path(Path::new(file)) {
                log_warning(&format!(
                    "Refusing edit to path outside configured MutationTargets: {}",
                    file
                ));
                return false;
            }
        }
        let search = match edit["search"].as_str() {
            Some(s) => s,
            None => return false,
        };
        let replace = match edit["replace"].as_str() {
            Some(r) => r,
            None => return false,
        };
        file_edits
            .entry(file.to_string())
            .or_default()
            .push((search, replace));
    }

    for (file, edits) in &file_edits {
        if is_protected(Path::new(file)) {
            log_warning(&format!("Refusing edit to protected path: {}", file));
            return false;
        }
        if let Some(allowed) = targets {
            if !allowed.allows_path(Path::new(file)) {
                log_warning(&format!(
                    "Refusing edit to path outside configured MutationTargets: {}",
                    file
                ));
                return false;
            }
        }
        // Contain the model-produced edit path inside the working dir and
        // reject any path that traverses a symlink component.
        let Some(path) = contained_nonsymlink_path(dir, Path::new(file)) else {
            log_warning(&format!(
                "Refusing edit to symlink or path outside the working directory: {}",
                file
            ));
            return false;
        };
        let content = match crate::tools::file::read_to_string_capped(
            &path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        ) {
            Ok(c) => c,
            Err(_) => return false,
        };

        let mut modified = content.clone();
        for (search, replace) in edits {
            // Try exact match first
            if modified.contains(search) {
                let count = modified.matches(search).count();
                if count > 1 {
                    log_warning(&format!(
                        "  Ambiguous search string in {} ({} matches): {:?}...",
                        file,
                        count,
                        truncate_char_boundary(search, 80)
                    ));
                    return false;
                }
                modified = modified.replacen(search, replace, 1);
                continue;
            }

            // Fuzzy match: try matching by trimmed line content (ignores whitespace diffs)
            match fuzzy_find_and_replace(&modified, search, replace) {
                Some(new_content) => {
                    modified = new_content;
                    continue;
                }
                None => {
                    log_warning(&format!(
                        "  Search string not found in {}: {:?}...",
                        file,
                        truncate_char_boundary(search, 80)
                    ));
                    return false;
                }
            }
        }

        if modified == content {
            log_warning(&format!("  No changes made to {}", file));
            return false;
        }

        if contained_nonsymlink_path(dir, Path::new(file)).is_none() {
            log_warning(&format!(
                "Refusing write through symlink or out-of-bounds path: {}",
                file
            ));
            return false;
        }

        if crate::session::checkpoint::write_bytes_atomically(&path, modified.as_bytes(), 0o644)
            .is_err()
        {
            return false;
        }
    }
    true
}

/// Find `search` in `content` with fuzzy whitespace matching, then replace
/// with `replace` (adjusted to match the file's original indentation).
/// Returns `None` if zero OR more than one trimmed-line span matches, matching
/// the exact-match uniqueness invariant.
fn fuzzy_find_and_replace(content: &str, search: &str, replace: &str) -> Option<String> {
    let search_lines: Vec<&str> = search.lines().collect();
    if search_lines.is_empty() {
        return None;
    }

    let content_lines: Vec<&str> = content.lines().collect();
    let first_trimmed = search_lines[0].trim();
    if first_trimmed.is_empty() {
        return None;
    }

    // Scan content lines and count all trimmed-line matches across the file.
    let mut matched_starts = Vec::new();
    for start_idx in 0..content_lines.len() {
        if content_lines[start_idx].trim() != first_trimmed {
            continue;
        }
        if start_idx + search_lines.len() > content_lines.len() {
            continue;
        }
        let all_match = search_lines
            .iter()
            .enumerate()
            .all(|(j, search_line)| content_lines[start_idx + j].trim() == search_line.trim());
        if all_match {
            matched_starts.push(start_idx);
        }
    }

    if matched_starts.is_empty() {
        return None;
    }
    if matched_starts.len() > 1 {
        log_warning(&format!(
            "  Ambiguous fuzzy search string ({} trimmed-line matches): {:?}...",
            matched_starts.len(),
            truncate_char_boundary(search, 80)
        ));
        return None;
    }

    let start_idx = matched_starts[0];
    // Found a unique match! Now compute the indentation offset.
    // The file's indentation for the first matched line vs the search's indentation.
    let file_indent = leading_whitespace(content_lines[start_idx]);
    let search_indent = leading_whitespace(search_lines[0]);

    // Build the replacement with adjusted indentation
    let replace_lines: Vec<&str> = replace.lines().collect();
    let mut adjusted_replace = String::new();
    for (k, rline) in replace_lines.iter().enumerate() {
        let rline_trimmed_start = rline.trim_start();
        if rline_trimmed_start.is_empty() {
            adjusted_replace.push('\n');
            continue;
        }
        let replace_indent = leading_whitespace(rline);
        // If the replace line has the search indent as a base, rebase to file indent
        let new_indent = if let Some(extra) = replace_indent.strip_prefix(search_indent) {
            format!("{}{}", file_indent, extra)
        } else if k == 0 {
            file_indent.to_string()
        } else {
            replace_indent.to_string()
        };
        adjusted_replace.push_str(&new_indent);
        adjusted_replace.push_str(rline_trimmed_start);
        adjusted_replace.push('\n');
    }

    // Remove trailing newline if the search didn't end with one
    if !search.ends_with('\n') && adjusted_replace.ends_with('\n') {
        adjusted_replace.pop();
    }

    // Build the result: lines before + adjusted replace + lines after
    let mut result = String::new();
    for line in &content_lines[..start_idx] {
        result.push_str(line);
        result.push('\n');
    }
    result.push_str(&adjusted_replace);
    let end_idx = start_idx + search_lines.len();
    if end_idx < content_lines.len() {
        if !result.ends_with('\n') {
            result.push('\n');
        }
        for (k, line) in content_lines[end_idx..].iter().enumerate() {
            result.push_str(line);
            if end_idx + k + 1 < content_lines.len() {
                result.push('\n');
            }
        }
    }

    // Preserve trailing newline if original had one
    if content.ends_with('\n') && !result.ends_with('\n') {
        result.push('\n');
    }

    Some(result)
}

/// Extract the leading whitespace of a line
fn leading_whitespace(line: &str) -> &str {
    let trimmed = line.trim_start();
    &line[..line.len() - trimmed.len()]
}

/// Apply a unified diff strictly via `git apply` (no `-C1` context reduction or
/// `patch -F3` fuzz fallback, so hunks can never relocate onto a wrong site).
#[allow(dead_code)]
fn apply_unified_diff(dir: &Path, patch: &str) -> bool {
    apply_unified_diff_with_targets(dir, patch, None)
}

fn apply_unified_diff_with_targets(
    dir: &Path,
    patch: &str,
    targets: Option<&super::MutationTargets>,
) -> bool {
    if diff_contains_symlink_mode(patch) {
        log_warning("Refusing unified diff containing symlink mode 120000");
        return false;
    }
    let edited_paths = patch_edited_paths(patch);
    if edited_paths.is_empty() {
        return false;
    }
    for edited in &edited_paths {
        if is_protected(edited) || contained_nonsymlink_path(dir, edited).is_none() {
            log_warning(&format!(
                "Refusing unified diff touching protected, symlink, or out-of-bounds path: {}",
                edited.display()
            ));
            return false;
        }
        if let Some(allowed) = targets {
            if !allowed.allows_path(edited) {
                log_warning(&format!(
                    "Refusing unified diff touching path outside configured MutationTargets: {}",
                    edited.display()
                ));
                return false;
            }
        }
    }
    let patch_file = dir.join(".evolution-patch");
    if crate::session::checkpoint::write_bytes_atomically(&patch_file, patch.as_bytes(), 0o600)
        .is_err()
    {
        return false;
    }

    // Strict git apply ONLY — never fallback to `-C1` or `patch -F3`.
    let strict = evolution_git_command(dir)
        .env_remove("GIT_INDEX_FILE")
        .args(["apply", ".evolution-patch"])
        .current_dir(dir)
        .output();
    let _ = std::fs::remove_file(&patch_file);
    strict.map(|o| o.status.success()).unwrap_or(false)
}

#[allow(dead_code)]
fn apply_patch_to_worktree(worktree: &Path, patch: &str) -> bool {
    apply_patch_to_worktree_with_targets(worktree, patch, None)
}

fn apply_patch_to_worktree_with_targets(
    worktree: &Path,
    patch: &str,
    targets: Option<&super::MutationTargets>,
) -> bool {
    apply_edits_with_targets(worktree, patch, targets)
}

#[allow(dead_code)] // safety gate reserved for the direct repo-apply path
fn apply_patch_to_repo(repo_root: &Path, patch: &str) -> bool {
    if diff_contains_symlink_mode(patch) {
        log_error("Refusing to apply patch to repo: diff contains symlink mode 120000");
        return false;
    }
    // Final protected-path gate at the highest-blast-radius point: refuse
    // to apply ANY patch that edits protected files or paths outside the repo,
    // even if a future caller bypasses the hypothesis safety filter.
    let edited = patch_edited_paths(patch);
    if let Some(p) = edited
        .iter()
        .find(|f| is_protected(f) || contained_nonsymlink_path(repo_root, f).is_none())
    {
        log_error(&format!(
            "Refusing to apply patch to repo: edits protected, symlink, or out-of-bounds path {}",
            p.display()
        ));
        return false;
    }
    apply_edits(repo_root, patch)
}

/// Strip `.` (`CurDir`) components from a relative worktree path.
pub(crate) fn normalize_rel_worktree_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        if !matches!(comp, std::path::Component::CurDir) {
            out.push(comp.as_os_str());
        }
    }
    out
}

fn parse_porcelain_v1_z_paths(raw: &[u8]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut fields = raw.split(|&b| b == 0).filter(|s| !s.is_empty());
    while let Some(entry) = fields.next() {
        if entry.len() < 4 {
            continue;
        }
        let x = entry[0];
        let y = entry[1];
        let path_str = String::from_utf8_lossy(&entry[3..]);
        let norm = normalize_rel_worktree_path(Path::new(path_str.as_ref()));
        if !norm.as_os_str().is_empty() && !paths.contains(&norm) {
            paths.push(norm);
        }
        if x == b'R' || x == b'C' || y == b'R' || y == b'C' {
            if let Some(orig) = fields.next() {
                let orig_str = String::from_utf8_lossy(orig);
                let orig_norm = normalize_rel_worktree_path(Path::new(orig_str.as_ref()));
                if !orig_norm.as_os_str().is_empty() && !paths.contains(&orig_norm) {
                    paths.push(orig_norm);
                }
            }
        }
    }
    paths
}

/// List every modified, added, deleted, renamed, or untracked non-ignored path
/// currently in `worktree` relative to its root.
pub(crate) fn worktree_dirty_and_untracked_paths(worktree: &Path) -> Result<Vec<PathBuf>, String> {
    let out = evolution_git_command(worktree)
        .env_remove("GIT_INDEX_FILE")
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .current_dir(worktree)
        .output()
        .map_err(|e| format!("failed to run git status in shadow worktree: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git status failed in shadow worktree: {}",
            redacted_stderr_trimmed(&out.stderr)
        ));
    }
    Ok(parse_porcelain_v1_z_paths(&out.stdout))
}

/// Fail closed if any dirty or untracked path in `worktree` is protected,
/// disallowed by `mutation_targets`, or outside `allowed_paths`.
pub(crate) fn verify_worktree_dirty_within_targets(
    worktree: &Path,
    allowed_paths: &[PathBuf],
    mutation_targets: Option<&super::MutationTargets>,
) -> Result<Vec<PathBuf>, String> {
    let dirty = worktree_dirty_and_untracked_paths(worktree)?;
    let allowed: std::collections::BTreeSet<PathBuf> = allowed_paths
        .iter()
        .map(|p| normalize_rel_worktree_path(p.as_path()))
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    for path in &dirty {
        if is_protected(path) {
            return Err(format!(
                "Shadow worktree modified protected path '{}'",
                path.display()
            ));
        }
        if let Some(targets) = mutation_targets {
            if !targets.allows_path(path) {
                return Err(format!(
                    "Shadow worktree modified path '{}' outside configured MutationTargets",
                    path.display()
                ));
            }
        }
        if !allowed.contains(path) {
            return Err(format!(
                "Shadow worktree modified unexpected out-of-target path '{}'",
                path.display()
            ));
        }
    }
    Ok(dirty)
}

/// Capture the exact tested worktree state as a unified diff against HEAD.
///
/// Unscoped helper preserved for unit tests that exercise full-worktree capture;
/// daemon evaluation uses [`capture_tested_diff_for_targets`] to verify that no
/// out-of-target files are dirty/untracked and to stage only the target paths.
#[cfg_attr(not(test), allow(dead_code))]
fn capture_tested_diff(worktree: &Path) -> Option<String> {
    capture_tested_diff_for_targets(worktree, None, None)
        .ok()
        .flatten()
}

pub(crate) fn capture_tested_diff_for_targets(
    worktree: &Path,
    expected_targets: Option<&[PathBuf]>,
    mutation_targets: Option<&super::MutationTargets>,
) -> Result<Option<String>, String> {
    if let Some(targets) = expected_targets {
        verify_worktree_dirty_within_targets(worktree, targets, mutation_targets)?;
        let mut norm_targets: Vec<PathBuf> = Vec::new();
        for t in targets {
            let norm = normalize_rel_worktree_path(t);
            if !norm.as_os_str().is_empty() && !norm_targets.contains(&norm) {
                norm_targets.push(norm);
            }
        }
        if norm_targets.is_empty() {
            return Ok(None);
        }
        let add = evolution_git_command(worktree)
            .env_remove("GIT_INDEX_FILE")
            .args(["add", "-A", "--"])
            .args(&norm_targets)
            .current_dir(worktree)
            .output()
            .map_err(|e| {
                let msg = format!("failed to spawn git add on target paths: {e}");
                crate::safety::redact::redact_secrets(&msg).into_owned()
            })?;
        if !add.status.success() {
            return Err(format!(
                "git add on target paths failed ({}): {}",
                add.status,
                redacted_stderr_trimmed(&add.stderr)
            ));
        }
    } else {
        // Sanitized git (see evolution_git_command): this runs in the candidate
        // worktree whose files are model/project-controlled.
        let add = evolution_git_command(worktree)
            .env_remove("GIT_INDEX_FILE")
            .args(["add", "-A"])
            .current_dir(worktree)
            .output()
            .map_err(|e| {
                let msg = format!("failed to spawn git add -A: {e}");
                crate::safety::redact::redact_secrets(&msg).into_owned()
            })?;
        if !add.status.success() {
            return Err(format!(
                "git add -A failed ({}): {}",
                add.status,
                redacted_stderr_trimmed(&add.stderr)
            ));
        }
    }

    // A freshly `git init`-ed repo has no HEAD: `git diff --cached HEAD` fails
    // there and the candidate's tested diff would silently read as 'no
    // effective diff' (PatchFailed) even for a staged change. Diff against the
    // standard empty-tree object instead, so a zero-commit repo reports its
    // staged files as additions — mirroring `cli::headless::capture_patch`.
    // Genuine staging or diff command failures return `Err` with exit status
    // and redacted stderr, reserving `Ok(None)` strictly for exit 0 with empty diff.
    let head_ok = evolution_git_command(worktree)
        .env_remove("GIT_INDEX_FILE")
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(worktree)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let diff_base = if head_ok {
        "HEAD"
    } else {
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    };
    let diff = evolution_git_command(worktree)
        .env_remove("GIT_INDEX_FILE")
        .args(["diff", "--cached", "--binary", diff_base])
        .current_dir(worktree)
        .output()
        .map_err(|e| {
            let msg = format!("failed to spawn git diff --cached: {e}");
            crate::safety::redact::redact_secrets(&msg).into_owned()
        })?;
    if !diff.status.success() {
        return Err(format!(
            "git diff --cached failed ({}): {}",
            diff.status,
            redacted_stderr_trimmed(&diff.stderr)
        ));
    }
    let diff_str = String::from_utf8_lossy(&diff.stdout).into_owned();
    if diff_str.trim().is_empty() {
        return Ok(None);
    }
    if expected_targets.is_some() || mutation_targets.is_some() {
        let allowed_set: Option<std::collections::BTreeSet<PathBuf>> = expected_targets.map(|ts| {
            ts.iter()
                .map(|p| normalize_rel_worktree_path(p))
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        for edited in patch_edited_paths(&diff_str) {
            let norm = normalize_rel_worktree_path(&edited);
            if is_protected(&norm) {
                return Err(format!(
                    "Captured diff touches protected path '{}'",
                    norm.display()
                ));
            }
            if let Some(mt) = mutation_targets {
                if !mt.allows_path(&norm) {
                    return Err(format!(
                        "Captured diff touches path '{}' outside configured MutationTargets",
                        norm.display()
                    ));
                }
            }
            if let Some(ref allowed) = allowed_set {
                if !allowed.contains(&norm) {
                    return Err(format!(
                        "Captured diff touches unexpected out-of-target path '{}'",
                        norm.display()
                    ));
                }
            }
        }
    }
    Ok(Some(diff_str))
}

/// Capture the git tree object ID of the staged files in a worktree or repository.
pub(crate) fn capture_worktree_tree_id(worktree: &Path) -> Option<String> {
    // Sanitized git (see evolution_git_command): same worktree-content class
    // as capture_tested_diff.
    let output = evolution_git_command(worktree)
        .env_remove("GIT_INDEX_FILE")
        .args(["write-tree"])
        .current_dir(worktree)
        .output()
        .ok()?;
    if output.status.success() {
        let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

/// Structured outcome of promoting and committing a winner diff into the repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PromotionCommitOutcome {
    Committed,
    RolledBack(String),
    DirtyWorktreeRollbackFailed(String),
}

/// Apply the tested diff to the repo and commit ONLY the paths it edits.
/// On commit failure the apply is reverted so the user's worktree returns to
/// its pre-apply state instead of being left half-winner'd. Returns true only
/// when the winner is fully applied AND committed.
#[cfg(test)]
pub(crate) async fn commit_winner_to_repo(
    repo_root: &Path,
    tested_diff: &str,
    expected_tree: Option<&str>,
    commit_msg: &str,
) -> bool {
    matches!(
        commit_winner_to_repo_with_targets(repo_root, tested_diff, expected_tree, commit_msg, None)
            .await,
        PromotionCommitOutcome::Committed
    )
}

/// Apply the tested diff to the repo with optional `MutationTargets` allowlist
/// enforcement and explicit rollback verification on commit failure.
pub(crate) async fn commit_winner_to_repo_with_targets(
    repo_root: &Path,
    tested_diff: &str,
    expected_tree: Option<&str>,
    commit_msg: &str,
    targets: Option<&super::MutationTargets>,
) -> PromotionCommitOutcome {
    // Re-check shutdown immediately before applying and committing:
    if crate::is_shutdown_requested() {
        let msg = "Shutdown requested before commit — refusing to commit winner mutation";
        log_warning(msg);
        return PromotionCommitOutcome::RolledBack(msg.to_string());
    }

    // Re-check killswitch immediately before applying and committing:
    // even if the cycle started green, a trip during in-flight evaluation must halt mutation.
    if let Err(err) = crate::safety::killswitch::check_killswitch(Some(repo_root)) {
        let msg = format!("Killswitch active before commit: {err} — refusing to commit mutation");
        log_error(&msg);
        return PromotionCommitOutcome::RolledBack(msg);
    }

    // Require an expected evaluated tree digest upfront (fail-closed promotion gate).
    let Some(expected) = expected_tree else {
        let msg = "Missing evaluated tree verification digest — refusing to commit unbenchmarked code (fail-closed promotion gate)";
        log_error(msg);
        return PromotionCommitOutcome::RolledBack(msg.to_string());
    };
    let expected = expected.trim();
    if expected.is_empty() {
        let msg = "Empty evaluated tree verification digest — refusing to commit unbenchmarked code (fail-closed promotion gate)";
        log_error(msg);
        return PromotionCommitOutcome::RolledBack(msg.to_string());
    }

    if !apply_tested_diff_to_repo_with_targets(repo_root, tested_diff, targets) {
        return PromotionCommitOutcome::RolledBack(
            "Tested diff failed pre-apply safety/allowlist check or strict git apply".to_string(),
        );
    }
    let edited = patch_edited_paths(tested_diff);
    warn_unrelated_dirty_paths(repo_root, &edited);

    // Promote and commit using an isolated index. This guarantees that:
    // 1. The verified tree and the committed tree are byte-identical (both computed from the isolated index).
    // 2. Unrelated staged changes or staged reverts in the user's main index do not distort verification or commit.
    match commit_scoped_paths_isolated(repo_root, &edited, Some(expected), commit_msg).await {
        Ok(_) => PromotionCommitOutcome::Committed,
        Err(err) => {
            log_error(&format!(
                "Promotion commit failed: {err} — reverting applied diff"
            ));
            match revert_applied_diff(repo_root, tested_diff) {
                Ok(()) => PromotionCommitOutcome::RolledBack(err),
                Err(revert_err) => {
                    let combined = format!(
                        "commit failed ({err}); reverse-apply rollback failed ({revert_err}): worktree still contains applied winner diff"
                    );
                    log_error(&format!("CRITICAL: {combined}"));
                    PromotionCommitOutcome::DirtyWorktreeRollbackFailed(combined)
                }
            }
        }
    }
}

/// Apply the tested diff to the real repository with STRICT `git apply` — no
/// fuzzy `patch -F3` fallback. Fuzz is what let the old flow land hunks in
/// different spots than the tested worktree; a strict apply either reproduces
/// the tested byte content exactly or fails (and failure skips the commit).
/// The protected-path gate runs on the tested diff itself.
#[allow(dead_code)]
fn apply_tested_diff_to_repo(repo_root: &Path, tested_diff: &str) -> bool {
    apply_tested_diff_to_repo_with_targets(repo_root, tested_diff, None)
}

fn apply_tested_diff_to_repo_with_targets(
    repo_root: &Path,
    tested_diff: &str,
    targets: Option<&super::MutationTargets>,
) -> bool {
    if diff_contains_symlink_mode(tested_diff) {
        log_error("Refusing to apply tested diff to repo: diff contains symlink mode 120000");
        return false;
    }
    let edited = patch_edited_paths(tested_diff);
    if edited.is_empty() {
        log_error("Refusing to apply tested diff to repo: diff touches no recognizable paths");
        return false;
    }
    if let Some(p) = edited
        .iter()
        .find(|f| is_protected(f) || contained_nonsymlink_path(repo_root, f).is_none())
    {
        log_error(&format!(
            "Refusing to apply tested diff to repo: edits protected, symlink, or out-of-bounds path {}",
            p.display()
        ));
        return false;
    }
    if let Some(allowed) = targets {
        if let Some(p) = edited.iter().find(|f| !allowed.allows_path(f)) {
            log_error(&format!(
                "Refusing to apply tested diff to repo: edits path outside configured MutationTargets {}",
                p.display()
            ));
            return false;
        }
    }
    let patch_file = repo_root.join(".evolution-tested.patch");
    if crate::session::checkpoint::write_bytes_atomically(
        &patch_file,
        tested_diff.as_bytes(),
        0o600,
    )
    .is_err()
    {
        return false;
    }
    let applied = evolution_git_command(repo_root)
        .env_remove("GIT_INDEX_FILE")
        .args(["apply", ".evolution-tested.patch"])
        .current_dir(repo_root)
        .output();
    let _ = std::fs::remove_file(&patch_file);
    match applied {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            log_warning(&format!(
                "  Tested diff does not apply cleanly to the repo (worktree drift?): {}",
                redacted_stderr_trimmed(&o.stderr)
            ));
            false
        }
        Err(e) => {
            log_warning(&format!("  Failed to run git apply: {}", e));
            false
        }
    }
}

/// Reverse-apply a previously applied tested diff — used when the scoped
/// commit fails — so the user's worktree returns to its pre-apply state.
/// Returns `Err` if writing the temporary patch file or `git apply -R` fails,
/// never silently discarding a dirty-worktree failure.
pub(crate) fn revert_applied_diff(repo_root: &Path, tested_diff: &str) -> Result<(), String> {
    let patch_file = repo_root.join(".evolution-tested.patch");
    crate::session::checkpoint::write_bytes_atomically(&patch_file, tested_diff.as_bytes(), 0o600)
        .map_err(|e| format!("failed to write temporary reverse-apply patch: {e}"))?;
    let output = evolution_git_command(repo_root)
        .env_remove("GIT_INDEX_FILE")
        .args(["apply", "-R", ".evolution-tested.patch"])
        .current_dir(repo_root)
        .output();
    let _ = std::fs::remove_file(&patch_file);
    match output {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!(
            "git apply -R exited {:?}: {}",
            o.status.code(),
            redacted_stderr_trimmed(&o.stderr)
        )),
        Err(e) => Err(format!("failed to invoke git apply -R: {e}")),
    }
}

/// Warn loudly about dirty/untracked paths in the user's worktree that are
/// UNRELATED to the winner patch. They are left uncommitted — the evolution
/// commit only ever stages the paths the tested diff edits.
fn warn_unrelated_dirty_paths(repo_root: &Path, edited: &[PathBuf]) {
    let status = evolution_git_command(repo_root)
        .env_remove("GIT_INDEX_FILE")
        .args(["status", "--porcelain"])
        .current_dir(repo_root)
        .output();
    let Ok(status) = status else { return };
    if !status.status.success() {
        return;
    }
    let stdout = String::from_utf8_lossy(&status.stdout);
    let unrelated: Vec<&str> = stdout
        .lines()
        // Porcelain lines are `XY <path>` (path starts at byte 3); renames
        // show `orig -> new` — good enough for a warning list.
        .filter_map(|line| line.get(3..))
        .filter(|p| !p.is_empty())
        .filter(|p| !edited.iter().any(|e| e == Path::new(p)))
        .collect();
    if !unrelated.is_empty() {
        log_warning(&format!(
            "  {} unrelated dirty/untracked path(s) NOT included in the evolution commit: {}",
            unrelated.len(),
            unrelated
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
}

struct IsolatedIndexGuard {
    index_path: PathBuf,
}

impl IsolatedIndexGuard {
    fn new(repo_root: &Path) -> Self {
        let unique_name = format!("selfware_promote_idx_{}", uuid::Uuid::new_v4().simple());
        let dot_git = repo_root.join(".git");
        let index_path = if dot_git.is_dir() {
            dot_git.join(unique_name)
        } else {
            std::env::temp_dir().join(unique_name)
        };
        Self { index_path }
    }
}

impl Drop for IsolatedIndexGuard {
    fn drop(&mut self) {
        if self.index_path.exists() {
            let _ = std::fs::remove_file(&self.index_path);
        }
    }
}

/// RAII guard holding an advisory exclusive lock on `.selfware/runs/active_evolution.lock`
/// (ensuring only one evolution run operates on the repository at a time) and
/// `.selfware/runs/<run_id>.lock` (acting as a per-run liveness marker for orphan sweepers),
/// releasing and removing them on drop.
pub struct RunLockGuard {
    pub lock_path: PathBuf,
    pub lock_file: Option<std::fs::File>,
    #[cfg(unix)]
    lock_dev_ino: Option<(u64, u64)>,
    pub global_lock_path: PathBuf,
    pub global_lock_file: Option<std::fs::File>,
}

fn is_valid_evolution_run_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn open_evolution_lock_file_nofollow(
    path: &Path,
    create: bool,
) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(create).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(nix::libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let meta = file.metadata()?;
        if (meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT)
            != 0
            || !meta.is_file()
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing Windows reparse point or non-regular evolution lock file",
            ));
        }
    }
    Ok(file)
}

/// Acquire a non-blocking exclusive OS file-descriptor lock (`flock(LOCK_EX | LOCK_NB)`
/// on Unix; `LockFileEx(LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY)` on Windows).
pub(crate) fn try_lock_evolution_file_exclusive(
    file: &std::fs::File,
) -> std::result::Result<(), std::fs::TryLockError> {
    file.try_lock()
}

/// Release an exclusive OS file-descriptor lock on `file`.
pub(crate) fn unlock_evolution_file(file: &std::fs::File) {
    let _ = file.unlock();
}

#[cfg(not(unix))]
fn is_non_unix_lock_path_held(lock_path: &Path) -> bool {
    match std::fs::symlink_metadata(lock_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
        Ok(pm) if pm.file_type().is_symlink() || !pm.is_file() => return true,
        Ok(_) => {}
    }
    let Ok(probe_file) = open_evolution_lock_file_nofollow(lock_path, false) else {
        return true;
    };
    match try_lock_evolution_file_exclusive(&probe_file) {
        Ok(()) => {
            unlock_evolution_file(&probe_file);
            false
        }
        Err(_) => true,
    }
}

impl RunLockGuard {
    pub fn acquire(repo_root: &Path, run_id: &str) -> Result<Self, String> {
        if !is_valid_evolution_run_id(run_id) {
            return Err(format!(
                "Refusing invalid evolution run_id '{}': expected 1..=128 ASCII [A-Za-z0-9_-] characters",
                run_id
            ));
        }
        let runs_dir = repo_root.join(".selfware").join("runs");
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&runs_dir).map_err(
            |e| {
                format!(
                    "Refusing runs directory '{}' traversing symlink or non-directory: {e}",
                    runs_dir.display()
                )
            },
        )?;
        let canon_repo = std::fs::canonicalize(repo_root).map_err(|e| {
            format!(
                "Failed to canonicalize repository root '{}': {e}",
                repo_root.display()
            )
        })?;
        std::fs::create_dir_all(&runs_dir).map_err(|e| {
            format!(
                "Failed to create runs directory '{}': {e}",
                runs_dir.display()
            )
        })?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&runs_dir).map_err(
            |e| {
                format!(
                    "Refusing runs directory '{}' after creation: {e}",
                    runs_dir.display()
                )
            },
        )?;
        let canon_runs = std::fs::canonicalize(&runs_dir).map_err(|e| {
            format!(
                "Failed to canonicalize runs directory '{}': {e}",
                runs_dir.display()
            )
        })?;
        if !canon_runs.starts_with(&canon_repo) {
            return Err(format!(
                "Runs directory '{}' escaped canonical repository root",
                runs_dir.display()
            ));
        }

        // 1. Acquire global repository lock to prevent concurrent evolution runs on the same repo
        let global_lock_path = runs_dir.join("active_evolution.lock");
        let mut global_file =
            open_evolution_lock_file_nofollow(&global_lock_path, true).map_err(|e| {
                format!(
                    "Failed to open global evolution lock file '{}': {e}",
                    global_lock_path.display()
                )
            })?;

        if try_lock_evolution_file_exclusive(&global_file).is_err() {
            return Err(format!(
                "Failed to acquire exclusive lock on '{}': another evolution process is already running on this repository",
                global_lock_path.display()
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            match (
                global_file.metadata(),
                std::fs::symlink_metadata(&global_lock_path),
            ) {
                (Ok(fm), Ok(pm))
                    if !pm.file_type().is_symlink()
                        && fm.is_file()
                        && pm.is_file()
                        && fm.nlink() == 1
                        && fm.dev() == pm.dev()
                        && fm.ino() == pm.ino() => {}
                _ => {
                    unlock_evolution_file(&global_file);
                    return Err(format!(
                        "Refusing symlinked, hardlinked, non-regular, or swapped global evolution lock '{}'",
                        global_lock_path.display()
                    ));
                }
            }
        }
        #[cfg(not(unix))]
        {
            match (
                global_file.metadata(),
                std::fs::symlink_metadata(&global_lock_path),
            ) {
                (Ok(fm), Ok(pm))
                    if !pm.file_type().is_symlink() && fm.is_file() && pm.is_file() => {}
                _ => {
                    unlock_evolution_file(&global_file);
                    return Err(format!(
                        "Refusing symlinked, non-regular, or swapped global evolution lock '{}'",
                        global_lock_path.display()
                    ));
                }
            }
        }

        use std::io::{Seek, SeekFrom, Write};
        let _ = global_file.set_len(0);
        let _ = global_file.seek(SeekFrom::Start(0));
        let _ = writeln!(global_file, "{} {}", std::process::id(), run_id);
        let _ = global_file.flush();

        // 2. Acquire per-run lock file as liveness marker
        let lock_path = runs_dir.join(format!("{run_id}.lock"));
        let mut file = match open_evolution_lock_file_nofollow(&lock_path, true) {
            Ok(f) => f,
            Err(e) => {
                unlock_evolution_file(&global_file);
                return Err(format!(
                    "Failed to open run lock file '{}': {e}",
                    lock_path.display()
                ));
            }
        };

        if try_lock_evolution_file_exclusive(&file).is_err() {
            unlock_evolution_file(&global_file);
            return Err(format!(
                "Failed to acquire exclusive advisory lock on run '{}' (another instance may be running)",
                run_id
            ));
        }

        #[cfg(unix)]
        let lock_dev_ino = {
            use std::os::unix::fs::MetadataExt;
            match (file.metadata(), std::fs::symlink_metadata(&lock_path)) {
                (Ok(fm), Ok(pm))
                    if !pm.file_type().is_symlink()
                        && fm.is_file()
                        && pm.is_file()
                        && fm.nlink() == 1
                        && fm.dev() == pm.dev()
                        && fm.ino() == pm.ino() =>
                {
                    Some((fm.dev(), fm.ino()))
                }
                _ => {
                    unlock_evolution_file(&file);
                    unlock_evolution_file(&global_file);
                    return Err(format!(
                        "Run lock inode changed during lock acquisition for '{}'",
                        lock_path.display()
                    ));
                }
            }
        };
        #[cfg(not(unix))]
        {
            match (file.metadata(), std::fs::symlink_metadata(&lock_path)) {
                (Ok(fm), Ok(pm))
                    if !pm.file_type().is_symlink() && fm.is_file() && pm.is_file() => {}
                _ => {
                    unlock_evolution_file(&file);
                    unlock_evolution_file(&global_file);
                    return Err(format!(
                        "Refusing symlinked or non-regular run lock '{}'",
                        lock_path.display()
                    ));
                }
            }
        }

        let _ = file.set_len(0);
        let _ = file.seek(SeekFrom::Start(0));
        let _ = writeln!(file, "{}", std::process::id());
        let _ = file.flush();

        Ok(Self {
            lock_path,
            lock_file: Some(file),
            #[cfg(unix)]
            lock_dev_ino,
            global_lock_path,
            global_lock_file: Some(global_file),
        })
    }
}

impl Drop for RunLockGuard {
    fn drop(&mut self) {
        if let Some(file) = self.lock_file.take() {
            unlock_evolution_file(&file);
            drop(file);
        }
        #[cfg(unix)]
        if let Some((dev, ino)) = self.lock_dev_ino {
            let _ = fitness::unlink_if_same_unlocked_inode(&self.lock_path, dev, ino);
        }
        #[cfg(not(unix))]
        if !is_non_unix_lock_path_held(&self.lock_path) {
            let _ = std::fs::remove_file(&self.lock_path);
        }

        if let Some(global_file) = self.global_lock_file.take() {
            unlock_evolution_file(&global_file);
            drop(global_file);
        }
        // Do NOT delete active_evolution.lock — retain it permanently on disk so concurrent
        // processes always contend on the exact same inode without unlinking races.
    }
}

/// Cleans up any leftover staging worktrees under `.worktrees/` or legacy staging refs
/// from previous interrupted runs, ensuring that startup or pre-commit state is clean.
pub(crate) fn cleanup_stale_staging_artifacts(repo_root: &Path) {
    let worktrees_dir = repo_root.join(".worktrees");
    if let Ok(entries) = std::fs::read_dir(&worktrees_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with("staging-commit-") {
                let path = entry.path();
                let _ = ast_tools::cleanup_worktree(repo_root, &path);
            }
        }
    }
    if let Ok(output) = evolution_git_command(repo_root)
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads/selfware-staging-*",
        ])
        .current_dir(repo_root)
        .output()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let refname = line.trim();
            if !refname.is_empty() {
                let _ = evolution_git_command(repo_root)
                    .args(["update-ref", "-d", refname])
                    .current_dir(repo_root)
                    .output();
            }
        }
    }
}

/// Commits the specified paths using an isolated index file.
///
/// If `expected_tree` is provided, verifies that `git write-tree` on the isolated index
/// exactly matches `expected_tree` before committing.
/// Both verification and the commit are executed against the exact same isolated index,
/// ensuring that unrelated staged changes or staged reverts in the main index cannot cause
/// the committed tree to diverge from the verified tree.
pub(crate) async fn commit_scoped_paths_isolated(
    repo_root: &Path,
    paths: &[PathBuf],
    expected_tree: Option<&str>,
    commit_msg: &str,
) -> Result<String, String> {
    commit_scoped_paths_isolated_with_timeout(repo_root, paths, expected_tree, commit_msg, None)
        .await
}

pub(crate) async fn commit_scoped_paths_isolated_with_timeout(
    repo_root: &Path,
    paths: &[PathBuf],
    expected_tree: Option<&str>,
    commit_msg: &str,
    timeout_override_secs: Option<u64>,
) -> Result<String, String> {
    if paths.is_empty() {
        return Err("Winner patch edits no paths — nothing to commit".to_string());
    }

    let guard = IsolatedIndexGuard::new(repo_root);

    // 1. Initialize isolated index with the tree of HEAD
    // Sanitized env (see evolution_git_command): the patch content and
    // worktree state are project-controlled; the isolated index + any
    // credential-free git env like GIT_INDEX_FILE is re-added after the
    // clear. The sanitizer runs BEFORE the .env() additions below.
    let mut read_tree = crate::safety::git_exec::git_command_async(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    let read_tree = read_tree
        .env("GIT_INDEX_FILE", &guard.index_path)
        .args(["read-tree", "HEAD"])
        .current_dir(repo_root)
        .output()
        .await
        .map_err(|e| format!("Failed to execute git read-tree: {e}"))?;
    if !read_tree.status.success() {
        return Err(format!(
            "git read-tree HEAD failed: {}",
            redacted_stderr_trimmed(&read_tree.stderr)
        ));
    }

    // 2. Stage ONLY the specified paths into the isolated index
    let mut add = crate::safety::git_exec::git_command_async(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    add.env("GIT_INDEX_FILE", &guard.index_path);
    add.arg("add").arg("-A").arg("--");
    for p in paths {
        add.arg(p);
    }
    let add_out = add
        .current_dir(repo_root)
        .output()
        .await
        .map_err(|e| format!("Failed to execute git add into isolated index: {e}"))?;
    if !add_out.status.success() {
        return Err(format!(
            "git add into isolated index failed: {}",
            redacted_stderr_trimmed(&add_out.stderr)
        ));
    }

    // 3. Write and capture the tree from the isolated index
    let mut write_tree = crate::safety::git_exec::git_command_async(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    let write_tree = write_tree
        .env("GIT_INDEX_FILE", &guard.index_path)
        .args(["write-tree"])
        .current_dir(repo_root)
        .output()
        .await
        .map_err(|e| format!("Failed to execute git write-tree on isolated index: {e}"))?;
    if !write_tree.status.success() {
        return Err(format!(
            "git write-tree on isolated index failed: {}",
            redacted_stderr_trimmed(&write_tree.stderr)
        ));
    }
    let promoted_tree = String::from_utf8_lossy(&write_tree.stdout)
        .trim()
        .to_string();
    if promoted_tree.is_empty() {
        return Err("git write-tree produced empty tree SHA".to_string());
    }

    // 4. Verify against expected_tree if provided
    if let Some(expected) = expected_tree {
        let expected = expected.trim();
        if promoted_tree != expected {
            return Err(format!(
                "Promoted tree mismatch: evaluated benchmark tree is {expected}, but isolated index produced {promoted_tree} (untested code combination from divergent HEAD) — refusing to commit unbenchmarked code"
            ));
        }
    }

    // 5. Commit using a separate isolated staging worktree to guarantee that the developer
    // checkout's HEAD is NEVER modified or redirected during commit and verification (Finding 1).
    if crate::is_shutdown_requested() {
        return Err("Shutdown requested before commit".to_string());
    }
    if crate::safety::killswitch::is_killswitch_active() {
        return Err("Kill switch is active before commit".to_string());
    }

    cleanup_stale_staging_artifacts(repo_root);

    let mut head_before_out = crate::safety::git_exec::git_command_async(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    let head_before_out = head_before_out
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_root)
        .output()
        .await
        .map_err(|e| format!("Failed to read HEAD from repository: {e}"))?;
    if !head_before_out.status.success() {
        return Err(format!(
            "git rev-parse HEAD failed: {}",
            redacted_stderr_trimmed(&head_before_out.stderr)
        ));
    }
    let head_before = String::from_utf8_lossy(&head_before_out.stdout)
        .trim()
        .to_string();
    if head_before.is_empty() {
        return Err("git rev-parse HEAD returned empty commit SHA".to_string());
    }

    let mut symref_out = crate::safety::git_exec::git_command_async(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    let symref_out = symref_out
        .args(["symbolic-ref", "-q", "HEAD"])
        .current_dir(repo_root)
        .output()
        .await
        .map_err(|e| format!("Failed to inspect symbolic-ref HEAD: {e}"))?;
    let original_symref = if symref_out.status.success() {
        let s = String::from_utf8_lossy(&symref_out.stdout)
            .trim()
            .to_string();
        if s.is_empty() {
            return Err("symbolic-ref returned empty branch name".to_string());
        }
        if s.contains("selfware-staging-") {
            return Err(format!(
                "Repository checkout is currently pointing to a leftover staging ref {s}; refusing to promote until checkout is restored to a valid branch"
            ));
        }
        Some(s)
    } else {
        None
    };

    let worktrees_dir = repo_root.join(".worktrees");
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&worktrees_dir).map_err(
        |e| {
            format!(
                "Refusing symlinked .worktrees path '{}': {e}",
                worktrees_dir.display()
            )
        },
    )?;
    let _ = std::fs::create_dir_all(&worktrees_dir);
    let worktree_name = format!("staging-commit-{}", uuid::Uuid::new_v4().simple());
    let worktree_path = worktrees_dir.join(&worktree_name);

    let mut add_wt = crate::safety::git_exec::git_command_async(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    let add_wt = add_wt
        .env_remove("GIT_INDEX_FILE")
        .args(["worktree", "add", "--detach"])
        .arg(&worktree_path)
        .arg(&head_before)
        .current_dir(repo_root)
        .output()
        .await
        .map_err(|e| format!("Failed to create staging worktree: {e}"))?;
    if !add_wt.status.success() {
        return Err(format!(
            "git worktree add for staging failed: {}",
            redacted_stderr_trimmed(&add_wt.stderr)
        ));
    }

    struct StagingWorktreeGuard<'a> {
        repo_root: &'a Path,
        worktree_path: PathBuf,
    }

    impl<'a> Drop for StagingWorktreeGuard<'a> {
        fn drop(&mut self) {
            let _ = ast_tools::cleanup_worktree(self.repo_root, &self.worktree_path);
        }
    }

    let _wt_guard = StagingWorktreeGuard {
        repo_root,
        worktree_path: worktree_path.clone(),
    };

    // Copy the scoped paths into the staging worktree without following symlinks
    for p in paths {
        let Some(src_path) = contained_nonsymlink_path(repo_root, p) else {
            return Err(format!(
                "Staging path '{}' escaped repository root or traversed symlink",
                p.display()
            ));
        };
        let Some(dst_path) = contained_nonsymlink_path(&worktree_path, p) else {
            return Err(format!(
                "Staging path '{}' escaped staging worktree or traversed symlink",
                p.display()
            ));
        };
        let src_exists = match std::fs::symlink_metadata(&src_path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "Refusing symlinked staging source '{}'",
                    p.display()
                ));
            }
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(format!("Failed to inspect {}: {e}", p.display())),
        };
        if src_exists {
            if let Some(parent) = dst_path.parent() {
                crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).map_err(
                    |e| {
                        format!(
                            "Refusing symlinked parent in staging worktree for {}: {e}",
                            p.display()
                        )
                    },
                )?;
                std::fs::create_dir_all(parent).map_err(|e| {
                    format!(
                        "Failed to create parent directory in staging worktree for {}: {e}",
                        p.display()
                    )
                })?;
            }
            let bytes = read_contained_nonsymlink_regular_file(repo_root, p)?;
            write_contained_nonsymlink_regular_file(&worktree_path, p, &bytes)?;
        } else if std::fs::symlink_metadata(&dst_path).is_ok() {
            let _ = std::fs::remove_file(&dst_path);
        }
    }

    let mut wt_add = crate::safety::git_exec::git_command_async(
        &worktree_path,
        crate::safety::git_exec::GitScope::Internal,
    );
    wt_add.env_remove("GIT_INDEX_FILE");
    wt_add.arg("add").arg("-A").arg("--");
    for p in paths {
        wt_add.arg(p);
    }
    let wt_add_out = wt_add
        .current_dir(&worktree_path)
        .output()
        .await
        .map_err(|e| format!("Failed to stage candidate files in staging worktree: {e}"))?;
    if !wt_add_out.status.success() {
        return Err(format!(
            "git add in staging worktree failed: {}",
            redacted_stderr_trimmed(&wt_add_out.stderr)
        ));
    }

    let mut wt_tree_out = crate::safety::git_exec::git_command_async(
        &worktree_path,
        crate::safety::git_exec::GitScope::Internal,
    );
    let wt_tree_out = wt_tree_out
        .env_remove("GIT_INDEX_FILE")
        .args(["write-tree"])
        .current_dir(&worktree_path)
        .output()
        .await
        .map_err(|e| format!("Failed to run git write-tree in staging worktree: {e}"))?;
    if !wt_tree_out.status.success() {
        return Err(format!(
            "git write-tree in staging worktree failed: {}",
            redacted_stderr_trimmed(&wt_tree_out.stderr)
        ));
    }
    let wt_tree = String::from_utf8_lossy(&wt_tree_out.stdout)
        .trim()
        .to_string();
    if wt_tree != promoted_tree {
        return Err(format!(
            "Staging worktree tree {wt_tree} does not match evaluated tree {promoted_tree}"
        ));
    }

    // The promotion commit keeps the repository's commit hooks (its
    // pre-commit gate is part of the promotion contract); every other
    // repository-configured program is neutralised (`GitScope::CommitGate`).
    let mut commit_cmd = crate::safety::git_exec::git_command_async(
        &worktree_path,
        crate::safety::git_exec::GitScope::CommitGate,
    );
    commit_cmd
        .env_remove("GIT_INDEX_FILE")
        .args(["commit", "-m", commit_msg])
        .current_dir(&worktree_path);

    let timeout_secs = timeout_override_secs
        .filter(|&s| s > 0 && s <= 86400)
        .or_else(|| {
            std::env::var("SELFWARE_COMMIT_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|&s| s > 0 && s <= 86400)
        })
        .unwrap_or(600);
    let timeout_dur = std::time::Duration::from_secs(timeout_secs);

    let commit_res = run_cancellable_subprocess(commit_cmd, timeout_dur).await;

    let mut staging_commit_after = crate::safety::git_exec::git_command_async(
        &worktree_path,
        crate::safety::git_exec::GitScope::Internal,
    );
    let staging_commit_after = staging_commit_after
        .env_remove("GIT_INDEX_FILE")
        .args(["rev-parse", "HEAD"])
        .current_dir(&worktree_path)
        .output()
        .await
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        });

    let mut our_commit_succeeded = false;
    let mut tree_matches = false;
    let mut parent_matches = false;
    if let Some(ref new_commit) = staging_commit_after {
        if new_commit != &head_before {
            let mut head_tree = crate::safety::git_exec::git_command_async(
                &worktree_path,
                crate::safety::git_exec::GitScope::Internal,
            );
            let head_tree = head_tree
                .env_remove("GIT_INDEX_FILE")
                .args(["rev-parse", "HEAD^{tree}"])
                .current_dir(&worktree_path)
                .output()
                .await
                .ok()
                .and_then(|o| {
                    if o.status.success() {
                        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
                    } else {
                        None
                    }
                });

            let mut head_parent = crate::safety::git_exec::git_command_async(
                &worktree_path,
                crate::safety::git_exec::GitScope::Internal,
            );
            let head_parent = head_parent
                .env_remove("GIT_INDEX_FILE")
                .args(["rev-parse", "HEAD^"])
                .current_dir(&worktree_path)
                .output()
                .await
                .ok()
                .and_then(|o| {
                    if o.status.success() {
                        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
                    } else {
                        None
                    }
                });

            tree_matches = head_tree.as_deref() == Some(&promoted_tree);
            parent_matches = head_parent.as_deref() == Some(&head_before);

            if tree_matches && parent_matches {
                our_commit_succeeded = true;
            } else {
                log_warning(&format!(
                    "Candidate commit created in staging worktree does not match evaluated candidate (tree match: {tree_matches}, parent match: {parent_matches}); refusing to update destination branch"
                ));
            }
        }
    }

    match commit_res {
        Ok(out) if out.status.success() => {
            if !our_commit_succeeded {
                return Err(format!(
                    "git commit succeeded with status 0, but committed tree or parent does not match evaluated candidate (tree match: {tree_matches}, parent match: {parent_matches}); aborting promotion"
                ));
            }
        }
        Err(SubprocessError::ShutdownRequested) => {
            return Err(
                "Shutdown requested during git commit hook; publication aborted".to_string(),
            );
        }
        Err(SubprocessError::Timeout) => {
            return Err(format!(
                "git commit hook timed out after {timeout_secs}s; publication aborted"
            ));
        }
        Ok(out) => {
            let redacted = redacted_stderr_trimmed(&out.stderr);
            if our_commit_succeeded {
                log_warning(&format!(
                    "git commit hook exited non-zero ({redacted}), but candidate commit succeeded in staging worktree (matching tree {promoted_tree}); continuing to publication check"
                ));
            } else {
                return Err(format!("git commit in staging worktree failed: {redacted}"));
            }
        }
        Err(SubprocessError::Io(e)) => {
            return Err(format!(
                "Failed to execute git commit in staging worktree: {e}"
            ));
        }
    };

    // Recheck shutdown and the kill switch immediately before publication (Finding 2)
    if crate::is_shutdown_requested() {
        return Err("Shutdown requested before publication; promotion aborted".to_string());
    }
    if crate::safety::killswitch::is_killswitch_active() {
        return Err("Kill switch is active before publication; promotion aborted".to_string());
    }

    // Promotion verified! Atomically update destination branch to the verified commit via CAS:
    let commit_sha =
        staging_commit_after.ok_or_else(|| "No staging commit was created".to_string())?;
    if let Some(ref dest_branch) = original_symref {
        let mut update_dest = crate::safety::git_exec::git_command_async(
            repo_root,
            crate::safety::git_exec::GitScope::Internal,
        );
        update_dest.args(["update-ref", dest_branch, &commit_sha, &head_before]);
        let update_res = update_dest
            .current_dir(repo_root)
            .output()
            .await
            .map_err(|e| format!("Failed to update destination branch {dest_branch}: {e}"))?;
        if !update_res.status.success() {
            return Err(format!(
                "git update-ref {dest_branch} to {commit_sha} (CAS against {head_before}) failed: {}",
                redacted_stderr_trimmed(&update_res.stderr)
            ));
        }
    } else {
        let mut update_head = crate::safety::git_exec::git_command_async(
            repo_root,
            crate::safety::git_exec::GitScope::Internal,
        );
        update_head.args([
            "update-ref",
            "--no-deref",
            "HEAD",
            &commit_sha,
            &head_before,
        ]);
        let update_res = update_head
            .current_dir(repo_root)
            .output()
            .await
            .map_err(|e| format!("Failed to update detached HEAD to {commit_sha}: {e}"))?;
        if !update_res.status.success() {
            return Err(format!(
                "git update-ref --no-deref HEAD {commit_sha} (CAS against {head_before}) failed: {}",
                redacted_stderr_trimmed(&update_res.stderr)
            ));
        }
    }

    // 6. Synchronize main repository index for the committed paths so working copy status is clean,
    // without disturbing any unrelated staged changes.
    let mut reset = crate::safety::git_exec::git_command_async(
        repo_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    reset.env_remove("GIT_INDEX_FILE");
    reset.args(["reset", "HEAD", "--"]);
    for p in paths {
        reset.arg(p);
    }
    match reset.current_dir(repo_root).output().await {
        Ok(reset_out) if reset_out.status.success() => {}
        Ok(reset_out) => {
            let err_msg = redacted_stderr_trimmed(&reset_out.stderr);
            log_warning(&format!(
                "git reset HEAD -- <paths> after isolated commit produced warning: {err_msg}; preserving index to avoid disturbing unrelated staged files"
            ));
            log_event(
                repo_root,
                &serde_json::json!({
                    "event": "index_resync_failed",
                    "error": err_msg,
                    "paths": paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                    "timestamp": chrono_now(),
                }),
            );
        }
        Err(e) => {
            log_warning(&format!(
                "Failed to execute git reset HEAD -- <paths> after isolated commit: {e}; preserving index to avoid disturbing unrelated staged files"
            ));
            log_event(
                repo_root,
                &serde_json::json!({
                    "event": "index_resync_failed",
                    "error": format!("{e}"),
                    "paths": paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                    "timestamp": chrono_now(),
                }),
            );
        }
    }

    Ok(promoted_tree)
}

/// Stage and commit ONLY the given paths using an isolated index — never `git add -A`,
/// keeping unrelated staged changes and untracked files completely untouched and uncommitted.
#[allow(dead_code)]
pub(crate) async fn commit_scoped_paths(
    repo_root: &Path,
    paths: &[PathBuf],
    commit_msg: &str,
) -> bool {
    match commit_scoped_paths_isolated(repo_root, paths, None, commit_msg).await {
        Ok(_) => true,
        Err(e) => {
            log_warning(&format!("  commit_scoped_paths failed: {e}"));
            false
        }
    }
}

// ═══════════════════════════════════════════════════════
// LOGGING (using the selfware garden aesthetic)
// ═══════════════════════════════════════════════════════

fn log_phase(msg: &str) {
    eprintln!("  🌱 {}", msg);
}

fn log_warning(msg: &str) {
    eprintln!("  🥀 {}", msg);
}

fn log_error(msg: &str) {
    eprintln!("  ❄️  {}", msg);
}

fn log_baseline(metrics: &FitnessMetrics, sab_mode: bool) {
    let label = if sab_mode { "SAB" } else { "compile/test" };
    eprintln!(
        "  📊 Baseline: {} {:.0}/100 ({}) | {} tokens | {:.0}s",
        label,
        metrics.sab_score,
        rating_from_score(metrics.sab_score),
        metrics
            .tokens_used
            .map_or_else(|| "unmeasured".to_string(), |t| t.to_string()),
        metrics.wall_clock_secs
    );
}

fn log_generation_start(gen: usize) {
    eprintln!(
        "\n╭─── Generation {} ───────────────────────────────────╮",
        gen
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn format_promotion_commit_and_outcome(
    generation: usize,
    rank: usize,
    sab_measured: bool,
    old_score: f64,
    new_score: f64,
    noise_margin: f64,
    base_tokens: Option<u64>,
    cand_tokens: Option<u64>,
    description: &str,
) -> (String, &'static str) {
    let delta = new_score - old_score;
    if !sab_measured {
        (
            format!(
                "🧬 Gen {generation} PROMOTED (compile/test, Rank {rank}): {old_score:.1}% → {new_score:.1}% ({delta:+.1} pp) | {description}"
            ),
            "promoted_compile_test",
        )
    } else if delta <= noise_margin {
        let token_note = match (base_tokens, cand_tokens) {
            (Some(b), Some(w)) if b > 0 => {
                let reduction_pct = (b as f64 - w as f64) / b as f64 * 100.0;
                format!(", tokens {b} → {w} (-{reduction_pct:.1}%)")
            }
            _ => String::new(),
        };
        (
            format!(
                "🧬 Gen {generation} PROMOTED (token efficiency, Rank {rank}): SAB {old_score:.1} → {new_score:.1} ({delta:+.1}, within ±{noise_margin:.2} noise margin{token_note}) | {description}"
            ),
            "promoted_token_efficiency",
        )
    } else {
        (
            format!(
                "🧬 Gen {generation} BLOOM (Rank {rank}): {old_score:.1} → {new_score:.1} | {description}"
            ),
            "bloom",
        )
    }
}

pub(crate) fn format_bloom_headline(
    sab_measured: bool,
    old_score: f64,
    new_score: f64,
    noise_margin: f64,
    base_tokens: Option<u64>,
    cand_tokens: Option<u64>,
    cand_token_arms: &[Option<u64>],
) -> String {
    let delta = new_score - old_score;
    if !sab_measured {
        format!(
            "│  🌸 BLOOM! compile/test {:.0}% → {:.0}% ({:+.1} pp)",
            old_score, new_score, delta
        )
    } else if delta <= noise_margin {
        let token_summary = match (base_tokens, cand_tokens) {
            (Some(b), Some(w)) if b > 0 => {
                let reduction_pct = (b as f64 - w as f64) / b as f64 * 100.0;
                format!(
                    "token reduction {b} → {w} (-{reduction_pct:.1}%, {})",
                    format_token_arms(Some(b), cand_token_arms)
                )
            }
            _ => format_token_arms(base_tokens, cand_token_arms),
        };
        format!(
            "│  🌿 PROMOTED (token efficiency): SAB {:.0} → {:.0} ({:+.1}, within ±{:.2} noise margin) | {}",
            old_score, new_score, delta, noise_margin, token_summary
        )
    } else {
        format!(
            "│  🌸 BLOOM! SAB {:.0} → {:.0} ({:+.1})",
            old_score, new_score, delta
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn log_bloom(
    _gen: usize,
    description: &str,
    sab_measured: bool,
    old_score: f64,
    new_score: f64,
    noise_margin: f64,
    base_tokens: Option<u64>,
    cand_tokens: Option<u64>,
    cand_token_arms: &[Option<u64>],
) {
    eprintln!(
        "{}",
        format_bloom_headline(
            sab_measured,
            old_score,
            new_score,
            noise_margin,
            base_tokens,
            cand_tokens,
            cand_token_arms,
        )
    );
    eprintln!("│  📝 {}", description);
    eprintln!("╰────────────────────────────────────────────────────╯");
}

fn chrono_now() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", d.as_secs(), d.subsec_millis())
}

/// Create an evolution checkpoint git tag (`evolve-gen-<generation>`) with bounded
/// output capture, surfacing any git spawn or non-zero exit error explicitly so
/// callers never record a phantom `Some(tag)` when `git tag` failed (AGENTS.md Rule 3).
pub(crate) fn create_checkpoint_git_tag(
    repo_root: &Path,
    generation: usize,
) -> Result<String, String> {
    let tag = format!("evolve-gen-{generation}");
    let mut git_cmd = evolution_git_command(repo_root);
    git_cmd
        .env_remove("GIT_INDEX_FILE")
        .args(["tag", &tag])
        .current_dir(repo_root);
    match crate::tools::process_guard::std_output_retry_etxtbsy(&mut git_cmd) {
        Ok(out) if out.status.success() => Ok(tag),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let detail = stderr.trim();
            if detail.is_empty() {
                Err(format!("git tag '{tag}' exited with {}", out.status))
            } else {
                Err(format!(
                    "git tag '{tag}' failed ({}): {}",
                    out.status,
                    telemetry::redact_and_bound_preview(detail, 240)
                ))
            }
        }
        Err(err) => Err(format!(
            "failed to execute git tag '{tag}': {}",
            telemetry::redact_and_bound_preview(&err.to_string(), 240)
        )),
    }
}

fn is_terminal_evolution_event(event: &serde_json::Value) -> bool {
    let matches_terminal = |key: &str| {
        event
            .get(key)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|s| matches!(s.trim(), "run_end" | "abort" | "fatal"))
    };
    matches_terminal("event") || matches_terminal("kind")
}

/// Sanitize and crash-durably append a terminal evolution JSONL event (`run_end`) to
/// `.evolution-log.jsonl` (`write_all` + `flush` + `sync_data`, plus parent directory
/// `sync_all` when newly created), propagating any open, write, flush, or disk-sync
/// error (`P1 #8d`, `P2 #6c`, `P2 #7a`).
pub(crate) fn try_log_terminal_event(
    repo_root: &Path,
    event: &serde_json::Value,
) -> std::io::Result<()> {
    try_log_terminal_event_with_syncs(
        repo_root,
        event,
        |file| file.sync_data(),
        |dir| dir.sync_all(),
    )
}

fn try_log_terminal_event_with_syncs<FSync, FDirSync>(
    repo_root: &Path,
    event: &serde_json::Value,
    sync_fn: FSync,
    dir_sync_fn: FDirSync,
) -> std::io::Result<()>
where
    FSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
    FDirSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
{
    write_daemon_event_log_line_with(repo_root, event, sync_fn, dir_sync_fn)
}

/// Sanitize and append `event` to `<repo_root>/.evolution-log.jsonl` using a
/// handle-relative `openat(O_NOFOLLOW | O_CLOEXEC)` anchored on an `O_DIRECTORY | O_NOFOLLOW`
/// `repo_root` handle on Unix, and explicit `FILE_ATTRIBUTE_REPARSE_POINT` verification
/// on Windows, propagating file and newly-created directory sync errors (`P2 #6c`, `#7a`).
fn write_daemon_event_log_line_with<FSync, FDirSync>(
    repo_root: &Path,
    event: &serde_json::Value,
    sync_fn: FSync,
    dir_sync_fn: FDirSync,
) -> std::io::Result<()>
where
    FSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
    FDirSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
{
    use std::io::Write;

    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(repo_root)?;
    let log_path = repo_root.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME);
    let sanitized = telemetry::sanitize_evolution_telemetry_event(event);
    let mut line = serde_json::to_vec(&sanitized)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push(b'\n');

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::fs::OpenOptionsExt;

        let repo_dir = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_DIRECTORY | nix::libc::O_NOFOLLOW | nix::libc::O_CLOEXEC)
            .open(repo_root)?;
        let c_name = CString::new(telemetry::EVOLUTION_EVENT_LOG_FILENAME)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

        let euid = unsafe { nix::libc::geteuid() };
        let mut st: nix::libc::stat = unsafe { std::mem::zeroed() };
        let stat_rc = unsafe {
            nix::libc::fstatat(
                repo_dir.as_raw_fd(),
                c_name.as_ptr(),
                &mut st,
                nix::libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        let created_new = if stat_rc == 0 {
            if (st.st_mode & nix::libc::S_IFMT) != nix::libc::S_IFREG {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing symlink or non-regular evolution event log {}",
                        log_path.display()
                    ),
                ));
            }
            if st.st_nlink != 1 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing hardlinked evolution event log {} (st_nlink={})",
                        log_path.display(),
                        st.st_nlink
                    ),
                ));
            }
            if st.st_uid != euid {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "refusing foreign-owned evolution event log {} (st_uid={}, euid={})",
                        log_path.display(),
                        st.st_uid,
                        euid
                    ),
                ));
            }
            false
        } else {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::NotFound {
                true
            } else {
                return Err(err);
            }
        };

        let flags = nix::libc::O_WRONLY
            | nix::libc::O_CREAT
            | nix::libc::O_APPEND
            | nix::libc::O_NOFOLLOW
            | nix::libc::O_CLOEXEC;
        let fd = unsafe {
            nix::libc::openat(
                repo_dir.as_raw_fd(),
                c_name.as_ptr(),
                flags,
                0o600 as nix::libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        let mut post_st: nix::libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { nix::libc::fstat(file.as_raw_fd(), &mut post_st) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if (post_st.st_mode & nix::libc::S_IFMT) != nix::libc::S_IFREG {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing non-regular evolution event log {}",
                    log_path.display()
                ),
            ));
        }
        if post_st.st_nlink != 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing hardlinked evolution event log {} (post-open st_nlink={})",
                    log_path.display(),
                    post_st.st_nlink
                ),
            ));
        }
        if post_st.st_uid != euid {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "refusing foreign-owned evolution event log {} (post-open st_uid={}, euid={})",
                    log_path.display(),
                    post_st.st_uid,
                    euid
                ),
            ));
        }
        if !created_new && (post_st.st_dev != st.st_dev || post_st.st_ino != st.st_ino) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing swapped evolution event log inode for {}",
                    log_path.display()
                ),
            ));
        }

        file.write_all(&line)?;
        file.flush()?;
        sync_fn(&file)?;

        if created_new {
            dir_sync_fn(&repo_dir)?;
        }
        Ok(())
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        };

        let root_meta = std::fs::symlink_metadata(repo_root)?;
        if root_meta.file_type().is_symlink()
            || !root_meta.is_dir()
            || (root_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing reparse-point or non-directory evolution repo root {}",
                    repo_root.display()
                ),
            ));
        }

        match std::fs::symlink_metadata(&log_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
            Ok(meta)
                if meta.file_type().is_symlink()
                    || !meta.is_file()
                    || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 =>
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing symlink, reparse-point, or non-regular evolution event log {}",
                        log_path.display()
                    ),
                ));
            }
            Ok(_) => {}
        }

        let mut opts = std::fs::OpenOptions::new();
        opts.create(true)
            .append(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let mut file = opts.open(&log_path)?;
        let file_meta = file.metadata()?;
        if (file_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing reparse-point evolution event log {}",
                    log_path.display()
                ),
            ));
        }
        if !file_meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing non-regular evolution event log {}",
                    log_path.display()
                ),
            ));
        }
        file.write_all(&line)?;
        file.flush()?;
        sync_fn(&file)?;
        let _ = dir_sync_fn;
        Ok(())
    }

    #[cfg(not(any(unix, windows)))]
    {
        match std::fs::symlink_metadata(&log_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing symlink or non-regular evolution event log {}",
                        log_path.display()
                    ),
                ));
            }
            Ok(_) => {}
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing non-regular evolution event log {}",
                    log_path.display()
                ),
            ));
        }
        file.write_all(&line)?;
        file.flush()?;
        sync_fn(&file)?;
        let _ = dir_sync_fn;
        Ok(())
    }
}

/// Sanitize and durably append a structured JSONL event to `.evolution-log.jsonl`,
/// returning any persistence error explicitly instead of swallowing it.
/// Terminal events (`run_end`) are additionally synced to disk via `sync_data()`
/// (plus parent-directory `sync_all()` on initial file creation).
pub(crate) fn try_log_event(repo_root: &Path, event: &serde_json::Value) -> std::io::Result<()> {
    if is_terminal_evolution_event(event) {
        return try_log_terminal_event(repo_root, event);
    }
    write_daemon_event_log_line_with(repo_root, event, |_| Ok(()), |_| Ok(()))
}

/// Persist the terminal `run_end` event durably to `.evolution-log.jsonl`.
///
/// On persistence, `sync_data()`, or newly-created parent directory `sync_all()`
/// failure, downgrades `result` from clean completion (`"completed"` /
/// `"policy_stopped"`) to `"failed"` with `aborted` populated and returns
/// `Err((degraded_result, io_err))` so terminal durability failures never
/// surface as clean completion (`AGENTS.md` Rule 3).
pub(crate) fn persist_terminal_run_end(
    repo_root: &Path,
    run_end_event: &serde_json::Value,
    result: EvolutionResult,
) -> Result<EvolutionResult, Box<(EvolutionResult, std::io::Error)>> {
    persist_terminal_run_end_with_syncs(
        repo_root,
        run_end_event,
        result,
        |file| file.sync_data(),
        |dir| dir.sync_all(),
    )
}

#[cfg(test)]
fn persist_terminal_run_end_with_sync<FSync>(
    repo_root: &Path,
    run_end_event: &serde_json::Value,
    result: EvolutionResult,
    sync_fn: FSync,
) -> Result<EvolutionResult, Box<(EvolutionResult, std::io::Error)>>
where
    FSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
{
    persist_terminal_run_end_with_syncs(repo_root, run_end_event, result, sync_fn, |dir| {
        dir.sync_all()
    })
}

fn persist_terminal_run_end_with_syncs<FSync, FDirSync>(
    repo_root: &Path,
    run_end_event: &serde_json::Value,
    mut result: EvolutionResult,
    sync_fn: FSync,
    dir_sync_fn: FDirSync,
) -> Result<EvolutionResult, Box<(EvolutionResult, std::io::Error)>>
where
    FSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
    FDirSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
{
    match try_log_terminal_event_with_syncs(repo_root, run_end_event, sync_fn, dir_sync_fn) {
        Ok(()) => Ok(result),
        Err(err) => {
            let log_path = repo_root.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME);
            let durability_msg = format!(
                "failed to persist terminal run_end event to {}: {err}",
                log_path.display()
            );
            log_error(&durability_msg);
            if result.outcome != "killed" {
                result.outcome = "failed".to_string();
            }
            result.aborted = Some(match result.aborted.take() {
                Some(prev) => format!("{prev}; {durability_msg}"),
                None => durability_msg.clone(),
            });
            result.stop_reason = Some(match result.stop_reason.take() {
                Some(prev) => format!("{prev}; {durability_msg}"),
                None => durability_msg,
            });
            Err(Box::new((result, err)))
        }
    }
}

fn finalize_evolution_with_run_end(
    repo_root: &Path,
    run_end_event: &serde_json::Value,
    result: EvolutionResult,
) -> EvolutionResult {
    match persist_terminal_run_end(repo_root, run_end_event, result) {
        Ok(ok_res) => ok_res,
        Err(boxed) => boxed.0,
    }
}

/// Append a sanitized JSONL event to `.evolution-log.jsonl` for real-time visualization,
/// surfacing an explicit warning whenever persistence fails.
fn log_event(repo_root: &Path, event: &serde_json::Value) {
    if let Err(err) = try_log_event(repo_root, event) {
        log_warning(&format!(
            "Failed to persist evolution event to {}: {err}",
            repo_root
                .join(telemetry::EVOLUTION_EVENT_LOG_FILENAME)
                .display()
        ));
    }
}

/// Helper to parse timestamp (epoch float or ISO8601/RFC3339) into epoch seconds
fn parse_event_or_node_timestamp(ts: &str) -> Option<f64> {
    if let Ok(v) = ts.parse::<f64>() {
        return Some(v);
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts) {
        return Some(dt.timestamp() as f64 + dt.timestamp_subsec_millis() as f64 / 1000.0);
    }
    None
}

/// Information recovered about an unended run
#[derive(Default)]
struct RecoveredRunProgress {
    pid: Option<i32>,
    start_time: Option<f64>,
    max_generation: usize,
    last_incumbent_score: Option<f64>,
    best_attempted_score: Option<f64>,
    last_activity_time: Option<f64>,
}

fn update_best_attempted_score(slot: &mut Option<f64>, score: f64) {
    if slot.is_none_or(|cur| score > cur) {
        *slot = Some(score);
    }
}

/// Scans `.evolution-log.jsonl` for runs that have an `event: "start"` but no corresponding
/// `event: "run_end"`. For any truly dead run (PID dead and no active flock held), recovers
/// actual recorded progress (generations, SAB score, duration) and logs `run_end{outcome: "killed"}`.
/// Returns the number of orphaned runs closed.
pub fn sweep_orphaned_runs(repo_root: &Path) -> usize {
    let log_path = repo_root.join(".evolution-log.jsonl");
    let content = match crate::tools::file::read_to_string_capped(
        &log_path,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    ) {
        Ok(c) => c,
        Err(_) => return 0,
    };

    let mut started_runs: Vec<String> = Vec::new();
    let mut ended_runs: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut run_progress: std::collections::HashMap<String, RecoveredRunProgress> =
        std::collections::HashMap::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let event = val.get("event").and_then(|v| v.as_str()).unwrap_or("");
            let run_id = val
                .get("run_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if run_id.is_empty() {
                continue;
            }

            let entry = run_progress.entry(run_id.clone()).or_default();

            let event_ts = val
                .get("timestamp")
                .and_then(|v| v.as_str())
                .and_then(parse_event_or_node_timestamp);
            if let Some(ts) = event_ts {
                if entry.last_activity_time.map(|t| ts > t).unwrap_or(true) {
                    entry.last_activity_time = Some(ts);
                }
            }

            if event == "start" {
                if !started_runs.contains(&run_id) {
                    started_runs.push(run_id.clone());
                }
                if let Some(pid_val) = val.get("pid").and_then(|v| v.as_i64()) {
                    entry.pid = Some(pid_val as i32);
                }
                if let Some(ts) = event_ts {
                    entry.start_time = Some(ts);
                }
            } else if event == "run_end" {
                ended_runs.insert(run_id);
            } else if event == "baseline" {
                if let Some(score) = val.get("sab_score").and_then(|v| v.as_f64()) {
                    entry.last_incumbent_score = Some(score);
                    update_best_attempted_score(&mut entry.best_attempted_score, score);
                }
            } else if event == "generation_end" || event == "generation_start" {
                if let Some(gen) = val.get("generation").and_then(|v| v.as_u64()) {
                    entry.max_generation = entry.max_generation.max(gen as usize);
                }
                if event == "generation_end"
                    && matches!(
                        val.get("outcome").and_then(|v| v.as_str()),
                        Some("bloom" | "promoted_token_efficiency" | "promoted_compile_test")
                    )
                {
                    if let Some(score) = val.get("score_after").and_then(|v| v.as_f64()) {
                        entry.last_incumbent_score = Some(score);
                        update_best_attempted_score(&mut entry.best_attempted_score, score);
                    }
                }
            } else if event == "candidate_rejected" {
                if let Some(score) = val
                    .get("sab_score")
                    .or_else(|| val.get("score"))
                    .and_then(|v| v.as_f64())
                {
                    update_best_attempted_score(&mut entry.best_attempted_score, score);
                }
            }
        }
    }

    let runs_dir = repo_root.join(".selfware").join("runs");
    let attempts_dir = repo_root.join(".selfware").join("attempts");
    let mut closed_count = 0;

    for run_id in started_runs {
        if ended_runs.contains(&run_id) {
            continue;
        }
        if !is_valid_evolution_run_id(&run_id) {
            log_warning(&format!(
                "Startup sweep: skipping malformed or path-traversal run_id '{run_id}'"
            ));
            let _ = run_progress.remove(&run_id);
            continue;
        }

        let mut progress = run_progress.remove(&run_id).unwrap_or_default();
        let lock_path = runs_dir.join(format!("{run_id}.lock"));

        // If regular lock file exists and records PID, read it if not already in start event
        if std::fs::symlink_metadata(&lock_path)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
            && progress.pid.is_none()
        {
            if let Ok(pid_str) = crate::tools::file::read_to_string_capped(
                &lock_path,
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            ) {
                if let Ok(p) = pid_str.trim().parse::<i32>() {
                    progress.pid = Some(p);
                }
            }
        }

        // Check if the run is active via OS file-descriptor lock probe
        #[cfg(unix)]
        let (lock_is_held, probed_lock_dev_ino) =
            match fitness::probe_unheld_lock_dev_ino(&lock_path) {
                Ok(dev_ino) => (false, dev_ino),
                Err(()) => (true, None),
            };
        #[cfg(not(unix))]
        let lock_is_held = is_non_unix_lock_path_held(&lock_path);

        if lock_is_held {
            // Live concurrent run holding the lock! Do not sweep.
            continue;
        }

        // Check if recorded PID is alive
        #[cfg(unix)]
        let pid_is_alive = if let Some(pid) = progress.pid {
            let res = unsafe { nix::libc::kill(pid, 0) };
            if res == 0 {
                true
            } else {
                let err = std::io::Error::last_os_error();
                err.raw_os_error() == Some(nix::libc::EPERM)
            }
        } else {
            false
        };
        #[cfg(not(unix))]
        let pid_is_alive = false;

        if pid_is_alive {
            // Process is still running! Do not sweep.
            continue;
        }

        // The run is confirmed dead. Recover any additional progress from attempts file
        let run_attempts_file = attempts_dir.join(format!("{run_id}.jsonl"));
        if let Ok(attempts_content) = crate::tools::file::read_to_string_capped(
            &run_attempts_file,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        ) {
            for line in attempts_content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(node) = serde_json::from_str::<AttemptNode>(trimmed) {
                    progress.max_generation = progress.max_generation.max(node.generation);
                    if let Some(ref m) = node.metrics {
                        update_best_attempted_score(
                            &mut progress.best_attempted_score,
                            m.sab_score,
                        );
                        // Only confirmed incumbent updates last_incumbent_score:
                        // baseline root node, or any promoted winner with committed_commit anchor
                        let is_baseline = node.status == AttemptStatus::Baseline
                            || node.id == "baseline"
                            || node.id.starts_with("baseline-")
                            || node.id == "att-baseline";
                        if is_baseline || node.committed_commit.is_some() {
                            progress.last_incumbent_score = Some(m.sab_score);
                        }
                    }
                    if let Some(ts) = parse_event_or_node_timestamp(&node.created_at) {
                        if progress.last_activity_time.map(|t| ts > t).unwrap_or(true) {
                            progress.last_activity_time = Some(ts);
                        }
                    }
                }
            }
        }

        // Calculate recovered duration
        let duration_secs = match (progress.start_time, progress.last_activity_time) {
            (Some(st), Some(lt)) if lt >= st => lt - st,
            _ => 0.0,
        };

        // Write recovered honest run_end event; only unlink the dead run lock and
        // count the orphan closed when `.evolution-log.jsonl` crash-durable persistence succeeds!
        if let Err(err) = try_log_terminal_event(
            repo_root,
            &serde_json::json!({
                "event": "run_end",
                "kind": "run_end",
                "timestamp": chrono_now(),
                "run_id": run_id,
                "outcome": "killed",
                "reason": "orphaned run detected during startup sweep (process terminated without clean run_end)",
                "generations_run": progress.max_generation,
                "final_sab_score": progress.last_incumbent_score,
                "best_attempted_score": progress.best_attempted_score,
                "duration_secs": duration_secs,
            }),
        ) {
            log_warning(&format!(
                "Startup sweep: failed to persist run_end for orphaned run '{run_id}' in {}: {err}",
                log_path.display()
            ));
            continue;
        }

        // Remove leftover lock file only if it still resolves to the exact unheld (dev, ino)
        #[cfg(unix)]
        if let Some((dev, ino)) = probed_lock_dev_ino {
            let _ = fitness::unlink_if_same_unlocked_inode(&lock_path, dev, ino);
        }
        #[cfg(not(unix))]
        if !is_non_unix_lock_path_held(&lock_path) {
            let _ = std::fs::remove_file(&lock_path);
        }
        closed_count += 1;
    }

    if closed_count > 0 {
        log_warning(&format!(
            "Startup sweep: marked {closed_count} orphaned run(s) as killed in .evolution-log.jsonl"
        ));
    }

    closed_count
}

fn log_frost(_gen: usize, reason: &str) {
    eprintln!("│  ❄️  FROST: {}", reason);
    eprintln!("╰────────────────────────────────────────────────────╯");
}

pub(crate) fn format_reject_headline(
    rating: &GenerationRating,
    winner_score: f64,
    baseline_score: f64,
    sab_measured: bool,
) -> String {
    if sab_measured {
        format!(
            "│  {} SAB {:.0} vs baseline {:.0} — rejected",
            rating, winner_score, baseline_score
        )
    } else {
        format!(
            "│  {} compile/test {:.0}% vs baseline {:.0}% — rejected",
            rating, winner_score, baseline_score
        )
    }
}

fn log_reject(
    _gen: usize,
    rating: &GenerationRating,
    winner_score: f64,
    baseline_score: f64,
    sab_measured: bool,
) {
    eprintln!(
        "{}",
        format_reject_headline(rating, winner_score, baseline_score, sab_measured)
    );
    eprintln!("╰────────────────────────────────────────────────────╯");
}

#[cfg(test)]
#[path = "../../tests/unit/evolution/daemon/daemon_test.rs"]
mod tests;

#[cfg(test)]
mod unified_sab_score_tests {
    use super::*;

    #[test]
    fn unified_compile_test_sab_score_never_creates_phantom_promotion_delta() {
        let sab = compile_test_sab_score(42, 42).expect("non-empty suite produces score");
        assert!((sab - 100.0).abs() < 1e-9);
        assert_eq!(compile_test_sab_score(0, 0), None);

        let base = FitnessMetrics {
            sab_score: sab,
            tokens_used: None,
            token_budget: DEFAULT_TOKEN_BUDGET,
            wall_clock_secs: 2.0,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            full_evaluation_secs: Some(3.0),
            test_pass_pct: sab,
            binary_size_mb: 12.0,
            max_binary_size_mb: 0.0,
            tests_passed: 42,
            tests_total: 42,
            visual_score: 0.0,
            compile_verified: None,
            test_verified: None,
            clippy_verified: None,
            rustfmt_verified: None,
        };
        let cand = base.clone();
        let weights = crate::evolution::FitnessWeights::default();
        let base_comp = weights.composite(&base);
        let cand_comp = weights.composite(&cand);
        let dec =
            evaluate_candidate_promotion(base_comp, cand_comp, None, None, &base, &cand, &[None]);
        assert!(
            !matches!(dec, PromotionDecision::Promote),
            "identical 42/42 compile+test pass ratio must never promote on phantom haircut delta: {dec:?}"
        );
    }

    #[test]
    fn empirical_noise_margin_above_default_is_not_clamped_down() {
        let mk_sab = |agg: f64, s1: f64, s2: f64| fitness::SabResult {
            aggregate_score: agg,
            scenario_scores: vec![
                fitness::ScenarioScore {
                    name: "s1".into(),
                    difficulty: fitness::Difficulty::Medium,
                    score: s1,
                    tests_passed: true,
                    broken_tests_fixed: false,
                    clean_exit: true,
                    tokens_used: Some(1000),
                    duration: std::time::Duration::from_secs(1),
                },
                fitness::ScenarioScore {
                    name: "s2".into(),
                    difficulty: fitness::Difficulty::Medium,
                    score: s2,
                    tests_passed: true,
                    broken_tests_fixed: false,
                    clean_exit: true,
                    tokens_used: Some(1000),
                    duration: std::time::Duration::from_secs(1),
                },
            ],
            total_tokens_used: Some(2000),
            wall_clock: std::time::Duration::from_secs(2),
            rating: GenerationRating::Grow,
            binary_sha256: "00".into(),
            pinned_binary_bytes: Some(12 * 1024 * 1024),
            model: Some("test-model".into()),
            endpoint: Some("http://localhost:8000/v1".into()),
            run_id: "r1".into(),
            report_path: PathBuf::new(),
        };
        // Paired deltas [0.0, 2.0]: mean = 1.0, sample variance = 2.0, SE = sqrt(2/2) = 1.0.
        let base_sab = mk_sab(80.0, 80.0, 80.0);
        let cand_sab = mk_sab(80.6, 80.0, 82.0);
        let margin = compute_empirical_noise_margin(Some(&base_sab), Some(&cand_sab));
        assert!((margin - 1.0).abs() < 1e-9, "got margin={margin}");

        let base_m = FitnessMetrics {
            sab_score: 80.0,
            tokens_used: Some(2000),
            token_budget: DEFAULT_TOKEN_BUDGET,
            wall_clock_secs: 2.0,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            full_evaluation_secs: Some(2.0),
            test_pass_pct: 100.0,
            binary_size_mb: 12.0,
            max_binary_size_mb: 50.0,
            tests_passed: 42,
            tests_total: 42,
            visual_score: 0.0,
            compile_verified: None,
            test_verified: None,
            clippy_verified: None,
            rustfmt_verified: None,
        };
        let mut cand_m = base_m.clone();
        cand_m.sab_score = 80.6; // aggregate delta 0.6 <= measured SE 1.0 (stays within-noise!)
        let dec = evaluate_candidate_promotion(
            0.80,
            0.85,
            Some(&base_sab),
            Some(&cand_sab),
            &base_m,
            &cand_m,
            &[Some(2000), Some(2000)],
        );
        assert!(
            matches!(dec, PromotionDecision::Reject(ref r) if r.contains("within noise margin (1.00)")),
            "aggregate delta 0.6 below SE=1.0 must stay on within-noise token gate: {dec:?}"
        );

        let mut unmeasured_cand = cand_m.clone();
        unmeasured_cand.sab_score = 85.0;
        unmeasured_cand.binary_size_mb = 0.0;
        let unmeasured_dec = evaluate_candidate_promotion(
            0.80,
            0.90,
            None,
            None,
            &base_m,
            &unmeasured_cand,
            &[Some(1500), Some(1500)],
        );
        assert!(
            matches!(unmeasured_dec, PromotionDecision::Reject(ref r) if r.contains("binary size unmeasured")),
            "unmeasured candidate binary size must reject promotion: {unmeasured_dec:?}"
        );
    }

    #[test]
    fn load_active_policy_rejects_non_string_slots_and_base_revision_rejects_one_sided_none() {
        assert!(winner_base_revision_gate(None, None).is_err());
        assert!(winner_base_revision_gate(Some("abc"), Some("abc")).is_ok());
        let e1 = winner_base_revision_gate(Some("abc"), None).unwrap_err();
        assert!(e1.contains("not be like-for-like"), "{e1}");
        let e2 = winner_base_revision_gate(None, Some("def")).unwrap_err();
        assert!(e2.contains("not be like-for-like"), "{e2}");

        let tmp = tempfile::tempdir().unwrap();
        let real_tree = tmp.path().join("real.jsonl");
        std::fs::write(&real_tree, b"{\"id\":\"a\"}\n").unwrap();
        let d1 = crate::evolution::tree_log::compute_sha256(b"{\"id\":\"a\"}\n");
        let d2 = crate::evolution::tree_log::compute_sha256(b"missing");
        let digests = vec![d1, d2];
        let hash = crate::evolution::replay::compute_policy_evidence_hash(
            "ParetoAdaptivePolicy",
            0.9,
            0.7,
            0.95,
            0.2,
            &digests,
            "rep",
        );
        let policy_path = tmp.path().join("active_policy.json");
        let bad_payload = serde_json::json!({
            "policy_name": "ParetoAdaptivePolicy",
            "validation_objective": 0.9,
            "incumbent_objective": 0.7,
            "kendall_w": 0.95,
            "beta": 0.2,
            "tree_files": [real_tree.to_string_lossy(), serde_json::Value::Null],
            "tree_digests": digests,
            "report_digest": "rep",
            "evidence_hash": hash,
        });
        std::fs::write(&policy_path, serde_json::to_string(&bad_payload).unwrap()).unwrap();
        let loaded = load_active_policy(&policy_path, 3);
        assert_eq!(loaded.policy_name, "FixedPopulation (Incumbent)");
        assert!(loaded
            .fallback_reason
            .as_deref()
            .is_some_and(|r| r.contains("tree_files[1]")));
    }

    #[test]
    fn measure_release_binary_size_mb_distinguishes_lib_only_from_missing_binary() {
        let lib_tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(lib_tmp.path().join("src")).unwrap();
        std::fs::write(
            lib_tmp.path().join("Cargo.toml"),
            "[package]\nname = \"test_pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/small.rs\"\n",
        )
        .unwrap();
        std::fs::write(lib_tmp.path().join("src/small.rs"), "pub fn f() {}\n").unwrap();
        let unmeasured = measure_release_binary_size_mb(lib_tmp.path()).unwrap();
        assert_eq!(unmeasured, 0.0);

        let bin_tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(bin_tmp.path().join("src")).unwrap();
        std::fs::write(
            bin_tmp.path().join("Cargo.toml"),
            "[package]\nname = \"selfware\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(bin_tmp.path().join("src/main.rs"), "fn main() {}\n").unwrap();
        assert!(measure_release_binary_size_mb(bin_tmp.path()).is_err());

        let rel_dir = bin_tmp.path().join("target/release");
        std::fs::create_dir_all(&rel_dir).unwrap();
        let bin_path = rel_dir.join(format!("selfware{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&bin_path, b"").unwrap();
        assert!(measure_release_binary_size_mb(bin_tmp.path()).is_err());

        std::fs::write(&bin_path, vec![0x7f; 1048576]).unwrap();
        let measured = measure_release_binary_size_mb(bin_tmp.path()).unwrap();
        assert!((measured - 1.0).abs() < 1e-6, "got {measured}");
    }

    #[test]
    fn replicate_arm2_validation_discards_unclean_mismatched_sha_suite_or_regressed_tokens() {
        let base_sha = "a".repeat(64);
        let cand_sha = "b".repeat(64);
        let mk_arm = |sha: &str,
                      s1_score: f64,
                      s2_score: f64,
                      agg_score: f64,
                      tok: u64,
                      clean: bool,
                      s1_pass: bool,
                      s2_name: &str| fitness::SabResult {
            aggregate_score: agg_score,
            scenario_scores: vec![
                fitness::ScenarioScore {
                    name: "s1".into(),
                    difficulty: fitness::Difficulty::Medium,
                    score: s1_score,
                    tests_passed: s1_pass,
                    broken_tests_fixed: false,
                    clean_exit: clean,
                    tokens_used: Some(tok / 2),
                    duration: std::time::Duration::from_secs(1),
                },
                fitness::ScenarioScore {
                    name: s2_name.into(),
                    difficulty: fitness::Difficulty::Medium,
                    score: s2_score,
                    tests_passed: true,
                    broken_tests_fixed: false,
                    clean_exit: true,
                    tokens_used: Some(tok / 2),
                    duration: std::time::Duration::from_secs(1),
                },
            ],
            total_tokens_used: Some(tok),
            wall_clock: std::time::Duration::from_secs(2),
            rating: GenerationRating::Grow,
            binary_sha256: sha.to_string(),
            pinned_binary_bytes: Some(12 * 1024 * 1024),
            model: Some("test-model".into()),
            endpoint: Some("http://localhost:8000/v1".into()),
            run_id: "run-1".into(),
            report_path: PathBuf::new(),
        };

        // Paired scenario diffs (-0.5 on s1, +0.9 on s2) yield empirical SE = 0.7 >= sab_delta (0.2),
        // exercising the within-noise replicated token-efficiency promotion gate.
        let base1 = mk_arm(&base_sha, 79.0, 81.0, 80.0, 2000, true, true, "s2");
        let base2_ok = mk_arm(&base_sha, 79.0, 81.0, 80.0, 2020, true, true, "s2");
        let cand1 = mk_arm(&cand_sha, 78.5, 81.9, 80.2, 1600, true, true, "s2");
        let cand2_ok = mk_arm(&cand_sha, 78.5, 81.9, 80.2, 1620, true, true, "s2");

        let base_m = build_sab_baseline_metrics(&base1, 50.0, None);
        let mut cand_m = metrics_from_sab_result(&cand1, 50.0);
        cand_m.tests_passed = 10;
        cand_m.tests_total = 10;
        let mut base_m = base_m;
        base_m.tests_passed = 10;
        base_m.tests_total = 10;

        // Valid baseline + candidate arm 2 -> promotes on >5% token cut within noise.
        let (base_arms_ok, base_err) =
            resolve_replicate_token_arms(&base1, Some(&base2_ok), Some(&base1));
        assert!(base_err.is_none());
        let (cand_arms_ok, cand_err) =
            resolve_replicate_token_arms(&cand1, Some(&cand2_ok), Some(&base1));
        assert!(cand_err.is_none());
        assert_eq!(
            evaluate_candidate_promotion_replicated(
                0.80,
                0.85,
                Some(&base1),
                Some(&cand1),
                &base_m,
                &cand_m,
                &base_arms_ok,
                &cand_arms_ok,
            ),
            PromotionDecision::Promote
        );

        // Invalid candidate arm-2 variants MUST discard arm-2 tokens (`None`) and reject within-noise Promote.
        let bad_cand_arms = [
            (
                "unclean_exit",
                mk_arm(&cand_sha, 78.5, 81.9, 80.2, 1500, false, true, "s2"),
            ),
            (
                "different_binary_sha",
                mk_arm(&"c".repeat(64), 78.5, 81.9, 80.2, 1500, true, true, "s2"),
            ),
            (
                "short_non_hex_sha",
                mk_arm("short", 78.5, 81.9, 80.2, 1500, true, true, "s2"),
            ),
            (
                "scenario_mismatch",
                mk_arm(&cand_sha, 78.5, 81.9, 80.2, 1500, true, true, "s3"),
            ),
            (
                "darwinx_regression",
                mk_arm(&cand_sha, 78.5, 81.9, 80.2, 1500, true, false, "s2"),
            ),
        ];
        for (label, bad_arm2) in &bad_cand_arms {
            let (cand_arms, err) =
                resolve_replicate_token_arms(&cand1, Some(bad_arm2), Some(&base1));
            assert!(err.is_some(), "{label} must be rejected by arm-2 validator");
            assert_eq!(
                cand_arms,
                vec![Some(1600), None],
                "{label} must discard arm-2 tokens"
            );
            let dec = evaluate_candidate_promotion_replicated(
                0.80,
                0.85,
                Some(&base1),
                Some(&cand1),
                &base_m,
                &cand_m,
                &base_arms_ok,
                &cand_arms,
            );
            assert!(
                matches!(dec, PromotionDecision::Reject(_)),
                "{label} must reject within-noise promotion when arm 2 is discarded: {dec:?}"
            );
        }

        // Invalid baseline arm 2 MUST also discard baseline arm-2 tokens and reject within-noise Promote.
        let bad_base2 = mk_arm(&base_sha, 79.0, 81.0, 80.0, 2100, false, true, "s2");
        let (bad_base_arms, base2_err) =
            resolve_replicate_token_arms(&base1, Some(&bad_base2), Some(&base1));
        assert!(base2_err.is_some());
        assert_eq!(bad_base_arms, vec![Some(2000), None]);
        let dec_bad_base = evaluate_candidate_promotion_replicated(
            0.80,
            0.85,
            Some(&base1),
            Some(&cand1),
            &base_m,
            &cand_m,
            &bad_base_arms,
            &cand_arms_ok,
        );
        assert!(matches!(dec_bad_base, PromotionDecision::Reject(_)));
    }

    #[test]
    fn bloom_and_reject_headlines_report_compile_test_and_within_noise_token_promotion_honestly() {
        // 1. Compile+test mode (`sab_measured == false`) never claims `SAB`.
        let ct_bloom = format_bloom_headline(false, 80.0, 100.0, 0.5, None, None, &[]);
        assert!(
            ct_bloom.contains("compile/test") && !ct_bloom.contains("SAB"),
            "compile+test bloom must never say SAB: {ct_bloom}"
        );
        let ct_reject = format_reject_headline(&GenerationRating::Wilt, 95.0, 100.0, false);
        assert!(
            ct_reject.contains("compile/test") && !ct_reject.contains("SAB"),
            "compile+test reject must never say SAB: {ct_reject}"
        );

        // 2. Within-noise SAB token promotion does not claim a SAB bloom; names noise margin + token cut.
        let tok_promo = format_bloom_headline(
            true,
            80.0,
            80.3,
            0.50,
            Some(2000),
            Some(1600),
            &[Some(1600), Some(1640)],
        );
        assert!(
            !tok_promo.contains("BLOOM"),
            "within-noise token promotion must not claim a SAB BLOOM: {tok_promo}"
        );
        assert!(
            tok_promo.contains("within ±0.50 noise margin")
                && tok_promo.contains("token reduction 2000 → 1600"),
            "must name noise margin and measured token reduction: {tok_promo}"
        );

        // 3. Beyond-noise SAB capability improvement reports SAB BLOOM.
        let sab_bloom = format_bloom_headline(true, 80.0, 86.0, 0.50, Some(2000), Some(2000), &[]);
        assert!(
            sab_bloom.contains("BLOOM! SAB 80 → 86 (+6.0)"),
            "beyond-noise SAB gain should report SAB BLOOM: {sab_bloom}"
        );
        let sab_reject = format_reject_headline(&GenerationRating::Wilt, 79.0, 80.0, true);
        assert!(sab_reject.contains("SAB 79 vs baseline 80 — rejected"));

        // 4. Git commit subject & `generation_end.outcome` mirror the exact measurement-aware predicate.
        let (ct_msg, ct_outcome) = format_promotion_commit_and_outcome(
            1,
            2,
            false,
            80.0,
            100.0,
            0.5,
            None,
            None,
            "add passing unit test",
        );
        assert_eq!(ct_outcome, "promoted_compile_test");
        assert!(
            ct_msg.contains("PROMOTED (compile/test, Rank 2)")
                && !ct_msg.contains("BLOOM")
                && !ct_msg.contains("SAB"),
            "compile/test promotion commit must not claim BLOOM or SAB: {ct_msg}"
        );

        let (tok_msg, tok_outcome) = format_promotion_commit_and_outcome(
            2,
            1,
            true,
            80.0,
            80.3,
            0.50,
            Some(2000),
            Some(1600),
            "trim redundant prompt context",
        );
        assert_eq!(tok_outcome, "promoted_token_efficiency");
        assert!(
            tok_msg.contains("PROMOTED (token efficiency, Rank 1)")
                && !tok_msg.contains("BLOOM")
                && tok_msg.contains("80.0 → 80.3")
                && tok_msg.contains("tokens 2000 → 1600"),
            "within-noise token promotion commit must not claim BLOOM: {tok_msg}"
        );

        let (bloom_msg, bloom_outcome) = format_promotion_commit_and_outcome(
            3,
            1,
            true,
            80.0,
            86.5,
            0.50,
            Some(2000),
            Some(1950),
            "improve tool retry recovery",
        );
        assert_eq!(bloom_outcome, "bloom");
        assert_eq!(
            bloom_msg,
            "🧬 Gen 3 BLOOM (Rank 1): 80.0 → 86.5 | improve tool retry recovery"
        );

        // 5. `format_evolution_history` formats token deltas without `{:.0}` string truncation
        //    and does not label non-SAB compile/test runs as SAB.
        let history = format_evolution_history(&[
            GenerationWinner {
                generation: 1,
                description: "Compile/test fix".into(),
                composite_score: 0.80,
                sab_delta: 12.5,
                token_delta: None,
                patch: String::new(),
                git_tag: None,
                run_id: None,
                binary_sha256: None,
                report_path: None,
            },
            GenerationWinner {
                generation: 2,
                description: "SAB token win".into(),
                composite_score: 0.90,
                sab_delta: 0.2,
                token_delta: Some(-4200.0),
                patch: String::new(),
                git_tag: None,
                run_id: Some("sab-run-2".into()),
                binary_sha256: None,
                report_path: Some(PathBuf::from("reports/sab_report.json")),
            },
        ]);
        assert!(
            history.contains("- Gen 2: SAB token win (SAB +0.2, tokens -4200)"),
            "expected SAB label and full signed token delta, got:\n{history}"
        );
        assert!(
            history
                .contains("- Gen 1: Compile/test fix (compile/test +12.5 pp, tokens unmeasured)"),
            "expected compile/test label and full `unmeasured` token string, got:\n{history}"
        );
    }

    #[test]
    fn sab_baseline_metrics_leave_compile_verified_none_without_cargo_check() {
        let sab = fitness::SabResult {
            aggregate_score: 82.0,
            scenario_scores: Vec::new(),
            total_tokens_used: Some(1500),
            wall_clock: std::time::Duration::from_secs(3),
            rating: GenerationRating::Grow,
            binary_sha256: "a".repeat(64),
            pinned_binary_bytes: Some(10 * 1024 * 1024),
            model: Some("test-model".into()),
            endpoint: Some("http://localhost:8000/v1".into()),
            run_id: "r-base".into(),
            report_path: PathBuf::new(),
        };
        let baseline_metrics = build_sab_baseline_metrics(&sab, 50.0, None);
        assert_eq!(
            baseline_metrics.compile_verified, None,
            "SAB release-build baseline must not record cargo-check compile_verified=Some(true)"
        );
        let checked_metrics = build_sab_baseline_metrics(&sab, 50.0, Some(true));
        assert_eq!(checked_metrics.compile_verified, Some(true));
    }

    #[test]
    fn sweep_orphaned_runs_emits_null_final_sab_score_when_unmeasured_and_distinguishes_measured_zero(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let repo_root = tmp.path();
        let runs_dir = repo_root.join(".selfware").join("runs");
        std::fs::create_dir_all(&runs_dir).unwrap();

        let unmeasured_lock = runs_dir.join("run_unmeasured.lock");
        std::fs::write(&unmeasured_lock, "99999999\n").unwrap();

        let log_path = repo_root.join(".evolution-log.jsonl");
        let log_lines = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({
                "event": "start",
                "run_id": "run_unmeasured",
                "pid": 99999999,
                "timestamp": "1700000000.000",
            }),
            serde_json::json!({
                "event": "start",
                "run_id": "run_zero_measured",
                "pid": 99999999,
                "timestamp": "1700000010.000",
            }),
            serde_json::json!({
                "event": "baseline",
                "run_id": "run_zero_measured",
                "sab_score": 0.0,
                "timestamp": "1700000012.000",
            }),
        );
        std::fs::write(&log_path, log_lines).unwrap();

        let closed = sweep_orphaned_runs(repo_root);
        assert_eq!(closed, 2);
        assert!(
            !unmeasured_lock.exists(),
            "verified dead uncontended lock file should be unlinked"
        );

        let updated = std::fs::read_to_string(&log_path).unwrap();
        let mut saw_unmeasured = false;
        let mut saw_zero = false;
        for line in updated.lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if v["event"] == "run_end" && v["run_id"] == "run_unmeasured" {
                saw_unmeasured = true;
                assert!(
                    v["final_sab_score"].is_null(),
                    "unmeasured orphaned run must serialize final_sab_score as null, got: {v}"
                );
                assert!(
                    v["best_attempted_score"].is_null(),
                    "unmeasured orphaned run must serialize best_attempted_score as null, got: {v}"
                );
            }
            if v["event"] == "run_end" && v["run_id"] == "run_zero_measured" {
                saw_zero = true;
                assert_eq!(
                    v["final_sab_score"].as_f64(),
                    Some(0.0),
                    "explicitly measured 0.0 baseline must serialize as 0.0, got: {v}"
                );
                assert_eq!(
                    v["best_attempted_score"].as_f64(),
                    Some(0.0),
                    "explicitly measured 0.0 baseline must serialize best_attempted_score as 0.0, got: {v}"
                );
            }
        }
        assert!(saw_unmeasured && saw_zero);
    }

    #[test]
    fn log_event_sanitizes_secrets_in_sink_and_checkpoint_git_tag_surfaces_failures() {
        let tmp = tempfile::tempdir().unwrap();
        let repo_root = tmp.path();

        // 1. `log_event` / `try_log_event` scrubs credentials & endpoints inside the sink
        //    before writing `.evolution-log.jsonl`.
        try_log_event(
            repo_root,
            &serde_json::json!({
                "event": "start",
                "run_id": "run_sec_01",
                "endpoint": "https://admin:daemon_pw_secret@llm.example:8443/v1?api_key=daemon_key_99",
                "model": "qwen --token=daemon_model_tok_88",
                "reason": "Authorization: Bearer daemon_bearer_77",
            }),
        )
        .unwrap();
        let log_path = repo_root.join(".evolution-log.jsonl");
        let raw_log = std::fs::read_to_string(&log_path).unwrap();
        for secret in [
            "daemon_pw_secret",
            "daemon_key_99",
            "daemon_model_tok_88",
            "daemon_bearer_77",
        ] {
            assert!(
                !raw_log.contains(secret),
                "daemon log_event sink leaked `{secret}`: {raw_log}"
            );
        }

        // 2. Event-log persistence failure returns explicit `Err` from `try_log_event`.
        std::fs::remove_file(&log_path).unwrap();
        std::fs::create_dir(&log_path).unwrap();
        assert!(
            try_log_event(repo_root, &serde_json::json!({"event": "generation_end"})).is_err(),
            "try_log_event must surface persistence failure instead of swallowing it"
        );
        std::fs::remove_dir(&log_path).unwrap();

        // 3. `create_checkpoint_git_tag` fails honestly on a non-git directory (`Err`, never `Ok(tag)`),
        //    succeeds once in an initialized git repository, and returns an explicit `Err` on duplicate
        //    tag collision instead of claiming `Some("evolve-gen-5")` succeeded.
        assert!(
            create_checkpoint_git_tag(repo_root, 5).is_err(),
            "checkpoint git tagging must fail on non-git repo instead of returning phantom tag"
        );

        let git_ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo_root)
            .output()
            .is_ok_and(|o| o.status.success());
        if git_ok {
            let _ = Command::new("git")
                .args(["config", "user.email", "evo@test.local"])
                .current_dir(repo_root)
                .output();
            let _ = Command::new("git")
                .args(["config", "user.name", "Evo Test"])
                .current_dir(repo_root)
                .output();
            std::fs::write(repo_root.join("README.md"), "seed\n").unwrap();
            let _ = Command::new("git")
                .args(["add", "README.md"])
                .current_dir(repo_root)
                .output();
            let committed = Command::new("git")
                .args(["commit", "-q", "-m", "init"])
                .current_dir(repo_root)
                .output()
                .is_ok_and(|o| o.status.success());
            if committed {
                let created = create_checkpoint_git_tag(repo_root, 5).unwrap();
                assert_eq!(created, "evolve-gen-5");
                let dup_err = create_checkpoint_git_tag(repo_root, 5)
                    .expect_err("duplicate checkpoint tag must return Err");
                assert!(
                    dup_err.contains("evolve-gen-5"),
                    "expected tag name in error, got: {dup_err}"
                );
            }
        }
    }

    #[test]
    fn terminal_run_end_persistence_failure_downgrades_clean_completion_to_failed_error() {
        let dir = tempfile::tempdir().unwrap();
        let repo_root = dir.path();

        // Poison `.evolution-log.jsonl` with a directory so writing `run_end` fails
        // deterministically (even when tests run as root).
        let log_path = repo_root.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME);
        std::fs::create_dir(&log_path).unwrap();

        let run_end = serde_json::json!({
            "event": "run_end",
            "kind": "run_end",
            "timestamp": "1700000000.000",
            "run_id": "run_durability_check",
            "outcome": "completed",
            "generations_run": 2,
        });
        let clean_candidate = EvolutionResult {
            generations_run: 2,
            improvements: Vec::new(),
            final_sab_score: 100.0,
            initial_sab_score: 95.0,
            total_duration: std::time::Duration::from_secs(12),
            aborted: None,
            outcome: "completed".to_string(),
            stop_reason: None,
            sab_evaluated: false,
            sab_scores_measured: true,
        };

        let (degraded, io_err) = *persist_terminal_run_end(repo_root, &run_end, clean_candidate)
            .expect_err("unwritable .evolution-log.jsonl must fail persist_terminal_run_end");
        assert!(!io_err.to_string().is_empty());
        assert_eq!(
            degraded.outcome, "failed",
            "failed terminal run_end write must never report outcome == 'completed'"
        );
        let abort_msg = degraded
            .aborted
            .expect("failed terminal run_end write must populate aborted reason");
        assert!(
            abort_msg.contains("failed to persist terminal run_end event"),
            "{abort_msg}"
        );
        assert!(degraded
            .stop_reason
            .as_deref()
            .is_some_and(|s| s.contains("failed to persist terminal run_end event")));

        // Verify writable `.evolution-log.jsonl` succeeds and preserves `"completed"`.
        std::fs::remove_dir(&log_path).unwrap();
        let ok_candidate = EvolutionResult {
            generations_run: 2,
            improvements: Vec::new(),
            final_sab_score: 100.0,
            initial_sab_score: 95.0,
            total_duration: std::time::Duration::from_secs(12),
            aborted: None,
            outcome: "completed".to_string(),
            stop_reason: None,
            sab_evaluated: false,
            sab_scores_measured: true,
        };
        let persisted = persist_terminal_run_end(repo_root, &run_end, ok_candidate)
            .expect("writable .evolution-log.jsonl persists terminal run_end cleanly");
        assert_eq!(persisted.outcome, "completed");
        assert!(persisted.aborted.is_none());
    }

    #[test]
    fn terminal_run_end_persistence_syncs_disk_and_surfaces_sync_data_failures() {
        let dir = tempfile::tempdir().unwrap();
        let repo_root = dir.path();

        let run_end = serde_json::json!({
            "event": "run_end",
            "kind": "run_end",
            "timestamp": "1700000099.000",
            "run_id": "run_fsync_durability",
            "outcome": "completed",
            "endpoint": "https://user:secret_token@api.example.com/v1",
            "generations_run": 3,
        });
        let candidate = EvolutionResult {
            generations_run: 3,
            improvements: Vec::new(),
            final_sab_score: 98.0,
            initial_sab_score: 92.0,
            total_duration: std::time::Duration::from_secs(9),
            aborted: None,
            outcome: "completed".to_string(),
            stop_reason: None,
            sab_evaluated: true,
            sab_scores_measured: true,
        };

        // 1. Verify `sync_data()` runs on the open descriptor AFTER the sanitized JSONL line is flushed.
        let observed_bytes_at_sync = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let observed_probe = std::sync::Arc::clone(&observed_bytes_at_sync);
        let ok_res = persist_terminal_run_end_with_sync(
            repo_root,
            &run_end,
            candidate.clone(),
            move |file| {
                file.sync_data()?;
                observed_probe.store(file.metadata()?.len(), std::sync::atomic::Ordering::Release);
                Ok(())
            },
        )
        .expect("terminal run_end write + sync_data must succeed");
        assert_eq!(ok_res.outcome, "completed");
        assert!(
            observed_bytes_at_sync.load(std::sync::atomic::Ordering::Acquire) > 0,
            "sync_data() must execute after terminal run_end bytes are flushed"
        );
        let log_content =
            std::fs::read_to_string(repo_root.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME))
                .unwrap();
        assert!(log_content.contains("\"run_id\":\"run_fsync_durability\""));
        assert!(
            !log_content.contains("secret_token"),
            "terminal run_end event must still be credential-sanitized before disk sync: {log_content}"
        );

        // 2. Verify a `sync_data()` failure (even after `write_all` + `flush` succeeded)
        //    propagates through `persist_terminal_run_end` and downgrades completion to `"failed"`.
        let (degraded, sync_err) =
            *persist_terminal_run_end_with_sync(repo_root, &run_end, candidate, |_file| {
                Err(std::io::Error::other("injected disk sync_data EIO failure"))
            })
            .expect_err("sync_data() failure must propagate as terminal persistence error");
        assert!(
            sync_err
                .to_string()
                .contains("injected disk sync_data EIO failure"),
            "{sync_err}"
        );
        assert_eq!(
            degraded.outcome, "failed",
            "sync_data() failure must downgrade terminal outcome to 'failed'"
        );
        assert!(degraded
            .aborted
            .as_deref()
            .is_some_and(|s| s.contains("failed to persist terminal run_end event")
                && s.contains("injected disk sync_data EIO failure")));
        assert!(degraded
            .stop_reason
            .as_deref()
            .is_some_and(|s| s.contains("injected disk sync_data EIO failure")));
    }

    #[tokio::test]
    async fn run_lock_acquire_failure_emits_durable_terminal_run_end_and_surfaces_log_failure() {
        // 1. Cross-platform lock failure (poisoned `active_evolution.lock` directory) emits a
        //    durable `run_end` event with `outcome: "aborted"` and `could not acquire run lock`.
        let dir = tempfile::tempdir().unwrap();
        let repo_root = dir.path();
        std::fs::create_dir_all(
            repo_root
                .join(".selfware")
                .join("runs")
                .join("active_evolution.lock"),
        )
        .unwrap();

        let res = evolve(EvolutionConfig::default(), repo_root).await;
        assert_eq!(res.outcome, "aborted");
        assert_eq!(res.generations_run, 0);
        assert!(!res.sab_evaluated);
        assert!(!res.sab_scores_measured);
        assert!(res
            .aborted
            .as_deref()
            .is_some_and(|s| s.contains("could not acquire run lock")));

        let log_path = repo_root.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME);
        let raw_log = std::fs::read_to_string(&log_path)
            .expect("run-lock failure must durably write .evolution-log.jsonl");
        let events: Vec<serde_json::Value> = raw_log
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["event"], "run_end");
        assert_eq!(events[0]["kind"], "run_end");
        assert_eq!(events[0]["outcome"], "aborted");
        assert_eq!(events[0]["generations_run"], 0);
        assert!(events[0]["initial_sab_score"].is_null());
        assert!(events[0]["final_sab_score"].is_null());
        assert!(events[0]["reason"]
            .as_str()
            .is_some_and(|r| r.contains("could not acquire run lock")));

        // 2. On Unix, real `flock` contention against an active `RunLockGuard` also emits `run_end`.
        #[cfg(unix)]
        {
            let flock_dir = tempfile::tempdir().unwrap();
            let flock_root = flock_dir.path();
            let _held = RunLockGuard::acquire(flock_root, "run_active_holder").unwrap();

            let err = try_evolve(EvolutionConfig::default(), flock_root)
                .await
                .expect_err("contended run lock must fail try_evolve");
            assert!(err.to_string().contains("could not acquire run lock"));

            let flock_log =
                std::fs::read_to_string(flock_root.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME))
                    .expect("flock contention must emit run_end event");
            let v: serde_json::Value =
                serde_json::from_str(flock_log.lines().next().unwrap()).unwrap();
            assert_eq!(v["event"], "run_end");
            assert_eq!(v["outcome"], "aborted");
            assert!(v["reason"]
                .as_str()
                .is_some_and(|r| r.contains("could not acquire run lock")));
        }

        // 3. If persisting `run_end` ALSO fails on run-lock failure, `outcome` downgrades to `"failed"`
        //    and retains both the run-lock error and the terminal persistence error.
        let broken_dir = tempfile::tempdir().unwrap();
        let broken_root = broken_dir.path();
        std::fs::create_dir_all(
            broken_root
                .join(".selfware")
                .join("runs")
                .join("active_evolution.lock"),
        )
        .unwrap();
        std::fs::create_dir(broken_root.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME)).unwrap();
        let broken_res = evolve(EvolutionConfig::default(), broken_root).await;
        assert_eq!(broken_res.outcome, "failed");
        let combined = broken_res.aborted.unwrap_or_default();
        assert!(
            combined.contains("could not acquire run lock")
                && combined.contains("failed to persist terminal run_end event"),
            "expected combined lock + durability failure, got: {combined}"
        );
    }

    #[test]
    fn terminal_run_end_propagates_dir_sync_failure_and_refuses_symlinks_via_openat() {
        let run_end = serde_json::json!({
            "event": "run_end",
            "kind": "run_end",
            "timestamp": "1700000123.000",
            "run_id": "run_dir_fsync_check",
            "outcome": "completed",
            "generations_run": 1,
        });
        let candidate = EvolutionResult {
            generations_run: 1,
            improvements: Vec::new(),
            final_sab_score: 96.0,
            initial_sab_score: 95.0,
            total_duration: std::time::Duration::from_secs(4),
            aborted: None,
            outcome: "completed".to_string(),
            stop_reason: None,
            sab_evaluated: false,
            sab_scores_measured: true,
        };

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            // 1. Newly-created `.evolution-log.jsonl` propagates `dir.sync_all()` failure (`Err`)
            //    and downgrades `outcome` to `"failed"`.
            let dir = tempfile::tempdir().unwrap();
            let dir_sync_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let dir_sync_probe = std::sync::Arc::clone(&dir_sync_calls);
            let (degraded, dir_err) = *persist_terminal_run_end_with_syncs(
                dir.path(),
                &run_end,
                candidate.clone(),
                |file| file.sync_data(),
                move |_dir_fd| {
                    dir_sync_probe.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Err(std::io::Error::other(
                        "injected directory sync_all EIO failure",
                    ))
                },
            )
            .expect_err("parent directory sync_all failure on newly-created log must propagate");
            assert_eq!(
                dir_sync_calls.load(std::sync::atomic::Ordering::SeqCst),
                1,
                "directory sync callback must run when .evolution-log.jsonl is created new"
            );
            assert!(dir_err
                .to_string()
                .contains("injected directory sync_all EIO failure"));
            assert_eq!(degraded.outcome, "failed");
            assert!(degraded
                .aborted
                .as_deref()
                .is_some_and(|s| s.contains("injected directory sync_all EIO failure")));

            // 2. Appending to an already-existing `.evolution-log.jsonl` does NOT re-trigger
            //    initial-creation directory sync, and succeeds cleanly.
            let ok_res = persist_terminal_run_end_with_syncs(
                dir.path(),
                &run_end,
                candidate.clone(),
                |file| file.sync_data(),
                |_dir_fd| {
                    Err(std::io::Error::other(
                        "unexpected dir sync on pre-existing log",
                    ))
                },
            )
            .expect("append to pre-existing log must not require created_new dir sync");
            assert_eq!(ok_res.outcome, "completed");

            // 3. Handle-relative `openat(O_NOFOLLOW)` refuses both a symlinked `.evolution-log.jsonl`
            //    AND a symlinked `repo_root` (`O_DIRECTORY | O_NOFOLLOW`) without writing target.
            let sym_sandbox = tempfile::tempdir().unwrap();
            let victim = sym_sandbox.path().join("victim.txt");
            std::fs::write(&victim, "untouched").unwrap();

            let real_repo = sym_sandbox.path().join("real_repo");
            std::fs::create_dir(&real_repo).unwrap();
            symlink(
                &victim,
                real_repo.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME),
            )
            .unwrap();
            assert!(
                persist_terminal_run_end(&real_repo, &run_end, candidate.clone()).is_err(),
                "symlinked .evolution-log.jsonl must be refused"
            );
            assert!(
                try_log_event(&real_repo, &serde_json::json!({"event": "start"})).is_err(),
                "non-terminal try_log_event must also refuse symlinked .evolution-log.jsonl"
            );
            assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");

            let clean_repo = sym_sandbox.path().join("clean_repo");
            std::fs::create_dir(&clean_repo).unwrap();
            let repo_link = sym_sandbox.path().join("repo_symlink");
            symlink(&clean_repo, &repo_link).unwrap();
            assert!(
                persist_terminal_run_end(&repo_link, &run_end, candidate).is_err(),
                "symlinked repo_root must be refused by O_DIRECTORY | O_NOFOLLOW"
            );
            assert!(!clean_repo
                .join(telemetry::EVOLUTION_EVENT_LOG_FILENAME)
                .exists());
        }
        #[cfg(not(unix))]
        {
            let dir = tempfile::tempdir().unwrap();
            let ok_res = persist_terminal_run_end(dir.path(), &run_end, candidate).unwrap();
            assert_eq!(ok_res.outcome, "completed");
        }
    }

    #[test]
    fn global_lock_nofollow_hardlinked_event_log_and_traversal_run_id_refused_fail_closed() {
        // 1. OR-3: `sweep_orphaned_runs` and `RunLockGuard::acquire` refuse malformed /
        //    path-traversal `run_id` values without touching files outside `.selfware/runs`.
        let dir = tempfile::tempdir().unwrap();
        let outside_lock = dir.path().join(".selfware").join("victim.lock");
        std::fs::create_dir_all(dir.path().join(".selfware").join("runs")).unwrap();
        std::fs::write(&outside_lock, "999999999\n").unwrap();

        for bad_id in ["", "../victim", "foo/bar", "foo..bar", &"a".repeat(129)] {
            assert!(
                RunLockGuard::acquire(dir.path(), bad_id).is_err(),
                "RunLockGuard::acquire must refuse invalid run_id {bad_id:?}"
            );
        }

        // Write a poisoned `.evolution-log.jsonl` containing a traversal `run_id`:
        // `sweep_orphaned_runs` must refuse it without deleting `.selfware/victim.lock`
        // or writing a recovered `run_end` for `../victim`!
        let log_file = dir.path().join(telemetry::EVOLUTION_EVENT_LOG_FILENAME);
        std::fs::write(
            &log_file,
            "{\"event\":\"run_start\",\"run_id\":\"../victim\",\"timestamp\":\"2026-12-18T00:00:00Z\"}\n",
        )
        .unwrap();
        let closed = sweep_orphaned_runs(dir.path());
        assert_eq!(closed, 0, "traversal run_id must never be swept");
        assert!(
            outside_lock.exists(),
            "outside victim.lock must remain untouched when run_id contains '../'"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            // 2. OR-2: Symlinked and hardlinked `active_evolution.lock` are refused fail-closed.
            let lock_sandbox = tempfile::tempdir().unwrap();
            let runs_dir = lock_sandbox.path().join(".selfware").join("runs");
            std::fs::create_dir_all(&runs_dir).unwrap();
            let victim = lock_sandbox.path().join("victim_global.txt");
            std::fs::write(&victim, "keep_me_intact").unwrap();

            let global_lock = runs_dir.join("active_evolution.lock");
            symlink(&victim, &global_lock).unwrap();
            assert!(
                RunLockGuard::acquire(lock_sandbox.path(), "run_ok_1").is_err(),
                "symlinked active_evolution.lock must be refused by O_NOFOLLOW"
            );
            assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep_me_intact");
            std::fs::remove_file(&global_lock).unwrap();

            // Hardlinked `active_evolution.lock` (`st_nlink == 2`) is also refused before truncation!
            std::fs::hard_link(&victim, &global_lock).unwrap();
            assert!(
                RunLockGuard::acquire(lock_sandbox.path(), "run_ok_2").is_err(),
                "hardlinked active_evolution.lock (nlink=2) must be refused before truncation"
            );
            assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep_me_intact");
            std::fs::remove_file(&global_lock).unwrap();

            // Clean regular file succeeds.
            let valid_guard =
                RunLockGuard::acquire(lock_sandbox.path(), "run_ok_3").expect("valid lock acquire");
            drop(valid_guard);

            // 3. MD #29: Hardlinked `.evolution-log.jsonl` (`st_nlink != 1`) is refused fail-closed.
            let log_sandbox = tempfile::tempdir().unwrap();
            let log_victim = log_sandbox.path().join("hardlink_target.jsonl");
            std::fs::write(&log_victim, "original\n").unwrap();
            let repo_dir = log_sandbox.path().join("repo");
            std::fs::create_dir(&repo_dir).unwrap();
            std::fs::hard_link(
                &log_victim,
                repo_dir.join(telemetry::EVOLUTION_EVENT_LOG_FILENAME),
            )
            .unwrap();
            let append_res = try_log_event(&repo_dir, &serde_json::json!({"event": "probe"}));
            assert!(
                append_res.is_err(),
                "hardlinked .evolution-log.jsonl must be refused fail-closed"
            );
            assert_eq!(
                std::fs::read_to_string(&log_victim).unwrap(),
                "original\n",
                "hardlinked target file must not receive appended telemetry"
            );
        }
    }

    #[test]
    fn cross_platform_os_file_lock_and_run_lock_guard_enforce_cross_handle_exclusivity() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Direct cross-handle OS file-descriptor lock contention (`std::fs::File::try_lock`,
        //    backed by `flock(LOCK_EX | LOCK_NB)` on Unix and `LockFileEx` on Windows).
        let raw_lock_path = dir.path().join("cross_handle.lock");
        let handle1 = open_evolution_lock_file_nofollow(&raw_lock_path, true).unwrap();
        let handle2 = open_evolution_lock_file_nofollow(&raw_lock_path, false).unwrap();

        try_lock_evolution_file_exclusive(&handle1)
            .expect("first OS handle must acquire exclusive lock");
        assert!(
            matches!(
                try_lock_evolution_file_exclusive(&handle2),
                Err(std::fs::TryLockError::WouldBlock)
            ),
            "second OS handle on the same path must fail closed with WouldBlock while handle1 holds lock"
        );

        unlock_evolution_file(&handle1);
        try_lock_evolution_file_exclusive(&handle2).expect(
            "second OS handle must acquire exclusive lock immediately after handle1 unlocks",
        );
        unlock_evolution_file(&handle2);

        // 2. `RunLockGuard::acquire` enforces cross-handle exclusivity across concurrent
        //    evolution runs on the same repository, protects active runs from `sweep_orphaned_runs`,
        //    and releases cleanly on drop.
        let repo_dir = dir.path().join("evo_repo");
        std::fs::create_dir_all(&repo_dir).unwrap();

        let guard_a = RunLockGuard::acquire(&repo_dir, "run_alpha")
            .expect("initial RunLockGuard::acquire must succeed");
        assert!(guard_a.global_lock_path.is_file());
        assert!(guard_a.lock_path.is_file());

        let contend_different_id = match RunLockGuard::acquire(&repo_dir, "run_beta") {
            Ok(_) => panic!("concurrent RunLockGuard::acquire on same repo must fail closed"),
            Err(err) => err,
        };
        assert!(
            contend_different_id.contains("another evolution process is already running"),
            "expected global lock contention error, got: {contend_different_id}"
        );

        let contend_same_id = match RunLockGuard::acquire(&repo_dir, "run_alpha") {
            Ok(_) => panic!("duplicate RunLockGuard::acquire for active run_id must fail closed"),
            Err(err) => err,
        };
        assert!(
            contend_same_id.contains("Failed to acquire exclusive"),
            "expected exclusive lock contention error, got: {contend_same_id}"
        );

        // Record a `run_start` without `run_end`: while `guard_a` holds the OS lock,
        // `sweep_orphaned_runs` must NEVER sweep the live active run!
        try_log_event(
            &repo_dir,
            &serde_json::json!({
                "event": "run_start",
                "kind": "run_start",
                "timestamp": "2026-12-19T00:00:00Z",
                "run_id": "run_alpha",
                "pid": std::process::id(),
            }),
        )
        .unwrap();
        assert_eq!(
            sweep_orphaned_runs(&repo_dir),
            0,
            "sweep_orphaned_runs must not sweep a live run holding its OS lock"
        );
        assert!(guard_a.lock_path.is_file());

        // Once `guard_a` drops, the per-run lock file is removed and a new run acquires cleanly.
        let old_run_lock = guard_a.lock_path.clone();
        drop(guard_a);
        assert!(
            !old_run_lock.exists(),
            "dropping RunLockGuard must remove per-run lock file"
        );

        let guard_b = RunLockGuard::acquire(&repo_dir, "run_beta")
            .expect("RunLockGuard::acquire must succeed after prior guard drops");
        drop(guard_b);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rustfmt_writeback_rejects_ancestor_directory_symlinks_without_modifying_outside_target(
    ) {
        use std::os::unix::fs::symlink;

        let sandbox = tempfile::tempdir().unwrap();
        let worktree = sandbox.path().join("worktree");
        let outside = sandbox.path().join("outside");
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::create_dir_all(outside.join("nested")).unwrap();

        let outside_victim = outside.join("nested/escape.rs");
        let unformatted = "pub fn   outside_victim( ) -> usize {1+2}\n";
        std::fs::write(&outside_victim, unformatted).unwrap();

        // 1. Relative ancestor inside `worktree` (`src/linked_mod -> outside`) MUST be rejected fail-closed.
        symlink(&outside, worktree.join("src/linked_mod")).unwrap();
        let res_rel = format_rustfmt_targets_via_stdin(
            &worktree,
            &[PathBuf::from("src/linked_mod/nested/escape.rs")],
            "2021",
            std::time::Duration::from_secs(10),
        )
        .await;
        assert!(
            res_rel.is_err(),
            "rustfmt writeback must reject symlinked relative ancestor directory"
        );
        assert_eq!(
            std::fs::read_to_string(&outside_victim).unwrap(),
            unformatted,
            "outside target file must remain completely untouched"
        );

        // 2. Worktree path itself traversing an ancestor symlink (`via_link/nested` where `via_link -> outside`)
        //    MUST ALSO be rejected fail-closed without formatting or touching `outside_victim`.
        let via_link = sandbox.path().join("worktree_ancestor_link");
        symlink(&outside, &via_link).unwrap();
        let worktree_through_symlink = via_link.join("nested");
        let res_anc = format_rustfmt_targets_via_stdin(
            &worktree_through_symlink,
            &[PathBuf::from("escape.rs")],
            "2021",
            std::time::Duration::from_secs(10),
        )
        .await;
        assert!(
            res_anc.is_err(),
            "rustfmt writeback must reject worktree with symlinked ancestor directory"
        );
        assert_eq!(
            std::fs::read_to_string(&outside_victim).unwrap(),
            unformatted,
            "outside target file must remain completely untouched when worktree traverses ancestor symlink"
        );

        // 3. Direct non-symlink writer helper also refuses ancestor symlinks fail-closed.
        assert!(write_contained_nonsymlink_regular_file(
            &worktree,
            Path::new("src/linked_mod/nested/escape.rs"),
            b"overwrite"
        )
        .is_err());
        assert_eq!(
            std::fs::read_to_string(&outside_victim).unwrap(),
            unformatted
        );

        // 4. Positive control: real non-symlink file inside `worktree` formats and atomically writes back.
        let real_target = worktree.join("src/clean.rs");
        std::fs::write(&real_target, "pub fn   clean( )->usize{42}\n").unwrap();
        let rewritten = format_rustfmt_targets_via_stdin(
            &worktree,
            &[PathBuf::from("src/clean.rs")],
            "2021",
            std::time::Duration::from_secs(10),
        )
        .await
        .expect("clean non-symlink rustfmt target must succeed");
        assert_eq!(rewritten, 1);
        assert!(std::fs::read_to_string(&real_target)
            .unwrap()
            .contains("pub fn clean() -> usize"));
    }
}
