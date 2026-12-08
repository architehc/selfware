use super::*;

#[test]
fn test_input_config_default() {
    let config = InputConfig::default();
    assert_eq!(config.mode, InputMode::Emacs);
    assert_eq!(config.max_history, 10000);
    assert!(config.commands.contains(&"/help".into()));
}

#[test]
fn test_input_config_default_commands() {
    let config = InputConfig::default();

    assert!(config.commands.contains(&"/help".into()));
    assert!(config.commands.contains(&"/status".into()));
    assert!(config.commands.contains(&"/stats".into()));
    assert!(config.commands.contains(&"/mode".into()));
    assert!(config.commands.contains(&"/ctx".into()));
    assert!(config.commands.contains(&"/compress".into()));
    assert!(config.commands.contains(&"/context".into()));
    assert!(config.commands.contains(&"/memory".into()));
    assert!(config.commands.contains(&"/clear".into()));
    assert!(config.commands.contains(&"/tools".into()));
    assert!(config.commands.contains(&"/analyze".into()));
    assert!(config.commands.contains(&"/review".into()));
    assert!(config.commands.contains(&"/plan".into()));
    assert!(config.commands.contains(&"/swarm".into()));
    assert!(config.commands.contains(&"/queue".into()));
    assert!(config.commands.contains(&"/diff".into()));
    assert!(config.commands.contains(&"/git".into()));
    assert!(config.commands.contains(&"/undo".into()));
    assert!(config.commands.contains(&"/cost".into()));
    assert!(config.commands.contains(&"/model".into()));
    assert!(config.commands.contains(&"/compact".into()));
    assert!(config.commands.contains(&"/verbose".into()));
    assert!(config.commands.contains(&"/last".into()));
    assert!(config.commands.contains(&"/debug".into()));
    assert!(config.commands.contains(&"/debug-log".into()));
    assert!(config.commands.contains(&"/config".into()));
    assert!(config.commands.contains(&"/garden".into()));
    assert!(config.commands.contains(&"/journal".into()));
    assert!(config.commands.contains(&"/palette".into()));
    assert!(config.commands.contains(&"exit".into()));
    assert!(config.commands.contains(&"quit".into()));
}

#[test]
fn test_input_config_custom() {
    let config = InputConfig {
        mode: InputMode::Vi,
        max_history: 500,
        tool_names: vec!["my_tool".into()],
        ..Default::default()
    };

    assert_eq!(config.mode, InputMode::Vi);
    assert_eq!(config.max_history, 500);
    assert!(config.tool_names.contains(&"my_tool".into()));
}

#[test]
fn test_input_mode_default() {
    assert_eq!(InputMode::default(), InputMode::Emacs);
}

#[test]
fn test_input_mode_equality() {
    assert_eq!(InputMode::Emacs, InputMode::Emacs);
    assert_eq!(InputMode::Vi, InputMode::Vi);
    assert_ne!(InputMode::Emacs, InputMode::Vi);
}

#[test]
fn test_input_config_syntax_highlight() {
    let config = InputConfig::default();
    assert!(config.syntax_highlight);
}

#[test]
fn test_input_config_show_hints() {
    let config = InputConfig::default();
    assert!(config.show_hints);
}

#[test]
fn test_dirs_history_path() {
    // Should return Some path or None depending on environment
    let path = dirs_history_path();
    if let Some(p) = path {
        assert!(p.to_string_lossy().contains("selfware"));
        assert!(p.to_string_lossy().contains("history"));
    }
}

#[test]
fn test_readline_result_variants() {
    // Just verify the enum variants exist and can be constructed
    let _line = ReadlineResult::Line("test".into());
    let _interrupt = ReadlineResult::Interrupt;
    let _eof = ReadlineResult::Eof;
    let _host_cmd = ReadlineResult::HostCommand("__toggle_yolo__".into());
}

#[test]
fn test_readline_result_debug() {
    let result = ReadlineResult::Line("test".into());
    let debug_str = format!("{:?}", result);
    assert!(debug_str.contains("Line"));
    assert!(debug_str.contains("test"));
}

#[test]
fn test_readline_result_host_command_debug() {
    let result = ReadlineResult::HostCommand("__toggle_yolo__".into());
    let debug_str = format!("{:?}", result);
    assert!(debug_str.contains("HostCommand"));
    assert!(debug_str.contains("__toggle_yolo__"));
}

#[test]
fn test_input_config_new_commands() {
    let config = InputConfig::default();
    assert!(config.commands.contains(&"/vim".into()));
    assert!(config.commands.contains(&"/copy".into()));
    assert!(config.commands.contains(&"/restore".into()));
    assert!(config.commands.contains(&"/chat".into()));
    assert!(config.commands.contains(&"/theme".into()));
}

#[test]
fn test_vi_keybindings_preserve_custom_bindings() {
    let vi_kb = SelfwareEditor::build_keybindings(InputMode::Vi);
    let emacs_kb = SelfwareEditor::build_keybindings(InputMode::Emacs);

    for (mods, code) in [
        (KeyModifiers::NONE, KeyCode::Tab),
        (KeyModifiers::NONE, KeyCode::Char('/')),
        (KeyModifiers::NONE, KeyCode::Enter),
        (KeyModifiers::SHIFT, KeyCode::BackTab),
        (KeyModifiers::CONTROL, KeyCode::Char('y')),
        (KeyModifiers::CONTROL, KeyCode::Char('j')),
        (KeyModifiers::CONTROL, KeyCode::Char('x')),
    ] {
        assert_eq!(
            vi_kb.find_binding(mods, code),
            emacs_kb.find_binding(mods, code),
            "Vi mode must preserve custom binding for ({mods:?}, {code:?})"
        );
        assert!(
            vi_kb.find_binding(mods, code).is_some(),
            "Custom binding ({mods:?}, {code:?}) must be present in Vi mode"
        );
    }
}

#[test]
fn test_toggle_vim_mode_updates_exact_accept() {
    let config = InputConfig {
        history_path: None,
        ..Default::default()
    };
    let mut editor = SelfwareEditor::new(config).expect("create editor");
    let initial_arc = editor.exact_accept.clone();
    initial_arc.store(true, Ordering::SeqCst);

    let mode = editor.toggle_vim_mode().expect("toggle to Vi");
    assert_eq!(mode, InputMode::Vi);
    assert!(
        !Arc::ptr_eq(&initial_arc, &editor.exact_accept),
        "toggle_vim_mode must rebind exact_accept to the new editor's completion menu flag"
    );
    assert!(
        !editor.exact_accept.load(Ordering::SeqCst),
        "new editor exact_accept starts false"
    );

    let mode_back = editor.toggle_vim_mode().expect("toggle back to Emacs");
    assert_eq!(mode_back, InputMode::Emacs);
}

#[test]
fn test_parse_editor_argv_supports_quoted_paths_and_falls_back_to_vi() {
    let (bin, args) = parse_editor_argv(
        r#""/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code" --wait --reuse-window"#,
    );
    assert_eq!(
        bin,
        "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"
    );
    assert_eq!(args, vec!["--wait", "--reuse-window"]);

    let (bin_sq, args_sq) = parse_editor_argv("nvim -c 'set filetype=markdown'");
    assert_eq!(bin_sq, "nvim");
    assert_eq!(args_sq, vec!["-c", "set filetype=markdown"]);

    // Empty, whitespace-only, empty-binary, or malformed unclosed quotes fall back to `vi`.
    assert_eq!(parse_editor_argv(""), ("vi".to_string(), Vec::new()));
    assert_eq!(parse_editor_argv("   "), ("vi".to_string(), Vec::new()));
    assert_eq!(parse_editor_argv("''"), ("vi".to_string(), Vec::new()));
    assert_eq!(
        parse_editor_argv("'' --wait"),
        ("vi".to_string(), Vec::new())
    );
    assert_eq!(
        parse_editor_argv("\"unclosed quote"),
        ("vi".to_string(), Vec::new())
    );

    // Intentional empty-string arguments after the binary name must be preserved.
    let (bin_empty_arg, args_empty_arg) = parse_editor_argv("nvim -u ''");
    assert_eq!(bin_empty_arg, "nvim");
    assert_eq!(args_empty_arg, vec!["-u", ""]);

    let (bin_multi_empty, args_multi_empty) = parse_editor_argv(r#"nvim -u "" -i '' --clean"#);
    assert_eq!(bin_multi_empty, "nvim");
    assert_eq!(args_multi_empty, vec!["-u", "", "-i", "", "--clean"]);
}

#[test]
fn test_submit_accepted_line_preserves_trailing_newline_and_expands_chips() {
    let config = InputConfig {
        history_path: None,
        ..Default::default()
    };
    let mut editor = SelfwareEditor::with_custom_prompt(config, "boot", "> ")
        .expect("create editor with custom prompt");
    assert_eq!(
        reedline::Prompt::render_prompt_left(&editor.prompt).as_ref(),
        "boot"
    );

    let chip = editor
        .paste_store
        .lock()
        .unwrap()
        .ingest_paste("l1\nl2\nl3\nl4\n")
        .as_insert_text()
        .unwrap()
        .to_string();
    // Simulate completion menu trailing space + intentional newline before chip
    let seeded = format!("prefix\n{chip} ");
    editor
        .editor
        .run_edit_commands(&[EditCommand::InsertString(seeded)]);
    let res = editor.submit_accepted_line();
    match res {
        ReadlineResult::Line(line) => {
            assert_eq!(line, "prefix\nl1\nl2\nl3\nl4");
        }
        other => panic!("expected Line, got {other:?}"),
    }
    assert!(editor.paste_store.lock().unwrap().is_empty());
}

#[test]
fn test_toggle_vim_mode_rebinds_paste_store() {
    let config = InputConfig {
        history_path: None,
        ..Default::default()
    };
    let mut editor = SelfwareEditor::new(config).expect("create editor");
    let before_store = editor.paste_store.clone();
    editor.toggle_vim_mode().expect("toggle to Vi");
    assert!(!Arc::ptr_eq(&before_store, &editor.paste_store));
}
