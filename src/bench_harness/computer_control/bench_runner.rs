//! Browser benchmark runner — orchestrates web tasks with LLM-driven evaluation
//! and feeds interaction traces into the consolidation pipeline.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::browser_executor::BrowserTaskExecutor;
use super::recorder::{InteractionTrace, TaskOutcome};
use super::tasks::{self, WebTask};

use crate::api::types::Message;
use crate::bench_harness::config::HarnessConfig;
use crate::bench_harness::report::HarnessReport;
use crate::bench_harness::runner::HarnessRunner;
use crate::bench_harness::task::{BenchTask, KeywordEvaluator};

/// Configuration for the browser benchmark.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserBenchConfig {
    /// LLM harness configuration.
    pub harness: HarnessConfig,
    /// Maximum concurrent browser sessions.
    pub max_browser_concurrent: usize,
    /// Directory for screenshots and traces.
    pub output_dir: PathBuf,
    /// Whether to run LLM analysis on captured pages.
    pub llm_analysis: bool,
    /// Whether to store traces for consolidation.
    pub store_traces: bool,
}

impl Default for BrowserBenchConfig {
    fn default() -> Self {
        Self {
            harness: HarnessConfig {
                endpoint: "http://localhost:8000/v1".into(),
                model: "qwen3.5-27b".into(),
                max_concurrent: 16,
                max_tokens: 1024,
                temperature: 0.3,
                timeout_secs: 120,
                output_dir: "bench_results/browser".into(),
                extra_body: serde_json::json!({
                    "chat_template_kwargs": {"enable_thinking": false}
                }),
                ..Default::default()
            },
            max_browser_concurrent: 4, // Browser sessions are heavier than LLM calls
            output_dir: "bench_results/browser".into(),
            llm_analysis: true,
            store_traces: true,
        }
    }
}

/// Results from a browser benchmark run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserBenchReport {
    /// Timestamp of the run.
    pub timestamp: String,
    /// Total web tasks executed.
    pub tasks_total: usize,
    /// Tasks that passed.
    pub tasks_passed: usize,
    /// Interaction traces from execution.
    pub traces: Vec<InteractionTrace>,
    /// LLM analysis report (if llm_analysis was enabled).
    pub llm_report: Option<HarnessReport>,
    /// Total duration in seconds.
    pub total_duration_secs: f64,
}

impl BrowserBenchReport {
    /// True once the browser benchmark runner finished its batch (`P1.4`).
    pub fn runner_process_finished(&self) -> bool {
        true
    }

    /// Per-task reconciled [`crate::errors::TaskExecutionStatus`] disambiguating
    /// timeouts from passes and failures (`P1.4`).
    pub fn task_statuses(
        &self,
    ) -> std::collections::BTreeMap<String, crate::errors::TaskExecutionStatus> {
        use crate::errors::TaskExecutionStatus;
        self.traces
            .iter()
            .map(|trace| {
                let st = match &trace.final_outcome {
                    TaskOutcome::Passed => TaskExecutionStatus::TaskSucceeded,
                    TaskOutcome::Timeout => TaskExecutionStatus::TaskTimedOut,
                    TaskOutcome::Failed { .. } | TaskOutcome::Error { .. } => {
                        TaskExecutionStatus::TaskFailed
                    }
                };
                (trace.task_id.clone(), st)
            })
            .collect()
    }

    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    pub fn to_markdown(&self) -> String {
        let mut md = String::new();
        md.push_str("# Browser Benchmark Report\n\n");
        md.push_str(&format!(
            "**Date**: {} | **Duration**: {:.1}s\n\n",
            self.timestamp, self.total_duration_secs
        ));

        md.push_str("## Web Task Results\n\n");
        md.push_str("| Task | Status | Actions | Duration |\n");
        md.push_str("|------|--------|---------|----------|\n");
        for trace in &self.traces {
            let status = match &trace.final_outcome {
                TaskOutcome::Passed => "PASS",
                TaskOutcome::Failed { .. } => "FAIL",
                TaskOutcome::Timeout => "TIMEOUT",
                TaskOutcome::Error { .. } => "ERROR",
            };
            md.push_str(&format!(
                "| {} | {} | {} | {:.1}s |\n",
                trace.task_id,
                status,
                trace.actions.len(),
                trace.total_duration_ms as f64 / 1000.0,
            ));
        }

        if let Some(llm) = &self.llm_report {
            md.push_str("\n## LLM Analysis\n\n");
            md.push_str("| Metric | Value |\n|--------|-------|\n");
            md.push_str(&format!("| Tasks analyzed | {} |\n", llm.tasks_total));
            md.push_str(&format!("| Avg score | {:.0}% |\n", llm.avg_score * 100.0));
            md.push_str(&format!(
                "| Throughput | {:.0} tok/s |\n",
                llm.tokens_per_sec
            ));
        }

        md
    }

    pub fn write_to_dir(&self, dir: &std::path::Path) -> Result<()> {
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        std::fs::create_dir_all(dir)?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
        crate::session::checkpoint::write_bytes_atomically(
            &dir.join("browser_bench_report.json"),
            self.to_json()?.as_bytes(),
            0o644,
        )?;
        crate::session::checkpoint::write_bytes_atomically(
            &dir.join("browser_bench_report.md"),
            self.to_markdown().as_bytes(),
            0o644,
        )?;

        // Write individual traces
        let traces_dir = dir.join("traces");
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&traces_dir)?;
        std::fs::create_dir_all(&traces_dir)?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&traces_dir)?;
        for trace in &self.traces {
            let path = traces_dir.join(format!("{}.json", trace.task_id));
            let json = serde_json::to_string_pretty(trace)?;
            crate::session::checkpoint::write_bytes_atomically(&path, json.as_bytes(), 0o644)?;
        }

        Ok(())
    }
}

/// Runs browser benchmarks: executes web tasks, optionally analyzes with LLM.
pub struct BrowserBenchRunner {
    config: BrowserBenchConfig,
    executor: BrowserTaskExecutor,
}

impl BrowserBenchRunner {
    pub fn new(config: BrowserBenchConfig) -> Result<Self> {
        Self::new_with_offline(config, false)
    }

    pub fn new_for_config(
        config: BrowserBenchConfig,
        app_config: &crate::config::Config,
    ) -> Result<Self> {
        Self::new_with_offline(
            config,
            crate::boot::offline_fallback::is_offline_forced(app_config),
        )
    }

    pub fn new_with_offline(config: BrowserBenchConfig, config_offline: bool) -> Result<Self> {
        if config.llm_analysis {
            crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
                &config.harness.endpoint,
                config_offline,
            )?;
        }
        let screenshots = config.output_dir.join("screenshots");
        let executor = BrowserTaskExecutor::new(screenshots)?;
        Ok(Self { config, executor })
    }

    /// Run all predefined web task scenarios.
    pub async fn run_all(&self) -> Result<BrowserBenchReport> {
        let scenarios = tasks::all_scenarios();
        self.run_tasks(&scenarios).await
    }

    /// Run specific web tasks.
    pub async fn run_tasks(&self, tasks: &[WebTask]) -> Result<BrowserBenchReport> {
        if crate::boot::offline_fallback::is_process_offline_mode() {
            if self.config.llm_analysis {
                crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(
                    &self.config.harness.endpoint,
                )?;
            }
            for web_task in tasks {
                for action in &web_task.actions {
                    if let super::tasks::WebAction::Navigate { url } = action {
                        crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(
                            url,
                        )?;
                    }
                }
            }
        }
        let start = Instant::now();

        info!(
            "Starting browser benchmark: {} tasks, {} browser concurrent, {} LLM concurrent",
            tasks.len(),
            self.config.max_browser_concurrent,
            self.config.harness.max_concurrent,
        );

        // Phase 1: Execute web tasks and capture traces
        eprintln!("\n--- Phase 1: Executing web tasks ---");
        let traces = self
            .executor
            .execute_all(tasks, self.config.max_browser_concurrent)
            .await;

        let tasks_passed = traces
            .iter()
            .filter(|t| matches!(t.final_outcome, TaskOutcome::Passed))
            .count();

        for trace in &traces {
            let status = match &trace.final_outcome {
                TaskOutcome::Passed => "PASS",
                TaskOutcome::Failed { reasons } => &format!("FAIL: {}", reasons.join("; ")),
                TaskOutcome::Timeout => "TIMEOUT",
                TaskOutcome::Error { message } => message,
            };
            eprintln!(
                "  {} — {} | {} actions | {:.1}s",
                trace.task_id,
                status,
                trace.actions.len(),
                trace.total_duration_ms as f64 / 1000.0,
            );
        }

        eprintln!("\nWeb tasks: {}/{} passed", tasks_passed, traces.len(),);

        // Phase 2: LLM analysis of captured page content
        let llm_report = if self.config.llm_analysis {
            eprintln!("\n--- Phase 2: LLM analysis of captured content ---");
            match self.run_llm_analysis(&traces).await {
                Ok(report) => {
                    eprintln!(
                        "LLM analysis: {}/{} passed | {:.0} tok/s | avg score {:.0}%",
                        report.tasks_passed,
                        report.tasks_total,
                        report.tokens_per_sec,
                        report.avg_score * 100.0,
                    );
                    Some(report)
                }
                Err(e) => {
                    warn!("LLM analysis failed: {e}");
                    None
                }
            }
        } else {
            None
        };

        // Phase 3: Store traces for consolidation
        if self.config.store_traces {
            let traces_dir = self.config.output_dir.join("traces");
            crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&traces_dir)?;
            std::fs::create_dir_all(&traces_dir)?;
            crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&traces_dir)?;
            for trace in &traces {
                let path = traces_dir.join(format!("{}.json", trace.task_id));
                let json = serde_json::to_string_pretty(trace)?;
                crate::session::checkpoint::write_bytes_atomically(&path, json.as_bytes(), 0o644)?;
            }
            eprintln!("\nTraces saved to {}", traces_dir.display(),);
        }

        let report = BrowserBenchReport {
            timestamp: chrono::Utc::now().to_rfc3339(),
            tasks_total: traces.len(),
            tasks_passed,
            traces,
            llm_report,
            total_duration_secs: start.elapsed().as_secs_f64(),
        };

        info!(
            "Browser benchmark complete: {}/{} passed in {:.1}s",
            report.tasks_passed, report.tasks_total, report.total_duration_secs,
        );

        Ok(report)
    }

    /// Run LLM analysis on the captured page content from traces.
    ///
    /// Creates analysis tasks from the captured HTML content and sends them
    /// through the 16-concurrent-stream harness.
    async fn run_llm_analysis(&self, traces: &[InteractionTrace]) -> Result<HarnessReport> {
        let runner = HarnessRunner::new(self.config.harness.clone())?;

        // Build analysis tasks from traces
        let mut bench_tasks = Vec::new();
        for trace in traces {
            // Gather extracted content from successful actions
            let mut page_summaries = Vec::new();
            for action in &trace.actions {
                if let super::recorder::ActionOutcome::Success { output } = &action.outcome {
                    if output.len() > 20 {
                        page_summaries.push(output.clone());
                    }
                }
            }

            // Read any saved TEXT content from screenshots. Real screenshots are
            // now PNG images (browser backend); they are not text and must not be
            // fed to the text-based analyzer.
            for ss in &trace.screenshots {
                if is_image_path(&ss.path) {
                    continue;
                }
                if ss.path.exists() {
                    if let Ok(content) = crate::tools::file::read_to_string_capped(
                        &ss.path,
                        crate::tools::file::MAX_SOURCE_READ_SIZE,
                    ) {
                        // Strip HTML tags and truncate to keep prompts small
                        let text = strip_html_tags(&content);
                        let truncated = if text.chars().count() > 3000 {
                            format!("{}...[truncated]", truncate_chars(&text, 3000))
                        } else {
                            text
                        };
                        page_summaries.push(truncated);
                    }
                }
            }

            if page_summaries.is_empty() {
                continue;
            }

            let content_summary = page_summaries.join("\n---\n");
            let prompt = format!(
                "Analyze this web page content captured during a browser benchmark task.\n\
                 Task: {} ({})\n\n\
                 Captured content:\n{}\n\n\
                 Provide a JSON response with:\n\
                 - \"summary\": What the page contains (1-2 sentences)\n\
                 - \"data_extracted\": Key data points found (array of strings)\n\
                 - \"navigation_quality\": Score 0-100 for how well the task navigated\n\
                 - \"content_relevance\": Score 0-100 for relevance to the task description\n\
                 \nRespond with only valid JSON.",
                trace.task_name,
                trace.task_id,
                truncate_chars(&content_summary, 6000),
            );

            bench_tasks.push(BenchTask {
                id: format!("llm-{}", trace.task_id),
                description: format!("Analyze {} content", trace.task_name),
                messages: vec![
                    Message::system("You are a web content analyst. Output only valid JSON."),
                    Message::user(prompt),
                ],
                evaluator: Box::new(KeywordEvaluator::new(vec![
                    "summary".into(),
                    "data_extracted".into(),
                ])),
            });
        }

        if bench_tasks.is_empty() {
            // Return empty report
            return Ok(HarnessReport::from_results(
                &self.config.harness,
                vec![],
                0.0,
            ));
        }

        runner.run(bench_tasks).await
    }
}

/// Truncate `s` to at most `max` CHARACTERS, returning a slice that ends on a
/// char boundary. A byte-index slice like `&s[..3000]` panics when the boundary
/// falls inside a multibyte UTF-8 character.
fn truncate_chars(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Strip HTML tags from content, keeping only text.
fn strip_html_tags(html: &str) -> String {
    let mut result = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut in_script = false;
    let mut in_style = false;
    let mut last_was_space = false;

    let lower = html.to_lowercase();
    let chars: Vec<char> = html.chars().collect();
    let lower_chars: Vec<char> = lower.chars().collect();

    let mut i = 0;
    while i < chars.len() {
        if !in_tag && chars[i] == '<' {
            in_tag = true;
            // Check for script/style tags
            let remaining: String = lower_chars[i..].iter().take(10).collect();
            if remaining.starts_with("<script") {
                in_script = true;
            } else if remaining.starts_with("<style") {
                in_style = true;
            } else if remaining.starts_with("</script") {
                in_script = false;
            } else if remaining.starts_with("</style") {
                in_style = false;
            }
        } else if in_tag && chars[i] == '>' {
            in_tag = false;
        } else if !in_tag && !in_script && !in_style {
            let ch = chars[i];
            if ch.is_whitespace() {
                if !last_was_space {
                    result.push(' ');
                    last_was_space = true;
                }
            } else {
                result.push(ch);
                last_was_space = false;
            }
        }
        i += 1;
    }

    result.trim().to_string()
}

/// Whether a path looks like a binary image (screenshot) that must not be read
/// as text for the text-based LLM analysis.
fn is_image_path(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/computer_control/bench_runner/bench_runner_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[tokio::test]
    async fn browser_bench_rejects_symlink_ancestors_and_planted_files() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.txt");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let sym_out = tmp.path().join("sym_out");
        symlink(&outside_dir, &sym_out).unwrap();

        let report = BrowserBenchReport {
            timestamp: "2026-12-12T00:00:00Z".into(),
            tasks_total: 0,
            tasks_passed: 0,
            traces: Vec::new(),
            llm_report: None,
            total_duration_secs: 0.1,
        };

        assert!(report.write_to_dir(&sym_out).is_err());
        assert!(report.write_to_dir(&sym_out.join("nested")).is_err());
        assert!(!outside_dir.join("nested").exists());

        // BrowserBenchRunner::new and run_tasks reject symlinked output_dir ancestors.
        let bad_cfg = BrowserBenchConfig {
            output_dir: sym_out.join("browser_run"),
            llm_analysis: false,
            store_traces: true,
            ..Default::default()
        };
        assert!(BrowserBenchRunner::new(bad_cfg).is_err());
        assert!(!outside_dir.join("browser_run").exists());

        // Planted report symlink inside real directory -> rejected.
        let real_dir = tmp.path().join("real_dir");
        std::fs::create_dir(&real_dir).unwrap();
        symlink(&outside_file, real_dir.join("browser_bench_report.json")).unwrap();
        assert!(report.write_to_dir(&real_dir).is_err());
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");

        // Clean real directory -> succeeds, including run_tasks trace write.
        let clean_dir = tmp.path().join("clean_dir");
        let runner = BrowserBenchRunner::new(BrowserBenchConfig {
            output_dir: clean_dir.clone(),
            llm_analysis: false,
            store_traces: true,
            ..Default::default()
        })
        .unwrap();
        let out_report = runner.run_tasks(&[]).await.unwrap();
        out_report.write_to_dir(&clean_dir).unwrap();
        assert!(clean_dir.join("browser_bench_report.json").is_file());
        assert!(clean_dir.join("traces").is_dir());
    }

    #[tokio::test]
    async fn a_p2_21_browser_bench_refuses_remote_urls_and_endpoints_in_offline_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let remote_llm_cfg = BrowserBenchConfig {
            harness: HarnessConfig::new("https://api.example.com/v1", "test-model"),
            output_dir: tmp.path().join("remote_llm"),
            llm_analysis: true,
            store_traces: false,
            ..Default::default()
        };
        let llm_err = match BrowserBenchRunner::new(remote_llm_cfg) {
            Ok(_) => panic!("remote LLM endpoint must fail in offline mode"),
            Err(e) => e,
        };
        assert!(llm_err.to_string().contains("offline_egress_blocked"));

        let local_runner = BrowserBenchRunner::new(BrowserBenchConfig {
            output_dir: tmp.path().join("local_llm"),
            llm_analysis: false,
            store_traces: false,
            ..Default::default()
        })
        .expect("loopback browser runner ok");
        let nav_err = local_runner
            .run_all()
            .await
            .expect_err("predefined internet web scenarios must fail closed in offline mode");
        assert!(nav_err.to_string().contains("offline_egress_blocked"));
    }
}
