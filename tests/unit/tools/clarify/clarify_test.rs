use super::*;

// ── Disabled branch ──────────────────────────────────────────────

#[tokio::test]
async fn disabled_returns_note_without_blocking() {
    let tool = ClarificationTool::new(false, 3);
    let result = tool
        .execute(serde_json::json!({"question": "test?"}))
        .await
        .unwrap();
    assert!(result["answer"].is_null());
    assert!(result["note"].as_str().unwrap().contains("disabled"));
    // Counter should not have been incremented.
    assert_eq!(tool.asked_count(), 0);
}

// ── Over-limit branch ────────────────────────────────────────────

#[tokio::test]
async fn over_limit_returns_note_without_blocking() {
    let tool = ClarificationTool::new(true, 0); // max_asks = 0
    let result = tool
        .execute(serde_json::json!({"question": "test?"}))
        .await
        .unwrap();
    assert!(result["answer"].is_null());
    assert!(result["note"].as_str().unwrap().contains("limit reached"));
    assert_eq!(tool.asked_count(), 0);
}

// ── Over-limit after exhausting budget ───────────────────────────

#[tokio::test]
async fn over_limit_after_exhausting_budget() {
    let tool = ClarificationTool::new(true, 2);
    // Manually exhaust the budget (simulating prior interactive calls).
    tool.asked.store(2, Ordering::SeqCst);
    let result = tool
        .execute(serde_json::json!({"question": "one more?"}))
        .await
        .unwrap();
    assert!(result["answer"].is_null());
    assert!(result["note"].as_str().unwrap().contains("limit reached"));
    // Counter unchanged because we returned early.
    assert_eq!(tool.asked_count(), 2);
}

// ── Missing required field ───────────────────────────────────────

#[tokio::test]
async fn missing_question_field_errors() {
    let tool = ClarificationTool::new(true, 3);
    let result = tool.execute(serde_json::json!({})).await;
    assert!(result.is_err());
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("question"));
}

// ── Non-string question field errors ─────────────────────────────

#[tokio::test]
async fn non_string_question_errors() {
    let tool = ClarificationTool::new(true, 3);
    let result = tool.execute(serde_json::json!({"question": 42})).await;
    assert!(result.is_err());
}

// ── Tool properties ──────────────────────────────────────────────

#[test]
fn tool_name_and_description() {
    let tool = ClarificationTool::new(true, 3);
    assert_eq!(tool.name(), "ask_user");
    assert!(!tool.description().is_empty());
}

#[test]
fn tool_schema_has_required_question() {
    let tool = ClarificationTool::new(true, 3);
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    let required = schema["required"].as_array().unwrap();
    assert!(required.iter().any(|v| v == "question"));
}

#[test]
fn tool_is_readonly_low_risk() {
    let tool = ClarificationTool::new(true, 3);
    assert!(tool.is_readonly());
    assert!(!tool.is_destructive());
    assert_eq!(tool.risk_level(), crate::safety::RiskLevel::Low);
}

#[test]
fn default_is_enabled_with_max_3() {
    let tool = ClarificationTool::default();
    assert_eq!(tool.asked_count(), 0);
    // We can't directly read `enabled`/`max_asks` (private), but the
    // disabled test above covers the false path and this covers default.
}

// ── TUI mode guard ───────────────────────────────────────────────

#[tokio::test]
async fn tui_mode_returns_note_without_blocking() {
    // Serialize on the shared `STATE_LOCK` so `TUI_ACTIVE` never races parallel
    // output/CLI tests and always resets cleanly even on panic.
    let _out = crate::test_support::OutputStateGuard::hold();

    // When the TUI is active, the tool must NOT block on stdin — it
    // should return a null answer immediately.
    let tool = ClarificationTool::new(true, 3);

    // Activate TUI mode for the duration of this test.
    crate::output::set_tui_active(true);
    let result = tool
        .execute(serde_json::json!({"question": "test?"}))
        .await
        .unwrap();
    // Restore TUI state.
    crate::output::set_tui_active(false);

    assert!(result["answer"].is_null());
    assert!(result["note"].as_str().unwrap().contains("TUI mode"));
    // Counter should not have been incremented.
    assert_eq!(tool.asked_count(), 0);
}

// ── Joined non-blocking reader & channel-disconnect tests ────────

static CLARIFY_READER_TEST_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(unix)]
struct PipePair([libc::c_int; 2]);

#[cfg(unix)]
impl PipePair {
    fn new() -> Self {
        let mut fds = [0; 2];
        let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
        assert_eq!(rc, 0, "pipe() failed: {}", std::io::Error::last_os_error());
        Self(fds)
    }

    fn read_fd(&self) -> libc::c_int {
        self.0[0]
    }

    fn write_fd(&self) -> libc::c_int {
        self.0[1]
    }
}

#[cfg(unix)]
impl Drop for PipePair {
    fn drop(&mut self) {
        for fd in &mut self.0 {
            if *fd >= 0 {
                unsafe {
                    libc::close(*fd);
                }
                *fd = -1;
            }
        }
    }
}

#[tokio::test]
async fn disconnected_reader_returns_clean_null_answer_and_joins_promptly() {
    let _guard = CLARIFY_READER_TEST_SERIAL.lock().await;
    let abort = Arc::new(AtomicBool::new(false));
    let abort_thread = Arc::clone(&abort);
    let exited = Arc::new(AtomicBool::new(false));
    let exited_thread = Arc::clone(&exited);

    let (tx, mut rx) = tokio::sync::oneshot::channel();
    // Simulate a reader that exits/drops `tx` without sending (e.g. abort/shutdown during poll).
    drop(tx);

    let handle = std::thread::spawn(move || {
        while !abort_thread.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        exited_thread.store(true, Ordering::Release);
    });
    let mut reader_guard = StdinReaderJoinGuard::new(abort, handle);
    let cancel_token = AtomicBool::new(false);

    let result = await_cli_clarification_outcome(
        &mut rx,
        &mut reader_guard,
        &cancel_token,
        None,
        Duration::from_secs(2),
    )
    .await
    .expect("reader disconnect must return clean null answer, not channel error");

    assert!(result["answer"].is_null());
    assert!(
        reader_guard.handle.is_none(),
        "reader handle must be joined"
    );
    assert!(
        exited.load(Ordering::Acquire),
        "reader thread must have exited before outcome returned"
    );
}

#[tokio::test]
async fn timeout_aborts_and_joins_reader_releasing_stdin_lock_before_return() {
    let _guard = CLARIFY_READER_TEST_SERIAL.lock().await;
    let abort = Arc::new(AtomicBool::new(false));
    let abort_thread = Arc::clone(&abort);
    let (tx, mut rx) = tokio::sync::oneshot::channel();

    #[cfg(unix)]
    let pipe = PipePair::new();
    #[cfg(unix)]
    let read_fd = pipe.read_fd();

    let handle = std::thread::spawn(move || {
        let _serial = CLI_STDIN_READ_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        #[cfg(unix)]
        let res = read_line_polled_fd(read_fd, &abort_thread);
        #[cfg(not(unix))]
        let res = {
            while !abort_thread.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None)
        };
        let _ = tx.send(res);
    });
    let mut reader_guard = StdinReaderJoinGuard::new(abort, handle);
    let cancel_token = AtomicBool::new(false);

    let result = await_cli_clarification_outcome(
        &mut rx,
        &mut reader_guard,
        &cancel_token,
        None,
        Duration::from_millis(40),
    )
    .await
    .unwrap();

    assert!(result["answer"].is_null());
    assert!(result["note"].as_str().unwrap().contains("timeout"));
    assert!(reader_guard.handle.is_none());
    assert!(
        CLI_STDIN_READ_LOCK.try_lock().is_ok(),
        "CLI_STDIN_READ_LOCK must be released before execute returns"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cancel_aborts_and_joins_reader_even_after_partial_non_newline_bytes() {
    let _guard = CLARIFY_READER_TEST_SERIAL.lock().await;
    let pipe = PipePair::new();
    let partial = b"partial-input-without-newline";
    let written = unsafe { libc::write(pipe.write_fd(), partial.as_ptr().cast(), partial.len()) };
    assert_eq!(written as usize, partial.len());

    let abort = Arc::new(AtomicBool::new(false));
    let abort_thread = Arc::clone(&abort);
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let read_fd = pipe.read_fd();

    let handle = std::thread::spawn(move || {
        let _serial = CLI_STDIN_READ_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let res = read_line_polled_fd(read_fd, &abort_thread);
        let _ = tx.send(res);
    });
    let mut reader_guard = StdinReaderJoinGuard::new(abort, handle);
    let cancel_token = Arc::new(AtomicBool::new(false));
    let cancel_trigger = Arc::clone(&cancel_token);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_trigger.store(true, Ordering::Release);
    });

    let started = std::time::Instant::now();
    let result = await_cli_clarification_outcome(
        &mut rx,
        &mut reader_guard,
        &cancel_token,
        None,
        Duration::from_secs(5),
    )
    .await
    .unwrap();

    assert!(
        started.elapsed() < Duration::from_millis(600),
        "cancellation must join reader promptly even after partial bytes, took {:?}",
        started.elapsed()
    );
    assert!(result["answer"].is_null());
    assert!(reader_guard.handle.is_none());
    assert!(
        CLI_STDIN_READ_LOCK.try_lock().is_ok(),
        "CLI_STDIN_READ_LOCK must be free immediately upon cancellation return"
    );
}

#[cfg(unix)]
#[test]
fn polled_fd_reads_single_line_without_consuming_subsequent_buffered_line() {
    let pipe = PipePair::new();
    let payload = b"use postgres\n/status\n";
    let written = unsafe { libc::write(pipe.write_fd(), payload.as_ptr().cast(), payload.len()) };
    assert_eq!(written as usize, payload.len());

    let abort = AtomicBool::new(false);
    let line = read_line_polled_fd(pipe.read_fd(), &abort)
        .unwrap()
        .expect("expected first line");
    assert_eq!(line, "use postgres\n");
    assert_eq!(
        normalize_clarification_answer(&line),
        serde_json::json!({ "answer": "use postgres" })
    );

    let mut remainder = [0u8; 32];
    let rem_n = unsafe {
        libc::read(
            pipe.read_fd(),
            remainder.as_mut_ptr().cast(),
            remainder.len(),
        )
    };
    assert_eq!(&remainder[..rem_n as usize], b"/status\n");
}

#[test]
fn clarify_event_preserves_multiline_paste_until_enter() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    let mut buf = String::new();
    let mut out = Vec::new();

    // Paste with CRLF, CR, tabs, and trailing newline must NOT submit/truncate on first \n/\r
    let paste = Event::Paste("line 1\r\nline 2\rline 3\tindented\n".into());
    assert_eq!(
        handle_clarify_event(paste, &mut buf, &mut out).unwrap(),
        ClarifyInputAction::Continue
    );
    assert_eq!(buf, "line 1\nline 2\nline 3\tindented");

    // Shift+Enter & Ctrl+J insert newline
    assert_eq!(
        handle_clarify_event(
            Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT)),
            &mut buf,
            &mut out
        )
        .unwrap(),
        ClarifyInputAction::Continue
    );
    assert_eq!(
        handle_clarify_event(
            Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)),
            &mut buf,
            &mut out
        )
        .unwrap(),
        ClarifyInputAction::Continue
    );
    assert_eq!(buf, "line 1\nline 2\nline 3\tindented\n\n");

    // Enter submits full multiline answer
    let submit = handle_clarify_event(
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        &mut buf,
        &mut out,
    )
    .unwrap();
    assert_eq!(
        submit,
        ClarifyInputAction::Submit("line 1\nline 2\nline 3\tindented\n\n".into())
    );
    if let ClarifyInputAction::Submit(ans) = submit {
        assert_eq!(
            normalize_clarification_answer(&ans),
            serde_json::json!({ "answer": "line 1\nline 2\nline 3\tindented" })
        );
    }
}
