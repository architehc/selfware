//! `ask_user` tool: lets the agent ask the human a single clarifying question
//! when the task direction is genuinely ambiguous.
//!
//! The tool is **rate-limited** (max `max_asks` per session), **user-disableable**
//! via `UiConfig::allow_clarification`, and **safe in headless mode** — it never
//! blocks on stdin when there is no TTY, instead returning a null answer so the
//! agent can proceed with its best assumption.

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::tools::Tool;

/// Maximum bytes buffered from a single interactive `ask_user` line before capping.
const MAX_CLARIFY_LINE_BYTES: usize = 64 * 1024;

/// Process-wide serializer ensuring concurrent or timed-out CLI `ask_user`
/// invocations never contend on terminal input.
static CLI_STDIN_READ_LOCK: Mutex<()> = Mutex::new(());

/// RAII guard that guarantees `esc_paused` and `esc_pause_ack` are cleared when
/// `ClarificationTool::execute` finishes, times out, or is cancelled.
struct EscPauseGuard<'a> {
    esc_paused: &'a AtomicBool,
    esc_pause_ack: &'a AtomicBool,
}

impl Drop for EscPauseGuard<'_> {
    fn drop(&mut self) {
        self.esc_paused.store(false, Ordering::Release);
        self.esc_pause_ack.store(false, Ordering::Release);
    }
}

/// RAII guard that signals the CLI input polling thread to abort and joins its
/// `JoinHandle` BEFORE `EscPauseGuard` restores raw terminal input or releases
/// `CLI_STDIN_READ_LOCK`.
struct StdinReaderJoinGuard {
    abort: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl StdinReaderJoinGuard {
    fn new(abort: Arc<AtomicBool>, handle: std::thread::JoinHandle<()>) -> Self {
        Self {
            abort,
            handle: Some(handle),
        }
    }

    async fn shutdown_and_join(&mut self) {
        self.abort.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            while !handle.is_finished() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let _ = handle.join();
        }
    }
}

impl Drop for StdinReaderJoinGuard {
    fn drop(&mut self) {
        self.abort.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// RAII guard that clears a generation-stamped `TaskControl` clarification
/// prompt when `ClarificationTool::execute` completes, times out, is cancelled,
/// or its future is dropped.
struct ClarificationPendingGuard<'a> {
    tc: &'a crate::lifecycle::TaskControl,
    generation: u64,
}

impl<'a> ClarificationPendingGuard<'a> {
    fn new(tc: &'a crate::lifecycle::TaskControl, question: &str) -> Self {
        let generation = tc.request_clarification_gen(question);
        Self { tc, generation }
    }
}

impl Drop for ClarificationPendingGuard<'_> {
    fn drop(&mut self) {
        self.tc.clear_clarification_for(self.generation);
    }
}

/// Normalize a raw user answer string into the `ask_user` JSON response payload.
/// Empty answers or explicit `"skip"` / `"/skip"` keywords return
/// `answer: null` so the model proceeds with its best assumption, while
/// domain words such as `"default"`, `"pass"`, and `"none"` are preserved verbatim.
pub fn normalize_clarification_answer(raw: &str) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed.to_ascii_lowercase().as_str(), "skip" | "/skip") {
        serde_json::json!({
            "answer": null,
            "note": "user skipped the question; proceed with your best assumption"
        })
    } else {
        serde_json::json!({ "answer": trimmed })
    }
}

/// A tool that asks the human user one clarifying question.
///
/// Construct with [`ClarificationTool::new`] passing `enabled` (from config) and
/// `max_asks` (session-level rate limit), or [`ClarificationTool::with_interactive_controls`]
/// to wire the REPL's ESC-listener pause handshake and the TUI's `TaskControl`
/// clarification channel so `ask_user` never deadlocks on Linux/macOS/Windows.
pub struct ClarificationTool {
    enabled: bool,
    max_asks: u32,
    asked: AtomicU32,
    esc_paused: Arc<AtomicBool>,
    esc_pause_ack: Arc<AtomicBool>,
    cancel_token: Arc<AtomicBool>,
    task_control: Option<crate::lifecycle::TaskControl>,
    scripted_answers: Arc<Mutex<VecDeque<String>>>,
    timeout_override: Option<Duration>,
}

impl ClarificationTool {
    /// Create a new clarification tool.
    ///
    /// * `enabled` — whether user clarification is allowed at all (config flag).
    /// * `max_asks` — maximum number of questions permitted per session.
    pub fn new(enabled: bool, max_asks: u32) -> Self {
        Self {
            enabled,
            max_asks,
            asked: AtomicU32::new(0),
            esc_paused: Arc::new(AtomicBool::new(false)),
            esc_pause_ack: Arc::new(AtomicBool::new(false)),
            cancel_token: Arc::new(AtomicBool::new(false)),
            task_control: None,
            scripted_answers: Arc::new(Mutex::new(VecDeque::new())),
            timeout_override: None,
        }
    }

    /// Create a clarification tool wired to the agent's live REPL ESC-listener
    /// pause handshake (`esc_paused` / `esc_pause_ack`), `cancel_token`, and
    /// `TaskControl` (for answering `ask_user` directly inside the TUI or from
    /// simulated user agents).
    pub fn with_interactive_controls(
        enabled: bool,
        max_asks: u32,
        esc_paused: Arc<AtomicBool>,
        esc_pause_ack: Arc<AtomicBool>,
        cancel_token: Arc<AtomicBool>,
        task_control: crate::lifecycle::TaskControl,
    ) -> Self {
        Self {
            enabled,
            max_asks,
            asked: AtomicU32::new(0),
            esc_paused,
            esc_pause_ack,
            cancel_token,
            task_control: Some(task_control),
            scripted_answers: Arc::new(Mutex::new(VecDeque::new())),
            timeout_override: None,
        }
    }

    /// Override the maximum wait duration before `ask_user` auto-skips to prevent deadlocks.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout_override = Some(timeout);
        self
    }

    /// Queue a scripted answer for simulated user testing.
    pub fn push_scripted_answer(&self, answer: impl Into<String>) {
        self.scripted_answers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(answer.into());
    }

    /// Returns how many questions have been asked so far (mainly for testing).
    pub fn asked_count(&self) -> u32 {
        self.asked.load(Ordering::SeqCst)
    }

    fn effective_timeout(&self, default_secs: u64) -> Duration {
        if let Some(t) = self.timeout_override {
            return t;
        }
        if let Ok(val) = std::env::var("SELFWARE_ASK_USER_TIMEOUT_SECS") {
            if let Ok(secs) = val.trim().parse::<u64>() {
                return Duration::from_secs(secs.max(1));
            }
        }
        Duration::from_secs(default_secs)
    }
}

impl Default for ClarificationTool {
    fn default() -> Self {
        Self::new(true, 3)
    }
}

#[async_trait]
impl Tool for ClarificationTool {
    fn name(&self) -> &str {
        "ask_user"
    }

    fn description(&self) -> &str {
        "Ask the human user ONE concise clarifying question when the task \
         direction is genuinely ambiguous and you cannot proceed with a \
         reasonable assumption. Use very sparingly — most tasks can be \
         completed by making a sensible default choice. The response \
         contains an \"answer\" field (string or null) and a \"note\" field \
         with guidance when no answer is available."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": "A single, concise clarifying question for the user. \
                                   Keep it under 200 characters when possible."
                }
            },
            "required": ["question"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let question = args
            .get("question")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("missing required field: question"))?;

        // --- Guard 1: disabled by config ---
        if !self.enabled {
            return Ok(serde_json::json!({
                "answer": null,
                "note": "user clarification is disabled; proceed with your best assumption"
            }));
        }

        // --- Guard 2: rate limit exhausted ---
        if self.asked.load(Ordering::SeqCst) >= self.max_asks {
            return Ok(serde_json::json!({
                "answer": null,
                "note": "clarification limit reached for this session; proceed with your best assumption"
            }));
        }

        // --- Fast-path 0: Scripted / Simulated-User answer or env override ---
        let scripted = {
            let mut q = self
                .scripted_answers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            q.pop_front()
        }
        .or_else(|| std::env::var("SELFWARE_ASK_USER_AUTO_ANSWER").ok());
        if let Some(scripted) = scripted {
            self.asked.fetch_add(1, Ordering::SeqCst);
            return Ok(normalize_clarification_answer(&scripted));
        }

        // --- Guard 3: TUI mode or TaskControl-routed interactive clarification ---
        // Route the question through `TaskControl` using a generation-stamped RAII
        // guard (`ClarificationPendingGuard`) without touching `queued_messages`.
        if let Some(ref tc) = self.task_control {
            if tc.is_tui_clarification_enabled()
                || (crate::output::is_tui_active() && std::io::stdin().is_terminal())
            {
                self.asked.fetch_add(1, Ordering::SeqCst);
                let pending_guard = ClarificationPendingGuard::new(tc, question);
                let deadline = tokio::time::Instant::now() + self.effective_timeout(60);
                loop {
                    if self.cancel_token.load(Ordering::Relaxed) || crate::is_shutdown_requested() {
                        return Ok(serde_json::json!({
                            "answer": null,
                            "note": "user cancelled/skipped clarification; proceed with your best assumption"
                        }));
                    }
                    if let Some(ans) = tc.take_clarification_answer_for(pending_guard.generation) {
                        return Ok(normalize_clarification_answer(&ans));
                    }
                    if tokio::time::Instant::now() >= deadline {
                        return Ok(serde_json::json!({
                            "answer": null,
                            "note": "clarification timed out without user reply; proceed with your best assumption"
                        }));
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }

        if crate::output::is_tui_active() {
            return Ok(serde_json::json!({
                "answer": null,
                "note": "running in TUI mode; interactive clarification is not available — proceed with your best assumption"
            }));
        }

        // --- Guard 4: headless / non-interactive (NEVER block on stdin) ---
        if !std::io::stdin().is_terminal() {
            return Ok(serde_json::json!({
                "answer": null,
                "note": "running non-interactively; no user available — proceed with your best assumption"
            }));
        }

        // --- Interactive CLI Chat / REPL path: pause ESC listener & disable raw mode ---
        self.asked.fetch_add(1, Ordering::SeqCst);

        self.esc_paused.store(true, Ordering::Release);
        let _unpause_guard = EscPauseGuard {
            esc_paused: &self.esc_paused,
            esc_pause_ack: &self.esc_pause_ack,
        };
        let cli_pending_guard = self
            .task_control
            .as_ref()
            .map(|tc| ClarificationPendingGuard::new(tc, question));

        let ack_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
        while !self.esc_pause_ack.load(Ordering::Acquire)
            && tokio::time::Instant::now() < ack_deadline
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        if std::io::stdout().is_terminal() {
            let mut stdout = std::io::stdout();
            let _ = crossterm::execute!(stdout, crossterm::event::DisableBracketedPaste);
        }
        let _ = crossterm::terminal::disable_raw_mode();
        #[cfg(unix)]
        {
            let _ = unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
        }

        eprintln!();
        eprintln!("┌─ Clarification requested (ask_user) ──────────────────");
        eprintln!("│ {question}");
        eprintln!(
            "└─ (type your answer and press Enter, or Enter/'skip' to let Selfware decide) ─"
        );
        eprint!("  ❯ ");
        let _ = std::io::stderr().flush();

        // Read on a joined, serialized OS thread that polls non-blockingly (`crossterm::event::poll`
        // for live TTYs on both Unix and Windows with bracketed paste; `libc::poll` + 1-byte
        // `libc::read` for Unix non-TTY fds) WITHOUT locking `std::io::stdin()`, so
        // timeout/cancel/shutdown joins within <= 50ms before `CLI_STDIN_READ_LOCK` drops.
        let reader_abort = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let reader_abort_thread = Arc::clone(&reader_abort);
        let handle = std::thread::Builder::new()
            .name("ask-user-read".into())
            .spawn(move || {
                let _serial = CLI_STDIN_READ_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                #[cfg(unix)]
                let res = if std::io::stdin().is_terminal() {
                    read_line_polled_crossterm(&reader_abort_thread)
                } else {
                    read_line_polled_fd(libc::STDIN_FILENO, &reader_abort_thread)
                };
                #[cfg(not(unix))]
                let res = read_line_polled_crossterm(&reader_abort_thread);
                let _ = tx.send(res);
            })
            .map_err(|e| anyhow!("failed to spawn ask_user reader thread: {e}"))?;
        let mut reader_guard = StdinReaderJoinGuard::new(reader_abort, handle);

        await_cli_clarification_outcome(
            &mut rx,
            &mut reader_guard,
            &self.cancel_token,
            cli_pending_guard.as_ref(),
            self.effective_timeout(90),
        )
        .await
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata {
            read_only: true,
            destructive: false,
            risk_level: crate::safety::RiskLevel::Low,
            network_access: false,
            shell_execution: false,
        }
    }
}

/// Poll a Unix file descriptor in 25ms slices and read available input one byte
/// at a time via raw `libc::read` without locking `std::io::stdin()`, checking
/// `abort` and `is_shutdown_requested()` on every iteration so partial lines or
/// non-canonical TTY input can never wedge `ask_user`.
#[cfg(unix)]
fn read_line_polled_fd(fd: libc::c_int, abort: &AtomicBool) -> std::io::Result<Option<String>> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        if abort.load(Ordering::Acquire) || crate::is_shutdown_requested() {
            return Ok(None);
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, 25) };
        if ready == 0 {
            continue;
        }
        if ready < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if abort.load(Ordering::Acquire) || crate::is_shutdown_requested() {
            return Ok(None);
        }
        if (pfd.revents & libc::POLLNVAL) != 0 {
            return Ok(None);
        }
        if (pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            let mut byte = [0u8; 1];
            let n = unsafe { libc::read(fd, byte.as_mut_ptr().cast(), 1) };
            if n == 1 {
                buf.push(byte[0]);
                if byte[0] == b'\n' || buf.len() >= MAX_CLARIFY_LINE_BYTES {
                    return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
                }
            } else if n == 0 {
                return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
            } else {
                let err = std::io::Error::last_os_error();
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                ) {
                    continue;
                }
                return Err(err);
            }
        }
    }
}

/// Result of processing one `crossterm::event::Event` during `ask_user`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClarifyInputAction {
    Continue,
    Cancel,
    Submit(String),
}

/// Pure, platform-independent event handler for `ask_user` interactive input.
/// Preserves multiline pastes (`Event::Paste`) and `Shift+Enter`/`Alt+Enter`/`Ctrl+J`
/// newlines until bare `Enter` is pressed.
fn handle_clarify_event(
    event: crossterm::event::Event,
    buf: &mut String,
    out: &mut impl Write,
) -> std::io::Result<ClarifyInputAction> {
    use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

    match event {
        Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
            if key.code == KeyCode::Esc
                || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
            {
                write!(out, "\r\n")?;
                out.flush()?;
                return Ok(ClarifyInputAction::Cancel);
            }
            if (key.code == KeyCode::Enter
                && key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT))
                || (key.code == KeyCode::Char('j') && key.modifiers == KeyModifiers::CONTROL)
            {
                if buf.len() < MAX_CLARIFY_LINE_BYTES {
                    buf.push('\n');
                    write!(out, "\r\n")?;
                    out.flush()?;
                }
                return Ok(ClarifyInputAction::Continue);
            }
            match key.code {
                KeyCode::Enter => {
                    write!(out, "\r\n")?;
                    out.flush()?;
                    Ok(ClarifyInputAction::Submit(std::mem::take(buf)))
                }
                KeyCode::Backspace => {
                    if let Some(ch) = buf.pop() {
                        let cols = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                        if cols > 0 {
                            let bs = "\x08".repeat(cols);
                            let sp = " ".repeat(cols);
                            write!(out, "{bs}{sp}{bs}")?;
                            out.flush()?;
                        }
                    }
                    Ok(ClarifyInputAction::Continue)
                }
                KeyCode::Char(ch)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                        && buf.len() + ch.len_utf8() <= MAX_CLARIFY_LINE_BYTES =>
                {
                    buf.push(ch);
                    write!(out, "{ch}")?;
                    out.flush()?;
                    Ok(ClarifyInputAction::Continue)
                }
                _ => Ok(ClarifyInputAction::Continue),
            }
        }
        Event::Paste(pasted) => {
            let normalized = crate::input::paste::normalize_paste_payload(&pasted);
            if normalized.is_empty() {
                return Ok(ClarifyInputAction::Continue);
            }
            let remaining = MAX_CLARIFY_LINE_BYTES.saturating_sub(buf.len());
            if remaining == 0 {
                return Ok(ClarifyInputAction::Continue);
            }
            let mut end = remaining.min(normalized.len());
            while end > 0 && !normalized.is_char_boundary(end) {
                end -= 1;
            }
            let slice = &normalized[..end];
            if !slice.is_empty() {
                buf.push_str(slice);
                for (i, line) in slice.split('\n').enumerate() {
                    if i > 0 {
                        write!(out, "\r\n")?;
                    }
                    write!(out, "{line}")?;
                }
                out.flush()?;
            }
            Ok(ClarifyInputAction::Continue)
        }
        _ => Ok(ClarifyInputAction::Continue),
    }
}

/// Non-blocking TTY reader using `crossterm::event::poll` in 25ms slices with
/// bracketed paste enabled so `ask-user-read` never blocks in `StdinLock` or
/// truncates multiline pastes at the first newline.
fn read_line_polled_crossterm(abort: &AtomicBool) -> std::io::Result<Option<String>> {
    struct LocalRawGuard {
        bracketed_paste: bool,
    }
    impl Drop for LocalRawGuard {
        fn drop(&mut self) {
            if self.bracketed_paste {
                let mut stdout = std::io::stdout();
                let _ = crossterm::execute!(stdout, crossterm::event::DisableBracketedPaste);
            }
            let _ = crossterm::terminal::disable_raw_mode();
        }
    }

    let _ = crossterm::terminal::enable_raw_mode();
    crate::agent::interactive::keep_tty_output_newlines();
    let bracketed_paste = if std::io::stdout().is_terminal() {
        let mut stdout = std::io::stdout();
        crossterm::execute!(stdout, crossterm::event::EnableBracketedPaste).is_ok()
    } else {
        false
    };
    let _raw_guard = LocalRawGuard { bracketed_paste };
    let mut buf = String::new();
    let mut stderr = std::io::stderr();

    loop {
        if abort.load(Ordering::Acquire) || crate::is_shutdown_requested() {
            return Ok(None);
        }
        if !crossterm::event::poll(Duration::from_millis(25))? {
            continue;
        }
        if abort.load(Ordering::Acquire) || crate::is_shutdown_requested() {
            return Ok(None);
        }
        let event = crossterm::event::read()?;
        match handle_clarify_event(event, &mut buf, &mut stderr)? {
            ClarifyInputAction::Continue => {}
            ClarifyInputAction::Cancel => return Ok(None),
            ClarifyInputAction::Submit(answer) => return Ok(Some(answer)),
        }
    }
}

/// Wait for an interactive CLI clarification answer, cancellation, shutdown, or
/// timeout, guaranteeing `reader_guard.shutdown_and_join().await` completes
/// before returning and treating reader abort / channel disconnect as a clean
/// null-answer outcome.
async fn await_cli_clarification_outcome(
    rx: &mut tokio::sync::oneshot::Receiver<std::io::Result<Option<String>>>,
    reader_guard: &mut StdinReaderJoinGuard,
    cancel_token: &AtomicBool,
    cli_pending_guard: Option<&ClarificationPendingGuard<'_>>,
    timeout: Duration,
) -> Result<Value> {
    let deadline = tokio::time::Instant::now() + timeout;
    let outcome = loop {
        if cancel_token.load(Ordering::Relaxed) || crate::is_shutdown_requested() {
            break Ok(serde_json::json!({
                "answer": null,
                "note": "user interrupted clarification; proceed with your best assumption"
            }));
        }
        if let Some(guard) = cli_pending_guard {
            if let Some(ans) = guard.tc.take_clarification_answer_for(guard.generation) {
                break Ok(normalize_clarification_answer(&ans));
            }
        }
        match rx.try_recv() {
            Ok(Ok(Some(line))) => break Ok(normalize_clarification_answer(&line)),
            Ok(Ok(None)) | Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                break Ok(serde_json::json!({
                    "answer": null,
                    "note": "user interrupted clarification; proceed with your best assumption"
                }));
            }
            Ok(Err(e)) => break Err(anyhow!("failed to read user input: {e}")),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
        }
        if tokio::time::Instant::now() >= deadline {
            eprintln!("\n  [ask_user] No answer within timeout — proceeding with best assumption.");
            break Ok(serde_json::json!({
                "answer": null,
                "note": "no answer received within timeout; proceed with your best assumption"
            }));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    reader_guard.shutdown_and_join().await;
    outcome
}

#[cfg(test)]
#[path = "../../tests/unit/tools/clarify/clarify_test.rs"]
mod tests;
