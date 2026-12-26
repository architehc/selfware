//! Report generation for long-running tests.

use super::project::{ProjectResult, ProjectStatus};
use std::collections::HashMap;
use std::path::Path;

/// Summary report for a long-running test session.
#[derive(Debug, Clone)]
pub struct LongRunningReport {
    pub results: Vec<ProjectResult>,
    pub total_duration_secs: u64,
    pub rounds: Vec<RoundSummary>,
}

/// Summary for a single round.
#[derive(Debug, Clone)]
pub struct RoundSummary {
    pub round_num: usize,
    pub name: String,
    pub results: Vec<ProjectResult>,
}

impl LongRunningReport {
    /// Create a new empty report.
    pub fn new() -> Self {
        Self {
            results: Vec::new(),
            total_duration_secs: 0,
            rounds: Vec::new(),
        }
    }

    /// Add a result to the report.
    pub fn add_result(&mut self, result: ProjectResult) {
        self.results.push(result);
    }

    /// Add a round summary.
    pub fn add_round(&mut self, round: RoundSummary) {
        self.rounds.push(round);
    }

    /// Set total duration.
    pub fn set_duration(&mut self, secs: u64) {
        self.total_duration_secs = secs;
    }

    /// Count results by status.
    pub fn count_by_status(&self) -> HashMap<ProjectStatus, usize> {
        let mut counts = HashMap::new();
        for result in &self.results {
            *counts.entry(result.status.clone()).or_insert(0) += 1;
        }
        counts
    }

    /// Calculate success rate (GREEN + PARTIAL) / total.
    pub fn success_rate(&self) -> f64 {
        if self.results.is_empty() {
            return 0.0;
        }

        let successful = self
            .results
            .iter()
            .filter(|r| matches!(r.status, ProjectStatus::Green | ProjectStatus::Partial))
            .count();

        successful as f64 / self.results.len() as f64
    }

    /// Calculate green rate.
    pub fn green_rate(&self) -> f64 {
        if self.results.is_empty() {
            return 0.0;
        }

        let green = self
            .results
            .iter()
            .filter(|r| matches!(r.status, ProjectStatus::Green))
            .count();

        green as f64 / self.results.len() as f64
    }

    /// Generate a markdown summary.
    pub fn to_markdown(&self) -> String {
        let counts = self.count_by_status();
        let green = counts.get(&ProjectStatus::Green).copied().unwrap_or(0);
        let partial = counts.get(&ProjectStatus::Partial).copied().unwrap_or(0);
        let compiles = counts.get(&ProjectStatus::Compiles).copied().unwrap_or(0);
        let wrote = counts.get(&ProjectStatus::Wrote).copied().unwrap_or(0);
        let fail = counts.get(&ProjectStatus::Fail).copied().unwrap_or(0);
        let total = self.results.len();

        let hours = self.total_duration_secs / 3600;
        let minutes = (self.total_duration_secs % 3600) / 60;
        let pct = |n: usize| -> f64 {
            if total == 0 {
                0.0
            } else {
                n as f64 / total as f64 * 100.0
            }
        };

        let mut md = format!(
            r#"# Long-Running Test Report

## Summary

| Metric | Value |
|--------|-------|
| Total Projects | {total} |
| Duration | {hours}h{minutes:02}m |
| Success Rate | {:.1}% |
| Green Rate | {:.1}% |

## Results by Status

| Status | Count | Percentage |
|--------|-------|------------|
| 🟢 GREEN | {green} | {:.1}% |
| 🟡 PARTIAL | {partial} | {:.1}% |
| 🔵 COMPILES | {compiles} | {:.1}% |
| ⚪ WROTE | {wrote} | {:.1}% |
| 🔴 FAIL | {fail} | {:.1}% |

## All Results

| # | Project | Status | Time(s) | Steps | Lines | Tests |
|---|---------|--------|---------|-------|-------|-------|
"#,
            self.success_rate() * 100.0,
            self.green_rate() * 100.0,
            pct(green),
            pct(partial),
            pct(compiles),
            pct(wrote),
            pct(fail),
        );

        for (i, result) in self.results.iter().enumerate() {
            let test_str = if result.compiles {
                format!("{}p/{}f", result.tests_passed, result.tests_failed)
            } else {
                "-".to_string()
            };

            md.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                i + 1,
                result.name,
                result.status,
                result.duration_secs,
                result.steps,
                result.src_lines,
                test_str
            ));
        }

        // Add round summaries
        if !self.rounds.is_empty() {
            md.push_str("\n## Round Details\n\n");

            for round in &self.rounds {
                md.push_str(&format!(
                    "### Round {}: {}\n\n",
                    round.round_num, round.name
                ));
                md.push_str("| Project | Status | Time(s) | Tests |\n");
                md.push_str("|---------|--------|---------|-------|\n");

                for result in &round.results {
                    let test_str = if result.compiles {
                        format!("{}p/{}f", result.tests_passed, result.tests_failed)
                    } else {
                        "-".to_string()
                    };

                    md.push_str(&format!(
                        "| {} | {} | {} | {} |\n",
                        result.name, result.status, result.duration_secs, test_str
                    ));
                }

                md.push('\n');
            }
        }

        md
    }

    /// Write the report to a directory.
    pub fn write_to_dir(&self, dir: &Path) -> std::io::Result<()> {
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        std::fs::create_dir_all(dir)?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        let canonical_dir = std::fs::canonicalize(dir)?;

        // Write main report
        let report_path = dir.join("report.md");
        crate::session::checkpoint::write_bytes_atomically(
            &report_path,
            self.to_markdown().as_bytes(),
            0o644,
        )?;

        // Write summary JSON (disambiguating runner_process_finished from task_status per P1.4)
        let count_status = |target: crate::errors::TaskExecutionStatus| {
            self.results
                .iter()
                .filter(|r| r.task_status() == target)
                .count()
        };
        let summary = serde_json::json!({
            "runner_process_finished": true,
            "harness_status": "runner_process_finished",
            "total_projects": self.results.len(),
            "total_duration_secs": self.total_duration_secs,
            "success_rate": self.success_rate(),
            "green_rate": self.green_rate(),
            "by_status": {
                "green": self.results.iter().filter(|r| matches!(r.status, ProjectStatus::Green)).count(),
                "partial": self.results.iter().filter(|r| matches!(r.status, ProjectStatus::Partial)).count(),
                "compiles": self.results.iter().filter(|r| matches!(r.status, ProjectStatus::Compiles)).count(),
                "wrote": self.results.iter().filter(|r| matches!(r.status, ProjectStatus::Wrote)).count(),
                "fail": self.results.iter().filter(|r| matches!(r.status, ProjectStatus::Fail)).count(),
            },
            "by_task_status": {
                "task_succeeded": count_status(crate::errors::TaskExecutionStatus::TaskSucceeded),
                "task_partial": count_status(crate::errors::TaskExecutionStatus::TaskPartial),
                "task_failed": count_status(crate::errors::TaskExecutionStatus::TaskFailed),
                "task_timed_out": count_status(crate::errors::TaskExecutionStatus::TaskTimedOut),
            },
            "results": self.results.iter().map(|r| {
                serde_json::json!({
                    "name": r.name,
                    "runner_process_finished": r.runner_process_finished(),
                    "task_status": r.task_status(),
                    "status": r.status.to_string(),
                    "duration_secs": r.duration_secs,
                    "steps": r.steps,
                    "src_lines": r.src_lines,
                    "compiles": r.compiles,
                    "tests_passed": r.tests_passed,
                    "tests_failed": r.tests_failed,
                    "outcome_label": r.outcome_label,
                })
            }).collect::<Vec<_>>(),
        });

        let json_path = dir.join("summary.json");
        let summary_bytes = serde_json::to_vec_pretty(&summary).map_err(std::io::Error::other)?;
        crate::session::checkpoint::write_bytes_atomically(&json_path, &summary_bytes, 0o644)?;

        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        let post_canonical_dir = std::fs::canonicalize(dir)?;
        if post_canonical_dir != canonical_dir {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "output directory {} canonical path shifted during write",
                    dir.display()
                ),
            ));
        }
        for written_path in [&report_path, &json_path] {
            let meta = std::fs::symlink_metadata(written_path)?;
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "report output {} is not a regular file",
                        written_path.display()
                    ),
                ));
            }
            let canonical_report = std::fs::canonicalize(written_path)?;
            if canonical_report.parent() != Some(post_canonical_dir.as_path()) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "report output {} escaped canonical output directory {}",
                        written_path.display(),
                        post_canonical_dir.display()
                    ),
                ));
            }
        }

        Ok(())
    }
}

impl Default for LongRunningReport {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/long_running/report/report_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn write_to_dir_rejects_symlink_ancestors_and_planted_files() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let existing_sub = outside_dir.join("existing_sub");
        std::fs::create_dir(&existing_sub).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.txt");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let report = LongRunningReport::new();
        let sym_out = tmp.path().join("sym_out");
        symlink(&outside_dir, &sym_out).unwrap();

        assert!(report.write_to_dir(&sym_out).is_err());
        assert!(!outside_dir.join("report.md").exists());

        assert!(report.write_to_dir(&sym_out.join("nested")).is_err());
        assert!(!outside_dir.join("nested").exists());

        assert!(report.write_to_dir(&sym_out.join("existing_sub")).is_err());
        assert!(!existing_sub.join("report.md").exists());

        let real_with_sym = tmp.path().join("real_with_sym");
        std::fs::create_dir(&real_with_sym).unwrap();
        symlink(&outside_file, real_with_sym.join("report.md")).unwrap();
        assert!(report.write_to_dir(&real_with_sym).is_err());
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");

        let real_out = tmp.path().join("real_out");
        report.write_to_dir(&real_out).unwrap();
        assert!(real_out.join("report.md").is_file());
        assert!(real_out.join("summary.json").is_file());
    }
}
