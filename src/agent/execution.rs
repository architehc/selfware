use anyhow::{bail, Result};
use tracing::{debug, info};

use super::task_policy::{policy_envelope, PolicyKind};
use super::*;
use crate::errors::AgentError;
use crate::hooks::HookContext;

// Re-export items used by this module from sibling modules
pub(super) use super::recovery::ActionPrompt;

// Re-export type from tool_collect so existing call sites keep working
pub(super) use super::tool_collect::CollectedToolCall;

/// Default deadline (in milliseconds) to wait for the ESC listener to
/// acknowledge a pause request before giving up.  Kept as a `pub` constant
/// so callers or config layers can reference/override it if needed.
pub(super) const ESC_PAUSE_DEADLINE_MS: u64 = 250;

/// Marker embedded in the FILES:-guard discard directive so the recovery
/// layer (`recovery::build_no_action_prompt_message`) can recognize a pending
/// edit re-issue from the message tail alone — the Agent struct carries no
/// extra field for it. Single source of truth for both the push site (the
/// guard's discard branch) and the recovery check.
pub(super) const FILES_GUARD_DISCARD_MARKER: &str = "<files_guard_discarded_write/>";

/// Everything needed to re-record one turn's artifact once the agent knows
/// what it actually did with the response.
struct TurnArtifactCtx {
    step: usize,
    meta: Option<crate::api::types::ChatMetadata>,
    parsed: Vec<crate::api::types::ToolCall>,
    content: String,
    reasoning: Option<String>,
    /// Parsed tool names in call order.
    tool_names: Vec<String>,
}

/// Read a line from stdin, temporarily pausing the ESC listener so it yields
/// raw mode and stops competing for stdin events.  This prevents the deadlock
/// where `io::stdin().read_line()` blocks forever because crossterm raw mode
/// is active on another thread.
///
/// Input-ownership contract: once the listener acknowledges the pause
/// (`esc_pause_ack`), it has drained every event it already captured and does
/// not touch stdin again until unpaused, so for the rest of this call the
/// confirmation prompt is the SOLE reader of the input stream — no keystroke
/// can be split between the listener's queue buffer and this prompt. Events
/// that raced the handoff are discarded by the listener (with a logged note)
/// instead of being replayed later as a fake queued user message.
///
/// Timeout policy: there is deliberately NO timeout on the user's answer.
/// This prompt is the human-in-the-loop gate for destructive tool calls;
/// while it is open no tokens burn and no tool runs, so an idle prompt costs
/// nothing. A silent timeout would have to default to approve (unsafe) or to
/// deny (fabricating a decision the user never made) — both worse than
/// waiting. Ctrl+C remains available: the REPL's Ctrl+C signal handler still sets the
/// cancel token while this prompt is open. The only deadline here is
/// [`ESC_PAUSE_DEADLINE_MS`], which bounds the listener-handshake wait, never
/// the human's thinking time.
#[cfg(test)]
pub(super) async fn read_line_pausing_esc(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<String> {
    read_line_pausing_esc_with_deadline(
        esc_paused,
        esc_pause_ack,
        tokio::time::Duration::from_millis(ESC_PAUSE_DEADLINE_MS),
    )
    .await
}

/// Same as `read_line_pausing_esc` but with an explicit ESC-ack deadline,
/// allowing callers to tune the wait when 250 ms is too short or too long.
#[cfg(test)]
pub(super) async fn read_line_pausing_esc_with_deadline(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
) -> std::io::Result<String> {
    read_line_pausing_esc_bounded(esc_paused, esc_pause_ack, esc_deadline, None)
        .await
        .map(|line| line.unwrap_or_default())
}

/// RAII guard ensuring `esc_paused` and `esc_pause_ack` are unconditionally
/// reset to `false` (`Ordering::Release`) even if the awaiting future is
/// cancelled or dropped mid-handshake or while a blocking reader is in flight.
struct EscPauseGuard<'a> {
    esc_paused: &'a std::sync::atomic::AtomicBool,
    esc_pause_ack: &'a std::sync::atomic::AtomicBool,
}

impl<'a> EscPauseGuard<'a> {
    fn enter(
        esc_paused: &'a std::sync::atomic::AtomicBool,
        esc_pause_ack: &'a std::sync::atomic::AtomicBool,
    ) -> Self {
        esc_paused.store(true, std::sync::atomic::Ordering::Release);
        Self {
            esc_paused,
            esc_pause_ack,
        }
    }
}

impl Drop for EscPauseGuard<'_> {
    fn drop(&mut self) {
        self.esc_paused
            .store(false, std::sync::atomic::Ordering::Release);
        self.esc_pause_ack
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Run the blocking `f` (e.g. a pager that reads the keyboard) with the
/// ESC listener paused and the terminal in cooked mode, like
/// [`read_line_pausing_esc_bounded`] does for a typed answer.
pub(super) async fn with_esc_listener_paused<T: Send + 'static>(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
    f: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    use std::sync::atomic::Ordering;
    let _pause_guard = EscPauseGuard::enter(esc_paused, esc_pause_ack);
    let deadline = tokio::time::Instant::now() + esc_deadline;
    while !esc_pause_ack.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(tokio::time::Duration::from_millis(5)).await;
    }
    let _ = crossterm::terminal::disable_raw_mode();
    crate::tools::workspace_root::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e)))
}

/// Discard terminal input typed before a confirmation question is shown, so
/// a line the operator entered earlier (say, answering a yes/no question in
/// the model's prose) is not read as the answer to a prompt they have not
/// seen yet. In the REPL the ESC listener owns the keyboard and drains what
/// raced the handoff; a one-shot run (`run`, `-p`, `improve`, `batch`) has
/// no listener, the terminal stays in cooked mode for the whole run and the
/// tty queues every completed line for the next `read_line` — which is the
/// prompt's. Call this BEFORE printing the question: anything typed after
/// the question is on screen is a real answer and must be kept.
pub(super) fn discard_pending_stdin() {
    #[cfg(unix)]
    {
        // SAFETY: tcflush only takes a file descriptor and a queue selector;
        // on a non-terminal stdin it fails with ENOTTY and changes nothing.
        let _ = unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
    }
}

/// Weak registry associating an `Agent`'s `esc_paused` atomic with its
/// per-agent `cancelled` flag so 4-argument callers of
/// [`read_line_pausing_esc_bounded`] observe per-agent cancellation in addition
/// to global [`crate::is_shutdown_requested`].
fn esc_pause_cancel_registry() -> &'static std::sync::Mutex<
    std::collections::HashMap<usize, std::sync::Weak<std::sync::atomic::AtomicBool>>,
> {
    static REGISTRY: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<usize, std::sync::Weak<std::sync::atomic::AtomicBool>>,
        >,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub(super) fn register_esc_pause_cancel_token(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    cancelled: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let key = std::sync::Arc::as_ptr(esc_paused) as usize;
    let mut map = esc_pause_cancel_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, weak| weak.strong_count() > 0);
    map.insert(key, std::sync::Arc::downgrade(cancelled));
}

fn lookup_esc_pause_cancel_token(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
    let key = std::sync::Arc::as_ptr(esc_paused) as usize;
    let mut map = esc_pause_cancel_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match map.get(&key) {
        Some(weak) => match weak.upgrade() {
            Some(arc) => Some(arc),
            None => {
                map.remove(&key);
                None
            }
        },
        None => None,
    }
}

#[cfg(unix)]
struct ReaderAbortOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(unix)]
impl Drop for ReaderAbortOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(unix)]
struct CancellableStdinReader {
    fd: libc::c_int,
    abort: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(unix)]
impl CancellableStdinReader {
    fn stdin(abort: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self {
            fd: libc::STDIN_FILENO,
            abort,
        }
    }
}

#[cfg(unix)]
impl std::io::Read for CancellableStdinReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::sync::atomic::Ordering;
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.abort.load(Ordering::Acquire) || crate::is_shutdown_requested() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "stdin prompt read aborted",
                ));
            }
            let mut pfd = libc::pollfd {
                fd: self.fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `pfd` is a valid stack `pollfd` polling `self.fd`.
            let rc = unsafe { libc::poll(&mut pfd, 1, 25) };
            if rc < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if rc == 0 {
                continue;
            }
            // Re-check abort / shutdown immediately after `poll` returns `rc > 0`
            // so a cancellation that raced `poll` never steals a byte via `libc::read`.
            if self.abort.load(Ordering::Acquire) || crate::is_shutdown_requested() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "stdin prompt read aborted",
                ));
            }
            if (pfd.revents & libc::POLLNVAL) != 0 {
                return Err(std::io::Error::from_raw_os_error(libc::EBADF));
            }
            if (pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) == 0 {
                continue;
            }
            // Read 1 byte at a time so sequential prompts never lose buffered bytes past `\n`.
            let mut byte = 0u8;
            // SAFETY: `&mut byte` is a valid 1-byte destination buffer.
            let n =
                unsafe { libc::read(self.fd, (&mut byte as *mut u8).cast::<libc::c_void>(), 1) };
            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                return Ok(0);
            }
            buf[0] = byte;
            return Ok(1);
        }
    }
}

#[cfg(unix)]
async fn read_line_pausing_esc_cancellable_with_abort<R, F>(
    reader_factory: F,
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
    answer_timeout: Option<tokio::time::Duration>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<Option<String>>
where
    R: std::io::BufRead + Send + 'static,
    F: FnOnce(std::sync::Arc<std::sync::atomic::AtomicBool>) -> R + Send + 'static,
{
    use std::sync::atomic::{AtomicBool, Ordering};

    // Signal the ESC listener to pause and release raw mode; `_pause_guard`
    // guarantees unpause even if this future is cancelled/dropped mid-read.
    let _pause_guard = EscPauseGuard::enter(esc_paused, esc_pause_ack);
    let registered_cancel = lookup_esc_pause_cancel_token(esc_paused);
    let is_cancelled = || {
        cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || registered_cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Acquire))
            || crate::is_shutdown_requested()
    };

    if is_cancelled() {
        return Ok(None);
    }

    let deadline = tokio::time::Instant::now() + esc_deadline;
    while !esc_pause_ack.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
        if is_cancelled() {
            return Ok(None);
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(5)).await;
    }
    if is_cancelled() {
        return Ok(None);
    }

    // The ack wait can time out with raw mode still active; reading then means
    // the user's keystrokes are not echoed and Enter never prints a newline, so
    // the next output glues onto the prompt line ("Execute? ...: ✓ ..."). Force
    // cooked mode before reading — idempotent, and the listener re-enables raw
    // mode itself after unpause.
    let _ = crossterm::terminal::disable_raw_mode();

    let reader_abort = std::sync::Arc::new(AtomicBool::new(false));
    let _abort_guard = ReaderAbortOnDrop(std::sync::Arc::clone(&reader_abort));
    let worker_abort = std::sync::Arc::clone(&reader_abort);

    let mut join_handle = tokio::task::spawn_blocking(move || {
        let mut reader = reader_factory(worker_abort);
        let mut line = String::new();
        reader.read_line(&mut line).map(|_| line)
    });

    let timeout_deadline = answer_timeout.map(|limit| tokio::time::Instant::now() + limit);

    loop {
        if is_cancelled() {
            reader_abort.store(true, Ordering::Release);
            let _ = tokio::time::timeout(tokio::time::Duration::from_millis(500), &mut join_handle)
                .await;
            return Ok(None);
        }
        tokio::select! {
            biased;
            join_res = &mut join_handle => {
                if is_cancelled() {
                    return Ok(None);
                }
                return match join_res {
                    Ok(Ok(line)) => Ok(Some(line)),
                    Ok(Err(err)) if reader_abort.load(Ordering::Acquire) && err.kind() == std::io::ErrorKind::TimedOut => Ok(None),
                    Ok(Err(err)) => Err(err),
                    Err(join_err) => Err(std::io::Error::other(join_err)),
                };
            }
            _ = async {
                match timeout_deadline {
                    Some(dl) => tokio::time::sleep_until(dl).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                reader_abort.store(true, Ordering::Release);
                let _ =
                    tokio::time::timeout(tokio::time::Duration::from_millis(500), &mut join_handle)
                        .await;
                return Ok(None);
            }
            _ = tokio::time::sleep(tokio::time::Duration::from_millis(5)) => {
                if is_cancelled() {
                    reader_abort.store(true, Ordering::Release);
                    let _ =
                        tokio::time::timeout(tokio::time::Duration::from_millis(500), &mut join_handle)
                            .await;
                    return Ok(None);
                }
            }
        }
    }
}

/// Maximum bytes buffered from a single interactive console confirmation line.
#[cfg_attr(all(unix, not(test)), allow(dead_code))]
const MAX_CONSOLE_PROMPT_LINE_BYTES: usize = 64 * 1024;

/// Maximum concurrent OS worker threads permitted in the generic channel-backed
/// line-reader fallback pool so repeated cancellations on wedged streams never
/// leak unbounded detached OS threads.
const MAX_CHANNEL_LINE_WORKERS: usize = 8;

/// Process-wide serializer ensuring polled interactive console prompts never
/// contend concurrently on terminal events.
#[cfg_attr(all(unix, not(test)), allow(dead_code))]
static CONSOLE_PROMPT_READ_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg_attr(all(unix, not(test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConsolePromptAction {
    Continue,
    Cancel,
    Submit(String),
}

/// Pure, platform-independent `crossterm::event::Event` line editor for interactive
/// console confirmation prompts (`#[cfg(not(unix))]` TTYs and cross-platform tests).
/// Handles `KeyCode::Char`, `Backspace`, `Enter`, `Esc`, `Ctrl+C`, and `Event::Paste`
/// without locking `std::io::stdin()` or issuing a blocking `ReadFile(STD_INPUT_HANDLE)`.
#[cfg_attr(all(unix, not(test)), allow(dead_code))]
fn handle_console_prompt_event(
    event: crossterm::event::Event,
    buf: &mut String,
    out: &mut impl std::io::Write,
) -> std::io::Result<ConsolePromptAction> {
    use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

    match event {
        Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
            if key.code == KeyCode::Esc
                || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
            {
                write!(out, "\r\n")?;
                out.flush()?;
                return Ok(ConsolePromptAction::Cancel);
            }
            match key.code {
                KeyCode::Enter => {
                    write!(out, "\r\n")?;
                    out.flush()?;
                    let mut submitted = std::mem::take(buf);
                    submitted.push('\n');
                    Ok(ConsolePromptAction::Submit(submitted))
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
                    Ok(ConsolePromptAction::Continue)
                }
                KeyCode::Char(ch)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                        && buf.len() + ch.len_utf8() <= MAX_CONSOLE_PROMPT_LINE_BYTES =>
                {
                    buf.push(ch);
                    write!(out, "{ch}")?;
                    out.flush()?;
                    Ok(ConsolePromptAction::Continue)
                }
                _ => Ok(ConsolePromptAction::Continue),
            }
        }
        Event::Paste(pasted) => {
            let normalized = crate::input::paste::normalize_paste_payload(&pasted);
            if normalized.is_empty() {
                return Ok(ConsolePromptAction::Continue);
            }
            let single_line = normalized.replace('\n', " ");
            let remaining = MAX_CONSOLE_PROMPT_LINE_BYTES.saturating_sub(buf.len());
            if remaining == 0 {
                return Ok(ConsolePromptAction::Continue);
            }
            let mut end = remaining.min(single_line.len());
            while end > 0 && !single_line.is_char_boundary(end) {
                end -= 1;
            }
            let slice = &single_line[..end];
            if !slice.is_empty() {
                buf.push_str(slice);
                write!(out, "{slice}")?;
                out.flush()?;
            }
            Ok(ConsolePromptAction::Continue)
        }
        _ => Ok(ConsolePromptAction::Continue),
    }
}

/// RAII join guard that signals `abort = true` and joins the polled console reader
/// worker thread BEFORE [`EscPauseGuard`] drops and unpauses the ESC listener.
#[cfg_attr(all(unix, not(test)), allow(dead_code))]
struct StdinPolledJoinGuard {
    abort: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

#[cfg_attr(all(unix, not(test)), allow(dead_code))]
impl StdinPolledJoinGuard {
    fn new(
        abort: std::sync::Arc<std::sync::atomic::AtomicBool>,
        handle: std::thread::JoinHandle<()>,
    ) -> Self {
        Self {
            abort,
            handle: Some(handle),
        }
    }

    async fn shutdown_and_join(&mut self) {
        self.abort.store(true, std::sync::atomic::Ordering::Release);
        if let Some(handle) = self.handle.take() {
            while !handle.is_finished() {
                tokio::time::sleep(tokio::time::Duration::from_millis(5)).await;
            }
            let _ = handle.join();
        }
    }
}

impl Drop for StdinPolledJoinGuard {
    fn drop(&mut self) {
        self.abort.store(true, std::sync::atomic::Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Poll an event source in 25ms slices without locking `std::io::stdin()`,
/// checking `abort` and `is_shutdown_requested()` before and after each poll.
#[cfg_attr(all(unix, not(test)), allow(dead_code))]
fn read_line_polled_console_with_source<P, W>(
    abort: &std::sync::atomic::AtomicBool,
    mut poll_next: P,
    out: &mut W,
) -> std::io::Result<Option<String>>
where
    P: FnMut(
        std::time::Duration,
        &std::sync::atomic::AtomicBool,
    ) -> std::io::Result<Option<crossterm::event::Event>>,
    W: std::io::Write,
{
    use std::sync::atomic::Ordering;

    let mut buf = String::new();
    loop {
        if abort.load(Ordering::Acquire) || crate::is_shutdown_requested() {
            return Ok(None);
        }
        let Some(event) = poll_next(std::time::Duration::from_millis(25), abort)? else {
            continue;
        };
        match handle_console_prompt_event(event, &mut buf, out)? {
            ConsolePromptAction::Continue => {}
            ConsolePromptAction::Cancel => return Ok(None),
            ConsolePromptAction::Submit(line) => return Ok(Some(line)),
        }
    }
}

#[cfg_attr(unix, allow(dead_code))]
fn read_line_polled_crossterm_console(
    abort: &std::sync::atomic::AtomicBool,
) -> std::io::Result<Option<String>> {
    use std::io::IsTerminal;
    use std::sync::atomic::Ordering;

    struct LocalConsoleRawGuard {
        bracketed_paste: bool,
    }
    impl Drop for LocalConsoleRawGuard {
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
    let _raw_guard = LocalConsoleRawGuard { bracketed_paste };
    let mut stderr = std::io::stderr();

    read_line_polled_console_with_source(
        abort,
        |slice, abort_flag| {
            if !crossterm::event::poll(slice)? {
                return Ok(None);
            }
            if abort_flag.load(Ordering::Acquire) || crate::is_shutdown_requested() {
                return Ok(None);
            }
            crossterm::event::read().map(Some)
        },
        &mut stderr,
    )
}

/// Pause the ESC listener, run a non-blocking 25ms-polled console reader thread,
/// and guarantee that the worker thread is signalled and **joined while `esc_paused`
/// is still `true`** (before [`EscPauseGuard`] drops and unpauses the ESC listener).
#[cfg_attr(all(unix, not(test)), allow(dead_code))]
async fn read_line_pausing_esc_polled_console<F>(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
    answer_timeout: Option<tokio::time::Duration>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    worker_fn: F,
) -> std::io::Result<Option<String>>
where
    F: FnOnce(&std::sync::atomic::AtomicBool) -> std::io::Result<Option<String>> + Send + 'static,
{
    use std::sync::atomic::{AtomicBool, Ordering};

    // Declared FIRST so `_pause_guard` drops LAST — strictly AFTER `join_guard`
    // signals `reader_abort` and joins the polled reader thread (`P1 #5a`).
    let _pause_guard = EscPauseGuard::enter(esc_paused, esc_pause_ack);
    let registered_cancel = lookup_esc_pause_cancel_token(esc_paused);
    let is_cancelled = || {
        cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || registered_cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Acquire))
            || crate::is_shutdown_requested()
    };

    if is_cancelled() {
        return Ok(None);
    }

    let deadline = tokio::time::Instant::now() + esc_deadline;
    while !esc_pause_ack.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
        if is_cancelled() {
            return Ok(None);
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(2)).await;
    }
    if is_cancelled() {
        return Ok(None);
    }

    let _ = crossterm::terminal::disable_raw_mode();

    let reader_abort = std::sync::Arc::new(AtomicBool::new(false));
    let worker_abort = std::sync::Arc::clone(&reader_abort);
    let (tx, mut rx) = tokio::sync::oneshot::channel::<std::io::Result<Option<String>>>();
    let handle = std::thread::Builder::new()
        .name("selfware-polled-console-reader".to_string())
        .spawn(move || {
            let _serial = CONSOLE_PROMPT_READ_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let res = worker_fn(&worker_abort);
            let _ = tx.send(res);
        })
        .map_err(std::io::Error::other)?;
    let mut join_guard = StdinPolledJoinGuard::new(reader_abort, handle);

    let timeout_deadline = answer_timeout.map(|limit| tokio::time::Instant::now() + limit);
    let outcome = loop {
        if is_cancelled() {
            break Ok(None);
        }
        tokio::select! {
            biased;
            recv_res = &mut rx => {
                if is_cancelled() {
                    break Ok(None);
                }
                break match recv_res {
                    Ok(res) => res,
                    Err(_closed) => Ok(None),
                };
            }
            _ = async {
                match timeout_deadline {
                    Some(dl) => tokio::time::sleep_until(dl).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                break Ok(None);
            }
            _ = tokio::time::sleep(tokio::time::Duration::from_millis(5)) => {
                if is_cancelled() {
                    break Ok(None);
                }
            }
        }
    };

    join_guard.shutdown_and_join().await;
    outcome
}

type BoxedChannelLineJob = Box<dyn FnOnce() + Send + 'static>;

struct BoundedChannelReaderPool {
    job_tx: std::sync::mpsc::Sender<(
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        BoxedChannelLineJob,
    )>,
    job_rx: std::sync::Arc<
        std::sync::Mutex<
            std::sync::mpsc::Receiver<(
                std::sync::Arc<std::sync::atomic::AtomicBool>,
                BoxedChannelLineJob,
            )>,
        >,
    >,
    live_workers: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    busy_workers: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl BoundedChannelReaderPool {
    fn global() -> &'static Self {
        static POOL: std::sync::OnceLock<BoundedChannelReaderPool> = std::sync::OnceLock::new();
        POOL.get_or_init(|| {
            let (job_tx, job_rx) = std::sync::mpsc::channel();
            Self {
                job_tx,
                job_rx: std::sync::Arc::new(std::sync::Mutex::new(job_rx)),
                live_workers: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                busy_workers: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            }
        })
    }

    #[cfg(test)]
    fn live_worker_count(&self) -> usize {
        self.live_workers.load(std::sync::atomic::Ordering::Acquire)
    }

    fn ensure_worker_capacity(&self) -> std::io::Result<()> {
        use std::sync::atomic::Ordering;

        let live = self.live_workers.load(Ordering::Acquire);
        let busy = self.busy_workers.load(Ordering::Acquire);
        if live > busy || live >= MAX_CHANNEL_LINE_WORKERS {
            return Ok(());
        }
        if self
            .live_workers
            .compare_exchange(live, live + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Ok(());
        }

        let rx = std::sync::Arc::clone(&self.job_rx);
        let live_workers = std::sync::Arc::clone(&self.live_workers);
        let busy_workers = std::sync::Arc::clone(&self.busy_workers);

        struct WorkerCountGuard(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for WorkerCountGuard {
            fn drop(&mut self) {
                self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            }
        }

        if let Err(err) = std::thread::Builder::new()
            .name("selfware-cancellable-line-reader".to_string())
            .spawn(move || {
                let _live_guard = WorkerCountGuard(live_workers);
                loop {
                    let next_job = {
                        let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                        guard.recv()
                    };
                    let Ok((job_aborted, job)) = next_job else {
                        break;
                    };
                    if job_aborted.load(Ordering::Acquire) {
                        continue;
                    }
                    struct BusyGuard<'a>(&'a std::sync::atomic::AtomicUsize);
                    impl Drop for BusyGuard<'_> {
                        fn drop(&mut self) {
                            self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                        }
                    }
                    busy_workers.fetch_add(1, Ordering::AcqRel);
                    let _busy = BusyGuard(&busy_workers);
                    job();
                }
            })
        {
            self.live_workers.fetch_sub(1, Ordering::AcqRel);
            return Err(std::io::Error::other(err));
        }
        Ok(())
    }

    fn submit(
        &self,
        job_aborted: std::sync::Arc<std::sync::atomic::AtomicBool>,
        job: BoxedChannelLineJob,
    ) -> std::io::Result<()> {
        self.ensure_worker_capacity()?;
        self.job_tx
            .send((job_aborted, job))
            .map_err(|e| std::io::Error::other(format!("channel reader pool closed: {e}")))
    }
}

/// Race a bounded channel-backed background OS line-reader against `answer_timeout`,
/// explicit `cancel`, `registered_cancel`, and global [`crate::is_shutdown_requested`].
///
/// Routes `std::io::Stdin` readers through the singleton unbuffered-outer
/// [`stdin_channel_dispatcher`] (preventing 8 KiB `BufReader` line-slurping and
/// thread proliferation) and executes generic `BufRead` streams on a bounded
/// reusable worker pool ([`MAX_CHANNEL_LINE_WORKERS`]) so repeated cancellations
/// never leak unbounded detached OS threads.
pub(crate) async fn read_line_channel_cancellable<R, F>(
    reader_factory: F,
    answer_timeout: Option<tokio::time::Duration>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    registered_cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<String>
where
    R: std::io::BufRead + Send + 'static,
    F: FnOnce() -> R + Send + 'static,
{
    use std::sync::atomic::{AtomicBool, Ordering};

    let is_cancelled = || {
        cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || registered_cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || crate::is_shutdown_requested()
    };

    if is_cancelled() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "stdin prompt read cancelled",
        ));
    }

    if std::any::TypeId::of::<R>() == std::any::TypeId::of::<std::io::BufReader<std::io::Stdin>>()
        || std::any::TypeId::of::<R>() == std::any::TypeId::of::<std::io::StdinLock<'static>>()
    {
        drop(reader_factory);
        return stdin_channel_dispatcher()?
            .read_line_cancellable(answer_timeout, cancel, registered_cancel)
            .await;
    }

    let (tx, rx) = tokio::sync::oneshot::channel::<std::io::Result<String>>();
    let job_aborted = std::sync::Arc::new(AtomicBool::new(false));
    struct MarkJobAbortedOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for MarkJobAbortedOnDrop {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Release);
        }
    }
    let _job_guard = MarkJobAbortedOnDrop(std::sync::Arc::clone(&job_aborted));
    let worker_aborted = std::sync::Arc::clone(&job_aborted);

    BoundedChannelReaderPool::global().submit(
        job_aborted,
        Box::new(move || {
            if worker_aborted.load(Ordering::Acquire) {
                return;
            }
            let mut reader = reader_factory();
            let mut line = String::new();
            let res = reader.read_line(&mut line).map(|_| line);
            let _ = tx.send(res);
        }),
    )?;

    await_line_receiver_cancellable(rx, answer_timeout, cancel, registered_cancel).await
}

async fn await_line_receiver_cancellable(
    mut rx: tokio::sync::oneshot::Receiver<std::io::Result<String>>,
    answer_timeout: Option<tokio::time::Duration>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    registered_cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<String> {
    use std::sync::atomic::Ordering;

    let is_cancelled = || {
        cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || registered_cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || crate::is_shutdown_requested()
    };

    let timeout_deadline = answer_timeout.map(|limit| tokio::time::Instant::now() + limit);

    loop {
        if is_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "stdin prompt read cancelled",
            ));
        }
        tokio::select! {
            biased;
            recv_res = &mut rx => {
                if is_cancelled() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "stdin prompt read cancelled",
                    ));
                }
                return match recv_res {
                    Ok(res) => res,
                    Err(_closed) => Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "stdin reader channel closed unexpectedly",
                    )),
                };
            }
            _ = async {
                match timeout_deadline {
                    Some(dl) => tokio::time::sleep_until(dl).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "stdin prompt read timed out",
                ));
            }
            _ = tokio::time::sleep(tokio::time::Duration::from_millis(2)) => {
                if is_cancelled() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "stdin prompt read cancelled",
                    ));
                }
            }
        }
    }
}

/// Persistent single-worker channel-backed line dispatcher for streams whose kernel
/// `read()` cannot be interrupted by `poll()` (such as `#[cfg(not(unix))]` `stdin()`).
///
/// Ensures at most one OS thread ever blocks on the underlying stream, allows callers
/// to cancel/timeout immediately via `tokio::select!` without waiting for `\n`/EOF,
/// and discards any late line completed for an already-cancelled request ID so stale
/// input never answers a later confirmation prompt.
type ChannelDispatcherSlot = (
    u64,
    Option<tokio::sync::oneshot::Sender<std::io::Result<String>>>,
);

struct ChannelLineDispatcher {
    active_slot: std::sync::Arc<std::sync::Mutex<ChannelDispatcherSlot>>,
    wake_tx: std::sync::mpsc::Sender<u64>,
    next_id: std::sync::atomic::AtomicU64,
}

impl ChannelLineDispatcher {
    #[cfg(test)]
    fn spawn<R, F>(reader_factory: F) -> std::io::Result<Self>
    where
        R: std::io::BufRead + Send + 'static,
        F: FnOnce() -> R + Send + 'static,
    {
        let mut reader_opt: Option<R> = None;
        let mut factory_opt = Some(reader_factory);
        Self::spawn_line_fn(move |line| {
            let reader = match &mut reader_opt {
                Some(r) => r,
                None => {
                    let init = factory_opt
                        .take()
                        .expect("ChannelLineDispatcher reader_factory initialized once");
                    reader_opt.insert(init())
                }
            };
            reader.read_line(line)
        })
    }

    fn spawn_line_fn<G>(mut read_line_fn: G) -> std::io::Result<Self>
    where
        G: FnMut(&mut String) -> std::io::Result<usize> + Send + 'static,
    {
        let active_slot =
            std::sync::Arc::new(std::sync::Mutex::<ChannelDispatcherSlot>::new((0u64, None)));
        let slot_worker = std::sync::Arc::clone(&active_slot);
        let (wake_tx, wake_rx) = std::sync::mpsc::channel::<u64>();
        std::thread::Builder::new()
            .name("selfware-stdin-channel-dispatcher".to_string())
            .spawn(move || {
                while let Ok(mut req_id) = wake_rx.recv() {
                    while let Ok(newer_id) = wake_rx.try_recv() {
                        req_id = newer_id;
                    }
                    {
                        let guard = slot_worker.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.0 != req_id || guard.1.is_none() {
                            continue;
                        }
                    }
                    let mut line = String::new();
                    let res = read_line_fn(&mut line).map(|_| line);
                    let mut guard = slot_worker.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.0 == req_id {
                        if let Some(tx) = guard.1.take() {
                            let _ = tx.send(res);
                        }
                    }
                }
            })
            .map_err(std::io::Error::other)?;

        Ok(Self {
            active_slot,
            wake_tx,
            next_id: std::sync::atomic::AtomicU64::new(1),
        })
    }

    async fn read_line_cancellable(
        &self,
        answer_timeout: Option<tokio::time::Duration>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        registered_cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> std::io::Result<String> {
        use std::sync::atomic::Ordering;

        let req_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut guard = self.active_slot.lock().unwrap_or_else(|e| e.into_inner());
            *guard = (req_id, Some(tx));
        }
        let _ = self.wake_tx.send(req_id);

        struct ClearSlotOnDrop<'a> {
            slot: &'a std::sync::Mutex<ChannelDispatcherSlot>,
            req_id: u64,
        }
        impl Drop for ClearSlotOnDrop<'_> {
            fn drop(&mut self) {
                let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
                if guard.0 == self.req_id {
                    guard.1 = None;
                }
            }
        }
        let _slot_guard = ClearSlotOnDrop {
            slot: &self.active_slot,
            req_id,
        };

        await_line_receiver_cancellable(rx, answer_timeout, cancel, registered_cancel).await
    }
}

/// Singleton line-by-line `std::io::stdin().read_line(...)` dispatcher for non-TTY
/// stdin pipes. Deliberately avoids wrapping `std::io::stdin()` in an outer 8 KiB
/// `BufReader::new(std::io::stdin())` so subsequent lines remain in `std::io::Stdin`'s
/// shared buffer instead of being slurped into a private buffer.
fn stdin_channel_dispatcher() -> std::io::Result<&'static ChannelLineDispatcher> {
    static DISPATCHER: std::sync::OnceLock<Result<ChannelLineDispatcher, String>> =
        std::sync::OnceLock::new();
    match DISPATCHER.get_or_init(|| {
        ChannelLineDispatcher::spawn_line_fn(|line| std::io::stdin().read_line(line))
            .map_err(|e| e.to_string())
    }) {
        Ok(d) => Ok(d),
        Err(msg) => Err(std::io::Error::other(msg.clone())),
    }
}

/// Cross-platform cancellation-aware line-reader that pauses the ESC listener,
/// races a channel-backed background OS reader against `answer_timeout`, `cancel`,
/// per-agent registered cancel tokens, and [`crate::is_shutdown_requested`], and
/// unconditionally clears `esc_paused` / `esc_pause_ack` via [`EscPauseGuard`] on
/// completion, timeout, cancellation, or drop without waiting for EOF/newline.
#[allow(dead_code)]
pub(crate) async fn read_line_pausing_esc_cancellable<R, F>(
    reader_factory: F,
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
    answer_timeout: Option<tokio::time::Duration>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<Option<String>>
where
    R: std::io::BufRead + Send + 'static,
    F: FnOnce() -> R + Send + 'static,
{
    use std::sync::atomic::Ordering;

    let _pause_guard = EscPauseGuard::enter(esc_paused, esc_pause_ack);
    let registered_cancel = lookup_esc_pause_cancel_token(esc_paused);
    let is_cancelled = || {
        cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || registered_cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Acquire))
            || crate::is_shutdown_requested()
    };

    if is_cancelled() {
        return Ok(None);
    }

    let deadline = tokio::time::Instant::now() + esc_deadline;
    while !esc_pause_ack.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
        if is_cancelled() {
            return Ok(None);
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(2)).await;
    }
    if is_cancelled() {
        return Ok(None);
    }

    let _ = crossterm::terminal::disable_raw_mode();

    match read_line_channel_cancellable(
        reader_factory,
        answer_timeout,
        cancel,
        registered_cancel.as_deref(),
    )
    .await
    {
        Ok(line) => Ok(Some(line)),
        Err(err) if err.kind() == std::io::ErrorKind::TimedOut => Ok(None),
        Err(err) => Err(err),
    }
}

/// `read_line_pausing_esc` with an optional bound on how long to wait for
/// the operator and automatic cancellation awareness (observing both the
/// owning `Agent`'s `cancelled` flag and global [`crate::is_shutdown_requested`]).
/// `Ok(None)` means the bound elapsed or cancellation fired with no answer.
/// The ESC listener is always unpaused afterwards.
pub(crate) async fn read_line_pausing_esc_bounded(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
    answer_timeout: Option<tokio::time::Duration>,
) -> std::io::Result<Option<String>> {
    #[cfg(unix)]
    {
        read_line_pausing_esc_cancellable_with_abort(
            move |abort| {
                std::io::BufReader::with_capacity(64, CancellableStdinReader::stdin(abort))
            },
            esc_paused,
            esc_pause_ack,
            esc_deadline,
            answer_timeout,
            None,
        )
        .await
    }
    #[cfg(not(unix))]
    {
        use std::io::IsTerminal;
        use std::sync::atomic::Ordering;

        if std::io::stdin().is_terminal() {
            return read_line_pausing_esc_polled_console(
                esc_paused,
                esc_pause_ack,
                esc_deadline,
                answer_timeout,
                None,
                read_line_polled_crossterm_console,
            )
            .await;
        }

        let _pause_guard = EscPauseGuard::enter(esc_paused, esc_pause_ack);
        let registered_cancel = lookup_esc_pause_cancel_token(esc_paused);
        let is_cancelled = || {
            registered_cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Acquire))
                || crate::is_shutdown_requested()
        };
        if is_cancelled() {
            return Ok(None);
        }

        let deadline = tokio::time::Instant::now() + esc_deadline;
        while !esc_pause_ack.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
            if is_cancelled() {
                return Ok(None);
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(2)).await;
        }
        if is_cancelled() {
            return Ok(None);
        }

        let _ = crossterm::terminal::disable_raw_mode();
        let dispatcher = stdin_channel_dispatcher()?;
        match dispatcher
            .read_line_cancellable(answer_timeout, None, registered_cancel.as_deref())
            .await
        {
            Ok(line) => Ok(Some(line)),
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => Ok(None),
            Err(err) => Err(err),
        }
    }
}

/// Count source files in the current workdir (up to `cap`, then early-return).
///
/// Used by the ESCALATED progress guard to decide whether the workdir is a
/// real existing codebase (in which case the Rust scaffold injection is the
/// wrong move) or an empty SAB-style scratch project (where scaffold is fine).
///
/// We only need to know whether *any* substantial source exists, so we cap
/// the count and skip well-known build / dependency / cache directories. The
/// scaffold target `src/lib.rs` itself is excluded so that an empty SAB
/// template still reports zero.
pub(super) async fn count_source_files_in_workdir(cap: usize) -> usize {
    use std::path::Path;

    const SOURCE_EXTS: &[&str] = &[
        "rs", "py", "go", "js", "ts", "jsx", "tsx", "java", "rb", "c", "cpp", "cc", "cxx", "h",
        "hpp", "kt", "swift", "scala", "ml", "fs", "cs", "php", "lua", "ex", "exs", "erl", "clj",
        "dart", "zig",
    ];
    const EXCLUDED_DIRS: &[&str] = &[
        "target",
        "node_modules",
        "vendor",
        ".git",
        "__pycache__",
        "dist",
        "build",
        ".venv",
        "venv",
        "env",
        "out",
        ".next",
        ".cache",
        "site-packages",
    ];

    let workdir = crate::tools::workspace_root::current_path();

    tokio::task::spawn_blocking(move || {
        let mut count = 0usize;
        let walker = walkdir::WalkDir::new(&workdir)
            .max_depth(4)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                if e.depth() == 0 {
                    return !crate::safety::source_context::discovery_root_is_private(e.path());
                }
                crate::evolve::graph::retain_repository_entry(e)
                    && !EXCLUDED_DIRS.contains(&name.as_ref())
            });

        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();

            // Skip the scaffold target itself.
            if path.file_name() == Some(std::ffi::OsStr::new("lib.rs"))
                && path.parent().and_then(Path::file_name) == Some(std::ffi::OsStr::new("src"))
                && path.parent().and_then(Path::parent) == Some(workdir.as_path())
            {
                continue;
            }

            let ext = match path.extension().and_then(|e| e.to_str()) {
                Some(e) => e.to_ascii_lowercase(),
                None => continue,
            };
            if !SOURCE_EXTS.contains(&ext.as_str()) {
                continue;
            }
            count += 1;
            if count >= cap {
                return count;
            }
        }
        count
    })
    .await
    .unwrap_or(0)
}

/// Manifests that declare the workdir's home language as something other than
/// Rust. The ESCALATED progress guard consults these to stop the Rust scaffold
/// (`src/lib.rs` + `cargo test`) from being injected into a fresh Python / JS /
/// Go / ... project whose only sign of life is its manifest — writing a
/// foreign-language stub into it pollutes real work and points the agent at a
/// toolchain that cannot test its deliverable.
const NON_RUST_WORKDIR_MANIFESTS: &[&str] = &[
    // Python
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "Pipfile",
    "poetry.lock",
    "uv.lock",
    // JS / TS
    "package.json",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "tsconfig.json",
    // Go
    "go.mod",
    "go.work",
    "Gopkg.toml",
    // JVM
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    // Ruby / PHP / Swift / Kotlin / Dart / Elixir / Haskell / C / C++
    "Gemfile",
    "composer.json",
    "Package.swift",
    "pubspec.yaml",
    "mix.exs",
    "stack.yaml",
    "cabal.project",
    "CMakeLists.txt",
    "meson.build",
];

/// Whether the ESCALATED progress guard may inject the Rust scaffold into the
/// current workdir. Rust is scaffolded only on POSITIVE evidence that Rust is
/// intended (P2 review finding): Cargo.toml present, or — when the workdir
/// carries no manifest at all — the task text itself names a `.rs` target or
/// cargo/rust vocabulary. Absence of a non-Rust manifest is NOT enough: an
/// empty directory with an explicit non-Rust request ("create hello.py",
/// "write a bash deploy script") must never receive a foreign-language stub
/// and a `cargo test` directive.
pub(super) async fn rust_scaffold_allowed(task_context: &str) -> bool {
    let workdir = crate::tools::workspace_root::current_path();
    if workdir.join("Cargo.toml").is_file() {
        return true;
    }
    if NON_RUST_WORKDIR_MANIFESTS
        .iter()
        .any(|name| workdir.join(name).is_file())
    {
        return false;
    }
    task_specifies_rust(task_context)
}

/// Does the task text positively indicate Rust — a `.rs` file target or
/// cargo / rustc / "rust" vocabulary? Boundary-checked so "trust"/"thrust"
/// never count as "rust".
fn task_specifies_rust(task_context: &str) -> bool {
    let lower = task_context.to_lowercase();
    if lower.contains(".rs") || lower.contains("cargo") || lower.contains("rustc") {
        return true;
    }
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == "rust")
}

/// Try to extract a `base64_png` field from a JSON tool result string.
pub(super) fn try_extract_base64_png(result: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(result)
        .ok()?
        .get("base64_png")?
        .as_str()
        .map(String::from)
}

/// Build a text summary of a JSON tool result by removing the large `base64_png`
/// blob and adding an `"image_attached": true` marker.
pub(super) fn build_image_result_summary(result: &str) -> String {
    if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(result) {
        if let Some(obj) = v.as_object_mut() {
            obj.remove("base64_png");
            obj.insert("image_attached".to_string(), serde_json::Value::Bool(true));
        }
        serde_json::to_string(&v).unwrap_or_else(|_| result.to_string())
    } else {
        result.to_string()
    }
}

impl Agent {
    fn note_mutation_no_tool_stall(&mut self, context: &str) -> Result<()> {
        if !(self.current_task_requires_mutation() && self.total_mutating_tool_calls() == 0) {
            return Ok(());
        }

        const MAX_MUTATION_NO_TOOL_STALLS: usize = 6;
        self.consecutive_no_action_prompts += 1;
        self.total_no_action_prompts += 1;
        if self.consecutive_no_action_prompts >= MAX_MUTATION_NO_TOOL_STALLS {
            bail!(
                "NONTERM_PROSE_NO_TOOL: mutation-required task produced {} consecutive no-tool turns with 0 mutating tools ({})",
                self.consecutive_no_action_prompts,
                context
            );
        }
        Ok(())
    }

    /// Lifetime abort for a mutation-required task that keeps producing tool-less
    /// turns with ZERO mutating tool calls — the model narrates "done" (or gets
    /// auto-recovered by the fallback) without ever editing. Both the
    /// ForceFallback path and the completion-gate-rejection path funnel through
    /// here so there is ONE owner: one counter (`mutation_gate_rejections`) and
    /// one threshold. Previously each path incremented the same counter but
    /// checked it against a different limit (8 vs 4), so the higher one was
    /// effectively dead and the abort point was hard to reason about. The counter
    /// is immune to the per-turn "fallback succeeded" reset — it clears only on a
    /// real mutating call (`note_mutating_tool_call`) — and aborts ~10× cheaper
    /// than letting the loop burn all iterations.
    fn note_mutation_zero_edit_stall(&mut self, diagnosis: &str) -> Result<()> {
        if !(self.current_task_requires_mutation() && self.total_mutating_tool_calls() == 0) {
            return Ok(());
        }
        const MAX_MUTATION_ZERO_EDIT_STALLS: usize = 4;
        const WRITE_EARLY_DIRECTIVE_AT: usize = 2;
        self.mutation_gate_rejections += 1;
        // Write-early directive: at the halfway point, before the abort, push
        // the model to commit — every zero-score probe run (27B on vero,
        // northcode's FAKE_COMPLETE_LOOP) read forever and never wrote. A
        // wrong first attempt it can fix beats perfect planning.
        if self.mutation_gate_rejections == WRITE_EARLY_DIRECTIVE_AT {
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 You have made NO edits yet on a task that requires changing files. \
                 Stop planning and make your FIRST concrete edit NOW: pick the most \
                 promising file and write the change, even if imperfect — a wrong \
                 attempt you can fix after verification beats more analysis. \
                 If you have not declared one yet, put a `FILES: <path>` line in the SAME \
                 response as your `file_edit`/`file_write` call — that combination is \
                 accepted; a bare write without it is discarded. Do NOT \
                 answer in prose without a tool call.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        }
        if self.mutation_gate_rejections >= MAX_MUTATION_ZERO_EDIT_STALLS {
            bail!(
                "FAKE_COMPLETE_LOOP: {} no-tool turns on a mutation-required task with 0 mutating \
                 tool calls ({}) — the model is not converging to an edit; aborting early instead \
                 of burning iterations",
                self.mutation_gate_rejections,
                diagnosis
            );
        }
        Ok(())
    }

    /// P2.1 FILES: checklist guard. Returns true when a file-write tool call
    /// should be blocked because no files checklist has been seen and no prior
    /// write has succeeded. `has_file_write_intent` must only count calls that
    /// write file content (see `tool_call_is_file_write_intent`) — mutating
    /// shell commands like mkdir/npm install must not trip this guard. When
    /// force-mutation recovery is pending, the guard is bypassed once and the
    /// pending flag is consumed.
    fn check_files_guard(&mut self, has_file_write_intent: bool) -> bool {
        if self.read_only_mode
            || self.is_explicit_mutation_prohibited()
            || self.current_task_is_read_only()
        {
            return false;
        }
        let blocked = has_file_write_intent
            && !self.has_written_any_file
            && !self.files_checklist_seen
            && !self.force_mutation_pending;
        if !blocked && has_file_write_intent && self.force_mutation_pending {
            self.force_mutation_pending = false;
        }
        blocked
    }

    /// True when the tool batch contains at least one write and EVERY write
    /// targets a file the agent has already read. Such an edit is not "blind"
    /// (the read established which file changes), so the FILES: checklist guard
    /// should not block it. Returns false if there are no writes, or any write
    /// targets a file that was never read (a genuinely blind edit / new file).
    fn writes_target_only_read_files(&self, tool_calls: &[CollectedToolCall]) -> bool {
        let mut saw_write = false;
        for (name, args_str, _) in tool_calls {
            if !tool_call_is_file_write_intent(name, args_str) {
                continue;
            }
            saw_write = true;
            // Every target the call writes — file_multi_edit's `edits[].path`
            // and patch_apply's diff headers included, not just a top-level
            // `path` (N1 Rule-5 sweep). No parseable target → blind. Looked
            // up by the tracker's canonical key.
            let targets = write_targets(name, args_str);
            let target_read = !targets.is_empty()
                && targets
                    .iter()
                    .all(|p| self.file_tracker.read_state_of(p).is_some());
            if !target_read {
                return false;
            }
        }
        saw_write
    }

    /// True when the batch contains at least one file-write-intent call and
    /// EVERY such call creates a NEW file — its `path` does not exist on disk.
    /// A creation cannot contradict or overwrite an existing file, which is
    /// the only thing the FILES: checklist guard protects against (blind edits
    /// of / overwrites of files the model never identified). On greenfield
    /// work there is nothing on disk to contradict, so the guard must not
    /// discard the write — doing so burned the model's (possibly minutes-long)
    /// reasoning call for zero progress. Shell writes have no reliably
    /// parseable target path, so they never qualify and stay gated.
    fn writes_target_only_new_files(&self, tool_calls: &[CollectedToolCall]) -> bool {
        let mut saw_write = false;
        for (name, args_str, _) in tool_calls {
            if !tool_call_is_file_write_intent(name, args_str) {
                continue;
            }
            saw_write = true;
            let targets = write_targets(name, args_str);
            let target_is_new = !targets.is_empty()
                && targets.iter().all(|p| {
                    // The path is model output probed BEFORE the safety
                    // check: only answer "new" for an anchored path the
                    // file-tool policy allows, so the guard's decision never
                    // reveals whether a file outside the workspace exists.
                    let anchored = self
                        .tools
                        .workspace_root()
                        .anchor_path(std::path::Path::new(p));
                    self.validate_context_path(&anchored).is_ok() && !anchored.exists()
                });
            if !target_is_new {
                return false;
            }
        }
        saw_write
    }

    /// True when the batch contains at least one file-write-intent call and
    /// EVERY such call targets an allowed workspace path AND either:
    /// (a) the active model is a sub-500M FunctionGemma reflex tool-router
    ///     (whose native tool-call grammar emits `content: ""` on tool turns and
    ///     therefore cannot emit a prose `FILES: <path>` header alongside a tool
    ///     call), or
    /// (b) every target path was explicitly named by the operator in
    ///     `self.current_task_context` (so the target is operator-authorized,
    ///     never an unintended blind overwrite).
    fn writes_target_only_task_mentioned_or_reflex_files(
        &self,
        tool_calls: &[CollectedToolCall],
    ) -> bool {
        let is_fg_reflex = super::is_functiongemma_reflex_model(&self.config.model);
        let task_ctx = self.current_task_context.trim();
        if !is_fg_reflex && task_ctx.is_empty() {
            return false;
        }
        let task_tokens: Vec<String> = task_ctx
            .split_whitespace()
            .map(|tok| {
                tok.trim_matches(|c: char| {
                    matches!(
                        c,
                        '`' | '\'' | '"' | ',' | ';' | ':' | '(' | ')' | '[' | ']'
                    )
                })
                .trim_end_matches('.')
                .replace('\\', "/")
            })
            .filter(|s| !s.is_empty())
            .collect();

        let mut saw_write = false;
        for (name, args_str, _) in tool_calls {
            if !tool_call_is_file_write_intent(name, args_str) {
                continue;
            }
            saw_write = true;
            let targets = write_targets(name, args_str);
            if targets.is_empty() {
                return false;
            }
            let all_allowed_and_authorized = targets.iter().all(|p| {
                let anchored = self
                    .tools
                    .workspace_root()
                    .anchor_path(std::path::Path::new(p));
                if self.validate_context_path(&anchored).is_err() {
                    return false;
                }
                if is_fg_reflex {
                    return true;
                }
                let norm_target = p.trim().trim_start_matches("./").replace('\\', "/");
                let basename = std::path::Path::new(&norm_target)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                !norm_target.is_empty()
                    && task_tokens.iter().any(|tok| {
                        let norm_tok = tok.trim_start_matches("./");
                        norm_tok.eq_ignore_ascii_case(&norm_target)
                            || (!basename.is_empty() && norm_tok.eq_ignore_ascii_case(basename))
                    })
            });
            if !all_allowed_and_authorized {
                return false;
            }
        }
        saw_write
    }

    /// True if `line` looks like a `FILES:` checklist header.
    ///
    /// Tolerant of leading markdown decoration and case, because capable hosted
    /// models (e.g. GLM-4.x/5.x) format the header as `**FILES:**`, `- Files:`,
    /// or `#### FILES:` rather than a bare `FILES:`. Without this tolerance the
    /// P2.1 edit guard never sees the checklist, blocks every edit, and the model
    /// loops emitting the (unrecognized) header as prose — surfacing as
    /// `NONTERM_PROSE_NO_TOOL`.
    fn is_files_checklist_line(line: &str) -> bool {
        let cleaned = line.trim_start().trim_start_matches(|c: char| {
            matches!(c, '*' | '#' | '`' | '-' | '>' | '_' | '•' | ' ' | '\t')
        });
        cleaned.to_ascii_lowercase().starts_with("files:")
    }

    /// Execute a step with tool call logging for checkpoints
    /// If `use_last_message` is true, process tool calls from the last assistant message
    /// instead of making a new API call (used after planning phase)
    pub(super) async fn execute_step_with_logging(
        &mut self,
        _task_description: &str,
    ) -> Result<bool> {
        // Done-check before the model turn (only when switched on, see
        // `done_check`): a requested (finish-stall / wrap-up) or near-cap
        // check whose verified DONE answer clears the completion gate
        // completes the step with that answer — the loop's normal completion
        // path finalizes it (and enforces the hard budgets after the step).
        let done_resolution = Box::pin(self.done_check_before_turn()).await;
        if self.is_cancelled() {
            return Err(AgentError::for_current_shutdown().into());
        }
        if done_resolution == Some(super::done_check::DoneResolution::Complete) {
            return Ok(true);
        }
        self.execute_step_internal(false).await
    }

    /// Execute tool calls from the last assistant message (after planning)
    pub(super) async fn execute_pending_tool_calls(
        &mut self,
        _task_description: &str,
    ) -> Result<bool> {
        self.execute_step_internal(true).await
    }

    /// Write a per-turn debug artifact for the current step.
    ///
    /// Called from within `execute_step_internal` once we know what the
    /// agent decided to do with the model's response.  Honours
    /// `agent.disable_turn_artifacts`; failures are logged, never returned.
    pub(super) async fn write_turn_artifact(
        &mut self,
        step: usize,
        chat_metadata: Option<&crate::api::types::ChatMetadata>,
        parsed_tool_calls: &[crate::api::types::ToolCall],
        decision: super::turn_artifacts::AgentDecision,
        response_text: &str,
        reasoning_content: Option<&str>,
    ) {
        // Surface a live progress event for turn decisions that would otherwise
        // be invisible (a refused / no-op / nudged / aborted turn currently
        // renders as step_started -> step_completed with nothing between). This
        // runs BEFORE the artifact-disabled guard so live visibility does not
        // depend on turn artifacts being enabled. Tool-executing and completed
        // turns are already visible via tool events / task_completed, so they
        // are intentionally not re-emitted here.
        {
            use super::turn_artifacts::AgentDecision as AD;
            let live: Option<(&str, String)> = match &decision {
                AD::NoToolCall => Some(("no_tool_call", String::new())),
                AD::NudgeInjected { reason } => {
                    Some(("nudge_injected", reason.chars().take(120).collect()))
                }
                AD::Aborted { reason } => Some(("aborted", reason.chars().take(120).collect())),
                AD::Refused { reason } => Some(("refused", reason.chars().take(120).collect())),
                AD::RejectedTools { rejected_tools } => Some((
                    "rejected_tools",
                    rejected_tools
                        .iter()
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                        .chars()
                        .take(120)
                        .collect(),
                )),
                AD::StoppedBeforeDispatch { reason, .. } => Some((
                    "stopped_before_dispatch",
                    reason.chars().take(120).collect(),
                )),
                AD::ExecutedTools { .. } | AD::Dispatched { .. } | AD::FinalAnswer { .. } => None,
            };
            if let Some((decision_name, detail)) = live {
                self.emit_progress(super::progress::ProgressEvent::TurnDecision {
                    decision: decision_name.to_string(),
                    detail,
                });
            }
        }

        // Always capture per-turn execution attribution (`P0.A #1`) whenever fresh
        // `ChatMetadata` arrived, even when `.selfware/turns/` file dumps are disabled.
        let computed_attribution = chat_metadata.map(|meta| {
            let requested = self.requested_model().to_string();
            let rt = meta.runtime_attribution.as_ref();
            let actual = rt
                .and_then(|r| r.runtime_model_id.clone())
                .unwrap_or_else(|| self.config.model.clone());
            let latest_change = self.backend_changes().into_iter().last();
            let (fallback_reason, fallback_initiator) = match latest_change {
                Some(ev) => (
                    Some(ev.reason.clone()),
                    ev.initiating_component.or_else(|| {
                        Some(
                            crate::boot::offline_fallback::classify_fallback_initiating_component(
                                &ev.reason,
                            ),
                        )
                    }),
                ),
                None => (None, None),
            };
            let attr = super::turn_artifacts::TurnExecutionAttribution {
                step,
                requested_model: requested.clone(),
                actual_model: actual.clone(),
                gguf_sha256: rt.and_then(|r| r.gguf_sha256.clone()),
                compute_backend: rt.and_then(|r| r.compute_backend.clone()),
                cuda_device_ordinal: rt.and_then(|r| r.cuda_device_ordinal),
                cuda_device_name: rt.and_then(|r| r.cuda_device_name.clone()),
                chat_template_version: rt.and_then(|r| r.chat_template_version.clone()),
                tool_schema_version: rt.and_then(|r| r.tool_schema_version.clone()),
                tool_schema_sha256: rt.and_then(|r| r.tool_schema_sha256.clone()),
                fallback_reason,
                fallback_initiator,
            };
            let already_counted_step = self.turn_attributions.iter().any(|a| a.step == step);
            if let Some(existing) = self.turn_attributions.iter_mut().find(|a| a.step == step) {
                *existing = attr.clone();
            } else {
                self.turn_attributions.push(attr.clone());
            }
            if !already_counted_step
                && self.backend_changes().is_empty()
                && !self.offline_fallback.is_active()
                && crate::boot::wizard::served_model_matches_requested_family(
                    &requested,
                    Some(&actual),
                )
            {
                self.requested_model_turns_completed =
                    self.requested_model_turns_completed.saturating_add(1);
            }
            attr
        });

        // Only an artifact written by THIS call may be refined by a later
        // replayed step; a skipped write must not leave an older turn there.
        self.last_turn_artifact = None;
        if self.config.agent.disable_turn_artifacts {
            return;
        }
        // Skip when there's no fresh API call for this step — replays of
        // prior assistant messages (use_last_message=true) don't have a
        // request body to capture, and cache hits leave request_body empty.
        let Some(meta) = chat_metadata else {
            return;
        };
        let body_is_empty = meta.request_body.is_null()
            || meta
                .request_body
                .as_object()
                .map(|o| o.is_empty())
                .unwrap_or(true);
        if body_is_empty {
            return;
        }
        let mut request_body = meta.request_body.clone();
        super::turn_artifacts::sanitize_request_body(&mut request_body);

        // Reconstruct a minimal response_body from what we have. Streaming
        // never gives us back the original JSON — we build a faithful shape
        // that includes the assembled assistant message + reasoning_content
        // + parsed tool calls + reported wire usage. Never fabricate a
        // positive `total_tokens` from `prompt_tokens + completion_tokens`
        // when the provider omitted `total_tokens` or reported 0 (`AGENTS.md` Rules 3 & 4).
        let total_tokens = meta.total_tokens.filter(|&t| t > 0);
        let response_body = serde_json::json!({
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": response_text,
                    "reasoning_content": reasoning_content,
                    "tool_calls": parsed_tool_calls,
                },
                "finish_reason": meta.finish_reason,
            }],
            "usage": {
                "prompt_tokens": meta.prompt_tokens,
                "completion_tokens": meta.completion_tokens,
                "total_tokens": total_tokens,
            },
        });

        let workdir = crate::tools::workspace_root::current_path();
        // Append-only history: the first write of a reserved step takes the
        // next slot no earlier process wrote; refinements of the same turn
        // reuse that slot. Numbering continues after a moved slot.
        let slot = match self.turn_artifact_slots.get(&step) {
            Some(slot) => *slot,
            None => {
                let slot = super::turn_artifacts::next_free_step(&workdir, step);
                if slot != step {
                    debug!(
                        "turn artifact {} already exists on disk; writing this turn as {}",
                        step, slot
                    );
                }
                self.turn_artifact_slots.insert(step, slot);
                self.turn_artifact_seq = self.turn_artifact_seq.max(slot);
                slot
            }
        };
        self.last_turn_artifact = Some((step, meta.clone()));
        let evidence = Some(self.evidence_snapshot());
        let artifact = super::turn_artifacts::TurnArtifact {
            step: slot,
            timestamp: chrono::Utc::now(),
            request_body,
            response_body,
            finish_reason: meta.finish_reason.clone(),
            completion_tokens: meta.completion_tokens,
            prompt_tokens: meta.prompt_tokens,
            reasoning_content: reasoning_content.map(|s| s.to_string()),
            parsed_tool_calls: parsed_tool_calls.to_vec(),
            agent_decision: decision,
            elapsed_ms: meta.elapsed_ms,
            time_to_headers_ms: meta.time_to_headers_ms,
            evidence,
            logprobs: meta.logprobs.clone(),
            execution_attribution: computed_attribution,
        };
        super::turn_artifacts::write_artifact(&workdir, &artifact).await;
    }

    /// Re-record the decision of the turn described by `ctx`.
    async fn refine_turn_artifact(
        &mut self,
        ctx: &TurnArtifactCtx,
        decision: super::turn_artifacts::AgentDecision,
    ) {
        self.write_turn_artifact_boxed(
            ctx.step,
            ctx.meta.as_ref(),
            &ctx.parsed,
            decision,
            &ctx.content,
            ctx.reasoning.as_deref(),
        )
        .await;
    }

    #[inline(never)]
    fn write_turn_artifact_boxed<'a>(
        &'a mut self,
        step: usize,
        chat_metadata: Option<&'a crate::api::types::ChatMetadata>,
        parsed_tool_calls: &'a [crate::api::types::ToolCall],
        decision: super::turn_artifacts::AgentDecision,
        response_text: &'a str,
        reasoning_content: Option<&'a str>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(self.write_turn_artifact(
            step,
            chat_metadata,
            parsed_tool_calls,
            decision,
            response_text,
            reasoning_content,
        ))
    }

    /// Record that the turn's parsed calls never reached dispatch.
    async fn record_stopped_before_dispatch(&mut self, ctx: &TurnArtifactCtx, reason: &str) {
        let decision = super::turn_artifacts::AgentDecision::StoppedBeforeDispatch {
            reason: reason.to_string(),
            tools: ctx.tool_names.clone(),
        };
        self.refine_turn_artifact(ctx, decision).await;
    }

    /// Record that the turn ended with an accepted final answer.
    async fn record_final_answer(&mut self, ctx: &TurnArtifactCtx, text: &str) {
        let decision = super::turn_artifacts::AgentDecision::FinalAnswer {
            text: text.to_string(),
        };
        self.refine_turn_artifact(ctx, decision).await;
    }

    /// Dispatch the model's batch while journaling what the dispatcher did
    /// with each call, then record the turn's real decision: executed calls
    /// with their outcomes, calls refused before execution with the reason,
    /// or a stop before dispatch (budget cap, progress guard, cancellation).
    ///
    /// `parse_rejections` are tool calls from the same response that no parser
    /// accepted: each is answered with a refusal tool-result BEFORE the batch
    /// runs, so the model is told it did not run and the artifact lists it in
    /// `rejected_tools` (the same funnel as every other pre-execution refusal).
    ///
    /// Fails with `TOOL_PROTOCOL_STALL` when this turn ran nothing because of
    /// the tool protocol and too many recent dispatched turns did the same
    /// (see `protocol_stall`).
    #[inline(never)]
    fn dispatch_model_batch_boxed<'a>(
        &'a mut self,
        ctx: &'a TurnArtifactCtx,
        tool_calls: Vec<CollectedToolCall>,
        parse_rejections: &'a [crate::tool_parser::ParseRejection],
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(self.dispatch_model_batch(ctx, tool_calls, parse_rejections))
    }

    async fn dispatch_model_batch(
        &mut self,
        ctx: &TurnArtifactCtx,
        tool_calls: Vec<CollectedToolCall>,
        parse_rejections: &[crate::tool_parser::ParseRejection],
    ) -> Result<()> {
        self.dispatch_journal = Some(Vec::new());
        for rejection in parse_rejections {
            let name = rejection
                .tool_name
                .clone()
                .unwrap_or_else(|| "unparsed_tool_call".to_string());
            let call_id = format!("call_{}", uuid::Uuid::new_v4());
            self.push_tool_result_message(false, &call_id, &name, "{}", false, &rejection.reason)
                .await;
        }
        // Finish-stall watch over the model's own calls (parse rejections
        // above are protocol failures, not reads).
        let green = self.finish_stall_tree_green();
        self.finish_stall
            .begin_turn(ctx.step, green, self.mutation_sequence);
        let batch_result = if tool_calls.is_empty() {
            Ok(())
        } else {
            self.execute_tool_batch(tool_calls).await
        };
        self.finish_stall_end_turn();
        let journal = self.dispatch_journal.take().unwrap_or_default();
        let unanswered_reason = match &batch_result {
            Err(e) => format!("not dispatched: {}", e),
            Ok(()) if self.is_cancelled() => "not dispatched: cancelled".to_string(),
            Ok(()) => "not dispatched".to_string(),
        };
        self.insert_missing_latest_assistant_tool_results(&unanswered_reason);
        let decision =
            super::turn_artifacts::classify_dispatch(&ctx.tool_names, &journal, &unanswered_reason);
        // Every dispatched turn, text or native, passes here: this is the one
        // place that sees whether the turn ran anything or failed at the tool
        // protocol (unparseable, malformed native, unknown tool).
        let stall_threshold = if super::is_functiongemma_reflex_model(&self.config.model) {
            super::protocol_stall::FUNCTIONGEMMA_REFLEX_PROTOCOL_STALL_THRESHOLD
        } else {
            super::protocol_stall::PROTOCOL_STALL_THRESHOLD
        };
        let stall = self.protocol_stall.record_with_threshold(
            super::protocol_stall::protocol_failure_reasons(&decision, parse_rejections),
            stall_threshold,
        );
        self.refine_turn_artifact(ctx, decision).await;
        match stall {
            Some(message) if batch_result.is_ok() => {
                tracing::warn!("{}", message);
                Err(anyhow::anyhow!(message))
            }
            _ => batch_result,
        }
    }

    /// Insert synthetic error tool-result messages for any unanswered native
    /// `tool_calls` on the latest `assistant` turn, splicing them immediately
    /// after that assistant's contiguous `role == "tool"` run so they always
    /// precede any trailing `user` message (e.g. a stale-citations notice).
    pub(super) fn insert_missing_latest_assistant_tool_results(&mut self, reason: &str) {
        let Some(last_assistant_idx) = self.messages.iter().rposition(|m| m.role == "assistant")
        else {
            return;
        };
        let Some(calls) = self.messages[last_assistant_idx].tool_calls.clone() else {
            return;
        };
        if calls.is_empty() {
            return;
        }
        let mut insert_pos = last_assistant_idx + 1;
        while insert_pos < self.messages.len() && self.messages[insert_pos].role == "tool" {
            insert_pos += 1;
        }
        let mut answered: std::collections::HashSet<String> = self.messages
            [last_assistant_idx + 1..insert_pos]
            .iter()
            .filter_map(|m| m.tool_call_id.clone())
            .collect();
        let mut synthetic = Vec::new();
        for call in calls {
            if answered.insert(call.id.clone()) {
                let payload = serde_json::json!({
                    "error": format!(
                        "Tool '{}' was interrupted before completion ({}); re-run if needed.",
                        call.function.name, reason
                    )
                })
                .to_string();
                synthetic.push(crate::api::types::Message::tool(payload, &call.id));
            }
        }
        if !synthetic.is_empty() {
            self.messages.splice(insert_pos..insert_pos, synthetic);
        }
    }

    /// Internal execution logic
    /// If `use_last_message` is true, process tool calls from the last assistant message
    ///
    /// Wraps [`Self::execute_step_internal_inner`] so a `StepCompleted` progress
    /// event always fires after the step body returns — even on early returns
    /// from guards or error paths.  The inner function's many `return Ok(...)`
    /// branches still work; we just emit one trailing event when it unwinds.
    pub(crate) async fn execute_step_internal(&mut self, use_last_message: bool) -> Result<bool> {
        let step_at_entry = self.loop_control.current_step().saturating_add(1);
        let result = self
            .execute_step_internal_inner_boxed(use_last_message)
            .await;
        self.emit_progress(super::progress::ProgressEvent::StepCompleted {
            step: step_at_entry,
            mutating_tools_so_far: self.mutating_tool_call_count(),
        });
        result
    }

    #[inline(never)]
    fn execute_step_internal_inner_boxed(
        &mut self,
        use_last_message: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + '_>> {
        Box::pin(self.execute_step_internal_inner(use_last_message))
    }

    /// Update `consecutive_read_only_steps` and `seen_read_targets` based on
    /// the tool calls in the current step.
    ///
    /// When the step contains a write/edit/delete tool, both the counter and
    /// the seen-set are cleared (the agent made progress).
    ///
    /// When the step is read-only, the **investigation-progress reset** (bug
    /// #13) kicks in: if any read-only tool targets a *novel* file path / grep
    /// query (not yet in `seen_read_targets`), the counter is **decremented**
    /// because the agent is exploring new ground.  Only when every read target
    /// is redundant (already seen this streak) does the counter increment,
    /// ensuring true infinite re-read loops still climb to the threshold.
    pub(super) fn update_read_only_step_tracking(
        &mut self,
        tool_calls: &[super::execution::CollectedToolCall],
        has_write_tool: bool,
    ) {
        if has_write_tool {
            self.consecutive_read_only_steps = 0;
            self.seen_read_targets.clear();
            return;
        }

        let has_novel_target = tool_calls.iter().any(|(name, args_str, _)| {
            if !super::tool_dispatch::tool_call_is_observational(name, args_str) {
                return false;
            }
            match super::tool_dispatch::read_tool_target(name, args_str) {
                Some(target) => !self.seen_read_targets.contains(&target),
                None => false,
            }
        });

        for (name, args_str, _) in tool_calls {
            if super::tool_dispatch::tool_call_is_observational(name, args_str) {
                if let Some(target) = super::tool_dispatch::read_tool_target(name, args_str) {
                    self.seen_read_targets.insert(target);
                }
            }
        }

        // A re-read of a file whose earlier result was trimmed/compacted out
        // of the context restores lost content: it is not a redundant read,
        // so the step neither advances nor relieves the streak (bounded per
        // path by EVICTED_REREAD_EXEMPTION_CAP).
        let mut has_evicted_reread = false;
        if !has_novel_target {
            for (name, args_str, _) in tool_calls {
                if self.spend_evicted_reread_exemption(name, args_str, |b| &mut b.read_only_steps) {
                    has_evicted_reread = true;
                }
            }
        }

        if has_novel_target {
            self.consecutive_read_only_steps = self.consecutive_read_only_steps.saturating_sub(1);
        } else if !has_evicted_reread {
            self.consecutive_read_only_steps += 1;
        }
    }

    /// Pick the verification command to auto-run when the model keeps
    /// answering without re-verifying (the StaleVerification churn breaker).
    /// Re-run a failed check the edits have outdated; otherwise reuse the
    /// most recent verification call with its original arguments; otherwise
    /// prefer language manifests over generic directory heuristics.
    /// Returns `None` when there is no honest command to run.
    /// The tuple is `(tool_name, tool_args_json, display_command)`.
    fn stale_verification_rescue_call(&self) -> Option<(String, String, String)> {
        let display_for = |tool_name: &str, args: &str| {
            serde_json::from_str::<serde_json::Value>(args)
                .ok()
                .and_then(|args| {
                    args.get("command")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| tool_name.to_owned())
        };
        // A check that failed before the latest edit and has not run since is
        // what the gate is waiting on; re-running the most recent (different,
        // passing) check instead answers nothing and loops to the cap.
        if let Some(super::preexisting_failure::RerunSpec::Tool { name, args }) = self
            .verification_failures
            .stale_unresolved(&self.verification_task_root(), self.mutation_sequence)
            .and_then(|record| record.rerun.as_ref())
        {
            if self.tools.get(name).is_some() {
                return Some((name.clone(), args.clone(), display_for(name, args)));
            }
        }
        // A verifier the run already used is stronger evidence than a guessed
        // ecosystem default. Keep its full arguments (notably working_dir).
        if let Some(call) = self.current_checkpoint.as_ref().and_then(|checkpoint| {
            checkpoint.tool_calls.iter().rev().find(|call| {
                self.tools.get(&call.tool_name).is_some()
                    && super::tool_dispatch::tool_call_is_verification(
                        &call.tool_name,
                        &call.arguments,
                    )
            })
        }) {
            let display = display_for(&call.tool_name, &call.arguments);
            return Some((call.tool_name.clone(), call.arguments.clone(), display));
        }
        let root = super::current_project_root();
        // Lean 4 project: rescue with `lake build` (the proof check), never
        // cargo_check — a Lean repo treated as Rust fails spuriously and
        // wastes the recovery slot (gemini-3.8-flash vero probe finding).
        let is_lean = root.join("lakefile.toml").exists() || root.join("lakefile.lean").exists();
        if is_lean && self.tools.get("shell_exec").is_some() {
            return Some((
                "shell_exec".to_string(),
                serde_json::json!({"command": "lake build"}).to_string(),
                "lake build".to_string(),
            ));
        }
        let is_rust = root.join("Cargo.toml").exists()
            && super::verification_scope::cargo_applies_to_task(&self.verification_task_root());
        if is_rust && self.tools.get("cargo_check").is_some() {
            return Some((
                "cargo_check".to_string(),
                "{}".to_string(),
                "cargo_check".to_string(),
            ));
        }
        // Multi-ecosystem fallbacks (external review, TB4 production-planning
        // finding): without these, a Python/Node/Go/C++ project with no prior
        // model-run verification command deadlocks on StaleVerification —
        // the model completes in prose, the gate refuses, the run burns its
        // budget apologizing. Manifests take precedence over the generic
        // tests-directory fallback; `make test` remains a best-effort guess.
        if self.tools.get("shell_exec").is_some() {
            let ecosystem: Option<&str> = if root.join("go.mod").exists() {
                Some("go test ./...")
            } else if root.join("pyproject.toml").exists()
                || root.join("pytest.ini").exists()
                || root.join("setup.cfg").exists()
            {
                Some("python -m pytest")
            } else if root.join("package.json").exists() {
                Some("npm test")
            } else if root.join("Makefile").exists() {
                Some("make test")
            } else if root.join("tests").is_dir() {
                Some("python -m pytest")
            } else {
                None
            };
            if let Some(cmd) = ecosystem {
                return Some((
                    "shell_exec".to_string(),
                    serde_json::json!({"command": cmd}).to_string(),
                    cmd.to_string(),
                ));
            }
        }
        None
    }

    /// Edit-failure loop handling after a successful mutation: the FIRST time
    /// suppressions reach the threshold after a mutating call, recover (reset
    /// the counter, clear the failed-tool cache, force a fresh read) instead of
    /// killing the run — the old direct bail killed TB4 medical-claims at iter
    /// 37 after a SUCCESSFUL mutation with zero recovery chance (kimi-k3 +
    /// deepseek diagnoses). Only a recurrence after that recovery is fatal.
    fn handle_edit_failure_loop(&mut self) -> Result<()> {
        if !(self.current_task_requires_mutation()
            && self.mutating_tool_call_count() > 0
            && self.consecutive_suppressions >= 3)
        {
            return Ok(());
        }
        if self.edit_loop_recovery_used {
            bail!(
                "EDIT_FAILURE_LOOP_AFTER_EDIT: repeated stale edit retries after a successful mutation; stopping so the captured patch can be evaluated"
            );
        }
        info!(
            "Edit-failure loop after successful mutation — recovering once (reset + re-read directive) instead of bailing"
        );
        self.edit_loop_recovery_used = true;
        self.consecutive_suppressions = 0;
        self.clear_failed_tool_attempts();
        self.messages.push(crate::api::types::Message::user(
            "<selfware_system_directive>\n\
             Your last edit SUCCEEDED, but your subsequent tool calls were suppressed as \
             stale duplicates — you are retrying an old version of the file. STOP editing \
             from memory: RE-READ the current file state with file_read first, then make \
             only the remaining changes against what is actually on disk. If the task is \
             already complete, explain why in plain text instead of calling tools.\n\
             </selfware_system_directive>"
                .to_string(),
        ));
        Ok(())
    }

    /// Fire configured `Stop` hooks before accepting turn or task completion.
    ///
    /// Returns `None` when all `Stop` hooks allow completion. When a `Stop`
    /// hook fails or skips completion, invalidates green verification credit,
    /// optionally appends the `<selfware_system_directive>` refusal message to
    /// `self.messages`, and returns `Some(error_message)`.
    pub(super) async fn check_stop_hooks_before_completion(
        &mut self,
        push_directive: bool,
    ) -> Option<String> {
        let stop_ctx = HookContext::stop();
        match self.fire_hooks_attributed(&stop_ctx).await {
            crate::hooks::HookAction::Continue => None,
            crate::hooks::HookAction::Error { message }
            | crate::hooks::HookAction::Skip {
                reason: message, ..
            } => {
                warn!("Stop hook blocked turn completion: {}", message);
                self.last_green_verification = None;
                if self.last_successful_verification_mutation_sequence >= self.mutation_sequence {
                    self.mutation_sequence += 1;
                }
                if push_directive {
                    let refusal = format!(
                        "<selfware_system_directive>\n\
                         Turn completion blocked because a configured Stop hook failed:\n\
                         {message}\n\n\
                         Fix the reported failure, re-run verification to confirm it passes, \
                         and only then provide your final answer.\n\
                         </selfware_system_directive>"
                    );
                    self.messages
                        .push(crate::api::types::Message::user(refusal));
                }
                Some(message)
            }
        }
    }

    #[inline(never)]
    fn get_assistant_step_response_boxed(
        &mut self,
        use_last_message: bool,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<super::assistant_response::AssistantStepResponse>,
                > + Send
                + '_,
        >,
    > {
        Box::pin(self.get_assistant_step_response(use_last_message))
    }

    #[inline(never)]
    fn attribute_blocking_failures_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.attribute_blocking_failures())
    }

    #[inline(never)]
    fn check_completion_gate_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>> + Send + '_>> {
        Box::pin(self.check_completion_gate())
    }

    #[inline(never)]
    fn check_stop_hooks_before_completion_boxed(
        &mut self,
        push_directive: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>> + Send + '_>> {
        Box::pin(self.check_stop_hooks_before_completion(push_directive))
    }

    #[inline(never)]
    fn write_post_execution_evidence_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.write_post_execution_evidence())
    }

    async fn execute_step_internal_inner(&mut self, use_last_message: bool) -> Result<bool> {
        // Emit a structured progress event at the top of every loop iteration.
        // Step is 1-based; tool count is the registry's current size.
        // Counted here, next to the event, so `num_turns` always equals the
        // number of `step_started` events a stream-json consumer saw.
        self.loop_control.record_turn();
        self.emit_progress(super::progress::ProgressEvent::StepStarted {
            step: self.loop_control.current_step().saturating_add(1),
            model: self.config.model.clone(),
            tools_available: self.tools.definitions().len(),
        });

        let suppress_tools_this_turn = self.force_tool_free_answer_next_turn;
        if !use_last_message {
            self.sync_task_adaptive_reasoning_for_turn(suppress_tools_this_turn);
        }
        let response = self
            .get_assistant_step_response_boxed(use_last_message)
            .await?;
        let content = response.content;
        let reasoning_chars = response.reasoning_chars;
        // Snapshot the per-call metadata before we move out of `response` —
        // the per-turn debug capture below uses it to write the artifact.
        let chat_metadata = response.metadata.clone();

        let (tool_calls, mut parse_rejections) = if suppress_tools_this_turn {
            (Vec::new(), Vec::new())
        } else {
            self.collect_tool_calls(
                &content,
                response.reasoning_content.as_deref(),
                response.native_tool_calls.as_ref(),
            )
        };
        // Malformed native calls dropped before the history push: reported
        // like unparseable text calls, so the model learns they did not run
        // and the protocol-stall window counts them.
        parse_rejections.extend(std::mem::take(&mut self.pending_native_rejections));
        if !tool_calls.is_empty() {
            self.readonly_no_tool_streak = 0;
        } else {
            // A tool-less reply may be a completion claim the gate is about
            // to judge: first establish whether each blocking failure was
            // already there before the task (re-run once per check on the
            // pre-task tree, cached). A pre-existing failure then does not
            // block; a new one is named as new.
            self.attribute_blocking_failures_boxed().await;
        }

        // Detect a FILES: checklist in the assistant response. Small models often
        // jump straight to editing; requiring them to name the files first
        // reduces catastrophic edits on the wrong files.
        if super::recovery::strip_think_blocks(&content)
            .lines()
            .any(Self::is_files_checklist_line)
        {
            self.files_checklist_seen = true;
        }

        // Descriptive step line, printed now that the model's action for this step
        // is known (a plain "Step N Executing..." before the call is uninformative).
        // Shows the tool(s) being run with a hint of the first arg, or that the
        // turn is a final answer / narration with no tool call.
        {
            let step_no = self.loop_control.current_step().saturating_add(1);
            let desc = if let Some((name, args, _)) = tool_calls.first() {
                let hint = serde_json::from_str::<serde_json::Value>(args)
                    .ok()
                    .and_then(|v| {
                        ["path", "command", "query", "pattern", "file"]
                            .iter()
                            .find_map(|k| v.get(*k).and_then(|x| x.as_str()).map(String::from))
                    })
                    .map(|s| {
                        let flat = crate::output::live::escape_controls_single_line(&s);
                        flat.chars().take(56).collect::<String>()
                    });
                let extra = if tool_calls.len() > 1 {
                    format!(" (+{} more)", tool_calls.len() - 1)
                } else {
                    String::new()
                };
                match hint {
                    Some(h) => format!("→ {} {}{}", name, h, extra),
                    None => format!("→ {}{}", name, extra),
                }
            } else if super::recovery::strip_think_blocks(&content).trim().len() >= 40 {
                "→ final answer".to_string()
            } else {
                "→ thinking (no tool call)".to_string()
            };
            output::step_start(step_no, &desc);
        }

        // Convert XML-extracted CollectedToolCall back to the structured
        // ToolCall shape that goes into the artifact.  Use a deterministic
        // synthetic id when the XML branch produced none.
        let parsed_tool_calls_for_artifact: Vec<crate::api::types::ToolCall> =
            response.native_tool_calls.clone().unwrap_or_else(|| {
                tool_calls
                    .iter()
                    .enumerate()
                    .map(|(i, (name, args, id))| crate::api::types::ToolCall {
                        id: id.clone().unwrap_or_else(|| format!("xml_{}", i)),
                        call_type: "function".to_string(),
                        function: crate::api::types::ToolFunction {
                            name: name.clone(),
                            arguments: args.clone(),
                        },
                    })
                    .collect()
            });
        // Tool names in dispatch order — recorded for the AgentDecision.
        let tool_names_for_artifact: Vec<String> =
            tool_calls.iter().map(|(n, _, _)| n.clone()).collect();
        // Reserve the next sequence number now so the file naming matches
        // the order calls happened, even when nested helpers also write.
        // A replayed step (no fresh API call) refines the artifact of the
        // turn that produced these calls — the planning turn — instead of
        // reserving a slot it can never write.
        let replayed = if use_last_message && chat_metadata.is_none() {
            self.last_turn_artifact.clone()
        } else {
            None
        };
        let (artifact_step, artifact_meta) = match replayed {
            Some((step, meta)) => (step, Some(meta)),
            None => {
                self.turn_artifact_seq += 1;
                (self.turn_artifact_seq, chat_metadata.clone())
            }
        };
        let artifact_ctx = TurnArtifactCtx {
            step: artifact_step,
            meta: artifact_meta,
            parsed: parsed_tool_calls_for_artifact.clone(),
            content: content.clone(),
            reasoning: response.reasoning_content.clone(),
            tool_names: tool_names_for_artifact.clone(),
        };

        debug!("Total tool calls to execute: {}", tool_calls.len());

        // Per-turn debug capture: write `<workdir>/.selfware/turns/turn_NNNN.json`
        // immediately after parsing, so it survives a panic or an unexpected
        // short-circuit. Tool calls are recorded as `pending_dispatch` (nothing
        // has run yet); the branches below refine the decision to what
        // actually happened — executed / rejected / stopped before dispatch /
        // final answer / refused.
        let initial_decision = if parsed_tool_calls_for_artifact.is_empty() && tool_calls.is_empty()
        {
            super::turn_artifacts::AgentDecision::NoToolCall
        } else {
            super::turn_artifacts::AgentDecision::ExecutedTools {
                tools: tool_names_for_artifact.clone(),
            }
        };
        self.refine_turn_artifact(&artifact_ctx, initial_decision)
            .await;

        // An empty response is a provider hiccup / dropped stream, not a valid
        // completion — never accept it as the final answer (that would paint a
        // ✅ banner with no content). Classified HERE, before the task-specific
        // guards below (the intent-without-action handler, the completion
        // gate): an empty answer on a mutation task must take the same bounded
        // non-streaming recovery, not fall into the no-tool / NONTERM path that
        // would retry the same streamed request forever.
        //
        // Any response that delivered content OR tool calls ends the streak, so
        // `empty → tool call → empty` is two separate incidents, not two
        // consecutive empties that trip the breaker.
        let clean_final = super::recovery::strip_think_blocks(&content)
            .trim()
            .to_string();
        // Forced tool-free finalization turn on a read-only task: when a 270M
        // fallback tool-router still emits empty output, a refusal/disclaimer
        // ("I cannot assist..."), or a raw tool-call echo after `tools = None`,
        // extract the literal grounded answer from verified `file_read` payloads
        // if unambiguously requested (never fabricating anything not literally read).
        if suppress_tools_this_turn && self.is_read_only_task_exempt() {
            let active_task = self.active_readonly_task_text();
            if self.is_reflex_or_offline_fallback_active() {
                let grounded_target =
                    self.try_extract_grounded_readonly_fallback_answer(&active_task);
                let unusable =
                    super::task_runner::is_readonly_fallback_refusal_or_tool_echo(&clean_final)
                        || grounded_target
                            .as_ref()
                            .is_some_and(|expected| &clean_final != expected);
                if unusable {
                    if let Some(grounded) = grounded_target {
                        self.attribute_blocking_failures_boxed().await;
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        self.last_assistant_response = grounded.clone();
                        let gate = self.check_completion_gate_boxed().await;
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        if gate.is_none() {
                            if let Some(message) =
                                self.check_stop_hooks_before_completion_boxed(true).await
                            {
                                if self.is_cancelled() {
                                    return Err(AgentError::for_current_shutdown().into());
                                }
                                self.refine_turn_artifact(
                                    &artifact_ctx,
                                    super::turn_artifacts::AgentDecision::Refused {
                                        reason: format!("Stop hook failed: {message}"),
                                    },
                                )
                                .await;
                                return Ok(false);
                            }
                            if self.is_cancelled() {
                                return Err(AgentError::for_current_shutdown().into());
                            }
                            info!("Finalizing read-only tool-free turn via deterministic grounded file_read extraction");
                            self.sync_normalized_last_assistant_message(&grounded);
                            output::final_answer(&grounded);
                            self.record_final_answer(&artifact_ctx, &grounded).await;
                            self.last_assistant_response = grounded;
                            return Ok(true);
                        }
                    }
                }
            } else if !self.is_exact_output_readonly_task(&active_task)
                && !clean_final.is_empty()
                && super::task_runner::is_readonly_fallback_refusal_or_tool_echo(&clean_final)
            {
                // Open-ended read-only task where tools were deliberately suppressed:
                // do not fall into `detect_and_correct_malformed_tools` (which asks for
                // formatted tool calls); keep tools disabled and ask for plain text.
                self.force_tool_free_answer_next_turn = true;
                self.messages.push(crate::api::types::Message::user(
                    "<selfware_system_directive>\n\
                     Tools are disabled for this finalization turn because the required files \
                     are already in context. Do NOT emit tool calls or capability disclaimers — \
                     answer the user's request directly in plain text from the read results above.\n\
                     </selfware_system_directive>"
                        .to_string(),
                ));
                return Ok(false);
            }
        }

        // A reply cut off by the output-token limit (finish_reason == "length")
        // is not a finished answer. The early acceptance paths below (exact
        // read-only contract, gate, read-only, read-only force-finalize, repeated
        // response) must check this before accepting a cut-off answer.
        let truncated_by_length = chat_metadata
            .as_ref()
            .and_then(|m| m.finish_reason.as_deref())
            == Some("length");

        // Strict exact-answer read-only contract enforcement (`AGENTS.md` Rule 3):
        // once all required `file_read` evidence is collected on an exact-output
        // read-only task, validate the raw response directly without silent
        // fence/JSON/prose laundering. On the first violation, inject one concise
        // tool-free format-rejection retry; if the retry still violates the
        // contract, fail closed immediately with a typed `AgentError`.
        if tool_calls.is_empty()
            && !self.is_reflex_or_offline_fallback_active()
            && self.exact_output_readonly_contract_ready()
            && (!clean_final.is_empty()
                || !parse_rejections.is_empty()
                || self.done_check.exact_output_retry_issued())
        {
            let verdict = if !parse_rejections.is_empty() {
                super::task_runner::ExactOutputValidation::Violation {
                    reason: "response contained malformed tool-call markup".to_string(),
                }
            } else {
                self.validate_exact_output_readonly_response(&content)
            };
            match verdict {
                super::task_runner::ExactOutputValidation::Valid(exact_answer)
                    if !truncated_by_length =>
                {
                    self.done_check.clear_exact_output_violation();
                    let prev_resp = self.last_assistant_response.clone();
                    self.last_assistant_response = exact_answer.clone();
                    let gate = self.check_completion_gate_boxed().await;
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    if let Some(gate_msg) = gate {
                        self.last_assistant_response = prev_resp;
                        info!("Completion gate rejected exact-output candidate: {gate_msg}");
                        output::gate_blocked(&gate_msg);
                        self.refine_turn_artifact(
                            &artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: gate_msg.clone(),
                            },
                        )
                        .await;
                        self.messages
                            .push(crate::api::types::Message::user(gate_msg));
                        return Ok(false);
                    }
                    if let Some(message) = self.check_stop_hooks_before_completion_boxed(true).await
                    {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        self.refine_turn_artifact(
                            &artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {message}"),
                            },
                        )
                        .await;
                        return Ok(false);
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!("Exact-output read-only contract satisfied — accepting exact grounded answer");
                    self.sync_normalized_last_assistant_message(&exact_answer);
                    output::final_answer(&exact_answer);
                    self.record_final_answer(&artifact_ctx, &exact_answer).await;
                    self.last_assistant_response = exact_answer;
                    return Ok(true);
                }
                super::task_runner::ExactOutputValidation::Violation { reason } => {
                    if !self.done_check.exact_output_retry_issued() {
                        info!(
                            "Exact-output contract violated after read ({reason}) — injecting one tool-free format-rejection retry"
                        );
                        self.done_check
                            .mark_exact_output_retry_issued(reason.clone());
                        self.force_tool_free_answer_next_turn = true;
                        self.last_assistant_response = clean_final;
                        let feedback = Self::EXACT_OUTPUT_CONTRACT_VIOLATION_FEEDBACK;
                        output::gate_blocked(feedback);
                        self.refine_turn_artifact(
                            &artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("exact_output_format violation: {reason}"),
                            },
                        )
                        .await;
                        self.messages
                            .push(crate::api::types::Message::user(feedback.to_string()));
                        return Ok(false);
                    }
                    warn!(
                        "Exact-output contract violated again on tool-free retry ({reason}) — failing closed"
                    );
                    self.done_check
                        .record_exact_output_violation(reason.clone());
                    self.last_assistant_response = clean_final;
                    self.refine_turn_artifact(
                        &artifact_ctx,
                        super::turn_artifacts::AgentDecision::Refused {
                            reason: format!("exact_output_format retry failed: {reason}"),
                        },
                    )
                    .await;
                    return Err(AgentError::TaskFailed {
                        message: format!(
                            "EXACT_OUTPUT_CONTRACT_VIOLATION: model failed to produce exact requested output after tool-free format retry ({reason})"
                        ),
                    }
                    .into());
                }
                super::task_runner::ExactOutputValidation::Valid(_)
                | super::task_runner::ExactOutputValidation::NotApplicable => {}
            }
        }
        // A response whose only call was rejected (e.g. a malformed native
        // call with empty content) delivered a call: not an empty response.
        if clean_final.is_empty() && tool_calls.is_empty() && parse_rejections.is_empty() {
            self.consecutive_empty_responses += 1;
            // Bounded recovery. The provider closed a stream that generated
            // tokens but delivered none (observed on llm.selfware.design: 74
            // generated, zero deltas, finish_reason present — which is why
            // `is_unexplained_empty_stream` deliberately stands down here).
            // Retry once through the non-streaming path, then stop with a
            // reason: nudging an endpoint that keeps answering empty burns
            // the turn budget one empty turn at a time and never says why.
            // Reasoning-only and truly-empty responses are different faults;
            // the message and nudge name which one this was (Rule 3).
            let reasoning_chars = response
                .reasoning_content
                .as_deref()
                .map(|r| r.trim().len())
                .unwrap_or(0)
                + content.trim().len();
            if self.consecutive_empty_responses >= super::recovery::MAX_CONSECUTIVE_EMPTY_RESPONSES
            {
                bail!(
                    "{}",
                    super::recovery::empty_response_loop_message(
                        self.consecutive_empty_responses,
                        reasoning_chars,
                    )
                );
            }
            if self.config.agent.streaming && !self.force_non_streaming && reasoning_chars == 0 {
                self.force_non_streaming = true;
                info!(
                    "Empty response — retrying the next turn with streaming disabled \
                     (the streamed request produced nothing)"
                );
            }
            info!("Rejected empty response as final answer — nudging for an actual answer");
            self.messages.push(crate::api::types::Message::user(
                super::recovery::empty_response_nudge(reasoning_chars).to_string(),
            ));
            return Ok(false);
        }
        // Any response that delivered content or a tool call ends the empty
        // streak — progress happened even if the next turn is empty again.
        self.consecutive_empty_responses = 0;
        self.force_non_streaming = false;

        // Every tool call in the response was malformed (no parser accepted
        // it): the turn is neither a final answer nor a no-action turn. Answer
        // each rejected call with a refusal so the model learns it did not run
        // and re-issues it, instead of believing it executed.
        if tool_calls.is_empty() && !parse_rejections.is_empty() {
            info!(
                "{} tool call(s) could not be parsed — reporting them as rejected",
                parse_rejections.len()
            );
            self.dispatch_model_batch_boxed(&artifact_ctx, Vec::new(), &parse_rejections)
                .await?;
            self.cognitive_state.episodic_memory.what_failed(
                "tool_format",
                "Malformed tool call detected — reported as rejected tool call(s)",
            );
            self.note_mutation_no_tool_stall("malformed tool XML")?;
            return Ok(false);
        }

        // Detect malformed tool calls and inject correction before treating as completion
        if self.detect_and_correct_malformed_tools(&content, &tool_calls) {
            self.note_mutation_no_tool_stall("malformed tool XML")?;
            // The turn attempted a tool call and ran nothing: a protocol
            // failure like a parse rejection. Without this the detector
            // branch escaped every read-only bound (review C5, 0.9.1).
            let stall_threshold = if super::is_functiongemma_reflex_model(&self.config.model) {
                super::protocol_stall::FUNCTIONGEMMA_REFLEX_PROTOCOL_STALL_THRESHOLD
            } else {
                super::protocol_stall::PROTOCOL_STALL_THRESHOLD
            };
            if let Some(message) = self.protocol_stall.record_with_threshold(
                Some(vec![
                    "malformed tool-call markup that no parser accepted".to_string()
                ]),
                stall_threshold,
            ) {
                tracing::warn!("{}", message);
                return Err(anyhow::anyhow!(message));
            }
            return Ok(false);
        }

        if tool_calls.is_empty() {
            return self
                .handle_toolless_step_turn_boxed(
                    &artifact_ctx,
                    content,
                    use_last_message,
                    reasoning_chars,
                    truncated_by_length,
                )
                .await;
        }

        self.handle_nonempty_tool_calls_turn_boxed(
            &artifact_ctx,
            &content,
            tool_calls,
            &parse_rejections,
            use_last_message,
            reasoning_chars,
        )
        .await
    }

    #[inline(never)]
    fn handle_action_prompt_fallback_boxed<'a>(
        &'a mut self,
        content: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(self.handle_action_prompt_fallback(content))
    }

    async fn handle_action_prompt_fallback(&mut self, content: &str) -> Result<bool> {
        let (tool_name, tool_args) = self.pick_smart_fallback(content);

        // Lifetime stall accounting for mutation tasks. The fallback below
        // "succeeds" and resets the consecutive counter every turn, so a model
        // that keeps emitting tool-less final answers on a mutation task loops
        // to MAX_ITERATIONS (observed at $4–$22/run). This counter is immune
        // to that reset — it clears only on a real mutating call — and aborts
        // early with the same FAKE_COMPLETE diagnosis, ~10× cheaper.
        self.note_mutation_zero_edit_stall("no-tool turns auto-recovered by fallback")?;

        // If the only fallback is directory_tree (nothing new to load),
        // the model is stuck and should just answer with what it has.
        if tool_name == super::FALLBACK_TOOL_NAME {
            if self.current_task_requires_mutation() && self.total_mutating_tool_calls() == 0 {
                bail!(
                    "NONTERM_PROSE_NO_TOOL: mutation-required task produced repeated prose-only turns with 0 mutating tools"
                );
            }
            info!("No useful fallback available — prompting model to finalize");
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 You have been unable to call tools. You already have the codebase \
                 overview and any files you previously read in context.\n\
                 Provide your answer now based on what you already know. \
                 Do not describe what you would do — just give the answer.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
            return Ok(false);
        }

        info!("Smart fallback: {} {}", tool_name, tool_args);
        output::smart_fallback_action(&tool_name, &tool_args);
        let fallback: Vec<CollectedToolCall> = vec![(tool_name.clone(), tool_args, None)];
        self.execute_tool_batch(fallback).await?;

        // Successful fallback = progress. Reset consecutive counter
        // so it doesn't accumulate toward abort. The total counter
        // still tracks lifetime attempts for the hard ceiling.
        self.consecutive_no_action_prompts = 0;

        // If a FILES:-guard edit re-issue is pending, the accepted next
        // action is the write itself — never leave the model with only
        // the (read-only) fallback as guidance.
        let reissue_hint = if self.files_guard_reissue_pending() {
            "\nYour edit re-issue is still pending: call `file_edit`/`file_write` now \
             — the write IS the next accepted action."
        } else {
            ""
        };
        self.messages.push(crate::api::types::Message::user(format!(
            "<selfware_system_directive>\n\
             A `{}` was executed automatically because you did not call any tool.\n\
             Use the result above to choose your next action. Call a tool now.{}\n\
             </selfware_system_directive>",
            tool_name, reissue_hint
        )));
        Ok(false)
    }

    #[inline(never)]
    fn try_early_toolless_completion_boxed<'a>(
        &'a mut self,
        artifact_ctx: &'a TurnArtifactCtx,
        content: &'a str,
        truncated_by_length: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<bool>>> + Send + 'a>>
    {
        Box::pin(self.try_early_toolless_completion(artifact_ctx, content, truncated_by_length))
    }

    async fn try_early_toolless_completion(
        &mut self,
        artifact_ctx: &TurnArtifactCtx,
        content: &str,
        truncated_by_length: bool,
    ) -> Result<Option<bool>> {
        // A would-be final answer to a question about THIS workspace, when no
        // file content was read at all (a directory listing is not a read):
        // ask once to read and cite before answering — the execution-path
        // twin of the planning fast path's grounding check. One nudge per
        // task; after it the answer is judged normally. Stands aside once
        // the read-only no-tool streak is at its finalize threshold or a
        // required tool is missing: those bounded paths decide from there.
        if !truncated_by_length
            && self.readonly_no_tool_streak < 6
            && self.missing_required_task_tools().is_empty()
            && self.content_read_count() == 0
            && self.task_is_workspace_question()
        {
            let clean = super::recovery::strip_think_blocks(content);
            if clean.trim().len() >= 40
                && !super::verification::is_incomplete_action_response(content)
                && !super::verification::is_confused_response(content)
                && self.push_ungrounded_answer_nudge_once()
            {
                info!(
                    "Workspace question answered with nothing read — asking to read first (once)"
                );
                self.last_assistant_response = clean.trim().to_string();
                return Ok(Some(false));
            }
        }

        // Gate-satisfied completion: if the completion gate is ALREADY satisfied
        // (for a mutation task: edits made + verification passed) and the model
        // returns a substantial, non-confused tool-less answer, accept it now.
        if !truncated_by_length {
            let mut clean = super::recovery::strip_think_blocks(content)
                .trim()
                .to_string();
            let post_mut_exact_lit = self.post_mutation_exact_reply_literal();
            let matches_post_mut_lit = post_mut_exact_lit
                .as_deref()
                .is_some_and(|lit| super::verification::matches_exact_response_target(&clean, lit));
            if (clean.len() >= 40 || matches_post_mut_lit)
                && !super::verification::is_confused_response(&clean)
                && !super::verification::is_incomplete_action_response(&clean)
            {
                let prev_resp = self.last_assistant_response.clone();
                self.last_assistant_response = clean.clone();
                let gate = self.check_completion_gate_boxed().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if gate.is_none() {
                    if let Some(message) = self.check_stop_hooks_before_completion_boxed(true).await
                    {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        self.refine_turn_artifact(
                            artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {message}"),
                            },
                        )
                        .await;
                        self.last_assistant_response = clean;
                        return Ok(Some(false));
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    if let Some(ref expected_lit) = post_mut_exact_lit {
                        clean = self
                            .finalize_verified_mutation_exact_reply(&clean, expected_lit)
                            .await?;
                        self.sync_normalized_last_assistant_message(&clean);
                    }
                    info!("Completion gate satisfied — accepting substantial final answer");
                    output::final_answer(&clean);
                    self.record_final_answer(artifact_ctx, &clean).await;
                    self.last_assistant_response = clean;
                    return Ok(Some(true));
                }
                self.last_assistant_response = prev_resp;
            }
        }

        // Read-only completion gate. For a non-mutating task (code review /
        // analysis / question) that returns no tool call, accept a substantial
        // final answer immediately; and if the model instead keeps narrating
        // ("let me check ...") without answering, force-finalize after a few such
        // turns rather than spinning to MAX_ITERATIONS.
        if !self.current_task_requires_mutation() {
            let clean = super::recovery::strip_think_blocks(content)
                .trim()
                .to_string();
            let looks_final = clean.len() >= 40
                && !super::verification::is_incomplete_action_response(&clean)
                && !super::verification::is_confused_response(&clean);
            if looks_final && !truncated_by_length {
                let prev_resp = self.last_assistant_response.clone();
                self.last_assistant_response = clean.clone();
                let gate = self.check_completion_gate_boxed().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if gate.is_none() {
                    if let Some(message) = self.check_stop_hooks_before_completion_boxed(true).await
                    {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        self.refine_turn_artifact(
                            artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {message}"),
                            },
                        )
                        .await;
                        self.last_assistant_response = clean;
                        return Ok(Some(false));
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!("Read-only task: accepting substantial final answer");
                    output::final_answer(&clean);
                    self.record_final_answer(artifact_ctx, &clean).await;
                    self.last_assistant_response = clean;
                    return Ok(Some(true));
                }
                self.last_assistant_response = prev_resp;
            }
            if clean.len() >= 40 && !truncated_by_length {
                self.last_assistant_response = clean.clone();
                self.readonly_best_answer = clean;
            }
            self.readonly_no_tool_streak += 1;
            if self.readonly_no_tool_streak >= 6
                && !truncated_by_length
                && self.readonly_best_answer.len() >= 40
            {
                self.last_assistant_response = self.readonly_best_answer.clone();
                let rejection = self.check_completion_gate_boxed().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if rejection.is_none() {
                    let push_directive = self.readonly_no_tool_streak < 12;
                    if let Some(hook_err) = self
                        .check_stop_hooks_before_completion_boxed(push_directive)
                        .await
                    {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        if self.readonly_no_tool_streak >= 12 {
                            return Err(AgentError::TaskFailed {
                                message: format!(
                                    "READ_ONLY_INCOMPLETE: completion requirements remain unsatisfied after 12 no-tool responses: Stop hook failed: {hook_err}"
                                ),
                            }
                            .into());
                        }
                        self.refine_turn_artifact(
                            artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {hook_err}"),
                            },
                        )
                        .await;
                        return Ok(Some(false));
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!(
                        "Read-only task: finalizing after {} no-tool turns (gate passed)",
                        self.readonly_no_tool_streak
                    );
                    let best = self.readonly_best_answer.clone();
                    output::final_answer(&best);
                    self.record_final_answer(artifact_ctx, &best).await;
                    return Ok(Some(true));
                }
                if self.readonly_no_tool_streak >= 12 {
                    return Err(AgentError::TaskFailed {
                        message: format!(
                            "READ_ONLY_INCOMPLETE: completion requirements remain unsatisfied after 12 no-tool responses: {}",
                            rejection.unwrap_or_default()
                        ),
                    }
                    .into());
                }
            }
        }

        Ok(None)
    }

    #[inline(never)]
    fn try_stale_verification_rescue_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(self.try_stale_verification_rescue())
    }

    async fn try_stale_verification_rescue(&mut self) -> Result<()> {
        if let Some((tool_name, tool_args, display_cmd)) = self.stale_verification_rescue_call() {
            info!(
                "Auto-running `{}` to break StaleVerification churn",
                display_cmd
            );
            self.consecutive_stale_verification = 0;
            self.tools.activate(&tool_name);
            let batch: Vec<CollectedToolCall> = vec![(tool_name, tool_args, None)];
            self.execute_tool_batch(batch).await?;
            let rescue_output = self
                .messages
                .last()
                .map(|m| m.content.text_all())
                .unwrap_or_default();
            if rescue_command_could_not_run(&rescue_output)
                || super::runner_invocation::detect(&display_cmd, &rescue_output).is_some()
            {
                info!(
                    "Rescue `{}` could not run on this host — verification not run",
                    display_cmd
                );
                self.last_not_run_verification_mutation_sequence = self.mutation_sequence;
                self.messages.push(crate::api::types::Message::user(format!(
                    "<selfware_system_directive>\n\
                     `{display_cmd}` could not run in this environment (the tool is \
                     not installed or not configured), so nothing was verified and no \
                     verification credit was recorded. Do not install tools to satisfy \
                     it. Give your final answer now and state that verification could \
                     not be run.\n\
                     </selfware_system_directive>"
                )));
                return Ok(());
            }
            self.messages.push(crate::api::types::Message::user(format!(
                "<selfware_system_directive>\n\
                 `{display_cmd}` was run automatically. If it passed, give your final \
                 answer now; if it reported errors, fix them and re-verify.\n\
                 </selfware_system_directive>"
            )));
            return Ok(());
        }
        info!(
            "StaleVerification churn with no rescuable verification command — directing the model to run verification itself"
        );
        self.consecutive_stale_verification = 0;
        self.messages.push(crate::api::types::Message::user(
            "<selfware_system_directive>\n\
             The completion gate requires a PASSING verification after your last edit, \
             but no default verification command could be detected in this environment. \
             Run the project's verification YOURSELF now with shell_exec: find the \
             test/check command from the task description, README, Makefile, or tests/ \
             directory (e.g. `cd /app && python -m pytest -x` or `make test`). If it \
             passes, give your final answer; if it fails, fix the errors and re-run it. \
             Do NOT answer in prose again without running it — that turn will be refused.\n\
             </selfware_system_directive>"
                .to_string(),
        ));
        Ok(())
    }

    #[inline(never)]
    fn handle_toolless_step_turn_boxed<'a>(
        &'a mut self,
        artifact_ctx: &'a TurnArtifactCtx,
        content: String,
        use_last_message: bool,
        reasoning_chars: usize,
        truncated_by_length: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(self.handle_toolless_step_turn(
            artifact_ctx,
            content,
            use_last_message,
            reasoning_chars,
            truncated_by_length,
        ))
    }

    async fn handle_toolless_step_turn(
        &mut self,
        artifact_ctx: &TurnArtifactCtx,
        mut content: String,
        use_last_message: bool,
        reasoning_chars: usize,
        truncated_by_length: bool,
    ) -> Result<bool> {
        if let Some(done) = self
            .try_early_toolless_completion_boxed(artifact_ctx, &content, truncated_by_length)
            .await?
        {
            return Ok(done);
        }

        match self.maybe_prompt_for_action(&content, true, use_last_message, reasoning_chars) {
            Ok(ActionPrompt::Corrected) => return Ok(false),
            Ok(ActionPrompt::NotNeeded) => {}
            Ok(ActionPrompt::ForceFallback) => {
                return self.handle_action_prompt_fallback_boxed(&content).await;
            }
            Err(error_msg) => {
                return Err(AgentError::TaskFailed { message: error_msg }.into());
            }
        }

        if super::verification::is_incomplete_action_response(&content) {
            info!("Rejected incomplete planning response before completion");
            self.last_assistant_response = content;
            self.messages.push(crate::api::types::Message::user(
                super::verification::PROGRESS_NOTE_NUDGE.to_string(),
            ));
            return Ok(false);
        }

        // Detect repeated identical responses — the model is stuck producing
        // the same completion that keeps getting rejected by the gate.
        // Truncated repeats go to the length retries, not this acceptance.
        if content == self.last_assistant_response && !content.is_empty() && !truncated_by_length {
            self.consecutive_no_action_prompts += 1;
            if self.consecutive_no_action_prompts >= 5 {
                let gate = self.check_completion_gate_boxed().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if gate.is_none() {
                    if let Some(message) = self.check_stop_hooks_before_completion_boxed(true).await
                    {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        self.consecutive_no_action_prompts = 5;
                        self.refine_turn_artifact(
                            artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {message}"),
                            },
                        )
                        .await;
                        return Ok(false);
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!(
                        "Accepting repeated completion after {} identical responses (gate passed)",
                        self.consecutive_no_action_prompts
                    );
                    let clean = super::recovery::strip_think_blocks(&content)
                        .trim()
                        .to_string();
                    output::final_answer(&clean);
                    self.record_final_answer(artifact_ctx, &clean).await;
                    self.last_assistant_response = clean;
                    return Ok(true);
                }
                info!(
                    "Completion gate rejected after {} identical responses — nudging",
                    self.consecutive_no_action_prompts
                );
                self.consecutive_no_action_prompts = 5;
                self.note_mutation_zero_edit_stall(
                    "identical completion pinned past the completion gate",
                )?;
                self.messages.push(crate::api::types::Message::user(
                    "<selfware_system_directive>\n\
                     You keep repeating the same response, but the task is NOT complete. \
                     You still need to verify your work. Call a tool now.\n\
                     </selfware_system_directive>"
                        .to_string(),
                ));
                return Ok(false);
            }
        } else {
            self.last_assistant_response = content.clone();
        }

        // Reject confused meta-reasoning before treating as completion
        if super::verification::is_confused_response(&content) {
            info!("Rejected confused meta-reasoning response");
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 Your response contained framework self-reference instead of a task result. \
                 Focus on the original task.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
            return Ok(false);
        }

        if self.is_reflex_or_offline_fallback_active()
            && self.is_read_only_task_exempt()
            && super::task_runner::is_readonly_fallback_refusal_or_tool_echo(&content)
        {
            let active_task = self.active_readonly_task_text();
            if let Some(grounded) = self.try_extract_grounded_readonly_fallback_answer(&active_task)
            {
                self.last_assistant_response = grounded.clone();
                let gate = self.check_completion_gate_boxed().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if gate.is_none()
                    && self
                        .check_stop_hooks_before_completion_boxed(true)
                        .await
                        .is_none()
                {
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!("Finalizing 270M fallback refusal via deterministic grounded file_read extraction");
                    self.sync_normalized_last_assistant_message(&grounded);
                    output::final_answer(&grounded);
                    self.record_final_answer(artifact_ctx, &grounded).await;
                    self.last_assistant_response = grounded;
                    return Ok(true);
                }
            }
        }

        if super::verification::is_capability_disclaimer_response(&content) {
            let has_successful_tool_calls = self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.tool_calls.iter().any(|tc| tc.success))
                .unwrap_or(false);
            if has_successful_tool_calls {
                info!("Rejected false capability disclaimer after successful tool use");
                let read_only = self.current_task_is_read_only();
                if !read_only && self.pending_synthesis.is_none() {
                    let synthesis_task = self
                        .current_checkpoint
                        .as_ref()
                        .map(|cp| cp.task_description.clone())
                        .unwrap_or_else(|| self.learning_context().to_string());
                    self.pending_synthesis = Some(synthesis_task);
                }
                let synthesis_note = if read_only {
                    ""
                } else {
                    " A synthesis pass will answer from the tool results if needed."
                };
                self.messages.push(crate::api::types::Message::user(format!(
                    "<selfware_system_directive>\n\
                     You already executed tools successfully in this session. \
                     Use the tool results that are already in context and answer the task directly. \
                     Do NOT claim you cannot access tools, files, or the local filesystem.{}\n\
                     </selfware_system_directive>",
                    synthesis_note
                )));
                return Ok(false);
            }
        }

        if self.current_task_requires_mutation() && contains_unwritten_code(&content) {
            info!("Rejected text response containing code — nudging to use tools");
            self.note_mutation_no_tool_stall("code-like text without extractable path")?;
            let target = self
                .last_read_file
                .as_deref()
                .unwrap_or("PATH_YOU_ALREADY_READ");
            let target_whole = self
                .last_read_file
                .as_deref()
                .is_some_and(|p| self.compressor.is_file_whole_in_context(p, &self.messages));
            let target_json = serde_json::to_string(target)
                .unwrap_or_else(|_| "\"PATH_YOU_ALREADY_READ\"".into());
            let directive = if self.config.agent.native_function_calling {
                if target_whole {
                    format!(
                        "<selfware_system_directive>\n\
                         You wrote code in your text response instead of using tools. \
                         DO NOT output code as text. Use file_edit on the existing target file you already read. \
                         Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                         Invoke `file_edit` with `{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}` \
                         (or `file_write` with `{{\"path\": {target_json}, \"content\": \"FULL UPDATED FILE CONTENT\"}}` since the full file is in context) via native function calling.\n\
                         </selfware_system_directive>"
                    )
                } else {
                    format!(
                        "<selfware_system_directive>\n\
                         You wrote code in your text response instead of using tools. \
                         DO NOT output code as text, and do NOT overwrite the whole file with `file_write` unless you have read all of its lines in full. \
                         Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                         Invoke `file_edit` with `{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT FROM LINES IN CONTEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}` via native function calling \
                         (if the target lines were not in your earlier ranged/chunked read, call `file_read` with `line_range` on those lines first).\n\
                         </selfware_system_directive>"
                    )
                }
            } else if target_whole {
                format!(
                    "<selfware_system_directive>\n\
                     You wrote code in your text response instead of using tools. \
                     DO NOT output code as text. Use file_edit on the existing target file you already read. \
                     Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                     <tool>\n<name>file_edit</name>\n\
                     <arguments>{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}</arguments>\n\
                     </tool>\n\
                     </selfware_system_directive>"
                )
            } else {
                format!(
                    "<selfware_system_directive>\n\
                     You wrote code in your text response instead of using tools. \
                     DO NOT output code as text, and do NOT overwrite the whole file with `file_write` unless you have read all of its lines in full. \
                     Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                     <tool>\n<name>file_edit</name>\n\
                     <arguments>{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT FROM LINES IN CONTEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}</arguments>\n\
                     </tool>\n\
                     </selfware_system_directive>"
                )
            };
            self.messages
                .push(crate::api::types::Message::user(directive));
            return Ok(false);
        }

        // Check completion gate before accepting task as done
        let gate_verdict = self.check_completion_gate_boxed().await;
        if self.is_cancelled() {
            return Err(AgentError::for_current_shutdown().into());
        }
        if let Some(gate_msg) = gate_verdict {
            info!("Completion gate rejected: {}", gate_msg);
            output::gate_blocked(&gate_msg);
            self.note_unattributed_failure_block()?;
            self.note_mutation_zero_edit_stall("completion gate rejected the final answer")?;
            let is_stale_verification = self.mutating_tool_call_count() > 0
                && (gate_msg.contains("StaleVerification")
                    || gate_msg.contains("verification has not passed")
                    || gate_msg.contains("FailingTestsAccepted"));
            if is_stale_verification {
                self.consecutive_stale_verification += 1;
                let stale_threshold = if self.config.agent.verify_after_edit.unwrap_or(false) {
                    1
                } else {
                    2
                };
                if self.consecutive_stale_verification >= stale_threshold {
                    self.try_stale_verification_rescue_boxed().await?;
                    return Ok(false);
                }
            } else {
                self.consecutive_stale_verification = 0;
            }
            self.refine_turn_artifact(
                artifact_ctx,
                super::turn_artifacts::AgentDecision::Refused {
                    reason: gate_msg.clone(),
                },
            )
            .await;
            self.messages
                .push(crate::api::types::Message::user(gate_msg));
            return Ok(false);
        }

        let mut truncated_inside_reasoning = false;
        if truncated_by_length {
            if self.length_truncation_retries < MAX_LENGTH_TRUNCATION_RETRIES {
                self.length_truncation_retries += 1;
                info!("Rejected length-truncated response as final answer — asking for a complete, shorter answer");
                self.messages.push(crate::api::types::Message::user(
                    "<selfware_system_directive>\n\
                     Your previous response was cut off by the output length limit before \
                     it finished. Reply again with your COMPLETE final answer, more \
                     concisely so it fits: keep every section, shorten the prose.\n\
                     </selfware_system_directive>"
                        .to_string(),
                ));
                return Ok(false);
            }
            tracing::warn!("Final answer still length-truncated after retries — accepting with a truncation note");
            if super::recovery::leading_reasoning_unclosed(&content) {
                truncated_inside_reasoning = true;
            } else {
                content.push_str(
                    "\n\n[NOTE: this answer was cut off at the model's output length limit and \
                     may be incomplete.]",
                );
            }
        }

        if let Some(message) = self.check_stop_hooks_before_completion_boxed(true).await {
            if self.is_cancelled() {
                return Err(AgentError::for_current_shutdown().into());
            }
            self.refine_turn_artifact(
                artifact_ctx,
                super::turn_artifacts::AgentDecision::Refused {
                    reason: format!("Stop hook failed: {message}"),
                },
            )
            .await;
            return Ok(false);
        }
        if self.is_cancelled() {
            return Err(AgentError::for_current_shutdown().into());
        }

        let mut clean_content = super::recovery::strip_think_blocks(&content)
            .trim()
            .to_string();
        if truncated_inside_reasoning {
            clean_content = format!(
                "[NOTE: the model's output was cut off at its length limit before its \
                 reasoning block closed — the text below may be reasoning, not a finished \
                 answer.]\n\n{clean_content}"
            );
        } else if let Some(expected_lit) = self.post_mutation_exact_reply_literal() {
            clean_content = self
                .finalize_verified_mutation_exact_reply(&clean_content, &expected_lit)
                .await?;
            self.sync_normalized_last_assistant_message(&clean_content);
        }
        output::final_answer(&clean_content);
        self.record_final_answer(artifact_ctx, &clean_content).await;
        self.last_assistant_response = clean_content;
        Ok(true)
    }

    #[inline(never)]
    fn maybe_auto_write_mixed_response_code_boxed<'a>(
        &'a mut self,
        content: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(self.maybe_auto_write_mixed_response_code(content))
    }

    async fn maybe_auto_write_mixed_response_code(&mut self, content: &str) -> Result<()> {
        if self.is_explicit_mutation_prohibited() || self.read_only_mode {
            return Ok(());
        }
        if !(self.current_task_requires_mutation() && contains_unwritten_code(content)) {
            return Ok(());
        }
        let Some((path, code)) = extract_code_and_path(content).await else {
            return Ok(());
        };
        let gate_ok = if self.config.agent.require_verification_before_completion {
            let gate = self.check_completion_gate_boxed().await;
            if self.is_cancelled() {
                return Err(AgentError::for_current_shutdown().into());
            }
            gate.is_none()
        } else {
            true
        };
        if gate_ok {
            info!(
                "Response contains tool calls AND code text — auto-writing {} lines to {}",
                code.lines().count(),
                path
            );
            match self.execute_fence_auto_write_batch(&path, &code).await? {
                Ok(()) => {
                    self.write_post_execution_evidence_boxed().await;
                    self.consecutive_read_only_steps = 0;
                    self.seen_read_targets.clear();
                    self.has_written_any_file = true;
                    self.terminal_guard_hits = 0;
                    self.messages.push(crate::api::types::Message::user(
                        "<selfware_system_directive>\n\
                         Code from your response was automatically written to a file. \
                         Now verify with cargo check or cargo test.\n\
                         </selfware_system_directive>"
                            .to_string(),
                    ));
                }
                Err(reason) => {
                    if !self.is_cancelled() {
                        warn!("Auto-write from mixed response did not write file: {reason}");
                        self.messages.push(crate::api::types::Message::user(format!(
                            "<selfware_system_directive>\n\
                             Auto-writing the code from your response FAILED: {reason}. \
                             Nothing was written to disk. Apply the change yourself with \
                             file_edit (or file_read any missing line range first; use \
                             file_write only for new files or files already read in full), \
                             then verify with cargo check or cargo test.\n\
                             </selfware_system_directive>"
                        )));
                    }
                }
            }
        } else {
            info!(
                "Response contains code text for {} but completion gate not yet passed — deferring auto-write, nudging to use tools",
                path
            );
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 Your response contains code that should be written to a file. \\\n\
                 Use the file_write or file_edit tool to write it, then verify with \\\n\
                 cargo check or cargo test. Do NOT output code as plain text.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        }
        Ok(())
    }

    #[inline(never)]
    fn enforce_terminal_read_only_progress_guard_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + '_>> {
        Box::pin(self.enforce_terminal_read_only_progress_guard())
    }

    async fn enforce_terminal_read_only_progress_guard(&mut self) -> Result<bool> {
        if !self.current_task_requires_mutation() {
            return Ok(false);
        }
        let has_any_file_write = self.has_written_any_file
            || self
                .messages
                .iter()
                .filter(|m| m.role == "assistant")
                .filter_map(|m| m.tool_calls.as_ref())
                .flatten()
                .any(|tc| super::tool_dispatch::tool_call_writes_file(&tc.function.name))
            || self.current_checkpoint.as_ref().is_some_and(|cp| {
                cp.tool_calls.iter().any(|tc| {
                    tc.success && super::tool_dispatch::tool_call_writes_file(&tc.tool_name)
                })
            });

        let terminal_threshold = if has_any_file_write { 20 } else { 8 };
        let warning_threshold = if has_any_file_write { 15 } else { 4 };

        if self.consecutive_read_only_steps >= terminal_threshold {
            self.terminal_guard_hits += 1;

            if self.terminal_guard_hits >= 2 && !has_any_file_write {
                info!(
                    "READ_LOOP_NO_EDIT: {} read-only steps, {} terminal-guard hits, 0 writes — aborting",
                    self.consecutive_read_only_steps, self.terminal_guard_hits
                );
                bail!(
                    "READ_LOOP_NO_EDIT: {} consecutive read-only steps without making an edit. \
                     The model was nudged twice but never modified a file.",
                    self.consecutive_read_only_steps
                );
            }

            if !has_any_file_write && self.pending_synthesis.is_some() {
                let anchored_lib = self.tools.workspace_root().anchor_str("src/lib.rs");
                let lib_path = std::path::PathBuf::from(&anchored_lib);
                let (lib_exists, lib_read_ok, meaningful_lines, _is_empty_placeholder) =
                    inspect_greenfield_lib_rs(&lib_path).await;

                if (lib_exists && !lib_read_ok)
                    || meaningful_lines > 0
                    || (lib_exists
                        && !self.is_existing_file_overwrite_allowed("src/lib.rs", &anchored_lib))
                {
                    info!(
                        "ESCALATED progress guard: {} read-only steps, but src/lib.rs already exists (meaningful_lines={}, read_ok={}) and is not overwrite-authorized — nudging read/targeted edit instead of scaffold",
                        self.consecutive_read_only_steps, meaningful_lines, lib_read_ok
                    );
                    self.consecutive_read_only_steps = 0;
                    let directive = if meaningful_lines > 0 {
                        "<selfware_system_directive>\n\
                         src/lib.rs already has substantial code. Do NOT rewrite it from scratch.\n\
                         Make TARGETED edits to fix the specific bugs:\n\
                         1. Use file_edit to change only the buggy lines\n\
                         2. Keep all existing function signatures and module structure intact\n\
                         3. After editing, run cargo test to verify\n\
                         If you have not read src/lib.rs yet in this session, include a \
                         `FILES: src/lib.rs` line in the SAME response as your first edit — \
                         a bare write to an unread existing file is discarded.\n\
                         </selfware_system_directive>"
                    } else {
                        "<selfware_system_directive>\n\
                         src/lib.rs already exists on disk and its full contents are not in your context. \
                         Refusing automatic scaffold overwrite.\n\
                         1. Read src/lib.rs in full with file_read first\n\
                         2. Edit or replace src/lib.rs with your implementation\n\
                         3. Run cargo test to verify\n\
                         </selfware_system_directive>"
                    };
                    self.messages
                        .push(crate::api::types::Message::user(directive.to_string()));
                    return Ok(false);
                }

                let real_codebase_evidence = count_source_files_in_workdir(5).await;
                if real_codebase_evidence > 0 {
                    info!(
                        "ESCALATED progress guard: {} read-only steps, but workdir has {} existing source file(s) outside src/lib.rs — refusing to inject Rust scaffold; nudging targeted edit",
                        self.consecutive_read_only_steps, real_codebase_evidence
                    );
                    self.consecutive_read_only_steps = 0;
                    let nudge = if let Some(ref path) = self.last_read_file {
                        format!(
                            "<selfware_system_directive>\n\
                             You are working in an existing codebase that already has source files. \
                             Do NOT create a new src/lib.rs scaffold.\n\
                             You just read `{path}`. Based on your investigation, make a TARGETED edit to that file.\n\
                             Use the file_edit tool with this exact format:\n\n\
                             <tool>\n\
                             <name>file_edit</name>\n\
                             <arguments>{{\"path\": \"{path}\", \"old_str\": \"...the exact original lines...\", \"new_str\": \"...the replacement lines...\"}}</arguments>\n\
                             </tool>\n\n\
                             Then run the project's actual test command to verify.\n\
                             </selfware_system_directive>"
                        )
                    } else {
                        "<selfware_system_directive>\n\
                         You are working in an existing codebase that already has source files. \
                         Do NOT create a new src/lib.rs scaffold. Instead:\n\
                         1. Re-read the failing test or issue description to identify which \
                            existing function(s) need to change.\n\
                         2. Use file_edit on those specific lines — do NOT use file_write to \
                            replace whole files unless you have read them in full.\n\
                         3. Run the project's actual test command (cargo test / go test / \
                            pytest / npm test, depending on the project) to verify.\n\
                         </selfware_system_directive>"
                            .to_string()
                    };
                    self.messages.push(crate::api::types::Message::user(nudge));
                    return Ok(false);
                }

                let task = self.current_task_prompt();
                if !rust_scaffold_allowed(&task).await {
                    info!(
                        "ESCALATED progress guard: {} read-only steps, but no positive Rust evidence (no Cargo.toml, matching manifest, or .rs/cargo in the task) — skipping the Rust scaffold; nudging targeted work",
                        self.consecutive_read_only_steps
                    );
                    self.consecutive_read_only_steps = 0;
                    self.messages.push(crate::api::types::Message::user(
                        "<selfware_system_directive>\n\
                         This project does not look like Rust (no Cargo.toml and nothing in the \
                         task names a Rust target). Do NOT create src/lib.rs.\n\
                         Implement the solution in the language the task requests and verify with \
                         the project's own test command (pytest / npm test / go test / ...).\n\
                         </selfware_system_directive>"
                            .to_string(),
                    ));
                    return Ok(false);
                }

                info!(
                    "ESCALATED progress guard: {} read-only steps, no writes ever — injecting scaffold",
                    self.consecutive_read_only_steps
                );

                let scaffold = format!(
                    "// AUTO-SCAFFOLD: fill in the implementation\n\
                     // Task: {}\n\n\
                     // TODO: implement the functions described in the task\n\
                     // Then run cargo test to verify\n",
                    task.lines().next().unwrap_or("implement")
                );
                let scaffold_res = self.execute_auto_write_batch("src/lib.rs", &scaffold).await;
                match scaffold_res {
                    Ok(Ok(())) => {
                        self.consecutive_read_only_steps = 0;
                        self.seen_read_targets.clear();
                        self.has_written_any_file = true;
                        self.terminal_guard_hits = 0;
                        self.messages.push(crate::api::types::Message::user(
                            "<selfware_system_directive>\n\
                             A scaffold file was written to src/lib.rs. Now implement the full solution:\n\
                             1. Use file_write to replace src/lib.rs with your complete implementation\n\
                             2. Include unit tests in a #[cfg(test)] mod tests block\n\
                             3. Run cargo test to verify\n\
                             </selfware_system_directive>"
                                .to_string(),
                        ));
                    }
                    Ok(Err(reason)) => {
                        if !self.is_cancelled() {
                            self.consecutive_read_only_steps = 0;
                            warn!("Scaffold write did not succeed: {}", reason);
                            self.messages.push(crate::api::types::Message::user(format!(
                                "<selfware_system_directive>\n\
                                     Writing the scaffold to src/lib.rs FAILED: {reason}. \
                                     Nothing was written to disk. Create src/lib.rs yourself with \
                                     file_write containing your complete implementation (including \
                                     a #[cfg(test)] mod tests block), then run cargo test to verify.\n\
                                     </selfware_system_directive>"
                            )));
                        }
                    }
                    Err(e) => {
                        if self.is_cancelled() || super::is_cancellation_or_hard_budget_error(&e) {
                            return Err(e);
                        }
                        self.consecutive_read_only_steps = 0;
                        warn!("Scaffold write failed: {}", e);
                        self.messages.push(crate::api::types::Message::user(format!(
                            "<selfware_system_directive>\n\
                                 Writing the scaffold to src/lib.rs FAILED: {e}. \
                                 Nothing was written to disk. Create src/lib.rs yourself with \
                                 file_write containing your complete implementation (including \
                                 a #[cfg(test)] mod tests block), then run cargo test to verify.\n\
                                 </selfware_system_directive>"
                        )));
                    }
                }
                return Ok(false);
            }

            if self.finish_stall_tree_green() {
                info!(
                    "TERMINAL progress guard: {} read-only steps on a verified tree — no forced synthesis (finish stall handles it)",
                    self.consecutive_read_only_steps
                );
                self.consecutive_read_only_steps = 0;
                return Ok(false);
            }
            info!(
                "TERMINAL progress guard: {} read-only steps — forcing synthesis+write",
                self.consecutive_read_only_steps
            );
            let task = self.current_task_prompt();
            self.pending_synthesis = Some(task);
            self.consecutive_read_only_steps = 0;
            return Ok(false);
        } else if self.consecutive_read_only_steps >= warning_threshold {
            info!(
                "Progress guard warning: {} read-only steps (threshold: {})",
                self.consecutive_read_only_steps, terminal_threshold
            );
            self.messages.push(crate::api::types::Message::user(policy_envelope(
                PolicyKind::ForceMutation,
                true,
                "read-only streak approaching forced synthesis",
                &format!(
                    "<selfware_system_directive>\n\
                     You have spent {} consecutive steps reading without writing. \
                     You have {} steps before forced synthesis. Write code NOW:\n\n\
                     Use file_edit or file_write on an existing file you already read. \
                     Do NOT create src/lib.rs unless this repository already has Cargo.toml.\n\n\
                     <tool>\n<name>file_edit</name>\n\
                     <arguments>{{\"path\": \"PATH_YOU_ALREADY_READ\", \"old_str\": \"EXACT OLD TEXT\", \"new_str\": \"EXACT NEW TEXT\"}}</arguments>\n\
                     </tool>\n\
                     </selfware_system_directive>",
                    self.consecutive_read_only_steps,
                    terminal_threshold - self.consecutive_read_only_steps
                ),
            )));
        }

        Ok(false)
    }

    #[inline(never)]
    fn handle_nonempty_tool_calls_turn_boxed<'a>(
        &'a mut self,
        artifact_ctx: &'a TurnArtifactCtx,
        content: &'a str,
        tool_calls: Vec<CollectedToolCall>,
        parse_rejections: &'a [crate::tool_parser::ParseRejection],
        use_last_message: bool,
        reasoning_chars: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(self.handle_nonempty_tool_calls_turn(
            artifact_ctx,
            content,
            tool_calls,
            parse_rejections,
            use_last_message,
            reasoning_chars,
        ))
    }

    async fn handle_nonempty_tool_calls_turn(
        &mut self,
        artifact_ctx: &TurnArtifactCtx,
        content: &str,
        tool_calls: Vec<CollectedToolCall>,
        parse_rejections: &[crate::tool_parser::ParseRejection],
        use_last_message: bool,
        reasoning_chars: usize,
    ) -> Result<bool> {
        match self.maybe_prompt_for_action(content, false, use_last_message, reasoning_chars) {
            Ok(ActionPrompt::Corrected) => return Ok(false),
            Ok(ActionPrompt::NotNeeded) => {}
            Ok(ActionPrompt::ForceFallback) => {
                return self.handle_action_prompt_fallback_boxed(content).await;
            }
            Err(error_msg) => {
                return Err(AgentError::TaskFailed { message: error_msg }.into());
            }
        }

        let context_target =
            (!self.current_task_context.is_empty()).then_some(self.current_task_context.as_str());
        let literal_target = self
            .current_checkpoint
            .as_ref()
            .map(|cp| cp.task_description.as_str())
            .or(context_target)
            .and_then(super::verification::exact_response_target);

        if let Some(target) = literal_target {
            info!("Rejected tool calls for exact-response task");
            self.record_stopped_before_dispatch(
                artifact_ctx,
                "exact-response task: tool calls are not executed",
            )
            .await;
            self.messages.push(crate::api::types::Message::user(format!(
                "<selfware_system_directive>\n\
                 Do NOT use any tools for this task.\n\
                 Reply with exactly this text and nothing else:\n\
                 {}\n\
                 </selfware_system_directive>",
                target
            )));
            return Ok(false);
        }

        // Plan mode: show proposed tool calls without executing
        if self.plan_mode {
            let mut plan_summary =
                String::from("Plan mode — proposed tool calls (not executed):\n");
            for (i, (name, args_str, _)) in tool_calls.iter().enumerate() {
                let args_preview: String = args_str.chars().take(200).collect();
                plan_summary.push_str(&format!(
                    "\n{}. {} — {}{}\n",
                    i + 1,
                    name,
                    args_preview,
                    if args_str.len() > 200 { "..." } else { "" }
                ));
            }
            output::final_answer(&plan_summary);
            self.record_stopped_before_dispatch(
                artifact_ctx,
                "plan mode: tool calls proposed, not executed",
            )
            .await;
            self.messages.push(crate::api::types::Message::user(
                "The above tool calls were proposed but NOT executed (plan mode is active). \
                 Review the plan and confirm, or adjust.",
            ));
            self.last_assistant_response = plan_summary;
            return Ok(false);
        }

        // Detect repetition loops before executing
        if let Some(loop_msg) = self.detect_repetition(&tool_calls) {
            self.record_stopped_before_dispatch(
                artifact_ctx,
                "repetition guard: repeated tool calls were not executed",
            )
            .await;
            if self.current_task_requires_mutation()
                && self.mutating_tool_call_count() > 0
                && is_observational_shell_batch(&tool_calls)
            {
                self.post_edit_observational_shell_count += 1;
                if self.post_edit_observational_shell_count > 2 {
                    bail!(
                        "VERIFICATION_LOOP_AFTER_EDIT: repeated observational shell commands after a successful mutation; stopping so the captured patch can be evaluated"
                    );
                }
                info!(
                    "Post-edit observational shell loop detected ({}); injecting correction",
                    self.post_edit_observational_shell_count
                );
            } else {
                info!("Repetition loop detected, injecting correction");
            }
            self.messages
                .push(crate::api::types::Message::user(loop_msg));
            return Ok(false);
        }

        self.reset_no_action_prompt_state();

        let has_write_tool = tool_calls.iter().any(|(name, args_str, _)| {
            super::tool_dispatch::tool_call_counts_as_state_change(name, args_str)
        });
        self.update_read_only_step_tracking(&tool_calls, has_write_tool);
        let any_registered = tool_calls
            .iter()
            .any(|(name, _, _)| self.tools.get(name).is_some() || name == "tool_search");
        self.pending_turn_workload = Some(super::turn_workload::workload_after_tool_batch(
            tool_calls
                .iter()
                .filter(|(name, _, _)| {
                    !any_registered || self.tools.get(name).is_some() || name == "tool_search"
                })
                .map(|(name, args, _)| (name.as_str(), args.as_str())),
        ));

        let has_file_write_intent = tool_calls
            .iter()
            .any(|(name, args_str, _)| tool_call_is_file_write_intent(name, args_str));

        if has_file_write_intent
            && !self.files_checklist_seen
            && self.writes_target_only_read_files(&tool_calls)
        {
            info!(
                "Allowing edit to already-read file(s) — FILES: checklist satisfied by prior read"
            );
            self.files_checklist_seen = true;
        }

        if has_file_write_intent
            && !self.files_checklist_seen
            && self.writes_target_only_new_files(&tool_calls)
        {
            info!(
                "Allowing first write to new file(s) — nothing on disk to contradict; FILES: checklist satisfied by creation"
            );
            self.files_checklist_seen = true;
        }

        if has_file_write_intent
            && !self.files_checklist_seen
            && self.writes_target_only_task_mentioned_or_reflex_files(&tool_calls)
        {
            info!(
                "Allowing first write to operator-mentioned / FunctionGemma reflex target file(s) — FILES: checklist satisfied"
            );
            self.files_checklist_seen = true;
        }

        if self.check_files_guard(has_file_write_intent) {
            info!("Blocked premature edit: no FILES: checklist yet");
            let rejected_tools = artifact_ctx
                .tool_names
                .iter()
                .map(|name| super::turn_artifacts::RejectedTool {
                    name: name.clone(),
                    reason: "discarded: no FILES: checklist before the first edit".to_string(),
                })
                .collect();
            self.refine_turn_artifact(
                artifact_ctx,
                super::turn_artifacts::AgentDecision::RejectedTools { rejected_tools },
            )
            .await;
            self.messages.push(crate::api::types::Message::user(format!(
                "Your edit was NOT applied and has been discarded — no FILES: checklist was \
                 provided yet. In your NEXT response do BOTH of these TOGETHER, in the SAME \
                 response: (1) output a line `FILES: <path>` naming the file(s) you will \
                 change, and (2) RE-ISSUE the exact same `file_edit`/`file_write` tool call \
                 (the previous one did not run). A write accompanied by its FILES: line IS \
                 accepted and executed — no read-only tool call is needed first. Do not \
                 claim the edit is done until a tool result confirms it.\n\
                 {FILES_GUARD_DISCARD_MARKER}"
            )));
            return Ok(false);
        }

        let batch_result = self
            .dispatch_model_batch_boxed(artifact_ctx, tool_calls, parse_rejections)
            .await;
        self.write_post_execution_evidence_boxed().await;
        batch_result?;

        // P0.3: Once `exact_output_readonly_contract_ready()` holds on a 0-mutation
        // exact-output read-only task, immediately arm tool-free exact finalization and
        // append a crisp 1-line exact-output finalization directive if not already present.
        if !self.is_reflex_or_offline_fallback_active()
            && self.exact_output_readonly_contract_ready()
        {
            self.force_tool_free_answer_next_turn = true;
            const EXACT_RO_FINALIZE_MARKER: &str =
                "All required file_read evidence is in context. Do not call any more tools";
            let already_injected = self.messages.last().is_some_and(|m| {
                m.role == "user" && m.content.text().contains(EXACT_RO_FINALIZE_MARKER)
            });
            if !already_injected {
                let active_task = self.active_readonly_task_text();
                let directive = if let Some(lit) =
                    super::verification::exact_response_target(&active_task).or_else(|| {
                        super::task_runner::extract_explicit_exact_literal(&active_task)
                    }) {
                    format!(
                        "<selfware_system_directive>\n{EXACT_RO_FINALIZE_MARKER} — reply now with ONLY `{lit}` and no markdown fences, `<file> contents:` labels, duplicate lines, or prose.\n</selfware_system_directive>"
                    )
                } else {
                    format!(
                        "<selfware_system_directive>\n{EXACT_RO_FINALIZE_MARKER} — reply now with ONLY the exact requested raw text from file_read and no markdown fences, `<file> contents:` labels, duplicate lines, or prose.\n</selfware_system_directive>"
                    )
                };
                self.messages
                    .push(crate::api::types::Message::user(directive));
            }
        } else if !self.is_reflex_or_offline_fallback_active()
            && (self.current_task_is_read_only() || !self.current_task_requires_mutation())
            && super::task_runner::task_requests_exact_output(&self.current_task_context)
            && self.last_read_file.is_some()
            && self.missing_required_task_tools().is_empty()
        {
            self.force_tool_free_answer_next_turn = true;
        } else if self.should_arm_post_verification_tool_free_finalization() {
            // P0.4c: All requested edits and post-write `file_read` verifications are
            // complete — immediately arm tool-free finalization (`tools = None` on the next
            // turn) and push a concise 1-line stop directive so Bonsai/Inkling emit
            // `EDIT_OK` immediately instead of re-reading or exhausting budget.
            self.force_tool_free_answer_next_turn = true;
            const POST_VERIFY_STOP_MARKER: &str =
                "All requested edits and file_read verifications are complete.";
            let already_injected = self.messages.last().is_some_and(|m| {
                m.role == "user" && m.content.text().contains(POST_VERIFY_STOP_MARKER)
            });
            if !already_injected {
                let active_task = self.active_readonly_task_text();
                let directive = if let Some(lit) =
                    super::verification::exact_response_target(&active_task)
                        .or_else(|| {
                            super::task_runner::extract_explicit_exact_literal(&active_task)
                        })
                        .or_else(|| self.post_mutation_exact_reply_literal())
                {
                    format!(
                        "<selfware_system_directive>\n{POST_VERIFY_STOP_MARKER} Do not call any more tools — reply now with exact final output: {lit}\n</selfware_system_directive>"
                    )
                } else {
                    format!(
                        "<selfware_system_directive>\n{POST_VERIFY_STOP_MARKER} Do not call any more tools — reply now with exact final output.\n</selfware_system_directive>"
                    )
                };
                self.messages
                    .push(crate::api::types::Message::user(directive));
            }
        }

        self.apply_phi_turn_mediation(content);

        self.maybe_auto_write_mixed_response_code_boxed(content)
            .await?;

        self.handle_edit_failure_loop()?;
        if self.consecutive_suppressions >= 10 {
            info!(
                "Injecting strategy-change directive after {} consecutive suppressions — clearing failed-tool cache",
                self.consecutive_suppressions
            );
            self.consecutive_suppressions = 0;
            self.clear_failed_tool_attempts();
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 Your last several tool calls were suppressed (duplicate or no-op). \
                 This does NOT mean the task is complete. Try a DIFFERENT approach:\n\
                 - Read a different file\n\
                 - Use a different tool\n\
                 - Break the problem into smaller steps\n\
                 - If you genuinely believe the task is done, explain why in plain text.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        } else if !self.current_task_requires_mutation() && self.consecutive_suppressions >= 2 {
            info!(
                "Forcing tool-free plain-text answer after {} consecutive suppressions on read-only task",
                self.consecutive_suppressions
            );
            self.force_tool_free_answer_next_turn = true;
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 Your recent tool calls were duplicates on a read-only task and the tool results are already in context. \
                 Answer the user's request directly in plain text now without calling any tools.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        } else if self.consecutive_suppressions >= 5 {
            info!(
                "Injecting nudge after {} consecutive suppressions",
                self.consecutive_suppressions
            );
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 Your recent tool calls were suppressed because they were duplicates or no-ops. \
                 Try a different tool or different arguments. The task is NOT necessarily complete.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        }

        self.enforce_terminal_read_only_progress_guard_boxed().await
    }
}

// get_assistant_step_response moved to assistant_response.rs
// collect_tool_calls, message_has_tool_calls moved to tool_collect.rs
// plan moved to plan_step.rs

/// Try to extract a target file path and code content from a model's text response.
/// Public so task_runner can use it for synthesis code extraction.
/// Returns Some((path, code)) if both can be identified.
pub(super) async fn extract_code_and_path(content: &str) -> Option<(String, String)> {
    let stripped = super::recovery::strip_think_blocks(content);

    // Extract path from mentions like "src/lib.rs", "src/main.rs", etc.
    static PATH_REGEX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let path_re = PATH_REGEX.get_or_init(|| {
        regex::Regex::new(
            r#"(?:content for |file |in )?[`"]?((?:src|tests|examples)/[\w/]+\.rs)[`"]?"#,
        )
        .expect("Invalid path regex")
    });
    let explicit_path = path_re.captures(&stripped).map(|c| c[1].to_string());
    let path = if let Some(path) = explicit_path {
        path
    } else if tokio::fs::try_exists(crate::tools::workspace_root::anchor_path(
        std::path::Path::new("Cargo.toml"),
    ))
    .await
    .unwrap_or(false)
    {
        // Rust-only fallback for SAB-style scratch projects.
        if stripped.contains("fn main(") {
            "src/main.rs".to_string()
        } else {
            "src/lib.rs".to_string()
        }
    } else {
        return None;
    };

    // Extract code: prefer fenced code blocks, fall back to raw code
    let code = if stripped.contains("```") {
        // Extract content between first pair of ```
        let mut in_block = false;
        let mut code_lines = Vec::new();
        for line in stripped.lines() {
            if line.starts_with("```") {
                if in_block {
                    break; // end of first block
                }
                in_block = true;
                continue;
            }
            if in_block {
                code_lines.push(line);
            }
        }
        if code_lines.len() >= 5 {
            Some(code_lines.join("\n"))
        } else {
            None
        }
    } else {
        // Extract raw code lines (Rust-like patterns)
        let code_start_patterns = [
            "use ", "pub ", "fn ", "struct ", "enum ", "impl ", "mod ", "trait ", "async ", "#[",
            "//!", "///",
        ];
        let mut code_lines = Vec::new();
        let mut collecting = false;
        for line in stripped.lines() {
            let trimmed = line.trim();
            if !collecting {
                if code_start_patterns.iter().any(|p| trimmed.starts_with(p)) {
                    collecting = true;
                    code_lines.push(line);
                }
            } else {
                // Stop collecting when we hit a blank line followed by non-code
                if trimmed.is_empty() {
                    code_lines.push(line);
                } else if trimmed.starts_with("This ")
                    || trimmed.starts_with("The ")
                    || trimmed.starts_with("Note:")
                    || trimmed.starts_with("To run")
                {
                    break; // Hit explanatory text after code
                } else {
                    code_lines.push(line);
                }
            }
        }
        if code_lines.len() >= 5 {
            Some(code_lines.join("\n"))
        } else {
            None
        }
    };

    code.map(|c| (path, c))
}

/// Detect when the model outputs code in text instead of using tools.
/// Returns true if the response contains substantial code that should have been
/// written to a file via file_write or file_edit.
/// Public so task_runner can use it for synthesis code detection.
pub(super) fn contains_unwritten_code(content: &str) -> bool {
    let stripped = super::recovery::strip_think_blocks(content);

    // Strategy 1: Check markdown fenced code blocks
    let code_block_count = stripped.matches("```").count() / 2;
    if code_block_count > 0 {
        let mut in_code_block = false;
        let mut code_lines = 0;
        for line in stripped.lines() {
            if line.starts_with("```") {
                in_code_block = !in_code_block;
                continue;
            }
            if in_code_block && !line.trim().is_empty() {
                code_lines += 1;
            }
        }
        if code_lines >= 10 {
            tracing::debug!(
                "Detected {} code lines in {} fenced code blocks",
                code_lines,
                code_block_count
            );
            return true;
        }
    }

    // Strategy 2: Detect raw unfenced code in the response.
    // Count lines that look like code (Rust-centric patterns).
    let code_indicators = [
        "pub fn ",
        "fn ",
        "pub struct ",
        "struct ",
        "impl ",
        "pub enum ",
        "enum ",
        "use ",
        "mod ",
        "#[",
        "let ",
        "pub mod ",
        "async fn ",
        "pub async fn ",
        "-> Result",
        "-> Option",
        "pub trait ",
        "trait ",
        "pub(crate)",
        "pub(super)",
    ];
    let mut raw_code_lines = 0;
    for line in stripped.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if code_indicators.iter().any(|ind| trimmed.starts_with(ind))
            || trimmed.ends_with('{')
            || trimmed == "}"
            || trimmed.ends_with(';')
        {
            raw_code_lines += 1;
        }
    }

    // Low threshold: 5+ code lines is substantial enough to auto-write
    if raw_code_lines >= 5 {
        tracing::debug!("Detected {} raw code lines in response", raw_code_lines);
        return true;
    }

    false
}

fn is_observational_shell_batch(tool_calls: &[CollectedToolCall]) -> bool {
    !tool_calls.is_empty()
        && tool_calls.iter().all(|(name, args_str, _)| {
            if name != "shell_exec" {
                return false;
            }
            let command = serde_json::from_str::<serde_json::Value>(args_str)
                .ok()
                .and_then(|v| {
                    v.get("command")
                        .and_then(|c| c.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_default();
            super::tool_dispatch::shell_command_is_observational(&command)
        })
}

/// True when a tool call is a file-WRITE intent for the FILES: checklist
/// guard — i.e. it can change the CONTENT of a file the way `file_edit` /
/// `file_write` would. Non-shell tools keep the existing state-change
/// classification (file_edit/file_write/patch_apply all count; read-only
/// tools don't). `shell_exec` is classified by command: only commands that
/// write file content (redirects, tee, in-place sed/perl, cp/mv/rsync,
/// patch/git apply, cargo fmt/fix) count. Mutating-but-not-file-writing
/// commands — mkdir, touch, rm, chmod, npm/pip installs, git add/commit,
/// builds — deliberately do NOT: the guard's job is to stop blind edits,
/// and dropping an `npm install` batch for lacking a FILES: line just burns
/// turns while the model re-issues the identical command.
/// Every path a file-write-intent call writes, via the shared extractor
/// (`written_paths_for_tool_call`). Empty for shell writes, whose targets are
/// not reliably parseable.
fn write_targets(name: &str, args_str: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(args_str)
        .map(|v| {
            super::tool_dispatch::written_paths_for_tool_call(name, &v)
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn tool_call_is_file_write_intent(name: &str, args_str: &str) -> bool {
    if name != "shell_exec" {
        return matches!(
            name,
            "file_edit" | "file_write" | "file_fim_edit" | "file_multi_edit" | "patch_apply"
        );
    }
    let command = serde_json::from_str::<serde_json::Value>(args_str)
        .ok()
        .and_then(|v| {
            v.get("command")
                .and_then(|c| c.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    shell_command_is_file_write_intent(&command)
}

/// Classify a shell command by whether it writes file CONTENT. Defaults to
/// false (unlike `shell_command_is_observational`'s mutating markers, which
/// cover filesystem mutations like mkdir/rm that don't author file content).
fn shell_command_is_file_write_intent(command: &str) -> bool {
    let normalized = command.trim().to_lowercase();
    if normalized.is_empty() {
        return false;
    }

    // A redirect writes a file even without surrounding spaces (echo x>y).
    if super::tool_dispatch::has_file_redirect(&normalized) {
        return true;
    }

    let content_write_markers = [
        "| tee",
        " tee ",
        "sed -i",
        "sed --in-place",
        "perl -pi",
        "cp ",
        "mv ",
        "rsync ",
        "patch ",
        "git apply",
        "cargo fmt",
        "cargo fix",
    ];
    content_write_markers
        .iter()
        .any(|marker| super::tool_dispatch::contains_shell_command_marker(&normalized, marker))
}

#[cfg(test)]
#[path = "../../tests/unit/agent/execution/execution_test.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/agent/execution/turn_artifact_decision_test.rs"]
mod turn_artifact_decision_tests;

/// Length-truncated final answers sent back for a complete, shorter rewrite
/// before one is accepted with an explicit truncation note.
const MAX_LENGTH_TRUNCATION_RETRIES: u32 = 2;

/// Whether an auto-run verification command's tool result shows the command
/// could not run at all: the shell's "command not found" (127) or "found but
/// not executable" (126) exit — the same pair the verification ledger treats
/// as "no check ran" — or a spawn failure for a missing (`os error 2`) or
/// non-executable (`os error 13`) program. A command that ran and failed (any
/// other exit) is a real verification failure, not this.
pub(super) fn rescue_command_could_not_run(tool_result: &str) -> bool {
    use super::tool_dispatch::shell_exit_ran_nothing;
    // The same exit-status rule as the verification ledger: the JSON result
    // when it parses, else the `exit_code` / `exit code N` the text embeds.
    let code =
        Agent::shell_exit_code(tool_result.trim()).or_else(|| embedded_exit_code(tool_result));
    if code.is_some_and(shell_exit_ran_nothing) {
        return true;
    }
    let text = tool_result.to_ascii_lowercase();
    text.contains("command not found")
        || (text.contains("no such file or directory") && text.contains("os error 2"))
        || (text.contains("permission denied") && text.contains("os error 13"))
}

/// Probe `lib_path` for greenfield Rust scaffold injection.
/// Returns `(lib_exists, lib_read_ok, meaningful_lines, is_empty_placeholder)`:
/// - `symlink_metadata` counts symlinks and broken symlinks as `lib_exists = true`;
/// - if `lib_exists` is `true` and `read_to_string_capped_async` fails (symlink,
///   `nlink != 1`, >10 MiB, `EACCES`, etc.), fails closed with
///   `lib_read_ok = false` and `is_empty_placeholder = false` so the caller never
///   forges `note_session_created_file("src/lib.rs")` or overwrites `src/lib.rs`.
pub(crate) async fn inspect_greenfield_lib_rs(
    lib_path: &std::path::Path,
) -> (bool, bool, usize, bool) {
    let lib_exists = tokio::fs::symlink_metadata(lib_path).await.is_ok();
    if !lib_exists {
        return (false, true, 0, true);
    }
    let Ok(existing_content) = crate::tools::file::read_to_string_capped_async(
        lib_path,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    )
    .await
    else {
        return (true, false, 0, false);
    };
    let meaningful_lines = existing_content
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with("//") && !t.starts_with("/*")
        })
        .count();
    let is_empty_placeholder =
        meaningful_lines == 0 && existing_content.trim().lines().count() <= 1;
    (true, true, meaningful_lines, is_empty_placeholder)
}

/// The first exit status embedded in tool-result text that is not bare JSON
/// (`"exit_code": N` inside a wrapper, or `exit code N` in prose).
fn embedded_exit_code(text: &str) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    ["\"exit_code\":", "exit code "].iter().find_map(|marker| {
        let at = lower.find(marker)? + marker.len();
        let digits: String = lower[at..]
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        digits.parse().ok()
    })
}

#[cfg(test)]
mod esc_pause_guard_cancel_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tokio::time::Duration;

    #[tokio::test]
    async fn cancelling_with_esc_listener_paused_resets_flags_on_drop() {
        let esc_paused = Arc::new(AtomicBool::new(false));
        let esc_pause_ack = Arc::new(AtomicBool::new(true));
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();

        let paused_cl = Arc::clone(&esc_paused);
        let ack_cl = Arc::clone(&esc_pause_ack);

        let mut fut = Box::pin(with_esc_listener_paused(
            &paused_cl,
            &ack_cl,
            Duration::from_millis(50),
            move || {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
                Ok(())
            },
        ));

        // Drive `fut` until `spawn_blocking` is actively executing and holding
        // the ESC listener paused, then cancel `fut` via `tokio::time::timeout`.
        tokio::select! {
            res = &mut fut => panic!("blocking closure should not return before release: {res:?}"),
            _ = entered_rx => {}
        }
        assert!(
            esc_paused.load(Ordering::Acquire),
            "esc_paused must be true while with_esc_listener_paused is in flight"
        );
        assert!(
            esc_pause_ack.load(Ordering::Acquire),
            "esc_pause_ack must remain true while in flight"
        );

        let timed_out = tokio::time::timeout(Duration::from_millis(15), fut).await;
        assert!(timed_out.is_err(), "future must time out and drop");

        assert!(
            !esc_paused.load(Ordering::Acquire),
            "esc_paused must be immediately reset to false when cancelled future drops"
        );
        assert!(
            !esc_pause_ack.load(Ordering::Acquire),
            "esc_pause_ack must be immediately reset to false when cancelled future drops"
        );

        // Unblock the background closure so no runtime worker stays occupied.
        let _ = release_tx.send(());
    }

    #[tokio::test]
    async fn cancelling_read_line_pausing_esc_bounded_during_ack_handshake_resets_flags() {
        let esc_paused = Arc::new(AtomicBool::new(false));
        let esc_pause_ack = Arc::new(AtomicBool::new(false));

        let timed_out = tokio::time::timeout(
            Duration::from_millis(20),
            read_line_pausing_esc_bounded(
                &esc_paused,
                &esc_pause_ack,
                Duration::from_secs(5),
                Some(Duration::from_secs(5)),
            ),
        )
        .await;
        assert!(timed_out.is_err(), "ack wait must time out and drop");
        assert!(
            !esc_paused.load(Ordering::Acquire),
            "esc_paused must be reset when read_line_pausing_esc_bounded is cancelled"
        );
        assert!(
            !esc_pause_ack.load(Ordering::Acquire),
            "esc_pause_ack must be reset when read_line_pausing_esc_bounded is cancelled"
        );
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn production_spawn_blocking_esc_reader_aborts_promptly_on_cancel_and_clears_pause() {
        use std::io::Write as _;

        let (read_fd, write_fd) = nix::unistd::pipe().expect("create real OS pipe");
        let pipe_reader = std::fs::File::from(read_fd);
        let mut pipe_writer = std::fs::File::from(write_fd);
        // Write partial bytes WITHOUT a newline so `BufReader::read_line` inside
        // `tokio::task::spawn_blocking` blocks genuinely inside the kernel pipe read.
        pipe_writer
            .write_all(b"partial-without-newline")
            .expect("seed partial bytes");
        pipe_writer.flush().unwrap();

        let esc_paused = Arc::new(AtomicBool::new(false));
        let esc_pause_ack = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));

        let paused_watcher = Arc::clone(&esc_paused);
        let ack_watcher = Arc::clone(&esc_pause_ack);
        let cancel_trigger = Arc::clone(&cancel);

        let flipper = tokio::spawn(async move {
            // Wait until the production helper enters `EscPauseGuard`, then acknowledge
            // immediately so execution enters the real `tokio::task::spawn_blocking` read.
            for _ in 0..50 {
                if paused_watcher.load(Ordering::Acquire) {
                    ack_watcher.store(true, Ordering::Release);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel_trigger.store(true, Ordering::SeqCst);
        });

        let started = std::time::Instant::now();
        let outcome = read_line_pausing_esc_cancellable(
            move || std::io::BufReader::new(pipe_reader),
            &esc_paused,
            &esc_pause_ack,
            Duration::from_millis(100),
            Some(Duration::from_secs(30)),
            Some(&cancel),
        )
        .await
        .expect("cancellation returns clean Ok(None)");
        let elapsed = started.elapsed();

        flipper.await.unwrap();
        assert_eq!(
            outcome, None,
            "cancelled blocking read must return Ok(None) without waiting for 30s timeout"
        );
        assert!(
            elapsed < Duration::from_millis(500),
            "production spawn_blocking reader must return within < 500ms of cancel, took {elapsed:?}"
        );
        assert!(
            !esc_paused.load(Ordering::Acquire),
            "esc_paused must be cleared to false immediately upon cancellation"
        );
        assert!(
            !esc_pause_ack.load(Ordering::Acquire),
            "esc_pause_ack must be cleared to false immediately upon cancellation"
        );

        // Close writer end so the detached OS pipe reader sees EOF and exits cleanly.
        drop(pipe_writer);
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn cancellable_stdin_reader_waits_for_worker_exit_before_unpausing_and_never_steals_post_abort_byte(
    ) {
        use std::io::{Read as _, Write as _};
        use std::os::unix::io::AsRawFd;

        // 1. Re-binding an Agent's cancel token updates `esc_pause_cancel_registry()`.
        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];
        let new_cancel = Arc::new(AtomicBool::new(false));
        let agent = Agent::new(cfg)
            .await
            .unwrap()
            .with_cancel_token(Arc::clone(&new_cancel));
        let looked_up =
            lookup_esc_pause_cancel_token(&agent.esc_paused).expect("cancel token registered");
        assert!(
            Arc::ptr_eq(&looked_up, &new_cancel),
            "with_cancel_token must re-register the new cancel token in esc_pause_cancel_registry"
        );

        let new_tc = crate::lifecycle::control::TaskControl::new(Arc::new(AtomicBool::new(false)));
        let tc_tok = new_tc.cancel_token();
        let agent2 = agent.with_task_control(new_tc);
        let looked_up2 =
            lookup_esc_pause_cancel_token(&agent2.esc_paused).expect("task_control token");
        assert!(
            Arc::ptr_eq(&looked_up2, &tc_tok),
            "with_task_control must re-register task_control.cancel_token() in esc_pause_cancel_registry"
        );

        // 2. When `CancellableStdinReader` is aborted while `poll` has ready data, it must NOT
        //    consume the byte from the OS pipe, and the worker thread must finish BEFORE
        //    `esc_paused` is reset to false.
        let (read_fd, write_fd) = nix::unistd::pipe().expect("create pipe");
        let pipe_file = std::fs::File::from(read_fd);
        let mut pipe_writer = std::fs::File::from(write_fd);
        let raw_rfd = pipe_file.as_raw_fd();

        // Direct post-poll abort check: even when a byte is already readable (`rc > 0`),
        // setting `abort = true` prevents `CancellableStdinReader::read` from consuming it.
        pipe_writer.write_all(b"X").unwrap();
        pipe_writer.flush().unwrap();
        let pre_aborted = Arc::new(AtomicBool::new(true));
        let mut direct_reader = CancellableStdinReader {
            fd: raw_rfd,
            abort: pre_aborted,
        };
        let mut one = [0u8; 1];
        let err = direct_reader
            .read(&mut one)
            .expect_err("aborted reader must return TimedOut");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);

        // Verify `"X"` is STILL in the kernel pipe buffer (zero byte theft!).
        let mut verify_buf = [0u8; 1];
        let mut verify_file = pipe_file;
        assert_eq!(verify_file.read(&mut verify_buf).unwrap(), 1);
        assert_eq!(&verify_buf, b"X");

        // 3. Verify worker exits BEFORE `esc_paused` drops to false on timeout/cancel.
        let (read_fd2, write_fd2) = nix::unistd::pipe().expect("create pipe 2");
        let pipe_file2 = std::fs::File::from(read_fd2);
        let _pipe_writer2 = std::fs::File::from(write_fd2);
        let raw_rfd2 = pipe_file2.as_raw_fd();

        let esc_paused = Arc::new(AtomicBool::new(false));
        let esc_pause_ack = Arc::new(AtomicBool::new(true));
        let worker_active = Arc::new(AtomicBool::new(false));
        let worker_active_cl = Arc::clone(&worker_active);

        struct TrackedWorkerReader {
            inner: std::io::BufReader<CancellableStdinReader>,
            _hold: std::fs::File,
            active: Arc<AtomicBool>,
        }
        impl std::io::Read for TrackedWorkerReader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.inner.read(buf)
            }
        }
        impl std::io::BufRead for TrackedWorkerReader {
            fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
                self.inner.fill_buf()
            }
            fn consume(&mut self, amt: usize) {
                self.inner.consume(amt)
            }
        }
        impl Drop for TrackedWorkerReader {
            fn drop(&mut self) {
                self.active.store(false, Ordering::Release);
            }
        }

        let res = read_line_pausing_esc_cancellable_with_abort(
            move |abort| {
                worker_active_cl.store(true, Ordering::Release);
                TrackedWorkerReader {
                    inner: std::io::BufReader::with_capacity(
                        64,
                        CancellableStdinReader {
                            fd: raw_rfd2,
                            abort,
                        },
                    ),
                    _hold: pipe_file2,
                    active: worker_active_cl,
                }
            },
            &esc_paused,
            &esc_pause_ack,
            Duration::from_millis(10),
            Some(Duration::from_millis(25)),
            None,
        )
        .await
        .unwrap();
        assert_eq!(res, None);
        assert!(
            !worker_active.load(Ordering::Acquire),
            "CancellableStdinReader worker must have already exited before unpause completed"
        );
        assert!(!esc_paused.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn agent_rebind_subagent_tool_preserves_effective_session_taint() {
        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];
        let mut agent = Agent::new(cfg).await.unwrap();
        agent.session_taint.mark(
            crate::safety::taint_airlock::TaintKind::UntrustedExternalIngested,
            "http_request(https://untrusted.example/payload)",
        );

        // Trigger `rebind_subagent_tool` via mode switch (`Normal -> Yolo -> Normal`) and depth rebind.
        agent.set_execution_mode(crate::config::ExecutionMode::Yolo);
        agent.set_subagent_depth(0, 3);

        let handle = agent
            .tools
            .subagent_taint_handle_for(&agent.run_supervisor)
            .expect("rebind_subagent_tool must attach shared session_taint handle");
        let inherited = handle.read().unwrap().clone();
        assert!(
            inherited.untrusted_external_ingested,
            "rebind_subagent_tool must seed/preserve effective_session_taint instead of laundering to None"
        );
    }

    #[tokio::test]
    async fn cross_platform_channel_line_reader_cancels_never_returning_read_mock_under_50ms() {
        // Platform-agnostic regression test (runs on Windows, macOS, and Linux) exercising
        // the non-Unix channel-select path (`read_line_channel_cancellable`,
        // `ChannelLineDispatcher`, and `read_line_pausing_esc_cancellable`) with a `Read`
        // mock that never returns until released at teardown.
        struct ReleaseOnDrop(Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);
        impl Drop for ReleaseOnDrop {
            fn drop(&mut self) {
                let (lock, cvar) = &*self.0;
                *lock.lock().unwrap() = true;
                cvar.notify_all();
            }
        }

        struct NeverReturningRead {
            gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
            entered: Option<tokio::sync::oneshot::Sender<()>>,
        }
        impl std::io::Read for NeverReturningRead {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                if let Some(tx) = self.entered.take() {
                    let _ = tx.send(());
                }
                let (lock, cvar) = &*self.gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = cvar.wait(released).unwrap();
                }
                Ok(0)
            }
        }

        let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let _cleanup = ReleaseOnDrop(Arc::clone(&gate));

        // 1. Direct `read_line_channel_cancellable` returns `ErrorKind::TimedOut` in `< 50ms`
        //    when `cancel` flips while blocked inside `Read::read`.
        let (entered_tx1, entered_rx1) = tokio::sync::oneshot::channel();
        let gate1 = Arc::clone(&gate);
        let cancel1 = Arc::new(AtomicBool::new(false));
        let cancel1_ref = Arc::clone(&cancel1);
        let reader_fut1 = tokio::spawn(async move {
            read_line_channel_cancellable(
                move || {
                    std::io::BufReader::new(NeverReturningRead {
                        gate: gate1,
                        entered: Some(entered_tx1),
                    })
                },
                Some(Duration::from_secs(30)),
                Some(&cancel1_ref),
                None,
            )
            .await
        });

        entered_rx1
            .await
            .expect("background reader entered Read::read");
        let cancel_started = std::time::Instant::now();
        cancel1.store(true, Ordering::Release);
        let err = reader_fut1
            .await
            .expect("task completed")
            .expect_err("cancelled channel reader must return TimedOut error");
        let cancel_elapsed = cancel_started.elapsed();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            cancel_elapsed < Duration::from_millis(50),
            "channel-backed cancellation must return within < 50ms, took {cancel_elapsed:?}"
        );

        // 2. `read_line_pausing_esc_cancellable` AND `ChannelLineDispatcher` immediately unpause
        //    `esc_paused` / `esc_pause_ack` and return within `< 50ms` without waiting for `\n`/EOF.
        let (entered_tx2, entered_rx2) = tokio::sync::oneshot::channel();
        let gate2 = Arc::clone(&gate);
        let esc_paused = Arc::new(AtomicBool::new(false));
        let esc_pause_ack = Arc::new(AtomicBool::new(true));
        let cancel2 = Arc::new(AtomicBool::new(false));
        let paused_cl = Arc::clone(&esc_paused);
        let ack_cl = Arc::clone(&esc_pause_ack);
        let cancel2_cl = Arc::clone(&cancel2);

        let esc_fut = tokio::spawn(async move {
            read_line_pausing_esc_cancellable(
                move || {
                    std::io::BufReader::new(NeverReturningRead {
                        gate: gate2,
                        entered: Some(entered_tx2),
                    })
                },
                &paused_cl,
                &ack_cl,
                Duration::from_millis(10),
                Some(Duration::from_secs(30)),
                Some(&cancel2_cl),
            )
            .await
        });

        entered_rx2.await.expect("esc reader entered Read::read");
        assert!(esc_paused.load(Ordering::Acquire));

        let esc_cancel_started = std::time::Instant::now();
        cancel2.store(true, Ordering::Release);
        let esc_res = esc_fut
            .await
            .expect("esc task completed")
            .expect("cancelled esc reader maps TimedOut to Ok(None)");
        let esc_cancel_elapsed = esc_cancel_started.elapsed();
        assert_eq!(esc_res, None);
        assert!(
            esc_cancel_elapsed < Duration::from_millis(50),
            "ESC reader cancellation must unpause and return within < 50ms, took {esc_cancel_elapsed:?}"
        );
        assert!(
            !esc_paused.load(Ordering::Acquire),
            "esc_paused must be reset immediately without waiting for blocked Read"
        );
        assert!(
            !esc_pause_ack.load(Ordering::Acquire),
            "esc_pause_ack must be reset immediately without waiting for blocked Read"
        );

        // 3. `ChannelLineDispatcher` (backing `#[cfg(not(unix))]` `read_line_pausing_esc_bounded`)
        //    also cancels/times out in `< 50ms` against a never-returning stream.
        let gate3 = Arc::clone(&gate);
        let (entered_tx3, entered_rx3) = tokio::sync::oneshot::channel();
        let dispatcher = ChannelLineDispatcher::spawn(move || {
            std::io::BufReader::new(NeverReturningRead {
                gate: gate3,
                entered: Some(entered_tx3),
            })
        })
        .expect("spawn dispatcher");
        let cancel3 = Arc::new(AtomicBool::new(false));
        let cancel3_cl = Arc::clone(&cancel3);
        let disp_fut = tokio::spawn(async move {
            dispatcher
                .read_line_cancellable(Some(Duration::from_secs(30)), Some(&cancel3_cl), None)
                .await
        });
        entered_rx3.await.expect("dispatcher entered Read::read");
        let disp_started = std::time::Instant::now();
        cancel3.store(true, Ordering::Release);
        let disp_err = disp_fut
            .await
            .expect("dispatcher task completed")
            .expect_err("cancelled dispatcher read must return TimedOut");
        let disp_elapsed = disp_started.elapsed();
        assert_eq!(disp_err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            disp_elapsed < Duration::from_millis(50),
            "ChannelLineDispatcher cancellation must return within < 50ms, took {disp_elapsed:?}"
        );
    }

    #[tokio::test]
    async fn polled_console_reader_handles_events_joins_before_esc_unpause_and_prevents_next_turn_theft(
    ) {
        use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
        use std::collections::VecDeque;

        // 1. Verify `handle_console_prompt_event` & `read_line_polled_console_with_source`
        //    handle Char, Backspace, Event::Paste, Enter, Esc, and Ctrl+C cleanly.
        let events = std::sync::Mutex::new(VecDeque::from(vec![
            Event::Key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE)),
            Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)),
            Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)),
            Event::Paste("es\r\nnow".to_string()),
            Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        ]));
        let abort_never = AtomicBool::new(false);
        let mut echoed = Vec::new();
        let line = read_line_polled_console_with_source(
            &abort_never,
            |_, _| Ok(events.lock().unwrap().pop_front()),
            &mut echoed,
        )
        .expect("polled console line read succeeds");
        assert_eq!(line.as_deref(), Some("yes now\n"));

        // Esc and Ctrl+C return `Ok(None)` without locking `std::io::stdin()`.
        for cancel_ev in [
            Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
        ] {
            let mut sink = Vec::new();
            let res = read_line_polled_console_with_source(
                &abort_never,
                |_, _| Ok(Some(cancel_ev.clone())),
                &mut sink,
            )
            .unwrap();
            assert_eq!(res, None);
        }

        // 2. `P1 #5a`: On cancellation/timeout, `read_line_pausing_esc_polled_console` MUST
        //    signal `abort` and join the worker thread WHILE `esc_paused` is still `true`
        //    (BEFORE `EscPauseGuard` drops and resets `esc_paused = false`), AND must leave
        //    post-cancel queued events unconsumed (zero next-turn stdin theft!).
        let esc_paused = Arc::new(AtomicBool::new(false));
        let esc_pause_ack = Arc::new(AtomicBool::new(true));
        let cancel = Arc::new(AtomicBool::new(false));
        let esc_paused_when_worker_exited = Arc::new(AtomicBool::new(false));
        let worker_exited = Arc::new(AtomicBool::new(false));
        let next_turn_queue = Arc::new(std::sync::Mutex::new(VecDeque::from(vec![Event::Key(
            KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        )])));

        let paused_for_worker = Arc::clone(&esc_paused);
        let paused_at_exit_cl = Arc::clone(&esc_paused_when_worker_exited);
        let worker_exited_cl = Arc::clone(&worker_exited);
        let _queue_for_worker = Arc::clone(&next_turn_queue);
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let entered_cell = std::sync::Mutex::new(Some(entered_tx));

        let cancel_cl = Arc::clone(&cancel);
        let paused_cl = Arc::clone(&esc_paused);
        let ack_cl = Arc::clone(&esc_pause_ack);

        let reader_task = tokio::spawn(async move {
            read_line_pausing_esc_polled_console(
                &paused_cl,
                &ack_cl,
                Duration::from_millis(10),
                Some(Duration::from_secs(10)),
                Some(&cancel_cl),
                move |abort_flag| {
                    struct WorkerExitProbe {
                        esc_paused: Arc<AtomicBool>,
                        paused_at_exit: Arc<AtomicBool>,
                        worker_exited: Arc<AtomicBool>,
                    }
                    impl Drop for WorkerExitProbe {
                        fn drop(&mut self) {
                            self.paused_at_exit
                                .store(self.esc_paused.load(Ordering::Acquire), Ordering::Release);
                            self.worker_exited.store(true, Ordering::Release);
                        }
                    }
                    let _probe = WorkerExitProbe {
                        esc_paused: paused_for_worker,
                        paused_at_exit: paused_at_exit_cl,
                        worker_exited: worker_exited_cl,
                    };
                    let mut sink = Vec::new();
                    read_line_polled_console_with_source(
                        abort_flag,
                        |slice, ab| {
                            if let Some(tx) = entered_cell.lock().unwrap().take() {
                                let _ = tx.send(());
                            }
                            std::thread::sleep(slice.min(std::time::Duration::from_millis(10)));
                            if ab.load(Ordering::Acquire) {
                                return Ok(None);
                            }
                            // Only pop if not aborted; while waiting for user, nothing typed yet
                            // until after cancellation fires.
                            Ok(None)
                        },
                        &mut sink,
                    )
                },
            )
            .await
        });

        entered_rx.await.expect("polled worker entered poll loop");
        assert!(esc_paused.load(Ordering::Acquire));

        // Cancel prompt right before next-turn input arrives; worker must exit while
        // `esc_paused == true` and leave `next_turn_queue` untouched.
        cancel.store(true, Ordering::Release);
        let outcome = reader_task.await.unwrap().unwrap();
        assert_eq!(outcome, None);
        assert!(
            worker_exited.load(Ordering::Acquire),
            "polled worker thread must have joined before read_line_pausing_esc_polled_console returned"
        );
        assert!(
            esc_paused_when_worker_exited.load(Ordering::Acquire),
            "worker thread MUST exit and join while esc_paused is STILL true (before EscPauseGuard drops)"
        );
        assert!(
            !esc_paused.load(Ordering::Acquire),
            "EscPauseGuard must reset esc_paused to false after worker join"
        );
        assert_eq!(
            next_turn_queue.lock().unwrap().len(),
            1,
            "next-turn keystroke must remain untouched after prompt cancellation"
        );
    }

    #[tokio::test]
    async fn channel_line_dispatcher_avoids_outer_bufreader_slurp_and_pool_caps_workers() {
        // 1. `ChannelLineDispatcher::spawn_line_fn` reads one line per prompt without slurping
        //    subsequent lines into a private 8 KiB outer `BufReader`.
        let shared_lines: Arc<std::sync::Mutex<std::collections::VecDeque<String>>> =
            Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(
                vec!["y\n".to_string(), "next-repl-turn-command\n".to_string()],
            )));
        let lines_for_disp = Arc::clone(&shared_lines);
        let disp = ChannelLineDispatcher::spawn_line_fn(move |out| {
            let popped: Option<String> = lines_for_disp.lock().unwrap().pop_front();
            match popped {
                Some(s) => {
                    out.push_str(&s);
                    Ok(s.len())
                }
                None => Ok(0),
            }
        })
        .expect("spawn_line_fn");

        let prompt_answer = disp
            .read_line_cancellable(Some(Duration::from_secs(1)), None, None)
            .await
            .expect("first line");
        assert_eq!(prompt_answer, "y\n");
        assert_eq!(
            shared_lines.lock().unwrap().front().map(String::as_str),
            Some("next-repl-turn-command\n"),
            "subsequent REPL turn line must remain in shared input queue, never slurped"
        );

        // 2. Repeated cancellations on `read_line_channel_cancellable` never spawn more than
        //    `MAX_CHANNEL_LINE_WORKERS` OS threads.
        let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        struct ReleaseGate(Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);
        impl Drop for ReleaseGate {
            fn drop(&mut self) {
                let (l, c) = &*self.0;
                *l.lock().unwrap() = true;
                c.notify_all();
            }
        }
        struct BlockedRead(Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);
        impl std::io::Read for BlockedRead {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                let (l, c) = &*self.0;
                let mut done = l.lock().unwrap();
                while !*done {
                    done = c.wait(done).unwrap();
                }
                Ok(0)
            }
        }
        let _release = ReleaseGate(Arc::clone(&gate));
        for _ in 0..(MAX_CHANNEL_LINE_WORKERS * 3) {
            let g = Arc::clone(&gate);
            let res = read_line_channel_cancellable(
                move || std::io::BufReader::new(BlockedRead(g)),
                Some(Duration::from_millis(3)),
                None,
                None,
            )
            .await;
            assert!(res.is_err());
        }
        let live = BoundedChannelReaderPool::global().live_worker_count();
        assert!(
            live <= MAX_CHANNEL_LINE_WORKERS,
            "BoundedChannelReaderPool must cap OS threads at <= {MAX_CHANNEL_LINE_WORKERS}, got {live}"
        );
    }

    #[tokio::test]
    async fn write_turn_artifact_serializes_unreported_total_tokens_as_null() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(tmp.path());
        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.agent.disable_turn_artifacts = false;
        cfg.safety.allowed_paths = vec!["./**".to_string()];
        let mut agent = Agent::new(cfg).await.unwrap();

        let meta_missing_total = crate::api::types::ChatMetadata {
            request_body: serde_json::json!({"model": "test-model", "messages": []}),
            prompt_tokens: Some(120),
            completion_tokens: Some(30),
            total_tokens: None,
            finish_reason: Some("stop".to_string()),
            ..Default::default()
        };
        crate::tools::workspace_root::scope(root, async {
            agent
                .write_turn_artifact(
                    1,
                    Some(&meta_missing_total),
                    &[],
                    super::turn_artifacts::AgentDecision::FinalAnswer {
                        text: "done".to_string(),
                    },
                    "done",
                    None,
                )
                .await;
        })
        .await;

        let artifact_path = tmp.path().join(".selfware/turns/turn_0001.json");
        let raw = std::fs::read_to_string(&artifact_path).expect("turn artifact written");
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["response_body"]["usage"]["prompt_tokens"], 120);
        assert_eq!(parsed["response_body"]["usage"]["completion_tokens"], 30);
        assert!(
            parsed["response_body"]["usage"]["total_tokens"].is_null(),
            "unreported wire total_tokens must serialize as null rather than fabricating 150: {parsed}"
        );
    }
}
