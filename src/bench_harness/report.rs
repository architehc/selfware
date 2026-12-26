//! Aggregated benchmark report with throughput and latency statistics.

use serde::{Deserialize, Serialize};

use super::config::HarnessConfig;
use super::task::StreamResult;

/// Complete benchmark harness report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessReport {
    /// ISO 8601 timestamp of the run.
    pub timestamp: String,
    /// Model identifier.
    pub model: String,
    /// Endpoint used.
    pub endpoint: String,
    /// Concurrency level.
    pub max_concurrent: usize,
    /// Total tasks submitted.
    pub tasks_total: usize,
    /// Tasks that passed evaluation.
    pub tasks_passed: usize,
    /// Tasks that failed (errors or eval failure).
    pub tasks_failed: usize,
    /// Total prompt tokens consumed.
    pub total_prompt_tokens: u64,
    /// Total completion tokens generated.
    pub total_completion_tokens: u64,
    /// Aggregate tokens/second (completion tokens / wall-clock seconds).
    pub tokens_per_sec: f64,
    /// Active inference tokens/second (excluding gateway queue wait time).
    #[serde(default)]
    pub inference_tokens_per_sec: f64,
    /// Total queue wait time across transport-succeeded tasks in milliseconds.
    #[serde(default)]
    pub total_queue_wait_ms: u64,
    /// Active inference p50 latency in milliseconds (`latency_ms - queue_wait_ms`).
    #[serde(default)]
    pub inference_p50_ms: u64,
    /// Latency percentiles in milliseconds.
    pub latency_p50_ms: u64,
    pub latency_p95_ms: u64,
    pub latency_p99_ms: u64,
    /// Average latency in milliseconds.
    pub latency_avg_ms: f64,
    /// Min/max latency.
    pub latency_min_ms: u64,
    pub latency_max_ms: u64,
    /// Average evaluation score across all tasks that produced an eval result
    /// (not only passed ones — failed evals contribute their score too).
    pub avg_score: f64,
    /// Total wall-clock duration in seconds.
    pub total_duration_secs: f64,
    /// Error rate (0.0–1.0).
    pub error_rate: f64,
    /// True once the harness runner finished executing the batch (never implies task success).
    #[serde(default)]
    pub runner_process_finished: bool,
    /// Explicit runner lifecycle tag (`"runner_process_finished"`), disambiguated from task pass/fail (`P1.4`).
    #[serde(default)]
    pub harness_status: String,
    /// Tasks that hit a request/step/task timeout (`task_timed_out`).
    #[serde(default)]
    pub tasks_timed_out: usize,
    /// Tasks that produced partial progress/score without passing (`task_partial`).
    #[serde(default)]
    pub tasks_partial: usize,
    /// Per-task reconciled [`crate::errors::TaskExecutionStatus`] keyed by `task_id`.
    #[serde(default)]
    pub task_statuses: std::collections::BTreeMap<String, crate::errors::TaskExecutionStatus>,
    /// Per-task results.
    pub results: Vec<StreamResult>,
}

/// Reconcile a single [`StreamResult`] into an unambiguous [`crate::errors::TaskExecutionStatus`].
pub fn classify_stream_task_status(result: &StreamResult) -> crate::errors::TaskExecutionStatus {
    use crate::errors::TaskExecutionStatus;
    if result
        .error
        .as_deref()
        .is_some_and(crate::errors::is_timeout_error_text)
    {
        TaskExecutionStatus::TaskTimedOut
    } else if result.success {
        TaskExecutionStatus::TaskSucceeded
    } else if result.eval.as_ref().is_some_and(|e| e.score > 0.0) {
        TaskExecutionStatus::TaskPartial
    } else {
        TaskExecutionStatus::TaskFailed
    }
}

impl HarnessReport {
    /// Build a report from collected stream results.
    pub fn from_results(
        config: &HarnessConfig,
        mut results: Vec<StreamResult>,
        total_duration_secs: f64,
    ) -> Self {
        let tasks_total = results.len();
        let tasks_passed = results.iter().filter(|r| r.success).count();
        let tasks_failed = tasks_total - tasks_passed;

        let total_prompt_tokens: u64 = results.iter().map(|r| r.prompt_tokens).sum();
        let total_completion_tokens: u64 = results.iter().map(|r| r.completion_tokens).sum();

        let tokens_per_sec = if total_duration_secs > 0.0 {
            total_completion_tokens as f64 / total_duration_secs
        } else {
            0.0
        };

        let total_queue_wait_ms: u64 = results
            .iter()
            .filter(|r| r.transport_succeeded)
            .map(|r| r.queue_wait_ms)
            .sum();
        let total_wall_task_ms: u64 = results
            .iter()
            .filter(|r| r.transport_succeeded)
            .map(|r| r.latency_ms)
            .sum();
        let total_infer_task_ms: u64 = results
            .iter()
            .filter(|r| r.transport_succeeded)
            .map(|r| r.inference_latency_ms())
            .sum();

        let inference_tokens_per_sec = if total_queue_wait_ms == 0 {
            tokens_per_sec
        } else if total_duration_secs > 0.0 && total_wall_task_ms > 0 && total_infer_task_ms > 0 {
            let infer_ratio = total_infer_task_ms as f64 / total_wall_task_ms as f64;
            let effective_infer_secs = (total_duration_secs * infer_ratio).max(0.001);
            total_completion_tokens as f64 / effective_infer_secs
        } else {
            tokens_per_sec
        };

        // Latency stats — over TRANSPORT-successful requests only (the request
        // completed and returned a well-formed response). This is independent
        // of evaluation: a timely but wrong answer is still a valid latency
        // sample, whereas a connection error / HTTP error / parse failure is
        // not. Filtering on eval-success instead would report 0 latency when
        // every answer happens to be wrong.
        let mut latencies: Vec<u64> = results
            .iter()
            .filter(|r| r.transport_succeeded)
            .map(|r| r.latency_ms)
            .collect();
        latencies.sort_unstable();

        let mut infer_latencies: Vec<u64> = results
            .iter()
            .filter(|r| r.transport_succeeded)
            .map(|r| r.inference_latency_ms())
            .collect();
        infer_latencies.sort_unstable();

        let latency_p50_ms = percentile(&latencies, 50);
        let latency_p95_ms = percentile(&latencies, 95);
        let latency_p99_ms = percentile(&latencies, 99);
        let inference_p50_ms = percentile(&infer_latencies, 50);
        let latency_avg_ms = if latencies.is_empty() {
            0.0
        } else {
            latencies.iter().sum::<u64>() as f64 / latencies.len() as f64
        };
        let latency_min_ms = latencies.first().copied().unwrap_or(0);
        let latency_max_ms = latencies.last().copied().unwrap_or(0);

        // Average score across tasks with eval results
        let scored: Vec<f64> = results
            .iter()
            .filter_map(|r| r.eval.as_ref().map(|e| e.score))
            .collect();
        let avg_score = if scored.is_empty() {
            0.0
        } else {
            scored.iter().sum::<f64>() / scored.len() as f64
        };

        let error_rate = if tasks_total > 0 {
            tasks_failed as f64 / tasks_total as f64
        } else {
            0.0
        };

        // Sort results by task_id for deterministic output
        results.sort_by(|a, b| a.task_id.cmp(&b.task_id));

        let mut task_statuses = std::collections::BTreeMap::new();
        let mut tasks_timed_out = 0usize;
        let mut tasks_partial = 0usize;
        for r in &results {
            let st = classify_stream_task_status(r);
            match st {
                crate::errors::TaskExecutionStatus::TaskTimedOut => tasks_timed_out += 1,
                crate::errors::TaskExecutionStatus::TaskPartial => tasks_partial += 1,
                _ => {}
            }
            task_statuses.insert(r.task_id.clone(), st);
        }

        let timestamp = chrono::Utc::now().to_rfc3339();

        Self {
            timestamp,
            model: config.model.clone(),
            endpoint: config.endpoint.clone(),
            max_concurrent: config.max_concurrent,
            tasks_total,
            tasks_passed,
            tasks_failed,
            total_prompt_tokens,
            total_completion_tokens,
            tokens_per_sec,
            inference_tokens_per_sec,
            total_queue_wait_ms,
            inference_p50_ms,
            latency_p50_ms,
            latency_p95_ms,
            latency_p99_ms,
            latency_avg_ms,
            latency_min_ms,
            latency_max_ms,
            avg_score,
            total_duration_secs,
            error_rate,
            runner_process_finished: true,
            harness_status: "runner_process_finished".to_string(),
            tasks_timed_out,
            tasks_partial,
            task_statuses,
            results,
        }
    }

    /// Serialize to JSON string.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Render as a Markdown summary.
    pub fn to_markdown(&self) -> String {
        let mut md = String::new();

        md.push_str(&format!("# Benchmark Report — {}\n", self.model));
        md.push_str(&format!(
            "**Date**: {} | **Endpoint**: {} | **Concurrency**: {}\n\n",
            self.timestamp, self.endpoint, self.max_concurrent,
        ));

        md.push_str("## Summary\n\n");
        md.push_str("| Metric | Value |\n|--------|-------|\n");
        md.push_str(&format!(
            "| Tasks | {}/{} passed ({:.0}% error rate) |\n",
            self.tasks_passed,
            self.tasks_total,
            self.error_rate * 100.0,
        ));
        md.push_str(&format!("| Avg Score | {:.1}% |\n", self.avg_score * 100.0,));
        if self.total_queue_wait_ms > 0 {
            md.push_str(&format!(
                "| Throughput | {:.0} tok/s wall ({:.0} tok/s active inference) |\n",
                self.tokens_per_sec, self.inference_tokens_per_sec,
            ));
        } else {
            md.push_str(&format!(
                "| Throughput | {:.0} tok/s |\n",
                self.tokens_per_sec,
            ));
        }
        md.push_str(&format!(
            "| Tokens | {} prompt + {} completion |\n",
            format_tokens(self.total_prompt_tokens),
            format_tokens(self.total_completion_tokens),
        ));
        md.push_str(&format!(
            "| Duration | {:.1}s |\n",
            self.total_duration_secs,
        ));

        md.push_str("\n## Latency\n\n");
        md.push_str("| Percentile | ms |\n|-----------|----|\n");
        if self.total_queue_wait_ms > 0 {
            md.push_str(&format!(
                "| p50 (active inference) | {} |\n",
                self.inference_p50_ms
            ));
        }
        md.push_str(&format!("| p50 | {} |\n", self.latency_p50_ms));
        md.push_str(&format!("| p95 | {} |\n", self.latency_p95_ms));
        md.push_str(&format!("| p99 | {} |\n", self.latency_p99_ms));
        md.push_str(&format!("| avg | {:.0} |\n", self.latency_avg_ms));
        md.push_str(&format!(
            "| min/max | {}/{} |\n",
            self.latency_min_ms, self.latency_max_ms,
        ));

        md.push_str("\n## Per-Task Results\n\n");
        md.push_str("| Task | Status | Score | Latency | Tokens |\n");
        md.push_str("|------|--------|-------|---------|--------|\n");
        for r in &self.results {
            let status = if r.success { "PASS" } else { "FAIL" };
            let score = r
                .eval
                .as_ref()
                .map(|e| format!("{:.0}%", e.score * 100.0))
                .unwrap_or_else(|| "N/A".into());
            let lat_cell = if r.queue_wait_ms > 0 {
                format!(
                    "{}ms ({}ms infer + {}ms queue)",
                    r.latency_ms,
                    r.inference_latency_ms(),
                    r.queue_wait_ms
                )
            } else {
                format!("{}ms", r.latency_ms)
            };
            md.push_str(&format!(
                "| {} | {} | {} | {} | {}+{} |\n",
                r.task_id, status, score, lat_cell, r.prompt_tokens, r.completion_tokens,
            ));
        }

        md
    }

    /// Write report files to the output directory.
    pub fn write_to_dir(&self, dir: &std::path::Path) -> anyhow::Result<()> {
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        std::fs::create_dir_all(dir)?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        let canonical_dir = std::fs::canonicalize(dir)?;

        let json_path = dir.join("bench_report.json");
        let md_path = dir.join("bench_report.md");

        let json = self.to_json()?;
        crate::session::checkpoint::write_bytes_atomically(&json_path, json.as_bytes(), 0o644)?;
        let md = self.to_markdown();
        crate::session::checkpoint::write_bytes_atomically(&md_path, md.as_bytes(), 0o644)?;

        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        let post_canonical_dir = std::fs::canonicalize(dir)?;
        if post_canonical_dir != canonical_dir {
            anyhow::bail!(
                "output directory {} canonical path shifted during write",
                dir.display()
            );
        }
        for report_path in [&json_path, &md_path] {
            let meta = std::fs::symlink_metadata(report_path)?;
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                anyhow::bail!(
                    "report output {} is not a regular file",
                    report_path.display()
                );
            }
            let canonical_report = std::fs::canonicalize(report_path)?;
            if canonical_report.parent() != Some(post_canonical_dir.as_path()) {
                anyhow::bail!(
                    "report output {} escaped canonical output directory {}",
                    report_path.display(),
                    post_canonical_dir.display()
                );
            }
        }
        Ok(())
    }
}

/// Calculate the nth percentile from a sorted slice.
fn percentile(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (pct as f64 / 100.0 * (sorted.len() - 1) as f64).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Format a token count with thousand separators.
fn format_tokens(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(ch);
    }
    result.chars().rev().collect()
}

#[cfg(test)]
#[path = "../../tests/unit/bench_harness/report/report_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn write_to_dir_rejects_symlink_dirs_ancestors_and_output_files() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let existing_sub = outside_dir.join("existing_sub");
        std::fs::create_dir(&existing_sub).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.txt");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let report = HarnessReport::from_results(&HarnessConfig::default(), Vec::new(), 1.0);

        let sym_out = tmp.path().join("sym_out");
        symlink(&outside_dir, &sym_out).unwrap();

        // Direct symlinked output directory -> rejected.
        assert!(report.write_to_dir(&sym_out).is_err());
        assert!(!outside_dir.join("bench_report.json").exists());

        // Missing child under symlinked ancestor -> rejected before create_dir_all.
        let nested_under_sym = sym_out.join("nested").join("reports");
        assert!(report.write_to_dir(&nested_under_sym).is_err());
        assert!(!outside_dir.join("nested").exists());

        // Existing real subdirectory reached via symlinked ancestor -> rejected.
        let existing_via_sym = sym_out.join("existing_sub");
        assert!(report.write_to_dir(&existing_via_sym).is_err());
        assert!(!existing_sub.join("bench_report.json").exists());

        // Planted file symlink inside real directory -> rejected.
        let real_with_sym_file = tmp.path().join("real_with_sym_file");
        std::fs::create_dir(&real_with_sym_file).unwrap();
        symlink(&outside_file, real_with_sym_file.join("bench_report.json")).unwrap();
        assert!(report.write_to_dir(&real_with_sym_file).is_err());
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");

        // Real directory -> succeeds.
        let real_out = tmp.path().join("real_out").join("run1");
        report.write_to_dir(&real_out).unwrap();
        assert!(real_out.join("bench_report.json").is_file());
        assert!(real_out.join("bench_report.md").is_file());
    }

    #[test]
    fn p1_4_harness_report_disambiguates_runner_finished_from_task_timeout_partial_and_failed() {
        use crate::bench_harness::task::{EvalResult, StreamResult};
        use crate::errors::TaskExecutionStatus;

        let results = vec![
            StreamResult {
                task_id: "t_pass".into(),
                stream_id: 0,
                transport_succeeded: true,
                success: true,
                response: "ok".into(),
                prompt_tokens: 10,
                completion_tokens: 5,
                latency_ms: 50,
                queue_wait_ms: 0,
                eval: Some(EvalResult {
                    passed: true,
                    score: 1.0,
                    details: Vec::new(),
                }),
                error: None,
            },
            StreamResult {
                task_id: "t_timeout".into(),
                stream_id: 1,
                transport_succeeded: false,
                success: false,
                response: String::new(),
                prompt_tokens: 0,
                completion_tokens: 0,
                latency_ms: 60_000,
                queue_wait_ms: 0,
                eval: None,
                error: Some("API Request timed out after 60s".into()),
            },
            StreamResult {
                task_id: "t_partial".into(),
                stream_id: 2,
                transport_succeeded: true,
                success: false,
                response: "half".into(),
                prompt_tokens: 10,
                completion_tokens: 5,
                latency_ms: 80,
                queue_wait_ms: 0,
                eval: Some(EvalResult {
                    passed: false,
                    score: 0.5,
                    details: Vec::new(),
                }),
                error: None,
            },
            StreamResult {
                task_id: "t_fail".into(),
                stream_id: 3,
                transport_succeeded: true,
                success: false,
                response: "wrong".into(),
                prompt_tokens: 10,
                completion_tokens: 5,
                latency_ms: 40,
                queue_wait_ms: 0,
                eval: Some(EvalResult {
                    passed: false,
                    score: 0.0,
                    details: Vec::new(),
                }),
                error: None,
            },
        ];

        let report = HarnessReport::from_results(&HarnessConfig::default(), results, 1.5);
        assert!(report.runner_process_finished);
        assert_eq!(report.harness_status, "runner_process_finished");
        assert_eq!(report.tasks_timed_out, 1);
        assert_eq!(report.tasks_partial, 1);
        assert_eq!(
            report.task_statuses.get("t_pass"),
            Some(&TaskExecutionStatus::TaskSucceeded)
        );
        assert_eq!(
            report.task_statuses.get("t_timeout"),
            Some(&TaskExecutionStatus::TaskTimedOut)
        );
        assert_eq!(
            report.task_statuses.get("t_partial"),
            Some(&TaskExecutionStatus::TaskPartial)
        );
        assert_eq!(
            report.task_statuses.get("t_fail"),
            Some(&TaskExecutionStatus::TaskFailed)
        );
    }
}
