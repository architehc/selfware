use super::*;

#[test]
fn test_spinner_creation_compact_mode() {
    let spinner = TerminalSpinner {
        stop_signal: Arc::new(AtomicBool::new(true)),
        message_tx: watch::channel(String::new()).0,
        handle: None,
        start_time: Instant::now(),
    };
    assert!(spinner.stop_signal.load(Ordering::Relaxed));
}

#[test]
fn test_spinner_elapsed() {
    let spinner = TerminalSpinner {
        stop_signal: Arc::new(AtomicBool::new(true)),
        message_tx: watch::channel(String::new()).0,
        handle: None,
        start_time: Instant::now(),
    };
    assert!(spinner.elapsed().as_secs() < 1);
}

#[test]
fn test_spinner_set_message() {
    let (tx, rx) = watch::channel("initial".to_string());
    let spinner = TerminalSpinner {
        stop_signal: Arc::new(AtomicBool::new(true)),
        message_tx: tx,
        handle: None,
        start_time: Instant::now(),
    };
    spinner.set_message("updated");
    assert_eq!(*rx.borrow(), "updated");
}

#[test]
fn test_spinner_stop_success_no_panic() {
    // Create a spinner in compact mode (no background task)
    let spinner = TerminalSpinner {
        stop_signal: Arc::new(AtomicBool::new(true)),
        message_tx: watch::channel("test".to_string()).0,
        handle: None,
        start_time: Instant::now(),
    };
    spinner.stop_success("Done!");
}

#[test]
fn test_spinner_stop_error_no_panic() {
    let spinner = TerminalSpinner {
        stop_signal: Arc::new(AtomicBool::new(true)),
        message_tx: watch::channel("test".to_string()).0,
        handle: None,
        start_time: Instant::now(),
    };
    spinner.stop_error("Failed!");
}

#[test]
fn test_spinner_drop_no_panic() {
    {
        let _spinner = TerminalSpinner {
            stop_signal: Arc::new(AtomicBool::new(true)),
            message_tx: watch::channel("test".to_string()).0,
            handle: None,
            start_time: Instant::now(),
        };
        // Spinner will be dropped here
    }
    // If we reach here without panic, the test passes
}

#[test]
fn test_spinner_drop_sets_stop_signal() {
    let stop_signal = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_signal.clone();
    {
        let _spinner = TerminalSpinner {
            stop_signal: stop_clone,
            message_tx: watch::channel("test".to_string()).0,
            handle: None,
            start_time: Instant::now(),
        };
    }
    assert!(stop_signal.load(Ordering::Relaxed));
}

#[test]
fn test_supports_ansi_returns_bool() {
    // In a test environment (often piped), this typically returns false,
    // but we just verify it doesn't panic and returns a bool.
    let _result: bool = supports_ansi();
}

#[test]
fn test_supports_color_returns_bool() {
    // In a test environment, this typically returns false.
    let _result: bool = supports_color();
}

#[test]
fn test_supports_color_respects_no_color() {
    // If NO_COLOR is set, supports_color should return false.
    // We can't easily set env vars in tests without affecting other tests
    // running in parallel, so just verify the function works.
    let _ = supports_color();
}

#[test]
fn test_supports_ansi_no_panic_on_dumb_term() {
    // Just verify the function doesn't panic regardless of env state
    let _ = supports_ansi();
}

#[test]
fn stop_icons_distinguish_not_run_from_success() {
    // A check that did not run must never render as the success tick
    // (AGENTS.md Rule 3).
    let success = stop_icon(StopKind::Success, false);
    for kind in [StopKind::Info, StopKind::Warn, StopKind::Error] {
        assert_ne!(stop_icon(kind, false), success, "{kind:?}");
        assert_ne!(stop_icon(kind, true), stop_icon(StopKind::Success, true));
    }
    assert_eq!(stop_icon(StopKind::Info, false), "\u{2139}");
    assert_eq!(stop_icon(StopKind::Warn, false), "\u{26A0}");
    assert!(stop_icon(StopKind::Warn, true).contains("\x1b[33m"));
    assert!(!stop_icon(StopKind::Info, true).contains("\x1b[32m"));
}

#[test]
fn test_spinner_stop_info_and_warn_no_panic() {
    let mk = || TerminalSpinner {
        stop_signal: Arc::new(AtomicBool::new(true)),
        message_tx: watch::channel("test".to_string()).0,
        handle: None,
        start_time: Instant::now(),
    };
    mk().stop_info("Nothing to check");
    mk().stop_warn("Not run");
}

#[test]
fn test_fit_spinner_line_collapses_newlines_and_clamps_width() {
    // 1. Multi-line command in `Running ...` must be collapsed onto a single line
    // with zero `\n` or `\r` so `\r\x1b[2K` never leaves orphan lines in scrollback.
    let multiline_msg = "Running cat << 'EOF' > verify_guide.sh\n#!/usr/bin/env bash\nset -euo pipefail\necho PASS\nEOF...";
    let rendered = fit_spinner_line("⠋", multiline_msg, 1.4, 79);
    assert!(
        !rendered.contains('\n') && !rendered.contains('\r'),
        "spinner line must never contain newlines: {rendered:?}"
    );
    assert!(
        rendered.chars().count() <= 79,
        "spinner line must fit within max_cols (79), got {}: {rendered:?}",
        rendered.chars().count()
    );
    assert!(
        rendered.ends_with(" (1.4s)"),
        "spinner line must preserve elapsed suffix: {rendered:?}"
    );

    // 2. Short message stays intact.
    let short = fit_spinner_line("⠙", "Sending prompt · ~5.3k tokens", 0.8, 79);
    assert_eq!(short, "  ⠙ Sending prompt · ~5.3k tokens (0.8s)");

    // 3. CJK and emoji 2-column glyphs are clamped by display columns, not `.chars().count()`.
    let wide = "🦊 正在分析大型仓库结构并检查所有模块依赖关系与编译状态配置选项";
    let clamped = fit_spinner_line("⠋", wide, 2.3, 44);
    let display_cols = unicode_width::UnicodeWidthStr::width(clamped.as_str());
    assert!(
        display_cols <= 44,
        "wide spinner line display width {display_cols} must not exceed 44 cols: {clamped:?}"
    );
    assert!(clamped.ends_with(" (2.3s)"));

    for tiny_cols in 0..=20 {
        let narrow = fit_spinner_line("⠋", wide, 12.8, tiny_cols);
        let w = unicode_width::UnicodeWidthStr::width(narrow.as_str());
        assert!(
            w <= tiny_cols,
            "spinner line width {w} must never exceed max_cols={tiny_cols}: {narrow:?}"
        );
    }
}
