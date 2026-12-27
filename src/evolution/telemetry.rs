//! Telemetry — Sensory Organs for the Evolution Daemon
//!
//! Exposes CPU profiling, memory allocation, and benchmark data in a format
//! the agent can consume as working memory context. This gives the LLM a
//! gradient signal to guide mutations toward actual bottlenecks rather than
//! blind search.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

pub use crate::api::usage::{
    redact_and_bound_preview, redact_command_args_for_log, redact_json_value_secrets,
    scrub_endpoint_url,
};

/// Default JSONL event log filename written at `<repo_root>/.evolution-log.jsonl`.
pub const EVOLUTION_EVENT_LOG_FILENAME: &str = ".evolution-log.jsonl";

fn sanitize_evolution_fields_recursive(value: serde_json::Value) -> serde_json::Value {
    use serde_json::{Map, Value};

    match value {
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .map(sanitize_evolution_fields_recursive)
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                let key_lower = k.to_ascii_lowercase();
                let cleaned = match (key_lower.as_str(), v) {
                    (
                        "endpoint" | "url" | "uri" | "upstream_endpoint" | "primary_endpoint",
                        Value::String(s),
                    ) => Value::String(scrub_endpoint_url(&s)),
                    (
                        "args" | "model_args" | "command_args" | "cli_args" | "extra_args" | "argv",
                        Value::Array(arr),
                    ) => {
                        let strings: Option<Vec<String>> = arr
                            .iter()
                            .map(|item| item.as_str().map(str::to_string))
                            .collect();
                        match strings {
                            Some(argv) => Value::Array(
                                redact_command_args_for_log(&argv)
                                    .into_iter()
                                    .map(Value::String)
                                    .collect(),
                            ),
                            None => Value::Array(
                                arr.into_iter()
                                    .map(sanitize_evolution_fields_recursive)
                                    .collect(),
                            ),
                        }
                    }
                    (
                        "model"
                        | "error"
                        | "reason"
                        | "detail"
                        | "config"
                        | "command"
                        | "git_tag_error"
                        | "committed_anchor_error",
                        Value::String(s),
                    ) => Value::String(redact_and_bound_preview(&s, 512)),
                    (_, other) => sanitize_evolution_fields_recursive(other),
                };
                out.insert(k, cleaned);
            }
            Value::Object(out)
        }
        other => other,
    }
}

/// Scrub credential-bearing URLs, CLI/model arguments, environment maps, headers,
/// `access_set.value`, and error/config strings in evolution `run_start` / `start`
/// and lifecycle telemetry JSON events before logging or persisting.
pub fn sanitize_evolution_telemetry_event(event: &serde_json::Value) -> serde_json::Value {
    let base = redact_json_value_secrets(event);
    sanitize_evolution_fields_recursive(base)
}

/// Sanitize `event`, deliver the sanitized payload to `on_sanitized` (for in-memory
/// subscribers), and durably append it as a single JSONL line to `log_path`.
///
/// Rejects symlinks and non-regular files and propagates any open, serialization,
/// write, or flush error explicitly instead of swallowing persistence failures.
pub fn record_evolution_event_to_path<F>(
    log_path: &Path,
    event: &serde_json::Value,
    mut on_sanitized: F,
) -> std::io::Result<serde_json::Value>
where
    F: FnMut(&serde_json::Value),
{
    use std::io::Write;

    let sanitized = sanitize_evolution_telemetry_event(event);
    on_sanitized(&sanitized);

    match std::fs::symlink_metadata(log_path) {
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

    let mut line = serde_json::to_vec(&sanitized)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push(b'\n');

    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_CLOEXEC);
    }
    let mut file = opts.open(log_path)?;
    file.write_all(&line)?;
    file.flush()?;
    Ok(sanitized)
}

/// Sanitize and append an evolution telemetry event to `<repo_root>/.evolution-log.jsonl`.
pub fn append_evolution_event(
    repo_root: &Path,
    event: &serde_json::Value,
) -> std::io::Result<serde_json::Value> {
    record_evolution_event_to_path(&repo_root.join(EVOLUTION_EVENT_LOG_FILENAME), event, |_| {})
}

#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub hotspots: Vec<CpuHotspot>,
    pub allocations: Vec<AllocationHotspot>,
    pub benchmark_deltas: Vec<BenchmarkDelta>,
    pub test_summary: Option<TestSummary>,
}

#[derive(Debug, Clone)]
pub struct CpuHotspot {
    pub function: String,
    pub file: String,
    pub line: u32,
    pub cpu_percent: f64,
    pub call_count: u64,
    pub avg_duration_us: f64,
}

#[derive(Debug, Clone)]
pub struct AllocationHotspot {
    pub function: String,
    /// Total allocations / blocks observed in the DHAT profile (retained for backwards
    /// compatibility; DHAT `n` is a total block count, never a per-call rate).
    pub allocs_per_call: u64,
    pub total_bytes: u64,
    pub peak_live_bytes: u64,
    /// Measured DHAT `n` (total allocation blocks), or `None` when `n` was absent.
    pub blocks_measured: Option<u64>,
    /// Measured DHAT `tb` (total allocated bytes), or `None` when `tb` was absent.
    pub total_bytes_measured: Option<u64>,
    /// Measured DHAT `pb` (bytes live at global heap peak), or `None` when `pb` was absent.
    pub peak_bytes_measured: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct BenchmarkDelta {
    pub name: String,
    pub baseline_ms: f64,
    pub current_ms: f64,
    pub delta_percent: f64,
    pub delta_percent_measured: bool,
}

#[derive(Debug, Clone)]
pub struct TestSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub duration: Duration,
}

/// Capture a full telemetry snapshot for the agent
pub fn capture(repo_root: &Path, bench_name: &str) -> Result<TelemetrySnapshot, TelemetryError> {
    let hotspots = capture_cpu_hotspots(repo_root, bench_name)?;
    let allocations = capture_allocation_profile(repo_root, bench_name)?;
    let deltas = capture_benchmark_deltas(repo_root)?;
    let tests = capture_test_summary(repo_root)?;

    Ok(TelemetrySnapshot {
        hotspots,
        allocations,
        benchmark_deltas: deltas,
        test_summary: tests,
    })
}

/// Format telemetry for injection into the agent's working memory.
/// This is the key interface — it turns raw profiling data into
/// natural language the LLM can reason about.
pub fn to_agent_prompt(snapshot: &TelemetrySnapshot) -> String {
    let mut prompt = String::with_capacity(4096);

    prompt.push_str("## 📊 Performance Telemetry\n\n");

    // CPU hotspots
    if !snapshot.hotspots.is_empty() {
        prompt.push_str("### CPU Hotspots (top 10)\n");
        for (i, h) in snapshot.hotspots.iter().take(10).enumerate() {
            let safe_fn = redact_and_bound_preview(&h.function, 240);
            let safe_file = redact_and_bound_preview(h.file.trim(), 240);
            let has_file = !safe_file.is_empty();
            let has_line = h.line > 0;
            let has_call_timing = h.avg_duration_us.is_finite() && h.avg_duration_us > 0.0;

            let location_suffix = match (has_file, has_line) {
                (true, true) => format!(" in `{}:{}`", safe_file, h.line),
                (true, false) => format!(" in `{}`", safe_file),
                (false, _) => String::new(),
            };

            let measurement_desc = if has_call_timing {
                format!(
                    "{:.1}% CPU, {} calls, {:.1}µs avg",
                    h.cpu_percent, h.call_count, h.avg_duration_us
                )
            } else if h.call_count > 0 {
                format!(
                    "{:.1}% of stack samples ({} samples)",
                    h.cpu_percent, h.call_count
                )
            } else {
                format!("{:.1}% of stack samples", h.cpu_percent)
            };

            prompt.push_str(&format!(
                "{}. `{}`{} — {}\n",
                i + 1,
                safe_fn,
                location_suffix,
                measurement_desc
            ));
        }
        prompt.push('\n');
    }

    // Allocation hotspots
    if !snapshot.allocations.is_empty() {
        prompt.push_str("### Memory Allocation Hotspots\n");
        for a in snapshot.allocations.iter().take(5) {
            let mut parts = Vec::new();
            if let Some(blocks) = a.blocks_measured {
                parts.push(format!("{blocks} allocations"));
            }
            if let Some(tb) = a.total_bytes_measured {
                parts.push(format!("{:.1} KB total", tb as f64 / 1024.0));
            }
            if let Some(pb) = a.peak_bytes_measured {
                parts.push(format!("{:.1} KB peak live", pb as f64 / 1024.0));
            }
            let safe_fn = redact_and_bound_preview(&a.function, 240);
            if parts.is_empty() {
                prompt.push_str(&format!("- `{}`: allocation metrics unmeasured\n", safe_fn));
            } else {
                prompt.push_str(&format!("- `{}`: {}\n", safe_fn, parts.join(", ")));
            }
        }
        prompt.push('\n');
    }

    // Benchmark regressions/improvements
    if !snapshot.benchmark_deltas.is_empty() {
        prompt.push_str("### Benchmark Changes vs Baseline\n");
        for d in &snapshot.benchmark_deltas {
            let safe_name = redact_and_bound_preview(&d.name, 240);
            if d.delta_percent_measured && d.baseline_ms.abs() > 1e-9 && d.delta_percent.is_finite()
            {
                let (icon, direction) = if d.delta_percent > 2.0 {
                    ("🔴", "SLOWER")
                } else if d.delta_percent < -2.0 {
                    ("🟢", "FASTER")
                } else {
                    ("⚪", "STABLE")
                };
                prompt.push_str(&format!(
                    "{} `{}`: {:.1}% {} ({:.2}ms → {:.2}ms)\n",
                    icon,
                    safe_name,
                    d.delta_percent.abs(),
                    direction,
                    d.baseline_ms,
                    d.current_ms
                ));
            } else {
                prompt.push_str(&format!(
                    "- `{}`: {:.2}ms → {:.2}ms (baseline ~0ms; % delta unmeasured)\n",
                    safe_name, d.baseline_ms, d.current_ms
                ));
            }
        }
        prompt.push('\n');
    }

    // Test summary (only rendered when real tests were actually measured)
    if let Some(ref summary) = snapshot.test_summary {
        prompt.push_str(&format!(
            "### Test Suite: {}/{} passed ({} failed, {} ignored) in {:.1}s\n",
            summary.passed,
            summary.total,
            summary.failed,
            summary.ignored,
            summary.duration.as_secs_f64()
        ));
    }

    prompt
}

/// Run a subprocess with a timeout and drain both stdout and stderr in background
/// threads to eliminate pipe saturation deadlocks.
fn run_command_with_timeout(
    mut cmd: std::process::Command,
    timeout: Duration,
) -> Result<std::process::Output, TelemetryError> {
    use std::process::Stdio;

    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let (mut child, mut pg_guard) =
        crate::tools::process_guard::spawn_std_command_in_job_suspended(&mut cmd)
            .map_err(|e| TelemetryError::ToolFailed("spawn".into(), e.to_string()))?;

    fn pipe_reader<R: std::io::Read + Send + 'static>(
        pipe: R,
    ) -> (
        std::sync::mpsc::Receiver<Option<Vec<u8>>>,
        std::thread::JoinHandle<()>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(pipe);
            let mut chunk = [0_u8; 8192];
            loop {
                match std::io::Read::read(&mut reader, &mut chunk) {
                    Ok(0) | Err(_) => {
                        let _ = tx.send(None);
                        break;
                    }
                    Ok(n) => {
                        if tx.send(Some(chunk[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        (rx, handle)
    }

    fn drain_available(
        rx: &std::sync::mpsc::Receiver<Option<Vec<u8>>>,
        output: &mut Vec<u8>,
        done: &mut bool,
    ) {
        while !*done {
            match rx.try_recv() {
                Ok(Some(chunk)) => output.extend_from_slice(&chunk),
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => *done = true,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
    }

    let (stdout_rx, stdout_handle) = pipe_reader(child.stdout.take().expect("stdout piped"));
    let (stderr_rx, stderr_handle) = pipe_reader(child.stderr.take().expect("stderr piped"));

    let started = std::time::Instant::now();
    let deadline = started + timeout;
    let poll_interval = Duration::from_millis(25);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut stdout_done = false;
    let mut stderr_done = false;
    let mut child_exited = false;
    #[cfg(unix)]
    let status_before_reap: Option<std::process::ExitStatus> = None;
    #[cfg(not(unix))]
    let mut status_before_reap = None;

    loop {
        drain_available(&stdout_rx, &mut stdout, &mut stdout_done);
        drain_available(&stderr_rx, &mut stderr, &mut stderr_done);

        if !child_exited {
            #[cfg(unix)]
            match crate::tools::process_guard::process_has_exited_without_reaping(child.id()) {
                Ok(exited) => child_exited = exited,
                Err(error) => {
                    // Only signal the numeric process group while `try_wait`
                    // confirms the leader is still our unreaped child.
                    match child.try_wait() {
                        Ok(None) => {
                            pg_guard.kill();
                            kill_telemetry_group(&mut child);
                            let _ = child.wait();
                        }
                        Ok(Some(_)) | Err(_) => {
                            pg_guard.disarm();
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                    }
                    return Err(TelemetryError::ToolFailed("wait".into(), error.to_string()));
                }
            }
            #[cfg(not(unix))]
            match child.try_wait() {
                Ok(Some(status)) => {
                    status_before_reap = Some(status);
                    child_exited = true;
                }
                Ok(None) => {}
                Err(error) => {
                    pg_guard.kill();
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(TelemetryError::ToolFailed("wait".into(), error.to_string()));
                }
            }
        }

        if child_exited && stdout_done && stderr_done {
            let lingering_job =
                pg_guard.has_active_job_processes_after_grace(Duration::from_millis(150));
            // Stop any Unix process-group descendants that detached both output streams
            // while the zombie leader still pins the pgid, or fail closed if the Windows
            // Job Object still has active descendants / unverified accounting.
            force_kill_telemetry_group_while_unreaped(&child);
            if lingering_job {
                let _ = pg_guard.kill_and_wait_bounded(Duration::from_secs(1));
                pg_guard.kill();
                if status_before_reap.is_none() {
                    let _ = child.wait();
                }
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(TelemetryError::ToolFailed(
                    "containment".into(),
                    "command left lingering descendant processes or unverified job accounting after exit; process tree terminated".into(),
                ));
            }
            let status = match status_before_reap {
                Some(status) => status,
                None => child
                    .wait()
                    .map_err(|e| TelemetryError::ToolFailed("wait".into(), e.to_string()))?,
            };
            pg_guard.disarm();
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Ok(std::process::Output {
                status,
                stdout,
                stderr,
            });
        }

        if std::time::Instant::now() >= deadline {
            // The Unix leader remains unreaped even when it exited before a
            // descendant closed an inherited pipe, and `pg_guard` pins the
            // Windows Job Object, so this termination cannot hit a recycled pid.
            pg_guard.kill();
            kill_telemetry_group(&mut child);
            if status_before_reap.is_none() {
                let _ = child.wait();
            }

            // Do not join unboundedly: a setsid descendant may have escaped
            // the process group while retaining either pipe.
            let drain_deadline = std::time::Instant::now() + Duration::from_millis(500);
            while (!stdout_done || !stderr_done) && std::time::Instant::now() < drain_deadline {
                drain_available(&stdout_rx, &mut stdout, &mut stdout_done);
                drain_available(&stderr_rx, &mut stderr, &mut stderr_done);
                std::thread::sleep(Duration::from_millis(10));
            }
            if stdout_done {
                let _ = stdout_handle.join();
            }
            if stderr_done {
                let _ = stderr_handle.join();
            }
            return Err(TelemetryError::ToolFailed(
                "timeout".into(),
                format!("command timed out after {}s", timeout.as_secs()),
            ));
        }

        std::thread::sleep(
            deadline
                .saturating_duration_since(std::time::Instant::now())
                .min(poll_interval),
        );
    }
}

fn kill_telemetry_group(child: &mut std::process::Child) {
    force_kill_telemetry_group_while_unreaped(child);
    let _ = child.kill();
}

fn force_kill_telemetry_group_while_unreaped(child: &std::process::Child) {
    #[cfg(unix)]
    if let Ok(raw) = i32::try_from(child.id()) {
        if raw > 1 {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(raw),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
    }
    #[cfg(not(unix))]
    let _ = child;
}

/// Build the cargo invocation for telemetry capture with a SANITIZED
/// environment (see `safety::process_env`): telemetry runs `cargo` against
/// project-controlled benchmarks/tests, and an unsanitized child would
/// inherit every credential on the box.
fn cargo_telemetry_command(repo_root: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(crate::tools::cargo::cargo_program());
    crate::safety::process_env::sanitize_std_command_env_preserve(&mut cmd, &[]);
    crate::safety::process_env::pin_std_rustup_toolchain(&mut cmd);
    cmd.current_dir(repo_root);
    // Isolate target directory so telemetry builds do not conflict with or dirty user's target/
    let target_dir = repo_root.join("target").join("evolve-telemetry");
    cmd.env("CARGO_TARGET_DIR", target_dir);
    cmd
}

fn capture_cpu_hotspots(
    repo_root: &Path,
    bench_name: &str,
) -> Result<Vec<CpuHotspot>, TelemetryError> {
    // Run cargo flamegraph in isolated target dir and parse folded stacks
    let flamegraph_path = repo_root
        .join("target")
        .join("evolve-telemetry")
        .join("flamegraph.folded");
    if let Some(parent) = flamegraph_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let mut cmd = cargo_telemetry_command(repo_root);
    cmd.args([
        "flamegraph",
        "--bench",
        bench_name,
        "--output",
        flamegraph_path.to_str().unwrap_or("/dev/null"),
        "--",
        "--bench",
    ]);

    // Enforce 60-second timeout. If flamegraph is not installed, fails, or times out,
    // gracefully fall back to empty hotspots rather than failing or hanging.
    match run_command_with_timeout(cmd, Duration::from_secs(60)) {
        Ok(output) if output.status.success() && flamegraph_path.exists() => {
            parse_folded_stacks(&flamegraph_path)
        }
        _ => {
            // Fallback: tool missing, timed out, or benchmark failed
            Ok(vec![])
        }
    }
}

fn parse_folded_stacks(path: &Path) -> Result<Vec<CpuHotspot>, TelemetryError> {
    let content = crate::tools::file::read_to_string_capped(path, 128 * 1024 * 1024)
        .map_err(|e| TelemetryError::ParseFailed(e.to_string()))?;

    let mut function_samples: HashMap<String, u64> = HashMap::new();
    let mut total_samples: u64 = 0;

    for line in content.lines() {
        if let Some((stack, count_str)) = line.rsplit_once(' ') {
            if let Ok(count) = count_str.parse::<u64>() {
                total_samples += count;
                // Get the leaf function (last in the stack)
                if let Some(leaf) = stack.split(';').next_back() {
                    *function_samples.entry(leaf.to_string()).or_default() += count;
                }
            }
        }
    }

    let mut hotspots: Vec<CpuHotspot> = function_samples
        .into_iter()
        .map(|(func, samples)| {
            let cpu_percent = if total_samples > 0 {
                (samples as f64 / total_samples as f64) * 100.0
            } else {
                0.0
            };
            CpuHotspot {
                function: func,
                file: String::new(), // Would need DWARF info for this
                line: 0,
                cpu_percent,
                call_count: samples,
                avg_duration_us: 0.0, // Not available from sampling
            }
        })
        .collect();

    hotspots.sort_by(|a, b| {
        b.cpu_percent
            .partial_cmp(&a.cpu_percent)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(hotspots)
}

fn capture_allocation_profile(
    repo_root: &Path,
    _bench_name: &str,
) -> Result<Vec<AllocationHotspot>, TelemetryError> {
    // Look for DHAT output produced by running the benchmark
    // under `dhat` (e.g. `cargo bench --features dhat`).
    if let Some(hotspots) = try_parse_dhat_output(repo_root)? {
        return Ok(hotspots);
    }

    // No allocation data available — nothing was profiled.
    Ok(vec![])
}

// ---------------------------------------------------------------------------
// DHAT output parsing
// ---------------------------------------------------------------------------

/// Attempt to read and parse a DHAT JSON profile from the repository.
/// DHAT writes files like `dhat-heap.json` or `dhat.out` when the program
/// is run under the `dhat` heap profiler.
fn try_parse_dhat_output(
    repo_root: &Path,
) -> Result<Option<Vec<AllocationHotspot>>, TelemetryError> {
    // Common DHAT output locations
    let candidates = [
        repo_root.join("dhat.out"),
        repo_root.join("dhat-heap.json"),
        repo_root.join("target").join("dhat.out"),
        repo_root.join("target").join("dhat-heap.json"),
    ];

    for path in &candidates {
        if path.exists() {
            if let Ok(content) = crate::tools::file::read_to_string_capped(path, 128 * 1024 * 1024)
            {
                if let Some(hotspots) = parse_dhat_json(&content) {
                    return Ok(Some(hotspots));
                }
            }
        }
    }

    Ok(None)
}

/// Parse a DHAT JSON profile into allocation hotspots.
///
/// DHAT's JSON format includes a `"heap_stats"` object and a `"alloc_fns"`
/// array. We extract per-function allocation counts and byte totals.
fn parse_dhat_json(content: &str) -> Option<Vec<AllocationHotspot>> {
    // DHAT JSON is a single object. We do a lightweight parse without
    // pulling in a JSON dependency — extract fields via simple string search.
    let mut hotspots = Vec::new();

    // Look for the "alloc_fns" array entries of the form:
    // { "fns": [{ "n": <count>, "tb": <total_bytes>, "pb": <peak_bytes>, ... }] }
    // Each function block is a JSON object with descriptive fields.
    for line in content.lines() {
        let trimmed = line.trim();
        // DHAT groups entries; we look for lines containing allocation
        // function names and extract numeric fields heuristically.
        if let Some(func) = extract_json_string_field(trimmed, "desc") {
            let blocks_measured = extract_json_uint_field(trimmed, "n");
            let total_bytes_measured = extract_json_uint_field(trimmed, "tb");
            let peak_bytes_measured = extract_json_uint_field(trimmed, "pb");
            let allocs = blocks_measured.unwrap_or(0);
            let total_bytes = total_bytes_measured.unwrap_or(0);
            let peak_bytes = peak_bytes_measured.unwrap_or(0);

            if allocs > 0 || total_bytes > 0 || peak_bytes > 0 {
                hotspots.push(AllocationHotspot {
                    function: func,
                    allocs_per_call: allocs,
                    total_bytes,
                    peak_live_bytes: peak_bytes,
                    blocks_measured,
                    total_bytes_measured,
                    peak_bytes_measured,
                });
            }
        }
    }

    if hotspots.is_empty() {
        None
    } else {
        // Sort by total bytes descending
        hotspots.sort_by_key(|b| std::cmp::Reverse(b.total_bytes));
        Some(hotspots)
    }
}

fn extract_json_string_field(line: &str, field: &str) -> Option<String> {
    let needle = format!("\"{}\"", field);
    let idx = line.find(&needle)?;
    let rest = &line[idx + needle.len()..];
    let colon = rest.find(':')?;
    let after = &rest[colon + 1..];
    let quote_start = after.find('"')?;
    let value_start = &after[quote_start + 1..];
    let quote_end = value_start.find('"')?;
    Some(value_start[..quote_end].to_string())
}

fn extract_json_uint_field(line: &str, field: &str) -> Option<u64> {
    let needle = format!("\"{}\"", field);
    let idx = line.find(&needle)?;
    let rest = &line[idx + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let end = after
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after.len());
    after[..end].parse::<u64>().ok()
}

fn capture_benchmark_deltas(repo_root: &Path) -> Result<Vec<BenchmarkDelta>, TelemetryError> {
    // Criterion stores baselines in target/criterion/
    let criterion_dir = repo_root.join("target").join("criterion");
    if !criterion_dir.exists() {
        return Ok(vec![]);
    }

    let mut deltas = Vec::new();

    // Walk criterion output directories
    if let Ok(entries) = std::fs::read_dir(&criterion_dir) {
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let estimates = entry.path().join("new").join("estimates.json");
                let baseline = entry.path().join("base").join("estimates.json");

                if estimates.exists() && baseline.exists() {
                    if let (Ok(new_val), Ok(base_val)) = (
                        parse_criterion_estimate(&estimates),
                        parse_criterion_estimate(&baseline),
                    ) {
                        let delta_measured =
                            base_val.is_finite() && new_val.is_finite() && base_val.abs() > 1e-9;
                        let delta_pct = if delta_measured {
                            ((new_val - base_val) / base_val) * 100.0
                        } else {
                            f64::NAN
                        };
                        deltas.push(BenchmarkDelta {
                            name: entry.file_name().to_string_lossy().to_string(),
                            baseline_ms: base_val,
                            current_ms: new_val,
                            delta_percent: delta_pct,
                            delta_percent_measured: delta_measured,
                        });
                    }
                }
            }
        }
    }

    deltas.sort_by(|a, b| {
        let a_measured = a.delta_percent_measured && a.delta_percent.is_finite();
        let b_measured = b.delta_percent_measured && b.delta_percent.is_finite();
        match (a_measured, b_measured) {
            (true, true) => b
                .delta_percent
                .abs()
                .partial_cmp(&a.delta_percent.abs())
                .unwrap_or(std::cmp::Ordering::Equal),
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            (false, false) => a.name.cmp(&b.name),
        }
    });
    Ok(deltas)
}

fn parse_criterion_estimate(path: &Path) -> Result<f64, TelemetryError> {
    let content =
        crate::tools::file::read_to_string_capped(path, crate::tools::file::MAX_SOURCE_READ_SIZE)
            .map_err(|e| TelemetryError::ParseFailed(e.to_string()))?;
    let json: serde_json::Value =
        serde_json::from_str(&content).map_err(|e| TelemetryError::ParseFailed(e.to_string()))?;

    // Criterion stores mean estimate in nanoseconds
    json["mean"]["point_estimate"]
        .as_f64()
        .map(|ns| ns / 1_000_000.0) // Convert to ms
        .ok_or_else(|| TelemetryError::ParseFailed("No mean estimate found".into()))
}

fn capture_test_summary(repo_root: &Path) -> Result<Option<TestSummary>, TelemetryError> {
    let start = std::time::Instant::now();

    let mut cmd = cargo_telemetry_command(repo_root);
    cmd.args(["test", "--no-fail-fast", "--lib", "--", "--nocapture"]);

    let output = match run_command_with_timeout(cmd, Duration::from_secs(60)) {
        Ok(output) => output,
        Err(_) => return Ok(None),
    };

    let duration = start.elapsed();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");

    Ok(parse_cargo_test_command_output(
        output.status.success(),
        &combined,
        duration,
    ))
}

pub(crate) fn parse_cargo_test_command_output(
    exit_success: bool,
    output: &str,
    duration: Duration,
) -> Option<TestSummary> {
    let summary = parse_cargo_test_output(output, duration)?;
    if !exit_success && summary.failed == 0 {
        return None;
    }
    Some(summary)
}

fn parse_strict_libtest_summary_line(rest: &str) -> Option<(usize, usize, usize)> {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let mut passed = None;
    let mut failed = None;
    let mut ignored = 0usize;
    for (idx, raw) in words.iter().enumerate() {
        match raw.trim_end_matches([';', ',', '.']) {
            "passed" => {
                let n = idx
                    .checked_sub(1)
                    .and_then(|prev| words[prev].parse::<usize>().ok())?;
                passed = Some(n);
            }
            "failed" => {
                let n = idx
                    .checked_sub(1)
                    .and_then(|prev| words[prev].parse::<usize>().ok())?;
                failed = Some(n);
            }
            "ignored" => {
                let n = idx
                    .checked_sub(1)
                    .and_then(|prev| words[prev].parse::<usize>().ok())?;
                ignored = n;
            }
            _ => {}
        }
    }
    Some((passed?, failed?, ignored))
}

pub(crate) fn parse_cargo_test_output(output: &str, duration: Duration) -> Option<TestSummary> {
    let mut total_passed = 0usize;
    let mut total_failed = 0usize;
    let mut total_ignored = 0usize;
    let mut found_summary = false;

    // Standard libtest prints:
    // "test result: ok. 42 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 1.23s"
    // "test result: FAILED. 40 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.23s"
    // Any `test result:` line missing valid numeric `passed` or `failed` counts invalidates
    // the suite totals so partial/truncated runs are never reported as complete counts.
    for line in output.lines() {
        if let Some(idx) = line.find("test result:") {
            let rest = &line[idx + "test result:".len()..];
            let (passed, failed, ignored) = parse_strict_libtest_summary_line(rest)?;
            found_summary = true;
            total_passed = total_passed.saturating_add(passed);
            total_failed = total_failed.saturating_add(failed);
            total_ignored = total_ignored.saturating_add(ignored);
        }
    }

    if found_summary {
        Some(TestSummary {
            total: total_passed
                .saturating_add(total_failed)
                .saturating_add(total_ignored),
            passed: total_passed,
            failed: total_failed,
            ignored: total_ignored,
            duration,
        })
    } else {
        None
    }
}

pub enum TelemetryError {
    ToolFailed(String, String),
    ParseFailed(String),
}

impl std::fmt::Debug for TelemetryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ToolFailed(tool, msg) => f
                .debug_tuple("ToolFailed")
                .field(&redact_and_bound_preview(tool, 120))
                .field(&redact_and_bound_preview(msg, 320))
                .finish(),
            Self::ParseFailed(msg) => f
                .debug_tuple("ParseFailed")
                .field(&redact_and_bound_preview(msg, 320))
                .finish(),
        }
    }
}

impl std::fmt::Display for TelemetryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ToolFailed(tool, msg) => write!(
                f,
                "{} failed: {}",
                redact_and_bound_preview(tool, 120),
                redact_and_bound_preview(msg, 320)
            ),
            Self::ParseFailed(msg) => {
                write!(f, "Parse failed: {}", redact_and_bound_preview(msg, 320))
            }
        }
    }
}

impl std::error::Error for TelemetryError {}

#[cfg(test)]
#[path = "../../tests/unit/evolution/telemetry/telemetry_test.rs"]
mod tests;

#[cfg(test)]
mod strict_summary_tests {
    use super::*;

    #[test]
    fn parse_cargo_test_output_rejects_partial_or_malformed_test_result_lines() {
        assert!(parse_cargo_test_output(
            "test result: ok. 10 passed;\n",
            Duration::from_millis(25),
        )
        .is_none());

        assert!(parse_cargo_test_output(
            "test result: ok. 10 passed; 0 failed; 0 ignored\ntest result: truncated\n",
            Duration::from_millis(25),
        )
        .is_none());

        assert!(parse_cargo_test_output(
            "test result: ok. 10 passed; 0 failed; oops ignored\n",
            Duration::from_millis(25),
        )
        .is_none());

        let ok = parse_cargo_test_output(
            "test result: ok. 10 passed; 0 failed; 1 ignored\ntest result: FAILED. 3 passed; 2 failed; 0 ignored\n",
            Duration::from_millis(50),
        )
        .expect("complete multi-binary libtest output");
        assert_eq!((ok.passed, ok.failed, ok.ignored, ok.total), (13, 2, 1, 16));
    }

    #[test]
    fn nonzero_cargo_test_exit_with_zero_failed_summary_never_claims_all_passed() {
        let mixed_compile_failure = concat!(
            "running 12 tests\n",
            "test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n",
            "error[E0425]: cannot find value `broken` in this scope\n",
        );
        assert!(parse_cargo_test_command_output(
            false,
            mixed_compile_failure,
            Duration::from_millis(80),
        )
        .is_none());

        let failing_run = "test result: FAILED. 10 passed; 2 failed; 0 ignored; 0 measured\n";
        let kept = parse_cargo_test_command_output(false, failing_run, Duration::from_millis(100))
            .expect("non-zero exit with explicit failed > 0 retains failure counts");
        assert_eq!((kept.passed, kept.failed, kept.total), (10, 2, 12));
    }

    #[test]
    fn to_agent_prompt_omits_unmeasured_file_line_calls_and_duration_for_folded_stacks() {
        let temp = tempfile::tempdir().unwrap();
        let folded_path = temp.path().join("profile.folded");
        std::fs::write(&folded_path, "main;parse_frame 75\nmain;hash_block 25\n").unwrap();

        let hotspots = parse_folded_stacks(&folded_path).unwrap();
        let snapshot = TelemetrySnapshot {
            hotspots,
            allocations: vec![],
            benchmark_deltas: vec![],
            test_summary: None,
        };
        let prompt = to_agent_prompt(&snapshot);

        assert!(
            prompt.contains("1. `parse_frame` — 75.0% of stack samples (75 samples)"),
            "expected honest folded-stack sample share without file:line/calls/avg_duration, got:\n{prompt}"
        );
        assert!(
            prompt.contains("2. `hash_block` — 25.0% of stack samples (25 samples)"),
            "got:\n{prompt}"
        );
        assert!(
            !prompt.contains(":0"),
            "must never render fake :0 line: {prompt}"
        );
        assert!(
            !prompt.contains(" calls"),
            "must never present stack sample counts as call counts: {prompt}"
        );
        assert!(
            !prompt.contains("0.0µs"),
            "must never render unmeasured 0.0µs avg duration: {prompt}"
        );
        assert!(
            !prompt.contains(" in `"),
            "must omit empty DWARF file location when unmeasured: {prompt}"
        );
    }

    #[test]
    fn parse_dhat_json_and_to_agent_prompt_omit_missing_fields_and_never_render_allocs_per_call() {
        let dhat = concat!(
            "{ \"desc\": \"only_tb_fn\", \"tb\": 20480 }\n",
            "{ \"desc\": \"blocks_and_peak_fn\", \"n\": 42, \"pb\": 4096 }\n",
            "{ \"desc\": \"full_dhat_fn\", \"n\": 15, \"tb\": 10240, \"pb\": 2048 }\n",
        );
        let allocations = parse_dhat_json(dhat).expect("valid DHAT lines");
        assert_eq!(allocations.len(), 3);
        assert_eq!(allocations[0].function, "only_tb_fn");
        assert_eq!(allocations[0].blocks_measured, None);
        assert_eq!(allocations[0].total_bytes_measured, Some(20480));
        assert_eq!(allocations[0].peak_bytes_measured, None);

        let snapshot = TelemetrySnapshot {
            hotspots: vec![],
            allocations,
            benchmark_deltas: vec![],
            test_summary: None,
        };
        let prompt = to_agent_prompt(&snapshot);

        assert!(
            !prompt.contains("allocs/call"),
            "DHAT block count must never be rendered as allocs/call: {prompt}"
        );
        assert!(
            prompt.contains("- `only_tb_fn`: 20.0 KB total\n"),
            "missing n and pb must be omitted instead of fake 0s: {prompt}"
        );
        assert!(
            prompt.contains("- `blocks_and_peak_fn`: 42 allocations, 4.0 KB peak live\n"),
            "missing tb must be omitted while n and pb render honestly: {prompt}"
        );
        assert!(
            prompt.contains("- `full_dhat_fn`: 15 allocations, 10.0 KB total, 2.0 KB peak live\n"),
            "got:\n{prompt}"
        );
    }

    #[test]
    fn capture_benchmark_deltas_marks_zero_baseline_unmeasured_instead_of_zero_percent_stable() {
        let temp = tempfile::tempdir().unwrap();
        let zero_bench_dir = temp.path().join("target/criterion/zero_base_bench");
        std::fs::create_dir_all(zero_bench_dir.join("base")).unwrap();
        std::fs::create_dir_all(zero_bench_dir.join("new")).unwrap();
        std::fs::write(
            zero_bench_dir.join("base/estimates.json"),
            r#"{"mean":{"point_estimate":0.0}}"#,
        )
        .unwrap();
        std::fs::write(
            zero_bench_dir.join("new/estimates.json"),
            r#"{"mean":{"point_estimate":1250000.0}}"#,
        )
        .unwrap();

        let real_bench_dir = temp.path().join("target/criterion/real_base_bench");
        std::fs::create_dir_all(real_bench_dir.join("base")).unwrap();
        std::fs::create_dir_all(real_bench_dir.join("new")).unwrap();
        std::fs::write(
            real_bench_dir.join("base/estimates.json"),
            r#"{"mean":{"point_estimate":1000000.0}}"#,
        )
        .unwrap();
        std::fs::write(
            real_bench_dir.join("new/estimates.json"),
            r#"{"mean":{"point_estimate":1100000.0}}"#,
        )
        .unwrap();

        let deltas = capture_benchmark_deltas(temp.path()).unwrap();
        assert_eq!(deltas.len(), 2);

        let zero_delta = deltas
            .iter()
            .find(|d| d.name == "zero_base_bench")
            .expect("zero_base_bench present");
        assert!(!zero_delta.delta_percent_measured);
        assert!(
            zero_delta.delta_percent.is_nan(),
            "zero baseline must not invent delta_percent = 0.0: got {}",
            zero_delta.delta_percent
        );

        let snapshot = TelemetrySnapshot {
            hotspots: vec![],
            allocations: vec![],
            benchmark_deltas: deltas,
            test_summary: None,
        };
        let prompt = to_agent_prompt(&snapshot);
        assert!(
            prompt.contains(
                "- `zero_base_bench`: 0.00ms → 1.25ms (baseline ~0ms; % delta unmeasured)"
            ),
            "expected honest unmeasured zero-baseline delta line, got:\n{prompt}"
        );
        assert!(
            !prompt.contains("0.0% STABLE"),
            "zero baseline must never claim 0.0% STABLE: {prompt}"
        );
        assert!(
            prompt.contains("🔴 `real_base_bench`: 10.0% SLOWER (1.00ms → 1.10ms)"),
            "measured baseline must still render directional percentage: {prompt}"
        );
    }

    #[test]
    fn evolution_telemetry_scrubs_endpoint_urls_prompts_and_errors() {
        let scrubbed = scrub_endpoint_url(
            "https://user:secret@host.example:8443/v1?api_key=xyz&token=secret123&model=qwen",
        );
        assert!(!scrubbed.contains("user:secret"), "{scrubbed}");
        assert!(!scrubbed.contains("secret@"), "{scrubbed}");
        assert!(!scrubbed.contains("api_key=xyz"), "{scrubbed}");
        assert!(!scrubbed.contains("secret123"), "{scrubbed}");
        assert!(scrubbed.contains("host.example:8443/v1"), "{scrubbed}");
        assert!(scrubbed.contains("model=qwen"), "{scrubbed}");
        assert!(scrubbed.contains("[REDACTED]"), "{scrubbed}");

        let snapshot = TelemetrySnapshot {
            hotspots: vec![CpuHotspot {
                function: "fetch https://user:secret@host/v1?api_key=xyz --token=secret123".into(),
                file: "src/client.rs?key=topsecret".into(),
                line: 12,
                cpu_percent: 50.0,
                call_count: 10,
                avg_duration_us: 0.0,
            }],
            allocations: vec![AllocationHotspot {
                function: "auth Bearer secret_bearer_tok sk-1234567890abcdef".into(),
                allocs_per_call: 5,
                total_bytes: 1024,
                peak_live_bytes: 512,
                blocks_measured: Some(5),
                total_bytes_measured: Some(1024),
                peak_bytes_measured: Some(512),
            }],
            benchmark_deltas: vec![BenchmarkDelta {
                name: format!("bench_ghp_1234567890abcdef_{}", "🔥".repeat(300)),
                baseline_ms: 1.0,
                current_ms: 1.1,
                delta_percent: 10.0,
                delta_percent_measured: true,
            }],
            test_summary: None,
        };
        let prompt = to_agent_prompt(&snapshot);
        for leaked in [
            "user:secret",
            "api_key=xyz",
            "secret123",
            "secret_bearer_tok",
            "1234567890abcdef",
        ] {
            assert!(
                !prompt.contains(leaked),
                "prompt leaked `{leaked}`:\n{prompt}"
            );
        }
        assert!(prompt.contains("[REDACTED]"), "{prompt}");
        assert!(prompt.contains("…[truncated]"), "{prompt}");

        let err = TelemetryError::ToolFailed(
            "curl --token=secret123".into(),
            "https://user:secret@host/v1?api_key=xyz Bearer tok_999".into(),
        );
        let err_str = err.to_string();
        for leaked in ["secret123", "user:secret", "api_key=xyz", "tok_999"] {
            assert!(
                !err_str.contains(leaked),
                "error leaked `{leaked}`: {err_str}"
            );
        }
        assert!(err_str.contains("[REDACTED]"), "{err_str}");
        let err_dbg = format!("{err:?}");
        for leaked in ["secret123", "user:secret", "api_key=xyz", "tok_999"] {
            assert!(
                !err_dbg.contains(leaked),
                "TelemetryError Debug leaked `{leaked}`: {err_dbg}"
            );
        }

        let start_event = serde_json::json!({
            "event": "run_start",
            "run_id": "evo_001",
            "endpoint": "https://admin:evo_pw_111@llm.example:8443/v1?api_key=evo_key_222&token=evo_tok_333",
            "model": "qwen --api-key=evo_model_sec_444",
            "model_args": ["--token", "evo_split_tok_555", "-H", "Authorization: Bearer evo_bearer_666"],
            "env": {
                "RUST_LOG": "info",
                "SELFWARE_API_KEY": "sk-evo-1234567890abcdef",
                "HF_TOKEN": "hf_AbCdEfGhIjKlMnOpQr777"
            },
            "config": "api_key=evo_cfg_secret_888999000111222333",
            "error": "auth failed with Cookie: sid=evo_cookie_999"
        });
        let safe_event = sanitize_evolution_telemetry_event(&start_event);
        assert_eq!(safe_event["env"]["RUST_LOG"], "info");
        let safe_json = safe_event.to_string();
        for leaked in [
            "evo_pw_111",
            "evo_key_222",
            "evo_tok_333",
            "evo_model_sec_444",
            "evo_split_tok_555",
            "evo_bearer_666",
            "1234567890abcdef",
            "hf_AbCdEfGhIjKlMnOpQr777",
            "evo_cfg_secret_888999000111222333",
            "evo_cookie_999",
        ] {
            assert!(
                !safe_json.contains(leaked),
                "evolution run_start event leaked `{leaked}`: {safe_json}"
            );
        }

        // Verify the actual disk + subscriber sink (`record_evolution_event_to_path` /
        // `append_evolution_event`) scrubs secrets BEFORE serializing to disk or subscribers
        // and surfaces persistence errors explicitly when the target path is invalid.
        let dir = tempfile::tempdir().unwrap();
        let mut subscriber_events = Vec::new();
        let log_path = dir.path().join(EVOLUTION_EVENT_LOG_FILENAME);
        let nested_event = serde_json::json!({
            "event": "start",
            "run_id": "run_sink_001",
            "endpoint": "https://user:sink_pw_1@llm.local:8443/v1?api_key=sink_key_2",
            "nested": {
                "upstream_endpoint": "https://u:sink_pw_3@up.local/v1?token=sink_tok_4",
                "command_args": ["--api-key", "sink_arg_5"]
            },
            "reason": "Bearer sink_bearer_6"
        });
        record_evolution_event_to_path(&log_path, &nested_event, |ev| {
            subscriber_events.push(ev.clone());
        })
        .unwrap();
        assert_eq!(subscriber_events.len(), 1);
        let persisted = std::fs::read_to_string(&log_path).unwrap();
        let subscriber_str = subscriber_events[0].to_string();
        for secret in [
            "sink_pw_1",
            "sink_key_2",
            "sink_pw_3",
            "sink_tok_4",
            "sink_arg_5",
            "sink_bearer_6",
        ] {
            assert!(
                !persisted.contains(secret),
                "persisted .evolution-log.jsonl leaked `{secret}`: {persisted}"
            );
            assert!(
                !subscriber_str.contains(secret),
                "in-memory subscriber event leaked `{secret}`: {subscriber_str}"
            );
        }

        // Replace `.evolution-log.jsonl` with a directory: `append_evolution_event` must return `Err`.
        std::fs::remove_file(&log_path).unwrap();
        std::fs::create_dir(&log_path).unwrap();
        assert!(
            append_evolution_event(dir.path(), &nested_event).is_err(),
            "append_evolution_event must propagate persistence errors instead of swallowing them"
        );

        // Regression (Audit-02 #6): adjacent boolean CLI flag before `--api-key` + PGP PEM with interior `"`.
        let tricky_event = serde_json::json!({
            "event": "run_start",
            "command_args": ["--auth", "--api-key", "evo_adjacent_flag_secret"],
            "detail": "-----BEGIN PGP PRIVATE KEY BLOCK-----\nComment: \"prod\"\nlQdGBGZSecretPgpBody123==\n-----END PGP PRIVATE KEY BLOCK----- trailing_ok"
        });
        let safe_tricky = sanitize_evolution_telemetry_event(&tricky_event);
        assert_eq!(
            safe_tricky["command_args"],
            serde_json::json!(["--auth", "--api-key", "[REDACTED]"])
        );
        let safe_tricky_str = safe_tricky.to_string();
        assert!(
            !safe_tricky_str.contains("evo_adjacent_flag_secret"),
            "{safe_tricky_str}"
        );
        assert!(
            !safe_tricky_str.contains("SecretPgpBody123"),
            "{safe_tricky_str}"
        );
        assert!(safe_tricky_str.contains("trailing_ok"), "{safe_tricky_str}");
    }
}
