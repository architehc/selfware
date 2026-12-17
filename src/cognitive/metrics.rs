//! Performance Metrics Collection
//!
//! Append-only metrics store for tracking agent performance over time.
//! Used by the self-improvement loop to measure effectiveness of changes.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Schema of the snapshots this build writes. Lines without a
/// `schema_version` were written before the terminal-outcome fix and cause
/// [`MetricsStore::load_all`] to fail closed rather than mixing legacy
/// survivorship samples or mistaking a legacy-only file for an empty store.
pub const PERFORMANCE_SNAPSHOT_SCHEMA: u32 = 1;

/// How a task run ended. One snapshot is recorded per terminal outcome, so a
/// failed, timed-out, budget-stopped or interrupted run is in the denominator
/// exactly like a completed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalOutcome {
    /// Natural completion under a clean ✅ verdict (`FailureMode::is_clean_success`).
    Completed,
    /// Natural completion (`Ok(())`) under a non-failure verdict whose banner
    /// withheld ✅ due to a caveat (verification/audit not performed,
    /// unverified citations, partial review coverage, etc.).
    CompletedWithCaveat,
    /// Any failure verdict or error that is not one of the stops below.
    Failed,
    /// The wall-clock or per-call time budget stopped the run.
    Timeout,
    /// The token or cost budget stopped the run.
    BudgetStop,
    /// The run was cancelled from outside (Ctrl+C, SIGTERM, supervisor).
    Interrupted,
}

/// Measured facts about one finished task run, gathered from the same
/// counters the terminal result (`SessionResult`) reports.
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalRunStats {
    pub outcome: TerminalOutcome,
    /// The classified failure-mode tag (`REAL_EDIT`, `TIMEOUT`, ...); `None`
    /// when the run was stopped before any verdict was classified.
    pub failure_mode: Option<String>,
    /// Agent-loop turns: the counter `SessionResult.num_turns` reports.
    pub loop_turns: usize,
    /// Tool calls logged in the task checkpoint.
    pub tool_calls: usize,
    /// Errors logged in the task checkpoint.
    pub errors_total: usize,
    /// How many of `errors_total` were recovered.
    pub errors_recovered: usize,
    /// Whether the first verification-shaped check of the run passed;
    /// `None` when no verification ran.
    pub first_verification_passed: Option<bool>,
    /// The credited verification verdict on the final tree (the run
    /// summary's `verification:` line); `None` when no check ran.
    pub final_verification_passed: Option<bool>,
    /// Total LLM tokens (input + output) billed to the run: the counter
    /// `SessionResult.usage.total` reports.
    pub llm_total_tokens: u64,
    /// The run ended with the banner's clean ✅
    /// (`FailureMode::is_clean_success`). `Completed` alone also covers a
    /// real edit whose banner said "verification NOT PERFORMED"; this is the
    /// same decision the user saw, so statistics cannot report green for a
    /// run the terminal did not.
    pub clean_success: bool,
}

/// Performance of one task run, or the average of several.
///
/// Rates that depend on a check are `Option`: a check that did not run is
/// `None` and never counts as a pass (AGENTS.md rule 3). Aggregates average
/// each such rate over the runs where it was measured, and report how often
/// verification did not run at all in `verification_not_run_rate`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerformanceSnapshot {
    /// Timestamp of the snapshot
    pub timestamp: u64,
    /// [`PERFORMANCE_SNAPSHOT_SCHEMA`] at write time. Required on load, so
    /// legacy lines (which lack it) are rejected rather than mixed in.
    pub schema_version: u32,
    /// Terminal outcome of the run; `None` on an aggregate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TerminalOutcome>,
    /// Failure-mode tag of the run; `None` on an aggregate or when no verdict
    /// was classified (see [`TerminalRunStats::failure_mode`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_mode: Option<String>,
    /// Number of task runs this snapshot covers (1 for a single run).
    pub runs: u64,
    /// Fraction of runs that completed cleanly (`outcome == Completed` and
    /// `clean_success == true`). Caveated exit-0 runs (`!clean_success` or
    /// [`TerminalOutcome::CompletedWithCaveat`]) score `0.0`.
    pub task_success_rate: f64,
    /// Fraction of runs that ended with a clean ✅ verdict (the banner's own
    /// decision). `None` on legacy snapshots written before it was measured;
    /// aggregates average over the snapshots that carry it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean_success_rate: Option<f64>,
    /// Average agent-loop turns per run (`SessionResult.num_turns`).
    pub avg_loop_turns: f64,
    /// Average tool calls per run (task checkpoint log).
    pub avg_tool_calls: f64,
    /// Recovered / total checkpoint errors (1.0 when there were none).
    pub error_recovery_rate: f64,
    /// Fraction of measured runs whose FIRST verification passed; `None`
    /// when no covered run ran any verification.
    pub first_verification_pass_rate: Option<f64>,
    /// Average total LLM tokens (input + output) per run
    /// (`SessionResult.usage.total`) — not the context-memory estimate.
    pub avg_llm_total_tokens: f64,
    /// Fraction of measured runs whose credited final verification passed;
    /// `None` when no covered run ran any verification.
    pub final_verification_pass_rate: Option<f64>,
    /// Fraction of runs in which no verification ran at all.
    pub verification_not_run_rate: f64,
    /// Average unrecovered checkpoint errors per run (every kind, not only
    /// compilation errors).
    pub unrecovered_errors_per_run: f64,
    /// Optional label (e.g. "pre-improve-42", "post-improve-42")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

fn bool_rate(value: Option<bool>) -> Option<f64> {
    value.map(|v| if v { 1.0 } else { 0.0 })
}

/// Mean of the measured values; `None` when nothing was measured.
fn mean_measured(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let measured: Vec<f64> = values.flatten().collect();
    (!measured.is_empty()).then(|| measured.iter().sum::<f64>() / measured.len() as f64)
}

impl PerformanceSnapshot {
    /// The snapshot of one finished run.
    pub fn from_terminal_run(stats: &TerminalRunStats) -> Self {
        let verification_ran =
            stats.first_verification_passed.is_some() || stats.final_verification_passed.is_some();
        Self {
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            schema_version: PERFORMANCE_SNAPSHOT_SCHEMA,
            outcome: Some(stats.outcome),
            failure_mode: stats.failure_mode.clone(),
            runs: 1,
            task_success_rate: if stats.outcome == TerminalOutcome::Completed && stats.clean_success
            {
                1.0
            } else {
                0.0
            },
            clean_success_rate: bool_rate(Some(stats.clean_success)),
            avg_loop_turns: stats.loop_turns as f64,
            avg_tool_calls: stats.tool_calls as f64,
            error_recovery_rate: if stats.errors_total > 0 {
                stats.errors_recovered as f64 / stats.errors_total as f64
            } else {
                1.0
            },
            first_verification_pass_rate: bool_rate(stats.first_verification_passed),
            avg_llm_total_tokens: stats.llm_total_tokens as f64,
            final_verification_pass_rate: bool_rate(stats.final_verification_passed),
            verification_not_run_rate: if verification_ran { 0.0 } else { 1.0 },
            unrecovered_errors_per_run: stats.errors_total.saturating_sub(stats.errors_recovered)
                as f64,
            label: None,
        }
    }

    /// Add a label to this snapshot
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Average several snapshots. Each snapshot counts once; check-dependent
    /// rates average over the snapshots where the check ran.
    pub fn average(snapshots: &[PerformanceSnapshot]) -> Option<PerformanceSnapshot> {
        if snapshots.is_empty() {
            return None;
        }
        let count = snapshots.len() as f64;
        let mean =
            |f: fn(&PerformanceSnapshot) -> f64| snapshots.iter().map(f).sum::<f64>() / count;
        Some(PerformanceSnapshot {
            timestamp: snapshots.last().map(|s| s.timestamp).unwrap_or(0),
            schema_version: PERFORMANCE_SNAPSHOT_SCHEMA,
            outcome: None,
            failure_mode: None,
            runs: snapshots.iter().map(|s| s.runs).sum(),
            task_success_rate: mean(|s| s.task_success_rate),
            clean_success_rate: mean_measured(snapshots.iter().map(|s| s.clean_success_rate)),
            avg_loop_turns: mean(|s| s.avg_loop_turns),
            avg_tool_calls: mean(|s| s.avg_tool_calls),
            error_recovery_rate: mean(|s| s.error_recovery_rate),
            first_verification_pass_rate: mean_measured(
                snapshots.iter().map(|s| s.first_verification_pass_rate),
            ),
            avg_llm_total_tokens: mean(|s| s.avg_llm_total_tokens),
            final_verification_pass_rate: mean_measured(
                snapshots.iter().map(|s| s.final_verification_pass_rate),
            ),
            verification_not_run_rate: mean(|s| s.verification_not_run_rate),
            unrecovered_errors_per_run: mean(|s| s.unrecovered_errors_per_run),
            label: Some(format!("avg_of_{}", snapshots.len())),
        })
    }

    /// Compute weighted delta between two snapshots (positive = improvement).
    /// A verification rate missing on either side contributes nothing: an
    /// unmeasured check is neither an improvement nor a regression.
    pub fn effectiveness_delta(&self, before: &PerformanceSnapshot) -> f64 {
        let delta_success = self.task_success_rate - before.task_success_rate;
        let delta_verification = match (
            self.first_verification_pass_rate,
            before.first_verification_pass_rate,
        ) {
            (Some(after), Some(before)) => after - before,
            _ => 0.0,
        };
        let delta_iterations = before.avg_loop_turns - self.avg_loop_turns; // lower is better
        let delta_recovery = self.error_recovery_rate - before.error_recovery_rate;
        let delta_tokens = before.avg_llm_total_tokens - self.avg_llm_total_tokens; // lower is better

        // Normalize token delta to 0-1 scale (cap at 50% improvement)
        let norm_tokens = if before.avg_llm_total_tokens > 0.0 {
            (delta_tokens / before.avg_llm_total_tokens).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let norm_iterations = if before.avg_loop_turns > 0.0 {
            (delta_iterations / before.avg_loop_turns).clamp(-1.0, 1.0)
        } else {
            0.0
        };

        0.3 * delta_success
            + 0.2 * delta_verification
            + 0.2 * norm_iterations
            + 0.15 * delta_recovery
            + 0.15 * norm_tokens
    }
}

/// Append-only JSONL store for performance snapshots.
///
/// Legacy lines (no `schema_version`) are skipped on load. They were written
/// only by successful completions — failed, timed-out and interrupted runs
/// never wrote one — with `test_pass_rate` copied from success and a token
/// field holding the context-memory estimate. Every legacy sample is
/// therefore survivorship-biased and cannot be corrected after the fact;
/// mixing them with terminal-outcome snapshots would re-inflate the success
/// rate. The file is not rewritten, so the old lines remain for inspection.
pub struct MetricsStore {
    path: PathBuf,
}

impl MetricsStore {
    /// Create a new metrics store at the default path
    pub fn new() -> Self {
        let path = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("selfware")
            .join("metrics")
            .join("snapshots.jsonl");
        Self { path }
    }

    /// Create a metrics store at a custom path
    pub fn with_path(path: PathBuf) -> Self {
        Self { path }
    }

    /// Record a new performance snapshot (append to JSONL)
    pub fn record(&self, snapshot: &PerformanceSnapshot) -> Result<()> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            if !Self::check_parent_dir(parent)? {
                std::fs::create_dir_all(parent)?;
            }
            Self::check_parent_dir(parent)?;
        }
        match std::fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                anyhow::bail!(
                    "Refusing to append metrics to symlink or non-regular file {}",
                    self.path.display()
                );
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        #[cfg(unix)]
        let mut file = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&self.path)?
        };
        #[cfg(not(unix))]
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let line = serde_json::to_string(snapshot)?;
        writeln!(file, "{}", line)?;
        Ok(())
    }

    /// Get the latest snapshot
    pub fn latest(&self) -> Result<Option<PerformanceSnapshot>> {
        let snapshots = self.load_all()?;
        Ok(snapshots.into_iter().last())
    }

    /// Get the last N snapshots for trend analysis
    pub fn trend(&self, n: usize) -> Result<Vec<PerformanceSnapshot>> {
        let snapshots = self.load_all()?;
        let start = snapshots.len().saturating_sub(n);
        Ok(snapshots[start..].to_vec())
    }

    /// Compute the running average of the last N snapshots
    pub fn running_average(&self, n: usize) -> Result<Option<PerformanceSnapshot>> {
        Ok(PerformanceSnapshot::average(&self.trend(n)?))
    }

    fn is_macos_system_root_symlink(path: &std::path::Path) -> bool {
        #[cfg(target_os = "macos")]
        {
            (path == std::path::Path::new("/var")
                && std::fs::read_link(path).ok().as_deref()
                    == Some(std::path::Path::new("private/var")))
                || (path == std::path::Path::new("/tmp")
                    && std::fs::read_link(path).ok().as_deref()
                        == Some(std::path::Path::new("private/tmp")))
                || (path == std::path::Path::new("/etc")
                    && std::fs::read_link(path).ok().as_deref()
                        == Some(std::path::Path::new("private/etc")))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            false
        }
    }

    fn check_parent_dir(parent: &std::path::Path) -> Result<bool> {
        let mut parent_exists = false;
        for (idx, anc) in parent.ancestors().enumerate() {
            if anc.as_os_str().is_empty() {
                break;
            }
            if Self::is_macos_system_root_symlink(anc) {
                if idx == 0 && std::fs::metadata(anc).is_ok_and(|m| m.is_dir()) {
                    parent_exists = true;
                }
                continue;
            }
            match std::fs::symlink_metadata(anc) {
                Ok(am) => {
                    if am.file_type().is_symlink() || !am.is_dir() {
                        anyhow::bail!(
                            "Refusing metrics ancestor that is a symlink or non-directory: {}",
                            anc.display()
                        );
                    }
                    if idx == 0 {
                        parent_exists = true;
                    }
                }
                Err(ae) if ae.kind() == std::io::ErrorKind::NotFound => continue,
                Err(ae) => return Err(ae.into()),
            }
        }
        Ok(parent_exists)
    }

    /// Load all performance snapshots from disk, failing closed on symlinks,
    /// non-regular files, stat/read errors, or any legacy/corrupt JSONL line.
    pub fn load_all(&self) -> Result<Vec<PerformanceSnapshot>> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            if !Self::check_parent_dir(parent)? {
                return Ok(Vec::new());
            }
        }
        match std::fs::symlink_metadata(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    anyhow::bail!(
                        "Refusing to read non-regular or symlinked metrics store {}",
                        self.path.display()
                    );
                }
            }
        }
        let content = crate::tools::file::read_to_string_capped(
            &self.path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )?;
        let mut snapshots = Vec::new();
        let mut bad_lines = Vec::new();
        for (idx, line) in content.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<PerformanceSnapshot>(line) {
                Ok(snapshot) => snapshots.push(snapshot),
                Err(err) => bad_lines.push(format!("line {}: {}", idx + 1, err)),
            }
        }
        if !bad_lines.is_empty() {
            anyhow::bail!(
                "Refusing to load metrics store {} with {} legacy or corrupt snapshot line(s) ({})",
                self.path.display(),
                bad_lines.len(),
                bad_lines[0]
            );
        }
        Ok(snapshots)
    }
}

impl Default for MetricsStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/metrics/metrics_test.rs"]
mod tests;

#[cfg(test)]
mod caveat_success_rate_tests {
    use super::*;

    #[test]
    fn caveated_exit_zero_runs_have_zero_task_success_rate() {
        let caveated_completed = PerformanceSnapshot::from_terminal_run(&TerminalRunStats {
            outcome: TerminalOutcome::Completed,
            failure_mode: Some("REAL_EDIT".to_string()),
            loop_turns: 3,
            tool_calls: 2,
            errors_total: 0,
            errors_recovered: 0,
            first_verification_passed: None,
            final_verification_passed: None,
            llm_total_tokens: 100,
            clean_success: false,
        });
        assert_eq!(caveated_completed.task_success_rate, 0.0);
        assert_eq!(caveated_completed.clean_success_rate, Some(0.0));

        let explicit_caveat_outcome = PerformanceSnapshot::from_terminal_run(&TerminalRunStats {
            outcome: TerminalOutcome::CompletedWithCaveat,
            failure_mode: Some("REAL_EDIT".to_string()),
            loop_turns: 3,
            tool_calls: 2,
            errors_total: 0,
            errors_recovered: 0,
            first_verification_passed: None,
            final_verification_passed: None,
            llm_total_tokens: 100,
            clean_success: false,
        });
        assert_eq!(explicit_caveat_outcome.task_success_rate, 0.0);
        assert_eq!(
            explicit_caveat_outcome.outcome,
            Some(TerminalOutcome::CompletedWithCaveat)
        );

        let clean = PerformanceSnapshot::from_terminal_run(&TerminalRunStats {
            outcome: TerminalOutcome::Completed,
            failure_mode: Some("REAL_EDIT".to_string()),
            loop_turns: 3,
            tool_calls: 2,
            errors_total: 0,
            errors_recovered: 0,
            first_verification_passed: Some(true),
            final_verification_passed: Some(true),
            llm_total_tokens: 100,
            clean_success: true,
        });
        assert_eq!(clean.task_success_rate, 1.0);
        assert_eq!(clean.clean_success_rate, Some(1.0));
    }
}
