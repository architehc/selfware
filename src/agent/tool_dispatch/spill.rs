use crate::agent::scratch_dir::ScratchDir;
use serde_json::Value;
use tracing::warn;

/// A tool execution was halted before it returned a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolHalt {
    /// The per-tool deadline (`step_timeout_secs`) elapsed.
    TimedOut,
    /// The agent's cancel token was set (ESC / abort) mid-execution.
    Cancelled,
}

/// What a halt (timeout or cancel) of `tool_name` may already have done,
/// appended to the halt message. Dropping the tool's future kills its process
/// group, but a side effect can land before the kill: a halted mutating tool
/// must not read as "nothing happened". Each note says what to check; the
/// container notes promise a drain only because `container_run` and
/// `compose_up` register their resource BEFORE spawning (see
/// `crate::resources`).
pub(crate) fn halt_side_effect_note(tool_name: &str) -> &'static str {
    match tool_name {
        "git_push" => {
            " — its processes were stopped, but the remote may already have received the push: \
             check `git ls-remote <remote> refs/heads/<branch>` before retrying."
        }
        "git_commit" | "git_checkpoint" => {
            " — its processes were stopped, but the commit (and any hooks) may already have \
             run: check `git log -1` and `git status` before retrying."
        }
        "enter_worktree" => {
            " — its processes were stopped, but the worktree may already exist: check \
             `git worktree list` before retrying."
        }
        "patch_apply" => {
            " — its processes were stopped, but the patch may already be applied: check \
             `git diff` before retrying."
        }
        "npm_install" | "yarn_install" => {
            " — its processes were stopped, but the install may have partially changed \
             node_modules and package.json / the lockfile: check `git status` and \
             `npm ls` before retrying."
        }
        "pip_install" => {
            " — its processes were stopped, but some packages may already be installed: \
             check `pip list` before retrying."
        }
        "npm_run" | "shell_exec" => {
            " — its process group was killed, but whatever the command already did (files \
             written, services called) remains: check before re-running."
        }
        "container_run" => {
            " — the runtime CLI was killed, but the container may already have been created \
             and still be running. It is recorded (by its selfware.run label) and will be \
             stopped and removed when the task ends (at session end outside a task); see \
             `selfware resources`."
        }
        "compose_up" => {
            " — compose was killed, but some services may already be running. The project \
             is recorded and `compose down` runs for it when the task ends (at session end \
             outside a task); see `selfware resources`."
        }
        "container_stop" | "container_remove" | "compose_down" | "process_stop"
        | "process_restart" => {
            " — its processes were stopped, but the action may already have taken effect: \
             check the current state before retrying."
        }
        "file_delete" => " — the file may already have been deleted: check before retrying.",
        "file_write" | "file_edit" | "file_multi_edit" | "file_fim_edit" => {
            " — each file is replaced atomically, but the change may already have been made: \
             re-read the file(s) before retrying."
        }
        "http_request" => {
            " — the request may already have reached the server: check before re-sending a \
             non-idempotent request."
        }
        _ => "",
    }
}

/// Race a tool-execution future against the per-tool deadline AND the agent's
/// cancel token. Returns the tool's own `Result` when it finishes first, or a
/// [`ToolHalt`] when the deadline elapses or cancellation is observed. The
/// cancel token is polled every 50ms so an in-flight tool is interrupted
/// promptly instead of blocking up to `timeout`.
pub(crate) async fn run_tool_bounded<F>(
    fut: F,
    timeout: std::time::Duration,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::result::Result<anyhow::Result<serde_json::Value>, ToolHalt>
where
    F: std::future::Future<Output = anyhow::Result<serde_json::Value>>,
{
    use std::sync::atomic::Ordering;
    // Fast path: already cancelled before we start.
    if cancel.load(Ordering::Relaxed) || crate::is_shutdown_requested() {
        return Err(ToolHalt::Cancelled);
    }
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(fut);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            r = &mut fut => return Ok(r),
            _ = &mut deadline => return Err(ToolHalt::TimedOut),
            _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {
                if cancel.load(Ordering::Relaxed) || crate::is_shutdown_requested() {
                    return Err(ToolHalt::Cancelled);
                }
            }
        }
    }
}

pub(crate) const TOOL_CONFIRM_ARGS_PREVIEW_CHARS: usize = 240;
/// Char budget for the last-attempt error quoted in the retry-suppression
/// message. Truncation is TAIL-preserving (see `truncate_chars_tail`): the
/// actionable part of an error — missing field, line/column, blocked
/// pattern — sits at the end, so the head is what gets cut.
pub(crate) const RETRY_SUPPRESSION_ERROR_PREVIEW_CHARS: usize = 300;
/// Char budget for the retry-suppression message BODY (everything after the
/// policy-envelope marker line). If the assembled body exceeds this, the
/// quoted error is shrunk first — the failure category and suggested_fix
/// lines are the actionable part and are never cut.
pub(crate) const RETRY_SUPPRESSED_BODY_BUDGET_CHARS: usize = 500;
pub(crate) const FAILED_TOOL_ATTEMPT_WINDOW_SIZE: usize = 16;

/// Fallback/default maximum tokens allowed for a single tool result before it
/// gets summarized. Prefer [`max_tool_result_tokens`] so budgets scale with
/// `max_context_tokens`.
#[allow(dead_code)]
pub(crate) const MAX_TOOL_RESULT_TOKENS: usize = 50_000;

/// Minimum per-tool-result token budget before spilling to disk.
pub(crate) const MIN_TOOL_RESULT_TOKENS: usize = 8_192;

/// Scale the per-tool-result spill threshold from `max_context_tokens`.
///
/// Aligned with `chunk_whole_read_for_context` (`room = (max_context_tokens - history) / 2`)
/// so whole `file_read` JSON payloads approved for 160k–1M windows are not
/// destroyed into a 150-line preview, while small windows (16k–32k) still spill
/// oversized results before `ContextOverflow`.
pub(crate) fn max_tool_result_tokens(max_context_tokens: usize) -> usize {
    (max_context_tokens / 2).max(MIN_TOOL_RESULT_TOKENS)
}

/// Measured remaining context-window budget for an SWL tool result:
/// `context_length - output_reserve - estimate_messages_tokens(messages) - tool_defs_tokens - framing_tokens`,
/// where `output_reserve` is the step's configured completion reserve bounded to
/// `configured_max_tokens.min(context_length / 4).max(512.min(context_length / 2))`.
pub(crate) fn swl_tool_result_token_budget(
    messages: &[crate::api::types::Message],
    tool_defs: Option<&[crate::api::types::ToolDefinition]>,
    call_id: &str,
    context_length: usize,
    configured_max_tokens: usize,
) -> usize {
    let min_output = 512usize.min(context_length / 2);
    let output_reserve = configured_max_tokens
        .min(context_length / 4)
        .max(min_output);
    let current_messages_tokens = crate::token_count::estimate_messages_tokens(messages);
    let tool_defs_tokens = tool_defs
        .map(crate::token_count::estimate_tool_definitions_tokens)
        .unwrap_or(0);
    let framing_tokens =
        crate::token_count::estimate_messages_tokens(&[crate::api::types::Message::tool(
            String::new(),
            call_id,
        )]);
    context_length
        .saturating_sub(output_reserve)
        .saturating_sub(current_messages_tokens)
        .saturating_sub(tool_defs_tokens)
        .saturating_sub(framing_tokens)
}

/// Return `true` when `file_read` arguments point inside `.selfware/tool_results/`.
pub(crate) fn is_tool_results_spill_path(args_str: &str) -> bool {
    let Ok(args) = serde_json::from_str::<Value>(args_str) else {
        return false;
    };
    let Some(path) = args.get("path").and_then(|v| v.as_str()) else {
        return false;
    };
    let normalized = path.trim().replace('\\', "/");
    normalized.starts_with(".selfware/tool_results/")
        || normalized.contains("/.selfware/tool_results/")
        || normalized == ".selfware/tool_results"
        || normalized.ends_with("/.selfware/tool_results")
}

fn parse_spill_line_range(args: &Value) -> Option<(usize, usize)> {
    let arr = args.get("line_range")?.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    let start = arr[0].as_u64()? as usize;
    let end = arr[1].as_u64()? as usize;
    Some((start.max(1), end.max(start.max(1))))
}

fn render_spill_json_multiline(raw_spill: &str) -> String {
    let Ok(val) = serde_json::from_str::<Value>(raw_spill) else {
        return raw_spill.to_string();
    };
    let Some(obj) = val.as_object() else {
        return serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw_spill.to_string());
    };

    if let Some(content) = obj.get("content").and_then(|v| v.as_str()) {
        let mut meta = obj.clone();
        meta.remove("content");
        let meta_str = serde_json::to_string_pretty(&Value::Object(meta)).unwrap_or_default();
        return format!("{meta_str}\n--- content ---\n{content}");
    }
    if obj.contains_key("stdout") || obj.contains_key("stderr") {
        let stdout = obj.get("stdout").and_then(|v| v.as_str()).unwrap_or("");
        let stderr = obj.get("stderr").and_then(|v| v.as_str()).unwrap_or("");
        let mut meta = obj.clone();
        meta.remove("stdout");
        meta.remove("stderr");
        let meta_str = serde_json::to_string_pretty(&Value::Object(meta)).unwrap_or_default();
        let mut out = meta_str;
        if !stdout.is_empty() {
            out.push_str(&format!("\n--- stdout ---\n{stdout}"));
        }
        if !stderr.is_empty() {
            out.push_str(&format!("\n--- stderr ---\n{stderr}"));
        }
        return out;
    }
    if let Some(diff) = obj.get("diff").and_then(|v| v.as_str()) {
        let mut meta = obj.clone();
        meta.remove("diff");
        let meta_str = serde_json::to_string_pretty(&Value::Object(meta)).unwrap_or_default();
        return format!("{meta_str}\n--- diff ---\n{diff}");
    }

    serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw_spill.to_string())
}

fn bound_spill_text_head_tail(text: &str, token_budget: usize) -> (String, bool) {
    if crate::token_count::estimate_content_tokens(text) <= token_budget {
        return (text.to_string(), false);
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() > 1 {
        let mut head_count = 0usize;
        let mut tail_count = 0usize;
        let head_budget = (token_budget * 3) / 5;
        let tail_budget = token_budget.saturating_sub(head_budget);
        let mut head_acc = String::new();
        for line in &lines {
            let next_len = if head_acc.is_empty() {
                line.len()
            } else {
                head_acc.len() + 1 + line.len()
            };
            let candidate_tokens = if head_acc.is_empty() {
                crate::token_count::estimate_content_tokens(line)
            } else {
                crate::token_count::estimate_content_tokens(&head_acc)
                    + crate::token_count::estimate_content_tokens(line)
                    + 1
            };
            if candidate_tokens > head_budget && head_count > 0 {
                break;
            }
            if next_len > 0 && !head_acc.is_empty() {
                head_acc.push('\n');
            }
            head_acc.push_str(line);
            head_count += 1;
        }
        let mut tail_lines = Vec::new();
        let mut tail_tokens = 0usize;
        for line in lines[head_count..].iter().rev() {
            let line_tokens = crate::token_count::estimate_content_tokens(line) + 1;
            if tail_tokens + line_tokens > tail_budget && tail_count > 0 {
                break;
            }
            tail_tokens += line_tokens;
            tail_lines.push(*line);
            tail_count += 1;
        }
        tail_lines.reverse();
        let omitted = lines.len().saturating_sub(head_count + tail_count);
        if omitted > 0 {
            let joined = format!(
                "{}\n... [{} lines omitted] ...\n{}",
                head_acc,
                omitted,
                tail_lines.join("\n")
            );
            if crate::token_count::estimate_content_tokens(&joined) <= token_budget {
                return (joined, true);
            }
        }
    }

    // Single huge line or still over budget: char-boundary safe head+tail.
    let total_chars = text.chars().count();
    let mut lo = 0usize;
    let mut hi = total_chars;
    let mut best = String::new();
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let head_chars = (mid * 3) / 5;
        let tail_chars = mid.saturating_sub(head_chars);
        let head_end = text
            .char_indices()
            .nth(head_chars)
            .map(|(i, _)| i)
            .unwrap_or(text.len());
        let tail_start = if tail_chars == 0 {
            text.len()
        } else {
            text.char_indices()
                .nth(total_chars.saturating_sub(tail_chars))
                .map(|(i, _)| i)
                .unwrap_or(0)
        };
        let cand = if head_end >= tail_start {
            text.to_string()
        } else {
            let omitted = total_chars.saturating_sub(head_chars + tail_chars);
            format!(
                "{}\n... [{} chars omitted] ...\n{}",
                &text[..head_end],
                omitted,
                &text[tail_start..]
            )
        };
        if crate::token_count::estimate_content_tokens(&cand) <= token_budget {
            best = cand;
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    if best.is_empty() {
        best = format!("... [{} chars omitted] ...", total_chars);
    }
    (best, true)
}

/// Format and paginate a `file_read` of `.selfware/tool_results/*.json` in-memory
/// without writing another spill file on disk.
pub(crate) fn format_spill_read_for_context(
    args_str: &str,
    result: &str,
    token_budget: usize,
) -> Option<String> {
    if !is_tool_results_spill_path(args_str) {
        return None;
    }
    let args: Value = serde_json::from_str(args_str).ok()?;
    let path = args.get("path").and_then(|v| v.as_str())?;
    let line_range = parse_spill_line_range(&args);
    let result_val: Value = serde_json::from_str(result).ok()?;
    let total_lines = result_val
        .get("total_lines")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let result_tokens = crate::token_count::estimate_content_tokens(result);

    if result_tokens <= token_budget && !(total_lines <= 1 && line_range.is_some()) {
        return None;
    }

    let anchored = crate::tools::workspace_root::anchor(path);
    let raw_spill = std::fs::read_to_string(&anchored).ok().or_else(|| {
        let content = result_val.get("content").and_then(|v| v.as_str())?;
        let numbered = result_val.get(crate::tools::line_numbers::LINE_NUMBERS_KEY)
            == Some(&Value::Bool(true));
        Some(if numbered {
            content.strip_prefix("1\t").unwrap_or(content).to_string()
        } else {
            content.to_string()
        })
    })?;

    let formatted = render_spill_json_multiline(&raw_spill);
    let all_lines: Vec<&str> = formatted.lines().collect();
    let total_formatted_lines = all_lines.len();

    let selected = if let Some((start, end)) = line_range {
        let start_idx = start.saturating_sub(1).min(total_formatted_lines);
        let end_idx = end.min(total_formatted_lines).max(start_idx);
        all_lines[start_idx..end_idx].join("\n")
    } else {
        formatted
    };

    let content_budget = token_budget.saturating_sub(128).max(256);
    let (bounded_content, was_truncated) = bound_spill_text_head_tail(&selected, content_budget);

    Some(
        serde_json::json!({
            "path": path,
            "content": bounded_content,
            "total_lines": total_formatted_lines,
            "truncated": was_truncated,
            "spill_inspection": true,
            "note": format!(
                "Inspected spill file in-memory ({total_formatted_lines} formatted lines, bounded to {token_budget} token budget; not re-spilled)."
            )
        })
        .to_string(),
    )
}

/// Directory where oversized raw tool results are spilled to disk.
pub(crate) const TOOL_RESULTS_DIR: &str = ".selfware/tool_results";

/// [`TOOL_RESULTS_DIR`] relative to the project-local `.selfware/`.
const TOOL_RESULTS_SUBDIR: &str = "tool_results";

/// Measured disk-spill failure fallback: fits `raw` to `token_budget` using
/// `shrink_text_head_tail_to_tokens` (Rule 4) while naming the original token count.
pub(crate) fn format_failed_spill_fallback(
    raw: &str,
    estimated_tokens: usize,
    err: &impl std::fmt::Display,
    token_budget: usize,
) -> String {
    let footer = format!(
        "\n\n[TRUNCATED — original was ~{} tokens, disk spill failed: {}]",
        estimated_tokens, err
    );
    let effective_budget = token_budget.max(64);
    let footer_tokens = crate::token_count::estimate_content_tokens(&footer).saturating_add(8);
    let mut body_budget = effective_budget.saturating_sub(footer_tokens).max(16);
    loop {
        let truncated = crate::agent::context::shrink_text_head_tail_to_tokens(raw, body_budget);
        let candidate = format!("{truncated}{footer}");
        if crate::token_count::estimate_content_tokens(&candidate) <= effective_budget
            || body_budget <= 16
        {
            return candidate;
        }
        body_budget = body_budget.saturating_sub(24).max(16);
    }
}

/// Summarize an oversized tool result and save raw data to disk.
///
/// Returns a structured summary string that includes:
/// - Key statistics extracted from the result
/// - A reference path to the raw data on disk
/// - Enough context for the agent to decide whether to drill down
pub(crate) async fn summarize_and_spill(
    tool_name: &str,
    call_id: &str,
    raw: &str,
    estimated_tokens: usize,
) -> String {
    summarize_and_spill_with_budget(
        tool_name,
        call_id,
        raw,
        estimated_tokens,
        MIN_TOOL_RESULT_TOKENS,
    )
    .await
}

/// Like [`summarize_and_spill`], sizing both the structured summary and the
/// disk-write failure fallback to `summary_token_budget` measured tokens.
pub(crate) async fn summarize_and_spill_with_budget(
    tool_name: &str,
    call_id: &str,
    raw: &str,
    estimated_tokens: usize,
    summary_token_budget: usize,
) -> String {
    // Redact secrets BEFORE the result is written to disk or summarized into
    // context. An oversized tool result — shell output, a file_read of a .env,
    // a git_diff touching a key — can carry credentials, and the spill file is
    // plaintext on disk (under .selfware/, gitignored but still on the box).
    // Redacting here covers both the spill and every summary built from `raw`.
    // Model-facing redaction (secret values only, lines intact): the spill
    // file is what a later `file_read` shows the model, and the summary is
    // built from it — the log redactor rewrote ordinary code here.
    let redacted = crate::safety::redact::redact_for_model(
        raw,
        crate::safety::redact::RedactionContext::Generic,
    );
    let raw: &str = redacted.content.as_str();

    // Save the redacted result to disk, under the agent's workspace root
    // (an entered worktree), not the process cwd. The model is told the
    // workspace-relative path, which file_read resolves against the same root.
    // The checkout may ship `.selfware/tool_results` as a symlink; the write
    // is pinned to the real directory so it can't land outside the workspace.
    let workdir = crate::tools::workspace_root::current_path();
    let spill_name = spill_file_name(tool_name, call_id);
    let spill_path = std::path::Path::new(TOOL_RESULTS_DIR)
        .join(&spill_name)
        .display()
        .to_string();
    let spill_dir = ScratchDir::open(&workdir, &[TOOL_RESULTS_SUBDIR], true);
    let written = spill_dir.and_then(|dir| {
        // Keep the agent's scratch out of the user's repo: drop a .gitignore
        // into the project-local .selfware/.
        crate::agent::turn_artifacts::ensure_selfware_gitignore(&workdir);
        dir.write(&spill_name, raw.as_bytes())
    });
    if let Err(e) = written {
        warn!("Failed to spill tool result to {}: {}", spill_path, e);
        return format_failed_spill_fallback(raw, estimated_tokens, &e, summary_token_budget);
    }

    // Build a tool-specific structured summary
    let summary = match tool_name {
        "directory_tree" => summarize_directory_tree(raw),
        "file_read" => summarize_file_read(raw),
        "git_diff" => summarize_git_diff(raw),
        "context_bulk_read" => summarize_bulk_read(raw),
        "shell_exec" => summarize_shell_exec(raw),
        _ => summarize_generic(raw),
    };

    let footer = format!(
        "\n\n[SUMMARY — original result was ~{} tokens. Raw data saved to: {} — use file_read to inspect details]",
        estimated_tokens, spill_path
    );
    let assembled = format!("{summary}{footer}");
    let effective_budget = summary_token_budget.max(64);
    if crate::token_count::estimate_content_tokens(&assembled) <= effective_budget {
        assembled
    } else {
        let footer_tokens = crate::token_count::estimate_content_tokens(&footer).saturating_add(8);
        let mut body_budget = effective_budget.saturating_sub(footer_tokens).max(16);
        loop {
            let fitted =
                crate::agent::context::shrink_text_head_tail_to_tokens(&summary, body_budget);
            let candidate = format!("{fitted}{footer}");
            if crate::token_count::estimate_content_tokens(&candidate) <= effective_budget
                || body_budget <= 16
            {
                return candidate;
            }
            body_budget = body_budget.saturating_sub(24).max(16);
        }
    }
}

/// The spill file name for one tool result: `<tool>_<id12>_<hash8>.json`.
///
/// Both parts come from outside (the tool name from the model, the call id
/// from the provider), so only `[A-Za-z0-9_-]` survives. A `/`, `\`, `..`,
/// `:` or NUL can neither leave the spill directory nor break the write
/// (which used to fall back to a 20k-char truncation instead of spilling).
/// The hash of the FULL id keeps ids that share their first 12 characters
/// (`call_00000001` / `call_00000002`) from overwriting each other
/// (review, 0.9.1).
pub(crate) fn spill_file_name(tool_name: &str, call_id: &str) -> String {
    use std::hash::{Hash, Hasher};
    fn safe(s: &str, max: usize) -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(max)
            .collect()
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    call_id.hash(&mut hasher);
    let tool = safe(tool_name, 64);
    let tool = if tool.is_empty() {
        "tool".to_string()
    } else {
        tool
    };
    format!(
        "{tool}_{}_{:08x}.json",
        safe(call_id, 12),
        hasher.finish() as u32
    )
}

pub(crate) fn tool_result_value_indicates_success(result: &Value) -> bool {
    if result.get("success").and_then(|v| v.as_bool()) == Some(false) {
        return false;
    }
    if result.get("passed").and_then(|v| v.as_bool()) == Some(false) {
        return false;
    }
    if result.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        return false;
    }
    if result.get("timed_out").and_then(|v| v.as_bool()) == Some(true) {
        return false;
    }
    // A truthy top-level `error` key means the tool reported a failure even
    // if it returned a structured payload (e.g. CONTEXT_LOAD_SKELETON read
    // errors). Honest status over optimistic success.
    if result.get("error").is_some_and(is_truthy_json) {
        return false;
    }
    if result
        .get("exit_code")
        .and_then(|v| v.as_i64())
        .is_some_and(|code| code != 0)
    {
        return false;
    }
    true
}

/// JSON truthiness: `null`/`false`/`""`/`0` are falsy, everything else truthy.
/// Mirrors how a payload like `{"error": null}` or `{"error": false}` carries
/// no failure signal, while `{"error": "..."}` does.
fn is_truthy_json(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn count_tree_node(node: &serde_json::Map<String, Value>) -> (usize, usize, u64) {
    let etype = node.get("type").and_then(|v| v.as_str()).unwrap_or("file");
    let size = node.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    let mut files = usize::from(etype != "directory");
    let mut dirs = usize::from(etype == "directory");
    let mut total_size = size;

    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for child in children {
            if let Some(child_obj) = child.as_object() {
                let (cf, cd, cs) = count_tree_node(child_obj);
                files += cf;
                dirs += cd;
                total_size += cs;
            }
        }
    }
    (files, dirs, total_size)
}

fn format_directory_tree_summary(
    root: &str,
    total: u64,
    file_count: usize,
    dir_count: usize,
    top_level: &std::collections::BTreeMap<String, (usize, usize, u64)>,
) -> String {
    let mut summary = format!(
        "Directory: {}\nTotal: {} entries ({} files, {} dirs)\n\nTop-level contents:\n",
        root, total, file_count, dir_count
    );
    for (name, (files, dirs, size)) in top_level {
        let size_str = if *size > 1_000_000 {
            format!("{:.1}MB", *size as f64 / 1_000_000.0)
        } else if *size > 1_000 {
            format!("{:.1}KB", *size as f64 / 1_000.0)
        } else {
            format!("{}B", size)
        };
        summary.push_str(&format!(
            "  {:<30} {:>4} files, {:>3} dirs, {}\n",
            name, files, dirs, size_str
        ));
    }
    summary
}

pub(crate) fn summarize_directory_tree(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    let root = v.get("root").and_then(|v| v.as_str()).unwrap_or(".");
    let total = v.get("total").and_then(|v| v.as_u64()).unwrap_or(0);

    if let Some(tree) = v.get("tree").and_then(|v| v.as_object()) {
        let mut dir_count = 0usize;
        let mut file_count = 0usize;
        let mut top_level: std::collections::BTreeMap<String, (usize, usize, u64)> =
            std::collections::BTreeMap::new();

        if let Some(children) = tree.get("children").and_then(|v| v.as_array()) {
            for child in children {
                let Some(child_obj) = child.as_object() else {
                    continue;
                };
                let name = child_obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let (files, dirs, size) = count_tree_node(child_obj);
                file_count += files;
                dir_count += dirs;
                if !name.is_empty() {
                    let entry = top_level.entry(name).or_insert((0, 0, 0));
                    entry.0 += files;
                    entry.1 += dirs;
                    entry.2 += size;
                }
            }
        } else {
            let (files, dirs, _) = count_tree_node(tree);
            file_count = files;
            dir_count = dirs;
        }

        return format_directory_tree_summary(root, total, file_count, dir_count, &top_level);
    }

    if let Some(entries) = v.get("entries").and_then(|v| v.as_array()) {
        // Legacy flat `entries` fallback
        let mut dir_count = 0usize;
        let mut file_count = 0usize;
        let mut top_level: std::collections::BTreeMap<String, (usize, usize, u64)> =
            std::collections::BTreeMap::new(); // name -> (files, dirs, total_size)

        for entry in entries {
            let path = entry.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let etype = entry.get("type").and_then(|v| v.as_str()).unwrap_or("file");
            let size = entry.get("size").and_then(|v| v.as_u64()).unwrap_or(0);

            if etype == "directory" {
                dir_count += 1;
            } else {
                file_count += 1;
            }

            // Extract first path component after root
            let relative = path.strip_prefix(root).unwrap_or(path);
            let relative = relative.trim_start_matches('/');
            if let Some(top) = relative.split('/').next() {
                if !top.is_empty() {
                    let entry = top_level.entry(top.to_string()).or_insert((0, 0, 0));
                    if etype == "directory" {
                        entry.1 += 1;
                    } else {
                        entry.0 += 1;
                    }
                    entry.2 += size;
                }
            }
        }

        format_directory_tree_summary(root, total, file_count, dir_count, &top_level)
    } else {
        format!(
            "Directory: {} — {} entries (parse failed, see raw file)",
            root, total
        )
    }
}

pub(crate) fn summarize_file_read(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    let total_lines = v.get("total_lines").and_then(|v| v.as_u64()).unwrap_or(0);
    let content = v.get("content").and_then(|v| v.as_str()).unwrap_or("");

    // Show first 100 and last 50 lines
    let lines: Vec<&str> = content.lines().collect();
    let head: String = lines
        .iter()
        .take(100)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let tail_start = lines.len().saturating_sub(50).max(100);
    let tail: String = if lines.len() > 100 {
        lines[tail_start..].join("\n")
    } else {
        String::new()
    };

    // Numbered content keeps its absolute line-number prefixes in the
    // preview, so the positions below are only ordinals among the RETURNED
    // lines (a ranged read does not start at file line 1).
    let numbered =
        v.get(crate::tools::line_numbers::LINE_NUMBERS_KEY) == Some(&serde_json::Value::Bool(true));
    let mut summary = format!(
        "File: {} total lines\n{}\n--- First 100 lines ---\n{}",
        total_lines,
        if numbered {
            "(each line keeps its line-number prefix: that number is the file line)\n"
        } else {
            ""
        },
        head
    );
    if !tail.is_empty() {
        summary.push_str(&format!(
            "\n\n--- Last 50 lines (returned lines {}–{}) ---\n{}",
            tail_start + 1,
            lines.len(),
            tail
        ));
    }
    if lines.len() > 150 {
        summary.push_str(&format!(
            "\n\n[{} lines omitted from middle]",
            lines.len() - 150
        ));
    }
    summary
}

pub(crate) fn summarize_git_diff(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    let diff = v.get("diff").and_then(|v| v.as_str()).unwrap_or("");

    // Parse diff headers to extract per-file stats
    let mut files: Vec<(String, usize, usize)> = Vec::new(); // (path, added, removed)
    let mut current_file = String::new();
    let mut added = 0usize;
    let mut removed = 0usize;

    for line in diff.lines() {
        if line.starts_with("diff --git") {
            if !current_file.is_empty() {
                files.push((current_file.clone(), added, removed));
            }
            current_file = line.split(" b/").last().unwrap_or("").to_string();
            added = 0;
            removed = 0;
        } else if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    if !current_file.is_empty() {
        files.push((current_file, added, removed));
    }

    let total_added: usize = files.iter().map(|(_, a, _)| a).sum();
    let total_removed: usize = files.iter().map(|(_, _, r)| r).sum();

    let mut summary = format!(
        "Diff: {} files changed, +{} -{}\n\n",
        files.len(),
        total_added,
        total_removed
    );
    for (path, a, r) in &files {
        summary.push_str(&format!("  {:<60} +{:<5} -{}\n", path, a, r));
    }
    summary
}

pub(crate) fn summarize_bulk_read(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    let loaded = v.get("loaded").and_then(|v| v.as_u64()).unwrap_or(0);
    let skipped = v.get("skipped").and_then(|v| v.as_u64()).unwrap_or(0);
    let tokens = v.get("tokens_added").and_then(|v| v.as_u64()).unwrap_or(0);
    format!(
        "Bulk read: {} files loaded, {} skipped, {} tokens added",
        loaded, skipped, tokens
    )
}

pub(crate) fn summarize_shell_exec(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    let exit_code = v.get("exit_code").and_then(|v| v.as_i64()).unwrap_or(-1);
    let stdout = v.get("stdout").and_then(|v| v.as_str()).unwrap_or("");
    let stderr = v.get("stderr").and_then(|v| v.as_str()).unwrap_or("");

    let stdout_lines: Vec<&str> = stdout.lines().collect();
    let stderr_lines: Vec<&str> = stderr.lines().collect();

    let mut summary = format!(
        "Exit code: {}\nStdout: {} lines, Stderr: {} lines\n",
        exit_code,
        stdout_lines.len(),
        stderr_lines.len()
    );

    // Show first 80 + last 20 lines of stdout
    let head: String = stdout_lines
        .iter()
        .take(80)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    summary.push_str(&format!("\n--- stdout (first 80 lines) ---\n{}", head));
    if stdout_lines.len() > 100 {
        let tail: String = stdout_lines
            .iter()
            .rev()
            .take(20)
            .rev()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        summary.push_str(&format!(
            "\n\n--- stdout (last 20 lines) ---\n{}\n[{} lines omitted]",
            tail,
            stdout_lines.len() - 100
        ));
    }

    if !stderr.is_empty() {
        let stderr_head: String = stderr_lines
            .iter()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        summary.push_str(&format!(
            "\n\n--- stderr (first 30 lines) ---\n{}",
            stderr_head
        ));
    }
    summary
}

pub(crate) fn summarize_generic(raw: &str) -> String {
    const HEAD_CHARS: usize = 12_000;
    const TAIL_CHARS: usize = 3_000;
    let char_count = raw.chars().count();
    let line_count = raw.lines().count();
    if char_count <= HEAD_CHARS + TAIL_CHARS {
        return raw.to_string();
    }
    let head: String = raw.chars().take(HEAD_CHARS).collect();
    let tail: String = raw.chars().skip(char_count - TAIL_CHARS).collect();
    let omitted = char_count - HEAD_CHARS - TAIL_CHARS;
    format!(
        "{}\n\n[... {} chars omitted from the middle — {} total chars, {} lines; \
         see raw file for full output ...]\n\n{}",
        head, omitted, char_count, line_count, tail
    )
}

#[cfg(test)]
mod spill_measured_budget_tests {
    use super::*;
    use crate::api::types::Message;

    #[test]
    fn swl_tool_result_token_budget_allows_over_half_window_when_request_fits() {
        let messages = vec![
            Message::system("You are an SWL inspector."),
            Message::user("Inspect the generated artifact."),
        ];
        // On a 32,768 window with max_tokens=4,096, half-window was 16,384,
        // whereas measured remaining room is >28,000 tokens.
        let budget = swl_tool_result_token_budget(&messages, None, "call_1", 32_768, 4_096);
        assert!(
            budget > 25_000,
            "32k window with short prompt and 4k reserve must leave >25k room, got {budget}"
        );
        assert_eq!(max_tool_result_tokens(65_536), 32_768);
    }

    #[tokio::test]
    async fn summarize_and_spill_with_budget_bounds_summary_and_failed_disk_write_to_tokens() {
        let raw = (1..=4_000)
            .map(|i| format!("HEAD_TAIL_MARKER_{i}: payload segment with structured tokens"))
            .collect::<Vec<_>>()
            .join("\n");
        let est = crate::token_count::estimate_content_tokens(&raw);
        assert!(est > 20_000);

        // 1. Disk-write failure path: place a regular file at `.selfware` so ScratchDir::open fails,
        // verifying measured token fitting (not fixed 20,000 chars) and head+tail + token count notice.
        let broken_dir = tempfile::tempdir().unwrap();
        std::fs::write(broken_dir.path().join(".selfware"), b"not-a-directory").unwrap();
        let broken_root =
            crate::tools::workspace_root::WorkspaceRoot::fixed(broken_dir.path().to_path_buf());
        let failed_out = crate::tools::workspace_root::scope(broken_root, async {
            summarize_and_spill_with_budget("custom_tool", "call_fail", &raw, est, 600).await
        })
        .await;
        let failed_tokens = crate::token_count::estimate_content_tokens(&failed_out);
        assert!(
            failed_tokens <= 620,
            "failed-spill fallback must fit measured token budget (~600), got {failed_tokens}"
        );
        assert!(failed_out.contains(&format!("original was ~{est} tokens")));
        assert!(failed_out.contains("HEAD_TAIL_MARKER_1:"));
        assert!(failed_out.contains("HEAD_TAIL_MARKER_4000:"));

        // 2. Successful spill under a tight remaining window budget keeps footer + spill path intact.
        let ok_dir = tempfile::tempdir().unwrap();
        let ok_root =
            crate::tools::workspace_root::WorkspaceRoot::fixed(ok_dir.path().to_path_buf());
        let spilled_out = crate::tools::workspace_root::scope(ok_root, async {
            summarize_and_spill_with_budget("custom_tool", "call_ok", &raw, est, 500).await
        })
        .await;
        let spilled_tokens = crate::token_count::estimate_content_tokens(&spilled_out);
        assert!(
            spilled_tokens <= 520,
            "spilled summary must fit measured remaining room (~500), got {spilled_tokens}"
        );
        assert!(spilled_out.contains(&format!("original result was ~{est} tokens")));
        assert!(spilled_out.contains(".selfware/tool_results/"));
    }
}
