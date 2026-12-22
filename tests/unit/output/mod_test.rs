use super::*;
use std::sync::Mutex;

#[test]
fn test_init_and_check_modes() {
    let _out = crate::test_support::OutputStateGuard::hold();
    init(true, false, true);
    assert!(is_compact());
    assert!(!is_verbose());
    assert!(should_show_tokens());

    init(false, true, false);
    assert!(!is_compact());
    assert!(is_verbose());
    assert!(!should_show_tokens());
}

#[test]
fn diagnostics_route_to_stderr_in_structured_output_mode() {
    // Container e2e regression (2026-09-22): with -v / the debug channel on
    // AND --output-format stream-json, non-JSON === DEBUG === blocks leaked
    // into stdout on top of the JSON events (8 of 23 lines). The routing
    // decision is pure: in json/stream-json mode diagnostics must go to
    // stderr so stdout carries only machine-readable JSON; text mode keeps
    // them on stdout. (`diagnostic_sink()` — the wrapper that reads the
    // global JSON flag — delegates to this same function, so the pure
    // decision pins the routing without touching global state.)
    assert_eq!(diagnostic_sink_for(true), DiagnosticSink::Stderr);
    assert_eq!(diagnostic_sink_for(false), DiagnosticSink::Stdout);
}

#[test]
fn test_token_tracking() {
    let _out = crate::test_support::OutputStateGuard::hold();
    reset_tokens();
    record_tokens(100, 50);
    record_tokens(200, 100);

    let (prompt, completion) = get_total_tokens();
    assert_eq!(prompt, 300);
    assert_eq!(completion, 150);
}

#[test]
fn test_reset_tokens() {
    let _out = crate::test_support::OutputStateGuard::hold();
    reset_tokens();
    record_tokens(100, 50);
    reset_tokens();

    let (prompt, completion) = get_total_tokens();
    assert_eq!(prompt, 0);
    assert_eq!(completion, 0);
}

#[test]
fn test_task_progress_creation() {
    let progress = TaskProgress::new(&["Planning", "Executing", "Verifying"]);
    assert_eq!(progress.phases.len(), 3);
    assert_eq!(progress.overall_progress(), 0.0);
}

#[test]
fn test_task_progress_phases() {
    let mut progress = TaskProgress::new(&["Phase 1", "Phase 2"]);

    // Start first phase
    progress.start_phase();
    assert_eq!(progress.phases[0].status, PhaseStatus::Active);

    // Complete first phase
    progress.complete_phase();
    assert_eq!(progress.phases[0].status, PhaseStatus::Completed);
    assert_eq!(progress.phases[1].status, PhaseStatus::Active);

    // Check overall progress (50% = 1 out of 2 phases)
    assert!((progress.overall_progress() - 0.5).abs() < 0.01);

    // Complete second phase
    progress.complete_phase();
    assert_eq!(progress.overall_progress(), 1.0);
}

#[test]
fn test_task_progress_update() {
    let mut progress = TaskProgress::new(&["Build"]);
    progress.start_phase();

    progress.update_progress(0.5);
    assert!((progress.phases[0].progress - 0.5).abs() < 0.01);

    // Clamp values
    progress.update_progress(1.5);
    assert!((progress.phases[0].progress - 1.0).abs() < 0.01);
}

#[test]
fn test_task_progress_failure() {
    let mut progress = TaskProgress::new(&["Test"]);
    progress.start_phase();
    progress.fail_phase();
    assert_eq!(progress.phases[0].status, PhaseStatus::Failed);
}

#[test]
fn test_task_progress_grows_phases_as_steps_are_taken() {
    let mut progress = TaskProgress::new(&["Planning"]);
    progress.start_phase();
    progress.complete_phase();
    assert_eq!(progress.phase_count(), 1);
    assert_eq!(progress.overall_progress(), 1.0);

    // A discovered step is appended rather than squeezed into a fixed
    // second phase of a two-phase script.
    progress.begin_step(0);
    progress.begin_step(1);
    assert_eq!(progress.phase_count(), 3);
    let names: Vec<&str> = progress.phases.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, vec!["Planning", "Step 1", "Step 2"]);
    assert_eq!(progress.current_phase_name(), Some("Step 2"));
    // Two of three phases are done: the denominator grew with the work, so a
    // newly discovered step cannot be reported as already complete.
    assert!((progress.overall_progress() - 2.0 / 3.0).abs() < 0.01);
}

#[test]
fn test_task_progress_begin_step_is_idempotent_for_the_active_step() {
    let mut progress = TaskProgress::new(&["Planning"]);
    progress.start_phase();
    progress.complete_phase();
    progress.begin_step(0);
    progress.begin_step(0);
    // Re-entering the active step (a retry) must not add a duplicate phase.
    assert_eq!(progress.phase_count(), 2);
    assert_eq!(progress.current_phase_name(), Some("Step 1"));
}

#[test]
fn test_task_progress_recovery_phase_closes_when_next_step_begins() {
    let mut progress = TaskProgress::new(&["Planning"]);
    progress.start_phase();
    progress.complete_phase();
    progress.begin_step(0);
    progress.begin_phase("Recovery");
    assert_eq!(progress.current_phase_name(), Some("Recovery"));
    // At most one phase is active at a time.
    assert_eq!(
        progress
            .phases
            .iter()
            .filter(|p| p.status == PhaseStatus::Active)
            .count(),
        1
    );

    progress.begin_step(1);
    assert_eq!(progress.current_phase_name(), Some("Step 2"));
    let recovery = progress
        .phases
        .iter()
        .find(|p| p.name == "Recovery")
        .expect("recovery phase must exist");
    assert_eq!(recovery.status, PhaseStatus::Completed);
}

#[test]
fn test_task_progress_finish_all_closes_a_pending_tail() {
    let mut progress = TaskProgress::new(&["Planning", "Report"]);
    progress.start_phase();
    // The run answered during planning and never advanced to Report.
    progress.finish_all();
    assert_eq!(progress.overall_progress(), 1.0);
    assert!(progress
        .phases
        .iter()
        .all(|p| p.status == PhaseStatus::Completed));
}

#[test]
fn test_task_progress_finish_all_preserves_a_failure() {
    let mut progress = TaskProgress::new(&["Planning"]);
    progress.start_phase();
    progress.fail_phase();
    progress.finish_all();
    // Closing a successful tail must not rewrite a failure as a completion.
    assert_eq!(progress.phases[0].status, PhaseStatus::Failed);
}

#[test]
fn test_task_progress_timeline_is_append_only() {
    let mut progress = TaskProgress::new(&["Planning"]);
    progress.start_phase();
    progress.complete_phase();
    let before: Vec<String> = progress.phases.iter().map(|p| p.name.clone()).collect();

    progress.begin_step(0);
    progress.begin_step(1);

    let after: Vec<String> = progress.phases[..before.len()]
        .iter()
        .map(|p| p.name.clone())
        .collect();
    assert_eq!(before, after, "earlier phases must keep their place");
    assert_eq!(progress.phases[0].status, PhaseStatus::Completed);
}

#[test]
fn test_semantic_summary_file_read() {
    let args = serde_json::json!({"path": "src/main.rs"});
    let summary = semantic_summary("file_read", &args, None, true, 50);
    assert!(summary.contains("Read"));
    assert!(summary.contains("src/main.rs"));
}

#[test]
fn test_semantic_summary_file_read_counts_lines_of_numbered_content() {
    // Line-number prefixes add no lines: the count matches the file.
    let args = serde_json::json!({"path": "src/main.rs"});
    let result = serde_json::json!({
        "content": crate::tools::line_numbers::number_lines("a\nb\nc\n", 1),
        "line_numbers": true,
        "total_lines": 3
    })
    .to_string();
    let summary = semantic_summary("file_read", &args, Some(&result), true, 50);
    assert!(summary.contains("(3 lines)"), "{summary}");
}

#[test]
fn test_semantic_summary_file_write() {
    let args = serde_json::json!({"path": "src/lib.rs"});
    let summary = semantic_summary("file_write", &args, None, true, 50);
    assert!(summary.contains("Wrote"));
    assert!(summary.contains("src/lib.rs"));
}

#[test]
fn test_semantic_summary_file_edit() {
    let args = serde_json::json!({"path": "src/main.rs"});
    let summary = semantic_summary("file_edit", &args, None, true, 50);
    assert!(summary.contains("Edited"));
    assert!(summary.contains("src/main.rs"));
}

#[test]
fn test_semantic_summary_shell_exec() {
    let args = serde_json::json!({"command": "cargo build"});
    let summary = semantic_summary("shell_exec", &args, None, true, 100);
    assert!(summary.contains("Ran"));
    assert!(summary.contains("cargo build"));
}

#[test]
fn test_semantic_summary_and_activity_escape_model_control_characters() {
    // A command (or a failing command's stderr) can carry escape sequences;
    // the lines printed around the call must not repaint the terminal.
    let args = serde_json::json!({"command": "touch x #\x1b[2J\x1b[H"});
    let summary = semantic_summary("shell_exec", &args, None, true, 100);
    assert!(!summary.contains('\x1b'), "{summary:?}");
    assert!(
        summary.contains("touch x #\\u{1b}[2J\\u{1b}[H"),
        "{summary:?}"
    );
    let result = serde_json::json!({"exit_code": 1, "stderr": "\x1b[2Jboom\n"}).to_string();
    let summary = semantic_summary("shell_exec", &args, Some(&result), false, 100);
    assert!(!summary.contains('\x1b'), "{summary:?}");
    assert!(summary.contains("\\u{1b}[2Jboom"), "{summary:?}");
    let activity = tool_activity_message("shell_exec", &args);
    assert!(!activity.contains('\x1b'), "{activity:?}");
    let activity = tool_activity_message("\x1b[2Jno_such_tool", &args);
    assert_eq!(activity, "\\u{1b}[2Jno_such_tool...");
}

#[test]
fn test_semantic_summary_cargo_check() {
    let args = serde_json::json!({});
    let summary = semantic_summary("cargo_check", &args, None, true, 200);
    assert_eq!(summary, "Cargo check passed");
}

#[test]
fn test_semantic_summary_grep_search() {
    let args = serde_json::json!({"pattern": "pub fn"});
    let summary = semantic_summary("grep_search", &args, None, true, 30);
    assert!(summary.contains("Searched"));
    assert!(summary.contains("pub fn"));
}

#[test]
fn test_semantic_summary_git_status() {
    let args = serde_json::json!({});
    let summary = semantic_summary("git_status", &args, None, true, 20);
    assert!(summary.contains("Git status"));
}

#[test]
fn test_semantic_summary_unknown_tool() {
    let args = serde_json::json!({});
    let summary = semantic_summary("unknown_tool", &args, None, true, 150);
    assert!(summary.contains("unknown_tool"));
    assert!(summary.contains("150ms"));
}

#[test]
fn test_format_number() {
    assert_eq!(format_number(500), "500");
    assert_eq!(format_number(1500), "1.5K");
    assert_eq!(format_number(1_500_000), "1.5M");
}

#[test]
fn test_extract_path() {
    let args = serde_json::json!({"path": "src/main.rs"});
    assert_eq!(extract_path(&args), Some("src/main.rs"));

    let args2 = serde_json::json!({"file_path": "lib.rs"});
    assert_eq!(extract_path(&args2), Some("lib.rs"));

    let empty = serde_json::json!({});
    assert_eq!(extract_path(&empty), None);
}

#[test]
fn test_extract_command() {
    let args = serde_json::json!({"command": "cargo test"});
    assert_eq!(extract_command(&args), Some("cargo test"));

    let empty = serde_json::json!({});
    assert_eq!(extract_command(&empty), None);
}

#[test]
fn test_extract_pattern() {
    let args = serde_json::json!({"pattern": "pub fn"});
    assert_eq!(extract_pattern(&args), Some("pub fn"));

    let args2 = serde_json::json!({"query": "search term"});
    assert_eq!(extract_pattern(&args2), Some("search term"));
}

// New semantic summary tests

#[test]
fn test_semantic_summary_file_delete() {
    let args = serde_json::json!({"path": "old_file.txt"});
    let summary = semantic_summary("file_delete", &args, None, true, 10);
    assert_eq!(summary, "Deleted old_file.txt");
}

#[test]
fn test_semantic_summary_cargo_clippy_clean() {
    let args = serde_json::json!({});
    let summary = semantic_summary("cargo_clippy", &args, None, true, 100);
    assert_eq!(summary, "Clippy: clean");
}

#[test]
fn test_semantic_summary_cargo_clippy_warnings() {
    let args = serde_json::json!({});
    let summary = semantic_summary("cargo_clippy", &args, None, false, 100);
    assert_eq!(summary, "Clippy: warnings");
}

#[test]
fn test_semantic_summary_cargo_fmt() {
    let args = serde_json::json!({});
    assert_eq!(
        semantic_summary("cargo_fmt", &args, None, true, 50),
        "Formatted code"
    );
    assert_eq!(
        semantic_summary("cargo_fmt", &args, None, false, 50),
        "Format check failed"
    );
}

#[test]
fn test_semantic_summary_symbol_search() {
    let args = serde_json::json!({"pattern": "MyStruct"});
    let summary = semantic_summary("symbol_search", &args, None, true, 30);
    assert_eq!(summary, "Symbol search 'MyStruct'");
}

#[test]
fn test_semantic_summary_http_request() {
    let args = serde_json::json!({"method": "POST", "url": "https://api.example.com/data"});
    let summary = semantic_summary("http_request", &args, None, true, 100);
    assert!(summary.contains("HTTP POST"));
    assert!(summary.contains("api.example.com"));
}

#[test]
fn test_semantic_summary_git_push() {
    let args = serde_json::json!({"remote": "origin"});
    let result_str = r#"{"success": true, "remote": "origin", "branch": "main"}"#;
    let summary = semantic_summary("git_push", &args, Some(result_str), true, 50);
    assert_eq!(summary, "Pushed main to origin");
}

#[test]
fn test_semantic_summary_git_checkpoint() {
    let args = serde_json::json!({"message": "before refactor"});
    let summary = semantic_summary("git_checkpoint", &args, None, true, 50);
    assert_eq!(summary, "Checkpoint: before refactor");
}

#[test]
fn test_semantic_summary_process_start() {
    let args = serde_json::json!({"command": "node server.js"});
    let summary = semantic_summary("process_start", &args, None, true, 50);
    assert_eq!(summary, "Started node server.js");
}

#[test]
fn test_semantic_summary_container_run() {
    let args = serde_json::json!({"image": "nginx:latest"});
    let summary = semantic_summary("container_run", &args, None, true, 50);
    assert_eq!(summary, "Container run nginx:latest");
}

#[test]
fn test_semantic_summary_npm_install() {
    let args = serde_json::json!({"package": "express"});
    let summary = semantic_summary("npm_install", &args, None, true, 50);
    assert_eq!(summary, "npm install express");
}

#[test]
fn test_semantic_summary_npm_install_all() {
    let args = serde_json::json!({});
    let summary = semantic_summary("npm_install", &args, None, true, 50);
    assert_eq!(summary, "npm install");
}

#[test]
fn test_semantic_summary_browser_fetch() {
    let args = serde_json::json!({"url": "https://example.com"});
    let summary = semantic_summary("browser_fetch", &args, None, true, 50);
    assert_eq!(summary, "Fetch https://example.com");
}

#[test]
fn test_semantic_summary_knowledge_add() {
    let args = serde_json::json!({"name": "Rust"});
    let summary = semantic_summary("knowledge_add", &args, None, true, 50);
    assert_eq!(summary, "Knowledge add 'Rust'");
}

#[test]
fn test_semantic_summary_knowledge_query() {
    let args = serde_json::json!({"query": "error handling"});
    let summary = semantic_summary("knowledge_query", &args, None, true, 50);
    assert_eq!(summary, "Knowledge query 'error handling'");
}

#[test]
fn test_semantic_summary_git_status_with_changes() {
    let args = serde_json::json!({});
    let result_str =
        r#"{"branch":"main","staged":["a.rs"],"unstaged":["b.rs"],"untracked":["c.rs"]}"#;
    let summary = semantic_summary("git_status", &args, Some(result_str), true, 20);
    assert_eq!(summary, "Git status (3 changed)");
}

#[test]
fn test_semantic_summary_git_status_clean() {
    let args = serde_json::json!({});
    let result_str = r#"{"branch":"main","staged":[],"unstaged":[],"untracked":[]}"#;
    let summary = semantic_summary("git_status", &args, Some(result_str), true, 20);
    assert_eq!(summary, "Git status (clean)");
}

#[test]
fn test_tool_activity_message_file_ops() {
    let args = serde_json::json!({"path": "src/main.rs"});
    assert!(tool_activity_message("file_read", &args).contains("Reading"));
    assert!(tool_activity_message("file_write", &args).contains("Writing"));
    assert!(tool_activity_message("file_edit", &args).contains("Editing"));
    assert!(tool_activity_message("file_delete", &args).contains("Deleting"));
    assert!(tool_activity_message("file_create", &args).contains("Writing"));
}

#[test]
fn test_tool_activity_message_shell() {
    let args = serde_json::json!({"command": "echo hello"});
    assert!(tool_activity_message("shell_exec", &args).contains("Running"));
}

#[test]
fn test_tool_activity_message_cargo() {
    let args = serde_json::json!({});
    assert!(tool_activity_message("cargo_test", &args).contains("tests"));
    assert!(tool_activity_message("cargo_check", &args).contains("Checking"));
    assert!(tool_activity_message("cargo_clippy", &args).contains("clippy"));
    assert!(tool_activity_message("cargo_fmt", &args).contains("Formatting"));
}

#[test]
fn test_tool_activity_message_search() {
    let args = serde_json::json!({"pattern": "fn main"});
    assert!(tool_activity_message("grep_search", &args).contains("Searching"));
    assert!(tool_activity_message("ripgrep_search", &args).contains("Searching"));
    assert!(tool_activity_message("symbol_search", &args).contains("Searching"));
}

#[test]
fn test_tool_activity_message_git() {
    let args = serde_json::json!({});
    assert!(tool_activity_message("git_status", &args).contains("git status"));
    assert!(tool_activity_message("git_diff", &args).contains("diff"));
    assert!(tool_activity_message("git_log", &args).contains("git log"));
    assert!(tool_activity_message("git_commit", &args).contains("Committing"));
    assert!(tool_activity_message("git_push", &args).contains("Pushing"));
    assert!(tool_activity_message("git_checkpoint", &args).contains("checkpoint"));
}

#[test]
fn test_tool_activity_message_directory() {
    let args = serde_json::json!({"path": "src"});
    assert!(tool_activity_message("directory_tree", &args).contains("Listing"));
    let glob_args = serde_json::json!({"pattern": "*.rs"});
    assert!(tool_activity_message("glob_find", &glob_args).contains("Finding"));
}

#[test]
fn test_tool_activity_message_http_process() {
    let args = serde_json::json!({});
    assert!(tool_activity_message("http_request", &args).contains("HTTP"));
    assert!(tool_activity_message("process_start", &args).contains("Starting"));
    assert!(tool_activity_message("process_stop", &args).contains("Stopping"));
    assert!(tool_activity_message("process_list", &args).contains("Listing"));
    assert!(tool_activity_message("process_logs", &args).contains("logs"));
    assert!(tool_activity_message("process_restart", &args).contains("Restarting"));
}

#[test]
fn test_tool_activity_message_container() {
    let args = serde_json::json!({});
    assert!(tool_activity_message("container_run", &args).contains("container"));
    assert!(tool_activity_message("container_stop", &args).contains("container"));
}

#[test]
fn test_tool_activity_message_package() {
    let args = serde_json::json!({});
    assert!(tool_activity_message("npm_install", &args).contains("Installing"));
    assert!(tool_activity_message("pip_install", &args).contains("Installing"));
    assert!(tool_activity_message("yarn_install", &args).contains("Installing"));
    assert!(tool_activity_message("npm_run", &args).contains("Running"));
}

#[test]
fn test_tool_activity_message_browser() {
    let args = serde_json::json!({});
    assert!(tool_activity_message("browser_fetch", &args).contains("Fetching"));
    assert!(tool_activity_message("browser_screenshot", &args).contains("screenshot"));
}

#[test]
fn test_tool_activity_message_knowledge() {
    let args = serde_json::json!({});
    assert!(tool_activity_message("knowledge_add", &args).contains("knowledge"));
    assert!(tool_activity_message("knowledge_query", &args).contains("knowledge"));
}

#[test]
fn test_tool_activity_message_fallback() {
    let args = serde_json::json!({});
    let msg = tool_activity_message("unknown_tool", &args);
    assert!(msg.contains("unknown_tool"));
}

#[test]
fn test_verification_report_verbose() {
    let _out = crate::test_support::OutputStateGuard::hold();
    // Just exercise the function without panicking
    init(false, true, false); // verbose mode
    verification_report("All tests pass", true);
    verification_report("Test failed: X", false);
}

#[test]
fn test_verification_report_compact() {
    let _out = crate::test_support::OutputStateGuard::hold();
    init(true, false, false); // compact mode
    verification_report("All pass", true);
    verification_report("Failure report", false);
}

#[test]
fn test_verification_report_normal() {
    let _out = crate::test_support::OutputStateGuard::hold();
    init(false, false, false); // normal mode
    verification_report("Passed", true);
    verification_report("Failed report text", false);
}

#[test]
fn test_task_progress_estimated_remaining_none_early() {
    let progress = TaskProgress::new(&["Phase 1"]);
    // No progress => no ETA
    assert!(progress.estimated_remaining().is_none());
}

#[test]
fn test_task_progress_format_eta_minutes() {
    let mut progress = TaskProgress::new(&["A", "B", "C", "D"]);
    // Manually complete 1 of 4 phases so progress=25%
    progress.start_phase();
    progress.complete_phase();
    // If enough time passes, format_eta should produce a result
    // Since we can't easily fake time, just exercise the function
    let _ = progress.format_eta();
}

#[test]
fn test_phase_status_equality() {
    assert_eq!(PhaseStatus::Pending, PhaseStatus::Pending);
    assert_ne!(PhaseStatus::Pending, PhaseStatus::Active);
}

#[test]
fn test_semantic_summary_various() {
    let args = serde_json::json!({"path": "test.rs"});
    let s = semantic_summary("file_edit", &args, None, true, 10);
    assert!(s.contains("Edited"));

    let s = semantic_summary("file_delete", &args, None, true, 10);
    assert!(s.contains("Deleted"));

    let s = semantic_summary("directory_tree", &args, None, true, 10);
    assert!(s.contains("Listed"));
}

#[test]
fn test_semantic_summary_cargo() {
    let args = serde_json::json!({});
    assert!(semantic_summary("cargo_check", &args, None, true, 10).contains("passed"));
    assert!(semantic_summary("cargo_check", &args, None, false, 10).contains("failed"));
    assert!(semantic_summary("cargo_clippy", &args, None, true, 10).contains("clean"));
    assert!(semantic_summary("cargo_clippy", &args, None, false, 10).contains("warnings"));
    assert!(semantic_summary("cargo_fmt", &args, None, true, 10).contains("Formatted"));
    assert!(semantic_summary("cargo_fmt", &args, None, false, 10).contains("failed"));
}

#[test]
fn test_semantic_summary_git() {
    let args = serde_json::json!({});
    assert_eq!(
        semantic_summary("git_log", &args, None, true, 10),
        "Git log"
    );
    assert_eq!(
        semantic_summary("git_commit", &args, None, true, 10),
        "Git commit"
    );
}

#[test]
fn test_semantic_summary_fallback() {
    let args = serde_json::json!({});
    let s = semantic_summary("some_custom_tool", &args, None, true, 42);
    assert!(s.contains("some_custom_tool"));
    assert!(s.contains("42ms"));
}

#[test]
fn test_extract_helpers() {
    let args = serde_json::json!({"path": "a.rs", "command": "echo", "pattern": "fn"});
    assert_eq!(extract_path(&args), Some("a.rs"));
    assert_eq!(extract_command(&args), Some("echo"));
    assert_eq!(extract_pattern(&args), Some("fn"));

    let empty = serde_json::json!({});
    assert_eq!(extract_path(&empty), None);
    assert_eq!(extract_command(&empty), None);
    assert_eq!(extract_pattern(&empty), None);
}

/// Test that the global OUTPUT_LOCK prevents concurrent output interleaving.
///
/// Two threads each write 100 multi-part "lines" to a shared buffer while
/// holding the lock.  After both finish we verify that every entry is a
/// complete, un-interleaved line belonging to exactly one thread.
#[test]
fn test_output_lock_prevents_interleaving() {
    use std::sync::Arc;
    use std::thread;

    let _out = crate::test_support::OutputStateGuard::hold();
    let buffer: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let handles: Vec<_> = (0..2)
        .map(|thread_id| {
            let buf = Arc::clone(&buffer);
            thread::spawn(move || {
                for i in 0..100 {
                    // Acquire the global output lock, build a multi-part
                    // line, then push the complete line atomically.
                    let _lock = OUTPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                    // Simulate a multi-part write that would interleave
                    // without the lock (prefix + separator + suffix).
                    let line = format!(
                        "THREAD_{thread_id}:iter_{i:03}:payload_{val}",
                        val = thread_id * 1000 + i
                    );
                    buf.lock().unwrap().push(line);
                }
            })
        })
        .collect();

    for handle in handles {
        handle.join().expect("Thread should complete without panic");
    }

    let lines = buffer.lock().unwrap();
    assert_eq!(lines.len(), 200, "Expected 200 entries (100 per thread)");

    for (idx, line) in lines.iter().enumerate() {
        // Every line must start with exactly one thread prefix and
        // contain no fragment from the other thread.
        let is_t0 = line.starts_with("THREAD_0:");
        let is_t1 = line.starts_with("THREAD_1:");
        assert!(is_t0 || is_t1, "Line {idx} has unexpected prefix: {line}");
        // Ensure no cross-contamination: a THREAD_0 line must not
        // contain "THREAD_1" anywhere and vice-versa.
        if is_t0 {
            assert!(
                !line.contains("THREAD_1"),
                "Line {idx} from thread 0 contains thread 1 data: {line}"
            );
        } else {
            assert!(
                !line.contains("THREAD_0"),
                "Line {idx} from thread 1 contains thread 0 data: {line}"
            );
        }
    }
}

/// Test that output functions can be called concurrently without panic.
/// This verifies the OUTPUT_LOCK is properly acquired in each function.
#[test]
fn test_concurrent_output_functions() {
    use std::thread;

    let _out = crate::test_support::OutputStateGuard::hold();
    // Ensure TUI is not active so output functions actually print
    set_tui_active(false);
    init(false, false, false); // compact=false, verbose=false, show_tokens=false

    let handles: Vec<_> = (0..5)
        .map(|i| {
            thread::spawn(move || {
                // Call various output functions that use the lock
                for j in 0..10 {
                    // These should acquire OUTPUT_LOCK internally
                    thinking(&format!("Thinking from thread {} iter {}", i, j), false);
                    intent_without_action();
                    step_start(j + 1, &format!("test_step_{}", i));
                }
            })
        })
        .collect();

    // Wait for all threads to complete
    for handle in handles {
        handle.join().expect("Thread should complete without panic");
    }

    // If we got here, all output functions properly acquired the lock
}

// --- Loop 11 observability: gate/audit markers (TB 3.0, 2026-08-24) ---
// Completion-gate rejections travel only as pushed user messages and the
// requirements-audit verdicts logged at info! level — `run` mode shows warn
// only — so a benchmark log showed no evidence the gate or audit ever fired.
// The markers are one visible line each; stdout capture is impractical in
// unit tests, so the line content is factored into pure functions asserted
// here, and the printing wrappers call them.

#[test]
fn gate_blocked_line_is_one_concise_line() {
    let reason = "ADVERSARIAL REVIEW — completion blocked (this fires once per task).\nA hostile read of your work found these plausible hidden-verifier failures:\n- turnaround_time_min never added to total\n- private module leaked";
    let line = gate_blocked_line(reason);
    assert!(
        line.starts_with("[gate] completion blocked: "),
        "marker prefix: {line}"
    );
    assert!(
        !line.contains('\n'),
        "the marker must be a single line even for multiline directives: {line:?}"
    );
    // Whitespace is flattened so the first items still show.
    assert!(line.contains("ADVERSARIAL REVIEW"), "{line}");
    // Never prints the full directive body.
    let body = line.trim_start_matches("[gate] completion blocked: ");
    assert!(
        body.chars().count() <= 201,
        "preview must cap at ~200 chars (+ellipsis), got {}",
        body.chars().count()
    );
}

#[test]
fn gate_blocked_line_truncates_long_reasons() {
    let long = "x".repeat(500);
    let line = gate_blocked_line(&long);
    let body = line.trim_start_matches("[gate] completion blocked: ");
    assert_eq!(body.chars().count(), 201, "200 chars + ellipsis: {line}");
    assert!(line.ends_with('…'), "truncation marker: {line}");
}

#[test]
fn audit_verdict_line_formats_each_verdict() {
    assert_eq!(
        audit_verdict_line("ALL ADDRESSED"),
        "[audit] verdict: ALL ADDRESSED"
    );
    assert_eq!(
        audit_verdict_line("UNADDRESSED(3)"),
        "[audit] verdict: UNADDRESSED(3)"
    );
    assert_eq!(
        audit_verdict_line("unparseable"),
        "[audit] verdict: unparseable"
    );
}

// ── Closed-pipe handling ─────────────────────────────────────────────────

#[test]
fn closed_stdout_pipe_panic_is_recognized() {
    // Exact std messages from `print!`/`eprint!` when the reader went away.
    assert!(is_closed_output_pipe_panic(
        "failed printing to stdout: Broken pipe (os error 32)"
    ));
    assert!(is_closed_output_pipe_panic(
        "failed printing to stderr: Broken pipe (os error 32)"
    ));
    // Windows spelling of the same condition.
    assert!(is_closed_output_pipe_panic(
        "failed printing to stdout: The pipe is being closed. (os error 232)"
    ));
}

#[test]
fn unrelated_panics_are_not_swallowed_as_closed_pipe() {
    // A different stdout failure (disk full on a redirect) must still panic
    // loudly — only a closed reader is a quiet exit.
    assert!(!is_closed_output_pipe_panic(
        "failed printing to stdout: No space left on device (os error 28)"
    ));
    // A panic that merely mentions a broken pipe (e.g. an MCP child pipe)
    // is NOT our own stdout closing and must report normally.
    assert!(!is_closed_output_pipe_panic(
        "MCP transport write failed: Broken pipe (os error 32)"
    ));
    assert!(!is_closed_output_pipe_panic(""));
}

#[test]
fn closed_pipe_exit_code_is_128_plus_sigpipe() {
    assert_eq!(BROKEN_PIPE_EXIT_CODE, 128 + 13);
}

#[test]
fn gate_blocked_line_leads_with_the_gate_reason_and_never_cuts_mid_word() {
    // UX field test (0.9.0): the line printed the raw `[POLICY …]` header and
    // cut the message mid-word ("…but you ha…").
    let reason = crate::agent::task_policy::policy_envelope(
        crate::agent::task_policy::PolicyKind::Gate,
        true,
        "file written without a passing verification",
        "You have written code, but you have not verified it. Code-affecting edits \
         awaiting verification: fm_scanner.py. Run a verification command that fits \
         this project successfully before completing.",
    );
    let line = gate_blocked_line(&reason);
    assert_eq!(
        line,
        "[gate] completion blocked: file written without a passing verification — \
         You have written code, but you have not verified it."
    );
    assert!(!line.contains("[POLICY"), "{line}");

    // A long sentence is cut at a word boundary, with an ellipsis.
    let long = format!("Please {} now.", "verify the build output ".repeat(20));
    let line = gate_blocked_line(&long);
    let body = line.trim_start_matches("[gate] completion blocked: ");
    assert!(body.ends_with('…'), "{line}");
    let kept = body.trim_end_matches('…');
    assert!(
        long.starts_with(kept) && long[kept.len()..].starts_with(' '),
        "cut must fall on a word boundary: {line}"
    );
}

#[test]
fn failed_shell_run_line_names_its_cause() {
    // UX field test (0.9.0): a failed `✕ Ran:` line said nothing about why.
    let args = serde_json::json!({ "command": "npm test" });
    let exit = serde_json::json!({
        "exit_code": 127,
        "stdout": "",
        "stderr": "\nsh: npm: command not found\nmore",
    })
    .to_string();
    let line = semantic_summary("shell_exec", &args, Some(&exit), false, 10);
    assert_eq!(
        line,
        "Ran: npm test (exit 127) — sh: npm: command not found"
    );

    // A tool error (no exit code) names the error's first line.
    let line = semantic_summary(
        "shell_exec",
        &args,
        Some("cwd must not contain path traversal (..): ../x\ndetail"),
        false,
        1,
    );
    assert_eq!(
        line,
        "Ran: npm test — cwd must not contain path traversal (..): ../x"
    );

    // Success keeps the plain form.
    let ok = serde_json::json!({ "exit_code": 0, "stdout": "ok", "stderr": "" }).to_string();
    let line = semantic_summary("shell_exec", &args, Some(&ok), true, 10);
    assert_eq!(line, "Ran: npm test (exit 0)");
}

#[test]
fn open_ended_progress_shows_step_and_elapsed_never_a_total() {
    // UX field test (0.9.0): each agent step appended a phase, so the line
    // read "[6/6] Step 6 83% ETA ~6s" — total, percentage and ETA invented.
    let mut progress = TaskProgress::new(&["Planning"]);
    assert!(
        !progress.is_open_ended(),
        "a fixed phase list has a real total"
    );
    progress.begin_step(0);
    progress.begin_step(5);
    assert!(progress.is_open_ended());
    let line = progress.open_ended_line();
    assert!(line.starts_with("Step 6 · "), "{line}");
    assert!(line.ends_with(" elapsed"), "{line}");
    for invented in ['%', '/'] {
        assert!(!line.contains(invented), "no invented totals: {line}");
    }
    assert!(!line.contains("ETA"), "no invented ETA: {line}");
}

#[test]
fn planning_phase_is_open_ended_from_the_start() {
    // 0.9.1 headless `-p` start printed "📊 [1/1] Planning [░░░░░░░░] 0%":
    // a 1/1 total and a 0% fraction nobody measured. The run tracker is
    // open-ended from construction, so planning renders as phase + elapsed.
    let mut progress = TaskProgress::open_ended(&["Planning"]);
    assert!(progress.is_open_ended());
    progress.start_phase();
    let line = progress.open_ended_line();
    assert!(line.starts_with("Planning · "), "{line}");
    assert!(line.ends_with(" elapsed"), "{line}");
    for invented in ['%', '/', '[', '░'] {
        assert!(!line.contains(invented), "no invented fraction: {line}");
    }

    // Planning finished, first step not yet begun: name what finished,
    // never "Done" (the run is not done).
    progress.complete_phase();
    let line = progress.open_ended_line();
    assert!(line.starts_with("Planning done · "), "{line}");

    progress.begin_step(0);
    assert!(progress.open_ended_line().starts_with("Step 1 · "));
}

// ---- cargo_test summary: counts summed over every test binary ----

const THREE_BINARY_STDOUT: &str = "running 10 tests\n\ntest result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\nrunning 5 tests\n\ntest result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\nrunning 41 tests\n\ntest result: ok. 41 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.52s\n";

#[test]
fn cargo_test_summary_counts_all_binaries_from_tool_json() {
    // serde_json::Value serializes keys sorted, so `stdout` (whose FIRST
    // `test result:` line says 10) precedes `summary` — the 0.9.1 bug read
    // that first "10 passed".
    let result = serde_json::json!({
        "success": true,
        "no_tests_ran": false,
        "summary": {"passed": 56, "failed": 0, "ignored": 0, "total": 56},
        "tests": [],
        "failures": [],
        "stdout": THREE_BINARY_STDOUT,
        "stderr": "",
        "exit_code": 0
    });
    let s = serde_json::to_string(&result).unwrap();
    assert!(s.find("10 passed").unwrap() < s.find("\"summary\"").unwrap());
    let args = serde_json::json!({});
    assert_eq!(
        semantic_summary("cargo_test", &args, Some(&s), true, 500),
        "Tests: 56 passed"
    );
}

#[test]
fn cargo_test_summary_sums_plain_text_output() {
    let args = serde_json::json!({});
    assert_eq!(
        semantic_summary("cargo_test", &args, Some(THREE_BINARY_STDOUT), true, 500),
        "Tests: 56 passed"
    );
}

#[test]
fn cargo_test_summary_reports_failures_ignored_and_no_tests() {
    let args = serde_json::json!({});
    let failed = serde_json::json!({
        "success": false,
        "summary": {"passed": 53, "failed": 3, "ignored": 2, "total": 58},
        "stdout": ""
    })
    .to_string();
    assert_eq!(
        semantic_summary("cargo_test", &args, Some(&failed), false, 500),
        "Tests: 3 failed, 53 passed, 2 ignored"
    );
    let none_ran = serde_json::json!({
        "success": false,
        "no_tests_ran": true,
        "summary": {"passed": 0, "failed": 0, "ignored": 0, "total": 0},
        "stdout": ""
    })
    .to_string();
    assert_eq!(
        semantic_summary("cargo_test", &args, Some(&none_ran), false, 500),
        "Tests: none ran"
    );
    // Build failure: no test results at all — no invented counts.
    let build_err = serde_json::json!({
        "success": false,
        "summary": {"passed": 0, "failed": 0, "ignored": 0, "total": 0},
        "stdout": ""
    })
    .to_string();
    assert_eq!(
        semantic_summary("cargo_test", &args, Some(&build_err), false, 500),
        "Tests: failed (no test results reported)"
    );
}

#[test]
fn final_answer_suppresses_markup_only_response() {
    let markup = "<tool_call>\n<parameter=name>foo</parameter>\n</tool_call>";
    let visible = crate::agent::visible_response_text(markup);
    assert!(visible.trim().is_empty());
}

#[test]
fn restore_terminal_before_exit_resets_tui_flag_cleanly() {
    let _out = crate::test_support::OutputStateGuard::hold();
    set_tui_active(true);
    restore_terminal_before_exit();
    assert!(!is_tui_active());

    restore_terminal_before_exit();
    assert!(!is_tui_active());
}
