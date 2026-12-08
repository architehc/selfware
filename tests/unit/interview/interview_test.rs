use super::*;

#[test]
fn test_analyze_task_web_api() {
    let hints = analyze_task("Build a REST API for user management");
    assert!(hints.suggests_web_api);
    assert!(!hints.suggests_cli);
}

#[test]
fn test_analyze_task_cli() {
    let hints = analyze_task("Create a CLI tool that converts images");
    assert!(hints.suggests_cli);
    assert!(!hints.suggests_web_api);
}

#[test]
fn test_analyze_task_language_mention() {
    let hints = analyze_task("Write a Python script to parse CSV files");
    assert_eq!(hints.mentioned_languages, vec!["Python"]);
    assert!(hints.suggests_script);
}

#[test]
fn test_analyze_task_multiple_languages() {
    let hints = analyze_task("Port this Rust library to Go");
    assert!(hints.mentioned_languages.contains(&"Rust".to_string()));
    assert!(hints.mentioned_languages.contains(&"Go".to_string()));
}

#[test]
fn test_detect_existing_project_rust() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "[package]").unwrap();
    assert_eq!(
        detect_existing_project(dir.path()),
        Some("Rust".to_string())
    );
}

#[test]
fn test_detect_existing_project_typescript() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    std::fs::write(dir.path().join("tsconfig.json"), "{}").unwrap();
    assert_eq!(
        detect_existing_project(dir.path()),
        Some("TypeScript".to_string())
    );
}

#[test]
fn test_detect_existing_project_node() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    assert_eq!(
        detect_existing_project(dir.path()),
        Some("JavaScript/Node.js".to_string())
    );
}

#[test]
fn test_detect_existing_project_python() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pyproject.toml"), "[project]").unwrap();
    assert_eq!(
        detect_existing_project(dir.path()),
        Some("Python".to_string())
    );
}

#[test]
fn test_detect_existing_project_go() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("go.mod"), "module example").unwrap();
    assert_eq!(detect_existing_project(dir.path()), Some("Go".to_string()));
}

#[test]
fn test_detect_existing_project_none() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(detect_existing_project(dir.path()), None);
}

#[test]
fn test_parse_project_type() {
    assert_eq!(parse_project_type("CLI tool"), ProjectType::CliTool);
    assert_eq!(parse_project_type("Web API / backend"), ProjectType::WebApi);
    assert_eq!(
        parse_project_type("Script / automation"),
        ProjectType::Script
    );
    assert_eq!(parse_project_type("Library / crate"), ProjectType::Library);
}

#[test]
fn test_parse_testing_preference() {
    assert_eq!(
        parse_testing_preference("Full TDD (tests first)"),
        TestingPreference::Tdd
    );
    assert_eq!(
        parse_testing_preference("Tests after implementation"),
        TestingPreference::TestsAfter
    );
    assert_eq!(
        parse_testing_preference("Minimal tests (just critical paths)"),
        TestingPreference::Minimal
    );
    assert_eq!(
        parse_testing_preference("No tests"),
        TestingPreference::None
    );
}

#[test]
fn test_parse_scope() {
    assert_eq!(
        parse_scope("Quick script (< 100 lines)"),
        ProjectScope::Quick
    );
    assert_eq!(
        parse_scope("Small project (100-500 lines)"),
        ProjectScope::Small
    );
    assert_eq!(
        parse_scope("Medium project (500-2000 lines)"),
        ProjectScope::Medium
    );
    assert_eq!(
        parse_scope("Large project (2000+ lines)"),
        ProjectScope::Large
    );
}

#[test]
fn test_interview_context_to_system_prompt_section() {
    let ctx = InterviewContext {
        language: Some("Rust".to_string()),
        framework: Some("axum".to_string()),
        project_type: Some(ProjectType::WebApi),
        testing_preference: Some(TestingPreference::Tdd),
        output_dir: Some(".".to_string()),
        scope: Some(ProjectScope::Medium),
        extra_notes: vec![],
        task: "Build a REST API".to_string(),
    };
    let section = ctx.to_system_prompt_section();
    assert!(section.contains("Rust"));
    assert!(section.contains("axum"));
    assert!(section.contains("Web API"));
    assert!(section.contains("TDD"));
    assert!(section.contains("Medium project"));
}

#[test]
fn test_interview_context_empty() {
    let ctx = InterviewContext {
        language: None,
        framework: None,
        project_type: None,
        testing_preference: None,
        output_dir: None,
        scope: None,
        extra_notes: vec![],
        task: "do something".to_string(),
    };
    assert!(ctx.is_empty());
    let section = ctx.to_system_prompt_section();
    assert!(section.contains("no preferences specified"));
}

#[test]
fn test_interview_context_not_empty() {
    let ctx = InterviewContext {
        language: Some("Python".to_string()),
        framework: None,
        project_type: None,
        testing_preference: None,
        output_dir: None,
        scope: None,
        extra_notes: vec![],
        task: "do something".to_string(),
    };
    assert!(!ctx.is_empty());
}

#[test]
fn test_framework_options_for_rust() {
    let opts = framework_options_for("Rust");
    assert!(opts.len() >= 5);
    assert!(opts.iter().any(|o| o.label.contains("axum")));
}

#[test]
fn test_framework_options_for_python() {
    let opts = framework_options_for("Python");
    assert!(opts.iter().any(|o| o.label.contains("FastAPI")));
}

#[test]
fn test_framework_options_for_typescript() {
    let opts = framework_options_for("TypeScript / Node.js");
    assert!(opts.iter().any(|o| o.label.contains("Next.js")));
}

#[test]
fn test_framework_options_for_go() {
    let opts = framework_options_for("Go");
    assert!(opts.iter().any(|o| o.label.contains("gin")));
}

#[test]
fn test_framework_options_for_unknown() {
    let opts = framework_options_for("Haskell");
    assert_eq!(opts.len(), 1);
    assert!(opts[0].label.contains("specify"));
}

#[test]
fn test_infer_project_type_default_web_api() {
    let hints = analyze_task("Build a REST API");
    assert_eq!(infer_project_type_default(&hints), Some('b'));
}

#[test]
fn test_infer_project_type_default_cli() {
    let hints = analyze_task("Create a CLI tool");
    assert_eq!(infer_project_type_default(&hints), Some('a'));
}

#[test]
fn test_infer_scope_default_script() {
    let hints = analyze_task("Write a quick script");
    assert_eq!(infer_scope_default(&hints), Some('a'));
}

#[test]
fn test_display_impls() {
    assert_eq!(format!("{}", ProjectType::CliTool), "CLI tool");
    assert_eq!(
        format!("{}", TestingPreference::Tdd),
        "Full TDD (tests first)"
    );
    assert_eq!(
        format!("{}", ProjectScope::Medium),
        "Medium project (500-2000 lines)"
    );
}

#[test]
fn test_session_to_context() {
    let session = InterviewSession {
        language: Some("Rust".to_string()),
        framework: None,
        project_type: Some(ProjectType::CliTool),
        testing_preference: None,
        output_dir: None,
        scope: None,
        extra_notes: vec!["keep it simple".to_string()],
    };
    let ctx = session_to_context(session, "build something");
    assert_eq!(ctx.task, "build something");
    assert_eq!(ctx.language.as_deref(), Some("Rust"));
    assert_eq!(ctx.project_type, Some(ProjectType::CliTool));
    assert_eq!(ctx.extra_notes, vec!["keep it simple"]);
}

// ---------------------------------------------------------------------------
// Raw-mode key handling (2026-09-21 review finding)
// ---------------------------------------------------------------------------
//
// Raw mode disables the kernel ISIG line discipline, so ctrl-c/ctrl-d arrive
// as ordinary key events (Char with the CONTROL modifier) instead of signals.
// The pre-fix match appended them as literal characters, trapping the user
// with no way to abort. These tests drive `handle_raw_key` with synthesized
// `KeyEvent`s (crossterm's `KeyEvent::new`) and assert the chords cancel the
// prompt (LineInput::Esc) while all normal input handling is unchanged.

fn raw_line(keys: &[KeyEvent]) -> (LineInput, String) {
    let mut buf = String::new();
    let mut sink = Vec::new();
    let mut last = LineInput::Line(String::new());
    for key in keys {
        if let Some(input) =
            handle_raw_key(*key, &mut buf, &mut sink).expect("key handling must not fail")
        {
            last = input;
        }
    }
    (last, buf)
}

#[test]
fn test_ctrl_c_aborts_prompt_not_appended() {
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    // The pre-fix code appended 'c' and returned None forever — the trap.
    let (input, buf) = raw_line(&[ctrl_c]);
    assert_eq!(input, LineInput::Esc, "ctrl+c must cancel the prompt");
    assert_eq!(
        buf, "",
        "ctrl+c must not be appended as a literal character"
    );
}

#[test]
fn test_ctrl_d_aborts_prompt_not_appended() {
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let (input, buf) = raw_line(&[ctrl_d]);
    assert_eq!(input, LineInput::Esc, "ctrl+d must cancel the prompt");
    assert_eq!(
        buf, "",
        "ctrl+d must not be appended as a literal character"
    );
}

#[test]
fn test_ctrl_chords_abort_even_after_typed_text() {
    let keys = [
        KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    ];
    let (input, buf) = raw_line(&keys);
    assert_eq!(
        input,
        LineInput::Esc,
        "ctrl+c must abort a partially typed prompt"
    );
    assert_eq!(
        buf, "hi",
        "typed text stays in the buffer even when aborted"
    );
}

#[test]
fn test_other_ctrl_and_alt_chords_are_dropped_not_appended() {
    let keys = [
        KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT),
        KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('I'), KeyModifiers::SHIFT),
    ];
    let (input, buf) = raw_line(&keys);
    assert_eq!(input, LineInput::Line(String::new()), "still editing");
    assert_eq!(buf, "hiI", "Ctrl+A/E/W and Alt+B must not add letters");
}

#[test]
fn test_ctrl_j_and_ctrl_m_submit_like_enter() {
    for c in ['j', 'm'] {
        let keys = [
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
        ];
        let (input, buf) = raw_line(&keys);
        assert_eq!(input, LineInput::Line("ok".to_string()), "ctrl+{c}");
        assert_eq!(buf, "", "buffer handed off on submit");
    }
}

#[test]
fn test_altgr_printable_chars_are_kept() {
    // Windows reports AltGr as CONTROL|ALT with the produced character.
    let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
    let keys = [
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('@'), altgr),
        KeyEvent::new(KeyCode::Char('{'), altgr),
        KeyEvent::new(KeyCode::Char('€'), altgr),
        KeyEvent::new(KeyCode::Char('ą'), altgr),
        // Ctrl+Alt+<ascii letter> is a chord, not AltGr text.
        KeyEvent::new(KeyCode::Char('x'), altgr),
    ];
    let (_, buf) = raw_line(&keys);
    assert_eq!(buf, "a@{€ą");
}

#[test]
fn test_esc_still_cancels() {
    let (input, _) = raw_line(&[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]);
    assert_eq!(input, LineInput::Esc);
}

#[test]
fn test_enter_still_returns_line() {
    let keys = [
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    ];
    let (input, buf) = raw_line(&keys);
    assert_eq!(input, LineInput::Line("y".to_string()));
    assert_eq!(buf, "", "the completed line is taken out of the buffer");
}

#[test]
fn test_plain_typing_still_accumulates() {
    let keys = [
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE),
    ];
    let (input, buf) = raw_line(&keys);
    assert_eq!(
        input,
        LineInput::Line(String::new()),
        "typing alone completes nothing"
    );
    assert_eq!(buf, "ab");
}

#[test]
fn test_backspace_still_edits() {
    let keys = [
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
    ];
    let (_, buf) = raw_line(&keys);
    assert_eq!(buf, "", "backspace pops the typed char");
}

#[test]
fn test_windows_key_release_does_not_double_typed_chars() {
    use crossterm::event::KeyEventKind;

    let keys = [
        KeyEvent::new_with_kind(KeyCode::Char('h'), KeyModifiers::NONE, KeyEventKind::Press),
        KeyEvent::new_with_kind(
            KeyCode::Char('h'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ),
        KeyEvent::new_with_kind(KeyCode::Char('i'), KeyModifiers::NONE, KeyEventKind::Press),
        KeyEvent::new_with_kind(
            KeyCode::Char('i'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ),
    ];
    let (_, buf) = raw_line(&keys);
    assert_eq!(
        buf, "hi",
        "Windows KeyEventKind::Release must not duplicate input"
    );
}

#[test]
fn test_handle_raw_event_buffers_multiline_paste_until_enter() {
    let mut buf = String::new();
    let mut out = Vec::new();

    let after_paste = handle_raw_event(
        Event::Paste("line 1\r\nline 2\n".into()),
        &mut buf,
        &mut out,
    )
    .unwrap();
    assert_eq!(after_paste, None, "paste must wait for Enter");
    assert_eq!(buf, "line 1\nline 2");

    let after_enter = handle_raw_event(
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        &mut buf,
        &mut out,
    )
    .unwrap();
    assert_eq!(
        after_enter,
        Some(LineInput::Line("line 1\nline 2".to_string()))
    );
}

#[test]
fn test_backspace_erases_two_columns_for_wide_glyphs() {
    let mut buf = String::new();
    let mut out = Vec::new();
    handle_raw_key(
        KeyEvent::new(KeyCode::Char('🦊'), KeyModifiers::NONE),
        &mut buf,
        &mut out,
    )
    .unwrap();
    out.clear();
    handle_raw_key(
        KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
        &mut buf,
        &mut out,
    )
    .unwrap();
    assert_eq!(buf, "");
    assert_eq!(out, b"\x08\x08  \x08\x08");
}
