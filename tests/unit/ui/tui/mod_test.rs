use super::*;

#[test]
fn wrap_chat_message_splits_embedded_newlines() {
    // A multi-line message (e.g. /help) must render as SEPARATE rows, not a
    // single run-on paragraph. Three logical lines -> at least three rows,
    // and no rendered row may contain a literal '\n'.
    let content = "Commands:\n/help - show help\n/quit - exit";
    let lines = wrap_chat_message_lines("> ", content, 80);
    assert_eq!(lines.len(), 3, "expected 3 rows, got {:?}", lines);
    assert!(lines.iter().all(|l| !l.contains('\n')));
    assert_eq!(lines[0], "> Commands:");
    // Continuation logical lines are indented to the prefix width (2).
    assert_eq!(lines[1], "  /help - show help");
    assert_eq!(lines[2], "  /quit - exit");
}

#[test]
fn wrap_chat_message_preserves_blank_lines() {
    let lines = wrap_chat_message_lines("> ", "a\n\nb", 80);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], "> a");
    assert_eq!(lines[1], "  "); // blank line keeps indent
    assert_eq!(lines[2], "  b");
}

#[test]
fn wrap_chat_message_wraps_long_logical_line() {
    // A single logical line longer than the pane wraps onto continuation
    // rows indented to the prefix width.
    let lines = wrap_chat_message_lines("> ", "abcdefghij", 6);
    assert!(lines.len() > 1, "long line should wrap: {:?}", lines);
    assert_eq!(lines[0], "> abcd"); // width 6, prefix 2 -> 4 chars
    assert!(lines[1].starts_with("  ")); // continuation indented
}

#[test]
fn render_pause_indicator_does_not_panic_on_tiny_terminals() {
    use ratatui::backend::TestBackend;

    // Regression: terminals < 20 wide / < 5 tall used to panic on u16
    // subtract-overflow inside render_pause_indicator, killing the
    // default no-subcommand TUI mid-session.
    for (w, h) in [
        (0u16, 0u16),
        (1, 1),
        (10, 4),
        (19, 3),
        (5, 2),
        (20, 5),
        (3, 10),
    ] {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                render_pause_indicator(frame, area);
            })
            .unwrap_or_else(|e| panic!("render failed on {}x{}: {}", w, h, e));
    }
}

#[test]
fn render_pause_indicator_stays_in_bounds_on_normal_terminal() {
    use ratatui::backend::TestBackend;

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            let area = frame.area();
            render_pause_indicator(frame, area);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            text.push_str(buffer[(x, y)].symbol());
        }
    }
    assert!(
        text.contains("DISPLAY PAUSED"),
        "pause label should render on a normal terminal:\n{}",
        text
    );
}

#[test]
fn oversized_message_renders_its_tail_not_a_blank_pane() {
    use ratatui::backend::TestBackend;

    // 30 logical lines in a ~10-row message area: wrapped height far
    // exceeds the pane height. ratatui's List stops at the first item
    // that does not fit, so a single multi-row ListItem rendered NOTHING
    // — the chat pane went blank (e.g. for /help output).
    let backend = TestBackend::new(40, 15);
    let mut terminal = Terminal::new(backend).unwrap();
    let mut app = App::new("test-model");
    let content = (1..=30)
        .map(|i| format!("line{:02}", i))
        .collect::<Vec<_>>()
        .join("\n");
    app.add_system_message(&content);

    terminal
        .draw(|frame| render_chat_pane(frame, Rect::new(0, 0, 40, 15), &app, true))
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            text.push_str(buffer[(x, y)].symbol());
        }
    }

    // The pane must not be blank, and the TAIL of the oversized message
    // must be visible.
    assert!(
        text.contains("line30"),
        "tail row of oversized message missing:\n{}",
        text
    );
    assert!(
        text.contains("line21"),
        "late rows of oversized message missing:\n{}",
        text
    );
}

#[test]
fn test_palette_default_colors() {
    // Verify default amber theme colors are defined correctly
    assert_eq!(TuiPalette::AMBER, Color::Rgb(212, 163, 115));
    assert_eq!(TuiPalette::GARDEN_GREEN, Color::Rgb(96, 108, 56));
}

#[test]
fn test_palette_styles() {
    let title = TuiPalette::title_style();
    assert!(title.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn test_palette_theme_integration() {
    use crate::ui::theme::{set_theme, ThemeId};
    let _out = crate::test_support::OutputStateGuard::hold();

    // Test with Amber theme
    set_theme(ThemeId::Amber);
    let primary = TuiPalette::primary();
    assert_eq!(primary, Color::Rgb(212, 163, 115)); // Amber primary

    // Test with Ocean theme
    set_theme(ThemeId::Ocean);
    let primary = TuiPalette::primary();
    assert_eq!(primary, Color::Rgb(100, 149, 237)); // Ocean primary (Cornflower blue)

    // Test success style respects theme
    set_theme(ThemeId::HighContrast);
    let success = TuiPalette::success();
    assert_eq!(success, Color::Rgb(0, 255, 0)); // High contrast lime green

    // Reset to default
    set_theme(ThemeId::Amber);
}

#[test]
fn test_standard_layout() {
    let area = Rect::new(0, 0, 100, 50);
    let layout = standard_layout(area);
    assert_eq!(layout.len(), 3);
    assert_eq!(layout[0].height, 3); // Header
    assert_eq!(layout[2].height, 1); // Status bar
}

#[test]
fn test_split_layout() {
    let area = Rect::new(0, 0, 100, 50);
    let (left, right) = split_layout(area, 30);
    assert_eq!(left.width, 30);
    assert_eq!(right.width, 70);
}

#[test]
fn test_split_layout_50_50() {
    let area = Rect::new(0, 0, 100, 50);
    let (left, right) = split_layout(area, 50);
    assert_eq!(left.width, 50);
    assert_eq!(right.width, 50);
}

#[test]
fn test_split_layout_extreme_left() {
    let area = Rect::new(0, 0, 100, 50);
    let (left, right) = split_layout(area, 90);
    assert_eq!(left.width, 90);
    assert_eq!(right.width, 10);
}

#[test]
fn test_standard_layout_small_area() {
    let area = Rect::new(0, 0, 50, 20);
    let layout = standard_layout(area);
    assert_eq!(layout.len(), 3);
    assert_eq!(layout[0].height, 3);
    assert_eq!(layout[2].height, 1);
}

#[test]
fn test_palette_accent_colors() {
    assert_eq!(TuiPalette::RUST, Color::Rgb(139, 69, 19));
    assert_eq!(TuiPalette::COPPER, Color::Rgb(184, 115, 51));
    assert_eq!(TuiPalette::SAGE, Color::Rgb(143, 151, 121));
    assert_eq!(TuiPalette::STONE, Color::Rgb(128, 128, 128));
}

#[test]
fn test_palette_status_colors() {
    assert_eq!(TuiPalette::BLOOM, Color::Rgb(144, 190, 109));
    assert_eq!(TuiPalette::WILT, Color::Rgb(188, 108, 37));
    assert_eq!(TuiPalette::FROST, Color::Rgb(100, 100, 120));
}

#[test]
fn test_palette_selected_style() {
    let style = TuiPalette::selected_style();
    assert!(style.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn test_palette_success_style() {
    let style = TuiPalette::success_style();
    // Style should have a foreground color set
    assert!(style.fg.is_some());
}

#[test]
fn test_palette_warning_style() {
    let style = TuiPalette::warning_style();
    assert!(style.fg.is_some());
}

#[test]
fn test_palette_error_style() {
    let style = TuiPalette::error_style();
    assert!(style.fg.is_some());
}

#[test]
fn test_palette_muted_style() {
    let style = TuiPalette::muted_style();
    assert!(style.fg.is_some());
}

#[test]
fn test_palette_path_style() {
    let style = TuiPalette::path_style();
    assert!(style.fg.is_some());
    assert!(style.add_modifier.contains(Modifier::ITALIC));
}

#[test]
fn test_palette_border_style() {
    let style = TuiPalette::border_style();
    assert!(style.fg.is_some());
}

#[test]
fn test_palette_ink_parchment() {
    assert_eq!(TuiPalette::INK, Color::Rgb(40, 54, 24));
    assert_eq!(TuiPalette::PARCHMENT, Color::Rgb(254, 250, 224));
}

#[test]
fn test_palette_soil_brown() {
    assert_eq!(TuiPalette::SOIL_BROWN, Color::Rgb(188, 108, 37));
}

#[test]
fn test_is_quit_q() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let event = Event::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
    assert!(is_quit(&event));
}

#[test]
fn test_is_quit_ctrl_c() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let event = Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(is_quit(&event));
}

#[test]
fn test_is_quit_other_key() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let event = Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert!(!is_quit(&event));
}

#[test]
fn test_is_key_match() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let event = Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(is_key(&event, KeyCode::Enter, KeyModifiers::NONE));
}

#[test]
fn test_is_key_no_match_code() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let event = Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!is_key(&event, KeyCode::Esc, KeyModifiers::NONE));
}

#[test]
fn test_is_key_no_match_modifiers() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let event = Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
    assert!(!is_key(&event, KeyCode::Char('a'), KeyModifiers::CONTROL));
}

#[test]
fn test_is_key_with_ctrl() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let event = Event::Key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
    assert!(is_key(&event, KeyCode::Char('p'), KeyModifiers::CONTROL));
}

#[test]
fn test_standard_layout_large_area() {
    let area = Rect::new(0, 0, 200, 100);
    let layout = standard_layout(area);
    assert_eq!(layout.len(), 3);
    // Main content should get most space
    assert!(layout[1].height > layout[0].height);
    assert!(layout[1].height > layout[2].height);
}

#[test]
fn test_split_layout_preserves_y() {
    let area = Rect::new(10, 20, 100, 50);
    let (left, right) = split_layout(area, 30);
    assert_eq!(left.y, 20);
    assert_eq!(right.y, 20);
}

#[test]
fn test_palette_primary() {
    let primary = TuiPalette::primary();
    // Should return a valid RGB color
    assert!(matches!(primary, Color::Rgb(_, _, _)));
}

#[test]
fn test_palette_accent() {
    let accent = TuiPalette::accent();
    assert!(matches!(accent, Color::Rgb(_, _, _)));
}

#[test]
fn test_palette_tool() {
    let tool = TuiPalette::tool();
    assert!(matches!(tool, Color::Rgb(_, _, _)));
}

#[test]
fn test_palette_path() {
    let path = TuiPalette::path();
    assert!(matches!(path, Color::Rgb(_, _, _)));
}

#[test]
fn test_create_event_channel() {
    let (tx, rx) = create_event_channel();
    // Should be able to send and receive
    tx.send(TuiEvent::Log {
        level: LogLevel::Info,
        message: "test".to_string(),
    })
    .unwrap();
    let event = rx.recv().unwrap();
    if let TuiEvent::Log { level, message } = event {
        assert_eq!(message, "test");
        assert!(matches!(level, LogLevel::Info));
    } else {
        panic!("Wrong event type");
    }
}

#[test]
fn test_signal_received_default_false() {
    // Signal should not have been received at test startup
    // (We cannot truly guarantee this in a shared test process,
    // but it should be false by default.)
    // Just verify the function doesn't panic.
    let _ = signal_received();
}

#[test]
fn test_restore_terminal_state_no_panic() {
    // restore_terminal_state should not panic even if terminal
    // is not in raw mode (all operations are best-effort).
    restore_terminal_state();
}

#[test]
fn parse_step_status_reads_the_step_number_only() {
    assert_eq!(parse_step_status("Step 2"), Some(2));
    // Legacy "N/M": M was the iteration cap, never shown as a total.
    assert_eq!(parse_step_status("Step 2/400"), Some(2));
    assert_eq!(parse_step_status("Step 3 failed: boom"), None);
    assert_eq!(parse_step_status("Planning"), None);
}

#[test]
fn permission_keys_map_only_to_offered_answers() {
    use crate::safety::confirm_view::{PermissionAnswer, PermissionPrompt, RiskTag};
    let mut prompt = PermissionPrompt {
        tool_name: "shell_exec".to_string(),
        risk: RiskTag::RunsCommand,
        reason: None,
        body: vec![],
        allow_always: true,
        shell_rule: Some("commands starting with `cargo test`".to_string()),
        full_view: None,
    };
    assert_eq!(
        permission_key_answer(&prompt, KeyCode::Char('y')),
        Some(PermissionAnswer::Once)
    );
    assert_eq!(
        permission_key_answer(&prompt, KeyCode::Char('a')),
        Some(PermissionAnswer::AlwaysTool)
    );
    assert_eq!(
        permission_key_answer(&prompt, KeyCode::Char('!')),
        Some(PermissionAnswer::EnableYolo)
    );
    assert_eq!(
        permission_key_answer(&prompt, KeyCode::Char('p')),
        Some(PermissionAnswer::ShellRule)
    );
    for key in [KeyCode::Char('n'), KeyCode::Esc, KeyCode::Enter] {
        assert_eq!(
            permission_key_answer(&prompt, key),
            Some(PermissionAnswer::Deny)
        );
    }
    assert_eq!(permission_key_answer(&prompt, KeyCode::Char('x')), None);

    // Un-offered standing answers keep the modal open — never a silent yes.
    prompt.allow_always = false;
    prompt.shell_rule = None;
    assert_eq!(permission_key_answer(&prompt, KeyCode::Char('a')), None);
    assert_eq!(permission_key_answer(&prompt, KeyCode::Char('!')), None);
    assert_eq!(permission_key_answer(&prompt, KeyCode::Char('p')), None);
}

// ── chat pane order (0.9.1: newest-first put tool events above the question) ──

#[test]
fn chat_rows_are_chronological_with_newest_at_the_bottom() {
    let entries = vec![
        ("You ".to_string(), "question".to_string(), 0u8),
        ("🔧 ".to_string(), "[file_read] started".to_string(), 1u8),
        ("🦊 ".to_string(), "answer".to_string(), 2u8),
    ];
    let rows = chat_rows_chronological(&entries, 40, 10);
    let texts: Vec<&str> = rows.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(texts.len(), 3);
    assert!(texts[0].contains("question"), "{texts:?}");
    assert!(texts[2].contains("answer"), "{texts:?}");
}

#[test]
fn chat_rows_keep_the_newest_when_the_pane_is_full() {
    let entries: Vec<(String, String, u8)> = (0..20)
        .map(|i| ("> ".to_string(), format!("msg {i}"), 0u8))
        .collect();
    let rows = chat_rows_chronological(&entries, 40, 5);
    let texts: Vec<&str> = rows.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(texts.len(), 5);
    assert!(
        texts[0].contains("msg 15") && texts[4].contains("msg 19"),
        "{texts:?}"
    );
}

#[test]
fn run_outcome_lands_in_the_chat_as_a_system_note() {
    let mut app = App::new("m");
    let mut pending = None;
    apply_agent_event(
        &mut app,
        &mut pending,
        &TuiEvent::RunOutcome {
            summary: "⚠️ Task failed (TIMEOUT)\n── Run summary ──".to_string(),
        },
    );
    let last = app.messages.last().expect("outcome message");
    assert!(last.content.contains("Run summary"));
}

#[test]
fn permission_v_pages_the_full_diff_and_never_answers() {
    use crate::safety::confirm_view::{
        ConfirmLine, FullDiffView, LineKind, PermissionPrompt, RiskTag,
    };
    let lines: Vec<ConfirmLine> = (0..30)
        .map(|i| ConfirmLine {
            kind: LineKind::Added,
            text: format!("+{i}"),
        })
        .collect();
    let mut prompt = PermissionPrompt {
        tool_name: "file_edit".to_string(),
        risk: RiskTag::WritesWorkspace,
        reason: None,
        body: vec![],
        allow_always: true,
        shell_rule: None,
        full_view: Some(FullDiffView::new(lines)),
    };
    // `v` is never an answer.
    assert_eq!(permission_key_answer(&prompt, KeyCode::Char('v')), None);
    // It opens the view; the modal stays open with no decision.
    assert!(permission_view_key(&mut prompt, KeyCode::Char('v')));
    assert!(prompt.full_view.as_ref().unwrap().open);
    assert!(permission_view_key(&mut prompt, KeyCode::PageDown));
    assert!(permission_view_key(&mut prompt, KeyCode::Down));
    assert_eq!(prompt.full_view.as_ref().unwrap().scroll, 11);
    assert!(permission_view_key(&mut prompt, KeyCode::End));
    assert_eq!(prompt.full_view.as_ref().unwrap().scroll, 29);
    // Esc closes the view (not a deny) while it is open …
    assert!(permission_view_key(&mut prompt, KeyCode::Esc));
    assert!(!prompt.full_view.as_ref().unwrap().open);
    // … and denies again once it is closed.
    assert!(!permission_view_key(&mut prompt, KeyCode::Esc));
    assert_eq!(
        permission_key_answer(&prompt, KeyCode::Esc),
        Some(crate::safety::confirm_view::PermissionAnswer::Deny)
    );
    // y/n still answer while the view is open.
    permission_view_key(&mut prompt, KeyCode::Char('v'));
    assert!(!permission_view_key(&mut prompt, KeyCode::Char('y')));
    assert!(!permission_view_key(&mut prompt, KeyCode::Char('n')));

    // Without a full diff `v` does nothing at all.
    prompt.full_view = None;
    assert!(!permission_view_key(&mut prompt, KeyCode::Char('v')));
    assert_eq!(permission_key_answer(&prompt, KeyCode::Char('v')), None);
}

#[test]
fn windows_key_release_events_are_ignored_by_is_key_and_evaluate_quit_key() {
    use crossterm::event::{KeyEvent, KeyEventKind};

    let press_q =
        KeyEvent::new_with_kind(KeyCode::Char('q'), KeyModifiers::NONE, KeyEventKind::Press);
    let release_q = KeyEvent::new_with_kind(
        KeyCode::Char('q'),
        KeyModifiers::NONE,
        KeyEventKind::Release,
    );
    assert!(is_key(
        &Event::Key(press_q),
        KeyCode::Char('q'),
        KeyModifiers::NONE
    ));
    assert!(!is_key(
        &Event::Key(release_q),
        KeyCode::Char('q'),
        KeyModifiers::NONE
    ));

    // A single 'q' tap on Windows (Press followed immediately by Release) must
    // only arm quit, never immediately quit on the Release event.
    let mut armed_at = None;
    assert!(matches!(
        evaluate_quit_key(&press_q, true, &mut armed_at),
        QuitDecision::Armed
    ));
    assert!(armed_at.is_some());
    assert!(matches!(
        evaluate_quit_key(&release_q, true, &mut armed_at),
        QuitDecision::None
    ));
    assert!(
        armed_at.is_some(),
        "key release must not clear or consume the armed quit state"
    );
}

#[test]
fn forgiving_slash_commands_resolve_typos_and_aliases() {
    assert_eq!(
        resolve_forgiving_slash_command("/halp"),
        ("/help", Some("/help"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/stauts"),
        ("/status", Some("/status"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/yol"),
        ("/yolo", Some("/yolo"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/rb"),
        ("/rollback", Some("/rollback"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/nudge"),
        ("/unstuck", Some("/unstuck"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/docker"),
        ("/sandbox", Some("/sandbox"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/que"),
        ("/queue", Some("/queue"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/ram"),
        ("/memory", Some("/memory"))
    );
    assert_eq!(resolve_forgiving_slash_command("/help"), ("/help", None));
}

#[test]
fn permission_modal_exclamation_enables_yolo_for_session() {
    use crate::safety::confirm_view::{PermissionAnswer, PermissionPrompt, RiskTag};
    let prompt = PermissionPrompt {
        tool_name: "shell_exec".to_string(),
        risk: RiskTag::WritesWorkspace,
        reason: None,
        body: vec![],
        allow_always: true,
        shell_rule: None,
        full_view: None,
    };
    assert_eq!(
        permission_key_answer(&prompt, KeyCode::Char('!')),
        Some(PermissionAnswer::EnableYolo)
    );
}

#[test]
fn task_control_queues_drops_and_drains_live_messages_and_toggles_sandbox() {
    struct ResetSandboxGuard;
    impl Drop for ResetSandboxGuard {
        fn drop(&mut self) {
            crate::tools::shell_exec::set_container_sandbox_enabled(false);
        }
    }
    let _state_lock = crate::test_support::CwdGuard::hold();
    let _reset_sb = ResetSandboxGuard;

    let control = crate::lifecycle::control::TaskControl::new(std::sync::Arc::new(
        std::sync::atomic::AtomicBool::new(false),
    ));
    assert_eq!(control.queued_message_count(), 0);
    assert!(!control.is_sandbox_enabled());

    control.set_sandbox_enabled(true);
    assert!(control.is_sandbox_enabled());
    control.set_sandbox_enabled(false);
    assert!(!control.is_sandbox_enabled());

    assert_eq!(control.enqueue_user_message("first request"), 1);
    assert_eq!(control.enqueue_user_message("second request"), 2);
    assert_eq!(control.enqueue_user_message("   "), 2);
    assert_eq!(
        control.list_queued_messages(),
        vec!["first request".to_string(), "second request".to_string()]
    );

    assert_eq!(
        control.drop_queued_message(0).as_deref(),
        Some("first request")
    );
    assert_eq!(control.queued_message_count(), 1);

    let drained = control.take_queued_messages();
    assert_eq!(drained, vec!["second request".to_string()]);
    assert_eq!(control.queued_message_count(), 0);
}

#[test]
fn dashboard_state_defaults_to_yolo_and_refreshes_memory_footprint() {
    let mut state = DashboardState::default();
    assert_eq!(state.execution_mode, crate::config::ExecutionMode::Yolo);
    state.refresh_memory_stats();
    assert!(
        state.system_mem_total_gb > 0.0,
        "system total RAM should be measured"
    );
}

#[test]
fn call_time_cap_abort_alert_sequence_never_freezes_tui_or_locks_input() {
    use crate::safety::confirm_view::{PermissionPrompt, RiskTag};
    use ratatui::backend::TestBackend;

    let mut app = App::new("qwen3.8-27b");
    let mut dashboard = DashboardState::default();
    let mut pending_permission = Some(PermissionPrompt {
        tool_name: "shell_exec".to_string(),
        risk: RiskTag::RunsCommand,
        reason: None,
        body: vec![],
        allow_always: true,
        shell_rule: None,
        full_view: None,
    });

    // Simulate an active multi-step autonomous run that hits CALL_TIME_CAP.
    let events = vec![
        TuiEvent::AgentStarted,
        TuiEvent::StatusUpdate {
            message: "Step 1".to_string(),
        },
        TuiEvent::ToolStarted {
            name: "shell_exec".to_string(),
        },
        TuiEvent::AssistantDelta {
            text: "Investigating workspace...".to_string(),
        },
        TuiEvent::AgentError {
            message:
                "Step 1 failed: Single model call exceeded agent.max_call_secs=1200s (elapsed 1200s)"
                    .to_string(),
        },
        // Even if a late/out-of-order Step status arrived before RunOutcome,
        // RunOutcome must leave the TUI in Chatting with progress cleared.
        TuiEvent::StatusUpdate {
            message: "Step 1".to_string(),
        },
        TuiEvent::RunOutcome {
            summary: "⚠️ Task aborted (CALL_TIME_CAP): Single model call exceeded agent.max_call_secs=1200s (elapsed 1200s)\n  hint: raise agent.max_call_secs in selfware.toml\n── Run summary ──\n  outcome: failed (CALL_TIME_CAP)".to_string(),
        },
    ];

    for ev in events {
        apply_agent_event(&mut app, &mut pending_permission, &ev);
        dashboard.process_event(ev);
    }

    // 1. State must be Chatting, with no dangling progress, permission modal, or active tools.
    assert_eq!(app.state, AppState::Chatting);
    assert!(app.task_progress.is_none());
    assert!(pending_permission.is_none());
    assert!(dashboard.active_tools.is_empty());
    assert!(
        dashboard.status_message.contains("CALL_TIME_CAP"),
        "dashboard status should surface CALL_TIME_CAP: {}",
        dashboard.status_message
    );

    // 2. Render the chat pane to verify the alert is visible and rendering never panics.
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| render_chat_pane(frame, Rect::new(0, 0, 100, 30), &app, true))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let mut rendered = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            rendered.push_str(buffer[(x, y)].symbol());
        }
    }
    assert!(
        rendered.contains("CALL_TIME_CAP"),
        "rendered chat pane must display the CALL_TIME_CAP alert:\n{rendered}"
    );

    // 3. Pressing Esc after the alert must NEVER lock out keyboard typing, paste, or Enter.
    app.on_escape();
    assert!(
        app.is_input_editable(),
        "input must remain editable even after Esc"
    );
    for ch in "continue".chars() {
        app.on_char(ch);
    }
    assert_eq!(app.state, AppState::Chatting);
    assert_eq!(app.input, "continue");
    app.on_paste(" workflow");
    assert_eq!(app.input, "continue workflow");
    assert_eq!(app.on_enter().as_deref(), Some("continue workflow"));
    assert!(app.input.is_empty());
}

#[test]
fn phi_fox_meta_agent_slash_aliases_and_cross_env_helpers_work() {
    assert_eq!(
        resolve_forgiving_slash_command("/fox"),
        ("/phi", Some("/phi"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/meta"),
        ("/phi", Some("/phi"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/phi-fox"),
        ("/phi", Some("/phi"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/ep"),
        ("/endpoint", Some("/endpoint"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/scout"),
        ("/endpoint", Some("/endpoint"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/gemma"),
        ("/endpoint", Some("/endpoint"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/failover"),
        ("/endpoint", Some("/endpoint"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/tricks"),
        ("/tips", Some("/tips"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/guide"),
        ("/tips", Some("/tips"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/tree"),
        ("/garden", Some("/garden"))
    );

    let full_tips = App::format_tips_guide("");
    assert!(full_tips.contains("Tips & Tricks Playbook"));
    assert!(full_tips.contains("Interactive Garden View"));
    assert!(full_tips.contains("FunctionGemma"));
    let garden_tips = App::format_tips_guide("garden");
    assert!(garden_tips.contains("Garden View Tips & Tricks"));
    assert!(garden_tips.contains("Ctrl+G"));

    assert!(crate::agent::Agent::is_phi_meta_agent_task(
        "You are Phi Fox, the visual screen-reading and multi-terminal meta-agent."
    ));
    assert!(crate::agent::Agent::is_phi_meta_agent_task(
        "Use screen_capture and pty_shell to inspect terminals"
    ));
    assert!(!crate::agent::Agent::is_phi_meta_agent_task(
        "Rename variable foo to bar in src/lib.rs"
    ));

    // Windows drive-letter volume mounts in container validation
    assert!(crate::tools::container::validate_volume_spec(
        r"C:\Users\ivo\project:/workspace:ro"
    ));
    assert!(!crate::tools::container::validate_volume_spec(
        r"C:\Users\ivo\..\secrets:/workspace"
    ));
}

#[test]
fn deep_test_every_element_of_tui_space_windows_garden_and_disk_hygiene() {
    use crate::safety::confirm_view::{PermissionPrompt, RiskTag};
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::backend::TestBackend;
    use std::sync::{Arc, Mutex};

    // 1. Verify disk space hygiene before & during test using a bounded tempdir
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("src")).unwrap();
    std::fs::write(
        tmp.path().join("src").join("main.rs"),
        "fn main() {\n    println!(\"hello garden\");\n}\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("deploy.ps1"),
        "Write-Host 'Windows PowerShell script'\n",
    )
    .unwrap();

    let free_mb = crate::boot::detect_available_disk_mb(tmp.path());
    assert!(
        free_mb > 100,
        "workspace filesystem must have available disk space (measured {free_mb} MB)"
    );

    // 2. Scan temporary workspace (including Windows .ps1 script and nested src/main.rs)
    let scanned = crate::ui::garden::scan_directory(tmp.path());
    assert!(
        scanned.total_plants >= 2,
        "expected at least main.rs and deploy.ps1, got {}",
        scanned.total_plants
    );
    assert!(
        scanned.beds.contains_key(".") && scanned.beds.contains_key("src"),
        "expected '.' and 'src' beds with forward-slash normalized paths: {:?}",
        scanned.beds.keys().collect::<Vec<_>>()
    );

    let mut app = App::new("functiongemma-270m-it");
    let mut layout_engine = LayoutEngine::new();
    layout_engine.apply_preset(LayoutPreset::Dashboard);
    let mut garden_view = GardenView::new();
    garden_view.set_garden(scanned);
    garden_view.ensure_any_expanded();

    let mut dstate = DashboardState::new("functiongemma-270m-it");
    dstate.refresh_memory_stats();
    assert!(
        dstate.disk_free_gb > 0.0,
        "DashboardState must measure disk_free_gb"
    );
    dstate.process_event(TuiEvent::GardenHealthUpdate { health: 0.95 });
    for i in 1..=15 {
        dstate.log(LogLevel::Info, &format!("Log line #{i}"));
    }
    let shared_state: SharedDashboardState = Arc::new(Mutex::new(dstate));

    // 3. Simulate Windows user pressing Tab in Dashboard to focus GardenView
    layout_engine.focus_next();
    on_pane_focus_changed(&layout_engine, &mut garden_view, &shared_state);
    let focused_type = layout_engine
        .focused()
        .and_then(|id| layout_engine.get_pane(id))
        .map(|p| p.pane_type);
    assert_eq!(focused_type, Some(PaneType::GardenView));

    // Move down to a file plant and press Enter -> must inspect file in Chat and focus Chat!
    garden_view.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    if let Some(action) = garden_view.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)) {
        apply_garden_action(
            action,
            tmp.path(),
            &mut garden_view,
            &mut layout_engine,
            &mut app,
            &shared_state,
        );
    }
    assert!(
        app.input.starts_with("/analyze "),
        "pressing Enter on a file in GardenView must pre-fill /analyze <path>, got: {}",
        app.input
    );
    assert!(
        app.messages
            .last()
            .is_some_and(|m| m.content.contains("Garden File Inspector")),
        "pressing Enter on a file in GardenView must display the file preview in Chat"
    );

    // 4. Simulate Windows mouse click and scroll wheel across panes
    let term_area = Rect::new(0, 0, 100, 30);
    let layouts = layout_engine.calculate_layout(term_area);
    let garden_rect = layouts
        .iter()
        .find_map(|(id, rect)| {
            layout_engine
                .get_pane(*id)
                .filter(|p| p.pane_type == PaneType::GardenView)
                .map(|_| *rect)
        })
        .expect("garden pane rect");

    let click_event = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: garden_rect.x + 2,
        row: garden_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(handle_dashboard_mouse_event(
        click_event,
        term_area,
        tmp.path(),
        &mut layout_engine,
        &mut garden_view,
        &mut app,
        &shared_state,
    ));
    assert_eq!(
        layout_engine
            .focused()
            .and_then(|id| layout_engine.get_pane(id))
            .map(|p| p.pane_type),
        Some(PaneType::GardenView),
        "left-clicking inside GardenView must focus GardenView"
    );

    // Scroll wheel on Logs pane: logs render newest-at-top, so ScrollDown reveals older
    // entries below the fold (increasing `log_scroll`) and ScrollUp returns toward `0`!
    let logs_rect = layouts
        .iter()
        .find_map(|(id, rect)| {
            layout_engine
                .get_pane(*id)
                .filter(|p| p.pane_type == PaneType::Logs)
                .map(|_| *rect)
        })
        .expect("logs pane rect");
    let scroll_down_logs = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: logs_rect.x + 2,
        row: logs_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(handle_dashboard_mouse_event(
        scroll_down_logs,
        term_area,
        tmp.path(),
        &mut layout_engine,
        &mut garden_view,
        &mut app,
        &shared_state,
    ));
    let scrolled_down = dashboard_state_snapshot(&shared_state).log_scroll;
    assert!(
        scrolled_down > 0,
        "scrolling down over Logs pane must increase log_scroll to reveal older entries"
    );
    let scroll_up_logs = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: logs_rect.x + 2,
        row: logs_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(handle_dashboard_mouse_event(
        scroll_up_logs,
        term_area,
        tmp.path(),
        &mut layout_engine,
        &mut garden_view,
        &mut app,
        &shared_state,
    ));
    assert_eq!(
        dashboard_state_snapshot(&shared_state).log_scroll,
        0,
        "scrolling up over Logs pane must move back toward newest at top (log_scroll == 0)"
    );

    // 5. Render EVERY LayoutPreset, EVERY PaneType, and EVERY modal overlay across 4 terminal sizes
    let presets = [
        LayoutPreset::Focus,
        LayoutPreset::Coding,
        LayoutPreset::Debugging,
        LayoutPreset::Review,
        LayoutPreset::Explore,
        LayoutPreset::FullWorkspace,
        LayoutPreset::Dashboard,
    ];
    let sizes = [(24u16, 8u16), (80, 25), (120, 30), (200, 60)];
    let snapshot = dashboard_state_snapshot(&shared_state);

    for (w, h) in sizes {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();

        for preset in presets {
            layout_engine.apply_preset(preset);
            // Cycle Tab through every focusable pane in this preset and render
            let focus_count = layout_engine.focusable_pane_ids().len().max(1);
            for _ in 0..focus_count {
                terminal
                    .draw(|frame| {
                        let area = frame.area();
                        let pane_layouts = layout_engine.calculate_layout(area);
                        for (pane_id, pane_area) in &pane_layouts {
                            if let Some(pane) = layout_engine.get_pane(*pane_id) {
                                match pane.pane_type {
                                    PaneType::StatusBar => {
                                        render_status_bar(frame, *pane_area, &snapshot)
                                    }
                                    PaneType::Chat => {
                                        render_chat_pane(frame, *pane_area, &app, pane.focused)
                                    }
                                    PaneType::GardenHealth => render_garden_health_pane(
                                        frame,
                                        *pane_area,
                                        &snapshot,
                                        pane.focused,
                                    ),
                                    PaneType::ActiveTools => render_active_tools_pane(
                                        frame,
                                        *pane_area,
                                        &snapshot,
                                        pane.focused,
                                    ),
                                    PaneType::Logs => {
                                        render_logs_pane(frame, *pane_area, &snapshot, pane.focused)
                                    }
                                    PaneType::GardenView => render_garden_view(
                                        frame,
                                        *pane_area,
                                        &mut garden_view,
                                        pane.focused,
                                    ),
                                    PaneType::PhiArena => {
                                        let mut arena =
                                            phi_arena::PhiArenaPane::new(tmp.path().to_path_buf());
                                        phi_arena::render_phi_arena(
                                            frame,
                                            *pane_area,
                                            &mut arena,
                                            pane.focused,
                                        );
                                    }
                                    PaneType::Editor => render_editor_pane(frame, *pane_area, pane),
                                    PaneType::Terminal => {
                                        render_terminal_pane(frame, *pane_area, pane, &snapshot)
                                    }
                                    PaneType::Explorer => {
                                        render_explorer_pane(frame, *pane_area, pane)
                                    }
                                    PaneType::Diff => {
                                        render_diff_pane(frame, *pane_area, pane, &snapshot)
                                    }
                                    PaneType::Debug => {
                                        render_debug_pane(frame, *pane_area, pane, &snapshot)
                                    }
                                    PaneType::Help => render_help_pane(frame, *pane_area, pane),
                                }
                            }
                        }
                    })
                    .unwrap_or_else(|e| {
                        panic!("failed rendering preset {preset:?} on {w}x{h}: {e}")
                    });
                layout_engine.focus_next();
            }
        }

        // Also render all standalonePaneTypes (GardenHealth, Debug, Help, PhiArena) and overlays
        terminal
            .draw(|frame| {
                let area = frame.area();
                let debug_pane = Pane::new(PaneId::new(90), PaneType::Debug);
                let help_pane = Pane::new(PaneId::new(91), PaneType::Help);
                render_garden_health_pane(frame, area, &snapshot, true);
                render_debug_pane(frame, area, &debug_pane, &snapshot);
                render_help_pane(frame, area, &help_pane);
                app.render_palette(frame, area);
                render_help_overlay(frame, area);
                render_pause_indicator(frame, area);
                let mut arena = phi_arena::PhiArenaPane::new(tmp.path().to_path_buf());
                phi_arena::render_phi_arena_modal(frame, area, &mut arena);
                let tasks_inputs = tasks_view::TasksInputs::default();
                let tasks_pane = tasks_view::TasksPane::default();
                let tview = tasks_view::build_view(&tasks_inputs, &tasks_pane.nav);
                tasks_view::render(frame, area, &tview, None, Some("ok"));
                let prompt = PermissionPrompt {
                    tool_name: "shell_exec".to_string(),
                    risk: RiskTag::RunsCommand,
                    reason: Some("test".to_string()),
                    body: vec![],
                    allow_always: true,
                    shell_rule: None,
                    full_view: None,
                };
                render_permission_overlay(frame, area, &prompt);
            })
            .unwrap();
    }
}

/// Hermetic OpenAI-compatible HTTP roundtrip test (replaces the old external-network
/// scout + optimistic `"Verified ... (local fallback)"` string per `AGENTS.md` Rules 2 & 3).
#[tokio::test]
async fn deep_test_tui_space_with_live_endpoint_roundtrip() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("src")).unwrap();
    std::fs::write(
        tmp.path().join("src").join("garden_demo.rs"),
        "pub fn garden_health_check() -> bool {\n    true\n}\n",
    )
    .unwrap();

    // 1. Bind a 100% hermetic local mock OpenAI server on `127.0.0.1:0` serving real
    //    `/v1/models` and `/v1/chat/completions` HTTP 200 OK JSON responses.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local mock OpenAI server");
    let port = listener.local_addr().expect("local addr").port();
    let live_endpoint = format!("http://127.0.0.1:{port}/v1");

    let server_handle = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = Vec::with_capacity(4096);
            let mut chunk = [0u8; 2048];
            let mut header_end = None;
            let mut expected_len = 0usize;
            loop {
                let n = stream.read(&mut chunk).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let hdr = String::from_utf8_lossy(&buf[..pos]);
                        for line in hdr.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    expected_len = v.trim().parse::<usize>().unwrap_or(0);
                                }
                            }
                        }
                        header_end = Some(pos + 4);
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end + expected_len {
                        break;
                    }
                }
            }
            let req_text = String::from_utf8_lossy(&buf);
            let first_line = req_text.lines().next().unwrap_or("");
            let body_json = if first_line.starts_with("GET /v1/models") {
                serde_json::json!({
                    "object": "list",
                    "data": [{
                        "id": "hermetic-garden-model",
                        "object": "model",
                        "max_model_len": 32768
                    }]
                })
                .to_string()
            } else if first_line.starts_with("POST /v1/chat/completions") {
                let body_slice = header_end.map(|idx| &buf[idx..]).unwrap_or(&[]);
                let parsed: serde_json::Value =
                    serde_json::from_slice(body_slice).expect("valid chat completions JSON body");
                let user_msg = parsed["messages"][0]["content"]
                    .as_str()
                    .expect("user message content");
                assert!(
                    user_msg.contains("src/garden_demo.rs"),
                    "prompt must reference selected Garden file: {user_msg}"
                );
                serde_json::json!({
                    "id": "chatcmpl-hermetic-roundtrip",
                    "object": "chat.completion",
                    "model": "hermetic-garden-model",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "Verified over HTTP: `src/garden_demo.rs` defines `garden_health_check()` and is healthy."
                        },
                        "finish_reason": "stop"
                    }],
                    "usage": {
                        "prompt_tokens": 24,
                        "completion_tokens": 12,
                        "total_tokens": 36
                    }
                })
                .to_string()
            } else {
                let not_found =
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(not_found.as_bytes()).await;
                continue;
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body_json.len(),
                body_json
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap();

    // 2. Verify `/v1/models` over real local TCP HTTP (no fallback!)
    let models_resp = client
        .get(format!("{live_endpoint}/models"))
        .send()
        .await
        .expect("GET /v1/models must succeed");
    assert_eq!(models_resp.status(), reqwest::StatusCode::OK);
    let models_json: serde_json::Value = models_resp.json().await.expect("models JSON");
    let live_model = models_json["data"][0]["id"]
        .as_str()
        .expect("model id in /v1/models")
        .to_string();
    assert_eq!(live_model, "hermetic-garden-model");

    // 3. Initialize full TUI space with the discovered model
    let mut app = App::new(&live_model);
    let mut layout_engine = LayoutEngine::new();
    layout_engine.apply_preset(LayoutPreset::Dashboard);
    let mut garden_view = GardenView::new();
    garden_view.set_garden(crate::ui::garden::scan_directory(tmp.path()));
    garden_view.ensure_any_expanded();

    let shared_state: SharedDashboardState = Arc::new(Mutex::new(DashboardState::new(&live_model)));
    with_dashboard_state(&shared_state, |state| {
        state.refresh_memory_stats();
        if let Some(h) = garden_view.garden().and_then(|g| g.tended_fraction()) {
            state.process_event(TuiEvent::GardenHealthUpdate { health: h });
        }
    });

    // 4. Tab to GardenView, navigate to `src/garden_demo.rs`, and press Enter to inspect it in Chat
    layout_engine.focus_next();
    on_pane_focus_changed(&layout_engine, &mut garden_view, &shared_state);
    garden_view.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    if let Some(action) = garden_view.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)) {
        apply_garden_action(
            action,
            tmp.path(),
            &mut garden_view,
            &mut layout_engine,
            &mut app,
            &shared_state,
        );
    }
    assert_eq!(app.input, "/analyze src/garden_demo.rs");

    // 5. Execute real `/v1/chat/completions` HTTP POST and stream the verified response into TUI
    let payload = serde_json::json!({
        "model": live_model,
        "messages": [
            {"role": "user", "content": format!("{} — confirm health of src/garden_demo.rs", app.input)}
        ],
        "max_tokens": 32,
        "temperature": 0.0
    });
    let chat_resp = client
        .post(format!("{live_endpoint}/chat/completions"))
        .json(&payload)
        .send()
        .await
        .expect("POST /v1/chat/completions must succeed");
    assert_eq!(chat_resp.status(), reqwest::StatusCode::OK);
    let chat_json: serde_json::Value = chat_resp.json().await.expect("chat completion JSON");
    let live_reply = chat_json["choices"][0]["message"]["content"]
        .as_str()
        .expect("assistant message content")
        .to_string();
    let prompt_tokens = chat_json["usage"]["prompt_tokens"]
        .as_u64()
        .expect("prompt_tokens");
    let completion_tokens = chat_json["usage"]["completion_tokens"]
        .as_u64()
        .expect("completion_tokens");
    server_handle.await.expect("mock server task clean exit");

    let mut pending_perm = None;
    for ev in [
        TuiEvent::AgentStarted,
        TuiEvent::ToolStarted {
            name: "file_read".to_string(),
        },
        TuiEvent::ToolCompleted {
            name: "file_read".to_string(),
            success: true,
            duration_ms: 12,
        },
        TuiEvent::AssistantDelta {
            text: live_reply.clone(),
        },
        TuiEvent::TokenUsage {
            prompt_tokens,
            completion_tokens,
        },
        TuiEvent::AgentCompleted {
            message: live_reply.clone(),
        },
    ] {
        apply_agent_event(&mut app, &mut pending_perm, &ev);
        with_dashboard_state(&shared_state, |state| state.process_event(ev));
    }

    // 6. Verify Dashboard & Chat state and render across 80x25 and 120x30
    let snapshot = dashboard_state_snapshot(&shared_state);
    assert!(snapshot.connected);
    assert_eq!(snapshot.tokens_used, 36);
    assert!(snapshot.disk_free_gb > 0.0);
    assert!(app
        .messages
        .iter()
        .any(|m| m.content.contains("Verified over HTTP")));

    for (w, h) in [(80u16, 25u16), (120, 30)] {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                let pane_layouts = layout_engine.calculate_layout(area);
                for (pane_id, pane_area) in &pane_layouts {
                    if let Some(pane) = layout_engine.get_pane(*pane_id) {
                        match pane.pane_type {
                            PaneType::StatusBar => render_status_bar(frame, *pane_area, &snapshot),
                            PaneType::Chat => {
                                render_chat_pane(frame, *pane_area, &app, pane.focused)
                            }
                            PaneType::GardenView => render_garden_view(
                                frame,
                                *pane_area,
                                &mut garden_view,
                                pane.focused,
                            ),
                            PaneType::ActiveTools => {
                                render_active_tools_pane(frame, *pane_area, &snapshot, pane.focused)
                            }
                            PaneType::Logs => {
                                render_logs_pane(frame, *pane_area, &snapshot, pane.focused)
                            }
                            _ => {}
                        }
                    }
                }
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Garden View"));
        assert!(text.contains("garden_demo.rs"));
        assert!(text.contains("Verified over HTTP"));
    }
}

#[test]
fn deep_test_data_io_copy_select_paste_image_export_import() {
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::backend::TestBackend;
    use std::sync::{Arc, Mutex};

    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("src")).unwrap();
    std::fs::write(
        tmp.path().join("src").join("widget.rs"),
        "pub fn fast_copy() -> &'static str {\n    \"ok\"\n}\n",
    )
    .unwrap();
    // Create a fake PNG image on disk to test image paste and image import
    let img_path = tmp.path().join("screenshot.png");
    std::fs::write(&img_path, b"\x89PNG\r\n\x1a\nfake_png_bytes").unwrap();

    let mut app = App::new("functiongemma-270m-it");
    app.add_user_message("Show me a Rust snippet.");
    app.add_assistant_message(
        "Here is the snippet:\n```rust\nfn main() {\n    println!(\"hello user\");\n}\n```\nDone!",
    );

    let mut layout_engine = LayoutEngine::new();
    layout_engine.apply_preset(LayoutPreset::Dashboard);
    let mut garden_view = GardenView::new();
    garden_view.set_garden(crate::ui::garden::scan_directory(tmp.path()));
    garden_view.ensure_any_expanded();

    let shared_state: SharedDashboardState =
        Arc::new(Mutex::new(DashboardState::new("functiongemma-270m-it")));
    with_dashboard_state(&shared_state, |state| {
        state.log(LogLevel::Info, "First log line for copy test");
        state.log(LogLevel::Success, "Second log line verified");
    });

    // 1. Test OSC 52 clipboard encoding & mirror-only test safety (`#[cfg(test)]` never touches OS clipboard!)
    let osc = encode_osc52_clipboard("hello world");
    assert_eq!(osc, "\x1b]52;c;aGVsbG8gd29ybGQ=\x07");
    assert!(is_clipboard_mirror_only());
    assert!(
        write_system_clipboard("hello world").is_err(),
        "write_system_clipboard must return Err when OS clipboard is bypassed and TUI is inactive"
    );

    // 2. Test extract_last_code_block (including unclosed trailing fence resilience)
    let code = extract_last_code_block(&app).expect("should extract rust code block");
    assert_eq!(code, "fn main() {\n    println!(\"hello user\");\n}");

    // 3. Test `/copy last`, `/copy code`, `/copy transcript`, `/copy logs`, `/copy garden`
    //    Honest status: in test/headless mode without OS clipboard, logs Warning + mirror path!
    let copy_last_msg =
        copy_target_to_clipboard("last", tmp.path(), &mut app, &garden_view, &shared_state);
    assert!(copy_last_msg.contains("**last message**"));
    assert!(copy_last_msg.contains(".selfware/clipboard/last-clipboard.txt"));
    let mirror =
        std::fs::read_to_string(tmp.path().join(".selfware/exports/last-clipboard.txt")).unwrap();
    assert!(mirror.contains("println!(\"hello user\")"));
    assert_eq!(
        dashboard_state_snapshot(&shared_state)
            .logs
            .last()
            .unwrap()
            .level,
        LogLevel::Warning,
        "headless clipboard fallback must log Warning, never fake Success"
    );

    let copy_code_msg =
        copy_target_to_clipboard("code", tmp.path(), &mut app, &garden_view, &shared_state);
    assert!(copy_code_msg.contains("**code block**"));
    let mirror_code =
        std::fs::read_to_string(tmp.path().join(".selfware/exports/last-clipboard.txt")).unwrap();
    assert_eq!(mirror_code, "fn main() {\n    println!(\"hello user\");\n}");

    let copy_logs_msg =
        copy_target_to_clipboard("logs", tmp.path(), &mut app, &garden_view, &shared_state);
    assert!(copy_logs_msg.contains("**session logs**"));
    let mirror_logs =
        std::fs::read_to_string(tmp.path().join(".selfware/exports/last-clipboard.txt")).unwrap();
    assert!(mirror_logs.contains("First log line for copy test"));
    assert!(mirror_logs.contains("Second log line verified"));

    let copy_transcript_msg = copy_target_to_clipboard(
        "transcript",
        tmp.path(),
        &mut app,
        &garden_view,
        &shared_state,
    );
    assert!(copy_transcript_msg.contains("**full transcript**"));
    let mirror_transcript =
        std::fs::read_to_string(tmp.path().join(".selfware/exports/last-clipboard.txt")).unwrap();
    assert!(mirror_transcript.contains("# Selfware Chat Transcript"));
    assert!(mirror_transcript.contains("Show me a Rust snippet."));

    // 4. Test pressing `c` in GardenView copies the selected file path
    garden_view.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let garden_copy_action = garden_view
        .on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
        .expect("c in GardenView should return CopySelected");
    assert_eq!(
        garden_copy_action,
        GardenAction::CopySelected {
            path: "src/widget.rs".to_string()
        }
    );
    apply_garden_action(
        garden_copy_action,
        tmp.path(),
        &mut garden_view,
        &mut layout_engine,
        &mut app,
        &shared_state,
    );

    // 5. Test Right-Click (`MouseButton::Right`) on Logs, GardenView, and Chat panes
    let term_area = Rect::new(0, 0, 120, 30);
    let layouts = layout_engine.calculate_layout(term_area);
    let logs_rect = layouts
        .iter()
        .find(|&(&id, _)| {
            layout_engine
                .get_pane(id)
                .is_some_and(|p| p.pane_type == PaneType::Logs)
        })
        .map(|(_, r)| *r)
        .unwrap();
    let right_click_logs = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: logs_rect.x + 2,
        row: logs_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(handle_dashboard_mouse_event(
        right_click_logs,
        term_area,
        tmp.path(),
        &mut layout_engine,
        &mut garden_view,
        &mut app,
        &shared_state,
    ));

    // 6. Test Paste Image Path & Windows backslash image path detection (real files only!)
    assert_eq!(
        detect_image_path_in_text("\"C:\\Users\\ivo\\Pictures\\ui_bug.png\"", tmp.path()),
        None,
        "nonexistent Windows image path must NOT be reported as attached"
    );
    app.input.clear();
    app.cursor = 0;
    let missing_win_msg = paste_clipboard_or_image(
        "C:\\Users\\ivo\\Pictures\\ui_bug.png",
        tmp.path(),
        &mut app,
        &shared_state,
    );
    assert!(
        !missing_win_msg.contains("Attached image"),
        "missing explicit path must not announce 'Attached image': {missing_win_msg}"
    );
    assert!(app.input.is_empty());

    std::fs::create_dir_all(tmp.path().join("Pictures")).unwrap();
    let real_sub_img = tmp.path().join("Pictures").join("ui_bug.png");
    std::fs::write(&real_sub_img, b"\x89PNG\r\n\x1a\nfake_png_bytes").unwrap();
    assert_eq!(
        detect_image_path_in_text("\"Pictures\\ui_bug.png\"", tmp.path()),
        Some("Pictures/ui_bug.png".to_string())
    );

    app.input.clear();
    app.cursor = 0;
    let paste_img_msg =
        paste_clipboard_or_image("screenshot.png", tmp.path(), &mut app, &shared_state);
    assert!(paste_img_msg.contains("Attached image `screenshot.png`"));
    assert_eq!(app.input, "[Image: screenshot.png] ");

    // 7. Test `/export` (transcript, json, logs, garden, all)
    let exp_md = export_session_data(
        "transcript exported_chat.md",
        tmp.path(),
        &mut app,
        &garden_view,
        &shared_state,
    );
    assert!(exp_md.contains("exported_chat.md"));
    assert!(tmp.path().join("exported_chat.md").exists());

    let exp_json = export_session_data(
        "json exported_session.json",
        tmp.path(),
        &mut app,
        &garden_view,
        &shared_state,
    );
    assert!(exp_json.contains("exported_session.json"));
    assert!(tmp.path().join("exported_session.json").exists());

    let exp_logs = export_session_data(
        "logs exported_logs.log",
        tmp.path(),
        &mut app,
        &garden_view,
        &shared_state,
    );
    assert!(exp_logs.contains("exported_logs.log"));
    assert!(tmp.path().join("exported_logs.log").exists());

    // 8. Test `/import` (code file delivers full content via `on_enter()`, image file, and exported session JSON)
    let import_code = import_data_into_chat("src/widget.rs", tmp.path(), &mut app, &shared_state);
    assert!(import_code.contains("Imported `src/widget.rs`"));
    assert!(app
        .input
        .contains("Analyze the imported file `src/widget.rs`"));
    assert!(
        app.input.contains("pub fn fast_copy()"),
        "app.input must include imported file text so pressing Enter delivers it to the agent"
    );
    let submitted_import = app.on_enter().expect("Enter must submit imported payload");
    assert!(submitted_import.contains("pub fn fast_copy()"));

    app.input.clear();
    app.cursor = 0;
    let import_img = import_data_into_chat("screenshot.png", tmp.path(), &mut app, &shared_state);
    assert!(import_img.contains("Imported image `screenshot.png`"));
    assert_eq!(app.input, "[Image: screenshot.png] ");

    let mut fresh_app = App::new("functiongemma-270m-it");
    let before_len = fresh_app.messages.len();
    let import_json = import_data_into_chat(
        "exported_session.json",
        tmp.path(),
        &mut fresh_app,
        &shared_state,
    );
    assert!(import_json.contains("Restored"));
    assert!(
        import_json.contains("agent model context was not modified"),
        "JSON restore must state honestly that agent context was not modified: {import_json}"
    );
    assert!(fresh_app.messages.len() > before_len);

    // 9. Test Mouse Select Mode (`mouse_capture_enabled = false`) status bar badge & forgiving aliases
    with_dashboard_state(&shared_state, |state| {
        state.mouse_capture_enabled = false;
    });
    let snap = dashboard_state_snapshot(&shared_state);
    let backend = TestBackend::new(120, 3);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            render_status_bar(frame, frame.area(), &snap);
        })
        .unwrap();
    let status_text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        status_text.contains("SELECT (Ctrl+M)"),
        "Status bar should display SELECT (Ctrl+M) when mouse_capture_enabled is false, got: {status_text}"
    );

    assert_eq!(resolve_forgiving_slash_command("/cp").0, "/copy");
    assert_eq!(resolve_forgiving_slash_command("/yank").0, "/copy");
    assert_eq!(resolve_forgiving_slash_command("/image").0, "/paste");
    assert_eq!(resolve_forgiving_slash_command("/save").0, "/export");
    assert_eq!(resolve_forgiving_slash_command("/load").0, "/import");
    assert_eq!(resolve_forgiving_slash_command("/select").0, "/mouse");
}

#[test]
fn test_honest_widgets_palette_scroll_clarify_survey_redaction_and_garden_fixes() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::backend::TestBackend;
    use std::sync::{Arc, Mutex};

    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("src")).unwrap();

    // 1. Exact streaming line count for > 64 KiB file (`scan_directory` == `build_garden_from_path`)
    let large_line = format!("pub const BIG_TEXT: &str = \"{}\";\n", "a".repeat(120));
    let exact_lines = 600usize; // 600 * 150 bytes = ~90 KiB > 64 KiB
    let large_body: String = (0..exact_lines).map(|_| large_line.as_str()).collect();
    assert!(large_body.len() > 64 * 1024);
    std::fs::write(tmp.path().join("src").join("large.rs"), &large_body).unwrap();

    let scanned = crate::ui::garden::scan_directory(tmp.path());
    let built = crate::ui::garden::build_garden_from_path(tmp.path().to_str().unwrap()).unwrap();
    assert_eq!(scanned.total_lines, exact_lines);
    assert_eq!(built.total_lines, exact_lines);
    assert!(!scanned.scan_truncated);

    // 2. Clicking a collapsed Garden bed with focus transition (`Chat` -> `GardenView`) opens it cleanly!
    let mut app = App::new("test-model");
    let mut layout_engine = LayoutEngine::new();
    layout_engine.apply_preset(LayoutPreset::Dashboard);
    let mut garden_view = GardenView::new();
    garden_view.set_garden(scanned);
    assert_eq!(garden_view.garden().unwrap().total_plants, 1);

    let shared_state: SharedDashboardState =
        Arc::new(Mutex::new(DashboardState::new("test-model")));
    let term_area = Rect::new(0, 0, 100, 30);
    let garden_rect = layout_engine
        .calculate_layout(term_area)
        .into_iter()
        .find_map(|(id, r)| {
            layout_engine
                .get_pane(id)
                .filter(|p| p.pane_type == PaneType::GardenView)
                .map(|_| r)
        })
        .unwrap();
    // In compact mode (width=40 < 68), border=1 + 1-line header=1 -> first bed row is `garden_rect.y + 2`
    let click_collapsed_bed = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: garden_rect.x + 3,
        row: garden_rect.y + 2,
        modifiers: KeyModifiers::NONE,
    };
    assert!(handle_dashboard_mouse_event(
        click_collapsed_bed,
        term_area,
        tmp.path(),
        &mut layout_engine,
        &mut garden_view,
        &mut app,
        &shared_state,
    ));
    // Must have expanded `src` (`src` bed + `large.rs` plant), NOT double-toggled back to collapsed!
    garden_view.select_next();
    assert_eq!(garden_view.selected_path(), Some("src/large.rs"));

    // 3. Background garden scan generation guard ignores stale generation
    assert!(should_accept_background_garden_scan(0, 0));
    assert!(!should_accept_background_garden_scan(0, 1));

    // 4. Command Palette (`Ctrl+P`) scrolls viewport to show the bottom command (`Exit` — Leave the workshop)
    let mut pal_app = App::new("test-model");
    pal_app.toggle_palette();
    pal_app.on_up();
    let mut pal_term = Terminal::new(TestBackend::new(90, 24)).unwrap();
    pal_term
        .draw(|f| pal_app.render_palette(f, f.area()))
        .unwrap();
    let pal_text: String = pal_term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        pal_text.contains("Leave the workshop"),
        "Command Palette must scroll viewport so bottom commands are visible:\n{pal_text}"
    );

    // 5. Non-chat focus key isolation & `render_terminal_pane` honoring `log_scroll`
    assert!(!should_route_key_to_chat_input(
        false,
        &AppState::Chatting,
        false
    ));
    assert!(should_route_key_to_chat_input(
        false,
        &AppState::Palette,
        false
    ));
    assert!(should_route_key_to_chat_input(
        true,
        &AppState::Chatting,
        false
    ));
    assert!(!should_route_key_to_chat_input(
        true,
        &AppState::Chatting,
        true
    ));

    let mut term_state = DashboardState::new("test-model");
    for i in 1..=10 {
        term_state.log(LogLevel::Info, &format!("term_entry_{i:02}"));
    }
    term_state.log_viewport_height = 3;
    term_state.scroll_logs_down(4);
    assert_eq!(term_state.log_scroll, 4);
    let term_pane = Pane::new(PaneId::new(7), PaneType::Terminal);
    let mut term_canvas = Terminal::new(TestBackend::new(60, 5)).unwrap();
    term_canvas
        .draw(|f| render_terminal_pane(f, f.area(), &term_pane, &term_state))
        .unwrap();
    let term_rendered: String = term_canvas
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        term_rendered.contains("term_entry_06"),
        "render_terminal_pane must honor state.log_scroll:\n{term_rendered}"
    );

    // 6. `detect_image_path_in_text` (existing files only), `extract_last_code_block` unclosed fence, `prune_clipboard_pngs`
    assert_eq!(
        detect_image_path_in_text("nonexistent_bare_icon.png", tmp.path()),
        None,
        "bare non-existent image token must not be treated as an image path"
    );
    assert_eq!(
        detect_image_path_in_text("/tmp/explicit_shot.png", tmp.path()),
        None,
        "nonexistent explicit path /tmp/explicit_shot.png must return None"
    );
    let mut missing_paste_app = App::new("test-model");
    let missing_explicit_msg = paste_clipboard_or_image(
        "/tmp/explicit_shot.png",
        tmp.path(),
        &mut missing_paste_app,
        &shared_state,
    );
    assert!(
        !missing_explicit_msg.contains("Attached image"),
        "nonexistent /tmp/explicit_shot.png must not announce 'Attached image': {missing_explicit_msg}"
    );
    assert!(missing_paste_app.input.is_empty());

    let real_explicit_shot = tmp.path().join("explicit_shot.png");
    std::fs::write(&real_explicit_shot, b"\x89PNG\r\n\x1a\nreal").unwrap();
    let expected_real_shot = real_explicit_shot.to_string_lossy().replace('\\', "/");
    assert_eq!(
        detect_image_path_in_text(real_explicit_shot.to_str().unwrap(), tmp.path()),
        Some(expected_real_shot)
    );

    let mut fence_app = App::new("test-model");
    fence_app.add_assistant_message(
        "Closed snippet:\n```rust\nlet valid = 42;\n```\nProse after block!\n```python\ndef unclosed_trailing(",
    );
    assert_eq!(
        extract_last_code_block(&fence_app).as_deref(),
        Some("let valid = 42;"),
        "trailing unclosed fence must never return prose before it"
    );

    let clip_dir = tmp.path().join(".selfware/clipboard");
    std::fs::create_dir_all(&clip_dir).unwrap();
    for i in 0..13 {
        std::fs::write(clip_dir.join(format!("shot-{i:02}.png")), b"png").unwrap();
    }
    prune_clipboard_pngs(&clip_dir, 10);
    let remaining_pngs = std::fs::read_dir(&clip_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("png"))
        .count();
    assert_eq!(remaining_pngs, 10);

    // 7. `/export` secret redaction, `/workflow init` path traversal rejection, and >64 KiB JSON `/import`
    let fake_key = format!("sk-proj-{}", "A1b2C3d4E5f6".repeat(3));
    app.add_user_message(&format!("Here is my secret key {fake_key}"));
    export_session_data(
        "transcript redacted_out.md",
        tmp.path(),
        &mut app,
        &garden_view,
        &shared_state,
    );
    let exported_md = std::fs::read_to_string(tmp.path().join("redacted_out.md")).unwrap();
    assert!(
        !exported_md.contains(&fake_key),
        "/export transcript must redact secrets"
    );
    export_session_data(
        "json big_session.json",
        tmp.path(),
        &mut app,
        &garden_view,
        &shared_state,
    );
    let exported_json = std::fs::read_to_string(tmp.path().join("big_session.json")).unwrap();
    assert!(
        !exported_json.contains(&fake_key),
        "/export json must redact secrets"
    );

    // Write a > 64 KiB exported session JSON and verify `/import` restores it cleanly
    let big_msg = "x".repeat(80 * 1024);
    let big_doc = serde_json::json!({
        "model": "test-model",
        "messages": [{"role": "Assistant", "timestamp": "12:00", "content": big_msg}]
    });
    std::fs::write(
        tmp.path().join("large_session.json"),
        serde_json::to_string(&big_doc).unwrap(),
    )
    .unwrap();
    let mut big_import_app = App::new("test-model");
    let big_res = import_data_into_chat(
        "large_session.json",
        tmp.path(),
        &mut big_import_app,
        &shared_state,
    );
    assert!(big_res.contains("Restored **1** UI display message(s)"));

    assert!(validate_workflow_init_name("../escape").is_err());
    assert!(validate_workflow_init_name("sub/flow").is_err());
    assert_eq!(
        validate_workflow_init_name("ci_audit.swl").unwrap(),
        "ci_audit"
    );

    // 8. `/survey`, `/upgrade`, Tier 3 (`bonsai`), Tier 4 (`inkling`), and `/select` empty arg
    assert_eq!(resolve_survey_upgrade_target("/survey", "1").0, None);
    assert_eq!(
        resolve_survey_upgrade_target("/upgrade", "gemma").0,
        Some("functiongemma-270m-it")
    );
    assert_eq!(
        resolve_survey_upgrade_target("/survey", "4").0,
        Some("ternary-bonsai-2.5-27b-ptq1")
    );
    assert_eq!(
        resolve_survey_upgrade_target("/bonsai", "").0,
        Some("ternary-bonsai-2.5-27b-ptq1")
    );
    assert_eq!(
        resolve_survey_upgrade_target("/survey", "5").0,
        Some("inkling-2-mini-gsq-rco-q2k-xl")
    );
    assert_eq!(
        resolve_survey_upgrade_target("/inkling", "").0,
        Some("inkling-2-mini-gsq-rco-q2k-xl")
    );
    assert_eq!(
        resolve_survey_upgrade_target("/lfm3", "").0,
        Some("lfm3-1.7b-gsq-1gb")
    );
    assert!(!next_mouse_capture_for_command("/select", "", true));
    assert!(!next_mouse_capture_for_command("/select", "", false));
    assert!(!next_mouse_capture_for_command("/mouse", "", true));
    assert!(next_mouse_capture_for_command("/mouse", "", false));

    // 9. `TaskControl` TUI clarification polling & answer routing (including `/etc/hosts` path answers)
    let tc = crate::lifecycle::control::TaskControl::new(Arc::new(
        std::sync::atomic::AtomicBool::new(false),
    ));
    tc.set_tui_clarification_enabled(true);
    assert!(tc.is_tui_clarification_enabled());
    tc.request_clarification("Which config file should I inspect?");
    let mut clar_app = App::new("test-model");
    assert!(poll_tui_clarification(&tc, &mut clar_app, &shared_state));
    assert!(!poll_tui_clarification(&tc, &mut clar_app, &shared_state));
    assert!(clar_app.messages.last().unwrap().content.contains(
        "❓ Agent asks: Which config file should I inspect? (reply in chat or type skip)"
    ));
    assert!(!is_known_tui_slash_command("/etc/hosts", None));
    assert!(is_known_tui_slash_command("/help", None));
    assert!(tc.has_pending_clarification());
    assert!(tc.submit_clarification_answer("/etc/hosts"));
    assert!(!tc.has_pending_clarification());
    assert_eq!(
        tc.take_clarification_answer().as_deref(),
        Some("/etc/hosts")
    );

    // 10. Status bar `< 10.0` GiB `{:.1}GB` formatting, honest idle ActiveTools, and 24-row Help overlay
    let mut low_disk_state = DashboardState::new("test-model");
    low_disk_state.disk_free_gb = 1.6;
    low_disk_state.status_message = "Agent working...".to_string();
    let mut sb_term = Terminal::new(TestBackend::new(120, 3)).unwrap();
    sb_term
        .draw(|f| render_status_bar(f, f.area(), &low_disk_state))
        .unwrap();
    let sb_rendered: String = sb_term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        sb_rendered.contains("1.6GB"),
        "1.6 GiB free disk must render as 1.6GB, never rounded to 2GB: {sb_rendered}"
    );
    assert!(
        sb_rendered.contains("◉.◉"),
        "Agent working... must trigger working fox eyes: {sb_rendered}"
    );

    let mut tools_term = Terminal::new(TestBackend::new(80, 5)).unwrap();
    tools_term
        .draw(|f| render_active_tools_pane(f, f.area(), &low_disk_state, true))
        .unwrap();
    let tools_rendered: String = tools_term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(!tools_rendered.contains("FunctionGemma 270M Ready"));
    assert!(tools_rendered.contains("Idle — /fox"));

    let mut help_term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    help_term
        .draw(|f| render_help_overlay(f, f.area()))
        .unwrap();
    let help_rendered: String = help_term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        help_rendered.contains("q / Ctrl+C"),
        "24-row terminal help overlay must fit the bottom Quit row: {help_rendered}"
    );
}

#[test]
fn test_phi_survey_upgrade_dispatch_palette_paste_and_garden_title_widths() {
    use std::sync::{atomic::AtomicBool, mpsc, Arc, Mutex};
    use unicode_width::UnicodeWidthStr;

    let tmp = tempfile::tempdir().expect("tempdir");
    let real_png = tmp.path().join("real_palette_shot.png");
    std::fs::write(&real_png, b"\x89PNG\r\n\x1a\npalette_test").unwrap();

    let shared_state: SharedDashboardState =
        Arc::new(Mutex::new(DashboardState::new("functiongemma-270m-it")));
    let tc = crate::lifecycle::control::TaskControl::new(Arc::new(AtomicBool::new(false)));
    let (tx, rx) = mpsc::channel::<String>();

    // 1. `/phi survey 2` and `/phi q4` MUST dispatch `/endpoint upgrade lfm3-1.7b-gsq-1gb`!
    let mut app = App::new("functiongemma-270m-it");
    assert!(is_phi_survey_or_upgrade_subcommand("survey"));
    assert!(is_phi_survey_or_upgrade_subcommand("q4"));
    assert!(is_phi_survey_or_upgrade_subcommand("upgrade"));
    assert!(is_phi_survey_or_upgrade_subcommand("lfm3"));
    assert!(is_phi_survey_or_upgrade_subcommand("bonsai"));
    assert!(is_phi_survey_or_upgrade_subcommand("inkling"));

    assert!(execute_survey_or_upgrade_command(
        "/phi",
        "survey 2",
        &mut app,
        &tc,
        &tx,
        &shared_state,
    ));
    assert_eq!(
        rx.try_recv().expect("`/phi survey 2` must emit upgrade"),
        "/endpoint upgrade lfm3-1.7b-gsq-1gb"
    );

    assert!(execute_survey_or_upgrade_command(
        "/phi",
        "q4",
        &mut app,
        &tc,
        &tx,
        &shared_state,
    ));
    assert_eq!(
        rx.try_recv().expect("`/phi q4` must emit upgrade"),
        "/endpoint upgrade lfm3-1.7b-gsq-1gb"
    );

    assert!(execute_survey_or_upgrade_command(
        "/phi",
        "upgrade bonsai",
        &mut app,
        &tc,
        &tx,
        &shared_state,
    ));
    assert_eq!(
        rx.try_recv()
            .expect("`/phi upgrade bonsai` must emit upgrade"),
        "/endpoint upgrade ternary-bonsai-2.5-27b-ptq1"
    );

    assert!(execute_survey_or_upgrade_command(
        "/phi",
        "inkling",
        &mut app,
        &tc,
        &tx,
        &shared_state,
    ));
    assert_eq!(
        rx.try_recv().expect("`/phi inkling` must emit upgrade"),
        "/endpoint upgrade inkling-2-mini-gsq-rco-q2k-xl"
    );

    // `/phi survey 1` and `/phi survey boot-assistant` stay on base model without dispatching!
    let mut stay_app = App::new("functiongemma-270m-it");
    assert!(!execute_survey_or_upgrade_command(
        "/phi",
        "survey 1",
        &mut stay_app,
        &tc,
        &tx,
        &shared_state,
    ));
    assert!(rx.try_recv().is_err());
    let stay_msg = &stay_app.messages.last().unwrap().content;
    assert!(stay_msg.contains("Staying on Base Model"));
    assert!(!stay_msg.contains("Selected `"));

    // While a task is running, `/phi q4` enqueues into `TaskControl` instead of `user_input_tx`.
    let mut running_app = App::new("functiongemma-270m-it");
    running_app.state = AppState::RunningTask;
    assert!(execute_survey_or_upgrade_command(
        "/phi",
        "q4",
        &mut running_app,
        &tc,
        &tx,
        &shared_state,
    ));
    assert!(rx.try_recv().is_err());
    assert_eq!(
        tc.take_queued_messages(),
        vec!["/endpoint upgrade lfm3-1.7b-gsq-1gb".to_string()]
    );

    // When `user_input_tx` is disconnected, NEVER render "Selected ..."!
    let (closed_tx, closed_rx) = mpsc::channel::<String>();
    drop(closed_rx);
    let mut closed_app = App::new("functiongemma-270m-it");
    assert!(!execute_survey_or_upgrade_command(
        "/phi",
        "q4",
        &mut closed_app,
        &tc,
        &closed_tx,
        &shared_state,
    ));
    for m in &closed_app.messages {
        assert!(
            !m.content.contains("Selected `"),
            "disconnected channel must withhold 'Selected ...' claim: {}",
            m.content
        );
    }

    // 2. Palette paste honesty: pasting a real `.png` path while `AppState::Palette` is open
    //    routes into the Command Palette filter, leaves `app.input` empty, and NEVER claims
    //    "Attached image ... to Chat input"!
    let mut pal_app = App::new("functiongemma-270m-it");
    pal_app.toggle_palette();
    assert_eq!(pal_app.state, AppState::Palette);
    let msgs_before = pal_app.messages.len();

    assert!(handle_bracketed_paste(
        real_png.to_str().unwrap(),
        tmp.path(),
        &mut pal_app,
        &shared_state,
    ));
    assert!(
        pal_app.input.is_empty(),
        "bracketed paste in Palette must not modify app.input"
    );
    assert_eq!(
        pal_app.messages.len(),
        msgs_before,
        "bracketed paste in Palette must not emit fake 'Attached pasted image' system message"
    );
    let last_log = dashboard_state_snapshot(&shared_state)
        .logs
        .last()
        .unwrap()
        .message
        .clone();
    assert!(
        last_log.contains("Command Palette") && !last_log.contains("Attached"),
        "Palette bracketed paste log must be honest: {last_log}"
    );

    let pal_paste_msg = paste_clipboard_or_image(
        "real_palette_shot.png",
        tmp.path(),
        &mut pal_app,
        &shared_state,
    );
    assert!(
        pal_paste_msg.contains("Command Palette") && !pal_paste_msg.contains("Attached"),
        "/paste <png> while Palette is open must not claim Chat attachment: {pal_paste_msg}"
    );
    assert!(pal_app.input.is_empty());

    // 3. Garden View Unicode display width <= `area.width.saturating_sub(2)` across widths!
    for width in [20u16, 32, 48, 52, 74, 80, 96, 120] {
        let max_cols = width.saturating_sub(2) as usize;
        for focused in [false, true] {
            for scan_truncated in [false, true] {
                let title = garden_view::select_garden_block_title(
                    width,
                    focused,
                    "🌳",
                    2_500,
                    scan_truncated,
                );
                assert!(
                    UnicodeWidthStr::width(title.as_str()) <= max_cols,
                    "title {title:?} exceeded {max_cols} cols at width={width}"
                );
            }
        }
    }
}

#[test]
fn tui_paste_modal_isolation_image_cr_check_and_dynamic_chat_pane() {
    use ratatui::{backend::TestBackend, Terminal};

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("shot.png"), b"png").unwrap();
    assert_eq!(
        detect_image_path_in_text("shot.png\rother.png", tmp.path()),
        None,
        "bare CR must disqualify image path detection"
    );

    let shared_state = std::sync::Arc::new(std::sync::Mutex::new(DashboardState::new("m")));
    let mut app = App::new("m");

    // Blocked when show_help, pending_permission, phi_arena_modal, or !chat_focused
    assert!(!dispatch_tui_paste_event(
        "leak",
        tmp.path(),
        true,
        false,
        false,
        None,
        true,
        &mut app,
        &shared_state,
    ));
    assert!(!dispatch_tui_paste_event(
        "leak",
        tmp.path(),
        false,
        true,
        false,
        None,
        true,
        &mut app,
        &shared_state,
    ));
    assert!(!dispatch_tui_paste_event(
        "leak",
        tmp.path(),
        false,
        false,
        true,
        None,
        true,
        &mut app,
        &shared_state,
    ));
    assert!(!dispatch_tui_paste_event(
        "leak",
        tmp.path(),
        false,
        false,
        false,
        None,
        false,
        &mut app,
        &shared_state,
    ));
    assert!(app.input.is_empty());

    // Routed into TasksPane editor when open
    let mut pane = tasks_view::TasksPane::default();
    pane.editor = Some(tasks_view::TaskEditor {
        target: tasks_view::EditTarget::Fork {
            parent: "t1".into(),
        },
        fields: vec![("description".into(), "orig ".into(), true)],
        focus: 0,
        error: None,
        paste_store: crate::input::paste::PasteStore::new(),
    });
    assert!(dispatch_tui_paste_event(
        "pasted\r\n",
        tmp.path(),
        false,
        false,
        false,
        Some(&mut pane),
        true,
        &mut app,
        &shared_state,
    ));
    assert!(app.input.is_empty());
    assert_eq!(pane.editor.as_ref().unwrap().fields[0].1, "orig pasted");

    // Dynamic render_chat_pane growth and tiny (24, 8) clamping
    app.input = "line1\nline2\nline3".to_string();
    app.cursor = app.input.chars().count();
    let mut term = Terminal::new(TestBackend::new(60, 20)).unwrap();
    term.draw(|f| render_chat_pane(f, f.area(), &app, true))
        .unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("line1") && text.contains("line3"));

    let mut tiny = Terminal::new(TestBackend::new(24, 8)).unwrap();
    app.input = "1\n2\n3\n4\n5\n6".to_string();
    app.cursor = app.input.chars().count();
    tiny.draw(|f| render_chat_pane(f, f.area(), &app, true))
        .unwrap();
}

#[test]
fn tui_enter_slash_routing_preserves_multiline_pastes_and_unix_paths() {
    // Multiline pastes (including expanded chips) and Unix paths must NEVER be
    // treated as slash commands, regardless of pending clarification state.
    for input in [
        "/api/v1/users\nExplain 500",
        "/fix\nHTTP 401",
        "/README.md\nreview",
        "/help\nexplain",
        "/tmp/foo.rs",
        "/etc/hosts",
        "  /api/v1/users\nExplain 500",
    ] {
        assert!(
            !should_treat_tui_input_as_slash(input, false, None),
            "should not treat {input:?} as slash command in normal chat"
        );
        assert!(
            !should_treat_tui_input_as_slash(input, true, None),
            "should not treat {input:?} as slash command during clarification"
        );
    }

    // Genuine single-line slash commands in normal chat still route as slash commands.
    for cmd in ["/help", "/yolo", "/unknown_cmd", "  /help"] {
        assert!(
            should_treat_tui_input_as_slash(cmd, false, None),
            "expected {cmd:?} to be treated as slash command in normal chat"
        );
    }

    // During pending clarification, known commands route as slash while unknown
    // single-line slash tokens pass through as clarification answers.
    assert!(should_treat_tui_input_as_slash("/help", true, None));
    assert!(should_treat_tui_input_as_slash("/yolo", true, None));
    assert!(!should_treat_tui_input_as_slash("/unknown_cmd", true, None));
    assert!(!is_known_tui_slash_command("/help\nexplain", None));

    // End-to-end App chip paste starting with `/` -> on_enter() -> not a slash command.
    let mut app = App::new("m");
    app.on_paste_target("/api/v1/users\nline2\nline3\nExplain 500");
    assert!(app.input.starts_with("[Pasted text #1"));
    let submitted = app.on_enter().expect("submitted text");
    assert_eq!(submitted, "/api/v1/users\nline2\nline3\nExplain 500");
    assert!(!should_treat_tui_input_as_slash(&submitted, false, None));
}

#[test]
fn import_data_into_chat_clears_stale_paste_store_chips() {
    let tmp = tempfile::tempdir().unwrap();
    let file_path = tmp.path().join("notes.md");
    std::fs::write(&file_path, "literal [Pasted text #1 +3 lines] marker\n").unwrap();

    let mut app = App::new("m");
    app.on_paste_target("a\nb\nc\nd");
    assert!(!app.paste_store.is_empty());

    let shared_state = std::sync::Arc::new(std::sync::Mutex::new(DashboardState::new("m")));
    let _msg = import_data_into_chat("notes.md", tmp.path(), &mut app, &shared_state);

    assert!(
        app.paste_store.is_empty(),
        "importing a file must clear orphaned paste_store chips"
    );
    let submitted = app.on_enter().expect("imported prompt");
    assert!(
        submitted.contains("literal [Pasted text #1 +3 lines] marker"),
        "literal chip text in imported file must not be overwritten: {submitted}"
    );
    assert!(
        !submitted.contains("a\nb\nc\nd"),
        "stale paste chip payload leaked into imported file prompt: {submitted}"
    );
}

#[test]
fn tui_slash_routing_supports_orchestrate_swarm_and_subagent_while_preserving_guards() {
    for known in ["/orchestrate", "/swarm", "/subagent", "/agents"] {
        assert!(
            is_known_tui_slash_command(known, None),
            "TUI must recognize {known} as a known slash command"
        );
    }

    // Forgiving aliases resolve cleanly.
    assert_eq!(
        resolve_forgiving_slash_command("/orch"),
        ("/orchestrate", Some("/orchestrate"))
    );
    assert_eq!(
        resolve_forgiving_slash_command("/subagents"),
        ("/subagent", Some("/subagent"))
    );
    assert!(is_known_tui_slash_command("/orch", None));
    assert!(is_known_tui_slash_command("/subagents", None));

    // Single-line invocations route as slash commands even during clarification.
    for cmd in [
        "/orchestrate inspect repo",
        "/swarm fix tests",
        "/subagent list",
        "/subagent spawn --role coder fix bug",
    ] {
        assert!(
            should_treat_tui_input_as_slash(cmd, false, None),
            "expected {cmd:?} to route as slash in normal chat"
        );
        assert!(
            should_treat_tui_input_as_slash(cmd, true, None),
            "expected {cmd:?} to route as slash during clarification"
        );
    }

    // Multiline pastes and Unix paths are NEVER treated as slash commands.
    for non_slash in [
        "/orchestrate\nline2",
        "/swarm\nline2",
        "/subagent/path",
        "/orchestrate/foo/bar",
    ] {
        assert!(
            !should_treat_tui_input_as_slash(non_slash, false, None),
            "must NOT treat {non_slash:?} as slash command"
        );
        assert!(
            !should_treat_tui_input_as_slash(non_slash, true, None),
            "must NOT treat {non_slash:?} as slash command during clarification"
        );
    }

    // Multiline bracketed pastes starting with `/subagent ` or `/orchestrate `
    // must collapse into a chip, expand losslessly, and NOT be treated as slash.
    for pasted in [
        "/subagent list\nline2\nline3\nline4\n",
        "/orchestrate task\nline2\nline3\nline4\n",
    ] {
        let mut app = App::new("m");
        app.on_paste_target(pasted);
        assert!(app.input.starts_with("[Pasted text #1"));
        let submitted = app.on_enter().expect("submitted text");
        assert_eq!(submitted, pasted.trim_end_matches('\n'));
        assert!(!should_treat_tui_input_as_slash(&submitted, false, None));
        assert!(!should_treat_tui_input_as_slash(&submitted, true, None));
    }
}

#[test]
fn streaming_prefix_matches_committed_width_and_garden_wheel_clamps_at_zero() {
    use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    use unicode_width::UnicodeWidthStr;

    // 1. Live streaming prefix ("HH:MM 🦊 ") has exact same 9-column width as committed turn
    let mut app = App::new("m");
    app.append_streaming("hello streaming world");
    let live_entries = chat_entries(&app);
    let (live_prefix, _, _) = live_entries.last().expect("live entry");
    let live_prefix_w = UnicodeWidthStr::width(live_prefix.as_str());
    app.commit_streaming();
    let committed_entries = chat_entries(&app);
    let (committed_prefix, _, _) = committed_entries.last().expect("committed entry");
    let committed_prefix_w = UnicodeWidthStr::width(committed_prefix.as_str());
    assert_eq!(live_prefix_w, 9);
    assert_eq!(live_prefix_w, committed_prefix_w);

    // 2. Linux `?1003h` mouse motion / drag / button-up events are filtered out immediately
    let moved = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    assert!(is_ignorable_terminal_event(&moved));

    // 3. Mouse wheel ScrollUp on GardenView at index 0 clamps at 0 instead of wrapping to bottom
    let tmp = tempfile::tempdir().unwrap();
    let mut layout_engine = LayoutEngine::new();
    layout_engine.apply_preset(LayoutPreset::Dashboard);
    let mut garden = crate::ui::garden::DigitalGarden::new("p");
    for i in 0..5 {
        garden.add_plant(crate::ui::garden::GardenPlant {
            path: format!("src/f{i}.rs"),
            name: format!("f{i}.rs"),
            extension: "rs".into(),
            lines: 10,
            age_days: 1,
            last_tended_days: 0,
            growth_stage: crate::ui::garden::GrowthStage::Mature,
            plant_type: crate::ui::garden::PlantType::Flower,
        });
    }
    let mut garden_view = GardenView::new();
    garden_view.set_garden(garden);
    garden_view.toggle_expand();
    assert!(
        matches!(
            garden_view.selected_item(),
            Some(crate::ui::tui::garden_view::GardenItem::Bed { .. })
        ),
        "initial selection should be the top Bed at index 0"
    );

    let term_area = Rect::new(0, 0, 100, 30);
    let garden_rect = layout_engine
        .calculate_layout(term_area)
        .into_iter()
        .find_map(|(id, r)| {
            layout_engine
                .get_pane(id)
                .filter(|p| p.pane_type == PaneType::GardenView)
                .map(|_| r)
        })
        .unwrap();
    let shared_state = std::sync::Arc::new(std::sync::Mutex::new(DashboardState::new("m")));
    let wheel_up = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: garden_rect.x + 2,
        row: garden_rect.y + 2,
        modifiers: KeyModifiers::NONE,
    };
    handle_dashboard_mouse_event(
        wheel_up,
        term_area,
        tmp.path(),
        &mut layout_engine,
        &mut garden_view,
        &mut app,
        &shared_state,
    );
    assert!(
        matches!(
            garden_view.selected_item(),
            Some(crate::ui::tui::garden_view::GardenItem::Bed { .. })
        ),
        "ScrollUp at index 0 must clamp at index 0 Bed instead of wrapping to bottom Plant"
    );
}

#[test]
fn decode_clipboard_stdout_rejects_invalid_utf8_instead_of_lossy_replacement() {
    assert_eq!(decode_clipboard_stdout(Vec::new()), Ok(None));
    assert_eq!(
        decode_clipboard_stdout(b"clean text".to_vec()),
        Ok(Some("clean text".to_string()))
    );
    let invalid = vec![0x66, 0x6f, 0xff, 0xfe, 0x6f];
    assert_eq!(
        decode_clipboard_stdout(invalid),
        Err(CLIPBOARD_INVALID_UTF8_MSG)
    );
}

#[test]
fn confirming_modal_keys_override_non_chat_panes_block_tab_and_protect_input_buffer() {
    use crossterm::event::KeyEvent;
    let tmp = tempfile::tempdir().unwrap();
    let mut layout_engine = LayoutEngine::new();
    let mut app = App::new("qwen3.8-27b");
    let mut quit_armed_at = None;

    // 1. Garden inspect refuses to clobber `app.input` while `Confirming` is active.
    app.state = AppState::Confirming("Press Enter to exit, Esc to cancel".into());
    inspect_garden_item_in_chat(
        tmp.path(),
        "src/main.rs",
        false,
        &mut app,
        &mut layout_engine,
    );
    assert!(app.input.is_empty());
    assert!(matches!(app.state, AppState::Confirming(_)));

    // 2. Tab/BackTab are consumed while Confirming so pane focus cannot stray.
    let tab_key = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(
        handle_confirming_modal_key(&tab_key, true, &mut quit_armed_at, &mut app),
        Some(false)
    );
    assert!(matches!(app.state, AppState::Confirming(_)));

    // 3. Even if a non-Chat pane (`chat_focused == false`) has focus, Esc / n cancels Confirming.
    let esc_key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(
        handle_confirming_modal_key(&esc_key, false, &mut quit_armed_at, &mut app),
        Some(false)
    );
    assert_eq!(app.state, AppState::Chatting);
    assert!(!app.should_quit);

    app.state = AppState::Confirming("Press Enter to exit, Esc to cancel".into());
    let n_key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE);
    assert_eq!(
        handle_confirming_modal_key(&n_key, false, &mut quit_armed_at, &mut app),
        Some(false)
    );
    assert_eq!(app.state, AppState::Chatting);
    assert!(!app.should_quit);

    // 4. Even with non-Chat focus and non-empty `app.input`, Enter / y confirms quit without submitting.
    app.input = "/analyze src/main.rs".to_string();
    app.state = AppState::Confirming("Press Enter to exit, Esc to cancel".into());
    let enter_key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        handle_confirming_modal_key(&enter_key, false, &mut quit_armed_at, &mut app),
        Some(true)
    );
    assert!(app.should_quit);
    assert_eq!(app.input, "/analyze src/main.rs");

    let mut app_y = App::new("qwen3.8-27b");
    app_y.state = AppState::Confirming("Press Enter to exit, Esc to cancel".into());
    let y_key = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);
    assert_eq!(
        handle_confirming_modal_key(&y_key, true, &mut quit_armed_at, &mut app_y),
        Some(true)
    );
    assert!(app_y.should_quit);

    // 5. `refresh_tasks_inputs_from_log` surfaces unreadable log errors instead of swallowing them.
    let bad_log_dir = tmp.path().join("events_as_dir.jsonl");
    std::fs::create_dir(&bad_log_dir).unwrap();
    let bad_log = crate::lifecycle::EventLog::at(&bad_log_dir);
    let mut tasks_inputs = tasks_view::TasksInputs::default();
    let token = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = crate::lifecycle::control::TaskControl::new(token);
    let warn = refresh_tasks_inputs_from_log(&bad_log, &mut tasks_inputs, &control, false);
    assert!(
        warn.as_deref()
            .is_some_and(|w| w.contains("events_as_dir.jsonl")),
        "expected log warning for unreadable log, got: {warn:?}"
    );
}

#[test]
fn confirming_modal_has_top_level_precedence_across_chat_focus_modifiers_and_mouse() {
    use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let shared_state = std::sync::Arc::new(std::sync::Mutex::new(DashboardState::new("m")));
    let mut app = App::new("qwen3.8-27b");
    app.input = "keep draft intact".to_string();
    app.cursor = app.input.chars().count();
    app.state = AppState::Confirming("Press Enter to exit, Esc to cancel".into());
    let mut quit_armed_at = Some(Instant::now());

    // 1. ALL non-decision keys — including `?`, `' '`, `'q'`, `Tab`, `BackTab`, `Ctrl+T`,
    //    `Ctrl+F`, `Ctrl+G`, `Ctrl+L`, `Alt+1..6`, `Alt+Enter`, `Ctrl+Y`, `Ctrl+N`, and
    //    character typing — are swallowed (`ConfirmModalOutcome::Swallow`) even when
    //    `chat_focused == true`, without arming `quit_armed_at` or mutating `app.input`.
    let swallowed_keys = [
        KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Esc, KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('1'), KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('2'), KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('3'), KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('4'), KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('5'), KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('6'), KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
    ];
    for key in swallowed_keys {
        assert_eq!(
            classify_confirming_modal_key(&key, &mut quit_armed_at, &mut app),
            Some(ConfirmModalOutcome::Swallow),
            "expected Swallow for {key:?}"
        );
        assert!(
            matches!(app.state, AppState::Confirming(_)),
            "modal must remain open after {key:?}"
        );
        assert!(!app.should_quit, "must not quit on {key:?}");
        assert!(
            quit_armed_at.is_none(),
            "double-q timer must not remain armed after {key:?}"
        );
        assert_eq!(app.input, "keep draft intact");

        // `handle_confirming_modal_key` with `chat_focused = true` also intercepts as `Some(false)`.
        assert_eq!(
            handle_confirming_modal_key(&key, true, &mut quit_armed_at, &mut app),
            Some(false),
            "chat_focused=true must still swallow {key:?}"
        );
    }

    // 2. Mouse pane-focus clicks and bracketed pastes are ignored while `Confirming` is active.
    assert!(!should_accept_dashboard_mouse_event(
        false, false, false, false, &app.state
    ));
    let mut layout_engine = LayoutEngine::new();
    layout_engine.apply_preset(LayoutPreset::Dashboard);
    focus_chat_pane(&mut layout_engine);
    let focused_before = layout_engine.focused();
    let term_area = Rect::new(0, 0, 120, 40);
    let non_chat_rect = layout_engine
        .calculate_layout(term_area)
        .into_iter()
        .find_map(|(id, rect)| {
            layout_engine
                .get_pane(id)
                .filter(|p| p.pane_type != PaneType::Chat && p.pane_type != PaneType::StatusBar)
                .map(|_| rect)
        })
        .expect("non-chat pane rect");
    let mut garden_view = GardenView::new();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: non_chat_rect.x + 1,
        row: non_chat_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(!handle_dashboard_mouse_event(
        click,
        term_area,
        tmp.path(),
        &mut layout_engine,
        &mut garden_view,
        &mut app,
        &shared_state,
    ));
    assert_eq!(
        layout_engine.focused(),
        focused_before,
        "mouse click must not steal pane focus while Confirming is active"
    );
    assert!(!dispatch_tui_paste_event(
        "injected paste",
        tmp.path(),
        false,
        false,
        false,
        None,
        true,
        &mut app,
        &shared_state,
    ));
    assert_eq!(app.input, "keep draft intact");

    // 3. `Esc`, `'n'`, and `'N'` (without CONTROL/ALT) return `ConfirmModalOutcome::Cancel`.
    for cancel_key in [
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT),
    ] {
        app.state = AppState::Confirming("Exit?".into());
        assert_eq!(
            classify_confirming_modal_key(&cancel_key, &mut quit_armed_at, &mut app),
            Some(ConfirmModalOutcome::Cancel),
            "expected Cancel for {cancel_key:?}"
        );
        assert_eq!(app.state, AppState::Chatting);
        assert!(!app.should_quit);
        assert_eq!(app.input, "keep draft intact");
    }

    // 4. `Enter`, `'y'`, `'Y'` (without CONTROL/ALT) and `Ctrl+C` return `ConfirmModalOutcome::ConfirmQuit`.
    for confirm_key in [
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('Y'), KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    ] {
        let mut confirm_app = App::new("qwen3.8-27b");
        confirm_app.input = "keep draft intact".to_string();
        confirm_app.state = AppState::Confirming("Exit?".into());
        assert_eq!(
            classify_confirming_modal_key(&confirm_key, &mut quit_armed_at, &mut confirm_app),
            Some(ConfirmModalOutcome::ConfirmQuit),
            "expected ConfirmQuit for {confirm_key:?}"
        );
        assert!(confirm_app.should_quit);
        assert_eq!(confirm_app.input, "keep draft intact");
    }
}
