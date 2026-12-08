//! Live Terminal Spinner
//!
//! An animated spinner that updates on the current terminal line using `\r` + ANSI
//! line clearing, driven by a tokio background task. Shows elapsed time.
//!
//! Terminal capability detection: Respects `TERM=dumb`, unset `TERM`, and the
//! `NO_COLOR` environment variable. When ANSI is not supported, spinner output
//! and color sequences are suppressed.

use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::watch;

use crate::output;
use crate::ui::animations::SPINNER_DOTS;

/// Check if the terminal supports ANSI escape sequences.
///
/// Returns `false` if:
/// - The `TERM` env var is `"dumb"` or unset/empty
/// - Stdout is not a terminal (piped to a file, etc.)
///
/// This does NOT check `NO_COLOR` — use `supports_color()` for that.
pub fn supports_ansi() -> bool {
    if !io::stdout().is_terminal() {
        return false;
    }
    match std::env::var("TERM") {
        Ok(term) => !term.is_empty() && term != "dumb",
        Err(_) => false, // TERM not set
    }
}

/// Check if color output is allowed.
///
/// Returns `false` if:
/// - The `NO_COLOR` env var is set (any value, per <https://no-color.org/>)
/// - ANSI is not supported (see `supports_ansi()`)
pub fn supports_color() -> bool {
    if std::env::var("NO_COLOR").is_ok() {
        return false;
    }
    supports_ansi()
}

/// How a spinner's final line is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopKind {
    /// Checked and held: green check.
    Success,
    /// Neutral: nothing applied, nothing claimed.
    Info,
    /// Something that should have been checked was not.
    Warn,
    /// Failed: red cross.
    Error,
}

/// The icon printed at the start of a spinner's final line.
pub fn stop_icon(kind: StopKind, color: bool) -> String {
    let (glyph, ansi) = match kind {
        StopKind::Success => ("\u{2714}", "32"), // ✔ green
        StopKind::Info => ("\u{2139}", "36"),    // ℹ cyan
        StopKind::Warn => ("\u{26A0}", "33"),    // ⚠ yellow
        StopKind::Error => ("\u{2715}", "31"),   // ✕ red
    };
    if color {
        format!("\x1b[{ansi}m{glyph}\x1b[0m")
    } else {
        glyph.to_string()
    }
}

/// Query current terminal column budget for a single-line live spinner.
/// Leaves a 1-column safety margin so terminals with auto-wrap at the right
/// margin never wrap the spinner onto a second physical row (where `\r\x1b[2K`
/// would only clear the bottom row and leave wrapped lines in scrollback).
pub fn terminal_max_cols() -> usize {
    crossterm::terminal::size()
        .ok()
        .filter(|(w, _)| *w > 0)
        .map(|(w, _)| (w as usize).saturating_sub(2))
        .unwrap_or(78)
        .max(24)
}

/// Format and clamp a spinner line (`  {frame} {msg} ({elapsed:.1}s)`) so it
/// never contains newlines and never exceeds `max_cols` visible display columns.
pub fn fit_spinner_line(frame: &str, msg: &str, elapsed_secs: f64, max_cols: usize) -> String {
    use unicode_width::UnicodeWidthStr;

    let clean_msg =
        crate::ui::components::frame_safe(&output::live::escape_controls_single_line(msg))
            .into_owned();
    let prefix = format!("  {} ", frame);
    let suffix = format!(" ({:.1}s)", elapsed_secs);
    let prefix_cols = crate::ui::components::visible_width(&prefix);
    let suffix_cols = UnicodeWidthStr::width(suffix.as_str());
    let msg_cols = UnicodeWidthStr::width(clean_msg.as_str());

    if max_cols == 0 {
        return String::new();
    }
    if max_cols <= prefix_cols + suffix_cols {
        let raw = format!("{}{}{}", prefix, clean_msg, suffix);
        return crate::ui::components::truncate_to_display_width(&raw, max_cols);
    }

    let max_msg_cols = max_cols.saturating_sub(prefix_cols + suffix_cols);

    let fitted_msg = if msg_cols <= max_msg_cols {
        clean_msg
    } else if max_msg_cols <= 1 {
        "…".to_string()
    } else {
        let truncated =
            crate::ui::components::truncate_to_display_width(&clean_msg, max_msg_cols - 1);
        format!("{}…", truncated.trim_end())
    };

    format!("{}{}{}", prefix, fitted_msg, suffix)
}

/// A terminal spinner that animates on a single line.
///
/// Messages may quote model-authored text (a tool's arguments, a safety
/// verdict about them): they are printed with control characters escaped.
pub struct TerminalSpinner {
    stop_signal: Arc<AtomicBool>,
    message_tx: watch::Sender<String>,
    handle: Option<tokio::task::JoinHandle<()>>,
    start_time: Instant,
}

impl TerminalSpinner {
    /// Start a new spinner with the given message
    pub fn start(message: &str) -> Self {
        // Skip when TUI owns the terminal, in compact mode, non-terminal, or dumb terminal
        // `should_suppress_output` covers TUI, quiet AND structured output:
        // a spinner frame on a terminal stdout in `--output-format
        // stream-json` would interleave with the JSON events.
        if output::should_suppress_output()
            || output::is_compact()
            || !io::stdout().is_terminal()
            || !supports_ansi()
        {
            return Self {
                stop_signal: Arc::new(AtomicBool::new(true)),
                message_tx: watch::channel(String::new()).0,
                handle: None,
                start_time: Instant::now(),
            };
        }

        let stop_signal = Arc::new(AtomicBool::new(false));
        let (message_tx, message_rx) =
            watch::channel(output::live::escape_controls_single_line(message));
        let stop = stop_signal.clone();
        let start = Instant::now();

        let handle = tokio::spawn(async move {
            let frames = SPINNER_DOTS;
            let mut tick: usize = 0;

            loop {
                if stop.load(Ordering::Acquire) {
                    break;
                }

                let frame = frames[tick % frames.len()];
                let msg = message_rx.borrow().clone();
                let elapsed = start.elapsed().as_secs_f64();

                // Clear line and print width-clamped single-line spinner
                let line = fit_spinner_line(frame, &msg, elapsed, terminal_max_cols());
                {
                    let _lock = output::OUTPUT_LOCK
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if stop.load(Ordering::Acquire) || output::should_suppress_output() {
                        break;
                    }
                    print!("\r\x1b[2K{}", line);
                    io::stdout().flush().ok();
                }

                tick += 1;
                tokio::time::sleep(tokio::time::Duration::from_millis(80)).await;
            }
        });

        Self {
            stop_signal,
            message_tx,
            handle: Some(handle),
            start_time: Instant::now(),
        }
    }

    /// Update the spinner message
    pub fn set_message(&self, msg: &str) {
        let _ = self
            .message_tx
            .send(output::live::escape_controls_single_line(msg));
    }

    /// Stop the spinner with the icon for `kind`.
    pub fn stop_as(self, kind: StopKind, message: &str) {
        self.stop_with_icon(&stop_icon(kind, supports_color()), message);
    }

    /// Stop the spinner with a success message.
    ///
    /// Only for an outcome that was actually checked and held (a tool that
    /// succeeded, a verification that ran and passed). Something that did not
    /// run is [`Self::stop_info`] or [`Self::stop_warn`], never a green tick
    /// (AGENTS.md Rule 3).
    pub fn stop_success(self, message: &str) {
        self.stop_with_icon(&stop_icon(StopKind::Success, supports_color()), message);
    }

    /// Stop the spinner with a neutral note: nothing applied, nothing claimed.
    pub fn stop_info(self, message: &str) {
        self.stop_with_icon(&stop_icon(StopKind::Info, supports_color()), message);
    }

    /// Stop the spinner with a warning: something should have been checked
    /// and was not.
    pub fn stop_warn(self, message: &str) {
        self.stop_with_icon(&stop_icon(StopKind::Warn, supports_color()), message);
    }

    /// Stop the spinner with an error message
    pub fn stop_error(self, message: &str) {
        self.stop_with_icon(&stop_icon(StopKind::Error, supports_color()), message);
    }

    /// Stop the spinner and print a final line with icon
    fn stop_with_icon(mut self, icon: &str, message: &str) {
        let _lock = output::OUTPUT_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.stop_signal.store(true, Ordering::Release);

        if let Some(handle) = self.handle.take() {
            handle.abort();
        }

        if !output::should_suppress_output() && !output::is_compact() && io::stdout().is_terminal()
        {
            let elapsed = self.start_time.elapsed().as_secs_f64();
            let escaped = output::live::escape_controls_single_line(message);
            let clean = crate::ui::components::frame_safe(&escaped);
            print!("\r\x1b[2K");
            println!("  {} {} ({:.1}s)", icon, clean, elapsed);
            io::stdout().flush().ok();
        }
    }

    /// Get elapsed time since spinner started
    pub fn elapsed(&self) -> std::time::Duration {
        self.start_time.elapsed()
    }
}

impl Drop for TerminalSpinner {
    fn drop(&mut self) {
        let _lock = output::OUTPUT_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let was_running = !self.stop_signal.swap(true, Ordering::AcqRel);
        let had_handle = if let Some(handle) = self.handle.take() {
            handle.abort();
            true
        } else {
            false
        };
        // Clear the spinner line on drop only when the spinner had not already
        // been stopped cleanly via stop_with_icon.
        if (was_running || had_handle)
            && !output::should_suppress_output()
            && !output::is_compact()
            && io::stdout().is_terminal()
        {
            print!("\r\x1b[2K");
            io::stdout().flush().ok();
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ui/spinner/spinner_test.rs"]
mod tests;
