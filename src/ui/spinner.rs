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
use crate::ui::animations::{SPINNER_DOTS, SPINNER_LINE};
use crate::ui::theme::{
    is_no_color_enabled, sanitize_for_ascii, strip_ansi_if_no_color, TerminalAccessibilityProfile,
};

/// Pure 7-bit ASCII spinner frames (`["-", "\\", "|", "/"]`).
pub const ASCII_SPINNER_FRAMES: &[&str] = SPINNER_LINE;

/// Select spinner frames for the active [`TerminalAccessibilityProfile`].
pub fn spinner_frames_for_profile(
    profile: &TerminalAccessibilityProfile,
) -> &'static [&'static str] {
    if profile.ascii_only {
        ASCII_SPINNER_FRAMES
    } else {
        SPINNER_DOTS
    }
}

/// True when live `\r` frame-redraw spinner loops are permitted (`!profile.reduced_motion`).
pub const fn should_animate_spinner(profile: &TerminalAccessibilityProfile) -> bool {
    !profile.reduced_motion
}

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
        Ok(term) => !term.is_empty() && !term.eq_ignore_ascii_case("dumb"),
        Err(_) => false, // TERM not set
    }
}

/// Check if color output is allowed.
///
/// Returns `false` if:
/// - `TerminalAccessibilityProfile::detect().no_color` is `true` (`NO_COLOR`, `TERM=dumb`, `--no-color`)
/// - ANSI is not supported (see `supports_ansi()`)
pub fn supports_color() -> bool {
    if std::env::var_os("NO_COLOR").is_some()
        || is_no_color_enabled()
        || TerminalAccessibilityProfile::detect().no_color
    {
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

/// Profile-aware completion marker preserving text contrast tags (`[OK]`, `[INFO]`,
/// `[WARN]`, `[ERR]`) whenever `ascii_only` or `no_color` is active, and emitting
/// zero ANSI sequences when `profile.no_color` is `true`.
pub fn stop_icon_for_profile(kind: StopKind, profile: &TerminalAccessibilityProfile) -> String {
    let (glyph, ansi) = if profile.ascii_only || profile.no_color {
        match kind {
            StopKind::Success => ("[OK]", "32"),
            StopKind::Info => ("[INFO]", "36"),
            StopKind::Warn => ("[WARN]", "33"),
            StopKind::Error => ("[ERR]", "31"),
        }
    } else {
        match kind {
            StopKind::Success => ("\u{2714}", "32"),
            StopKind::Info => ("\u{2139}", "36"),
            StopKind::Warn => ("\u{26A0}", "33"),
            StopKind::Error => ("\u{2715}", "31"),
        }
    };
    if !profile.no_color {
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
    TerminalAccessibilityProfile::detect()
        .columns
        .saturating_sub(2)
        .max(18)
}

/// Format and clamp a spinner line (`  {frame} {msg} ({elapsed:.1}s)`) so it
/// never contains newlines and never exceeds `max_cols` visible display columns.
pub fn fit_spinner_line(frame: &str, msg: &str, elapsed_secs: f64, max_cols: usize) -> String {
    fit_spinner_line_with_ascii(frame, msg, elapsed_secs, max_cols, false, false)
}

/// Format and clamp a spinner line honoring an explicit [`TerminalAccessibilityProfile`].
pub fn fit_spinner_line_for_profile(
    frame: &str,
    msg: &str,
    elapsed_secs: f64,
    profile: &TerminalAccessibilityProfile,
) -> String {
    let max_cols = profile.columns.saturating_sub(2).max(18);
    fit_spinner_line_with_ascii(
        frame,
        msg,
        elapsed_secs,
        max_cols,
        profile.ascii_only,
        profile.no_color,
    )
}

fn fit_spinner_line_with_ascii(
    frame: &str,
    msg: &str,
    elapsed_secs: f64,
    max_cols: usize,
    ascii_only: bool,
    no_color: bool,
) -> String {
    use unicode_width::UnicodeWidthStr;

    let pre_stripped_msg = strip_ansi_if_no_color(msg, no_color);
    let clean_raw = crate::ui::components::frame_safe(&output::live::escape_controls_single_line(
        &pre_stripped_msg,
    ))
    .into_owned();
    // Preserve tool arguments, filenames, and paths byte-for-byte in UTF-8 even under
    // `ascii_only` / `TERM=dumb`; only decorative spinner chrome (`frame`, `ellipsis`)
    // is converted to 7-bit ASCII.
    let clean_msg = strip_ansi_if_no_color(&clean_raw, no_color);

    let stripped_frame = strip_ansi_if_no_color(frame, no_color);
    let clean_frame = if ascii_only {
        sanitize_for_ascii(&stripped_frame)
    } else {
        stripped_frame
    };

    let prefix = format!("  {} ", clean_frame);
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
    let ellipsis = if ascii_only { "..." } else { "…" };
    let ellipsis_cols = ellipsis.len().min(3);
    let ellipsis_disp = if ascii_only { 3 } else { 1 };

    let fitted_msg = if msg_cols <= max_msg_cols {
        clean_msg
    } else if max_msg_cols <= ellipsis_disp {
        let _ = ellipsis_cols;
        crate::ui::components::truncate_to_display_width(ellipsis, max_msg_cols)
    } else {
        let truncated = crate::ui::components::truncate_to_display_width(
            &clean_msg,
            max_msg_cols - ellipsis_disp,
        );
        format!("{}{}", truncated.trim_end(), ellipsis)
    };

    format!("{}{}{}", prefix, fitted_msg, suffix)
}

/// Build a single static start status line for `reduced_motion = true`
/// (zero `\r` carriage-return redraws and zero ANSI CSI sequences when `no_color` is active).
pub fn format_spinner_static_start_line(
    message: &str,
    profile: &TerminalAccessibilityProfile,
) -> String {
    let pre_stripped = strip_ansi_if_no_color(message, profile.no_color);
    let raw = crate::ui::components::frame_safe(&output::live::escape_controls_single_line(
        &pre_stripped,
    ))
    .into_owned();
    // Preserve UTF-8 message/tool args/paths byte-for-byte; only the status marker chrome
    // switches to ASCII `[...]` under `ascii_only` or `no_color`.
    let clean = strip_ansi_if_no_color(&raw, profile.no_color);
    let marker = if profile.ascii_only || profile.no_color {
        "[...]"
    } else {
        "…"
    };
    let max_cols = profile.columns.saturating_sub(2).max(18);
    let prefix = format!("  {marker} ");
    let prefix_cols = crate::ui::components::visible_width(&prefix);
    let msg_cols = unicode_width::UnicodeWidthStr::width(clean.as_str());
    if max_cols <= prefix_cols {
        return crate::ui::components::truncate_to_display_width(
            &format!("{prefix}{clean}"),
            max_cols,
        );
    }
    let max_msg_cols = max_cols - prefix_cols;
    if msg_cols <= max_msg_cols {
        format!("{prefix}{clean}")
    } else {
        let ellipsis = if profile.ascii_only { "..." } else { "…" };
        let ellipsis_disp = if profile.ascii_only { 3 } else { 1 };
        if max_msg_cols <= ellipsis_disp {
            format!(
                "{prefix}{}",
                crate::ui::components::truncate_to_display_width(ellipsis, max_msg_cols)
            )
        } else {
            let truncated = crate::ui::components::truncate_to_display_width(
                &clean,
                max_msg_cols - ellipsis_disp,
            );
            format!("{prefix}{}{ellipsis}", truncated.trim_end())
        }
    }
}

/// Build a final spinner completion line honoring `profile` (`ascii_only` + `no_color`).
pub fn format_spinner_completion_line(
    kind: StopKind,
    message: &str,
    elapsed_secs: f64,
    profile: &TerminalAccessibilityProfile,
) -> String {
    let icon = stop_icon_for_profile(kind, profile);
    format_spinner_completion_with_icon(&icon, message, elapsed_secs, profile)
}

fn format_spinner_completion_with_icon(
    icon: &str,
    message: &str,
    elapsed_secs: f64,
    profile: &TerminalAccessibilityProfile,
) -> String {
    let pre_stripped_msg = strip_ansi_if_no_color(message, profile.no_color);
    let escaped = output::live::escape_controls_single_line(&pre_stripped_msg);
    let safe = crate::ui::components::frame_safe(&escaped);
    // Preserve UTF-8 message/tool args/paths byte-for-byte; only `icon` chrome is ASCII-mapped.
    let clean_msg = strip_ansi_if_no_color(&safe, profile.no_color);
    let stripped_icon = strip_ansi_if_no_color(icon, profile.no_color);
    let clean_icon = if profile.ascii_only {
        sanitize_for_ascii(&stripped_icon)
    } else {
        stripped_icon
    };
    format!("  {} {} ({:.1}s)", clean_icon, clean_msg, elapsed_secs)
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
        // Skip when TUI owns the terminal, in compact mode, non-terminal, or dumb terminal.
        // `should_suppress_output` covers TUI, quiet AND structured output:
        // a spinner frame on a terminal stdout in `--output-format
        // stream-json` would interleave with the JSON events.
        if output::should_suppress_output() || output::is_compact() || !io::stdout().is_terminal() {
            return Self {
                stop_signal: Arc::new(AtomicBool::new(true)),
                message_tx: watch::channel(String::new()).0,
                handle: None,
                start_time: Instant::now(),
            };
        }

        let profile = TerminalAccessibilityProfile::detect();
        if !should_animate_spinner(&profile) || !supports_ansi() {
            // Reduced-motion / dumb-terminal mode: emit a single static start line
            // cleanly without spawning a rapid `\r` carriage-return redraw loop.
            let static_line = format_spinner_static_start_line(message, &profile);
            {
                let _lock = output::OUTPUT_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !output::should_suppress_output() {
                    println!("{static_line}");
                    io::stdout().flush().ok();
                }
            }
            return Self {
                stop_signal: Arc::new(AtomicBool::new(true)),
                message_tx: watch::channel(output::live::escape_controls_single_line(message)).0,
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
            let frames = spinner_frames_for_profile(&profile);
            let mut tick: usize = 0;

            loop {
                if stop.load(Ordering::Acquire) {
                    break;
                }

                let live_profile = TerminalAccessibilityProfile::detect();
                let frame = frames[tick % frames.len()];
                let msg = message_rx.borrow().clone();
                let elapsed = start.elapsed().as_secs_f64();

                // Width-clamped single-line spinner honoring NO_COLOR and ASCII
                let line = fit_spinner_line_for_profile(frame, &msg, elapsed, &live_profile);
                {
                    let _lock = output::OUTPUT_LOCK
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if stop.load(Ordering::Acquire) || output::should_suppress_output() {
                        break;
                    }
                    if live_profile.no_color {
                        let pad = live_profile
                            .columns
                            .saturating_sub(crate::ui::components::visible_width(&line));
                        print!("\r{}{}", line, " ".repeat(pad));
                    } else {
                        print!("\r\x1b[2K{}", line);
                    }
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
        let mut profile = TerminalAccessibilityProfile::detect();
        if !supports_color() {
            profile.no_color = true;
        }
        let icon = stop_icon_for_profile(kind, &profile);
        self.stop_with_icon(&icon, message);
    }

    /// Stop the spinner with a success message.
    ///
    /// Only for an outcome that was actually checked and held (a tool that
    /// succeeded, a verification that ran and passed). Something that did not
    /// run is [`Self::stop_info`] or [`Self::stop_warn`], never a green tick
    /// (AGENTS.md Rule 3).
    pub fn stop_success(self, message: &str) {
        self.stop_as(StopKind::Success, message);
    }

    /// Stop the spinner with a neutral note: nothing applied, nothing claimed.
    pub fn stop_info(self, message: &str) {
        self.stop_as(StopKind::Info, message);
    }

    /// Stop the spinner with a warning: something should have been checked
    /// and was not.
    pub fn stop_warn(self, message: &str) {
        self.stop_as(StopKind::Warn, message);
    }

    /// Stop the spinner with an error message
    pub fn stop_error(self, message: &str) {
        self.stop_as(StopKind::Error, message);
    }

    /// Stop the spinner and print a final line with icon
    fn stop_with_icon(mut self, icon: &str, message: &str) {
        let _lock = output::OUTPUT_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.stop_signal.store(true, Ordering::Release);

        let had_live_loop = if let Some(handle) = self.handle.take() {
            handle.abort();
            true
        } else {
            false
        };

        if !output::should_suppress_output() && !output::is_compact() && io::stdout().is_terminal()
        {
            let mut profile = TerminalAccessibilityProfile::detect();
            if !supports_color() {
                profile.no_color = true;
            }
            let elapsed = self.start_time.elapsed().as_secs_f64();
            let final_line = format_spinner_completion_with_icon(icon, message, elapsed, &profile);
            if had_live_loop && !profile.no_color && !profile.reduced_motion && supports_ansi() {
                print!("\r\x1b[2K");
            } else if had_live_loop {
                print!("\r");
            }
            println!("{final_line}");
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
        // Clear the spinner line on drop only when a live animated loop was active
        // and ANSI escape clearing is permitted.
        let profile = TerminalAccessibilityProfile::detect();
        if (was_running || had_handle)
            && !profile.reduced_motion
            && !profile.no_color
            && supports_ansi()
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

#[cfg(test)]
mod p1_4_spinner_accessibility_tests {
    use super::*;

    #[test]
    fn ascii_profile_uses_ascii_spinner_frames_and_pure_7bit_ascii_completion_markers() {
        let profile = TerminalAccessibilityProfile::for_test(true, true, false, 40);
        let frames = spinner_frames_for_profile(&profile);
        assert_eq!(frames, &["-", "\\", "|", "/"]);
        for frame in frames {
            assert!(frame.is_ascii());
            let line = fit_spinner_line_for_profile(
                frame,
                "Probing hardware -- 4,096 MiB reserve and verifying local cache",
                1.2,
                &profile,
            );
            assert!(
                line.is_ascii(),
                "spinner chrome must be pure ASCII: {line:?}"
            );
            assert!(
                line.contains("..."),
                "truncated ASCII spinner line must use ASCII '...' ellipsis: {line:?}"
            );
            assert!(!line.contains('\x1b'));
            assert!(crate::ui::components::visible_width(&line) <= 38);
        }

        // Even if a Unicode braille frame is passed directly, `ascii_only` maps the frame chrome to ASCII.
        let braille_frame_line =
            fit_spinner_line_for_profile("⠋", "Checking endpoint", 0.4, &profile);
        assert!(braille_frame_line.is_ascii(), "{braille_frame_line:?}");

        assert_eq!(stop_icon_for_profile(StopKind::Success, &profile), "[OK]");
        assert_eq!(stop_icon_for_profile(StopKind::Info, &profile), "[INFO]");
        assert_eq!(stop_icon_for_profile(StopKind::Warn, &profile), "[WARN]");
        assert_eq!(stop_icon_for_profile(StopKind::Error, &profile), "[ERR]");

        for kind in [
            StopKind::Success,
            StopKind::Info,
            StopKind::Warn,
            StopKind::Error,
        ] {
            let done = format_spinner_completion_line(kind, "Verified -- ok", 0.5, &profile);
            assert!(
                done.is_ascii(),
                "completion line chrome must be pure ASCII: {done:?}"
            );
            assert!(!done.contains("\x1b["));
        }
    }

    #[test]
    fn ascii_profile_preserves_utf8_tool_args_and_filenames_byte_for_byte() {
        let ascii_color = TerminalAccessibilityProfile::for_test(false, true, false, 120);
        let ascii_dumb = TerminalAccessibilityProfile::for_test(true, true, true, 120);
        let utf8_tool_msg = "Editing src/café_日本語_Привет.rs (check x ≤ y & λ -> Δ)";

        for profile in [&ascii_color, &ascii_dumb] {
            let live = fit_spinner_line_for_profile("⠋", utf8_tool_msg, 1.5, profile);
            assert!(
                live.contains(utf8_tool_msg),
                "spinner live line must preserve UTF-8 tool args/paths byte-for-byte: {live:?}"
            );
            let live_chrome = live.replace(utf8_tool_msg, "");
            assert!(
                live_chrome.is_ascii(),
                "spinner prefix/frame/suffix chrome must be strictly 7-bit ASCII: {live_chrome:?}"
            );

            let static_start = format_spinner_static_start_line(utf8_tool_msg, profile);
            assert!(
                static_start.starts_with("  [...] "),
                "static start must use ASCII `[...]` chrome: {static_start:?}"
            );
            assert!(
                static_start.contains(utf8_tool_msg),
                "static start line must preserve UTF-8 tool args/paths byte-for-byte: {static_start:?}"
            );

            for (kind, tag) in [
                (StopKind::Success, "[OK]"),
                (StopKind::Info, "[INFO]"),
                (StopKind::Warn, "[WARN]"),
                (StopKind::Error, "[ERR]"),
            ] {
                let done = format_spinner_completion_line(kind, utf8_tool_msg, 2.0, profile);
                assert!(
                    done.contains(tag),
                    "completion line must use ASCII {tag} chrome: {done:?}"
                );
                assert!(
                    done.contains(utf8_tool_msg),
                    "completion line must preserve UTF-8 tool args/paths byte-for-byte: {done:?}"
                );
                let stripped_done = strip_ansi_if_no_color(&done, true).replace(utf8_tool_msg, "");
                assert!(
                    stripped_done.is_ascii(),
                    "completion chrome outside message must be pure 7-bit ASCII: {stripped_done:?}"
                );
            }
        }
    }

    #[test]
    fn no_color_and_reduced_motion_profiles_emit_zero_ansi_and_suppress_redraw_loops() {
        let nc_rm = TerminalAccessibilityProfile::for_test(true, false, true, 50);
        assert!(!should_animate_spinner(&nc_rm));

        let start_line =
            format_spinner_static_start_line("\x1b[32mChecking local GGUF weights\x1b[0m", &nc_rm);
        assert!(!start_line.contains("\x1b["));
        assert!(!start_line.contains('\r'));
        assert!(start_line.contains("[...] Checking local GGUF weights"));

        let ok_line = format_spinner_completion_line(
            StopKind::Success,
            "\x1b[31mAll checks held\x1b[0m",
            1.8,
            &nc_rm,
        );
        let warn_line =
            format_spinner_completion_line(StopKind::Warn, "Skipped optional check", 0.4, &nc_rm);
        let err_line = format_spinner_completion_line(StopKind::Error, "Check failed", 0.9, &nc_rm);

        for (line, expected_tag) in [
            (&ok_line, "[OK]"),
            (&warn_line, "[WARN]"),
            (&err_line, "[ERR]"),
        ] {
            assert!(
                !line.contains("\x1b["),
                "no ANSI CSI allowed under NO_COLOR: {line:?}"
            );
            assert!(
                line.contains(expected_tag),
                "must preserve contrast tag {expected_tag}: {line:?}"
            );
        }
    }
}
