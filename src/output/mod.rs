//! Output Control Module
//!
//! Centralized output rendering based on CLI flags:
//! - `compact_mode`: Minimal output, no decorative chrome
//! - `verbose_mode`: Extra detail, show reasoning, debug info
//! - `show_tokens`: Display token usage after responses
//! - `show_mascot`: Display ASCII fox mascot during key moments

use colored::*;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub(crate) mod highlight;
pub(crate) mod hyperlink;
pub(crate) mod live;
pub(crate) use live::{record_shown_prose, reset_answer_ledger};

/// Global output lock to prevent interleaving from concurrent tasks.
/// All output functions should acquire this lock before printing.
pub static OUTPUT_LOCK: Mutex<()> = Mutex::new(());

/// Global output mode flags (set once at startup)
static COMPACT_MODE: AtomicBool = AtomicBool::new(false);
static VERBOSE_MODE: AtomicBool = AtomicBool::new(false);
static SHOW_TOKENS: AtomicBool = AtomicBool::new(false);

/// When true, all print functions become no-ops — the TUI owns rendering.
static TUI_ACTIVE: AtomicBool = AtomicBool::new(false);

/// When true, the user requested quiet mode and non-essential output is suppressed.
static QUIET_MODE: AtomicBool = AtomicBool::new(false);

/// When true, output is machine-readable JSON — suppress all human-oriented
/// stdout (banners, "Final answer:", ANSI escapes) so only valid JSON goes out.
static JSON_MODE: AtomicBool = AtomicBool::new(false);

/// When true, assistant responses are streamed live to stdout (line by line,
/// rendered); `final_answer` then prints only what was not shown yet.
static STREAMING_MODE: AtomicBool = AtomicBool::new(false);

/// When true, stdout is not a terminal (piped/captured) — strip ANSI and emoji.
static PLAIN_MODE: AtomicBool = AtomicBool::new(false);

/// Returns true when stdout is not a terminal (piped/captured/redirected).
fn stdout_is_tty() -> bool {
    // `IsTerminal` is stable since Rust 1.70.
    use std::io::IsTerminal;
    io::stdout().is_terminal()
}

/// Returns true when output should be plain (no ANSI colors, no emoji).
pub(crate) fn is_plain_mode() -> bool {
    PLAIN_MODE.load(Ordering::Relaxed)
}

/// Set the TUI active flag. Call with `true` when the TUI launches.
pub fn set_tui_active(active: bool) {
    TUI_ACTIVE.store(active, Ordering::SeqCst);
}

/// Returns true when the TUI is rendering — print functions should be suppressed.
pub fn is_tui_active() -> bool {
    TUI_ACTIVE.load(Ordering::Relaxed)
}

/// Set the global quiet flag. Call once from the CLI after parsing arguments.
pub(crate) fn set_quiet(quiet: bool) {
    QUIET_MODE.store(quiet, Ordering::SeqCst);
}

/// Set the JSON output mode flag.  When true, all human-oriented print
/// functions become no-ops so that only valid JSON is emitted on stdout.
pub(crate) fn set_json_mode(json: bool) {
    JSON_MODE.store(json, Ordering::SeqCst);
}

/// Where a diagnostic block goes in the current output mode.
///
/// Structured output (`--output-format json`/`stream-json`) keeps stdout
/// strictly machine-readable, so diagnostics are rerouted to stderr there
/// (2026-09-22 container e2e finding: with `-v` on, non-JSON debug blocks
/// interleaved with the stream-json events).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagnosticSink {
    /// Normal interactive stdout (text mode).
    Stdout,
    /// stderr — used in structured output modes.
    Stderr,
}

/// Pure routing decision: where a diagnostic goes for a given output mode.
/// Split out as a pure function so the structured-output guarantee can be
/// tested deterministically, without touching the global JSON flag.
pub(crate) fn diagnostic_sink_for(json_mode: bool) -> DiagnosticSink {
    if json_mode {
        DiagnosticSink::Stderr
    } else {
        DiagnosticSink::Stdout
    }
}

/// The diagnostic sink for the CURRENT output mode.
pub(crate) fn diagnostic_sink() -> DiagnosticSink {
    diagnostic_sink_for(is_json_mode())
}

/// Build the effective output accessibility profile, folding `PLAIN_MODE` into
/// `no_color` and `ascii_only`.
pub fn output_accessibility_profile() -> crate::ui::theme::TerminalAccessibilityProfile {
    let mut profile = crate::ui::theme::TerminalAccessibilityProfile::detect();
    if is_plain_mode() {
        profile.no_color = true;
        profile.ascii_only = true;
    }
    profile
}

/// Sanitize a single UI chrome block for `profile` (`NO_COLOR` + pure 7-bit `ASCII`).
///
/// Use ONLY for UI chrome (headers, dividers, status badges, phase labels) — NEVER
/// for model-authored completions, reasoning text, or workspace file diff content
/// (use [`render_content_for_profile`] there so UTF-8 code, math, CJK, and Cyrillic
/// are preserved verbatim even when `ascii_only` is active on UI chrome).
pub fn render_output_for_profile(
    text: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let stripped = crate::ui::theme::strip_ansi_if_no_color(text, profile.no_color);
    if profile.ascii_only {
        crate::ui::theme::sanitize_for_ascii(&stripped)
    } else {
        stripped
    }
}

/// Format model/user/file content honoring `profile.no_color` (stripping ANSI escape
/// sequences when `no_color` is active) while preserving all UTF-8 characters verbatim
/// regardless of `profile.ascii_only` (`CT-1`).
pub fn render_content_for_profile(
    text: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    crate::ui::theme::strip_ansi_if_no_color(text, profile.no_color)
}

/// Format a status line with explicit text contrast tags (`[OK]`, `[INFO]`,
/// `[WARN]`, `[ERR]`) under `no_color` or `ascii_only`.
pub fn format_output_status_for_profile(
    kind: crate::ui::spinner::StopKind,
    message: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let prefix = crate::ui::spinner::stop_icon_for_profile(kind, profile);
    let pre_stripped = crate::ui::theme::strip_ansi_if_no_color(message, profile.no_color);
    let body = render_output_for_profile(&live::escape_controls(&pre_stripped), profile);
    format!("{prefix} {body}")
}

/// Format a section header respecting `no_color`, `ascii_only`, and `columns`.
pub fn format_output_header_for_profile(
    title: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let clean_title = render_output_for_profile(title, profile);
    if profile.no_color {
        format!("=== {clean_title} ===")
    } else {
        format!("=== {clean_title} ===")
            .bright_blue()
            .bold()
            .to_string()
    }
}

/// Format a horizontal divider clamped to `profile.columns.clamp(32, 72)` using
/// `-` under `ascii_only` or `─` otherwise, and zero ANSI escapes under `no_color`.
pub fn format_output_divider_for_profile(
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let width = profile.columns.clamp(32, 72).min(profile.columns.max(20));
    let raw = if profile.ascii_only {
        "-".repeat(width)
    } else {
        "─".repeat(width)
    };
    if profile.no_color {
        raw
    } else {
        raw.dimmed().to_string()
    }
}

/// Print one line of human chrome (status notes, "Resuming task …") to the
/// [`diagnostic_sink`] of the current mode: stdout in text mode, stderr in
/// structured output so stdout carries ONLY the JSON result.
pub(crate) fn chrome_line(line: &str) {
    if is_tui_active() || is_quiet() {
        return;
    }
    let profile = output_accessibility_profile();
    let rendered = render_output_for_profile(line, &profile);
    match diagnostic_sink() {
        DiagnosticSink::Stdout => println!("{rendered}"),
        DiagnosticSink::Stderr => eprintln!("{rendered}"),
    }
}

pub(crate) fn set_streaming_mode(streaming: bool) {
    STREAMING_MODE.store(streaming, Ordering::SeqCst);
}

/// True when responses stream live to stdout (so `final_answer` skips re-print).
pub(crate) fn is_streaming_mode() -> bool {
    STREAMING_MODE.load(Ordering::Relaxed)
}

/// Returns true when JSON output mode is enabled (json or stream-json).
pub(crate) fn is_json_mode() -> bool {
    JSON_MODE.load(Ordering::Relaxed)
}

/// Returns true when quiet mode is enabled.
pub(crate) fn is_quiet() -> bool {
    QUIET_MODE.load(Ordering::Relaxed)
}

/// True when any output-suppressing mode is active.
pub(crate) fn should_suppress_output() -> bool {
    is_quiet() || is_tui_active() || is_json_mode()
}

/// Token counters for the session
static TOTAL_PROMPT_TOKENS: AtomicU64 = AtomicU64::new(0);
static TOTAL_COMPLETION_TOKENS: AtomicU64 = AtomicU64::new(0);

const SHELL_SUMMARY_PREVIEW_CHARS: usize = 72;

/// Initialize output modes from config
pub(crate) fn init(compact: bool, verbose: bool, show_tokens: bool) {
    COMPACT_MODE.store(compact, Ordering::SeqCst);
    VERBOSE_MODE.store(verbose, Ordering::SeqCst);
    SHOW_TOKENS.store(show_tokens, Ordering::SeqCst);

    // Detect whether stdout is a real terminal. When it is not (output is
    // piped, captured, or redirected), disable ANSI colour codes globally so
    // that downstream parsers don't see escape sequences, and enable plain
    // mode to strip emoji glyphs from messages.
    let profile = crate::ui::theme::TerminalAccessibilityProfile::detect();
    if !stdout_is_tty() {
        PLAIN_MODE.store(true, Ordering::SeqCst);
        colored::control::set_override(false);
    } else if profile.no_color {
        colored::control::set_override(false);
    }
}

/// Check if compact mode is enabled
#[inline]
pub(crate) fn is_compact() -> bool {
    COMPACT_MODE.load(Ordering::SeqCst)
}

/// A streamed answer or reasoning line is open on stdout (text written
/// without a trailing newline). Diagnostic log lines check it so they never
/// split a streamed line mid-way (UX field test, 0.9.0).
static STREAM_LINE_OPEN: AtomicBool = AtomicBool::new(false);

/// Record streamed text just written to stdout.
pub(crate) fn note_streamed_text(text: &str) {
    note_streamed_text_on(&STREAM_LINE_OPEN, text);
}

/// [`note_streamed_text`] against an explicit flag (pure, for tests).
pub(crate) fn note_streamed_text_on(flag: &AtomicBool, text: &str) {
    if !text.is_empty() {
        flag.store(!text.ends_with('\n'), Ordering::SeqCst);
    }
}

/// End a streamed line that is still open (inline reasoning written without
/// a trailing newline). Prints nothing otherwise, so no blank line appears.
pub(crate) fn close_stream_line() {
    if take_stream_line_open(&STREAM_LINE_OPEN) {
        if is_tui_active() {
            return;
        }
        let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        print!("\r\n");
        io::stdout().flush().ok();
    }
}

/// Take the open-line state: true when a streamed line was open (it is now
/// considered closed by the caller's newline).
pub(crate) fn take_stream_line_open(flag: &AtomicBool) -> bool {
    flag.swap(false, Ordering::SeqCst)
}

/// Before a diagnostic line goes to the terminal: end an open streamed line,
/// or clear a transient spinner line (it redraws on its next tick). Call
/// while holding [`OUTPUT_LOCK`].
pub(crate) fn prepare_line_for_log() {
    // Only a terminal has a visible line to end or clear. Redirected stdout
    // (`selfware -v -p … > out.txt`), TUI alternate screen, and the JSON
    // channels must never receive these control bytes.
    use std::io::IsTerminal;
    if is_json_mode() || is_tui_active() || !io::stdout().is_terminal() {
        return;
    }
    let profile = output_accessibility_profile();
    let mut out = io::stdout().lock();
    if take_stream_line_open(&STREAM_LINE_OPEN) {
        let _ = out.write_all(b"\r\n");
    } else if !profile.no_color && !profile.reduced_motion {
        let _ = out.write_all(b"\r\x1b[2K");
    }
    let _ = out.flush();
}

/// Check if verbose mode is enabled
#[inline]
pub(crate) fn is_verbose() -> bool {
    VERBOSE_MODE.load(Ordering::SeqCst)
}

/// Check if show_tokens is enabled
#[inline]
pub(crate) fn should_show_tokens() -> bool {
    SHOW_TOKENS.load(Ordering::SeqCst)
}

/// Record token usage
#[inline]
pub(crate) fn record_tokens(prompt: u64, completion: u64) {
    TOTAL_PROMPT_TOKENS.fetch_add(prompt, Ordering::SeqCst);
    TOTAL_COMPLETION_TOKENS.fetch_add(completion, Ordering::SeqCst);
}

/// Get total token usage (process-global, main-loop and audit calls only).
///
/// Test probe only: user-facing totals (`/cost`, `/quit`, the status bar)
/// read the agent's session fold (`Agent::session_usage`), which covers
/// every model call — this counter disagreed with it (0.9.1 field test).
#[cfg(test)]
#[inline]
pub(crate) fn get_total_tokens() -> (u64, u64) {
    (
        TOTAL_PROMPT_TOKENS.load(Ordering::SeqCst),
        TOTAL_COMPLETION_TOKENS.load(Ordering::SeqCst),
    )
}

/// Reset token counters (for new sessions)
#[allow(dead_code)]
#[inline]
pub(crate) fn reset_tokens() {
    TOTAL_PROMPT_TOKENS.store(0, Ordering::SeqCst);
    TOTAL_COMPLETION_TOKENS.store(0, Ordering::SeqCst);
}

/// Test-only: reset all process-global output mode atomics, token counters,
/// open-stream latch, and the live answer ledger back to clean defaults.
#[cfg(test)]
pub(crate) fn reset_output_state_for_test() {
    COMPACT_MODE.store(false, Ordering::SeqCst);
    VERBOSE_MODE.store(false, Ordering::SeqCst);
    SHOW_TOKENS.store(false, Ordering::SeqCst);
    TUI_ACTIVE.store(false, Ordering::SeqCst);
    QUIET_MODE.store(false, Ordering::SeqCst);
    JSON_MODE.store(false, Ordering::SeqCst);
    STREAMING_MODE.store(false, Ordering::SeqCst);
    PLAIN_MODE.store(false, Ordering::SeqCst);
    STREAM_LINE_OPEN.store(false, Ordering::SeqCst);
    reset_tokens();
    reset_answer_ledger();
}

/// Format token usage line for an explicit [`crate::ui::theme::TerminalAccessibilityProfile`].
pub fn format_token_usage_for_profile(
    prompt: u64,
    completion: u64,
    compact: bool,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let total = prompt + completion;
    if compact {
        let raw = format!("[{total} tokens]");
        return if profile.no_color {
            raw
        } else {
            raw.dimmed().to_string()
        };
    }
    if profile.no_color || profile.ascii_only {
        let line = format!("[Tokens] {prompt} prompt + {completion} completion = {total} total");
        render_output_for_profile(&line, profile)
    } else {
        format!(
            "{} {} prompt + {} completion = {} total",
            "📊 Tokens:".bright_blue(),
            prompt.to_string().cyan(),
            completion.to_string().cyan(),
            total.to_string().bright_cyan()
        )
    }
}

/// Print token usage summary
pub(crate) fn print_token_usage(prompt: u64, completion: u64) {
    if should_suppress_output() {
        return;
    }
    if should_show_tokens() {
        let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let profile = output_accessibility_profile();
        println!(
            "{}",
            format_token_usage_for_profile(prompt, completion, is_compact(), &profile)
        );
    }
}

/// Format separated LLM timing metrics (`P1.4`): warm prefix reuse, cold prefill
/// evaluated tokens & cold prefill throughput, TTFT, decode throughput, and any
/// prefix-cache eviction reason. Never reports `total_prompt_tokens / warm_ms`
/// as cold prefill throughput.
pub fn format_llm_timing_breakdown_for_profile(
    stats: &crate::agent::llm_wait::LlmTimingBreakdown,
    compact: bool,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let mut parts = Vec::with_capacity(5);
    parts.push(format!(
        "warm_prefix_reused={} tok",
        stats.warm_prefix_reused_tokens
    ));
    match stats.cold_prefill_tok_s {
        Some(rate) => parts.push(format!(
            "cold_prefill={} tok ({rate:.1} tok/s)",
            stats.cold_prefill_evaluated_tokens
        )),
        None => parts.push(format!(
            "cold_prefill={} tok",
            stats.cold_prefill_evaluated_tokens
        )),
    }
    if let Some(ttft_ms) = stats.ttft_ms {
        parts.push(format!("ttft={ttft_ms}ms"));
    }
    if let Some(decode_rate) = stats.decode_tok_s {
        parts.push(format!("decode={decode_rate:.1} tok/s"));
    }
    if let Some(reason) = stats.prefix_cache_eviction_reason.as_deref() {
        if !reason.is_empty() {
            parts.push(format!("prefix_eviction={reason}"));
        }
    }
    let sep = if compact || profile.ascii_only {
        " | "
    } else {
        " · "
    };
    let joined = parts.join(sep);
    if compact {
        let raw = format!("[llm {joined}]");
        return if profile.no_color {
            render_output_for_profile(&raw, profile)
        } else {
            raw.dimmed().to_string()
        };
    }
    if profile.no_color || profile.ascii_only {
        render_output_for_profile(&format!("[LLM Timing] {joined}"), profile)
    } else {
        format!("{} {}", "⏱ LLM Timing:".bright_blue(), joined.cyan())
    }
}

/// Print separated per-turn LLM timing stats when `--show-tokens` or `-v` is enabled (`P1.4`).
/// Routed through [`chrome_line`] so structured JSON modes stay machine-readable on stdout.
pub(crate) fn print_llm_timing_breakdown(stats: &crate::agent::llm_wait::LlmTimingBreakdown) {
    if is_quiet() || is_tui_active() || (!should_show_tokens() && !is_verbose()) {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    chrome_line(&format_llm_timing_breakdown_for_profile(
        stats,
        is_compact(),
        &profile,
    ));
}

// ============================================================================
// Semantic Tool Call Summaries
// ============================================================================

/// Extract a file path from tool arguments
fn extract_path(args: &serde_json::Value) -> Option<&str> {
    args.get("path")
        .or_else(|| args.get("file_path"))
        .or_else(|| args.get("file"))
        .and_then(|v| v.as_str())
}

/// Extract a command string from tool arguments
fn extract_command(args: &serde_json::Value) -> Option<&str> {
    args.get("command")
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
}

/// Extract a search pattern from tool arguments
fn extract_pattern(args: &serde_json::Value) -> Option<&str> {
    args.get("pattern")
        .or_else(|| args.get("query"))
        .or_else(|| args.get("search"))
        .and_then(|v| v.as_str())
}

/// One-line `cargo_test` outcome built from the tool's structured `summary`
/// (counts summed over every test binary), falling back to summing every
/// libtest `test result:` line in plain-text output. Never reads just the
/// first `N passed` it finds: the result JSON's keys are sorted, so `stdout`
/// precedes `summary` and its FIRST `test result:` line belongs to only one
/// binary (0.9.1 showed "Tests: 10 passed" for a 56-test run).
fn cargo_test_summary(result: Option<&str>, success: bool) -> String {
    let parsed: Option<serde_json::Value> = result.and_then(|s| serde_json::from_str(s).ok());
    let no_tests_ran = parsed
        .as_ref()
        .and_then(|v| v.get("no_tests_ran"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if no_tests_ran {
        return "Tests: none ran".to_string();
    }
    let from_summary = parsed.as_ref().and_then(|v| v.get("summary")).map(|s| {
        let n = |k: &str| s.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        crate::tools::cargo::LibtestTotals {
            passed: n("passed"),
            failed: n("failed"),
            ignored: n("ignored"),
            binaries: 0,
        }
    });
    let totals = from_summary.or_else(|| {
        let text = parsed
            .as_ref()
            .and_then(|v| v.get("stdout"))
            .and_then(|v| v.as_str())
            .or(if parsed.is_none() { result } else { None })?;
        crate::tools::cargo::libtest_totals(text)
    });
    let t = totals.unwrap_or_default();
    if t.passed + t.failed + t.ignored == 0 {
        // No counts available: say only what the exit status says.
        return if success {
            "Tests: passed (no counts reported)".to_string()
        } else {
            "Tests: failed (no test results reported)".to_string()
        };
    }
    let mut parts = Vec::new();
    if t.failed > 0 {
        parts.push(format!("{} failed", t.failed));
    }
    parts.push(format!("{} passed", t.passed));
    if t.ignored > 0 {
        parts.push(format!("{} ignored", t.ignored));
    }
    if !success && t.failed == 0 {
        // Non-zero exit without a reported test failure (e.g. a later test
        // binary failed to build): the counts are real but not the verdict.
        return format!("Tests: failed ({})", parts.join(", "));
    }
    format!("Tests: {}", parts.join(", "))
}

/// Generate a one-line semantic summary for a tool call. Arguments and
/// tool output are model- and process-authored: the line carries no control
/// characters (see [`live::escape_controls`]).
pub(crate) fn semantic_summary(
    tool_name: &str,
    args: &serde_json::Value,
    result: Option<&str>,
    success: bool,
    duration_ms: u64,
) -> String {
    live::escape_controls_single_line(&semantic_summary_text(
        tool_name,
        args,
        result,
        success,
        duration_ms,
    ))
}

fn semantic_summary_text(
    tool_name: &str,
    args: &serde_json::Value,
    result: Option<&str>,
    success: bool,
    duration_ms: u64,
) -> String {
    let path = extract_path(args).unwrap_or("?");
    let short_path = if path.chars().count() > 50 {
        let skip = path.chars().count() - 50;
        &path[path.char_indices().nth(skip).map(|(i, _)| i).unwrap_or(0)..]
    } else {
        path
    };

    // Helper closure to parse result JSON
    let result_json = |r: Option<&str>| -> Option<serde_json::Value> {
        r.and_then(|s| serde_json::from_str(s).ok())
    };

    match tool_name {
        // === File operations ===
        "file_read" => {
            let lines = result_json(result)
                .and_then(|v| {
                    v.get("content")
                        .and_then(|c| c.as_str().map(|s| s.lines().count()))
                })
                .unwrap_or(0);
            if lines > 0 {
                format!("Read {} ({} lines)", short_path, lines)
            } else {
                format!("Read {}", short_path)
            }
        }
        "file_write" | "file_create" => {
            let bytes = result_json(result)
                .and_then(|v| v.get("bytes_written").and_then(|b| b.as_u64()))
                .unwrap_or(0);
            if bytes > 0 {
                format!("Wrote {} ({} bytes)", short_path, format_number(bytes))
            } else {
                format!("Wrote {}", short_path)
            }
        }
        "file_edit" => format!("Edited {}", short_path),
        "file_delete" => format!("Deleted {}", short_path),

        // === Shell ===
        "shell_exec" => {
            let cmd = extract_command(args).unwrap_or("?");
            let flat_cmd = live::escape_controls_single_line(cmd);
            let short_cmd = if flat_cmd.chars().count() > SHELL_SUMMARY_PREVIEW_CHARS {
                &flat_cmd[..flat_cmd
                    .char_indices()
                    .nth(SHELL_SUMMARY_PREVIEW_CHARS)
                    .map(|(i, _)| i)
                    .unwrap_or(flat_cmd.len())]
            } else {
                flat_cmd.as_str()
            };
            let parsed = result_json(result);
            let exit_code = parsed
                .as_ref()
                .and_then(|v| v.get("exit_code").and_then(|c| c.as_i64()));
            // A failure names its cause: a failed `✕ Ran:` line used to say
            // nothing about why (UX field test, 0.9.0).
            let cause = if success {
                None
            } else {
                let text = match exit_code {
                    Some(_) => parsed
                        .as_ref()
                        .and_then(|v| v.get("stderr").and_then(|e| e.as_str()))
                        .unwrap_or(""),
                    None => result.unwrap_or(""),
                };
                text.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(|line| cap_at_word(line, 90))
            };
            match (exit_code, cause) {
                (Some(code), Some(why)) => format!("Ran: {} (exit {}) — {}", short_cmd, code, why),
                (Some(code), None) => format!("Ran: {} (exit {})", short_cmd, code),
                (None, Some(why)) => format!("Ran: {} — {}", short_cmd, why),
                (None, None) => format!("Ran: {}", short_cmd),
            }
        }

        // === Cargo / Build ===
        "cargo_test" => cargo_test_summary(result, success),
        "cargo_check" => {
            if success {
                "Cargo check passed".to_string()
            } else {
                "Cargo check failed".to_string()
            }
        }
        "cargo_clippy" => {
            if success {
                "Clippy: clean".to_string()
            } else {
                "Clippy: warnings".to_string()
            }
        }
        "cargo_fmt" => {
            if success {
                "Formatted code".to_string()
            } else {
                "Format check failed".to_string()
            }
        }

        // === Search ===
        "grep_search" | "ripgrep_search" => {
            let pattern = extract_pattern(args).unwrap_or("?");
            let short_pattern = if pattern.chars().count() > 30 {
                pattern.chars().take(30).collect::<String>()
            } else {
                pattern.to_string()
            };
            let matches = result_json(result)
                .and_then(|v| v.get("matches").and_then(|m| m.as_array().map(|a| a.len())))
                .unwrap_or(0);
            if matches > 0 {
                format!("Searched '{}' ({} matches)", short_pattern, matches)
            } else {
                format!("Searched '{}'", short_pattern)
            }
        }
        "symbol_search" => {
            let pattern = extract_pattern(args).unwrap_or("?");
            format!("Symbol search '{}'", pattern)
        }
        "glob_find" => {
            let pattern = extract_pattern(args).unwrap_or("?");
            format!("Glob '{}'", pattern)
        }

        // === Git ===
        "git_status" => {
            let rj = result_json(result);
            let staged = rj
                .as_ref()
                .and_then(|v| v.get("staged").and_then(|a| a.as_array().map(|a| a.len())))
                .unwrap_or(0);
            let unstaged = rj
                .as_ref()
                .and_then(|v| {
                    v.get("unstaged")
                        .and_then(|a| a.as_array().map(|a| a.len()))
                })
                .unwrap_or(0);
            let untracked = rj
                .as_ref()
                .and_then(|v| {
                    v.get("untracked")
                        .and_then(|a| a.as_array().map(|a| a.len()))
                })
                .unwrap_or(0);
            let total = staged + unstaged + untracked;
            if total > 0 {
                format!("Git status ({} changed)", total)
            } else {
                "Git status (clean)".to_string()
            }
        }
        "git_diff" => {
            let lines = result_json(result)
                .and_then(|v| {
                    v.get("diff")
                        .and_then(|d| d.as_str().map(|s| s.lines().count()))
                })
                .unwrap_or(0);
            if lines > 0 {
                format!("Git diff ({} lines)", lines)
            } else {
                "Git diff".to_string()
            }
        }
        "git_log" => "Git log".to_string(),
        "git_commit" => "Git commit".to_string(),
        "git_checkpoint" => {
            let msg = args
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("checkpoint");
            format!("Checkpoint: {}", msg)
        }
        "git_push" => {
            let remote = args
                .get("remote")
                .and_then(|v| v.as_str())
                .unwrap_or("origin");
            let branch = result_json(result)
                .and_then(|v| {
                    v.get("branch")
                        .and_then(|b| b.as_str().map(|s| s.to_string()))
                })
                .unwrap_or_default();
            if branch.is_empty() {
                format!("Pushed to {}", remote)
            } else {
                format!("Pushed {} to {}", branch, remote)
            }
        }

        // === Directory ===
        "directory_tree" => format!("Listed {}", short_path),

        // === HTTP ===
        "http_request" => {
            let method = args.get("method").and_then(|v| v.as_str()).unwrap_or("GET");
            let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("?");
            let short_url = if url.chars().count() > 40 {
                url.chars().take(40).collect::<String>()
            } else {
                url.to_string()
            };
            format!("HTTP {} {}", method, short_url)
        }

        // === Process management ===
        "process_start" => {
            let cmd = extract_command(args).unwrap_or("process");
            format!("Started {}", cmd)
        }
        "process_stop" => {
            let id = args
                .get("id")
                .or_else(|| args.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("process");
            format!("Stopped {}", id)
        }
        "process_list" => "Process list".to_string(),
        "process_logs" => {
            let id = args
                .get("id")
                .or_else(|| args.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("process");
            format!("Logs for {}", id)
        }
        "process_restart" => {
            let id = args
                .get("id")
                .or_else(|| args.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("process");
            format!("Restarted {}", id)
        }
        "port_check" => {
            let port = args.get("port").and_then(|v| v.as_u64()).unwrap_or(0);
            format!("Port {} check", port)
        }

        // === Container operations ===
        "container_run" => {
            let image = args
                .get("image")
                .and_then(|v| v.as_str())
                .unwrap_or("container");
            format!("Container run {}", image)
        }
        "container_stop" => {
            let id = args
                .get("container")
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("container");
            format!("Container stop {}", id)
        }
        "container_list" => "Container list".to_string(),
        "container_logs" => {
            let id = args
                .get("container")
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("container");
            format!("Container logs {}", id)
        }
        "container_exec" => {
            let id = args
                .get("container")
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("container");
            format!("Container exec {}", id)
        }
        "container_build" => {
            let tag = args.get("tag").and_then(|v| v.as_str()).unwrap_or("image");
            format!("Container build {}", tag)
        }
        "container_images" => "Container images".to_string(),
        "container_pull" => {
            let image = args
                .get("image")
                .and_then(|v| v.as_str())
                .unwrap_or("image");
            format!("Container pull {}", image)
        }
        "container_remove" => {
            let id = args
                .get("container")
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("container");
            format!("Container remove {}", id)
        }
        "compose_up" => "Compose up".to_string(),
        "compose_down" => "Compose down".to_string(),

        // === Package managers ===
        "npm_install" => {
            let pkg = args.get("package").and_then(|v| v.as_str());
            match pkg {
                Some(p) => format!("npm install {}", p),
                None => "npm install".to_string(),
            }
        }
        "npm_run" => {
            let script = args
                .get("script")
                .and_then(|v| v.as_str())
                .unwrap_or("script");
            format!("npm run {}", script)
        }
        "npm_scripts" => "npm scripts".to_string(),
        "pip_install" => {
            let pkg = args.get("package").and_then(|v| v.as_str());
            match pkg {
                Some(p) => format!("pip install {}", p),
                None => "pip install".to_string(),
            }
        }
        "pip_list" => "pip list".to_string(),
        "pip_freeze" => "pip freeze".to_string(),
        "yarn_install" => {
            let pkg = args.get("package").and_then(|v| v.as_str());
            match pkg {
                Some(p) => format!("yarn add {}", p),
                None => "yarn install".to_string(),
            }
        }

        // === Browser automation ===
        "browser_fetch" => {
            let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("?");
            let short_url = if url.chars().count() > 40 {
                url.chars().take(40).collect::<String>()
            } else {
                url.to_string()
            };
            format!("Fetch {}", short_url)
        }
        "browser_screenshot" => {
            let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("page");
            let short_url = if url.chars().count() > 40 {
                url.chars().take(40).collect::<String>()
            } else {
                url.to_string()
            };
            format!("Screenshot {}", short_url)
        }
        "browser_pdf" => {
            let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("page");
            let short_url = if url.chars().count() > 40 {
                url.chars().take(40).collect::<String>()
            } else {
                url.to_string()
            };
            format!("PDF {}", short_url)
        }
        "browser_eval" => "Browser eval".to_string(),
        "browser_links" => {
            let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("page");
            let short_url = if url.chars().count() > 40 {
                url.chars().take(40).collect::<String>()
            } else {
                url.to_string()
            };
            format!("Links from {}", short_url)
        }

        // === Knowledge graph ===
        "knowledge_add" => {
            let entity = args
                .get("name")
                .or_else(|| args.get("entity"))
                .and_then(|v| v.as_str())
                .unwrap_or("entity");
            format!("Knowledge add '{}'", entity)
        }
        "knowledge_relate" => "Knowledge relate".to_string(),
        "knowledge_query" => {
            let query = extract_pattern(args).unwrap_or("?");
            format!("Knowledge query '{}'", query)
        }
        "knowledge_stats" => "Knowledge stats".to_string(),
        "knowledge_clear" => "Knowledge cleared".to_string(),
        "knowledge_remove" => {
            let entity = args
                .get("name")
                .or_else(|| args.get("entity"))
                .and_then(|v| v.as_str())
                .unwrap_or("entity");
            format!("Knowledge remove '{}'", entity)
        }
        "knowledge_export" => "Knowledge export".to_string(),

        // === Fallback ===
        _ => format!("{} ({}ms)", tool_name, duration_ms),
    }
}

/// Format a number with comma separators
fn format_number(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Generate the activity message for a running tool (tool name and
/// arguments are model-authored: control characters and newlines are collapsed
/// so the live spinner always stays on a single terminal line).
pub(crate) fn tool_activity_message(name: &str, args: &serde_json::Value) -> String {
    live::escape_controls_single_line(&tool_activity_text(name, args))
}

fn tool_activity_text(name: &str, args: &serde_json::Value) -> String {
    match name {
        "file_read" => format!("Reading {}...", extract_path(args).unwrap_or("file")),
        "file_write" | "file_create" => {
            format!("Writing {}...", extract_path(args).unwrap_or("file"))
        }
        "file_edit" => format!("Editing {}...", extract_path(args).unwrap_or("file")),
        "file_delete" => format!("Deleting {}...", extract_path(args).unwrap_or("file")),
        "shell_exec" => format!(
            "Running {}...",
            extract_command(args)
                .map(|c| {
                    let flat = live::escape_controls_single_line(c);
                    if flat.chars().count() > SHELL_SUMMARY_PREVIEW_CHARS {
                        flat.chars()
                            .take(SHELL_SUMMARY_PREVIEW_CHARS)
                            .collect::<String>()
                    } else {
                        flat
                    }
                })
                .unwrap_or_else(|| "command".to_string())
        ),
        "cargo_test" => "Running tests...".to_string(),
        "cargo_check" => "Checking project...".to_string(),
        "cargo_clippy" => "Running clippy...".to_string(),
        "cargo_fmt" => "Formatting code...".to_string(),
        "grep_search" | "ripgrep_search" => {
            format!("Searching '{}'...", extract_pattern(args).unwrap_or("?"))
        }
        "symbol_search" => format!(
            "Searching symbols '{}'...",
            extract_pattern(args).unwrap_or("?")
        ),
        "git_status" => "Checking git status...".to_string(),
        "git_diff" => "Getting diff...".to_string(),
        "git_log" => "Reading git log...".to_string(),
        "git_commit" => "Committing...".to_string(),
        "git_push" => "Pushing...".to_string(),
        "git_checkpoint" => "Creating checkpoint...".to_string(),
        "directory_tree" => format!("Listing {}...", extract_path(args).unwrap_or(".")),
        "glob_find" => format!("Finding {}...", extract_pattern(args).unwrap_or("files")),
        "http_request" => "Making HTTP request...".to_string(),
        "process_start" => "Starting process...".to_string(),
        "process_stop" => "Stopping process...".to_string(),
        "process_list" => "Listing processes...".to_string(),
        "process_logs" => "Fetching logs...".to_string(),
        "process_restart" => "Restarting process...".to_string(),
        "container_run" | "container_build" => "Running container...".to_string(),
        "container_stop" | "container_remove" => "Stopping container...".to_string(),
        "npm_install" | "pip_install" | "yarn_install" => "Installing packages...".to_string(),
        "npm_run" => "Running script...".to_string(),
        "browser_fetch" => "Fetching page...".to_string(),
        "browser_screenshot" => "Taking screenshot...".to_string(),
        "knowledge_add" | "knowledge_relate" => "Updating knowledge...".to_string(),
        "knowledge_query" => "Querying knowledge...".to_string(),
        _ => format!("{}...", name),
    }
}

/// Format a safety-block line preserving the exact blocked command, path, or reason
/// byte-for-byte in UTF-8 even under `--ascii` / `TERM=dumb` (transforming only the
/// leading decorative status icon to `[ERR]`).
pub fn format_safety_blocked_for_profile(
    message: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let body = render_content_for_profile(&live::escape_controls(message), profile);
    if profile.no_color || profile.ascii_only {
        let prefix =
            crate::ui::spinner::stop_icon_for_profile(crate::ui::spinner::StopKind::Error, profile);
        format!("{prefix} {body}")
    } else {
        format!("{} {}", "🚫".bright_red(), body)
    }
}

/// Print safety check failure
pub(crate) fn safety_blocked(message: &str) {
    // Raw stdout corrupts ratatui's alternate-screen frame. The safety result
    // is already delivered through the agent event/message path in TUI mode.
    if should_suppress_output() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    println!("{}", format_safety_blocked_for_profile(message, &profile));
}

/// Print thinking/reasoning output.
///
/// `inline`: streamed reasoning deltas — only the `--verbose` stream uses
/// this now. A whole reasoning block (`inline == false`) prints in full under
/// `--verbose`; otherwise as ONE line (first line, capped, plus its size) —
/// a model's full chain of thought filled whole screens (0.9.1).
pub(crate) fn thinking(text: &str, inline: bool) {
    // should_suppress_output() covers quiet + JSON + TUI. The TUI case is
    // critical: a raw stdout print here corrupts the rendered frame (reasoning
    // text bleeds across pane borders). is_compact() is additionally suppressed.
    if is_compact() || should_suppress_output() {
        return;
    }

    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    // Reasoning is model text: escape terminal controls and strip ANSI under NO_COLOR,
    // while preserving UTF-8 content verbatim (`CT-1`).
    let escaped = live::escape_controls(text);
    let text = &render_content_for_profile(&escaped, &profile);

    if !inline && !is_verbose() {
        let raw_summary = live::reasoning_summary_line(text);
        let line = render_content_for_profile(&raw_summary, &profile);
        if is_plain_mode() || profile.no_color {
            print!("Thinking: {}\r\n", line);
        } else {
            print!("\r\x1b[2K{} {}\r\n", "Thinking:".dimmed(), line.dimmed());
        }
        io::stdout().flush().ok();
        return;
    }

    // Replace \n with \r\n so newlines in thinking text reset to column 0
    let safe = text.replace('\n', "\r\n");
    if inline {
        // Inline reasoning streams without a trailing newline.
        note_streamed_text(&safe);
    }
    if is_plain_mode() || profile.no_color {
        // Plain / NO_COLOR mode: zero ANSI escape codes
        if inline {
            print!("{}", safe);
        } else {
            print!("Thinking: {}\r\n", safe);
        }
        io::stdout().flush().ok();
    } else if inline {
        if is_verbose() {
            print!("{}", safe.bright_black());
        } else {
            print!("{}", safe.dimmed());
        }
        io::stdout().flush().ok();
    } else {
        let prefix = if profile.ascii_only {
            "Thinking:".bright_magenta()
        } else {
            "💭 Thinking:".bright_magenta()
        };
        print!("\r\x1b[2K{} {}\r\n", prefix, safe.bright_black());
        io::stdout().flush().ok();
    }
}

/// Print thinking prefix (for streaming)
pub(crate) fn thinking_prefix() {
    if should_suppress_output() {
        return;
    }
    if !is_compact() {
        let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let profile = output_accessibility_profile();
        if is_plain_mode() || profile.no_color {
            print!("Thinking: ");
        } else {
            print!("\r\x1b[2K{} ", "Thinking:".dimmed());
        }
        io::stdout().flush().ok();
    }
}

/// Print intent detection message
#[cfg(test)]
pub(crate) fn intent_without_action() {
    if should_suppress_output() {
        return;
    }
    if !is_compact() {
        let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let profile = output_accessibility_profile();
        if is_plain_mode() || profile.no_color || profile.ascii_only {
            let line = format_output_status_for_profile(
                crate::ui::spinner::StopKind::Warn,
                "Model described intent but didn't act - prompting for action...",
                &profile,
            );
            println!("{line}");
        } else {
            print!(
                "\r\x1b[2K{}\n",
                "🔄 Model described intent but didn't act - prompting for action..."
                    .bright_yellow()
            );
        }
        io::stdout().flush().ok();
    }
}

/// Show detailed no-action recovery info (verbose mode or when content is short).
pub(crate) fn intent_without_action_detail(
    model_said: &str,
    correction: &str,
    attempt: usize,
    total: usize,
) {
    if is_tui_active() || is_compact() || is_quiet() || is_json_mode() {
        return;
    }
    if !is_verbose() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();

    // Show what the model said (capped at a word boundary; the old check
    // compared byte length against a char cut, so multi-byte text got a
    // spurious ellipsis).
    let flat_said = model_said.split_whitespace().collect::<Vec<_>>().join(" ");
    let preview = render_content_for_profile(
        &live::escape_controls(&cap_at_word(&flat_said, 120)),
        &profile,
    );
    let corr_preview = render_content_for_profile(
        &live::escape_controls(&cap_at_word(correction.lines().next().unwrap_or(""), 160)),
        &profile,
    );

    if is_plain_mode() || profile.no_color {
        println!("  Model: {preview}");
        println!("  [WARN] Action: {corr_preview} ({attempt}/{total})");
    } else {
        print!("\r\x1b[2K  {} {}\n", "Model:".dimmed(), preview.dimmed());
        print!(
            "\r\x1b[2K  {} {} ({}/{})\n",
            "Action:".bright_yellow(),
            corr_preview,
            attempt,
            total
        );
    }
    io::stdout().flush().ok();
}

/// Show what the smart fallback decided to do.
pub(crate) fn smart_fallback_action(tool_name: &str, tool_args: &str) {
    if is_tui_active() || is_compact() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    let raw_preview: String = tool_args.chars().take(80).collect();
    let safe_tool = render_content_for_profile(&live::escape_controls(tool_name), &profile);
    let args_preview = render_content_for_profile(&live::escape_controls(&raw_preview), &profile);
    if is_plain_mode() || profile.no_color {
        println!("  [INFO] Auto: {} {}", safe_tool, args_preview);
    } else if profile.ascii_only {
        print!(
            "\r\x1b[2K  {} {} {}\n",
            "-> Auto:".bright_cyan(),
            safe_tool.bright_cyan(),
            args_preview.dimmed()
        );
    } else {
        print!(
            "\r\x1b[2K  {} {} {}\n",
            "↪ Auto:".bright_cyan(),
            safe_tool.bright_cyan(),
            args_preview.dimmed()
        );
    }
    io::stdout().flush().ok();
}

/// Format the one-line marker shown when the completion gate blocks a
/// completion attempt. Pure so tests can assert the emitted content: gate
/// rejections otherwise travel only as pushed user messages, invisible in
/// `run` logs (TB 3.0 loop 11: a benchmark log gave no evidence the gate or
/// the adversarial audit ever fired). Multiline directives are flattened and
/// capped — never print full directive bodies.
pub(crate) fn gate_blocked_line(reason: &str) -> String {
    // A policy-envelope gate carries its own one-line reason in the header
    // (`[POLICY kind=gate retryable=… reason="…"]`): lead with that instead
    // of printing the raw header, then the body's first sentence. The old
    // flat 120-char cut printed the header and chopped the message
    // mid-word ("…but you ha…", UX field test 0.9.0).
    let (headline, body) = match reason.trim_start().strip_prefix("[POLICY ") {
        Some(rest) => {
            let (header, body) = rest.split_once('\n').unwrap_or((rest, ""));
            let headline = header
                .split_once("reason=\"")
                .and_then(|(_, r)| r.rsplit_once('"').map(|(r, _)| r.to_string()));
            (headline, body)
        }
        None => (None, reason),
    };
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    // First sentence of the body: up to the first ". " (keeping the period).
    let sentence = match flat.find(". ") {
        Some(end) => &flat[..=end],
        None => flat.as_str(),
    };
    let text = match (headline.as_deref(), sentence.is_empty()) {
        (Some(h), false) => format!("{h} — {sentence}"),
        (Some(h), true) => h.to_string(),
        (None, _) => sentence.to_string(),
    };
    format!(
        "[gate] completion blocked: {}",
        cap_at_word(&text, GATE_LINE_MAX_CHARS)
    )
}

/// Longest gate-blocked preview, in chars (plus an ellipsis when cut).
const GATE_LINE_MAX_CHARS: usize = 200;

/// Cap `text` at `max` chars, cutting at the last word boundary when there is
/// one, with an ellipsis only when something was cut.
fn cap_at_word(text: &str, max: usize) -> String {
    cap_at_word_with_ellipsis(text, max, "…")
}

fn cap_at_word_with_ellipsis(text: &str, max: usize, ellipsis: &str) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    let cut = match head.rfind(' ') {
        Some(space) if space > max / 2 => head[..space].trim_end().to_string(),
        _ => head,
    };
    format!("{cut}{ellipsis}")
}

/// Format the completion-gate blocked line honoring `profile` (ASCII chrome `--` / `...`
/// under `ascii_only` while preserving UTF-8 identifiers and filenames byte-for-byte).
pub fn format_gate_blocked_for_profile(
    reason: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let (headline, body) = match reason.trim_start().strip_prefix("[POLICY ") {
        Some(rest) => {
            let (header, body) = rest.split_once('\n').unwrap_or((rest, ""));
            let headline = header
                .split_once("reason=\"")
                .and_then(|(_, r)| r.rsplit_once('"').map(|(r, _)| r.to_string()));
            (headline, body)
        }
        None => (None, reason),
    };
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let sentence = match flat.find(". ") {
        Some(end) => &flat[..=end],
        None => flat.as_str(),
    };
    let sep = if profile.ascii_only { " -- " } else { " — " };
    let ellipsis = if profile.ascii_only { "..." } else { "…" };
    let text = match (headline.as_deref(), sentence.is_empty()) {
        (Some(h), false) => format!("{h}{sep}{sentence}"),
        (Some(h), true) => h.to_string(),
        (None, _) => sentence.to_string(),
    };
    let capped = cap_at_word_with_ellipsis(&text, GATE_LINE_MAX_CHARS, ellipsis);
    let safe = render_content_for_profile(&live::escape_controls(&capped), profile);
    format!("[gate] completion blocked: {safe}")
}

/// Print a single visible line when the completion gate blocks completion.
/// Same mode-gating as the other run-mode intervention markers.
pub(crate) fn gate_blocked(reason: &str) {
    if is_tui_active() || is_compact() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    let line = format_gate_blocked_for_profile(reason, &profile);
    if profile.no_color {
        println!("[WARN] {line}");
    } else {
        println!("{}", line.bright_yellow());
    }
    io::stdout().flush().ok();
}

/// Format the one-line marker shown when the requirements audit returns a
/// verdict. `verdict` is `RequirementsAudit::marker_label` — `ALL ADDRESSED`,
/// `UNADDRESSED(n)`, or `unparseable`.
pub(crate) fn audit_verdict_line(verdict: &str) -> String {
    format!("[audit] verdict: {verdict}")
}

/// Print the requirements-audit verdict as a single visible line. The verdict
/// used to log at info!/warn! only, which `run` mode does not show.
pub(crate) fn audit_verdict(verdict: &str) {
    if is_tui_active() || is_compact() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    let line = render_output_for_profile(&audit_verdict_line(verdict), &profile);
    if profile.no_color {
        println!("{line}");
    } else {
        println!("{}", line.bright_yellow());
    }
    io::stdout().flush().ok();
}

/// Format the one-line marker for a done-check verdict (`agent::done_check`).
pub(crate) fn done_check_verdict_line(verdict: &str) -> String {
    format!("[done-check] {verdict}")
}

/// Print a done-check verdict as a single visible line (same mode-gating as
/// the other run-mode intervention markers).
pub(crate) fn done_check_verdict(verdict: &str) {
    if is_tui_active() || is_compact() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    let line = render_output_for_profile(&done_check_verdict_line(verdict), &profile);
    if profile.no_color {
        println!("{line}");
    } else {
        println!("{}", line.bright_yellow());
    }
    io::stdout().flush().ok();
}

/// Format the one-line marker for the deterministic citation check.
pub(crate) fn citation_check_line(detail: &str) -> String {
    format!("[citations] {detail}")
}

/// Format the citation-check line honoring `profile` while preserving cited UTF-8
/// file paths and line diagnostics byte-for-byte.
pub fn format_citation_check_for_profile(
    detail: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    render_content_for_profile(
        &live::escape_controls(&citation_check_line(detail)),
        profile,
    )
}

/// Print the citation-check outcome as a single visible line (same channel
/// and suppression rules as the requirements-audit verdict).
pub(crate) fn citation_check(detail: &str) {
    if is_tui_active() || is_compact() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    let line = format_citation_check_for_profile(detail, &profile);
    if profile.no_color {
        println!("{line}");
    } else {
        println!(
            "{}",
            hyperlink::linkify_for_terminal(&line.bright_yellow().to_string())
        );
    }
    io::stdout().flush().ok();
}

fn rewrite_reading_plan_separators_to_ascii(rest: &str) -> String {
    let mut out = String::with_capacity(rest.len());
    let mut rem = rest;
    while let Some(pos) = rem.find(" · ") {
        out.push_str(&rem[..pos]);
        let after = &rem[pos + " · ".len()..];
        let digits = after.chars().take_while(|c| c.is_ascii_digit()).count();
        if let Some(stripped) = after.strip_prefix("… (+") {
            out.push_str(" * ... (+");
            rem = stripped;
        } else if digits > 0 && after[digits..].starts_with(". ") {
            out.push_str(" * ");
            rem = after;
        } else {
            out.push_str(" · ");
            rem = after;
        }
    }
    out.push_str(rem);
    out
}

fn rewrite_inventory_line_chrome_to_ascii(line: &str) -> String {
    if let Some(root) = line.strip_prefix("Repository inventory — ") {
        return format!("Repository inventory -- {root}");
    }
    if line.starts_with("  files: ") {
        return line.replace(" · ", " * ");
    }
    if line.starts_with("  private_root_refused: ") || line.starts_with("  walk_errors: ") {
        return line.replacen(" — ", " -- ", 1);
    }
    for prefix in [
        "  invalid_utf8_paths: ",
        "  refused_files: ",
        "  unreadable, not counted: ",
    ] {
        if line.starts_with(prefix) {
            let step = line.replacen(" — ", " -- ", 1);
            return if let Some((head, tail)) = step.rsplit_once(", … (+") {
                format!("{head}, ... (+{tail}")
            } else {
                step
            };
        }
    }
    if line.starts_with("  entry points: ") {
        return if let Some((head, tail)) = line.rsplit_once(", … (+") {
            format!("{head}, ... (+{tail}")
        } else {
            line.to_string()
        };
    }
    if let Some(rest) = line.strip_prefix("    … (+") {
        return format!("    ... (+{rest}");
    }
    if let Some(rest) = line.strip_prefix("  reading plan: ") {
        return format!(
            "  reading plan: {}",
            rewrite_reading_plan_separators_to_ascii(rest)
        );
    }
    if line.starts_with("  review scope: ") {
        if let Some((left, right)) = line.rsplit_once(" → ") {
            if right.contains(" relevant files") {
                return format!("{left} -> {right}");
            }
        }
    }
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && trimmed[digits..].starts_with(". ") {
        if let Some((left, right)) = line.rsplit_once(" — ") {
            if right.starts_with("imported by ") || right.contains(" lines") {
                return format!("{left} -- {right}");
            }
        }
    }
    // Generic list / table chrome decorations (preserving all cell/item prose & filenames).
    let is_pure_box_border = !trimmed.is_empty()
        && trimmed.chars().all(|c| {
            matches!(
                c,
                '─' | '━'
                    | '═'
                    | '│'
                    | '┃'
                    | '┌'
                    | '┐'
                    | '└'
                    | '┘'
                    | '├'
                    | '┤'
                    | '┬'
                    | '┴'
                    | '┼'
                    | '╭'
                    | '╮'
                    | '╰'
                    | '╯'
                    | ' '
            )
        });
    if is_pure_box_border {
        return crate::ui::theme::sanitize_for_ascii(line);
    }
    if trimmed.starts_with('│') && trimmed.ends_with('│') {
        let mut chars: Vec<char> = line.chars().collect();
        for ch in &mut chars {
            if *ch == '│' {
                *ch = '|';
            }
        }
        return chars.into_iter().collect();
    }
    for (u_bullet, a_bullet) in [
        ("• ☐ ", "* [ ] "),
        ("• ☑ ", "* [x] "),
        ("• ", "* "),
        ("✓ ", "[OK] "),
        ("✔ ", "[OK] "),
        ("✅ ", "[OK] "),
        ("✗ ", "[ERR] "),
        ("✘ ", "[ERR] "),
        ("❌ ", "[ERR] "),
        ("⚠ ", "[WARN] "),
    ] {
        if let Some(rest) = trimmed.strip_prefix(u_bullet) {
            return format!("{indent}{a_bullet}{rest}");
        }
    }
    line.to_string()
}

/// Format repository review inventory text honoring `profile`: converts only UI chrome
/// icons/borders/delimiters to ASCII under `ascii_only` while preserving all UTF-8
/// workspace roots, filenames, and paths byte-for-byte.
pub fn format_review_inventory_for_profile(
    text: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let safe_body = render_content_for_profile(&live::escape_controls(text), profile);
    let body = if profile.ascii_only {
        safe_body
            .split('\n')
            .map(rewrite_inventory_line_chrome_to_ascii)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        safe_body
    };
    if profile.no_color {
        format!("[INFO] {body}")
    } else if profile.ascii_only {
        format!("[docs] {body}").bright_cyan().to_string()
    } else {
        hyperlink::linkify_for_terminal(&format!("📚 {body}").bright_cyan().to_string())
    }
}

/// Print the repository inventory a review starts from (text modes only;
/// stream-json carries it as a `review_inventory` turn decision).
pub(crate) fn review_inventory(text: &str) {
    if is_tui_active() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    println!("{}", format_review_inventory_for_profile(text, &profile));
    io::stdout().flush().ok();
}

/// Format one line of review shard-reading progress honoring `profile`: converts only
/// the decorative prefix badge to ASCII under `ascii_only` while preserving all UTF-8
/// shard filenames and details byte-for-byte.
pub fn format_review_shard_progress_for_profile(
    text: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let clean = render_content_for_profile(&live::escape_controls(text), profile);
    if profile.no_color {
        format!("[INFO] {clean}")
    } else if profile.ascii_only {
        format!("[docs] {clean}").bright_cyan().to_string()
    } else {
        format!("📚 {clean}").bright_cyan().to_string()
    }
}

/// One line of review shard-reading progress (text mode only; stream-json
/// carries the same text as a `turn_decision` event, the TUI as a status).
pub(crate) fn review_shard_progress(text: &str) {
    if is_tui_active() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    println!(
        "{}",
        format_review_shard_progress_for_profile(text, &profile)
    );
    io::stdout().flush().ok();
}

/// Whether live streamed prose uses Unicode Markdown decorations (`•`, `─`, `│`, `☐`, `☑`)
/// and ANSI terminal styling: requires an interactive colour terminal with neither
/// `--no-color`/`NO_COLOR` nor `--ascii`/`SELFWARE_ASCII` active.
pub(crate) fn markdown_styled() -> bool {
    let profile = output_accessibility_profile();
    !is_plain_mode()
        && !profile.no_color
        && !profile.ascii_only
        && colored::control::SHOULD_COLORIZE.should_colorize()
}

fn is_markdown_fence_line(trimmed: &str) -> bool {
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

fn rewrite_single_styled_markdown_line_chrome_to_ascii(
    raw_line: &str,
    rendered_chunk: String,
    was_in_fence: bool,
    toggles_fence: bool,
) -> String {
    if rendered_chunk.is_empty() || was_in_fence || toggles_fence {
        return rendered_chunk;
    }
    let escaped = live::escape_controls(raw_line);
    let trimmed = escaped.trim_start();

    // 1. Synthetic 40-char horizontal rule (`─` -> `-`).
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 3
        && (compact.chars().all(|c| c == '-')
            || compact.chars().all(|c| c == '*')
            || compact.chars().all(|c| c == '_'))
    {
        return rendered_chunk.replacen(&"─".repeat(40), &"-".repeat(40), 1);
    }

    // 2. Synthetic bullet & task-list checkbox markers (`•` -> `*`, `☐` -> `[ ]`, `☑` -> `[x]`).
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(bullet) {
            if rest.starts_with("[ ] ") {
                return rendered_chunk.replacen("• ☐ ", "* [ ] ", 1);
            } else if rest.starts_with("[x] ") {
                return rendered_chunk.replacen("• ☑ ", "* [x] ", 1);
            } else {
                return rendered_chunk.replacen("• ", "* ", 1);
            }
        }
    }

    // 3. Synthetic blockquote vertical bar (`│ ` -> `| `).
    if trimmed.starts_with('>') {
        if rendered_chunk.contains("\x1b[2m│ \x1b[0m") {
            return rendered_chunk.replacen("\x1b[2m│ \x1b[0m", "\x1b[2m| \x1b[0m", 1);
        }
        return rendered_chunk.replacen("│ ", "| ", 1);
    }

    rendered_chunk
}

fn render_markdown_linked_for_profile(
    text: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
    allow_ansi_color: bool,
    linker: Option<hyperlink::Linker>,
) -> String {
    let styled = allow_ansi_color && !profile.no_color;
    if !styled {
        let raw = live::render_prose_linked(text, false, None);
        return render_content_for_profile(&raw, profile);
    }
    if !profile.ascii_only {
        let rendered = live::render_prose_linked(text, true, linker);
        return render_content_for_profile(&rendered, profile);
    }

    let mut renderer = live::ProseRenderer::new(true).with_linker(linker);
    let mut in_fence = false;
    let mut out = String::with_capacity(text.len() + 64);
    for raw_line in text.split('\n') {
        let clean_raw = raw_line.trim_end_matches('\r');
        let escaped_trim = live::escape_controls(clean_raw);
        let toggles_fence = is_markdown_fence_line(escaped_trim.trim_start());
        let was_in_fence = in_fence;
        if toggles_fence {
            in_fence = !in_fence;
        }
        let chunk = renderer.push(&format!("{clean_raw}\n"));
        out.push_str(&rewrite_single_styled_markdown_line_chrome_to_ascii(
            clean_raw,
            chunk,
            was_in_fence,
            toggles_fence,
        ));
    }
    out.push_str(&renderer.finish());
    render_content_for_profile(&out, profile)
}

/// Render Markdown text honoring `profile`:
/// - Under `no_color`: emits zero ANSI escapes and preserves all UTF-8 text byte-for-byte.
/// - Under `ascii_only` (with colour enabled): renders ANSI Markdown styling while converting
///   ONLY synthetic Markdown chrome decorations (`•` -> `*`, `☐` -> `[ ]`, `☑` -> `[x]`,
///   `─` horizontal rule -> `-`, `│` quote bar -> `|`), preserving ALL prose, inline code
///   spans, fenced code blocks, diffs, and filenames byte-for-byte in UTF-8.
pub fn render_markdown_for_profile(
    text: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    render_markdown_linked_for_profile(text, profile, !profile.no_color, None)
}

/// Print final answer — exactly once.
///
/// Text mode streams prose live (rendered line by line, see
/// [`live`]); what reached the screen is recorded in the answer ledger.
/// Here only the part of `content` the user has NOT seen is printed: all of
/// it when nothing was streamed (a cached response, a non-streaming call, a
/// plan-mode summary), the tail when a note was appended to a streamed
/// answer, nothing when the answer is already on screen. The old rule —
/// "streaming mode never prints" — lost every answer that did not stream.
pub(crate) fn final_answer(content: &str) {
    if should_suppress_output() {
        return;
    }
    let visible = crate::agent::visible_response_text(content);
    if visible.trim().is_empty() {
        return;
    }
    let Some(part) = live::unshown_part(&visible) else {
        return;
    };
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    if is_plain_mode() || is_json_mode() {
        // In plain/JSON mode, emit only the content with no prefix, decoration,
        // or ASCII transliteration so UTF-8 completions and machine-readable output
        // remain verbatim (`CT-1`).
        println!("{}", render_content_for_profile(&part, &profile));
    } else if profile.no_color {
        let body = render_content_for_profile(part.trim_end_matches('\n'), &profile);
        if is_compact() || is_streaming_mode() {
            println!("{body}");
        } else if body.contains('\n') {
            println!("Final answer:\n{body}");
        } else {
            println!("Final answer: {body}");
        }
    } else {
        let allow_ansi_color =
            !is_plain_mode() && colored::control::SHOULD_COLORIZE.should_colorize();
        let linker = (allow_ansi_color && !profile.no_color && !profile.ascii_only)
            .then(hyperlink::Linker::for_terminal)
            .flatten();
        let clean_rendered =
            render_markdown_linked_for_profile(&part, &profile, allow_ansi_color, linker);
        let body = clean_rendered.trim_end_matches('\n').replace('\n', "\r\n");
        if is_compact() || is_streaming_mode() {
            // Streaming mode: the answer reads like the prose streamed
            // around it, without a label.
            print!("\r\x1b[2K{}\r\n", body);
        } else if body.contains('\n') {
            print!(
                "\r\x1b[2K{}\r\n{}\r\n",
                "Final answer:".bright_green(),
                body
            );
        } else {
            print!("\r\x1b[2K{} {}\r\n", "Final answer:".bright_green(), body);
        }
    }
    io::stdout().flush().ok();
    live::record_shown_prose(&visible, false);
}

/// Format a file diff block honoring `profile` (`no_color` + `ascii_only` on UI chrome
/// while preserving UTF-8 file paths and code lines verbatim).
pub fn format_file_diff_for_profile(
    path: &str,
    old_content: &str,
    new_content: &str,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> Option<String> {
    let safe_path = render_content_for_profile(&live::escape_controls(path), profile);
    let old_lines: Vec<&str> = old_content.lines().collect();
    let new_lines: Vec<&str> = new_content.lines().collect();

    let mut diff_lines: Vec<String> = Vec::new();
    let max_diff_lines = 30;
    let fmt_added = |line: &str| -> String {
        let safe = render_content_for_profile(&live::escape_controls(line), profile);
        if profile.no_color {
            format!("  + {safe}")
        } else {
            format!("  {} {}", "+".bright_green(), safe.bright_green())
        }
    };
    let fmt_deleted = |line: &str| -> String {
        let safe = render_content_for_profile(&live::escape_controls(line), profile);
        if profile.no_color {
            format!("  - {safe}")
        } else {
            format!("  {} {}", "-".bright_red(), safe.bright_red())
        }
    };

    let mut i = 0;
    let mut j = 0;
    while i < old_lines.len() || j < new_lines.len() {
        if diff_lines.len() >= max_diff_lines {
            let more_marker = if profile.ascii_only || profile.no_color {
                "...".to_string()
            } else {
                "…".dimmed().to_string()
            };
            diff_lines.push(format!("  {more_marker} more changes..."));
            break;
        }

        if i < old_lines.len() && j < new_lines.len() && old_lines[i] == new_lines[j] {
            i += 1;
            j += 1;
            continue;
        }

        // Prefer direct 1-to-1 line replacement when the immediately following
        // lines already match (or both files reach EOF together), so changing a
        // line like `return high` -> `return low` never greedily matches another
        // identical `return high` several lines below.
        let is_direct_one_line_replacement = i < old_lines.len()
            && j < new_lines.len()
            && ((i + 1 == old_lines.len() && j + 1 == new_lines.len())
                || (i + 1 < old_lines.len()
                    && j + 1 < new_lines.len()
                    && old_lines[i + 1] == new_lines[j + 1]));
        if is_direct_one_line_replacement {
            diff_lines.push(fmt_deleted(old_lines[i]));
            diff_lines.push(fmt_added(new_lines[j]));
            i += 1;
            j += 1;
            continue;
        }

        let mut found_sync = false;
        for lookahead in 1..10 {
            if j + lookahead < new_lines.len()
                && i < old_lines.len()
                && old_lines[i] == new_lines[j + lookahead]
            {
                for line in new_lines.iter().skip(j).take(lookahead) {
                    diff_lines.push(fmt_added(line));
                }
                j += lookahead;
                found_sync = true;
                break;
            }
            if i + lookahead < old_lines.len()
                && j < new_lines.len()
                && old_lines[i + lookahead] == new_lines[j]
            {
                for line in old_lines.iter().skip(i).take(lookahead) {
                    diff_lines.push(fmt_deleted(line));
                }
                i += lookahead;
                found_sync = true;
                break;
            }
        }

        if !found_sync {
            if i < old_lines.len() {
                diff_lines.push(fmt_deleted(old_lines[i]));
                i += 1;
            }
            if j < new_lines.len() {
                diff_lines.push(fmt_added(new_lines[j]));
                j += 1;
            }
        }
    }

    if diff_lines.is_empty() {
        return None;
    }

    let mut out = String::new();
    if profile.ascii_only || profile.no_color {
        out.push_str(&format!("  --- {safe_path}\n"));
        for line in &diff_lines {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str("  ---");
    } else {
        out.push_str(&format!(
            "\r\x1b[2K  {} {}\n",
            "┌─".dimmed(),
            safe_path.dimmed()
        ));
        for line in &diff_lines {
            out.push_str(&format!("\r\x1b[2K{line}\n"));
        }
        out.push_str(&format!("\r\x1b[2K  {}", "└─".dimmed()));
    }
    Some(out)
}

/// Display a color-coded diff for file edits/writes.
/// Shows deleted lines in red and added lines in green.
pub(crate) fn display_file_diff(path: &str, old_content: &str, new_content: &str) {
    if is_tui_active() || is_compact() || is_quiet() || is_json_mode() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    if let Some(rendered) = format_file_diff_for_profile(path, old_content, new_content, &profile) {
        println!("{rendered}");
        io::stdout().flush().ok();
    }
}

/// Print task completed message.
///
/// Replaced by the structured failure-mode classifier in
/// `src/agent/failure_mode.rs::cli_banner` for the main agent path.
/// Kept here as `#[allow(dead_code)]` because integration tests and
/// future entry points may still want a generic completion banner.
#[allow(dead_code)]
pub(crate) fn task_completed() {
    if should_suppress_output() || is_compact() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    if is_plain_mode() {
        println!("Task completed successfully!");
    } else if profile.no_color || profile.ascii_only {
        println!(
            "{}",
            format_output_status_for_profile(
                crate::ui::spinner::StopKind::Success,
                "Task completed successfully!",
                &profile
            )
        );
    } else {
        println!("{}", "✅ Task completed successfully!".bright_green());
    }
}

/// Print verification report
pub(crate) fn verification_report(report: &str, passed: bool) {
    if should_suppress_output() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    // Replace \n with \r\n for proper column reset while preserving UTF-8 source diagnostics
    let safe = render_content_for_profile(report, &profile).replace('\n', "\r\n");
    if is_verbose() {
        // Full report in verbose mode
        print!("{}\r\n", safe);
        io::stdout().flush().ok();
    } else if !is_compact() {
        // Summary in normal mode
        if passed {
            if is_plain_mode() {
                print!("\rVerification passed\r\n");
            } else if profile.no_color || profile.ascii_only {
                let line = format_output_status_for_profile(
                    crate::ui::spinner::StopKind::Success,
                    "Verification passed",
                    &profile,
                );
                print!("{line}\r\n");
            } else {
                print!("\r\x1b[2K{}\r\n", "✓ Verification passed".bright_green());
            }
            io::stdout().flush().ok();
        } else {
            // Always show failures
            print!("{}\r\n", safe);
            io::stdout().flush().ok();
        }
    } else {
        // Compact: only show failures
        if !passed {
            print!("{}\r\n", safe);
            io::stdout().flush().ok();
        }
    }
}

/// Print debug output for per-turn LLM responses.
///
/// Gated on the unified [`crate::config::DebugConfig`] `turns` channel so the
/// `--debug=turns` CLI flag (and the legacy `SELFWARE_DEBUG` /
/// `SELFWARE_DEBUG_TURNS` env vars) actually disable this output when not set.
/// Verbose mode (`-v`) is preserved as a friendly opt-in for interactive use.
///
/// In `--output-format json`/`stream-json` mode the block is routed to
/// STDERR: stdout must carry ONLY valid machine-readable JSON, so a
/// diagnostic that would interleave with the JSON events goes to the
/// diagnostic sink instead (2026-09-22 container e2e finding — with `-v` on,
/// 8/23 stream-json lines were non-JSON `=== DEBUG ===` blocks).
pub(crate) fn debug_output(debug: &crate::config::DebugConfig, label: &str, content: &str) {
    if is_quiet() || is_tui_active() {
        return;
    }
    if is_verbose() || debug.should_log_turns() {
        let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let profile = output_accessibility_profile();
        let clean_label = render_output_for_profile(label, &profile);
        let clean_content = render_content_for_profile(content, &profile);
        let header = format!("=== DEBUG: {} ===", clean_label);
        let footer = "=== END DEBUG ===";
        let (hdr, ftr) = if profile.no_color {
            (header, footer.to_string())
        } else {
            (
                header.bright_magenta().to_string(),
                footer.bright_magenta().to_string(),
            )
        };
        match diagnostic_sink() {
            DiagnosticSink::Stderr => {
                eprintln!("{hdr}");
                eprintln!("{clean_content}");
                eprintln!("{ftr}");
            }
            DiagnosticSink::Stdout => {
                println!("{hdr}");
                println!("{clean_content}");
                println!("{ftr}");
            }
        }
    }
}

// ============================================================================
// Multi-Phase Progress Display
// ============================================================================

use std::time::{Duration, Instant};

/// Phase status for progress tracking
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PhaseStatus {
    Pending,
    Active,
    Completed,
    Failed,
}

/// A phase in the multi-step progress
#[derive(Debug, Clone)]
pub struct ProgressPhase {
    pub name: String,
    pub status: PhaseStatus,
    pub progress: f64,
}

/// Multi-step progress tracker with ETA
pub struct TaskProgress {
    pub(crate) phases: Vec<ProgressPhase>,
    current_phase: usize,
    start_time: Instant,
    /// Phases are being appended as the run goes (one per agent step), so
    /// there is no known total: a "[6/6] 83% ETA ~6s" line was invented
    /// arithmetic (UX field test, 0.9.0). Rendered as step + elapsed only.
    open_ended: bool,
}

impl TaskProgress {
    /// Create a new task progress tracker with given phase names
    pub(crate) fn new(phase_names: &[&str]) -> Self {
        Self {
            phases: phase_names
                .iter()
                .map(|name| ProgressPhase {
                    name: name.to_string(),
                    status: PhaseStatus::Pending,
                    progress: 0.0,
                })
                .collect(),
            current_phase: 0,
            start_time: Instant::now(),
            open_ended: false,
        }
    }

    /// A tracker whose total is unknown from the start: an agent run knows
    /// only its first phase (planning) before the first turn, and every later
    /// step is appended as it is taken. Renders "Planning · 3s elapsed"
    /// instead of the "[1/1] Planning [░░░░] 0%" bar, whose 1/1 total and 0%
    /// were invented (UX field test, 0.9.1 headless `-p` start).
    pub(crate) fn open_ended(phase_names: &[&str]) -> Self {
        Self {
            open_ended: true,
            ..Self::new(phase_names)
        }
    }

    /// The honest line for an open-ended run: the current phase and the time
    /// elapsed — no total, percentage or ETA (none of which is known).
    /// Between phases (the last one just completed, the next not yet begun)
    /// it names the phase that finished rather than claiming the run is done.
    pub(crate) fn open_ended_line(&self) -> String {
        let finished;
        let name = match self.current_phase_name() {
            Some(name) => name,
            None => match self.phases.last() {
                Some(last) => {
                    finished = format!("{} done", last.name);
                    finished.as_str()
                }
                None => "Waiting",
            },
        };
        let secs = self.start_time.elapsed().as_secs();
        let elapsed = if secs >= 60 {
            format!("{}m {:02}s", secs / 60, secs % 60)
        } else {
            format!("{secs}s")
        };
        format!("{name} · {elapsed} elapsed")
    }

    /// Whether phases are appended as the run goes (no known total).
    #[cfg(test)]
    pub(crate) fn is_open_ended(&self) -> bool {
        self.open_ended
    }

    /// Start the current phase
    pub(crate) fn start_phase(&mut self) {
        if self.current_phase < self.phases.len() {
            self.phases[self.current_phase].status = PhaseStatus::Active;
            self.print_progress();
        }
    }

    /// Update progress of the current phase (0.0 to 1.0)
    ///
    /// No production caller supplies a partial fraction any more: the display
    /// derives progress from whole phases being completed, because nothing in
    /// the loop actually knows how far through a step or a planning turn it is.
    /// The setter is kept for the tests that pin clamping and per-phase display.
    #[cfg(test)]
    pub(crate) fn update_progress(&mut self, progress: f64) {
        if self.current_phase < self.phases.len() {
            self.phases[self.current_phase].progress = progress.clamp(0.0, 1.0);
            // Only print in verbose mode for incremental updates
            if is_verbose() {
                self.print_progress();
            }
        }
    }

    /// Complete current phase and move to next
    pub(crate) fn complete_phase(&mut self) {
        if self.current_phase < self.phases.len() {
            self.phases[self.current_phase].status = PhaseStatus::Completed;
            self.phases[self.current_phase].progress = 1.0;
            self.current_phase += 1;
            if self.current_phase < self.phases.len() {
                self.phases[self.current_phase].status = PhaseStatus::Active;
            }
            self.print_progress();
        }
    }

    /// Mark current phase as failed
    pub(crate) fn fail_phase(&mut self) {
        if self.current_phase < self.phases.len() {
            self.phases[self.current_phase].status = PhaseStatus::Failed;
            self.print_progress();
        }
    }

    /// Append a discovered phase and make it the active one.
    ///
    /// Phases are discovered as a run proceeds — an execution step only exists
    /// once it is taken — so the tracker grows instead of being fixed up front.
    /// Two invariants keep this honest: at most one phase is Active at a time
    /// (any still-active phase is completed first), and the timeline is
    /// append-only, so `[n/N]` never visibly rewrites history.
    ///
    /// Re-entering the phase that is already active is a no-op, so retrying the
    /// same step does not leave duplicate entries.
    pub(crate) fn begin_phase(&mut self, name: &str) -> usize {
        if let Some(current) = self.phases.get(self.current_phase) {
            if current.name == name && current.status == PhaseStatus::Active {
                return self.current_phase;
            }
        }
        if let Some(current) = self.phases.get_mut(self.current_phase) {
            if current.status == PhaseStatus::Active {
                current.status = PhaseStatus::Completed;
                current.progress = 1.0;
            }
        }
        self.phases.push(ProgressPhase {
            name: name.to_string(),
            status: PhaseStatus::Active,
            progress: 0.0,
        });
        self.open_ended = true;
        self.current_phase = self.phases.len() - 1;
        self.print_progress();
        self.current_phase
    }

    /// Begin the phase for execution step `step` (0-based).
    ///
    /// Per-step phases are what make the display track the real run: a
    /// plan/execute script flattened to two fixed phases cannot show that a
    /// step failed, was retried, or that the run took nine steps rather than
    /// one.
    pub(crate) fn begin_step(&mut self, step: usize) -> usize {
        self.begin_phase(&format!("Step {}", step + 1))
    }

    /// Close out every phase that has not reached a terminal state.
    ///
    /// Some successful runs never advance past their first phase — a plain
    /// analysis turn answers during planning and returns — so the tail has to
    /// be closed explicitly rather than left Pending and reported as unfinished.
    /// Failed phases are preserved: a completed run must not rewrite a failure.
    pub(crate) fn finish_all(&mut self) {
        let mut changed = false;
        for phase in &mut self.phases {
            match phase.status {
                PhaseStatus::Pending | PhaseStatus::Active => {
                    phase.status = PhaseStatus::Completed;
                    phase.progress = 1.0;
                    changed = true;
                }
                PhaseStatus::Completed | PhaseStatus::Failed => {}
            }
        }
        if changed {
            self.print_progress();
        }
    }

    /// Number of phases discovered so far. The denominator grows with the run.
    pub(crate) fn phase_count(&self) -> usize {
        self.phases.len()
    }

    /// Name of the active phase, or `None` once the tracker is past the end.
    pub(crate) fn current_phase_name(&self) -> Option<&str> {
        self.phases
            .get(self.current_phase)
            .map(|phase| phase.name.as_str())
    }

    /// Get overall progress (0.0 to 1.0)
    pub(crate) fn overall_progress(&self) -> f64 {
        if self.phases.is_empty() {
            return 0.0;
        }
        let completed: f64 = self
            .phases
            .iter()
            .map(|p| match p.status {
                PhaseStatus::Completed => 1.0,
                PhaseStatus::Active => p.progress,
                _ => 0.0,
            })
            .sum();
        completed / self.phases.len() as f64
    }

    /// Estimate remaining time based on elapsed time and progress
    pub(crate) fn estimated_remaining(&self) -> Option<Duration> {
        let progress = self.overall_progress();
        if progress > 0.05 {
            let elapsed = self.start_time.elapsed();
            let estimated_total = elapsed.as_secs_f64() / progress;
            let remaining = estimated_total - elapsed.as_secs_f64();
            if remaining > 0.0 {
                return Some(Duration::from_secs_f64(remaining));
            }
        }
        None
    }

    /// Format ETA as human-readable string
    fn format_eta(&self) -> Option<String> {
        self.estimated_remaining().map(|remaining| {
            let secs = remaining.as_secs();
            if secs >= 60 {
                format!("~{}m {}s", secs / 60, secs % 60)
            } else {
                format!("~{}s", secs)
            }
        })
    }

    /// Render progress state into a string honoring an explicit
    /// [`crate::ui::theme::TerminalAccessibilityProfile`].
    pub fn format_for_profile(
        &self,
        compact: bool,
        verbose: bool,
        profile: &crate::ui::theme::TerminalAccessibilityProfile,
    ) -> Option<String> {
        if self.open_ended {
            let line = render_output_for_profile(&self.open_ended_line(), profile);
            if compact || profile.no_color || profile.ascii_only {
                return Some(format!("[{line}]\n"));
            }
            return Some(format!(
                "\r\x1b[2K{} {}\n",
                "📊".bright_blue(),
                line.dimmed()
            ));
        }

        if compact {
            let progress = self.overall_progress();
            let pct = if progress.is_finite() {
                (progress.clamp(0.0, 1.0) * 100.0).round() as u32
            } else {
                0
            };
            let current_name =
                render_output_for_profile(self.current_phase_name().unwrap_or("Done"), profile);
            return Some(if let Some(eta) = self.format_eta() {
                format!("[{pct}% {current_name} ETA:{eta}]\n")
            } else {
                format!("[{pct}% {current_name}]\n")
            });
        }

        if verbose {
            let mut out = String::from("\n");
            for (i, phase) in self.phases.iter().enumerate() {
                let clean_name = render_output_for_profile(&phase.name, profile);
                let (icon, name_display): (String, String) =
                    if profile.no_color || profile.ascii_only {
                        let tag = match phase.status {
                            PhaseStatus::Pending => "[ ]",
                            PhaseStatus::Active => "[*]",
                            PhaseStatus::Completed => "[OK]",
                            PhaseStatus::Failed => "[ERR]",
                        };
                        (tag.to_string(), clean_name)
                    } else {
                        match phase.status {
                            PhaseStatus::Pending => {
                                ("○".dimmed().to_string(), clean_name.dimmed().to_string())
                            }
                            PhaseStatus::Active => (
                                "●".bright_cyan().to_string(),
                                clean_name.bright_white().to_string(),
                            ),
                            PhaseStatus::Completed => (
                                "✓".bright_green().to_string(),
                                clean_name.green().to_string(),
                            ),
                            PhaseStatus::Failed => {
                                ("✗".bright_red().to_string(), clean_name.red().to_string())
                            }
                        }
                    };
                let progress_str = if phase.status == PhaseStatus::Active && phase.progress > 0.0 {
                    let raw_pct = format!(" [{:.0}%]", phase.progress * 100.0);
                    if profile.no_color {
                        raw_pct
                    } else {
                        raw_pct.cyan().to_string()
                    }
                } else {
                    String::new()
                };
                if profile.no_color {
                    out.push_str(&format!(
                        "  {} {}/{} {}{}\n",
                        icon,
                        i + 1,
                        self.phase_count(),
                        name_display,
                        progress_str
                    ));
                } else {
                    out.push_str(&format!(
                        "  {} {}/{} {}{}\n",
                        icon,
                        (i + 1).to_string().dimmed(),
                        self.phase_count().to_string().dimmed(),
                        name_display,
                        progress_str
                    ));
                }
            }
            if let Some(eta) = self.format_eta() {
                if profile.no_color {
                    out.push_str(&format!("  ETA: {eta}\n"));
                } else {
                    out.push_str(&format!("  {} {}\n", "ETA:".dimmed(), eta.bright_cyan()));
                }
            }
            out.push('\n');
            return Some(out);
        }

        let phase = self.phases.get(self.current_phase)?;
        let clean_name = render_output_for_profile(&phase.name, profile);
        let pct = {
            let p = self.overall_progress();
            if !p.is_finite() {
                0
            } else {
                (p.clamp(0.0, 1.0) * 100.0).round() as u32
            }
        };
        let bar_width = 20;
        let filled = (pct as usize * bar_width) / 100;
        let empty = bar_width - filled;
        if profile.no_color || profile.ascii_only {
            let bar = format!("{}{}", "#".repeat(filled), ".".repeat(empty));
            let eta_str = self
                .format_eta()
                .map(|e| format!(" ETA: {e}"))
                .unwrap_or_default();
            Some(format!(
                "[{}/{}] {} [{}] {}%{}\n",
                self.current_phase + 1,
                self.phases.len(),
                clean_name,
                bar,
                pct,
                eta_str
            ))
        } else {
            let bar = format!(
                "{}{}",
                "█".repeat(filled).bright_cyan(),
                "░".repeat(empty).dimmed()
            );
            let eta_str = self
                .format_eta()
                .map(|e| format!(" ETA: {}", e.cyan()))
                .unwrap_or_default();
            Some(format!(
                "\r\x1b[2K{} [{}/{}] {} [{}] {}%{}\n",
                "📊".bright_blue(),
                (self.current_phase + 1).to_string().bright_white(),
                self.phases.len().to_string().dimmed(),
                clean_name.bright_white(),
                bar,
                pct.to_string().bright_cyan(),
                eta_str
            ))
        }
    }

    /// Print current progress state
    pub(crate) fn print_progress(&self) {
        // Suppress in quiet, TUI, and JSON modes — a progress bar on stdout
        // pollutes JSON output and corrupts a TUI frame.
        if should_suppress_output() {
            return;
        }
        let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let profile = output_accessibility_profile();
        if let Some(rendered) = self.format_for_profile(is_compact(), is_verbose(), &profile) {
            print!("{rendered}");
            io::stdout().flush().ok();
        }
    }
}

/// Format a step announcement honoring `profile`: converts only the decorative step
/// icon to ASCII while preserving UTF-8 tool names/arguments/paths byte-for-byte.
pub fn format_step_start_for_profile(
    step: usize,
    name: &str,
    compact: bool,
    profile: &crate::ui::theme::TerminalAccessibilityProfile,
) -> String {
    let clean_name = render_content_for_profile(&live::escape_controls_single_line(name), profile);
    if profile.no_color || profile.ascii_only {
        if compact {
            format!("[Step {step}] ")
        } else {
            format!("[Step {step}] {clean_name}...")
        }
    } else if compact {
        format!("\r\x1b[2K[Step {step}] ")
    } else {
        format!(
            "\r\x1b[2K{} {}...",
            format!("📝 Step {step}").bright_blue(),
            clean_name.bright_white()
        )
    }
}

/// Print step announcement (used by agent). `name` quotes the tool call
/// the model made, so it is printed with control characters escaped.
pub(crate) fn step_start(step: usize, name: &str) {
    if should_suppress_output() {
        return;
    }
    let profile = output_accessibility_profile();
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if is_plain_mode() {
        let clean_name =
            render_content_for_profile(&live::escape_controls_single_line(name), &profile);
        if is_compact() {
            print!("[Step {step}] ");
        } else {
            println!("[Step {step}] {clean_name}...");
        }
    } else if is_compact() {
        print!(
            "{}",
            format_step_start_for_profile(step, name, true, &profile)
        );
    } else {
        println!(
            "{}",
            format_step_start_for_profile(step, name, false, &profile)
        );
    }
    io::stdout().flush().ok();
}

/// Print phase transition (`-v` only).
///
/// Routed through [`chrome_line`]: in `--output-format json`/`stream-json`
/// it goes to stderr, so stdout stays strictly machine-readable (the README
/// promise). It used to `println!` there under `-v`.
pub(crate) fn phase_transition(from: &str, to: &str) {
    if is_quiet() || is_tui_active() || !is_verbose() {
        return;
    }
    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let profile = output_accessibility_profile();
    if profile.no_color || profile.ascii_only {
        chrome_line(&format!("[INFO] {from} -> {to}"));
    } else {
        chrome_line(&format!(
            "{} {} → {}",
            "🔄".bright_yellow(),
            from.dimmed(),
            to.bright_white()
        ));
    }
}

// ── Closed-pipe handling ────────────────────────────────────────────────
//
// SIGPIPE stays at Rust's default (ignored) so a write to a *child* pipe that
// closed early (MCP stdio server, LSP server, PTY shell, Playwright bridge)
// surfaces as an `io::Error` the caller can handle and checkpoint around,
// instead of killing selfware outright. The one pipe whose closure SHOULD end
// the process is our own stdout/stderr (`selfware doctor | head -2`): the
// `print!`/`println!` family panics with "failed printing to stdout: Broken
// pipe", which the hook below turns into a quiet exit with the conventional
// 128+SIGPIPE status instead of a panic backtrace and exit 101.

/// Exit status used when our own stdout/stderr pipe is closed by the reader
/// (128 + SIGPIPE, what a shell reports for a SIGPIPE-killed process).
pub const BROKEN_PIPE_EXIT_CODE: i32 = 141;

/// True when a panic message is the std `print!`/`eprint!` failure for a
/// closed stdout/stderr pipe. Deliberately narrow: only the std-emitted
/// "failed printing to stdout/stderr" prefix combined with a broken-pipe
/// error qualifies, so an unrelated panic that merely mentions a pipe still
/// reports normally.
pub fn is_closed_output_pipe_panic(message: &str) -> bool {
    let from_std_print = message.starts_with("failed printing to stdout")
        || message.starts_with("failed printing to stderr");
    let broken_pipe = message.contains("Broken pipe")
        || message.contains("(os error 32)")
        // Windows: ERROR_BROKEN_PIPE (109) / ERROR_NO_DATA (232).
        || message.contains("(os error 109)")
        || message.contains("(os error 232)");
    from_std_print && broken_pipe
}

/// Install a process-wide panic hook that exits quietly with
/// [`BROKEN_PIPE_EXIT_CODE`] when stdout/stderr is a closed pipe, and
/// delegates every other panic to the previously installed hook. Call once,
/// early in `main`, before any output.
pub fn install_closed_pipe_exit_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if is_closed_output_pipe_panic(message) {
            exit_on_closed_output();
        }
        previous(info);
    }));
}

/// Exit the process because our stdout/stderr reader went away. Nothing is
/// printed: there is nobody left to read it.
pub fn exit_on_closed_output() -> ! {
    std::process::exit(BROKEN_PIPE_EXIT_CODE)
}

/// Restore the terminal before a hard `std::process::exit`.
///
/// `exit()` runs no destructors, so any raw-mode guard (the ESC listener, the
/// TUI) never gets to put the terminal back and the shell is left without
/// echo or line editing. Same idea as `read_line_pausing_esc_with_deadline`
/// in `src/agent/execution.rs`, which forces cooked mode before reading:
/// `disable_raw_mode` is idempotent (a no-op when raw mode was never
/// enabled), so it is always safe to call. The TUI (ratatui) hides the
/// cursor while drawing, so show it again too — only when stdout is a
/// terminal, so no escape bytes leak into a pipe. Errors are ignored: this
/// is best-effort cleanup on the way out.
///
/// Lives in the library (not `main.rs`) so every hard-exit path — the signal
/// handler in the binary and the REPL's triple-Ctrl-C force quit — shares it.
pub fn restore_terminal_before_exit() {
    use std::io::IsTerminal;
    let _ = crossterm::terminal::disable_raw_mode();
    let mut stdout = std::io::stdout();
    if is_tui_active() {
        if crate::ui::theme::is_keyboard_only_mouse_disabled() {
            let _ = crossterm::execute!(
                stdout,
                crossterm::terminal::EndSynchronizedUpdate,
                crossterm::event::DisableBracketedPaste,
                crossterm::terminal::LeaveAlternateScreen,
                crossterm::cursor::Show
            );
        } else {
            let _ = crossterm::execute!(
                stdout,
                crossterm::terminal::EndSynchronizedUpdate,
                crossterm::event::DisableBracketedPaste,
                crossterm::terminal::LeaveAlternateScreen,
                crossterm::event::DisableMouseCapture,
                crossterm::cursor::Show
            );
        }
        set_tui_active(false);
    } else if stdout.is_terminal() {
        let _ = crossterm::execute!(
            stdout,
            crossterm::terminal::EndSynchronizedUpdate,
            crossterm::event::DisableBracketedPaste,
            crossterm::cursor::Show
        );
    }
}

#[cfg(test)]
#[path = "../../tests/unit/output/mod_test.rs"]
mod tests;

#[cfg(test)]
mod p1_4_output_accessibility_tests {
    use super::*;
    use crate::ui::spinner::StopKind;
    use crate::ui::theme::TerminalAccessibilityProfile;

    #[test]
    fn output_status_headers_dividers_diffs_and_progress_honor_no_color_and_ascii_only() {
        let profile = TerminalAccessibilityProfile::for_test(true, true, true, 48);

        let ok = format_output_status_for_profile(StopKind::Success, "🦊 Build ✅", &profile);
        let warn = format_output_status_for_profile(StopKind::Warn, "⚠️ Fallback", &profile);
        let err = format_output_status_for_profile(StopKind::Error, "❌ Blocked", &profile);
        for (line, tag) in [(&ok, "[OK]"), (&warn, "[WARN]"), (&err, "[ERR]")] {
            assert!(line.is_ascii(), "must be pure ASCII: {line:?}");
            assert!(!line.contains("\x1b["), "zero ANSI CSI escapes: {line:?}");
            assert!(line.starts_with(tag), "must start with {tag}: {line:?}");
        }

        let hdr = format_output_header_for_profile("🦊 Selfware — Audit", &profile);
        let div = format_output_divider_for_profile(&profile);
        assert!(hdr.is_ascii() && !hdr.contains('\x1b'));
        assert!(div.is_ascii() && !div.contains('\x1b'));
        assert_eq!(div.len(), 48);

        let tokens = format_token_usage_for_profile(120, 80, false, &profile);
        assert!(tokens.is_ascii() && !tokens.contains('\x1b'));
        assert!(tokens.contains("[Tokens] 120 prompt + 80 completion = 200 total"));

        let diff = format_file_diff_for_profile(
            "src/math_utf8.rs",
            "fn check(x: i32, y: i32) -> bool {\n    x < y // старый\n}\n",
            "fn check(x: i32, y: i32) -> bool {\n    x ≤ y // 日本語 & Привет\n}\n",
            &profile,
        )
        .expect("diff output");
        assert!(
            !diff.contains("\x1b["),
            "diff must contain 0 ANSI escapes: {diff:?}"
        );
        assert!(
            !diff.contains('┌') && !diff.contains('└'),
            "diff UI chrome borders must be pure ASCII: {diff:?}"
        );
        assert!(diff.contains("--- src/math_utf8.rs"));
        assert!(
            diff.contains("-     x < y // старый")
                && diff.contains("+     x ≤ y // 日本語 & Привет"),
            "diff body UTF-8 (math ≤, CJK, Cyrillic) must be preserved verbatim even under ascii_only: {diff:?}"
        );
        assert_eq!(
            render_content_for_profile("Answer: x ≤ y, 日本語, Привет", &profile),
            "Answer: x ≤ y, 日本語, Привет"
        );

        let mut progress = TaskProgress::new(&["Planning — 1", "Verify"]);
        progress.phases[0].status = PhaseStatus::Completed;
        progress.phases[0].progress = 1.0;
        progress.phases[1].status = PhaseStatus::Active;
        progress.current_phase = 1;

        let normal_prog = progress
            .format_for_profile(false, false, &profile)
            .expect("normal progress");
        let verbose_prog = progress
            .format_for_profile(false, true, &profile)
            .expect("verbose progress");
        assert!(normal_prog.is_ascii() && !normal_prog.contains('\x1b'));
        assert!(verbose_prog.is_ascii() && !verbose_prog.contains('\x1b'));
        assert!(verbose_prog.contains("[OK]") && verbose_prog.contains("[*]"));
    }

    #[test]
    fn ascii_only_preserves_markdown_prose_code_review_inventory_and_safety_reasons_byte_for_byte()
    {
        let ascii_color = TerminalAccessibilityProfile::for_test(false, true, false, 100);
        let ascii_dumb = TerminalAccessibilityProfile::for_test(true, true, true, 100);

        // 1. Styled Markdown under `ascii_only` (colour on): converts ONLY Markdown chrome
        //    (`•` -> `*`, `☐` -> `[ ]`, `☑` -> `[x]`, `─` rule -> `-`, `│` quote bar -> `|`)
        //    while preserving UTF-8 prose, inline code, fenced code blocks, and literal symbols!
        let md = "\
# Audit: `src/café_日本語.rs`

- Updated `src/café_日本語.rs` where `x ≤ y` and literal bullet • stays intact
- [x] Verified `Привет.py`
- [ ] Check `λ_calc.rs`

---

> Quote about `日本語.txt` keeping literal │ pipe in prose

```rust
// Fenced code block must survive byte-for-byte: • ─ │ ☐ ☑ café 日本語 x ≤ y
let msg = \"• ─ │ café 日本語 x ≤ y\";
```
";
        let rendered_color = render_markdown_for_profile(md, &ascii_color);
        let plain_color = live::strip_ansi(&rendered_color);
        assert!(
            plain_color.contains("* Updated src/café_日本語.rs where x ≤ y and literal bullet • stays intact"),
            "bullet chrome must become `*` while UTF-8 prose/code and literal `•` survive:\n{plain_color}"
        );
        assert!(
            plain_color.contains("* [x] Verified Привет.py")
                && plain_color.contains("* [ ] Check λ_calc.rs"),
            "task-list checkboxes must use ASCII `* [x]` / `* [ ]` while preserving UTF-8 filenames:\n{plain_color}"
        );
        assert!(
            plain_color.contains(&"-".repeat(40)) && !plain_color.contains(&"─".repeat(10)),
            "horizontal rule chrome must use ASCII `-`:\n{plain_color}"
        );
        assert!(
            plain_color.contains("| Quote about 日本語.txt keeping literal │ pipe in prose"),
            "blockquote bar chrome must use `|` while preserving UTF-8 and literal `│` in quote prose:\n{plain_color}"
        );
        assert!(
            plain_color.contains(
                "// Fenced code block must survive byte-for-byte: • ─ │ ☐ ☑ café 日本語 x ≤ y"
            ) && plain_color.contains("let msg = \"• ─ │ café 日本語 x ≤ y\";"),
            "fenced code blocks must survive 100% byte-for-byte:\n{plain_color}"
        );

        let rendered_dumb = render_markdown_for_profile(md, &ascii_dumb);
        assert!(!rendered_dumb.contains('\x1b'));
        assert!(rendered_dumb.contains("src/café_日本語.rs"));
        assert!(rendered_dumb.contains("let msg = \"• ─ │ café 日本語 x ≤ y\";"));

        // 2. Review inventory & shard progress preserve UTF-8 workspace roots and filenames byte-for-byte
        //    while converting inventory chrome (`📚`, `—`, `·`, `→`, `…`) to ASCII!
        let sample_inventory = "\
Repository inventory — /tmp/🦊_café_仓库
  files: 3 (3 code, 0 binary) · lines: 420 · size: 12.4 KiB   [gitignore applied; build/dependency/cache dirs skipped]
  largest code files:
     1. src/café_日本語.rs — 240 lines, 7.1 KiB
     2. src/Привет_λ.rs — 180 lines, 5.3 KiB
    … (+1 more)
  review scope: all code → 3 relevant files, 420 lines
  reading plan: 1. src/café_日本語.rs · 2. src/Привет_λ.rs · … (+1 more)";

        for profile in [&ascii_color, &ascii_dumb] {
            let inv = format_review_inventory_for_profile(sample_inventory, profile);
            let inv_plain = live::strip_ansi(&inv);
            assert!(
                inv_plain.contains("/tmp/🦊_café_仓库")
                    && inv_plain.contains("src/café_日本語.rs")
                    && inv_plain.contains("src/Привет_λ.rs"),
                "review inventory must preserve UTF-8 roots and filenames byte-for-byte:\n{inv_plain}"
            );
            let inv_chrome = inv_plain
                .replace("/tmp/🦊_café_仓库", "/tmp/WS")
                .replace("src/café_日本語.rs", "src/f1.rs")
                .replace("src/Привет_λ.rs", "src/f2.rs");
            assert!(
                inv_chrome.is_ascii(),
                "all review inventory chrome outside paths must be strictly 7-bit ASCII:\n{inv_chrome}"
            );

            let shard = format_review_shard_progress_for_profile(
                "shard 1/2 read src/café_日本語.rs (100% lines)",
                profile,
            );
            let shard_plain = live::strip_ansi(&shard);
            assert!(shard_plain.contains("src/café_日本語.rs"));
            assert!(shard_plain
                .replace("src/café_日本語.rs", "src/f1.rs")
                .is_ascii());

            // 3. Safety-block reasons, step start, gate blocked, and citation check preserve UTF-8 paths/commands byte-for-byte!
            let blocked_cmd =
                "Blocked shell_exec: `rm -rf ./café_日本語/Привет.txt` (path outside scope)";
            let safety_line = format_safety_blocked_for_profile(blocked_cmd, profile);
            let safety_plain = live::strip_ansi(&safety_line);
            assert!(
                safety_plain.starts_with("[ERR] ") && safety_plain.contains(blocked_cmd),
                "safety-block output must use `[ERR]` chrome and preserve blocked command/path byte-for-byte: {safety_plain:?}"
            );

            let step_line =
                format_step_start_for_profile(2, "file_edit src/café_日本語.rs", false, profile);
            assert_eq!(step_line, "[Step 2] file_edit src/café_日本語.rs...");

            let cite_line =
                format_citation_check_for_profile("verified src/café_日本語.rs:42", profile);
            assert_eq!(cite_line, "[citations] verified src/café_日本語.rs:42");

            let gate_line = format_gate_blocked_for_profile(
                "[POLICY kind=gate retryable=true reason=\"missing test\"]\nAdd test in src/café_日本語.rs.",
                profile,
            );
            assert!(
                gate_line.contains("src/café_日本語.rs") && !gate_line.contains('—'),
                "gate blocked line must use ASCII `--` chrome and preserve UTF-8 filename: {gate_line:?}"
            );
        }
    }

    #[test]
    fn format_file_diff_renders_clean_one_line_replacement_even_with_duplicate_nearby_line() {
        let profile = TerminalAccessibilityProfile::for_test(true, true, true, 48);
        let old = "def clamp_value(value, low, high):\n    if value < low:\n        return high\n    if value > high:\n        return high\n    return value\n";
        let new = "def clamp_value(value, low, high):\n    if value < low:\n        return low\n    if value > high:\n        return high\n    return value\n";
        let diff = format_file_diff_for_profile("calc.py", old, new, &profile).expect("diff");
        let body_lines: Vec<&str> = diff.lines().collect();
        assert_eq!(
            body_lines,
            vec![
                "  --- calc.py",
                "  -         return high",
                "  +         return low",
                "  ---",
            ],
            "1-line edit must render `- old` then `+ new` with zero phantom deletions:\n{diff}"
        );
    }
}
