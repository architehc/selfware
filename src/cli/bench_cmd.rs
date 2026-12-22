use anyhow::Result;
use colored::Colorize;
#[cfg(any(feature = "bench-harness", test))]
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::ui::components::{render_header, WorkshopContext};
use crate::ui::style::SelfwareStyle;

use super::args::{BenchCommand, SWEBenchCommands, SwebenchProArgs};

pub(crate) struct LongTestCommandArgs {
    pub hours: u64,
    pub timeout: u64,
    pub max_iters: usize,
    pub concurrent: usize,
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub templates: Option<String>,
    pub output: String,
}

pub(crate) fn handle_swebench_command(command: SWEBenchCommands) -> Result<()> {
    match command {
        SWEBenchCommands::Diagnose { output_dir } => {
            run_swebench_diagnose(&output_dir)?;
        }
    }
    Ok(())
}

#[cfg(any(feature = "bench-harness", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BenchSuiteStatus {
    Passed,
    PartialPass,
    Failed,
}

/// Classify a benchmark suite's outcome (AGENTS.md Rule 3: Honest status over optimistic success).
///
/// Mirrors `classifyBenchSuite` in `formal/HarnessAndTwinBounds.lean`:
/// - `Failed`: zero tasks ran or zero tasks passed (e.g. endpoint unreachable).
/// - `Passed`: all tasks passed (`tasks_passed >= tasks_total` with `tasks_total > 0`).
/// - `PartialPass`: some tasks passed and some failed (`0 < tasks_passed < tasks_total`).
#[cfg(any(feature = "bench-harness", test))]
pub(crate) fn classify_bench_suite(tasks_passed: usize, tasks_total: usize) -> BenchSuiteStatus {
    if tasks_total == 0 || tasks_passed == 0 {
        BenchSuiteStatus::Failed
    } else if tasks_passed >= tasks_total {
        BenchSuiteStatus::Passed
    } else {
        BenchSuiteStatus::PartialPass
    }
}

/// Record a benchmark suite's status onto `failed_suites` and return its display glyph.
///
/// Both `Failed` and `PartialPass` count as failed suites (`AGENTS.md` Rule 3:
/// missed tasks must never produce a green overall `"Benchmark complete"` exit 0).
#[cfg(any(feature = "bench-harness", test))]
pub(crate) fn record_bench_suite_status<'a>(
    failed_suites: &mut Vec<&'a str>,
    suite_name: &'a str,
    status: BenchSuiteStatus,
) -> colored::ColoredString {
    match status {
        BenchSuiteStatus::Passed => "✓".green(),
        BenchSuiteStatus::PartialPass => {
            failed_suites.push(suite_name);
            "◐".yellow()
        }
        BenchSuiteStatus::Failed => {
            failed_suites.push(suite_name);
            "✗".red()
        }
    }
}

/// Determine whether a `selfware bench` run succeeded overall.
///
/// Mirrors `benchRunSucceeded` in `formal/HarnessAndTwinBounds.lean`:
/// - When no benchmark suites were selected (`suites_ran == 0`, health-check-only),
///   succeeds iff `endpoint_online == true`.
/// - When one or more suites ran (`suites_ran > 0`), succeeds iff `suites_failed == 0`.
pub(crate) fn bench_run_succeeded(
    endpoint_online: bool,
    suites_ran: usize,
    suites_failed: usize,
) -> bool {
    if suites_ran == 0 {
        endpoint_online
    } else {
        suites_failed == 0
    }
}

/// Parsed suite selection for `selfware bench --suite <LIST>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BenchSuiteSelection {
    pub(crate) run_throughput: bool,
    pub(crate) run_multilang: bool,
}

/// Parse `--suite` as an exact comma-separated token list (case-insensitive, trimmed).
///
/// Valid legacy `selfware bench --suite` tokens are `throughput`, `e2e`, `multilang`, and `all`.
/// Substring matches (such as `small` matching `all`) and unsupported suite names (such as
/// `swebench`, which lives under `selfware bench swebench-pro` / `selfware swebench`) are
/// rejected fail-closed with [`crate::config::BudgetValidationError`] (`EXIT_CONFIG_ERROR`).
pub(crate) fn parse_bench_suites(raw: &str) -> Result<BenchSuiteSelection> {
    let tokens: Vec<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return Err(anyhow::Error::new(
            crate::config::BudgetValidationError::new(
                "suite",
                "bench `--suite` must specify at least one suite (valid suites: `throughput`, `e2e`, `multilang`, `all`)",
            ),
        ));
    }

    let mut selection = BenchSuiteSelection {
        run_throughput: false,
        run_multilang: false,
    };
    for token in tokens {
        match token.to_ascii_lowercase().as_str() {
            "throughput" | "e2e" => selection.run_throughput = true,
            "multilang" => selection.run_multilang = true,
            "all" => {
                selection.run_throughput = true;
                selection.run_multilang = true;
            }
            "swebench" | "swebench-pro" | "swe-bench" | "swe_bench" | "swebench_pro" => {
                return Err(anyhow::Error::new(
                    crate::config::BudgetValidationError::new(
                        "suite",
                        format!(
                            "`--suite {token}` is not supported by `selfware bench --suite`; \
                             use `selfware bench swebench-pro` to run SWE-bench Pro or \
                             `selfware swebench diagnose <output_dir>` to diagnose traces \
                             (valid `--suite` values: `throughput`, `e2e`, `multilang`, `all`)"
                        ),
                    ),
                ));
            }
            _ => {
                return Err(anyhow::Error::new(
                    crate::config::BudgetValidationError::new(
                        "suite",
                        format!(
                            "unknown benchmark suite '{token}': valid `--suite` values are \
                             `throughput`, `e2e`, `multilang`, or `all` (comma-separated)"
                        ),
                    ),
                ));
            }
        }
    }

    Ok(selection)
}

/// Gate `"Benchmark complete"` for `selfware bench --suite ...`: requires at least one
/// benchmark suite to have actually executed (`suites_ran > 0`) and zero failed suites.
pub(crate) fn ensure_cli_bench_suites_completed(
    endpoint_online: bool,
    suites_ran: usize,
    failed_suites: &[&str],
    redacted_endpoint: &str,
) -> Result<()> {
    if suites_ran == 0 {
        anyhow::bail!("Benchmark failed: 0 benchmark suites executed");
    }
    if !bench_run_succeeded(endpoint_online, suites_ran, failed_suites.len()) {
        if failed_suites.is_empty() {
            anyhow::bail!("Benchmark failed: endpoint '{redacted_endpoint}' is unreachable");
        }
        anyhow::bail!("Benchmark failed in suite(s): {}", failed_suites.join(", "));
    }
    Ok(())
}

/// Require every executed project (`total_projects > 0 && green_count == total_projects`)
/// to finish `ProjectStatus::Green` before reporting long-test process success
/// (AGENTS.md Rule 3: Honest status over optimistic success).
#[cfg(any(feature = "bench-harness", test))]
pub(crate) fn ensure_long_test_succeeded(green_count: usize, total_projects: usize) -> Result<()> {
    if total_projects == 0 {
        anyhow::bail!("Long-running test failed: 0 projects executed");
    }
    if green_count != total_projects {
        anyhow::bail!(
            "Long-running test failed: {}/{} projects finished GREEN",
            green_count,
            total_projects
        );
    }
    Ok(())
}

#[cfg(any(feature = "bench-harness", test))]
pub(crate) fn prepare_long_test_dir(dir: &Path) -> Result<()> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir).map_err(|e| {
        anyhow::anyhow!(
            "Refusing invalid or symlinked long-test directory '{}': {}",
            dir.display(),
            e
        )
    })?;
    std::fs::create_dir_all(dir)
        .map_err(|e| anyhow::anyhow!("Failed to create directory '{}': {}", dir.display(), e))?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir).map_err(|e| {
        anyhow::anyhow!(
            "Refusing invalid or symlinked long-test directory '{}': {}",
            dir.display(),
            e
        )
    })?;
    Ok(())
}

#[cfg(any(feature = "bench-harness", test))]
pub(crate) fn persist_long_test_report(
    report: &crate::bench_harness::long_running::LongRunningReport,
    output_dir: &Path,
) -> Result<PathBuf> {
    report.write_to_dir(output_dir).map_err(|e| {
        anyhow::anyhow!(
            "Failed to save long-running test report to '{}': {}",
            output_dir.display(),
            e
        )
    })?;
    Ok(output_dir.join("report.md"))
}

/// Build the deterministic throughput benchmark task list with answer-grading
/// `KeywordEvaluator`s matching each prompt (AGENTS.md Rule 3: never mark
/// unchecked or wrong answers as passed).
#[cfg(any(feature = "bench-harness", test))]
pub(crate) fn build_throughput_bench_tasks(
    concurrent: usize,
) -> Vec<crate::bench_harness::BenchTask> {
    use crate::api::types::Message;
    use crate::bench_harness::{BenchTask, KeywordEvaluator};

    const PROMPTS_AND_KEYWORDS: [(&str, &str); 4] = [
        ("What is 2+2? Answer with just the number.", "4"),
        ("Name the capital of France in one word.", "paris"),
        ("Is Rust a compiled language? Yes or no.", "yes"),
        ("What color is the sky? One word.", "blue"),
    ];

    (0..concurrent)
        .map(|i| {
            let (prompt, keyword) = PROMPTS_AND_KEYWORDS[i % PROMPTS_AND_KEYWORDS.len()];
            BenchTask {
                id: format!("bench-{i}"),
                description: format!("Quick test {i}"),
                messages: vec![Message::system("Answer concisely."), Message::user(prompt)],
                evaluator: Box::new(KeywordEvaluator::new(vec![keyword.into()])),
            }
        })
        .collect()
}

pub(crate) async fn handle_bench_command(
    config: &Config,
    ctx: &WorkshopContext,
    quiet: bool,
    command: Option<BenchCommand>,
    endpoint: Option<String>,
    suite: String,
    concurrent: usize,
) -> Result<()> {
    if let Some(sub) = command {
        return dispatch_bench_subcommand(sub, config).await;
    }
    let selection = parse_bench_suites(&suite)?;
    if concurrent == 0 {
        return Err(anyhow::Error::new(
            crate::config::BudgetValidationError::new(
                "concurrent",
                "bench `--concurrent` must be greater than 0",
            ),
        ));
    }
    if !quiet && !crate::output::is_json_mode() {
        println!("{}", render_header(ctx));
    }

    println!("\n{} Selfware Benchmark Suite\n", "📊".emphasis());
    println!("   Suites: {}", suite.clone().emphasis());
    println!("   Concurrent: {}", concurrent);
    if let Some(ref ep) = endpoint {
        println!("   Endpoint: {}", crate::config::redact_endpoint(ep));
    }
    println!();

    // Run benchmarks
    let start_time = std::time::Instant::now();

    // 1. Endpoint health check (re-resolve credentials per origin when `--endpoint` overrides `config.endpoint`)
    println!("{} Checking endpoint health...", "⏳".dimmed());
    let mut effective_cfg = config.clone();
    if let Some(ref custom_ep) = endpoint {
        effective_cfg.endpoint = custom_ep.clone();
        effective_cfg.resolve_credentials_for_switched_endpoint();
    }
    let ep = effective_cfg.endpoint.as_str();

    let auto_cfg = crate::config::auto_config::AutoConfigurator::new(
        ep,
        effective_cfg.api_key.as_ref().map(|k| k.expose()),
    );
    let endpoint_online = match auto_cfg.fetch_models().await {
        Ok(models) => {
            println!(
                "{} Endpoint online: {} models available\n",
                "✓".green(),
                models.len()
            );
            for m in models.iter().take(3) {
                println!(
                    "   - {} ({} tokens)",
                    m.id.clone().emphasis(),
                    m.max_model_len
                );
            }
            if models.len() > 3 {
                println!("   ... and {} more", models.len() - 3);
            }
            println!();
            true
        }
        Err(e) => {
            println!("{} Failed to connect: {}\n", "✗".red(), e);
            false
        }
    };

    #[cfg(not(feature = "bench-harness"))]
    let mut unavailable_suites: Vec<&str> = Vec::new();
    let mut suites_ran = 0usize;
    #[allow(unused_mut)]
    let mut failed_suites: Vec<&str> = Vec::new();

    // 2. Throughput benchmark
    if selection.run_throughput {
        println!(
            "{} Running throughput benchmark ({concurrent} concurrent)...",
            "⏳".dimmed()
        );
        suites_ran += 1;

        let _ep = endpoint.as_deref().unwrap_or(&config.endpoint);
        let _model_name = config.model.clone();

        #[cfg(feature = "bench-harness")]
        {
            use crate::bench_harness::*;

            let bench_config = HarnessConfig {
                endpoint: _ep.to_string(),
                model: _model_name.clone(),
                max_concurrent: concurrent,
                max_tokens: 256,
                temperature: 0.7,
                timeout_secs: effective_cfg.agent.step_timeout_secs.max(300),
                output_dir: "bench_results/cli_bench".into(),
                extra_body: serde_json::json!({"chat_template_kwargs": {"enable_thinking": false}}),
                api_key: effective_cfg
                    .api_key
                    .as_ref()
                    .map(|k| k.expose().to_string()),
                ..Default::default()
            };

            let runner = HarnessRunner::new(bench_config)?;
            let tasks = build_throughput_bench_tasks(concurrent);

            match runner.run(tasks).await {
                Ok(report) => {
                    let status = classify_bench_suite(report.tasks_passed, report.tasks_total);
                    let badge = record_bench_suite_status(&mut failed_suites, "throughput", status);
                    if report.total_queue_wait_ms > 0 {
                        println!(
                            "{} Throughput: {:.0} tok/s ({:.0} tok/s active infer) | p50: {:.1}s ({:.1}s infer) | {}/{} passed\n",
                            badge,
                            report.tokens_per_sec,
                            report.inference_tokens_per_sec,
                            report.latency_p50_ms as f64 / 1000.0,
                            report.inference_p50_ms as f64 / 1000.0,
                            report.tasks_passed,
                            report.tasks_total,
                        );
                    } else {
                        println!(
                            "{} Throughput: {:.0} tok/s | p50: {:.1}s | {}/{} passed\n",
                            badge,
                            report.tokens_per_sec,
                            report.latency_p50_ms as f64 / 1000.0,
                            report.tasks_passed,
                            report.tasks_total,
                        );
                    }
                }
                Err(e) => {
                    failed_suites.push("throughput");
                    println!("{} Throughput test failed: {}\n", "✗".red(), e);
                }
            }
        }

        #[cfg(not(feature = "bench-harness"))]
        {
            println!(
                "{} Throughput benchmark unavailable: this build lacks the `bench-harness` feature\n",
                "✗".red()
            );
            unavailable_suites.push("throughput");
        }
    }

    // 3. Multi-language coding benchmark
    if selection.run_multilang {
        println!("{} Running multi-language benchmark...", "⏳".dimmed());
        suites_ran += 1;

        #[cfg(feature = "bench-harness")]
        {
            use crate::api::types::Message;
            use crate::bench_harness::*;

            let bench_config = HarnessConfig {
                endpoint: effective_cfg.endpoint.clone(),
                model: effective_cfg.model.clone(),
                max_concurrent: concurrent,
                max_tokens: 2048,
                temperature: 0.3,
                timeout_secs: effective_cfg.agent.step_timeout_secs.max(300),
                output_dir: "bench_results/cli_bench".into(),
                extra_body: serde_json::json!({"chat_template_kwargs": {"enable_thinking": false}}),
                api_key: effective_cfg
                    .api_key
                    .as_ref()
                    .map(|k| k.expose().to_string()),
                ..Default::default()
            };

            let runner = HarnessRunner::new(bench_config)?;
            let tasks = vec![
                BenchTask {
                    id: "rust".into(),
                    description: "Rust fibonacci".into(),
                    messages: vec![
                        Message::system("Output ONLY code."),
                        Message::user(
                            "Write a Rust function `fn fibonacci(n: u64) -> u64` iteratively.",
                        ),
                    ],
                    evaluator: Box::new(KeywordEvaluator::new(vec![
                        "fn fibonacci".into(),
                        "u64".into(),
                    ])),
                },
                BenchTask {
                    id: "python".into(),
                    description: "Python merge sort".into(),
                    messages: vec![
                        Message::system("Output ONLY code."),
                        Message::user("Write a Python function `def merge_sort(arr): ...`"),
                    ],
                    evaluator: Box::new(KeywordEvaluator::new(vec![
                        "def merge_sort".into(),
                        "merge".into(),
                    ])),
                },
                BenchTask {
                    id: "javascript".into(),
                    description: "JS debounce".into(),
                    messages: vec![
                        Message::system("Output ONLY code."),
                        Message::user(
                            "Write a JavaScript `function debounce(fn, delay)` that returns a debounced function.",
                        ),
                    ],
                    evaluator: Box::new(KeywordEvaluator::new(vec![
                        "function debounce".into(),
                        "setTimeout".into(),
                    ])),
                },
                BenchTask {
                    id: "go".into(),
                    description: "Go worker pool".into(),
                    messages: vec![
                        Message::system("Output ONLY code."),
                        Message::user(
                            "Write a Go worker pool with `func NewPool(workers int)`, `Submit(task func())`, `Wait()`.",
                        ),
                    ],
                    evaluator: Box::new(KeywordEvaluator::new(vec![
                        "func NewPool".into(),
                        "chan".into(),
                    ])),
                },
            ];

            match runner.run(tasks).await {
                Ok(report) => {
                    let status = classify_bench_suite(report.tasks_passed, report.tasks_total);
                    let badge = record_bench_suite_status(&mut failed_suites, "multilang", status);
                    if report.total_queue_wait_ms > 0 {
                        println!(
                            "{} Multi-lang: {}/{} passed | {:.0} tok/s ({:.0} tok/s active infer)\n",
                            badge,
                            report.tasks_passed,
                            report.tasks_total,
                            report.tokens_per_sec,
                            report.inference_tokens_per_sec,
                        );
                    } else {
                        println!(
                            "{} Multi-lang: {}/{} passed | {:.0} tok/s\n",
                            badge, report.tasks_passed, report.tasks_total, report.tokens_per_sec,
                        );
                    }
                    for r in &report.results {
                        let score = r
                            .eval
                            .as_ref()
                            .map(|e| format!("{:.0}%", e.score * 100.0))
                            .unwrap_or("ERR".into());
                        let icon = if r.success {
                            "✓".green().to_string()
                        } else {
                            "✗".red().to_string()
                        };
                        println!("     {} {} {}", icon, r.task_id, score);
                    }
                    println!();
                }
                Err(e) => {
                    failed_suites.push("multilang");
                    println!("{} Multi-lang test failed: {}\n", "✗".red(), e);
                }
            }
        }

        #[cfg(not(feature = "bench-harness"))]
        {
            println!(
                "{} Multi-language benchmark unavailable: this build lacks the `bench-harness` feature\n",
                "✗".red()
            );
            unavailable_suites.push("multilang");
        }
    }

    // Honest status: a suite that could not run is a failure, not a
    // silent skip under a green "Benchmark complete".
    #[cfg(not(feature = "bench-harness"))]
    if !unavailable_suites.is_empty() {
        return Err(bench_harness_unavailable(&format!(
            "bench --suite {}",
            unavailable_suites.join(",")
        )));
    }

    let elapsed = start_time.elapsed();
    if let Err(err) = ensure_cli_bench_suites_completed(
        endpoint_online,
        suites_ran,
        &failed_suites,
        &crate::config::redact_endpoint(ep),
    ) {
        println!(
            "{} Benchmark failed in {:.1}s\n",
            "✗".red(),
            elapsed.as_secs_f64()
        );
        return Err(err);
    }

    println!(
        "{} Benchmark complete in {:.1}s\n",
        "✓".green(),
        elapsed.as_secs_f64()
    );
    Ok(())
}

pub(crate) async fn handle_long_test_command(
    #[allow(unused_variables)] config: &Config,
    ctx: &WorkshopContext,
    quiet: bool,
    args: LongTestCommandArgs,
) -> Result<()> {
    let LongTestCommandArgs {
        hours,
        timeout,
        max_iters,
        concurrent,
        endpoint,
        model,
        #[allow(unused_variables)]
        templates,
        output,
    } = args;

    if !quiet {
        println!("{}", render_header(ctx));
    }

    println!("\n{} Selfware Long-Running Test\n", "⏱️ ".emphasis());
    println!("   Duration: {} hours", hours.to_string().emphasis());
    println!("   Timeout: {}s per project", timeout);
    println!("   Max iterations: {}", max_iters);
    println!("   Concurrent: {}", concurrent.to_string().emphasis());
    println!("   Output: {}", output.clone().emphasis());
    if let Some(ref ep) = endpoint {
        println!("   Endpoint: {}", crate::config::redact_endpoint(ep));
    }
    if let Some(ref m) = model {
        println!("   Model: {}", m);
    }
    println!();

    #[cfg(feature = "bench-harness")]
    {
        use crate::bench_harness::long_running::*;
        use std::time::Duration;

        let ep = endpoint.as_deref().unwrap_or(&config.endpoint);
        let mdl = model.as_deref().unwrap_or(&config.model);
        let _templates = templates; // Used to suppress unused warning when bench-harness disabled
        let tmpl = _templates
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("system_tests/projecte2e/templates"));

        let output_path = Path::new(&output);
        prepare_long_test_dir(output_path)?;

        let test_config = LongRunningConfig::new(ep, mdl)
            .with_duration(Duration::from_secs(hours * 3600))
            .with_project_timeout(timeout)
            .with_max_iterations(max_iters)
            .with_max_concurrent(concurrent)
            .with_templates_dir(tmpl)
            .with_output_dir(&output);

        println!("{} Initializing test runner...", "⏳".dimmed());
        let runner = match LongRunningRunner::new(test_config) {
            Ok(r) => {
                println!("{} Runner ready\n", "✓".green());
                r
            }
            Err(e) => {
                println!("{} Failed to initialize: {}\n", "✗".red(), e);
                anyhow::bail!("Failed to initialize long-running test runner: {}", e);
            }
        };

        println!(
            "{} Starting long-running test (press Ctrl+C to stop)\n",
            "🚀".emphasis()
        );

        let mut report = LongRunningReport::new();
        let start = std::time::Instant::now();

        // Example round: Core greenfield Rust projects
        let mut round_num = 1;
        while runner.should_continue() {
            println!(
                "  {} Round {} ({} remaining)",
                "▶".dimmed(),
                round_num,
                format!("{:.0}h", runner.time_remaining().as_secs_f64() / 3600.0).dimmed()
            );

            // Run a few example tasks
            let tasks = vec![TestTask {
                name: format!("calc_r{}", round_num),
                project_type: ProjectType::Rust,
                setup: TaskSetup::RustGreenfield {
                    name: "calculator".into(),
                },
                prompt: "Create a Calculator in src/lib.rs with add, subtract, multiply, divide (returns Result for div by zero). Write 5 unit tests. Run cargo test.".into(),
            }];

            let round_dir = output_path.join(format!("round_{}", round_num));
            prepare_long_test_dir(&round_dir)?;

            let mut round_results = Vec::new();
            for task in tasks {
                let work_dir = round_dir.join(&task.name);
                let result = runner.run_task(&task, &work_dir).await;
                println!(
                    "    {} {}: {} ({}s, {}p/{}f)",
                    if matches!(result.status, ProjectStatus::Green) {
                        "✓".green()
                    } else if matches!(
                        result.status,
                        ProjectStatus::Partial | ProjectStatus::Compiles
                    ) {
                        "◐".yellow()
                    } else {
                        "✗".red()
                    },
                    result.name,
                    result.status.to_string().dimmed(),
                    result.duration_secs,
                    result.tests_passed,
                    result.tests_failed
                );
                report.add_result(result.clone());
                round_results.push(result);
            }

            report.add_round(RoundSummary {
                round_num,
                name: format!("Round {}", round_num),
                results: round_results,
            });

            round_num += 1;

            // Save progress after each round
            report.set_duration(start.elapsed().as_secs());
            persist_long_test_report(&report, output_path)?;
        }

        report.set_duration(start.elapsed().as_secs());
        let saved_report_path = persist_long_test_report(&report, output_path)?;

        println!();
        let counts = report.count_by_status();
        let total_projects = report.results.len();
        let green_count = counts.get(&ProjectStatus::Green).copied().unwrap_or(0);
        let partial_count = counts.get(&ProjectStatus::Partial).copied().unwrap_or(0);
        let compiles_count = counts.get(&ProjectStatus::Compiles).copied().unwrap_or(0);
        let wrote_count = counts.get(&ProjectStatus::Wrote).copied().unwrap_or(0);
        let fail_count = counts.get(&ProjectStatus::Fail).copied().unwrap_or(0);
        if total_projects > 0 && green_count == total_projects {
            println!("{} Test complete!\n", "✓".green());
        } else {
            println!(
                "{} Long-running test failed ({}/{} GREEN)!\n",
                "✗".red(),
                green_count,
                total_projects
            );
        }
        println!("  Total projects: {}", total_projects);
        println!("  🟢 GREEN: {}", green_count);
        println!("  🟡 PARTIAL: {}", partial_count);
        println!("  🔵 COMPILES: {}", compiles_count);
        println!("  ⚪ WROTE: {}", wrote_count);
        println!("  🔴 FAIL: {}", fail_count);
        println!();
        println!("  Report saved to: {}", saved_report_path.display());
        println!();
        ensure_long_test_succeeded(green_count, total_projects)
    }

    #[cfg(not(feature = "bench-harness"))]
    {
        Err(bench_harness_unavailable("long-test"))
    }
}

/// Dispatcher for the modern `selfware bench <subcommand>` surface.
pub(crate) async fn dispatch_bench_subcommand(sub: BenchCommand, _config: &Config) -> Result<()> {
    match sub {
        BenchCommand::SwebenchPro(args) => run_swebench_pro_cli(args).await,
    }
}

/// Resolve the three SWE-bench Pro official-eval paths. They are required only
/// when `--official-eval` is set; there are no machine-specific defaults.
#[cfg(any(feature = "bench-harness", test))]
pub(crate) fn resolve_official_eval_paths(
    args: &SwebenchProArgs,
) -> anyhow::Result<(std::path::PathBuf, std::path::PathBuf, std::path::PathBuf)> {
    let missing: Vec<&str> = [
        (
            args.official_eval_script.is_none(),
            "--official-eval-script",
        ),
        (
            args.official_eval_raw_sample_path.is_none(),
            "--official-eval-raw-sample-path",
        ),
        (
            args.official_eval_scripts_dir.is_none(),
            "--official-eval-scripts-dir",
        ),
    ]
    .into_iter()
    .filter_map(|(is_missing, flag)| is_missing.then_some(flag))
    .collect();
    if args.official_eval && !missing.is_empty() {
        anyhow::bail!(
            "--official-eval requires {}; pass the paths of your SWE-bench Pro checkout",
            missing.join(", ")
        );
    }
    Ok((
        std::path::PathBuf::from(args.official_eval_script.clone().unwrap_or_default()),
        std::path::PathBuf::from(
            args.official_eval_raw_sample_path
                .clone()
                .unwrap_or_default(),
        ),
        std::path::PathBuf::from(args.official_eval_scripts_dir.clone().unwrap_or_default()),
    ))
}

#[cfg(feature = "bench-harness")]
pub(crate) async fn run_swebench_pro_cli(args: SwebenchProArgs) -> Result<()> {
    use crate::bench_harness::swebench_pro::{
        catalog::{quant_catalog, DEFAULT_QUANTS},
        run_swebench_pro, SwebenchProOpts,
    };
    use std::time::Duration;

    // Fail fast: official-eval paths are required up front when --official-eval
    // is set, before any quant/dataset work starts.
    let (official_eval_script, official_eval_raw_sample_path, official_eval_scripts_dir) =
        resolve_official_eval_paths(&args)?;

    let trimmed_quants = args.quants.trim();
    let quants: Vec<String> = if trimmed_quants.eq_ignore_ascii_case("all") {
        quant_catalog().keys().map(|s| s.to_string()).collect()
    } else if trimmed_quants.is_empty() {
        DEFAULT_QUANTS.iter().map(|s| s.to_string()).collect()
    } else {
        let parsed: Vec<String> = trimmed_quants
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if parsed.is_empty() {
            return Err(anyhow::Error::new(
                crate::config::BudgetValidationError::new(
                    "quants",
                    "swebench-pro `--quants` must specify at least one quant label or `all`",
                ),
            ));
        }
        parsed
    };

    let instance_ids: Vec<String> = args
        .instance_ids
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let output = match args.output {
        Some(p) => PathBuf::from(p),
        None => {
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
            PathBuf::from("reports/swebench_pro").join(stamp)
        }
    };

    let selfware_bin = match args.selfware_bin {
        Some(p) => PathBuf::from(p),
        None => {
            std::env::current_exe().unwrap_or_else(|_| PathBuf::from("target/release/selfware"))
        }
    };

    let mut llama_opts = crate::bench_harness::swebench_pro::harness::LlamaServerOpts {
        port: args.port,
        ctx: args.ctx,
        parallel: args.parallel,
        ..Default::default()
    };
    if let Some(ref d) = args.models_dir {
        llama_opts.models_dir = std::path::PathBuf::from(d);
    }
    if let Some(ref b) = args.llama_server_bin {
        llama_opts.binary = std::path::PathBuf::from(b);
    }
    if let Some(ref ts) = args.tensor_split {
        // "auto"/"none"/empty disables the flag (e.g. single-GPU); else pass it through.
        llama_opts.tensor_split = match ts.as_str() {
            "auto" | "none" | "" => None,
            other => Some(other.to_string()),
        };
    }
    if let Some(ref h) = args.host {
        llama_opts.host = h.clone();
    }
    // Validate the prompt mode up front: an unknown value must fail loudly, not
    // silently fall back to diagnostic mode — which injects the oracle test
    // files (fail_to_pass) into the prompt and leaks the benchmark answer. A
    // `--prompt-mode offical` typo previously enabled that silently.
    if !matches!(args.prompt_mode.as_str(), "official" | "diagnostic") {
        anyhow::bail!(
            "invalid --prompt-mode '{}': expected 'official' or 'diagnostic'",
            args.prompt_mode
        );
    }
    // Same for the prompt profile: an unknown value silently fell back to the
    // Default profile (see runner.rs), so a typo ran the wrong prompt without
    // any signal. Only the two known profiles are valid.
    if !matches!(args.prompt_profile.as_str(), "swebench_pro" | "default") {
        anyhow::bail!(
            "invalid --prompt-profile '{}': expected 'swebench_pro' or 'default'",
            args.prompt_profile
        );
    }
    let opts = SwebenchProOpts {
        quants,
        instance_ids,
        instances: args.instances,
        scenario_timeout: Duration::from_secs(args.scenario_timeout),
        ctx: args.ctx,
        parallel: args.parallel,
        concurrency: args.concurrency,
        trials: args.trials,
        candidates: args.candidates,
        output,
        selfware_bin,
        skip_existing: args.skip_existing,
        resume: args.resume,
        force_rerun: args.force_rerun,
        prompt_mode: args.prompt_mode,
        prompt_profile: args.prompt_profile,
        official_eval: args.official_eval,
        official_eval_script,
        official_eval_raw_sample_path,
        official_eval_scripts_dir,
        official_eval_dockerhub_username: args.official_eval_dockerhub_username,
        official_eval_num_workers: args.official_eval_num_workers,
        official_eval_use_local_docker: !args.official_eval_modal,
        official_eval_redo: args.official_eval_redo,
        official_eval_block_network: args.official_eval_block_network,
        llama_opts,
        endpoint: args.endpoint,
        instances_jsonl: args.instances_jsonl.map(PathBuf::from),
    };

    // The harness is blocking (subprocess + file I/O) and intentionally serial;
    // run it inside `spawn_blocking` so we don't hold the runtime hostage.
    tokio::task::spawn_blocking(move || run_swebench_pro(opts))
        .await
        .map_err(|e| anyhow::anyhow!("swebench-pro task join error: {}", e))?
}

/// The error every `bench-harness`-gated subcommand returns on a build
/// compiled without that feature. It names the exact rebuild commands, and
/// flows through `errors::get_exit_code` as a plain error (`EXIT_ERROR`, 1),
/// the same code the other unavailable-feature paths (`--tui` without `tui`)
/// produce. The feature is deliberately NOT in the default set.
#[cfg(any(not(feature = "bench-harness"), test))]
pub(crate) fn bench_harness_unavailable(what: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "`selfware {what}` is unavailable: this binary was built without the \
         `bench-harness` feature. Rebuild with it:\n  \
         cargo install selfware --features bench-harness   (installed binary)\n  \
         cargo build --release --features bench-harness    (source checkout)"
    )
}

#[cfg(not(feature = "bench-harness"))]
pub(crate) async fn run_swebench_pro_cli(_args: SwebenchProArgs) -> Result<()> {
    Err(bench_harness_unavailable("bench swebench-pro"))
}

#[cfg(not(feature = "bench-harness"))]
pub(crate) fn run_swebench_diagnose(_output_dir: &str) -> Result<()> {
    Err(bench_harness_unavailable("swebench diagnose"))
}

#[cfg(feature = "bench-harness")]
pub(crate) fn run_swebench_diagnose(output_dir: &str) -> Result<()> {
    use crate::bench_harness::swebench_pro::trace::{DiagnosisSummary, PerRunDiagnosis, RunTrace};

    let output_path = std::path::Path::new(output_dir);
    if !output_path.exists() {
        anyhow::bail!("Output directory does not exist: {}", output_dir);
    }
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(output_path)?;

    // Find all trace.jsonl files recursively (fail closed on symlinks or non-regular trace.jsonl entries).
    let mut trace_files = Vec::new();
    let mut failed_traces: Vec<(std::path::PathBuf, String)> = Vec::new();
    for entry in walkdir::WalkDir::new(output_path) {
        let entry = entry?;
        if entry.path_is_symlink() {
            anyhow::bail!(
                "Refusing symlink inside swebench output directory: {}",
                entry.path().display()
            );
        }
        if entry.file_name() == "trace.jsonl" {
            if entry.file_type().is_file() {
                trace_files.push(entry.path().to_path_buf());
            } else {
                failed_traces.push((
                    entry.path().to_path_buf(),
                    "trace.jsonl is not a regular file".to_string(),
                ));
            }
        }
    }
    trace_files.sort();
    let total_trace_entries = trace_files.len() + failed_traces.len();

    if total_trace_entries == 0 {
        anyhow::bail!("No trace.jsonl files found in {}", output_dir);
    }

    eprintln!("Found {} trace file(s)", total_trace_entries);

    let mut diagnoses: Vec<(RunTrace, PerRunDiagnosis)> = Vec::new();

    for path in &trace_files {
        let mut trace = match RunTrace::read_jsonl(path) {
            Ok(t) if t.events.is_empty() => {
                eprintln!(
                    "  ⚠ failed to read {}: trace contains 0 events",
                    path.display()
                );
                failed_traces.push((path.clone(), "trace contains 0 events".to_string()));
                continue;
            }
            Ok(t) => t,
            Err(e) => {
                eprintln!("  ⚠ failed to read {}: {}", path.display(), e);
                failed_traces.push((path.clone(), e.to_string()));
                continue;
            }
        };
        // Derive metadata from the file path if the trace header is empty.
        if trace.run_id.is_empty() {
            if let Some(parent) = path.parent() {
                trace.instance_id = parent
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
            }
        }
        let diag = PerRunDiagnosis::from_trace(&trace);

        // Write per-run diagnosis next to the trace file.
        let diagnosis_path = path.with_file_name("diagnosis.json");
        if let Some(parent) = diagnosis_path.parent() {
            crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)?;
        }
        let diag_bytes = serde_json::to_vec_pretty(&diag)?;
        crate::session::checkpoint::write_bytes_atomically(&diagnosis_path, &diag_bytes, 0o600)?;

        diagnoses.push((trace, diag));
    }

    if diagnoses.is_empty() {
        let first_detail = failed_traces
            .first()
            .map(|(p, err)| format!(" (first error: {}: {err})", p.display()))
            .unwrap_or_default();
        anyhow::bail!(
            "Failed to parse all {} trace.jsonl file(s) in {}{first_detail}",
            total_trace_entries,
            output_dir
        );
    }

    if !failed_traces.is_empty() {
        let details = failed_traces
            .iter()
            .map(|(p, err)| format!("{}: {err}", p.display()))
            .collect::<Vec<_>>()
            .join("; ");
        anyhow::bail!(
            "Failed to parse {} of {} trace.jsonl file(s) in {} ({details})",
            failed_traces.len(),
            total_trace_entries,
            output_dir
        );
    }

    // Compute sweep-level summary.
    let summary = DiagnosisSummary::from_diagnoses(&diagnoses);
    let summary_path = output_path.join("diagnosis_summary.json");
    let summary_bytes = serde_json::to_vec_pretty(&summary)?;
    crate::session::checkpoint::write_bytes_atomically(&summary_path, &summary_bytes, 0o600)?;

    eprintln!("Wrote diagnosis_summary.json to {}", summary_path.display());
    eprintln!(
        "  total_runs={} read_loop={:.1}% fake_complete={:.1}% timeout={:.1}%",
        summary.total_runs,
        summary.read_loop_rate * 100.0,
        summary.fake_complete_rate * 100.0,
        summary.timeout_rate * 100.0,
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        bench_run_succeeded, build_throughput_bench_tasks, classify_bench_suite,
        ensure_long_test_succeeded, record_bench_suite_status, BenchSuiteStatus,
    };

    #[test]
    fn throughput_bench_tasks_grade_answers_and_reject_empty_or_wrong_responses() {
        let tasks = build_throughput_bench_tasks(8);
        assert_eq!(tasks.len(), 8);

        let expected_valid = ["4", "Paris", "Yes", "Blue"];
        let wrong_answers = ["5", "London", "No", "Green"];

        // Empty and whitespace responses must fail every throughput task.
        for (idx, task) in tasks.iter().enumerate() {
            for blank in ["", "   \n\t  "] {
                let eval = task.evaluator.evaluate(blank);
                assert!(
                    !eval.passed,
                    "task {idx} ({}) must reject empty/blank response {blank:?}",
                    task.id
                );
                assert_eq!(eval.score, 0.0);
            }

            let wrong = wrong_answers[idx % wrong_answers.len()];
            let wrong_eval = task.evaluator.evaluate(wrong);
            assert!(
                !wrong_eval.passed,
                "task {idx} ({}) must reject wrong answer {wrong:?}",
                task.id
            );
            assert_eq!(wrong_eval.score, 0.0);

            let valid = expected_valid[idx % expected_valid.len()];
            let ok_eval = task.evaluator.evaluate(valid);
            assert!(
                ok_eval.passed,
                "task {idx} ({}) must accept correct answer {valid:?}",
                task.id
            );
            assert_eq!(ok_eval.score, 1.0);

            let lower_eval = task.evaluator.evaluate(&valid.to_ascii_lowercase());
            assert!(lower_eval.passed);
            assert_eq!(lower_eval.score, 1.0);
        }

        // Honest suite status: 0/8 correct answers fails the suite and run.
        assert_eq!(
            classify_bench_suite(0, tasks.len()),
            BenchSuiteStatus::Failed
        );
        assert!(!bench_run_succeeded(true, 1, 1));

        // 8/8 correct answers passes the suite and run.
        assert_eq!(
            classify_bench_suite(tasks.len(), tasks.len()),
            BenchSuiteStatus::Passed
        );
        assert!(bench_run_succeeded(true, 1, 0));
    }

    #[test]
    fn partial_pass_suite_counts_as_failed_suite_and_fails_bench_run() {
        for suite_name in ["throughput", "multilang"] {
            let mut failed_suites = Vec::new();
            let partial = classify_bench_suite(3, 4);
            assert_eq!(partial, BenchSuiteStatus::PartialPass);
            let badge = record_bench_suite_status(&mut failed_suites, suite_name, partial);
            assert!(badge.to_string().contains('◐'));
            assert_eq!(failed_suites, vec![suite_name]);
            assert!(
                !bench_run_succeeded(true, 1, failed_suites.len()),
                "PartialPass in `{suite_name}` must fail the overall bench run"
            );
        }

        let mut passed_failed_suites = Vec::new();
        let passed = classify_bench_suite(4, 4);
        let ok_badge = record_bench_suite_status(&mut passed_failed_suites, "throughput", passed);
        assert!(ok_badge.to_string().contains('✓'));
        assert!(passed_failed_suites.is_empty());
        assert!(bench_run_succeeded(true, 1, passed_failed_suites.len()));
    }

    #[test]
    fn long_test_requires_all_projects_green() {
        assert!(ensure_long_test_succeeded(0, 0).is_err());
        assert!(ensure_long_test_succeeded(0, 4).is_err());
        assert!(ensure_long_test_succeeded(1, 4).is_err());
        assert!(ensure_long_test_succeeded(4, 4).is_ok());
    }

    #[test]
    fn long_test_dir_and_report_helpers_reject_symlinks_and_propagate_write_errors() {
        use super::{persist_long_test_report, prepare_long_test_dir};
        use crate::bench_harness::long_running::LongRunningReport;

        let tmp = tempfile::tempdir().unwrap();
        let report = LongRunningReport::new();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let outside_dir = tmp.path().join("outside_dir");
            std::fs::create_dir(&outside_dir).unwrap();
            let outside_file = tmp.path().join("outside_sentinel.txt");
            std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

            let sym_out = tmp.path().join("sym_out");
            symlink(&outside_dir, &sym_out).unwrap();

            // Symlinked output and round_1 ancestor directories must fail closed.
            assert!(prepare_long_test_dir(&sym_out).is_err());
            assert!(prepare_long_test_dir(&sym_out.join("round_1")).is_err());
            assert!(!outside_dir.join("round_1").exists());

            // Report save errors must propagate rather than being swallowed as warnings.
            assert!(persist_long_test_report(&report, &sym_out).is_err());

            let real_out = tmp.path().join("real_out");
            prepare_long_test_dir(&real_out).unwrap();
            symlink(&outside_file, real_out.join("report.md")).unwrap();
            assert!(persist_long_test_report(&report, &real_out).is_err());
            assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");
        }

        // Clean real directory succeeds and returns the saved report path.
        let clean_out = tmp.path().join("clean_out");
        prepare_long_test_dir(&clean_out).unwrap();
        let saved = persist_long_test_report(&report, &clean_out).unwrap();
        assert_eq!(saved, clean_out.join("report.md"));
        assert!(saved.is_file());
    }

    #[test]
    fn parse_bench_suites_matches_exact_tokens_and_rejects_unknown_or_substring_suites() {
        use super::{ensure_cli_bench_suites_completed, parse_bench_suites, BenchSuiteSelection};
        use crate::errors::{get_exit_code, EXIT_CONFIG_ERROR};

        // Valid exact tokens and case-insensitive trimmed comma-lists.
        assert_eq!(
            parse_bench_suites("throughput").unwrap(),
            BenchSuiteSelection {
                run_throughput: true,
                run_multilang: false,
            }
        );
        assert_eq!(
            parse_bench_suites("E2E").unwrap(),
            BenchSuiteSelection {
                run_throughput: true,
                run_multilang: false,
            }
        );
        assert_eq!(
            parse_bench_suites("  MultiLang ").unwrap(),
            BenchSuiteSelection {
                run_throughput: false,
                run_multilang: true,
            }
        );
        assert_eq!(
            parse_bench_suites("throughput, e2e").unwrap(),
            BenchSuiteSelection {
                run_throughput: true,
                run_multilang: false,
            }
        );
        assert_eq!(
            parse_bench_suites(" Throughput , Multilang ").unwrap(),
            BenchSuiteSelection {
                run_throughput: true,
                run_multilang: true,
            }
        );
        assert_eq!(
            parse_bench_suites("ALL").unwrap(),
            BenchSuiteSelection {
                run_throughput: true,
                run_multilang: true,
            }
        );

        // Substring trap (`small` contains `all`, `throughput2` contains `throughput`, etc.)
        // MUST fail closed as a config/usage error (exit code 2), never run `all`.
        for bad in [
            "",
            "   ",
            ", ,",
            "small",
            "call",
            "tall",
            "overall",
            "throughput_v2",
            "e2e_extra",
            "multilang2",
            "unknown",
            "throughput,small",
        ] {
            let err = parse_bench_suites(bad)
                .expect_err(&format!("expected `--suite {bad}` to be rejected"));
            assert_eq!(
                get_exit_code(&err),
                EXIT_CONFIG_ERROR,
                "`--suite {bad}` must produce EXIT_CONFIG_ERROR (2), got: {err:#}"
            );
        }

        // `--suite swebench` / `swebench-pro` points explicitly to `selfware bench swebench-pro`
        // and `selfware swebench`, failing closed with EXIT_CONFIG_ERROR.
        for swe in ["swebench", "SWEBench", "swebench-pro", "swe-bench"] {
            let err = parse_bench_suites(swe).unwrap_err();
            assert_eq!(get_exit_code(&err), EXIT_CONFIG_ERROR);
            let msg = format!("{err:#}");
            assert!(
                msg.contains("selfware bench swebench-pro") && msg.contains("selfware swebench"),
                "expected guidance to swebench commands, got: {msg}"
            );
        }

        // 0 suites executed can never pass `ensure_cli_bench_suites_completed`, even if endpoint is online.
        assert!(
            ensure_cli_bench_suites_completed(true, 0, &[], "http://127.0.0.1:8000/v1").is_err()
        );
        assert!(
            ensure_cli_bench_suites_completed(true, 1, &[], "http://127.0.0.1:8000/v1").is_ok()
        );
        assert!(ensure_cli_bench_suites_completed(
            true,
            1,
            &["throughput"],
            "http://127.0.0.1:8000/v1"
        )
        .is_err());
    }

    #[tokio::test]
    async fn handle_bench_command_rejects_unknown_and_swebench_suites_before_probing_endpoint() {
        use super::handle_bench_command;
        use crate::errors::{get_exit_code, EXIT_CONFIG_ERROR};
        use crate::ui::components::WorkshopContext;

        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let ctx = WorkshopContext::from_config(&cfg.endpoint, &cfg.model);

        for invalid_suite in ["swebench", "small", ""] {
            let err =
                handle_bench_command(&cfg, &ctx, true, None, None, invalid_suite.to_string(), 4)
                    .await
                    .expect_err(
                        "invalid --suite must fail closed before printing Benchmark complete",
                    );
            assert_eq!(get_exit_code(&err), EXIT_CONFIG_ERROR);
        }
    }

    #[cfg(feature = "bench-harness")]
    #[test]
    fn swebench_diagnose_fails_closed_without_writing_zero_run_summary_when_all_traces_fail() {
        use super::run_swebench_diagnose;

        let tmp = tempfile::tempdir().unwrap();
        let run1 = tmp.path().join("run_1");
        let run2 = tmp.path().join("run_2");
        std::fs::create_dir_all(&run1).unwrap();
        std::fs::create_dir_all(&run2).unwrap();
        std::fs::write(run1.join("trace.jsonl"), "{not-valid-json\n").unwrap();
        std::fs::write(run2.join("trace.jsonl"), "").unwrap();

        let err = run_swebench_diagnose(tmp.path().to_str().unwrap())
            .expect_err("all-corrupt trace.jsonl sweep must fail closed with non-zero exit");
        assert!(
            err.to_string()
                .contains("Failed to parse all 2 trace.jsonl file(s)"),
            "{err:#}"
        );
        assert!(
            !tmp.path().join("diagnosis_summary.json").exists(),
            "must not write misleading diagnosis_summary.json with total_runs: 0"
        );
    }

    #[cfg(feature = "bench-harness")]
    #[test]
    fn swebench_diagnose_fails_closed_when_some_traces_parse_and_others_are_corrupt_or_empty() {
        use super::run_swebench_diagnose;
        use crate::bench_harness::swebench_pro::trace::{RunTrace, TraceEvent};

        let tmp = tempfile::tempdir().unwrap();
        let valid_dir = tmp.path().join("run_valid");
        let corrupt_dir = tmp.path().join("run_corrupt");
        std::fs::create_dir_all(&valid_dir).unwrap();
        std::fs::create_dir_all(&corrupt_dir).unwrap();

        let mut valid_trace = RunTrace::new(
            "q1-demo-1".to_string(),
            "demo-1".to_string(),
            "q1".to_string(),
            1,
        );
        valid_trace.emit(TraceEvent::PatchCaptured {
            patch_lines: 4,
            patch_bytes: 64,
        });
        valid_trace
            .write_jsonl(&valid_dir.join("trace.jsonl"))
            .unwrap();

        // Corrupt sibling trace.jsonl alongside a valid trace.jsonl MUST fail closed.
        std::fs::write(corrupt_dir.join("trace.jsonl"), "{corrupt-json-line\n").unwrap();

        let err = run_swebench_diagnose(tmp.path().to_str().unwrap())
            .expect_err("partial trace parse failure must fail closed with non-zero exit");
        assert_ne!(crate::errors::get_exit_code(&err), 0);
        let msg = format!("{err:#}");
        assert!(
            msg.contains("Failed to parse 1 of 2 trace.jsonl file(s)")
                && msg.contains("run_corrupt"),
            "unexpected error message: {msg}"
        );
        assert!(
            !tmp.path().join("diagnosis_summary.json").exists(),
            "must not write misleading partial diagnosis_summary.json when a trace failed"
        );
    }
}
